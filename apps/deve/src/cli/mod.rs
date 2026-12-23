//! The command line of `deve` (P7). What a command means is the host's to say, or the
//! library's that builds it: here are the arguments, the time and the answer.

mod args;
mod error;
mod host;
mod output;
pub mod path;
pub mod prompt;
mod read;

pub use output::Outcome;

use self::{
    args::{Ask, Command, Common, Invocation, Stop},
    error::Failure,
    output::{Answer, Output},
};
use crate::{checkout::Target, key_file, session, state};
use deve_model::wire::Bytes;
use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

/// How long a command waits for a host without `--deadline-ms`.
const HOST_WAIT: Duration = Duration::from_secs(30);

/// What a command takes from its process.
pub struct Env {
    /// The arguments, without the program's name.
    pub args: Vec<OsString>,
    /// `DEVE_STORE`.
    pub store: Option<OsString>,
    /// The state root where none is named.
    pub state_dir: io::Result<PathBuf>,
    /// The executable that a host is started with.
    pub exe: io::Result<PathBuf>,
    /// The user that a host must belong to.
    pub uid: u32,
    /// Standard output.
    pub out: Box<dyn Write>,
    /// Whether that is a terminal.
    pub terminal: bool,
    /// Standard error.
    pub err: Box<dyn Write>,
}

impl Env {
    /// The process's own.
    pub fn product() -> Self {
        Self {
            args: std::env::args_os().skip(1).collect(),
            store: std::env::var_os("DEVE_STORE"),
            state_dir: state::default_root(),
            exe: std::env::current_exe(),
            uid: key_file::uid(),
            out: Box::new(io::stdout()),
            terminal: io::stdout().is_terminal(),
            err: Box::new(io::stderr()),
        }
    }
}

/// Run one command, and give its exit code.
pub fn run(mut env: Env) -> u8 {
    let outcome = match args::parse(&env.args, env.store.take()) {
        Ok(invocation) => execute(env, invocation),
        Err(Stop::Help(text)) => match env.out.write_all(text.as_bytes()) {
            Ok(()) => Outcome::Done,
            Err(_) => Outcome::Refused,
        },
        Err(Stop::Wrong {
            words,
            json,
            failure,
        }) => Output::new(json, words, env.terminal, &mut env.out, &mut env.err).failed(&failure),
    };
    outcome.code()
}

fn execute(env: Env, invocation: Invocation) -> Outcome {
    match invocation.command {
        Command::Host(config) => own_texts(env, host::serve(*config)),
        Command::Recover { store, repo } => own_texts(env, host::recover(&store, repo)),
        Command::AtHost(common, ask) => {
            at_host(env, (invocation.json, invocation.words), *common, ask)
        }
    }
}

/// The end of a command whose texts are P6's.
fn own_texts(mut env: Env, result: Result<(), String>) -> Outcome {
    let Err(mut said) = result else {
        return Outcome::Done;
    };
    if !said.is_empty() {
        said.push('\n');
        let _ = env.err.write_all(said.as_bytes());
    }
    Outcome::Refused
}

/// Ask the store's host, and give its answer in the form asked for.
fn at_host(mut env: Env, (json, words): (bool, String), common: Common, ask: Ask) -> Outcome {
    let mut output = Output::new(json, words, env.terminal, &mut env.out, &mut env.err);
    let place = Place {
        state_dir: env.state_dir,
        exe: env.exe,
        uid: env.uid,
        common,
    };
    let end = place.reach(&mut output, ask);
    output.end(end)
}

/// Where a command finds its host.
struct Place {
    state_dir: io::Result<PathBuf>,
    exe: io::Result<PathBuf>,
    uid: u32,
    common: Common,
}

impl Place {
    fn reach(self, output: &mut Output<'_>, ask: Ask) -> Answer {
        let Common {
            store,
            repo,
            state_dir,
            device_dir,
            runtime_dir,
            deadline,
        } = self.common;
        // A bound that no clock reaches is none.
        let until = deadline.and_then(|limit| Instant::now().checked_add(limit));
        let root = match state_dir {
            Some(root) => root,
            None => self
                .state_dir
                .map_err(state::StateError::io(PathBuf::from("~/.deve")))?,
        };
        // Everything local comes before the host is contacted.
        let root = state::root(&root)?;
        let instance = state::instance(&store)?;
        let repo = state::repository(&root, &instance, repo)?;
        let device_dir = match device_dir {
            Some(directory) => directory,
            None => {
                let own = root.join("device");
                state::checked(&own)?;
                own
            }
        };
        let target = match &ask {
            Ask::Checkout(_, _, Some(file)) => Some(Target::find(file, &[&instance, &root])?),
            _ => None,
        };
        let instance = Bytes(instance.into_os_string().into_vec());
        let place = session::Place {
            exe: self.exe.map_err(Failure::host_io)?,
            store: store.clone(),
            instance: instance.clone(),
            repo,
            device_dir,
            runtime_dir,
            uid: self.uid,
            descriptor: None,
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(Failure::host_io)?
            .block_on(async {
                let wait = until.map_or(HOST_WAIT, |until| until - Instant::now());
                let mut client = session::start(place, wait)
                    .await
                    .map_err(|error| Failure::start(error, &store, repo))?;
                output.reached(repo, instance);
                let answer = read::answer(&mut client, output, ask, target);
                match until {
                    Some(until) => timeout_at(until, answer)
                        .await
                        .map_err(|_| Failure::deadline())?,
                    None => answer.await,
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt};

    /// D107: a command that only reads looks up the repository and the directory of the
    /// key, and makes neither durable.
    #[test]
    fn a_read_fsyncs_nothing_on_its_way_to_the_host() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        for private in ["store", "root", "root/device", "run"] {
            let mut directory = DirBuilder::new();
            directory.mode(0o700).create(base.join(private)).unwrap();
        }
        let mut args: Vec<OsString> = ["repo", "status", "--repo"].map(Into::into).into();
        args.push("ab".repeat(32).into());
        for (option, place) in [
            ("--store", "store"),
            ("--state-dir", "root"),
            ("--runtime-dir", "run"),
        ] {
            args.extend([option.into(), base.join(place).into()]);
        }
        let stages = crate::test_support::traced(|| {
            // The host that it starts ends at once.
            let exit = run(Env {
                args,
                exe: Ok("/usr/bin/false".into()),
                out: Box::new(io::sink()),
                err: Box::new(io::sink()),
                ..Env::product()
            });
            assert_eq!(exit, 1);
        });
        assert!(stages.is_empty(), "{stages:?}");
    }
}
