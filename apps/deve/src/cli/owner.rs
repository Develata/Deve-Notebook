//! The commands that need the root key (P7, "`init` and the root key"). Here is what they ask
//! their user, and through what: the terminal, or a descriptor that the caller opened.

mod card;
mod govern;
mod init;
mod left;
mod revoke;
mod root;

use super::{
    Env, Places,
    args::{Common, Key, Owner},
    at_host,
    error::Failure,
    output::{Answer, Outcome, Output},
    prompt::{Terminal, line_of, waited},
};
use crate::root_file::{self, Passphrase, UnlockOptions};
use deve_local::key_file::Refused;
use std::{
    fs::File,
    io,
    os::fd::{FromRawFd, RawFd},
    path::{Path, PathBuf},
    time::Instant,
};
use tokio::time::Instant as Clock;
use zeroize::Zeroizing;

/// Run one of them, and say how it ended.
pub fn run(
    mut env: Env,
    (json, words, began): (bool, String, Clock),
    common: Common,
    owner: Owner,
) -> Outcome {
    let owner = match owner {
        Owner::Govern {
            key,
            sign,
            at,
            new_action,
        } => {
            // As in `execute`: the number is claimed before anything is opened.
            let key = match RootFile::claim(key) {
                Ok(key) => key,
                Err(failure) => {
                    return Output::new(json, words, env.terminal, &mut env.out, &mut env.err)
                        .failed(&failure);
                }
            };
            let form = (json, words, began);
            return at_host(env, form, common, async |found, link, output| {
                govern::govern(found, link, output, key, (sign, at, new_action)).await
            });
        }
        owner => owner,
    };
    let mut output = Output::new(json, words, env.terminal, &mut env.out, &mut env.err);
    let place = Place {
        common,
        default_root: env.state_dir,
        exe: env.exe,
        uid: env.uid,
        began,
    };
    let end = execute(&mut output, place, owner);
    output.end(end, |stopped| {
        unreachable!("{stopped} is told where it is found")
    })
}

/// A repository made before the first grant included an editor. Offer
/// a normal root-signed grant. Confirmation of an attachment is never
/// confirmation of a grant. Scripts can issue the printed grant command.
pub(super) async fn grant_editor(
    found: &super::Found,
    link: &mut crate::session::Link,
    output: &mut Output<'_>,
    device: deve_model::SignerKey,
    actor: Option<deve_model::ActorId>,
) -> Result<bool, super::output::End> {
    use super::args::{Granted, Sign};
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    if output.is_json() {
        return Ok(false);
    }
    let Some(mut tty) = Terminal::open().map_err(|e| unanswered("root file", &e))? else {
        return Ok(false);
    };
    let name = tty
        .ask(
            concat!(
                "No external editor can write here. ",
                "Review a grant for text and tree on MAIN and proposals.\n",
                "Root file path (empty to stop): ",
            ),
            found.until.map(|t| t.into_std()),
        )
        .map_err(|e| unanswered("root file", &e))?;
    let name = name.strip_suffix(b"\n").unwrap_or(&name);
    if name.is_empty() {
        return Ok(false);
    }
    let key = RootFile {
        path: PathBuf::from(OsStr::from_bytes(name)),
        passphrase: None,
        allow_log_n_18: false,
    };
    let sign = Sign::Grant(Granted::editor(device, actor));
    govern::govern(
        found,
        link,
        output,
        key,
        (sign, crate::session::Version::Tip, false),
    )
    .await?;
    Ok(true)
}

/// What a command takes from its process and its place flags.
struct Place {
    common: Common,
    default_root: fn() -> io::Result<PathBuf>,
    exe: io::Result<PathBuf>,
    uid: u32,
    began: Clock,
}

/// The descriptors are claimed before anything is opened. After that a number which nobody
/// opened could be one of the command's own.
fn execute(output: &mut Output<'_>, place: Place, owner: Owner) -> Answer {
    match owner {
        Owner::Create {
            key,
            person,
            device,
            card,
        } => {
            let key = RootFile::claim(key)?;
            let card = claim(CARD, card)?;
            let act = init::Act::Create {
                person,
                device,
                card,
            };
            init::init(output, place, key, act)
        }
        Owner::Adopt { key, repo } => {
            init::init(output, place, RootFile::claim(key)?, init::Act::Adopt(repo))
        }
        Owner::RecoverRejected(key) => init::init(
            output,
            place,
            RootFile::claim(key)?,
            init::Act::RecoverRejected,
        ),
        Owner::Restore { key, from } => root::restore(output, place, RootFile::claim(key)?, from),
        Owner::Card { key, card } => {
            let key = RootFile::claim(key)?;
            root::card(output, place, key, claim(CARD, card)?)
        }
        Owner::Drill => root::drill(output, place),
        Owner::Govern { .. } => unreachable!("it goes over the store's host"),
    }
}

const PASSPHRASE: &str = "--passphrase-fd";
const FROM_PASSPHRASE: &str = "--from-passphrase-fd";
const CARD: &str = "--card-fd";

