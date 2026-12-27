//! `init` in its three forms. The steps are the library's: here are the places, the user's
//! part, and what is said of the end.

use super::{Place, RootFile, card, check_terminal, grouped};
use crate::{
    cli::{
        Places,
        entry::{first, first_request},
        error::Failure,
        output::{Answer, Json, Object, Outcome, Output},
    },
    host::receipt_of,
    init::{
        self, CardRefused, InitError, Initialized, Launch, Locations, Mode, OldRecord, Progress,
    },
    journal,
    paper_card::PaperCard,
    session::spelled,
};
use deve_ledger::store::{Receipt, Settlement, identity::AuthorRead};
use deve_local::state::{self, StateRoot};
use deve_model::{RepoId, wire::Bytes};
use std::{cell::Cell, fs::File, io::Write, os::unix::ffi::OsStringExt};

/// Which of the three it is.
pub enum Act {
    /// Create a repository, or go on with it.
    Create {
        /// What the first person is called.
        person: Option<String>,
        /// What this device is called.
        device: Option<String>,
        /// Where the card goes, else the terminal.
        card: Option<File>,
    },
    /// Attach this machine to a repository that exists.
    Adopt(RepoId),
    /// Replace a first request that was rejected.
    RecoverRejected,
}

/// The directory of the configurations in the state root.
const CONFIGURATIONS: &str = "repos";

/// Do it. Its one request is in its own record, so no failure leaves one in the journal, and
/// the next step is always to run it again.
pub fn init(output: &mut Output<'_>, place: Place, key: RootFile, act: Act) -> Answer {
    // Before anything is made: a run that can ask nobody changes nothing.
    if key.passphrase.is_none() {
        check_terminal("the passphrase of the root file is needed")?;
    }
    if let Act::Create { card: None, .. } = &act {
        check_terminal(card::WHAT)?;
    }
    let Place {
        common,
        default_root,
        exe,
        began,
        ..
    } = place;
    let directories = journal::DIRECTORIES.into_iter().chain([CONFIGURATIONS]);
    let places = Places::find(&common, default_root, began, directories)?;
    let exe = exe.map_err(Failure::host_io)?;
    let until = places.until.map(|until| until.into_std());
    let config = state::configuration(&places.root, &places.instance);
    // The configuration lies in a directory that a power loss cannot take away (D107). A
    // recovery makes none.
    match act {
        Act::RecoverRejected => {
            if let Some(root) = StateRoot::find(&places.root)? {
                root.find_directory(CONFIGURATIONS)?;
            }
        }
        _ => drop(StateRoot::open(&places.root)?.directory(CONFIGURATIONS)?),
    }
    state::below(&places.root, &config)?;
    places.check_device_dir()?;
    key.check_place(&places)?;

    let locations = Locations {
        device: &places.device_dir,
        config: &config,
        root: &key.path,
        store: &places.instance,
    };
    let launch = Launch {
        exe: &exe,
        runtime_dir: common.runtime_dir.as_deref(),
    };
    let options = key.options(until);
    let progress = Progress::default();
    // Why the user gave no answer, for which the library has only the fact.
    let why = Cell::new(None);
    let mut ask = |new| {
        let given = key.ask(new, until);
        given.map_err(|failure| why.set(Some(failure))).ok()
    };
    let ran = match act {
        Act::RecoverRejected => {
            let mut give = |receipt: &Receipt| given(output, receipt, &progress);
            init::recover_rejected(&locations, &mut ask, options, launch, &progress, &mut give)
                .map(Ran::Recovered)
        }
        Act::Adopt(repo) => {
            let mode = Mode::Adopt(repo);
            init::init(&locations, mode, &mut ask, options, launch, &progress).map(Ran::Finished)
        }
        Act::Create {
            person,
            device,
            card: mut to,
        } => {
            let mut presenter = |card: PaperCard| {
                let presented = match &mut to {
                    Some(to) => card::give(&card, to, until),
                    None => card::show(&card, until),
                };
                presented.map_err(|failure| {
                    why.set(Some(failure));
                    CardRefused
                })
            };
            let mode = Mode::Create {
                person: person.as_deref(),
                device: device.as_deref(),
                presenter: &mut presenter,
            };
            init::init(&locations, mode, &mut ask, options, launch, &progress).map(Ran::Finished)
        }
    };
    if let (true, Some(repo)) = (progress.reached.get(), progress.repo.get()) {
        output.reached(
            repo,
            Bytes(places.instance.clone().into_os_string().into_vec()),
        );
    }
    // One that an earlier run made is in its receipt's line only, as everywhere.
    if let (Some(request), false) = (progress.request.get(), progress.resumed.get()) {
        output.made(first_request(&request));
    }
    match ran {
        Ok(Ran::Recovered((repo, record))) => recovered(output, repo, record),
        Ok(Ran::Finished(done)) => finished(output, done, &progress),
        Err(InitError::NotGiven) => Err(ungiven(output)),
        Err(error) => {
            if let InitError::Settlement(settlement) = &error
                && let Settlement::Receipt(receipt) = &**settlement
            {
                if !given(output, receipt, &progress) {
                    return Err(ungiven(output));
                }
                output.concluded(Outcome::Refused);
            }
            if let InitError::InitDeviceChanged(record) = &error {
                let found = Object::new()
                    .put("person", &record.actor)
                    .put("grant", &record.grant)
                    .put("admitted", &record.admitted);
                output.table(found.value());
            }
            let failure = Failure::init(error, &locations, progress.repo.get());
            Err(why.take().unwrap_or(failure).into())
        }
    }
}

