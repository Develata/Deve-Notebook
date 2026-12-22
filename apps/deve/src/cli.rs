use clap::{Arg, ArgAction, ArgMatches, Command, value_parser};
use deve_app::{endpoint, host, launch};
use deve_model::{
    RepoId,
    code::Code,
    wire::{Bytes, Call, Empty, EndpointReason, Reply, RepoState, StartFailure},
};
use deve_protocol::client::Response;
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::ffi::{OsStrExt, OsStringExt},
    },
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

fn pin(text: &str) -> Result<RepoId, &'static str> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected 64 hexadecimal digits");
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    }
    Ok(RepoId(bytes))
}

fn dir(key: &'static str) -> Arg {
    Arg::new(key)
        .long(key)
        .value_name("DIR")
        .value_parser(value_parser!(PathBuf))
}

/// A command on one store of one repository.
fn on_store(name: &'static str) -> Command {
    Command::new(name).arg(dir("store").required(true)).arg(
        Arg::new("repo")
            .long("repo")
            .value_name("HEX")
            .value_parser(pin)
            .required(true),
    )
}

/// A command that runs or contacts the store's host.
fn target(name: &'static str) -> Command {
    on_store(name)
        .arg(dir("device-dir").required(true))
        .arg(dir("runtime-dir"))
}

enum Action {
    Host(host::Config),
    Status(host::Config, Duration),
    Recover(PathBuf, RepoId),
}

fn config(args: &ArgMatches) -> host::Config {
    let mut cfg = host::Config::new(
        args.get_one::<PathBuf>("store").unwrap().clone(),
        *args.get_one::<RepoId>("repo").unwrap(),
        args.get_one::<PathBuf>("device-dir").unwrap().clone(),
    );
    cfg.runtime_dir = args.get_one::<PathBuf>("runtime-dir").cloned();
    cfg
}

fn parse() -> Action {
    let args = Command::new("deve")
        .subcommand_required(true)
        .disable_help_subcommand(true)
        .subcommand(
            target("host")
                .about("Serve a local store")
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
            Command::new("repo").subcommand_required(true).subcommand(
                target("status")
                    .about("Start or contact the host and show repository status")
                    .arg(
                        Arg::new("deadline-ms")
                            .long("deadline-ms")
                            .value_name("N")
                            .value_parser(value_parser!(u64))
                            .default_value("30000"),
                    ),
            ),
        )
        .subcommand(
            on_store("recover").about("Rebuild the derived tables of a store no host holds"),
        )
        .get_matches();
    match args.subcommand().unwrap() {
        ("host", args) => {
            let mut cfg = config(args);
            cfg.spawned = args.get_flag("spawned");
            cfg.descriptor = args
                .get_one::<deve_ledger::Descriptor>("descriptor")
                .copied();
            Action::Host(cfg)
        }
        ("repo", args) => {
            let args = args.subcommand_matches("status").unwrap();
            Action::Status(
                config(args),
                Duration::from_millis(*args.get_one::<u64>("deadline-ms").unwrap()),
            )
        }
        ("recover", args) => Action::Recover(
            args.get_one::<PathBuf>("store").unwrap().clone(),
            *args.get_one::<RepoId>("repo").unwrap(),
        ),
        _ => unreachable!(),
    }
}

pub fn run() -> ExitCode {
    let result = match parse() {
        Action::Host(cfg) => serve(cfg),
        Action::Status(cfg, deadline) => status(cfg, deadline),
        Action::Recover(store, repo) => recover(&store, repo),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(mut message) => {
            if !message.is_empty() {
                message.push(b'\n');
                let _ = io::stderr().write_all(&message);
            }
            ExitCode::FAILURE
        }
    }
}

/// What a failed command says on stderr. Bytes, so that a path in it stays
/// the path.
type Said = Vec<u8>;

/// A start the store itself refused also says what to do, the copy first
/// (`docs/work/2-p6.md`, the client's recovery).
fn advised(line: String, code: Code, store: &Path, repo: RepoId) -> Said {
    let mut said = line.into_bytes();
    if matches!(code, Code::StoreCorrupt | Code::DerivedMissing) {
        let store = store.canonicalize().unwrap_or_else(|_| store.to_owned());
        said.extend_from_slice(b"\ncopy the store directory, then run `deve recover --store ");
        quote(&mut said, store.as_os_str().as_bytes());
        said.extend_from_slice(format!(" --repo {}`", launch::repo_to_hex(repo)).as_bytes());
    }
    said
}

/// One word of a POSIX shell.
fn quote(out: &mut Vec<u8>, word: &[u8]) {
    out.push(b'\'');
    for &byte in word {
        match byte {
            b'\'' => out.extend_from_slice(b"'\\''"),
            byte => out.push(byte),
        }
    }
    out.push(b'\'');
}

fn recover(store: &Path, repo: RepoId) -> Result<(), Said> {
    // Before anything is opened: an open can rewrite the header.
    let _ = writeln!(
        io::stderr(),
        "Copy the store directory first: opening a store can rewrite its header."
    );
    host::recover(store, repo).map_err(|failure| format!("deve recover: {}", refusal(failure)))?;
    writeln!(
        io::stdout(),
        "recovered: every derived table was rebuilt from the primary rows. This does not \
         prove the primary tables are whole: a damaged row the rebuild does not read is found \
         only when it is read. If the same error returns, restore a backup."
    )
    .map_err(|e| e.to_string().into_bytes())
}