/// Take over a descriptor that this process inherited. No child inherits it from here.
fn claim(option: &str, number: Option<RawFd>) -> Result<Option<File>, Failure> {
    let Some(number) = number else {
        return Ok(None);
    };
    // SAFETY: fcntl takes no pointer here. That it succeeds says that the number is open. It
    // is none of the standard streams', each number is claimed once, and nothing in this
    // process has opened one yet, so nobody else closes it.
    #[allow(unsafe_code)]
    unsafe {
        if libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) == -1 {
            return Err(Failure::usage(format!(
                "{option} {number}: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(Some(File::from_raw_fd(number)))
    }
}

/// A root file, and who knows its passphrase.
struct RootFile {
    path: PathBuf,
    passphrase: Option<File>,
    allow_log_n_18: bool,
}

impl RootFile {
    fn claim(key: Key) -> Result<Self, Failure> {
        Ok(Self {
            path: key.root,
            passphrase: claim(PASSPHRASE, key.passphrase)?,
            allow_log_n_18: key.allow_log_n_18,
        })
    }

    fn options(&self, until: Option<Instant>) -> UnlockOptions {
        UnlockOptions {
            allow_log_n_18: self.allow_log_n_18,
            until,
        }
    }

    /// Its passphrase. `new`: the file is made with it.
    fn ask(&self, new: bool, until: Option<Instant>) -> Result<Passphrase, Failure> {
        match &self.passphrase {
            Some(from) => read(PASSPHRASE, from, until),
            None => typed(&self.path, new, until),
        }
    }

    /// Refuse one that lies in the data it has to survive.
    fn check_place(&self, places: &Places) -> Result<(), Failure> {
        Ok(root_file::check_outside(
            &self.path,
            &[&places.instance, &places.root],
        )?)
    }
}

/// Stop before anything is changed if the user has to be asked, and cannot be.
fn check_terminal(what: &str) -> Result<(), Failure> {
    terminal(what).map(drop)
}

fn terminal(what: &str) -> Result<Terminal, Failure> {
    let terminal = Terminal::open().map_err(|error| unanswered(what, &error))?;
    terminal.ok_or_else(|| Failure::terminal_required(what))
}

/// Why the terminal gave no answer.
fn unanswered(what: &str, error: &io::Error) -> Failure {
    match Refused::of(error) {
        Some(Refused::Time) => Failure::deadline(),
        _ => Failure::terminal_failed(what, error),
    }
}

/// A passphrase from an inherited descriptor, up to a newline or its end.
fn read(option: &str, from: &File, until: Option<Instant>) -> Result<Passphrase, Failure> {
    let line = from
        .try_clone()
        .and_then(|from| waited(until, move || line_of(from)));
    let line = line.map_err(|error| match Refused::of(&error) {
        Some(Refused::Time) => Failure::deadline(),
        _ => Failure::descriptor(option, error),
    })?;
    passphrase(&line).ok_or_else(|| Failure::descriptor(option, "it is not UTF-8"))
}

/// A passphrase that is typed at the terminal, twice for a new file.
fn typed(file: &Path, new: bool, until: Option<Instant>) -> Result<Passphrase, Failure> {
    const WHAT: &str = "the passphrase of the root file is needed";
    let mut terminal = terminal(WHAT)?;
    let mut ask = |question: &str| {
        let answer = terminal.secret(question, until);
        answer.map_err(|error| unanswered(WHAT, &error))
    };
    let file = super::output::line(&format!("{}", file.display()));
    let line = match new {
        false => ask(&format!("Passphrase of {file}: "))?,
        true => {
            let mut first = ask(&format!(
                "New passphrase for {file}. Without it and without the recovery card nobody can open that file: "
            ))?;
            loop {
                let second = ask("The same once more: ")?;
                if first == second {
                    break first;
                }
                first = ask("The two differ. New passphrase: ")?;
            }
        }
    };
    passphrase(&line).ok_or_else(|| Failure::descriptor("the terminal", "it is not UTF-8"))
}

/// The passphrase in a line, without its newline. `None` if it is no text.
fn passphrase(line: &Zeroizing<Vec<u8>>) -> Option<Passphrase> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = std::str::from_utf8(line).ok()?;
    // Of the exact size, so that nothing is copied on the way into the secret.
    let mut text = String::with_capacity(line.len());
    text.push_str(line);
    Some(text.into())
}

/// A whole key or ID as people compare it: in groups of four hexadecimal digits.
fn grouped(digits: &str) -> String {
    let groups: Vec<_> = digits
        .as_bytes()
        .chunks(4)
        .map(|group| std::str::from_utf8(group).expect("digits"))
        .collect();
    groups.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use age::secrecy::ExposeSecret;

    #[test]
    fn a_passphrase_is_its_line_and_no_more() {
        let of = |line: &[u8]| passphrase(&Zeroizing::new(line.to_vec()));
        for (line, expected) in [
            (&b"secret\n"[..], "secret"),
            (b"secret", "secret"),
            (b" a b \r\n", " a b \r"),
            (b"\n", ""),
            (b"", ""),
            ("é\n".as_bytes(), "é"),
        ] {
            assert_eq!(of(line).unwrap().expose_secret(), expected);
        }
        assert!(of(b"\xff\n").is_none());
    }

    #[test]
    fn a_fingerprint_is_the_whole_key() {
        assert_eq!(grouped("0123456789ab"), "0123 4567 89ab");
        let whole = "0f".repeat(32);
        assert_eq!(grouped(&whole).replace(' ', ""), whole);
    }
}
