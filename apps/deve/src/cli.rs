use clap::{Arg, ArgAction, ArgMatches, Command, value_parser};
use deve_app::{endpoint, host, launch};
use deve_model::{
    RepoId,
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
    process::{self, ExitCode},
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

fn hex(repo: RepoId) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in repo.0 {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

fn target(name: &'static str) -> Command {
    let dir = |key: &'static str| {
        Arg::new(key)
            .long(key)
            .value_name("DIR")
            .value_parser(value_parser!(PathBuf))
    };
    Command::new(name)
        .arg(dir("store").required(true))
        .arg(
            Arg::new("repo")
                .long("repo")
                .value_name("HEX")
                .value_parser(pin)
                .required(true),
        )
        .arg(dir("device-dir").required(true))
        .arg(dir("runtime-dir"))
}

enum Action {
    Host(host::Config),
    Status(host::Config, Duration),
    Recover,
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
        .subcommand(Command::new("recover").about("Reserved for part 8"))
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
        ("recover", _) => Action::Recover,
        _ => unreachable!(),
    }
}

pub fn run() -> ExitCode {
    let result = match parse() {
        Action::Host(cfg) => serve(cfg),
        Action::Status(cfg, deadline) => status(cfg, deadline),
        Action::Recover => {
            let _ = writeln!(io::stderr(), "deve recover is built in part 8");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if !message.is_empty() {
                let _ = writeln!(io::stderr(), "{message}");
            }
            ExitCode::FAILURE
        }
    }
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

fn serve(cfg: host::Config) -> Result<(), String> {
    let mut env = host::Env::product().map_err(|e| format!("deve host: runtime: {e}"))?;
    let spawned = cfg.spawned;
    if spawned {
        env.pipe = Some(Box::new(io::stdout()));
        env.hooks = Arc::new(Spawned);
    }
    host::run(cfg, env).map_err(|error| match error {
        // Already reported through the pipe or the local diagnostic writer.
        host::RunError::Start { cause, .. } if spawned || cause.is_some() => String::new(),
        host::RunError::Start { failure, .. } => format!("deve host: {}", refusal(failure)),
        other => format!("deve host: {other}"),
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

fn start_error(error: launch::StartError) -> String {
    use launch::StartError::*;
    let (mut line, diagnostic) = match error {
        Failed {
            failure,
            diagnostic,
        } => (refusal(failure), diagnostic),
        HostDied { status, diagnostic } => (format!("HostDied: {status}"), diagnostic),
        HostStartTimeout { reason, diagnostic } => {
            (format!("HostStartTimeout: {reason:?}"), diagnostic)
        }
        other => return other.to_string(),
    };
    if let Some(text) = diagnostic {
        for part in text.lines() {
            line.push_str("\n  ");
            line.push_str(part);
        }
    }
    line
}

/// The one place that builds the argv of a host this process starts. It reads
/// only the host's own `Config`, which holds paths, the repository pin and, for
/// `init` alone, the public descriptor (root *public* key and nonce): no seed,
/// passphrase, card or token ever reaches an argument (D5).
fn host_command(exe: &Path, cfg: &host::Config) -> process::Command {
    let mut cmd = process::Command::new(exe);
    cmd.args(["host", "--spawned", "--store"])
        .arg(&cfg.store)
        .arg("--repo")
        .arg(hex(cfg.repo))
        .arg("--device-dir")
        .arg(&cfg.device_dir);
    if let Some(dir) = &cfg.runtime_dir {
        cmd.arg("--runtime-dir").arg(dir);
    }
    if let Some(descriptor) = &cfg.descriptor {
        cmd.arg("--descriptor")
            .arg(launch::descriptor_to_hex(descriptor));
    }
    cmd
}

fn status(cfg: host::Config, deadline: Duration) -> Result<(), String> {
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
        child: Box::new(move || host_command(&exe, &cfg)),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            let mut client = launch::start(config, env).await.map_err(start_error)?;
            let reply = client
                .call(&Call::RepoStatus(Empty {}))
                .await
                .map_err(|e| e.to_string())?;
            let status = match reply {
                Response::Result(Reply::RepoStatus(s)) => s,
                Response::Error(e) => return Err(e.to_string()),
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
                hex(status.repo),
                path.replace('\n', "\\n").replace('\r', "\\r"),
                status.readable_versions
            )
            .map_err(|e| e.to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_ledger::Descriptor;
    use deve_model::SignerKey;
    use std::ffi::OsString;

    /// The whole argv of a host that `init` starts is pinned: paths, the pin,
    /// and a descriptor that is the root's public key then the nonce, nothing
    /// else. `Config` has no field for a seed, a passphrase or a card, so a
    /// secret cannot reach the builder; a new argument fails this equality.
    #[test]
    fn host_argv_holds_only_public_values() {
        let descriptor = Descriptor {
            root_key: SignerKey([0xab; 32]),
            nonce: [0xcd; 16],
        };
        let mut cfg = host::Config::new(
            PathBuf::from("/store"),
            RepoId([0x11; 32]),
            PathBuf::from("/device"),
        );
        cfg.runtime_dir = Some(PathBuf::from("/runtime"));
        let argv = |cfg: &host::Config| -> (OsString, Vec<OsString>) {
            let command = host_command(Path::new("/bin/deve"), cfg);
            (
                command.get_program().to_owned(),
                command.get_args().map(OsString::from).collect(),
            )
        };
        let text = |s: &str| OsString::from(s);
        let mut expected = vec![
            text("host"),
            text("--spawned"),
            text("--store"),
            text("/store"),
            text("--repo"),
            text(&"11".repeat(32)),
            text("--device-dir"),
            text("/device"),
            text("--runtime-dir"),
            text("/runtime"),
        ];
        // The branch `status` takes: no descriptor, so no such argument.
        let (program, args) = argv(&cfg);
        assert_eq!(program, "/bin/deve");
        assert_eq!(args, expected);
        // The branch `init` takes: the two public values and nothing more.
        cfg.descriptor = Some(descriptor);
        expected.extend([
            text("--descriptor"),
            text(&format!("{}{}", "ab".repeat(32), "cd".repeat(16))),
        ]);
        assert_eq!(argv(&cfg).1, expected);
    }
}
