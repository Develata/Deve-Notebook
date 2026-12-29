use super::{Child, Decision, FinalError, Observation, Poll, State, TimeoutReason, step};
use crate::endpoint::{self, SocketName};
use deve_model::{
    RepoId,
    code::Code,
    json,
    wire::{
        Bytes, Call, ClientInfo, EndpointReason, Error, ErrorCode, Hello, IncompatibleDetail,
        IncompatibleReason, MESSAGE_BYTES, PipeEvent, StartFailure,
    },
};
use deve_protocol::{
    client::{Client, Failure, Response},
    limits::HostLimits,
    transport,
};
use std::{
    fs::File,
    future::{pending, poll_fn},
    io::{self, Read},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    pin::pin,
    process::{self, Command, ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    net::{UnixStream, unix::pipe::Receiver},
    time::{Instant, sleep, timeout_at},
};

/// One launch, including all attempts to contact or start a host.
#[derive(Clone)]
pub struct Config {
    /// Private directory containing the device key.
    pub device_dir: PathBuf,
    /// None uses the OS account's default. Only the host creates it.
    pub runtime_dir: Option<PathBuf>,
    /// Total time budget.
    pub deadline: Duration,
    /// Delay between endpoint probes.
    pub poll_interval: Duration,
    /// Delay before the first replacement.
    pub backoff: Duration,
    /// Multiplier applied after each backoff.
    pub growth: u32,
    /// Maximum backoff delay.
    pub max_backoff: Duration,
    /// Maximum time for one connect and upgrade. Only the total deadline bounds opening.
    pub attempt_timeout: Duration,
    /// Client transport limits.
    pub limits: HostLimits,
    /// Expected peer UID.
    pub uid: u32,
    /// Repository, public creation material, version and capabilities.
    pub hello: Hello<'static>,
}

impl Config {
    /// A v1 client with the polling and transport limits that part 9 keeps
    /// (`docs/work/2-p6-9.md`, section 4).
    pub fn new(
        repo: RepoId,
        instance: Bytes,
        device_dir: PathBuf,
        uid: u32,
        deadline: Duration,
    ) -> Self {
        Self {
            device_dir,
            uid,
            deadline,
            runtime_dir: None,
            poll_interval: Duration::from_millis(50),
            backoff: Duration::from_millis(100),
            growth: 2,
            max_backoff: Duration::from_secs(2),
            attempt_timeout: Duration::from_secs(5),
            limits: HostLimits::default(),
            hello: Hello {
                repo,
                instance,
                descriptor: None,
                version: 1,
                client: ClientInfo {
                    name: "deve".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                },
                required_capabilities: Default::default(),
            },
        }
    }
}

/// Process entry supplied by the caller.
pub struct Env {
    /// Build the detached host command, including its arguments.
    pub child: Box<dyn FnMut() -> Command>,
}

/// Terminal result of a failed start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The endpoint answered but cannot be used.
    #[error("host rejected: {0:?}")]
    Final(FinalError),
    /// The host takes no such client, and says what it takes.
    #[error("host rejected: {0:?}")]
    Incompatible(IncompatibleDetail),
    /// Full structured startup refusal.
    #[error("host start failed: {failure:?}")]
    Failed {
        /// Complete pipe report.
        failure: StartFailure,
        /// Last 4 KiB of this attempt's standard error, if any.
        diagnostic: Option<String>,
    },
    /// An exclusive opener elsewhere holds this store.
    #[error("StoreLocked")]
    StoreLocked,
    /// No successful hello in time.
    #[error("HostStartTimeout: {reason:?}")]
    HostStartTimeout {
        /// Last progress under the shared deadline.
        reason: TimeoutReason,
        /// Last 4 KiB of this attempt's standard error, if any.
        diagnostic: Option<String>,
    },
    /// Two consecutive unexpected exits.
    #[error("HostDied: {status}")]
    HostDied {
        /// Last unexpected exit.
        status: ExitStatus,
        /// Last 4 KiB of this attempt's standard error, if any.
        diagnostic: Option<String>,
    },
    /// Local I/O or an unusable protocol response.
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Connection = Client<UnixStream>;

/// What a host answered to a hello, beside what is decided on.
enum Answer {
    Hello(Box<Connection>),
    Incompatible(IncompatibleDetail),
    Refused(StartFailure),
}

async fn hello(
    mut client: Connection,
    config: &Config,
    answer: &mut Option<Answer>,
) -> Result<Poll, Failure> {
    match client.call(&Call::Hello(config.hello.clone())).await? {
        Response::Result(_) => {
            *answer = Some(Answer::Hello(Box::new(client)));
            Ok(Poll::HelloByDeadline)
        }
        Response::Error(Error::OpenFailed(failure)) => {
            *answer = Some(Answer::Refused(failure));
            Ok(Poll::Final(FinalError::Repository))
        }
        // This instance is stopping. A new greeting can open it again.
        Response::Error(Error::StoreStopped(stop)) => Ok(match stop.cause {
            ErrorCode::StoreCorrupt => Poll::StoreDamaged,
            _ => Poll::Disconnected,
        }),
        Response::Error(Error::IncompatibleClient(detail)) => {
            let error = match detail.reason {
                IncompatibleReason::Version(_) => FinalError::Version,
                IncompatibleReason::Capability(_) => FinalError::Capability,
            };
            *answer = Some(Answer::Incompatible(detail));
            Ok(Poll::Final(error))
        }
        Response::Error(_) => Err(Failure::Protocol),
    }
}

async fn probe(
    config: &Config,
    dir: &Path,
    attempt: Instant,
    deadline: Instant,
    answer: &mut Option<Answer>,
) -> Result<Option<Poll>, StartError> {
    let Ok(name) = SocketName::new(&config.device_dir) else {
        // The child supplies the precise diagnosis of an unusable directory.
        return Ok(Some(Poll::Missing));
    };
    let path = match endpoint::socket_path(dir, &name) {
        Ok(path) => path,
        // The default directory's parent may not exist until spawn.
        Err(e)
            if matches!(
                e.reason,
                EndpointReason::Missing | EndpointReason::NotADirectory
            ) =>
        {
            return Ok(Some(Poll::Missing));
        }
        Err(e) => {
            return Err(StartError::Failed {
                failure: e.into(),
                diagnostic: None,
            });
        }
    };
    let Ok(connected) = timeout_at(attempt, UnixStream::connect(path)).await else {
        return Ok(None);
    };
    let stream = match connected {
        Ok(stream) => stream,
        Err(e) => {
            return match e.raw_os_error() {
                Some(libc::ENOENT | libc::ENOTDIR) => Ok(Some(Poll::Missing)),
                Some(libc::ECONNREFUSED) => Ok(Some(Poll::Refused)),
                Some(libc::ECONNRESET | libc::ECONNABORTED) => Ok(Some(Poll::Disconnected)),
                Some(libc::EACCES) => Err(StartError::Failed {
                    failure: endpoint::Refusal::io(dir, e).into(),
                    diagnostic: None,
                }),
                _ => Err(e.into()),
            };
        }
    };
    let peer = match stream.peer_cred() {
        Ok(peer) => peer,
        // On macOS the inline 503 can close the socket before LOCAL_PEERPID.
        // Don't send, trust a reply or infer that the host needs replacing.
        Err(e) if e.kind() == io::ErrorKind::NotConnected => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if peer.uid() != config.uid {
        return Ok(Some(Poll::Final(FinalError::Peer)));
    }
    use transport::Error as Transport;
    let h = &config.hello;
    let Ok(upgrade) = timeout_at(
        attempt,
        Client::connect(stream, &config.limits, h.repo, h.instance.clone()),
    )
    .await
    else {
        return Ok(None);
    };
    let result = match upgrade {
        Ok(client) => timeout_at(deadline, hello(client, config, answer))
            .await
            .map_err(|_| StartError::HostStartTimeout {
                reason: TimeoutReason::Opening,
                diagnostic: None,
            })?,
        Err(failure) => Err(failure),
    };
    Ok(Some(match result {
        Ok(result) => result,
        Err(Failure::Identity) => Poll::Final(FinalError::Repository),
        // It answers, and speaks another version of the protocol (P6: final).
        Err(Failure::Transport(Transport::Subprotocol)) => Poll::Final(FinalError::Version),
        Err(Failure::Transport(Transport::Busy)) => Poll::ConnectionLimit,
        Err(Failure::Transport(Transport::Timeout(_))) => return Ok(None),
        Err(Failure::Transport(Transport::PeerClosed { reason, .. }))
            if reason == ErrorCode::StoreCorrupt.name() =>
        {
            Poll::StoreDamaged
        }
        Err(Failure::Transport(
            Transport::Closed | Transport::PeerClosed { .. } | Transport::Socket(_),
        )) => Poll::Disconnected,
        Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e).into()),
    }))
}

