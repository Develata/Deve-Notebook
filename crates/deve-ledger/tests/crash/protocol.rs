use crate::{cases, support};
use deve_ledger::store::{CrashContent, CrashCut, CrashEvent, Limits, with_crash_observer};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const TOKEN: &str = "DEVE_CRASH_TOKEN";
const CASE: &str = "DEVE_CRASH_CASE";
const PATH: &str = "DEVE_CRASH_PATH";
const PLAN: &str = "DEVE_CRASH_PLAN";
const INPUT: &str = "DEVE_CRASH_INPUT";
const QUICK: &str = "DEVE_CRASH_QUICK";
const TIMEOUT: Duration = Duration::from_secs(90);
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(0);

pub fn exchange(line: &str) {
    let token = std::env::var(TOKEN).unwrap();
    let mut stdout = std::io::stdout().lock();
    // libtest may print the test name without a trailing newline.
    writeln!(stdout, "\n{token} {line}").unwrap();
    stdout.flush().unwrap();
    drop(stdout);
    let mut ack = String::new();
    std::io::stdin().read_line(&mut ack).unwrap();
    assert_eq!(ack.trim_end(), token, "acknowledgement for {line}");
}

fn encode(event: CrashEvent) -> String {
    match event {
        CrashEvent::Begin(n) => format!("begin {n}"),
        CrashEvent::Content(n, content, clock) => {
            let clock = clock.map_or_else(|| "-".into(), |time| time.to_string());
            let content = match content {
                CrashContent::Meta => "meta".to_string(),
                CrashContent::Frames { start, end } => format!("frames {start} {end}"),
                CrashContent::Request(key) => format!("request {}", support::hex(&key.bytes())),
                CrashContent::Record(key) => format!("record {}", support::hex(&key.bytes())),
                CrashContent::Raise(limits) => format!(
                    "raise {} {} {}",
                    limits.events, limits.chars, limits.parent_links
                ),
                CrashContent::Folder => "folder".to_string(),
                CrashContent::Rebuild => "rebuild".to_string(),
            };
            format!("content {n} {clock} {content}")
        }
        CrashEvent::Committed(n) => format!("committed {n}"),
        CrashEvent::Ended(n) => format!("ended {n}"),
        CrashEvent::Barrier {
            site,
            phase,
            ordinal,
            cut,
        } => {
            let class = match cut {
                CrashCut::BeforeCommit => "pre",
                CrashCut::DuringCommit => "in",
                CrashCut::Published => "post",
            };
            format!("barrier {site}.{phase}.{ordinal} {class}")
        }
    }
}

