//! The command line to one typed command (P7, "The commands"). It reads no file, and asks
//! nobody.

use super::error::Failure;
use crate::{host, launch};
use clap::{Arg, ArgAction, ArgMatches, Command as Clap, value_parser};
use deve_model::RepoId;
use std::{ffi::OsString, path::PathBuf, time::Duration};

/// One command with its arguments.
pub enum Command {
    /// Serve a store.
    Host(Box<host::Config>),
    /// Rebuild a store's derived tables.
    Recover {
        /// The store.
        store: PathBuf,
        /// Its repository.
        repo: RepoId,
    },
    /// The state of the repository.
    RepoStatus(Common),
}

/// What every command that contacts a host takes.
#[derive(Debug)]
pub struct Common {
    /// The store: `--store`, else `DEVE_STORE`.
    pub store: PathBuf,
    /// `--repo`. The configuration's pin needs none.
    pub repo: Option<RepoId>,
    /// `--state-dir`, else the account's.
    pub state_dir: Option<PathBuf>,
    /// `--device-dir`, else the state root's.
    pub device_dir: Option<PathBuf>,
    /// `--runtime-dir`, else the account's.
    pub runtime_dir: Option<PathBuf>,
    /// `--deadline-ms`: a bound on the whole command.
    pub deadline: Option<Duration>,
}

/// A command line that names a command.
pub struct Invocation {
    /// The command.
    pub command: Command,
    /// Its words, such as `repo status`.
    pub words: String,
    /// `--json`.
    pub json: bool,
}

/// A command line that ends here.
pub enum Stop {
    /// Help was asked for.
    Help(String),
    /// It cannot be understood.
    Wrong {
        /// The words of the command, as far as they name one.
        words: String,
        /// Whether `--json` was among the arguments.
        json: bool,
        /// What is wrong.
        failure: Failure,
    },
}

/// Understand a command line. `store` is the value of `DEVE_STORE`.
pub fn parse(args: &[OsString], store: Option<OsString>) -> Result<Invocation, Stop> {
    let mut tree = tree();
    // Known before the rest is understood, since the answer to a wrong line depends on it.
    let words = words(&tree, args);
    let json = args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json");
    let wrong = |failure| Stop::Wrong {
        words: words.clone(),
        json,
        failure,
    };
    let program = [OsString::from("deve")];
    let matches = match tree.try_get_matches_from_mut(program.iter().chain(args)) {
        Ok(matches) => matches,
        Err(error) if !error.use_stderr() => return Err(Stop::Help(error.to_string())),
        Err(error) => return Err(wrong(Failure::usage(error.to_string().trim_end()))),
    };
    let command = command(&matches, store).map_err(wrong)?;
    Ok(Invocation {
        command,
        words,
        json,
    })
}

fn words(tree: &Clap, args: &[OsString]) -> String {
    let mut words = Vec::new();
    let mut here = tree;
    for next in args.iter().map_while(|arg| arg.to_str()) {
        let Some(found) = here.find_subcommand(next) else {
            break;
        };
        words.push(next);
        here = found;
    }
    words.join(" ")
}

fn command(matches: &ArgMatches, store: Option<OsString>) -> Result<Command, Failure> {
    Ok(match matches.subcommand().expect("required") {
        ("host", args) => {
            let mut config =
                host::Config::new(path(args, "store"), repo(args), path(args, "device-dir"));
            config.runtime_dir = optional(args, "runtime-dir");
            config.spawned = args.get_flag("spawned");
            config.descriptor = args.get_one("descriptor").copied();
            Command::Host(Box::new(config))
        }
        ("recover", args) => Command::Recover {
            store: path(args, "store"),
            repo: repo(args),
        },
        ("repo", args) => match args.subcommand().expect("required") {
            ("status", args) => Command::RepoStatus(common(args, store)?),
            _ => unreachable!("a command of the tree"),
        },
        _ => unreachable!("a command of the tree"),
    })
}

fn optional(args: &ArgMatches, name: &str) -> Option<PathBuf> {
    args.get_one::<PathBuf>(name).cloned()
}

fn path(args: &ArgMatches, name: &str) -> PathBuf {
    optional(args, name).expect("required")
}

fn repo(args: &ArgMatches) -> RepoId {
    *args.get_one("repo").expect("required")
}

fn common(args: &ArgMatches, store: Option<OsString>) -> Result<Common, Failure> {
    let store = optional(args, "store")
        .or(store.map(PathBuf::from))
        .filter(|store| !store.as_os_str().is_empty())
        .ok_or_else(|| Failure::usage("no store: give --store DIR, or set DEVE_STORE"))?;
    Ok(Common {
        store,
        repo: args.get_one("repo").copied(),
        state_dir: optional(args, "state-dir"),
        device_dir: optional(args, "device-dir"),
        runtime_dir: optional(args, "runtime-dir"),
        deadline: args
            .get_one("deadline-ms")
            .copied()
            .map(Duration::from_millis),
    })
}

fn directory(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("DIR")
        .value_parser(value_parser!(PathBuf))
}

fn pin() -> Arg {
    let read = |text: &str| {
        hex(text)
            .map(RepoId)
            .ok_or("expected 64 hexadecimal digits")
    };
    Arg::new("repo")
        .long("repo")
        .value_name("HEX")
        .value_parser(read)
}

/// Exactly the digits of `N` bytes.
fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != 2 * N {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
        let digit = |digit: u8| (digit as char).to_digit(16);
        *byte = (digit(pair[0])? << 4 | digit(pair[1])?) as u8;
    }
    Some(bytes)
}