struct Spawned;

impl host::Hooks for Spawned {
    fn reached(&self, _: host::Point) {}

    fn before_ready(&self) -> io::Result<()> {
        // The launcher may disappear as soon as it gets a hello. Even a
        // dependency that panics on stderr errors must be safe thereafter.
        let null = File::options().write(true).open("/dev/null")?;
        // SAFETY: null owns a live writable fd. Only the dedicated child
        // replaces its process-wide stderr, atomically before serving.
        #[allow(unsafe_code)]
        if unsafe { libc::dup2(null.as_raw_fd(), libc::STDERR_FILENO) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn serve(cfg: host::Config) -> Result<(), Said> {
    let mut env = host::Env::product().map_err(|e| format!("deve host: runtime: {e}"))?;
    let spawned = cfg.spawned;
    if spawned {
        env.pipe = Some(Box::new(io::stdout()));
        env.hooks = Arc::new(Spawned);
    }
    let (store, repo) = (cfg.store.clone(), cfg.repo);
    host::run(cfg, env).map_err(|error| match error {
        // Already reported through the pipe or the local diagnostic writer.
        host::RunError::Start { cause, .. } if spawned || cause.is_some() => Said::new(),
        host::RunError::Start { failure, .. } => {
            let code = failure.code;
            advised(
                format!("deve host: {}", refusal(failure)),
                code,
                &store,
                repo,
            )
        }
        other => format!("deve host: {other}").into_bytes(),
    })
}

fn refusal(error: StartFailure) -> String {
    use std::fmt::Write;
    let mut line = error.code.name().to_owned();
    let detail = error.detail;
    if let Some(found) = detail.found {
        write!(line, " found={found}").unwrap();
    }
    if let (Some(reason), Some(path)) = (detail.reason, detail.path) {
        write!(line, ":{reason:?} {:?}", OsStr::from_bytes(&path.0)).unwrap();
        if let Some(errno) = detail.errno {
            write!(line, " errno={errno}").unwrap();
        }
        if reason == EndpointReason::TooLong {
            write!(
                line,
                " ({} bytes, limit {})",
                path.0.len(),
                endpoint::MAX_PATH_BYTES
            )
            .unwrap();
        }
        #[cfg(target_os = "macos")]
        line.push_str(" (remove ACLs with chmod -N if applicable)");
        #[cfg(target_os = "linux")]
        line.push_str(" (remove ACLs with setfacl -b -k if applicable)");
        line.push_str(" or use --runtime-dir with a private 0700 directory");
    }
    line
}

fn start_error(error: launch::StartError, store: &Path, repo: RepoId) -> Said {
    use launch::StartError::*;
    let (mut said, diagnostic) = match error {
        Failed {
            failure,
            diagnostic,
        } => {
            let code = failure.code;
            (advised(refusal(failure), code, store, repo), diagnostic)
        }
        HostDied { status, diagnostic } => (format!("HostDied: {status}").into_bytes(), diagnostic),
        HostStartTimeout { reason, diagnostic } => (
            format!("HostStartTimeout: {reason:?}").into_bytes(),
            diagnostic,
        ),
        other => return other.to_string().into_bytes(),
    };
    if let Some(text) = diagnostic {
        for part in text.lines() {
            said.extend_from_slice(b"\n  ");
            said.extend_from_slice(part.as_bytes());
        }
    }
    said
}

fn status(cfg: host::Config, deadline: Duration) -> Result<(), Said> {
    let (store, repo) = (cfg.store.clone(), cfg.repo);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let instance = cfg
        .store
        .canonicalize()
        .map(|p| p.into_os_string().into_vec())
        .unwrap_or_default();
    // SAFETY: getuid has no arguments and only reads process state.
    #[allow(unsafe_code)]
    let uid = unsafe { libc::getuid() };
    let mut config = launch::Config::new(cfg.repo, Bytes(instance), uid, deadline);
    config.runtime_dir = cfg.runtime_dir.clone();
    let env = launch::Env {
        child: Box::new(move || launch::host_command(&exe, &cfg)),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            let mut client = launch::start(config, env)
                .await
                .map_err(|error| start_error(error, &store, repo))?;
            let reply = client
                .call(&Call::RepoStatus(Empty {}))
                .await
                .map_err(|e| e.to_string())?;
            let status = match reply {
                Response::Result(Reply::RepoStatus(s)) => s,
                Response::Error(e) => return Err(e.to_string().into()),
                _ => return Err("unexpected repo.status reply".into()),
            };
            let state = match status.state {
                RepoState::Initialized => "initialized",
                RepoState::Uninitialized => "uninitialized",
            };
            let path = String::from_utf8_lossy(&status.instance.0);
            writeln!(
                io::stdout(),
                "repo: {}\ninstance: {}\nstate: {state}\nreadable_versions: {:?}",
                launch::repo_to_hex(status.repo),
                path.replace('\n', "\\n").replace('\r', "\\r"),
                status.readable_versions
            )
            .map_err(|e| e.to_string().into())
        })
}
