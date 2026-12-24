//! A host in a process of its own, which stops for good at a point of a commit and is
//! killed there.

use super::{Fixture, Running, WAIT, descriptor};
use deve_app::host::{self, Config, Env, Hooks, Point, Stop};
use deve_ledger::store::{CrashEvent, with_crash_observer};
use std::{
    cell::Cell,
    env, fs,
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    process::{self, Command as Process, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tokio::sync::oneshot;

const CHILD: &str = "DEVE_KILL_HOST";
const BARRIER: &str = "DEVE_KILL_AT";

/// Where the child's engine thread stops for good, once armed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Barrier {
    Never,
    /// Before the commit call.
    BeforeCommit,
    /// The commit is durable and nothing has been answered.
    AfterCommit,
    /// The nth barrier from the start of the commit call.
    Inside(u32),
}

impl Barrier {
    fn encode(self) -> String {
        match self {
            Self::Never => "never".into(),
            Self::BeforeCommit => "before".into(),
            Self::AfterCommit => "after".into(),
            Self::Inside(n) => n.to_string(),
        }
    }

    fn decode(text: &str) -> Self {
        match text {
            "never" => Self::Never,
            "before" => Self::BeforeCommit,
            "after" => Self::AfterCommit,
            n => Self::Inside(n.parse().unwrap()),
        }
    }
}

/// Says on the pipe that the host is ready.
struct SaysReady;
impl Hooks for SaysReady {
    fn reached(&self, point: Point) {
        if point == Point::Ready {
            println!("@ready");
        }
    }
}

/// The body of the test `killed_host_child`, which each suite with such a host has.
pub fn child() {
    let Some(dir) = env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    // Nothing outlives its test. The parent holds this pipe open, and a parent
    // that hangs is bounded too.
    thread::spawn(|| {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        process::exit(3)
    });
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(120));
        process::exit(4)
    });
    println!(); // end libtest's own line
    host::log::install_panic_hook();
    let barrier = Barrier::decode(&env::var(BARRIER).unwrap());
    let repo = deve_ledger::repo_id(&descriptor().root_key, &descriptor().nonce);
    let mut config = Config::new(dir.join("store"), repo, dir.join("device"));
    config.runtime_dir = Some(dir.join("run"));
    let mut env = Env::product().unwrap();
    // Signals are for a process with no thread of its own yet; this one is
    // only ever killed.
    let (_running, stop) = oneshot::channel();
    env.stop = Stop::Channel(stop);
    env.hooks = Arc::new(SaysReady);
    let armed = dir.join("arm");
    env.engine_scope = Some(Box::new(move |run| {
        let committing = Cell::new(false);
        let steps = Cell::new(0);
        let observer = move |event| {
            let CrashEvent::Barrier {
                site, phase, cut, ..
            } = event
            else {
                return;
            };
            if !armed.exists() {
                return;
            }
            let here = match barrier {
                Barrier::Never => false,
                Barrier::BeforeCommit => (site, phase) == ("commit", "before"),
                Barrier::AfterCommit => (site, phase) == ("commit", "after"),
                Barrier::Inside(n) => {
                    committing.set(committing.get() || (site, phase) == ("commit", "before"));
                    committing.get() && steps.replace(steps.get() + 1) == n
                }
            };
            if here {
                println!("@{site} {phase} {cut:?}");
                io::stdout().flush().unwrap();
                loop {
                    thread::park();
                }
            }
        };
        with_crash_observer(observer, false, run)
    }));
    host::run(config, env).unwrap();
}

/// The fixture's host in a process of its own. Dropping it kills it.
pub struct Doomed {
    _running: Running,
    said: mpsc::Receiver<String>,
}

impl Doomed {
    pub fn start(f: &Fixture, barrier: Barrier) -> Self {
        let mut command = Process::new(env::current_exe().unwrap());
        command
            .args(["--ignored", "--exact", "killed_host_child", "--nocapture"])
            .env(CHILD, f.base.path())
            .env(BARRIER, barrier.encode())
            .stdin(Stdio::piped());
        let mut running = Running::spawn(command);
        let out = running.child().stdout.take().unwrap();
        let err = running.child().stderr.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("host: {line}");
            }
        });
        let (says, said) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((_, words)) = line.split_once('@') {
                    let _ = says.send(words.to_owned());
                }
            }
        });
        let doomed = Self {
            _running: running,
            said,
        };
        assert_eq!(doomed.said(), "ready");
        doomed
    }

    pub fn said(&self) -> String {
        self.said.recv_timeout(WAIT).expect("the host's word")
    }
}

/// From now on the child stops at its barrier.
pub fn arm(f: &Fixture) {
    fs::write(f.base.path().join("arm"), []).unwrap();
}