#[derive(Default)]
struct Reports {
    latest: Option<PipeEvent>,
    line: Vec<u8>,
}

impl Reports {
    // Take one chunk, and give its length: nothing if none is there now, and 0 at the end.
    // A partial line survives WouldBlock. Discard an oversized line through its newline,
    // without retaining an unbounded buffer.
    fn take(
        &mut self,
        mut read: impl FnMut(&mut [u8]) -> io::Result<usize>,
    ) -> io::Result<Option<usize>> {
        let mut buffer = [0; 4096];
        let n = loop {
            match read(&mut buffer) {
                Ok(n) => break n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        };
        for &byte in &buffer[..n] {
            if byte == b'\n' {
                if self.line.len() <= MESSAGE_BYTES
                    && let Ok(text) = str::from_utf8(&self.line)
                    && let Ok(line) = json::pipe(text)
                {
                    self.latest = Some(line.event);
                }
                self.line.clear();
            } else if self.line.len() <= MESSAGE_BYTES {
                self.line.push(byte);
            }
        }
        Ok(Some(n))
    }
}

const TAIL: usize = 4096;

// Keep the last attempt's tail through the mandatory post-exit poll. Stderr
// activity never completes a wake, even on EOF or a read error.
#[derive(Default)]
struct Diagnostics {
    pipe: Option<Receiver>,
    bytes: std::collections::VecDeque<u8>,
}

impl Diagnostics {
    fn append(&mut self, chunk: &[u8]) {
        self.bytes
            .drain(..(self.bytes.len() + chunk.len()).saturating_sub(TAIL));
        self.bytes.extend(chunk);
    }

