//! The command line of `deve` (P7). What a command means is the host's to say, or the
//! library's that builds it: here are the arguments, the time and the answer.

mod args;
mod detail;
mod entry;
mod error;
mod folder;
mod host;
mod mcp;
mod output;
#[cfg(feature = "owner")]
mod owner;
pub mod path;
pub mod prompt;
mod read;
mod request;
mod write;

pub use output::Outcome;

use self::{
    args::{Ask, Command, Common, Invocation, Stop},
    entry::Notices,
    error::Failure,
    output::{Answer, End, Output},
};
use crate::{
    checkout::Target,
    device::agent,
    drafts, journal,
    session::{self, Link, within},
};
use deve_local::{key_file, state};
use deve_model::wire::Bytes;
use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    time::Duration,
};
use tokio::time::Instant;

/// What a command takes from its process.
pub struct Env {
    /// The arguments, without the program's name.
    pub args: Vec<OsString>,
    /// `DEVE_STORE`.
    pub store: Option<OsString>,
    /// Finds the state root where none is named. It asks the system for the account, which
    /// can take its time.
    pub state_dir: fn() -> io::Result<PathBuf>,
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
            state_dir: state::default_root,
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
    let began = Instant::now();
    let outcome = match args::parse(&env.args, env.store.take()) {
        Ok(invocation) => execute(env, invocation, began),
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

fn execute(mut env: Env, invocation: Invocation, began: Instant) -> Outcome {
    let form = (invocation.json, invocation.words, began);
    match invocation.command {
        Command::Completions(shell, tree) => output::completions(shell, &tree, &mut env.out),
        Command::Mcp(common, name, branch) => {
            let limit = common
                .deadline
                .unwrap_or(Duration::from_secs(30))
                .min(CENTURY);
            let place = find(*common, env.state_dir, env.exe, env.uid, began);
            let result = place.map_err(|e| e.text).and_then(|found| {
                mcp::serve(found.place, name, branch, limit).map_err(|e| e.to_string())
            });
            match result {
                Ok(()) => Outcome::Done,
                Err(message) => {
                    let _ = writeln!(env.err, "{message}");
                    Outcome::Refused
                }
            }
        }
        Command::AgentCreate {
            name,
            state_dir,
            device_dir,
        } => {
            let mut output = Output::new(form.0, form.1, env.terminal, &mut env.out, &mut env.err);
            let end = (|| -> Answer {
                let device = match device_dir {
                    Some(path) => agent::device(&path)?,
                    None => state::StateRoot::open(&state_root(state_dir, env.state_dir)?)?
                        .directory("device")?,
                };
                let key = agent::create(&device, &name)?;
                output.people(|paper| writeln!(paper, "{}", entry::hex(&key.0)))?;
                Ok(Some(Box::new(
                    output::Object::new().put("key", &key).value(),
                )))
            })();
            output.end(end, |_| unreachable!("no host"))
        }
        Command::Host(config, memory) => own_texts(env, host::serve(*config, memory.as_deref())),
        Command::Check { store, repo } => own_texts(env, host::check(&store, repo)),
        Command::Export { store, repo } => {
            let result = host::export(&store, repo, &mut env.out);
            own_texts(env, result)
        }
        Command::Backup { store, repo, to } => own_texts(env, host::backup(&store, repo, &to)),
        Command::Recover { store, repo } => own_texts(env, host::recover(&store, repo)),
        Command::Attach(common, path, yes) => {
            at_host(env, form, *common, async |found, link, output| {
                folder::attach(found, link, output, path, yes).await
            })
        }
        Command::AtHost(common, ask) => at_host(env, form, *common, async |found, link, output| {
            read_at(found, link, output, ask).await
        }),
        Command::Write(common, write) => {
            at_host(env, form, *common, async |found, link, output| {
                write::write(found, link, output, *write).await
            })
        }
        Command::Request(common, request) => {
            at_host(env, form, *common, async |found, link, output| {
                request::run(found, link, output, request).await
            })
        }
        #[cfg(feature = "owner")]
        Command::Owner(common, owner) => owner::run(env, form, *common, owner),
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

/// Run a command of a store, once its places are known, and say how it ended. Its form is
/// whether it speaks JSON, its words, and when it began.
fn at_host(
    mut env: Env,
    (json, words, began): (bool, String, Instant),
    common: Common,
    command: impl AsyncFnOnce(&Found, &mut Link, &mut Output<'_>) -> Answer,
) -> Outcome {
    let mut output = Output::new(json, words, env.terminal, &mut env.out, &mut env.err);
    let found = match find(common, env.state_dir, env.exe, env.uid, began) {
        Ok(found) => found,
        Err(failure) => return output.failed(&failure),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let end = match runtime {
        Ok(runtime) => runtime.block_on(async {
            let mut link = Link::new(found.place.clone(), found.until);
            let end = command(&found, &mut link, &mut output).await;
            end.map_err(|end| match end {
                End::Stopped(stopped) => End::Stopped(link.reason(stopped)),
                end => end,
            })
        }),
        Err(error) => Err(Failure::host_io(error).into()),
    };
    output.end(end, |stopped| found.why(stopped))
}

/// Where a command works, before it is known in which repository. Nothing was contacted for
/// these places, or made.
struct Places {
    /// The state root.
    root: PathBuf,
    /// The store as it was given.
    store: PathBuf,
    /// Its real path.
    instance: PathBuf,
    /// The directory of this device's key.
    device_dir: PathBuf,
    /// The end of the command's time, if it has one.
    until: Option<Instant>,
}

impl Places {
    /// `directories` are those of the root that the command may write to.
    fn find(
        common: &Common,
        default_root: fn() -> io::Result<PathBuf>,
        began: Instant,
        directories: impl IntoIterator<Item = &'static str>,
    ) -> Result<Self, Failure> {
        let until = common.deadline.map(|limit| began + limit.min(CENTURY));
        let root = state_root(common.state_dir.clone(), default_root)?;
        let store = common.store.clone();
        let instance = state::instance(&store)?;
        for directory in directories {
            state::outside(&root.join(directory), &instance)?;
        }
        let device_dir = match &common.device_dir {
            Some(directory) => directory.clone(),
            None => root.join("device"),
        };
        Ok(Self {
            root,
            store,
            instance,
            device_dir,
            until,
        })
    }

    /// Check the way to the directory of the key, if it is the root's own.
    fn check_device_dir(&self) -> Result<(), state::StateError> {
        if self.device_dir == self.root.join("device") {
            state::below(&self.root, &self.device_dir)?;
        }
        Ok(())
    }
}

/// The places of a command, with its repository.
struct Found {
    /// The state root.
    root: PathBuf,
    /// The store's host.
    place: session::Place,
    /// The end of the command's time, if it has one.
    until: Option<Instant>,
}

/// The most time that a clock is asked to reach.
const CENTURY: Duration = Duration::from_secs(100 * 365 * 24 * 60 * 60);

impl Found {
    /// An error once the command's time is over. It is asked right before a step that has
    /// an effect.
    fn in_time(&self) -> Result<(), session::Stopped> {
        match self.until {
            Some(until) if Instant::now() >= until => Err(session::Stopped::Deadline),
            _ => Ok(()),
        }
    }

    /// Why the host gave no answer.
    fn why(&self, stopped: session::Stopped) -> Failure {
        Failure::stopped(stopped, self.place.real(), self.place.repo)
    }
}

fn state_root(
    given: Option<PathBuf>,
    default_root: fn() -> io::Result<PathBuf>,
) -> Result<PathBuf, state::StateError> {
    let root = match given {
        Some(root) => root,
        None => default_root().map_err(state::StateError::io(PathBuf::from("~/.deve")))?,
    };
    state::root(&root)
}

fn find(
    common: Common,
    default_root: fn() -> io::Result<PathBuf>,
    exe: io::Result<PathBuf>,
    uid: u32,
    began: Instant,
) -> Result<Found, Failure> {
    let directories = journal::DIRECTORIES.into_iter().chain([drafts::DIRECTORY]);
    let places = Places::find(&common, default_root, began, directories)?;
    let repo = state::repository(&places.root, &places.instance, common.repo)?;
    places.check_device_dir()?;
    let Places {
        root,
        store,
        instance,
        device_dir,
        until,
    } = places;
    let place = session::Place {
        exe: exe.map_err(Failure::host_io)?,
        store,
        instance: Bytes(instance.into_os_string().into_vec()),
        repo,
        device_dir,
        runtime_dir: common.runtime_dir,
        uid,
        descriptor: None,
    };
    Ok(Found { root, place, until })
}

/// Ask the store's host, and give its answer in the form asked for.
async fn read_at(found: &Found, link: &mut Link, output: &mut Output<'_>, ask: Ask) -> Answer {
    // They are told of however this ends.
    output.notices(Notices::counted(write::open(found)?));
    let target = match &ask {
        Ask::Checkout(_, _, Some(file)) | Ask::Folder(args::FolderAction::Export(_, file)) => {
            Some(Target::find(file, &[found.place.real(), &found.root])?)
        }
        _ => None,
    };
    let client = link.client().await?;
    output.reached(found.place.repo, found.place.instance.clone());
    let answer = read::answer(client, output, ask, target, found);
    within(found.until, answer).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt};

    /// D107: a command that only reads looks up the repository and the directory of the
    /// key, and makes neither durable. Only its look at the journal needs the root to be. The
    /// account is asked for once, by the search for a host, where no `--runtime-dir` is
    /// given.
    #[test]
    fn a_read_does_no_more_than_it_needs_on_its_way_to_the_host() {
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
        let named = args.len();
        for (given, expected) in [
            (named, &["parent-synced"][..]),
            (named - 2, &["parent-synced", "account"]),
        ] {
            let stages = crate::test_support::traced(|| {
                // The host that it starts ends at once.
                let exit = run(Env {
                    args: args[..given].to_vec(),
                    exe: Ok("/usr/bin/false".into()),
                    out: Box::new(io::sink()),
                    err: Box::new(io::sink()),
                    ..Env::product()
                });
                assert_eq!(exit, 1);
            });
            assert_eq!(stages, expected);
        }
    }
}
