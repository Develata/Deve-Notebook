//! One test host per child. Product clients, product restart, real store,
//! real directory. Only the folder clock, events and barriers can differ.
use super::*;
use deve_app::host::{self, Config, Env, Hooks, Point};
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::FileExt,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// The wall clock of the last host, in milliseconds.
const LAST: &str = "last-wall";

// The per-thread callback owns this marker until its thread exits.
struct Lifetime;
impl Drop for Lifetime {
    fn drop(&mut self) {
        send("worker exited");
    }
}

struct Tools {
    base: PathBuf,
    mode: String,
    now: Arc<AtomicU64>,
    release: Arc<std::sync::Mutex<mpsc::Receiver<()>>>,
}

fn send(text: &str) {
    println!("@{text}");
    io::stdout().flush().unwrap();
}

impl Hooks for Tools {
    fn reached(&self, p: Point) {
        if p == Point::Ready {
            send("ready");
        }
        if p == Point::IdleExpired {
            send("expired");
        }
    }

    fn folder_start(&self) {
        let base = self.base.clone();
        let release = self.release.clone();
        let lifetime = (self.mode == "lifetime").then(|| {
            send("worker started");
            Lifetime
        });
        deve_core::folder::probe::observe(move |step| {
            let _ = &lifetime;
            if step == "BetweenLooks" && base.join("rename-now").exists() {
                fs::rename(base.join("notes/a.md"), base.join("notes/renamed.md"))?;
                fs::remove_file(base.join("rename-now"))?;
            }
            if step == "BetweenLooks" && base.join("busy").exists() {
                let mut file = fs::OpenOptions::new()
                    .append(true)
                    .open(base.join("notes/a.md"))?;
                file.write_all(b"x")?;
            }
            if step == "ExportBlock" || step == "ExportMiddle" {
                let save = base.join(format!("save-{step}"));
                if save.exists() {
                    fs::write(base.join("notes/.deve/old/orphan"), fs::read(&save)?)?;
                    fs::remove_file(save)?;
                }
            }
            if step == "Move" || step == "Gap" {
                let save = base.join(format!("save-{step}"));
                if save.exists() {
                    let mut file = fs::File::create(base.join("notes/a.md")).unwrap();
                    file.write_all(&fs::read(&save).unwrap()).unwrap();
                    file.sync_all().unwrap();
                    fs::remove_file(save).unwrap();
                }
            }
            let stop = base.join(step);
            if stop.exists() {
                let how = fs::read_to_string(&stop).unwrap();
                if how == "limit" {
                    return Err(io::Error::other("test bound"));
                }
                // A kill marker belongs to exactly one process. The
                // restarted worker must be able to repeat that step.
                fs::remove_file(&stop).unwrap();
                if how == "fault" {
                    send(step);
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
                send(step);
                if how == "resume" {
                    release.lock().unwrap().recv_timeout(WAIT).unwrap();
                    return Ok(());
                }
                // The parent kills a stopped child. The bound also
                // applies if its pipe still has another owner.
                thread::park_timeout(Duration::from_secs(45));
                std::process::exit(5);
            }
            Ok(())
        });
    }

    fn folder_clock(&self, _: u64) -> u64 {
        if matches!(self.mode.as_str(), "miss" | "fail" | "idle") {
            self.now.load(Ordering::Acquire)
        } else {
            self.now.fetch_add(8_000, Ordering::AcqRel)
        }
    }
    fn folder_events(&self) -> io::Result<bool> {
        match self.mode.as_str() {
            "fail" => Err(io::Error::other("watch limit")),
            "idle" | "miss" | "fast" | "noclock" | "lifetime" => Ok(false),
            _ => Ok(true),
        }
    }
    fn folder_overflow(&self) -> bool {
        self.mode == "miss" && fs::remove_file(self.base.join("overflow")).is_ok()
    }
    fn folder_scan(&self, now: u64) {
        if matches!(self.mode.as_str(), "miss" | "fail" | "idle") {
            send(&format!("scan {now}"));
        }
    }
}

#[test]
#[ignore = "host subprocess launched by this suite"]
fn instrumented_folder_host() {
    let Some(base) = env::var_os("DEVE_TEST_FOLDER_CHILD").map(PathBuf::from) else {
        return;
    };
    println!();
    let mode = env::var("DEVE_TEST_FOLDER_MODE").unwrap();
    let now = Arc::new(AtomicU64::new(0));
    let clock = now.clone();
    let (resume, release) = mpsc::sync_channel(1);
    thread::spawn(move || {
        for value in io::stdin()
            .lock()
            .lines()
            .map_while(Result::ok)
            .take(10_000)
        {
            if value == "release" {
                resume.send(()).unwrap();
                continue;
            }
            if value == "barrier" {
                send("flushed");
                continue;
            }
            let n = value.trim().parse::<u64>().unwrap();
            clock.store(n, Ordering::Release);
            send(&format!("time {n}"));
        }
        std::process::exit(3)
    });
    host::log::install_panic_hook();
    let desc = common::descriptor();
    let repo = deve_ledger::repo_id(&desc.root_key, &desc.nonce);
    let mut cfg = Config::new(base.join("store"), repo, base.join("device"));
    cfg.runtime_dir = Some(base.join("run"));
    let mut env = Env::product().unwrap();
    let wall = env::var("DEVE_TEST_FOLDER_WALL")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    if matches!(mode.as_str(), "idle" | "expire") {
        cfg.spawned = true;
        assert_eq!(cfg.idle, Duration::from_secs(600));
        env.runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        if mode == "idle" {
            // Let ten minutes elapse before the engine can possibly
            // have looked up the binding. The socket is already live.
            let (release, start) = mpsc::sync_channel(1);
            env.engine_scope = Some(Box::new(move |run| {
                start.recv_timeout(WAIT).unwrap();
                run()
            }));
            env.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(601)).await;
                send("past-idle");
                tokio::time::resume();
                release.send(()).unwrap();
            });
        }
    }
    let has_wall = mode != "noclock";
    let last = fs::File::create(base.join(LAST)).unwrap();
    last.write_all_at(&wall.to_le_bytes(), 0).unwrap();
    env.hooks = Arc::new(Tools {
        base,
        mode,
        now: now.clone(),
        release: Arc::new(std::sync::Mutex::new(release)),
    });
    env.clock = Box::new(move || {
        let time = wall + now.load(Ordering::Acquire);
        last.write_all_at(&time.to_le_bytes(), 0).unwrap();
        has_wall.then_some(time)
    });
    if let Err(error) = host::run(cfg, env) {
        eprintln!("instrumented host: {error:?}");
        std::process::exit(4);
    }
}