    async fn watch(&mut self, activity: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        let mut activity = pin!(activity);
        poll_fn(|cx| {
            if let std::task::Poll::Ready(result) = activity.as_mut().poll(cx) {
                return std::task::Poll::Ready(result);
            }
            if let Some(pipe) = &self.pipe
                && pipe.poll_read_ready(cx).is_ready()
            {
                // One chunk per poll so even a continuous writer cannot starve
                // the deadline, exit check, hello or readiness report.
                let mut buf = [0; TAIL];
                match pipe.try_read(&mut buf) {
                    Ok(0) => self.pipe = None,
                    Ok(n) => self.append(&buf[..n]),
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => self.pipe = None,
                }
                cx.waker().wake_by_ref();
            }
            std::task::Poll::Pending
        })
        .await
    }

    fn finish(&mut self) -> Option<String> {
        // A report can beat the reactor notification for an earlier write on
        // fd 2. Snapshot bytes already queued, never wait for a writer or EOF.
        if let Some(pipe) = self.pipe.take()
            && let Ok(fd) = pipe.into_nonblocking_fd()
        {
            use std::os::fd::AsRawFd;
            let mut available: libc::c_int = 0;
            // SAFETY: fd owns a live pipe and FIONREAD writes one int.
            #[allow(unsafe_code)]
            unsafe {
                libc::ioctl(fd.as_raw_fd(), libc::FIONREAD, &mut available);
            }
            let mut file = File::from(fd).take(available.max(0) as u64);
            let mut buf = [0; TAIL];
            while let Ok(n @ 1..) = file.read(&mut buf) {
                self.append(&buf[..n]);
            }
        }
        if self.bytes.is_empty() {
            return None;
        }
        let mut text = String::from_utf8_lossy(self.bytes.make_contiguous()).into_owned();
        if text.len() > TAIL {
            text.drain(..text.ceil_char_boundary(text.len() - TAIL));
        }
        Some(text)
    }
}

/// How long a host that reported its failure is given to exit. It exits at
/// once; one still running after this is left to run.
const REAP: Duration = Duration::from_secs(1);

struct Attempt {
    process: process::Child,
    exit: Option<ExitStatus>,
    pipe: Option<Receiver>,
    reports: Reports,
}

impl Attempt {
    // An exit normally wakes the pipe. After EOF there is no descriptor to
    // wait on, so bound the time to the next try_wait even during a slow hello.
    async fn wake(slot: Option<&mut Self>) -> io::Result<()> {
        let Some(child) = slot else {
            return pending().await;
        };
        if let Some(pipe) = &child.pipe {
            return pipe.readable().await;
        }
        while child.exit.is_none() {
            sleep(Duration::from_millis(10)).await;
            child.exit = child.process.try_wait()?;
        }
        Ok(())
    }