enum Ran {
    Finished(Initialized),
    Recovered((RepoId, u32)),
}

/// Give the receipt of the first request, and say whether it was written and flushed.
fn given(output: &mut Output<'_>, receipt: &Receipt, progress: &Progress) -> bool {
    // The host wrote it, and this is the same value.
    let receipt = receipt_of(receipt.clone()).expect("a receipt of the wire");
    let request = progress.request.get().expect("it was checked before");
    let (settled, people) = first(&receipt, &request, progress.resumed.get());
    output.settled(settled, &people)
}

/// The end of a run whose receipt nobody got. The request is in no journal, so this is a
/// failure like any other, and the next run gives it.
fn ungiven(output: &mut Output<'_>) -> crate::cli::output::End {
    output.unsettled(false);
    output.not_given()
}

fn recovered(output: &mut Output<'_>, repo: RepoId, record: u32) -> Answer {
    // The old receipt is given, and the new record is durable.
    output.concluded(Outcome::Done);
    output.people(|out| {
        writeln!(
            out,
            "a new first request takes its place, as init.recovery.{record}: `deve init` sends it now"
        )
    })?;
    let result = Object::new().put("repo", &repo).put("record", &record);
    Ok(Some(Box::new(result.value())))
}

/// Whom the commands of an adopted device speak for (S2 §1.2).
fn whose(author: &AuthorRead) -> String {
    match (&author.author, author.has_grant) {
        (Some(author), _) => format!("author {}", spelled(author)),
        (None, false) => {
            "this device has no grant here: `deve grant` gives it one, and an author".to_owned()
        }
        // Another grant does not help if there are several already.
        (None, true) => "this device has a grant here, and no one author of its own: `deve identity grants` shows whom its grants name".to_owned(),
    }
}