/// Dropping the handle kills and reaps just this child.
pub(super) struct Child {
    process: Running,
    said: mpsc::Receiver<String>,
}

impl Child {
    pub(super) fn start(f: &Fixture, mode: &str) -> Self {
        Self::after(f, mode, 0)
    }

    // Advance the wall clock across a restart independently of the
    // worker's monotonic clock. A binding without an open query spaces
    // publishes by 30 seconds and keeps old files for ten minutes.
    // A host with a fast clock can have run ahead of the real time, and
    // the next one must not go back behind it.
    pub(super) fn after(f: &Fixture, mode: &str, elapsed: u64) -> Self {
        let real = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let last = fs::read(f.base.path().join(LAST))
            .map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
        Self::at(f, mode, real.max(last) + elapsed)
    }

    pub(super) fn at(f: &Fixture, mode: &str, wall: u64) -> Self {
        let mut cmd = Command::new(env::current_exe().unwrap());
        cmd.args([
            "--include-ignored",
            "--exact",
            "product::child::instrumented_folder_host",
            "--nocapture",
        ])
        .env("DEVE_TEST_FOLDER_CHILD", f.base.path())
        .env("DEVE_TEST_FOLDER_MODE", mode)
        .env("DEVE_TEST_FOLDER_WALL", wall.to_string())
        .stdin(Stdio::piped());
        // SAFETY: only the new host inherits the mask. As in the
        // product entry, it applies before opening a socket or store.
        // Block the stop signal before libtest and the input reader
        // can start. Only the product's sigwait thread should receive
        // it. Each operation before exec is async-signal-safe.
        #[allow(unsafe_code)]
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::umask(0o077);
                let mut mask: libc::sigset_t = std::mem::zeroed();
                if libc::sigemptyset(&mut mask) != 0
                    || libc::sigaddset(&mut mask, libc::SIGTERM) != 0
                    || libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut()) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut process = Running::spawn(cmd);
        let pipe = process.child().stdout.take().unwrap();
        let err = process.child().stderr.take().unwrap();
        let (tell, said) = mpsc::channel();
        let (ready, opened) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Some((_, text)) = line.split_once('@') {
                    if text == "ready" {
                        let _ = ready.try_send(());
                    } else {
                        let _ = tell.send(text.to_owned());
                    }
                }
            }
        });
        thread::spawn(move || {
            let _ = io::copy(&mut BufReader::new(err), &mut io::stderr());
        });
        // Keep notifications from a scan that won the race with Ready.
        opened.recv_timeout(WAIT).expect("host not ready");
        Self { process, said }
    }

    pub(super) fn hear(&self, want: &str) {
        let end = Instant::now() + WAIT;
        for _ in 0..500 {
            let saw = self
                .said
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|err| panic!("{err:?} while waiting for {want}"));
            if saw == want {
                return;
            }
        }
        panic!("never received {want}");
    }

    pub(super) fn terminate(self) {
        super::stop(self.process);
    }

    pub(super) fn expect_barrier(&mut self) {
        writeln!(self.process.child().stdin.as_mut().unwrap(), "barrier").unwrap();
        assert_eq!(self.said.recv_timeout(WAIT).unwrap(), "flushed");
    }

    pub(super) fn flush(&mut self) {
        writeln!(self.process.child().stdin.as_mut().unwrap(), "barrier").unwrap();
        self.hear("flushed");
    }

    #[cfg(target_os = "macos")]
    pub(super) fn release(&mut self) {
        writeln!(self.process.child().stdin.as_mut().unwrap(), "release").unwrap();
    }
    pub(super) fn tick(&mut self, now: u64) {
        writeln!(self.process.child().stdin.as_mut().unwrap(), "{now}").unwrap();
    }

    pub(super) fn arm(&self, f: &Fixture, step: &str, fail: bool) {
        let path = f.base.path();
        fs::write(path.join("arm"), if fail { "fault" } else { "stop" }).unwrap();
        fs::rename(path.join("arm"), path.join(step)).unwrap();
    }
}