    async fn exited(&mut self) -> io::Result<()> {
        while self.process.try_wait()?.is_none() {
            sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }

    fn spawn(mut command: Command, diagnostics: &mut Diagnostics) -> io::Result<Self> {
        command
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped());
        // SAFETY: after fork, only call async-signal-safe setsid and read errno.
        #[allow(unsafe_code)]
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut process = command.spawn()?;
        let stderr = process.stderr.take().expect("piped stderr");
        diagnostics.bytes.clear();
        diagnostics.pipe = Some(Receiver::from_owned_fd(stderr.into())?);
        let stdout = process.stdout.take().expect("piped stdout");
        Ok(Self {
            process,
            exit: None,
            pipe: Some(Receiver::from_owned_fd(stdout.into())?),
            reports: Reports::default(),
        })
    }

    fn observe(slot: &mut Option<Self>) -> io::Result<Child> {
        let Some(child) = slot else {
            return Ok(Child::None);
        };
        let status = match child.exit {
            Some(status) => Some(status),
            None => child.process.try_wait()?,
        };
        if let Some(status) = status {
            let mut exited = slot.take().unwrap();
            // try_wait can beat the reactor's first readiness notification.
            // Read the actual nonblocking fd before delivering this exit once.
            if let Some(pipe) = exited.pipe.take() {
                let mut file = File::from(pipe.into_nonblocking_fd()?);
                while let Some(1..) = exited.reports.take(|buf| file.read(buf))? {}
            }
            return Ok(Child::Reaped(status, exited.reports.latest));
        }
        // One chunk, so that a child which never stops writing cannot keep the launcher from
        // its deadline or from another host. The pipe stays ready while it has more.
        if let Some(pipe) = &child.pipe
            && child.reports.take(|buf| pipe.try_read(buf))? == Some(0)
        {
            child.pipe = None;
        }
        Ok(Child::Alive(child.reports.latest.clone()))
    }
}

async fn poll_endpoint(
    config: &Config,
    dir: &Path,
    deadline: Instant,
) -> Result<(Option<Poll>, Option<Answer>), StartError> {
    let now = Instant::now();
    if now < deadline {
        let end = deadline.min(now + config.attempt_timeout);
        let mut answer = None;
        let result = probe(config, dir, end, deadline, &mut answer).await?;
        return Ok((result, answer));
    }
    Ok((None, None))
}

/// Connect or start a detached host on the caller's current-thread runtime.
/// Dropping a live attempt closes both read ends without stopping the host.
pub async fn start(config: Config, env: Env) -> Result<Connection, StartError> {
    start_after(config, env, &mut false).await
}

/// [`start`], which also says whether a host that was about to end had found the store
/// damaged.
pub async fn start_after(
    config: Config,
    mut env: Env,
    damaged: &mut bool,
) -> Result<Connection, StartError> {
    let deadline = Instant::now() + config.deadline;
    let dir = match &config.runtime_dir {
        Some(dir) => dir.clone(),
        None => endpoint::default_directory()?,
    };
    if config.hello.instance.0.is_empty() {
        return Err(StartError::Failed {
            failure: StartFailure::new(Code::StoreMissing),
            diagnostic: None,
        });
    }
    let mut state = State::default();
    let mut child = None;
    let mut diagnostics = Diagnostics::default();
    let mut backoff_until = Instant::now();
    let mut delay = config.backoff.min(config.max_backoff);
    let mut request = pin!(poll_endpoint(&config, &dir, deadline));
    loop {
        // Check the endpoint first on a simultaneous wake. Keep an in-flight
        // hello across progress lines instead of dropping a live connection.
        let response = {
            let mut activity = pin!(diagnostics.watch(Attempt::wake(child.as_mut())));
            poll_fn(|cx| {
                if let std::task::Poll::Ready(result) = request.as_mut().poll(cx) {
                    return std::task::Poll::Ready(result.map(Some));
                }
                activity
                    .as_mut()
                    .poll(cx)
                    .map(|r| r.map(|()| None).map_err(StartError::Io))
            })
            .await?
        };
        let in_flight = response.is_none();
        let (poll, answer) = response.unwrap_or_default();
        *damaged |= poll == Some(Poll::StoreDamaged);
        let observed = Attempt::observe(&mut child)?;
        let now = Instant::now();
        let (next, decision) = step(
            state,
            Observation {
                poll,
                child: observed,
                deadline: now >= deadline,
                backoff_running: now < backoff_until,
            },
        );
        state = next;
        match decision {
            Decision::Done => match answer {
                Some(Answer::Hello(client)) => return Ok(*client),
                _ => unreachable!("checked hello"),
            },
            Decision::Final(error) => {
                return Err(match answer {
                    Some(Answer::Incompatible(detail)) => StartError::Incompatible(detail),
                    Some(Answer::Refused(failure)) if failure.code == Code::StoreLocked => {
                        StartError::StoreLocked
                    }
                    Some(Answer::Refused(failure)) => StartError::Failed {
                        failure,
                        diagnostic: None,
                    },
                    _ => StartError::Final(error),
                });
            }
            Decision::Failed(failure) => {
                // A caller that stays must keep no zombie of the host it
                // started. What it wrote on the way out is still read.
                if let Some(child) = child.as_mut() {
                    let until = deadline.min(Instant::now() + REAP);
                    let _ = timeout_at(until, diagnostics.watch(child.exited())).await;
                }
                return Err(StartError::Failed {
                    failure,
                    diagnostic: diagnostics.finish(),
                });
            }
            Decision::DeviceLocked => {
                return Err(StartError::Failed {
                    failure: StartFailure::new(Code::DeviceLocked),
                    diagnostic: Some(format!(
                        "device directory {:?} is locked but no process answered in runtime directory {:?}",
                        config.device_dir, dir
                    )),
                });
            }
            Decision::HostStartTimeout(reason) => {
                return Err(StartError::HostStartTimeout {
                    reason,
                    diagnostic: diagnostics.finish(),
                });
            }
            Decision::HostDied(status) => {
                return Err(StartError::HostDied {
                    status,
                    diagnostic: diagnostics.finish(),
                });
            }
            Decision::Spawn => {
                child = Some(Attempt::spawn((env.child)(), &mut diagnostics)?);
            }
            Decision::StartBackoff => {
                backoff_until = now + delay;
                delay = delay.saturating_mul(config.growth).min(config.max_backoff);
                if in_flight {
                    continue;
                }
            }
            Decision::Poll if in_flight => continue,
            Decision::Poll => {}
        }
        request.set(poll_endpoint(&config, &dir, deadline));
        if decision != Decision::Spawn {
            let mut wake = deadline.min(now + config.poll_interval);
            if now < backoff_until {
                wake = wake.min(backoff_until);
            }
            if let Ok(ready) =
                timeout_at(wake, diagnostics.watch(Attempt::wake(child.as_mut()))).await
            {
                ready?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// However much a child has said, one look at it takes one piece. So a child that never
    /// stops keeps nobody from the clock, however fast it is.
    #[test]
    fn a_look_at_a_child_takes_one_piece() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime.unwrap().block_on(async {
            let (said, mut says) = io::pipe().unwrap();
            says.write_all(&[b'\n'; 3 * 4096]).unwrap();
            let mut slot = Some(Attempt {
                process: Command::new("/bin/sleep").arg("60").spawn().unwrap(),
                exit: None,
                pipe: Some(Receiver::from_owned_fd(said.into()).unwrap()),
                reports: Reports::default(),
            });
            Attempt::wake(slot.as_mut()).await.unwrap();
            let looked = Attempt::observe(&mut slot);
            let mut child = slot.unwrap();
            child.process.kill().unwrap();
            child.process.wait().unwrap();
            assert!(matches!(looked, Ok(Child::Alive(None))));
            let left = child.pipe.unwrap().try_read(&mut [0; 4 * 4096]);
            assert_eq!(left.unwrap(), 2 * 4096);
        });
    }
}
