//! The commands that need the root key.

use super::{
    at_host, digits32, directory, flag,
    govern::{self, Sign},
    group, optional, pin, placed, required,
};
use crate::{cli::error::Failure, session::Version};
use clap::{Arg, ArgGroup, ArgMatches, Command as Clap, value_parser};
use deve_ledger::MAX_LABEL_LEN;
use deve_model::RepoId;
use std::{os::fd::RawFd, path::PathBuf};

/// How a root file is opened, or made.
#[derive(Debug, Eq, PartialEq)]
pub struct Key {
    /// The root file.
    pub root: PathBuf,
    /// Where its passphrase is, else the terminal.
    pub passphrase: Option<RawFd>,
    /// `--allow-logn-18`.
    pub allow_log_n_18: bool,
}

/// A command that needs the root key.
#[derive(Debug, Eq, PartialEq)]
pub enum Owner {
    /// Create a repository, or go on with it.
    Create {
        /// The root file.
        key: Key,
        /// What the first person is called.
        person: Option<String>,
        /// What this device is called.
        device: Option<String>,
        /// Where the card goes, else the terminal.
        card: Option<RawFd>,
    },
    /// Attach this machine to a repository that exists.
    Adopt {
        /// The root file.
        key: Key,
        /// The repository, as its owner knows it.
        repo: RepoId,
    },
    /// Replace a first request that was rejected.
    RecoverRejected(Key),
    /// Make a root file from a backup of it, or from the card.
    Restore {
        /// The new root file.
        key: Key,
        /// Where the root is from.
        from: Backup,
    },
    /// Show the card.
    Card {
        /// The root file.
        key: Key,
        /// Where the card goes, else the terminal.
        card: Option<RawFd>,
    },
    /// Check a card on paper.
    Drill,
    /// Sign who may write.
    Govern {
        /// The root file.
        key: Key,
        /// What is signed.
        sign: Sign,
        /// `--at`, else the newest.
        at: Version,
        /// The answer to the re-run guard's question (S2 §1.8).
        new_action: bool,
    },
}

/// What a root is restored from.
#[derive(Debug, Eq, PartialEq)]
pub enum Backup {
    /// A copy of the root file.
    File {
        /// The copy.
        path: PathBuf,
        /// Where its passphrase is, else the terminal.
        passphrase: Option<RawFd>,
    },
    /// The card, typed at the terminal.
    Card,
}

const PASSPHRASE: &str = "passphrase-fd";
const FROM_PASSPHRASE: &str = "from-passphrase-fd";
const CARD: &str = "card-fd";

/// The command, if it is one of these.
pub fn owner(group: &str, name: &str, args: &ArgMatches) -> Result<Option<Owner>, Failure> {
    let descriptor = |name| args.try_get_one::<RawFd>(name).ok().flatten().copied();
    let given = [PASSPHRASE, FROM_PASSPHRASE, CARD].map(descriptor);
    let mut numbers: Vec<_> = given.into_iter().flatten().collect();
    numbers.sort_unstable();
    if numbers.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Failure::usage(
            "one descriptor cannot be used for two things",
        ));
    }
    let [passphrase, from_passphrase, card] = given;
    let key = || Key {
        root: required(args, "root"),
        passphrase,
        allow_log_n_18: args.get_flag("allow-logn-18"),
    };
    let text = |name| args.get_one::<String>(name).cloned();
    Ok(Some(match (group, name) {
        ("init", _) if args.get_flag("recover-rejected") => Owner::RecoverRejected(key()),
        ("init", _) => match args.get_one("adopt").copied().map(RepoId) {
            Some(repo) => Owner::Adopt { key: key(), repo },
            None => Owner::Create {
                key: key(),
                person: text("person-label"),
                device: text("device-label"),
                card,
            },
        },
        ("root", "restore") => Owner::Restore {
            key: key(),
            from: match optional(args, "from") {
                Some(path) => Backup::File {
                    path,
                    passphrase: from_passphrase,
                },
                None => Backup::Card,
            },
        },
        ("root", "card") => Owner::Card { key: key(), card },
        ("root", "drill") => Owner::Drill,
        _ => return govern::govern(group, name, args, key),
    }))
}

/// An inherited descriptor. The first three are the standard streams.
fn descriptor(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("N")
        .value_parser(value_parser!(RawFd).range(3..))
}

fn file(name: &'static str) -> Arg {
    directory(name).value_name("FILE")
}

/// `--root` and what opens it.
pub(super) fn with_key(command: Clap) -> Clap {
    command
        .arg(
            file("root")
                .required(true)
                .help("The root file. It must lie outside the store and the state root"),
        )
        .arg(descriptor(PASSPHRASE).help(
            "Read its passphrase from this inherited descriptor, up to a newline, and not \
             from the terminal",
        ))
        .arg(
            flag("allow-logn-18")
                .help("Open a root file whose passphrase takes 256 MiB of memory to check"),
        )
}

fn card() -> Arg {
    descriptor(CARD).help(
        "Write the recovery card to this inherited descriptor, and not to the terminal. It is \
         not checked then",
    )
}