/// A command that contacts the store's host.
fn at_host(name: &'static str) -> Clap {
    Clap::new(name)
        .arg(directory("store").help("The store [env: DEVE_STORE]"))
        .arg(pin().help("The repository, for a store without a configuration here"))
        .arg(directory("state-dir").help("The state root, ~/.deve by default"))
        .arg(
            directory("device-dir")
                .help("The device key's directory, in the state root by default"),
        )
        .arg(directory("runtime-dir").help("The sockets' directory, ~/.deve/run by default"))
        .arg(
            Arg::new("deadline-ms")
                .long("deadline-ms")
                .value_name("N")
                .value_parser(value_parser!(u64))
                .help("Give up after this time"),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .action(ArgAction::SetTrue)
                .help("One JSON object on each line"),
        )
}

fn tree() -> Clap {
    let store = || directory("store").required(true);
    Clap::new("deve")
        .about("A self-hosted collaborative Markdown notebook")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .disable_help_subcommand(true)
        .subcommand(
            Clap::new("host")
                .about("Serve a local store")
                .arg(store())
                .arg(pin().required(true))
                .arg(directory("device-dir").required(true))
                .arg(directory("runtime-dir"))
                .arg(
                    Arg::new("spawned")
                        .long("spawned")
                        .action(ArgAction::SetTrue)
                        .help("Report startup on stdout and exit when idle"),
                )
                .arg(
                    Arg::new("descriptor")
                        .long("descriptor")
                        .value_name("HEX")
                        .value_parser(launch::descriptor_from_hex)
                        .help(
                            "Create the store if none exists: the repository's public \
                             descriptor (root public key and nonce), 96 hex digits",
                        ),
                ),
        )
        .subcommand(
            Clap::new("repo")
                .about("The repository")
                .subcommand_required(true)
                .arg_required_else_help(true)
                .subcommand(
                    at_host("status").about("Its state, and the versions it can be read in"),
                ),
        )
        .subcommand(
            Clap::new("recover")
                .about("Rebuild the derived tables of a store no host holds")
                .arg(store())
                .arg(pin().required(true)),
        )
}

#[cfg(test)]
mod tests {
    use super::super::output::Outcome;
    use super::*;

    fn parsed(line: &str, store: Option<&str>) -> Result<Invocation, Stop> {
        let args: Vec<_> = line.split_whitespace().map(OsString::from).collect();
        parse(&args, store.map(OsString::from))
    }

    fn wrong(line: &str) -> (String, bool, String) {
        match parsed(line, None) {
            Err(Stop::Wrong {
                words,
                json,
                failure,
            }) => {
                assert_eq!(
                    (&failure.code[..], failure.outcome),
                    ("Usage", Outcome::Usage)
                );
                (words, json, failure.text)
            }
            _ => panic!("{line} is understood"),
        }
    }

    #[test]
    fn the_tree_is_sound() {
        tree().debug_assert();
    }

    #[test]
    fn the_places_and_their_defaults() {
        let status = |line, store| match parsed(line, store).ok().unwrap().command {
            Command::RepoStatus(common) => common,
            _ => panic!("another command"),
        };
        let bare = status("repo status", Some("/env"));
        assert_eq!(bare.store, PathBuf::from("/env"));
        assert!(bare.repo.is_none() && bare.state_dir.is_none() && bare.deadline.is_none());
        let id = "0aB1".repeat(16);
        let line = format!(
            "repo status --store /s --repo {id} --state-dir /t --device-dir /d --runtime-dir /r --deadline-ms 7"
        );
        let full = status(&line, Some("/env"));
        assert_eq!(full.store, PathBuf::from("/s"), "the flag wins");
        assert_eq!(full.repo.unwrap().0[..2], [0x0a, 0xb1]);
        assert_eq!(full.state_dir, Some("/t".into()));
        assert_eq!(full.device_dir, Some("/d".into()));
        assert_eq!(full.runtime_dir, Some("/r".into()));
        assert_eq!(full.deadline, Some(Duration::from_millis(7)));
    }

    #[test]
    fn a_wrong_line_still_names_its_command_and_its_form() {
        for (line, words, json) in [
            ("", "", false),
            ("--json", "", true),
            ("nothing", "", false),
            ("repo", "repo", false),
            ("repo --json", "repo", true),
            ("repo status", "repo status", false),
            ("repo status --store /s --what --json", "repo status", true),
            (
                "repo status --store /s --what -- --json",
                "repo status",
                false,
            ),
            ("repo status --store /s --repo 12", "repo status", false),
            (
                "repo status --store /s --deadline-ms soon",
                "repo status",
                false,
            ),
            ("repo status --store /s --spawned", "repo status", false),
            ("host --store /s", "host", false),
            ("recover --json", "recover", true),
        ] {
            let (named, form, text) = wrong(line);
            assert_eq!((&named[..], form), (words, json), "{line:?}");
            assert!(!text.is_empty());
        }
        let long = format!("repo status --store /s --repo {}", "é".repeat(32));
        wrong(&long);
        // Complete, but for `--json`, which these two do not have (D105).
        let complete = format!("--store /s --repo {}", "ab".repeat(32));
        for line in [
            format!("recover {complete}"),
            format!("host --device-dir /d {complete}"),
        ] {
            assert!(parsed(&line, None).is_ok(), "{line}");
            let (_, _, text) = wrong(&format!("{line} --json"));
            assert!(text.contains("--json"), "{text}");
        }
        assert!(matches!(
            parsed("repo status", Some("")),
            Err(Stop::Wrong { .. })
        ));
    }

    #[test]
    fn help_is_no_error() {
        for line in ["--help", "repo --help", "repo status --help", "host --help"] {
            let Err(Stop::Help(text)) = parsed(line, None) else {
                panic!("{line}")
            };
            assert!(text.contains("Usage: deve"), "{text}");
        }
    }
}