fn finished(output: &mut Output<'_>, done: Initialized, progress: &Progress) -> Answer {
    let result = match done {
        Initialized::Created {
            repo,
            device,
            actor,
            editor,
            grant,
            receipt,
        } => {
            if !given(output, &receipt, progress) {
                return Err(ungiven(output));
            }
            output.concluded(Outcome::Done);
            output.people(|out| {
                writeln!(out, "repository {}", spelled(&repo))?;
                writeln!(out, "device {}", grouped(&spelled(&device)))?;
                writeln!(out, "person {}", spelled(&actor))?;
                match &editor {
                    Some(editor) => writeln!(out, "external editor {}", spelled(editor))?,
                    None => writeln!(
                        out,
                        "no external editor: `deve grant` with new:external_editor gives this device one"
                    )?,
                }
                writeln!(out, "grant {}", spelled(&grant))
            })?;
            Object::new()
                .put("repo", &repo)
                .put("device", &device)
                .put("person", &actor)
                .put("external_editor", &editor)
                .put("grant", &grant)
        }
        Initialized::Adopted {
            repo,
            device,
            author,
            old_record,
        } => {
            output.people(|out| {
                writeln!(out, "repository {}", spelled(&repo))?;
                writeln!(out, "device {}", grouped(&spelled(&device)))?;
                writeln!(out, "{}", whose(&author))?;
                match &old_record {
                    OldRecord::Absent => Ok(()),
                    OldRecord::Unreadable => {
                        writeln!(out, "the first request in the configuration cannot be read")
                    }
                    OldRecord::Verified {
                        actor,
                        grant,
                        admitted,
                    } => {
                        writeln!(out, "first person {}", spelled(actor))?;
                        let state = match admitted {
                            true => "in the ledger",
                            false => "not in the ledger",
                        };
                        writeln!(out, "first grant {}, {state}", spelled(grant))
                    }
                }
            })?;
            let old = match old_record {
                OldRecord::Absent => Json("\"absent\"".to_owned()),
                OldRecord::Unreadable => Json("\"unreadable\"".to_owned()),
                OldRecord::Verified {
                    actor,
                    grant,
                    admitted,
                } => Object::new()
                    .put("person", &actor)
                    .put("grant", &grant)
                    .put("admitted", &admitted)
                    .value(),
            };
            Object::new()
                .put("repo", &repo)
                .put("device", &device)
                .put("author", &author.author)
                .put("old_record", &old)
        }
    };
    Ok(Some(Box::new(result.value())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli, test_support::traced};
    use deve_model::ActorId;
    use std::{
        ffi::OsString,
        fs::{self, DirBuilder, File},
        io,
        os::{fd::IntoRawFd, unix::fs::DirBuilderExt},
    };

    /// S2 §1.2: a grant helps a device that has none, and not one with several authors.
    #[test]
    fn a_device_without_an_author_is_told_what_helps() {
        let said = |has_grant, author| whose(&AuthorRead { has_grant, author });
        assert_eq!(
            said(true, Some(ActorId([7; 32]))),
            format!("author {}", "07".repeat(32))
        );
        assert!(said(false, None).contains("`deve grant` gives it one"));
        let several = said(true, None);
        assert!(several.contains("`deve identity grants`") && !several.contains("`deve grant`"));
    }

    /// D107: a recovery makes no directory, and makes durable those that it finds, down to
    /// the one of its records.
    #[test]
    fn a_recovery_makes_its_directories_durable_and_none_of_them() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let private = |name: &str| {
            let mut directory = DirBuilder::new();
            directory.mode(0o700).create(base.join(name)).unwrap();
        };
        private("store");
        fs::write(base.join("passphrase"), "public-p7-test").unwrap();
        for (there, expected) in [
            (&[][..], &[][..]),
            (&["root"], &["parent-synced"]),
            (
                &["root/repos"],
                &["parent-synced", "directory-synced", "root-synced"],
            ),
        ] {
            there.iter().for_each(|name| private(name));
            let given = File::open(base.join("passphrase")).unwrap().into_raw_fd();
            let mut args: Vec<OsString> = vec!["init".into(), "--recover-rejected".into()];
            args.extend(["--passphrase-fd".into(), given.to_string().into()]);
            for (option, place) in [
                ("--store", "store"),
                ("--state-dir", "root"),
                ("--root", "root.age"),
            ] {
                args.extend([option.into(), base.join(place).into()]);
            }
            let stages = traced(|| {
                let exit = cli::run(cli::Env {
                    args,
                    exe: Ok("/usr/bin/false".into()),
                    out: Box::new(io::sink()),
                    err: Box::new(io::sink()),
                    ..cli::Env::product()
                });
                assert_eq!(exit, 1);
            });
            assert_eq!(stages, expected);
            let made = fs::read_dir(base.join("root")).map_or(0, Iterator::count);
            assert_eq!(made, usize::from(there == ["root/repos"]));
        }
    }
}