/// A label of an author or of a device, within the bound of its field.
pub(super) fn label(name: &'static str) -> Arg {
    let read = |text: &str| match text.len() <= MAX_LABEL_LEN {
        true => Ok(text.to_owned()),
        false => Err(format!("a label has at most {MAX_LABEL_LEN} bytes")),
    };
    Arg::new(name)
        .long(name)
        .value_name("LABEL")
        .value_parser(read)
}

pub fn tree() -> [Clap; 2] {
    let other = ["adopt", "recover-rejected"];
    let init = with_key(placed("init"))
        .about("Create a repository, or go on where an earlier run was stopped")
        .arg(
            label("person-label")
                .conflicts_with_all(other)
                .help("What its first person is called, owner by default"),
        )
        .arg(
            label("device-label")
                .conflicts_with_all(other)
                .help("What this device is called, local-device by default"),
        )
        .arg(card().conflicts_with_all(other))
        .arg(
            digits32("adopt")
                .value_name("REPO")
                .conflicts_with("recover-rejected")
                .help("Attach this machine to a repository that exists, whose ID you know"),
        )
        .arg(
            flag("recover-rejected")
                .help("Replace a first request that was rejected. The next `deve init` sends it"),
        );
    let restore = with_key(at_host("restore"))
        .about("Make a root file from a backup, or from the recovery card")
        .mut_arg("repo", |_| {
            pin()
                .required(true)
                .help("The repository, as you know it apart from the backup")
        })
        .arg(file("from").help("A backup of the root file, in another directory"))
        .arg(
            descriptor(FROM_PASSPHRASE)
                .conflicts_with("card")
                .help("Read the backup's passphrase from this inherited descriptor"),
        )
        .arg(flag("card").help("Type the card at the terminal"))
        .group(
            ArgGroup::new("backup")
                .args(["from", "card"])
                .required(true),
        );
    let root = group("root", "The root key: whoever has it owns the repository")
        .subcommand(restore)
        .subcommand(
            with_key(at_host("card"))
                .about("Show the recovery card, to write it down")
                .arg(card()),
        )
        .subcommand(at_host("drill").about("Check a card on paper, by typing it at the terminal"));
    [init, root]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{owned, wrong};
    use super::*;

    fn key(passphrase: Option<RawFd>) -> Key {
        Key {
            root: "/r".into(),
            passphrase,
            allow_log_n_18: false,
        }
    }

    fn create(person: Option<&str>, device: Option<&str>) -> Owner {
        Owner::Create {
            key: key(None),
            person: person.map(str::to_owned),
            device: device.map(str::to_owned),
            card: None,
        }
    }

    #[test]
    fn the_commands_of_the_root() {
        let id = "0a".repeat(32);
        let repo = RepoId([0x0a; 32]);
        for (line, owner) in [
            ("init --root /r", create(None, None)),
            (
                "init --root /r --person-label P --device-label D",
                create(Some("P"), Some("D")),
            ),
            (
                &format!("init --root /r --person-label {}", "p".repeat(128)),
                create(Some(&"p".repeat(128)), None),
            ),
            (
                "init --root /r --passphrase-fd 3 --card-fd 4",
                Owner::Create {
                    key: key(Some(3)),
                    person: None,
                    device: None,
                    card: Some(4),
                },
            ),
            (
                &format!("init --root /r --adopt {id}"),
                Owner::Adopt {
                    key: key(None),
                    repo,
                },
            ),
            (
                "init --root /r --recover-rejected --allow-logn-18",
                Owner::RecoverRejected(Key {
                    allow_log_n_18: true,
                    ..key(None)
                }),
            ),
            (
                &format!("root restore --root /r --repo {id} --from /b --from-passphrase-fd 5"),
                Owner::Restore {
                    key: key(None),
                    from: Backup::File {
                        path: "/b".into(),
                        passphrase: Some(5),
                    },
                },
            ),
            (
                &format!("root restore --root /r --repo {id} --card --passphrase-fd 5"),
                Owner::Restore {
                    key: key(Some(5)),
                    from: Backup::Card,
                },
            ),
            (
                "root card --root /r --card-fd 9",
                Owner::Card {
                    key: key(None),
                    card: Some(9),
                },
            ),
            ("root drill", Owner::Drill),
        ] {
            assert_eq!(owned(line), owner, "{line}");
        }
        for line in [
            "init",
            "init --root /r --adopt 12",
            &format!("init --root /r --repo {id}"),
            &format!("init --root /r --adopt {id} --recover-rejected"),
            &format!("init --root /r --adopt {id} --card-fd 3"),
            "init --root /r --recover-rejected --person-label P",
            &format!("init --root /r --person-label {}", "p".repeat(129)),
            // The standard streams, and one descriptor for two things.
            "init --root /r --passphrase-fd 0",
            "init --root /r --card-fd 1",
            "init --root /r --card-fd 2",
            "init --root /r --card-fd -1",
            "init --root /r --card-fd 3 --passphrase-fd 3",
            "root",
            &format!("root restore --root /r --repo {id}"),
            &format!("root restore --root /r --repo {id} --from /b --card"),
            &format!("root restore --root /r --repo {id} --card --from-passphrase-fd 3"),
            "root restore --root /r --card",
            "root card",
            "root drill --root /r",
        ] {
            wrong(&format!("{line} --store /s"));
        }
    }
}