#[test]
#[ignore = "subprocess entry"]
fn crash_child() {
    if std::env::var_os(TOKEN).is_none() {
        return;
    }
    let name = std::env::var(CASE).unwrap();
    let input = std::env::var(INPUT).unwrap();
    let path = PathBuf::from(std::env::var_os(PATH).unwrap());
    let quick = std::env::var_os(QUICK).is_some();
    let plan = std::env::var(PLAN).unwrap();
    let scenario = cases::scenario(&name, &input);
    exchange("ready");
    with_crash_observer(
        move |event| {
            let line = encode(event);
            if let Some(barrier) = line.strip_prefix("barrier ")
                && plan != "*"
            {
                let (site, class) = barrier.split_once(' ').unwrap();
                let match_publication = plan == "published-sync"
                    && site.starts_with("sync_data.after.")
                    && class == "post";
                if !match_publication && !plan.split(',').any(|name| site == name) {
                    return;
                }
            }
            exchange(&line);
        },
        quick,
        || scenario.child(&path),
    );
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Input {
    Meta,
    Folder,
    Frames(usize, usize),
    Request([u8; 48]),
    Record([u8; 48]),
    Raise(Limits),
    Rebuild,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Content {
    pub step: usize,
    pub input: Input,
    pub time: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Barrier {
    pub name: String,
    pub step: Option<usize>,
    pub transaction: Option<u64>,
    pub cut: CrashCut,
}

#[derive(Default)]
pub struct Progress {
    pub barriers: Vec<Barrier>,
    pub committed: Vec<Content>,
    pub inflight: Option<Content>,
    pub last: String,
    pub step: Option<usize>,
    pub n: u64,
    active: Option<u64>,
    boundary: Option<Boundary>,
}

enum Boundary {
    Committed,
    Ended,
}

impl Progress {
    fn observe(&mut self, line: &str) {
        assert!(
            self.boundary.is_none(),
            "child continued without acknowledgement"
        );
        self.last = line.to_owned();
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let number = |i: usize| fields[i].parse::<u64>().unwrap();
        let index = |i: usize| usize::try_from(number(i)).unwrap();
        match fields.as_slice() {
            ["ready"] => {}
            ["step", _] => {
                assert!(self.active.is_none());
                assert_eq!(index(1), self.step.map_or(0, |step| step + 1));
                self.step = Some(index(1));
            }
            ["begin", _] => {
                assert!(self.active.is_none());
                assert_eq!(number(1), self.n + 1);
                self.n += 1;
                self.active = Some(self.n);
            }
            ["content", _, clock, rest @ ..] => {
                assert_eq!(self.active, Some(number(1)));
                assert!(self.inflight.is_none());
                let input = match rest {
                    ["meta"] => Input::Meta,
                    ["folder"] => Input::Folder,
                    ["frames", _, _] => Input::Frames(index(4), index(5)),
                    ["request", key] => Input::Request(support::unhex_array(key)),
                    ["record", key] => Input::Record(support::unhex_array(key)),
                    ["raise", _, _, _] => Input::Raise(Limits {
                        events: number(4),
                        chars: number(5),
                        parent_links: number(6),
                    }),
                    ["rebuild"] => Input::Rebuild,
                    _ => panic!("invalid content: {line}"),
                };
                self.inflight = Some(Content {
                    step: self.step.unwrap(),
                    input,
                    time: (*clock != "-").then(|| number(2)),
                });
            }
            ["committed", _] => {
                assert_eq!(self.active, Some(number(1)));
                assert!(self.inflight.is_some());
                self.boundary = Some(Boundary::Committed);
            }
            ["ended", _] => {
                assert_eq!(self.active, Some(number(1)));
                assert!(self.inflight.is_none());
                self.boundary = Some(Boundary::Ended);
            }
            ["barrier", name, cut] => {
                let cut = match *cut {
                    "pre" => CrashCut::BeforeCommit,
                    "in" => CrashCut::DuringCommit,
                    "post" => CrashCut::Published,
                    _ => panic!("invalid barrier: {line}"),
                };
                self.barriers.push(Barrier {
                    name: (*name).into(),
                    step: self.step,
                    transaction: self.active,
                    cut,
                });
            }
            _ => panic!("invalid protocol line: {line}"),
        }
    }

    fn acknowledged(&mut self) {
        if let Some(boundary) = self.boundary.take() {
            self.active = None;
            if matches!(boundary, Boundary::Committed) {
                self.committed.push(self.inflight.take().unwrap());
            }
        }
    }
}

pub struct Process {
    child: Child,
    pipe: ChildStdin,
    lines: Receiver<String>,
    reader: Option<thread::JoinHandle<()>>,
    token: String,
    case: String,
    started: Instant,
    pub progress: Progress,
}

impl Process {
    pub fn start(name: &str, input: &str, path: &Path, plan: &str, quick: bool) -> Self {
        let token = format!(
            "deve-crash-{}-{}",
            std::process::id(),
            NEXT_TOKEN.fetch_add(1, Relaxed)
        );
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "protocol::crash_child",
                "--ignored",
                "--nocapture",
            ])
            .env(TOKEN, &token)
            .env(CASE, name)
            .env(INPUT, input)
            .env(PATH, path)
            .env(PLAN, plan)
            .env_remove(QUICK)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if quick {
            command.env(QUICK, "1");
        }
        let started = Instant::now();
        let mut child = command.spawn().unwrap();
        let pipe = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, lines) = mpsc::channel();
        let prefix = format!("{token} ");
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.unwrap();
                if let Some(line) = line.strip_prefix(&prefix) {
                    if send.send(line.to_owned()).is_err() {
                        break;
                    }
                } else if line.contains("FAILED") {
                    eprintln!("child: {line}");
                }
            }
        });
        Self {
            child,
            pipe,
            lines,
            reader: Some(reader),
            token,
            case: name.to_owned(),
            started,
            progress: Progress::default(),
        }
    }

    fn recv_until(&mut self, deadline: Instant) -> Result<&str, RecvTimeoutError> {
        let line = self
            .lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        self.progress.observe(&line);
        Ok(&self.progress.last)
    }

    pub fn recv(&mut self) -> Option<&str> {
        match self.recv_until(self.started + TIMEOUT) {
            Ok(line) => Some(line),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => panic!("child handshake timeout"),
        }
    }

    pub fn ack(&mut self) {
        writeln!(self.pipe, "{}", self.token).unwrap();
        self.pipe.flush().unwrap();
        self.progress.acknowledged();
    }

    pub fn stop_at(&mut self, wanted: &str) {
        while let Some(line) = self.recv() {
            if line == wanted
                || line
                    .strip_prefix(wanted)
                    .is_some_and(|rest| rest.starts_with(' '))
            {
                return;
            }
            self.ack();
        }
        panic!(
            "child exited before {wanted}; last line {}",
            self.progress.last
        );
    }

    pub fn wait_clean(&mut self) {
        while self.recv().is_some() {
            self.ack();
        }
        let status = self.child.wait().unwrap();
        self.log_elapsed(status);
        assert!(status.success(), "child failed");
    }

    pub fn kill(&mut self) -> i32 {
        self.child.kill().unwrap();
        let status = self.child.wait().unwrap();
        self.log_elapsed(status);
        let signal = status.signal();
        assert_eq!(signal, Some(9), "child did not die from SIGKILL");
        signal.unwrap()
    }

    fn log_elapsed(&self, status: std::process::ExitStatus) {
        eprintln!(
            "crash child {} elapsed={:?} limit={TIMEOUT:?} {status}",
            self.case,
            self.started.elapsed()
        );
    }

    pub fn delay_after_begin(&mut self, n: u64, delay: Duration) -> CrashCut {
        self.stop_at(&format!("begin {n}"));
        let until = Instant::now() + delay;
        self.ack();
        let mut cut = CrashCut::BeforeCommit;
        loop {
            if Instant::now() >= until {
                return cut;
            }
            match self.recv_until(until) {
                Ok(line) if line.starts_with("committed ") || line.starts_with("ended ") => {
                    // Acknowledge neither line here. Keep the kill in the
                    // selected transaction even if the delay outlasted it.
                    let committed = line.starts_with("committed ");
                    thread::sleep(until.saturating_duration_since(Instant::now()));
                    return if committed { CrashCut::Published } else { cut };
                }
                Ok(line) if line.starts_with("content ") => {
                    if Instant::now() >= until {
                        return cut;
                    }
                    cut = CrashCut::DuringCommit;
                    self.ack();
                }
                Ok(line) => panic!("unexpected delayed-kill line {line}"),
                Err(RecvTimeoutError::Timeout) => return cut,
                Err(RecvTimeoutError::Disconnected) => panic!("child exited before timed kill"),
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
