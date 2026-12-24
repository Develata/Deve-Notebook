//! End-to-end server driver checks with virtual time.
mod io_support;
use deve_model::{SignerKey, wire::*};
use deve_protocol::{
    client::{Client, Failure},
    limits::HostLimits,
    server::*,
    transport,
};
use io_support::*;
use serde_json::{Value, json};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt, DuplexStream},
    sync::mpsc,
    task::JoinHandle,
    time::{self, Duration},
};

struct Pair {
    io: DuplexStream,
    tx: Sender,
    jobs: mpsc::Receiver<Job>,
    task: JoinHandle<Result<(), DriverError>>,
    admission: Admission,
}
fn pair(limits: HostLimits, size: usize) -> Pair {
    let (io, other) = io::duplex(size);
    let admission = Admission::new(limits).unwrap();
    let (tx, rx) = channel();
    let (h, jobs) = host();
    let task = tokio::spawn(serve(other, admission.reserve().unwrap(), context(), h, rx));
    Pair {
        io,
        tx,
        jobs,
        task,
        admission,
    }
}
impl Pair {
    async fn upgrade(&mut self) {
        self.io.write_all(HTTP.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        while !buf.ends_with(b"\r\n\r\n") {
            buf.push(self.io.read_u8().await.unwrap());
        }
        assert!(buf.starts_with(b"HTTP/1.1 101 "));
    }
    async fn text(&mut self, s: &str) {
        self.io.write_all(&masked(129, s.as_bytes())).await.unwrap();
    }
    async fn open(&mut self) -> Ticket {
        self.upgrade().await;
        self.text(HELLO).await;
        let Some(Job::Open(t)) = self.jobs.recv().await else {
            panic!()
        };
        t
    }
    async fn ready(&mut self) {
        let t = self.open().await;
        self.tx.send(Completion::Opened(t, None)).unwrap();
        assert_eq!(self.json().await["result"]["version"], 1);
    }
    async fn frame(&mut self, op: u8) -> Vec<u8> {
        assert_eq!(self.io.read_u8().await.unwrap(), 128 | op);
        let len = match self.io.read_u8().await.unwrap() {
            126 => self.io.read_u16().await.unwrap() as usize,
            127 => self.io.read_u64().await.unwrap() as usize,
            n => n as usize,
        };
        let mut buf = vec![0; len];
        self.io.read_exact(&mut buf).await.unwrap();
        buf
    }
    async fn json(&mut self) -> Value {
        serde_json::from_slice(&self.frame(1).await).unwrap()
    }
    async fn close(mut self, code: u16, name: &str) {
        assert_eq!(
            self.frame(8).await,
            [&code.to_be_bytes()[..], name.as_bytes()].concat()
        );
        self.task.await.unwrap().unwrap();
        assert!(self.io.read_u8().await.is_err());
        assert_eq!(self.tx.send(Completion::Halt(None)), Err(SendError::Closed));
    }
    async fn timeout(mut self, kind: &str) {
        let r = self.task.await.unwrap();
        if kind != "write" {
            assert!(self.io.read_u8().await.is_err());
        }
        assert!(
            matches!(r,Err(DriverError::Transport(transport::Error::Timeout(k))) if k==kind),
            "{r:?}"
        );
        assert!(matches!(self.jobs.recv().await, Some(Job::Closed)));
        assert_eq!(self.tx.send(Completion::Halt(None)), Err(SendError::Closed));
    }
}

fn run(f: impl Future<Output = ()>) {
    runtime().block_on(async {
        time::pause();
        time::timeout(Duration::from_secs(180), f).await.unwrap()
    })
}

#[test]
fn upgrade_and_limit() {
    run(async {
        for (offer, status) in [
            ("", "400"),
            ("other", "400"),
            ("other, deve.v1", "101"),
            ("other\r\nSec-WebSocket-Protocol: deve.v1", "101"),
        ] {
            let mut p = pair(HostLimits::default(), 1024);
            let req = if offer.is_empty() {
                HTTP.replace("Sec-WebSocket-Protocol: deve.v1\r\n", "")
            } else {
                HTTP.replace("deve.v1", offer)
            };
            p.io.write_all(req.as_bytes()).await.unwrap();
            let mut buf = vec![];
            while !buf.ends_with(b"\r\n\r\n") {
                buf.push(p.io.read_u8().await.unwrap());
            }
            let headers = String::from_utf8(buf).unwrap().to_lowercase();
            assert!(headers.starts_with(&format!("http/1.1 {status} ")));
            if status == "400" {
                assert!(p.io.read_u8().await.is_err());
                assert!(p.task.await.unwrap().is_err());
            } else {
                assert!(headers.contains("sec-websocket-protocol: deve.v1\r\n"));
                p.tx.send(Completion::Close).unwrap();
                p.close(1001, "").await;
            }
        }
        let mut buf = Vec::new();
        // Write-only sink: the refusal cannot read even one byte.
        reject(&mut buf, &HostLimits::default()).await.unwrap();
        assert_eq!(
            &buf,
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    });
}

#[test]
fn client_upgrade() {
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
    run(async {
        for echo in [None, Some("other"), Some("deve.v1")] {
            let (io, s) = io::duplex(1024);
            let server = tokio::spawn(tokio_tungstenite::accept_hdr_async(
                s,
                move |r: &Request, mut reply: Response| {
                    assert_eq!(r.headers()["Sec-WebSocket-Protocol"], "deve.v1");
                    if let Some(v) = echo {
                        reply
                            .headers_mut()
                            .insert("Sec-WebSocket-Protocol", v.parse().unwrap());
                    }
                    Ok(reply)
                },
            ));
            let client = Client::connect(
                io,
                &HostLimits::default(),
                context().repo,
                context().instance,
            )
            .await;
            assert_eq!(client.is_ok(), echo == Some("deve.v1"));
            let other = matches!(
                client,
                Err(Failure::Transport(transport::Error::Subprotocol))
            );
            assert_eq!(other, echo != Some("deve.v1"));
            server.await.unwrap().unwrap();
        }
        let (io, other) = io::duplex(1024);
        let busy = tokio::spawn(async move {
            reject(other, &HostLimits::default()).await.unwrap();
        });
        let result = Client::connect(
            io,
            &HostLimits::default(),
            context().repo,
            context().instance,
        )
        .await;
        assert!(matches!(
            result,
            Err(Failure::Transport(transport::Error::Busy))
        ));
        busy.await.unwrap();

        // Even a correct 101 must not hide a failed upgrade flush.
        let p = pair(HostLimits::default(), 1024);
        let (read, write) = io::split(p.io);
        let result = Client::connect(
            io::join(read, BrokenFlush(write)),
            &HostLimits::default(),
            context().repo,
            context().instance,
        )
        .await;
        assert!(matches!(
            result,
            Err(Failure::Transport(transport::Error::Socket(_)))
        ));
        assert!(matches!(
            p.task.await.unwrap(),
            Err(DriverError::Transport(_))
        ));
    });
}

struct BrokenFlush(io::WriteHalf<DuplexStream>);
impl io::AsyncWrite for BrokenFlush {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, bytes)
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[test]
fn handshake_and_hello() {
    run(async {
        let limits = HostLimits {
            handshake_ms: 20,
            hello_ms: 30,
            ..Default::default()
        };
        let mut p = pair(limits.clone(), 1024);
        p.io.write_all(b"GET ").await.unwrap();
        p.timeout("handshake").await;
        let (io, _silent) = io::duplex(1024);
        assert!(matches!(
            Client::connect(io, &limits, context().repo, context().instance).await,
            Err(Failure::Transport(transport::Error::Timeout("handshake")))
        ));
        let mut p = pair(limits.clone(), 1024);
        p.upgrade().await;
        p.text(STATUS).await;
        assert_eq!(p.json().await["error"]["message"], "HelloRequired");
        p.timeout("hello").await;
        let mut p = pair(limits, 1024);
        let t = p.open().await;
        time::advance(Duration::from_secs(1)).await;
        p.tx.send(Completion::Opened(t, None)).unwrap();
        p.json().await;
        p.tx.send(Completion::Close).unwrap();
        p.close(1001, "").await;
    });
}

#[test]
fn read_clock() {
    run(async {
        let mut l = HostLimits::default();
        l.wire.read_deadline_ms = 100;
        let mut p = pair(l.clone(), 1024);
        p.ready().await;
        time::advance(Duration::from_secs(1)).await;
        p.io.write_all(&masked(1, b"abc")).await.unwrap();
        p.io.write_all(&masked(137, b"1")).await.unwrap();
        assert_eq!(p.frame(10).await, b"1");
        time::advance(Duration::from_millis(65)).await;
        p.io.write_all(&masked(0, b"def")).await.unwrap();
        p.io.write_all(&masked(137, b"2")).await.unwrap();
        assert_eq!(p.frame(10).await, b"2");
        time::advance(Duration::from_millis(40)).await;
        tokio::task::yield_now().await;
        assert!(p.task.is_finished());
        assert!(p.io.read_u8().await.is_err());
        p.timeout("read").await;

        let mut p = pair(l, 1024);
        p.upgrade().await;
        let mut combined = masked(129, HELLO.as_bytes());
        combined.push(129);
        p.io.write_all(&combined).await.unwrap();
        let Some(Job::Open(t)) = p.jobs.recv().await else {
            panic!()
        };
        time::advance(Duration::from_secs(2)).await;
        p.tx.send(Completion::Opened(t, None)).unwrap();
        p.json().await;
        time::advance(Duration::from_millis(80)).await;
        assert!(!p.task.is_finished());
        p.timeout("read").await;
    });
}

#[test]
fn write_and_assembly_clocks() {
    run(async {
        let mut p = pair(
            HostLimits {
                write_ms: 100,
                ..Default::default()
            },
            256,
        );
        let t = p.open().await;
        p.tx.send(Completion::Opened(t, None)).unwrap();
        p.timeout("write").await;

        let mut p = pair(HostLimits::default(), 1024);
        p.ready().await;
        let size = p.admission.available_payload();
        p.text(&json!({"jsonrpc":"2.0","id":"b","method":"frontier.begin","params":{"digest":"00".repeat(32),"part_count":1,"total_bytes":"4"}}).to_string()).await;
        assert_eq!(p.json().await["result"]["upload_id"], 1);
        assert_eq!(p.admission.available_payload(), size - 4);
        time::advance(Duration::from_secs(61)).await;
        tokio::task::yield_now().await;
        assert_eq!(p.admission.available_payload(), size);
        p.text(r#"{"jsonrpc":"2.0","id":"f","method":"frontier.finish","params":{"upload_id":1}}"#)
            .await;
        assert_eq!(p.json().await["error"]["message"], "UnknownUpload");
        p.tx.send(Completion::Close).unwrap();
        p.close(1001, "").await;
    });
}

#[test]
fn terminal_frames() {
    run(async {
        for (bytes, code, name, error) in [
            (masked(129, b"\xff"), 1007, "", false),
            (vec![129, 0], 1002, "", false),
            (masked(129, br#"{"id":1}"#), 1008, "InvalidCallId", false),
            (
                masked(
                    129,
                    HELLO.replace("\"version\":1", "\"version\":2").as_bytes(),
                ),
                1008,
                "IncompatibleClient",
                true,
            ),
            (
                vec![129, 254, 4, 1, 0, 0, 0, 0],
                1009,
                "MessageTooLarge",
                true,
            ),
        ] {
            let mut l = HostLimits::default();
            l.wire.message_bytes = 1024;
            let mut p = pair(l, 2048);
            p.upgrade().await;
            p.io.write_all(&bytes).await.unwrap();
            if error {
                assert_eq!(p.json().await["error"]["message"], name);
            }
            p.close(code, name).await;
        }
    });
}
fn bind() -> String {
    use deve_model::json::{Encode, Outgoing};
    Outgoing::Call(
        "b",
        &Call::SessionBind(SessionBind {
            key: SignerKey([3; 32]),
            signature: Signature([1; 64]),
        }),
    )
    .to_json()
}
fn answer(t: Ticket, e: Error<'_>) -> Completion {
    Completion::Answer(t.answer(Err(&e)).ok().unwrap())
}

#[test]
fn suspended_error() {
    run(async {
        for binding in [false, true] {
            let mut p = pair(HostLimits::default(), 2048);
            let t = if binding {
                p.ready().await;
                p.text(&bind()).await;
                assert!(matches!(p.jobs.recv().await, Some(Job::Proof(..))));
                let Some(Job::Bind(t, _)) = p.jobs.recv().await else {
                    panic!()
                };
                t
            } else {
                p.open().await
            };
            p.text(STATUS).await;
            p.tx.send(answer(
                t,
                Error::StoreStopped(StopCause {
                    cause: ErrorCode::CounterOverflow,
                }),
            ))
            .unwrap();
            assert_eq!(p.json().await["error"]["message"], "StoreStopped");
            assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
            assert!(p.jobs.try_recv().is_err());
            p.tx.send(Completion::Halt(Some(ErrorCode::CounterOverflow)))
                .unwrap();
            p.tx.send(Completion::Close).unwrap();
            p.close(1011, "CounterOverflow").await;
        }
    });
}

/// The most that can wait in the inbox before the driver polls it: a failure
/// and then a drain, or a drain whose Close is already there when a write
/// fails.
#[test]
fn bounded_channel() {
    run(async {
        for drain_first in [false, true] {
            let mut p = pair(HostLimits::default(), 2048);
            p.ready().await;
            p.text(STATUS).await;
            p.text(&bind()).await;
            let Some(Job::Call(call)) = p.jobs.recv().await else {
                panic!()
            };
            assert!(matches!(p.jobs.recv().await, Some(Job::Proof(..))));
            let Some(Job::Bind(t, _)) = p.jobs.recv().await else {
                panic!()
            };
            let cause = || Completion::Halt(Some(ErrorCode::StoreIo));
            let failed = answer(call, Error::StoreIo(FatalDetail { outcome: None }));
            let bound = Completion::Bound(t);
            let messages = if drain_first {
                [
                    Completion::Halt(None),
                    Completion::Close,
                    cause(),
                    failed,
                    bound,
                ]
            } else {
                [cause(), failed, bound, Completion::Halt(None), cause()]
            };
            let last = (!drain_first).then_some(Completion::Close);
            // No driver poll until every nonblocking send has returned.
            std::thread::scope(|s| {
                s.spawn(|| {
                    for message in messages.into_iter().chain(last) {
                        p.tx.send(message).unwrap();
                    }
                })
                .join()
                .unwrap();
            });
            assert_eq!(p.json().await["error"]["message"], "StoreIo");
            assert_eq!(p.json().await["id"], "b");
            p.close(1011, "StoreIo").await;
        }
    });
}

/// The reviewer's sequence: a call sent after the failure is not answered
/// ahead of the failing one. It is not read at all.
#[test]
fn a_fatal_cause_stops_input_ahead_of_the_failing_answer() {
    run(async {
        let mut p = pair(HostLimits::default(), 4096);
        p.ready().await;
        p.text(STATUS).await;
        let Some(Job::Call(t)) = p.jobs.recv().await else {
            panic!()
        };
        p.tx.send(Completion::Halt(Some(ErrorCode::StoreIo)))
            .unwrap();
        p.text(&STATUS.replace("\"s\"", "\"q\"")).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        p.tx.send(answer(t, Error::StoreIo(FatalDetail { outcome: None })))
            .unwrap();
        assert_eq!(p.json().await["id"], "s");
        // The answer was taken, and the next thing the host hears is the end
        // of the connection: the second call never reached it.
        assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
        p.tx.send(Completion::Close).unwrap();
        p.close(1011, "StoreIo").await;
    });
}

/// The count at the codec: of a run of three pushes, the one being written when
/// the cause comes is finished, and the two behind it are never handed over.
#[test]
fn a_fatal_cause_drops_every_push_not_begun() {
    run(async {
        let mut p = pair(HostLimits::default(), 512);
        p.ready().await;
        p.text(&format!(
            r#"{{"jsonrpc":"2.0","id":"o","method":"stream.open","params":{{"branch":"{}","scope":"tree","window_bytes":{}}}}}"#,
            "00".repeat(16),
            2 << 20,
        ))
        .await;
        assert_eq!(p.json().await["id"], "o");
        let pull = loop {
            match p.jobs.recv().await.unwrap() {
                Job::Pull(pull) => break pull,
                Job::Free => {}
                _ => panic!("a job before the pull"),
            }
        };
        let next = Cursor::Live {
            at: Position {
                generation: [1; 16],
                number: 1,
                prefix: [2; 32],
            },
            change: 0,
            scalars: 0,
            part: 0,
            staged: 0,
        };
        // Each is far over the pipe, so the first is still being written.
        let pages = (0..3)
            .map(|i| Page::Push {
                text: format!(r#""{}""#, i.to_string().repeat(4096)),
                next,
                installs: None,
            })
            .collect();
        p.tx.send(Completion::Pages(pull.subscription, pages))
            .unwrap();
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        p.tx.send(Completion::Halt(Some(ErrorCode::StoreIo)))
            .unwrap();
        p.tx.send(Completion::Close).unwrap();
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            p.frame(1).await,
            format!(r#""{}""#, "0".repeat(4096)).into_bytes()
        );
        // The next frame on the wire is the Close.
        assert_eq!(
            p.frame(8).await,
            [&1011_u16.to_be_bytes()[..], b"StoreIo"].concat()
        );
        p.task.await.unwrap().unwrap();
    });
}

#[test]
fn halt_and_drain() {
    run(async {
        let mut p = pair(HostLimits::default(), 2048);
        p.ready().await;
        p.text(STATUS).await;
        p.text(&STATUS.replace("\"s\"", "\"q\"")).await;
        let Some(Job::Call(first)) = p.jobs.recv().await else {
            panic!()
        };
        let Some(Job::Call(second)) = p.jobs.recv().await else {
            panic!()
        };
        p.tx.send(Completion::Halt(Some(ErrorCode::StoreCorrupt)))
            .unwrap();
        p.text(STATUS).await;
        p.tx.send(answer(
            first,
            Error::StoreCorrupt(FatalDetail { outcome: None }),
        ))
        .unwrap();
        assert_eq!(p.json().await["error"]["message"], "StoreCorrupt");
        assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
        p.tx.send(answer(
            second,
            Error::StoreStopped(StopCause {
                cause: ErrorCode::StoreCorrupt,
            }),
        ))
        .unwrap();
        // The drain that follows, and the cause once more before its Close.
        p.tx.send(Completion::Halt(None)).unwrap();
        p.tx.send(Completion::Halt(Some(ErrorCode::StoreCorrupt)))
            .unwrap();
        p.tx.send(Completion::Close).unwrap();
        assert_eq!(p.json().await["error"]["message"], "StoreStopped");
        assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
        assert!(matches!(p.jobs.recv().await, Some(Job::Closed)));
        p.close(1011, "StoreCorrupt").await;
    });
}

#[test]
fn the_close_carries_the_cause_known_when_it_is_sent() {
    run(async {
        let mut p = pair(HostLimits::default(), 4096);
        p.ready().await;
        p.text(STATUS).await;
        let Some(Job::Call(t)) = p.jobs.recv().await else {
            panic!()
        };
        let large = Reply::RepoStatus(RepoStatusResult {
            repo: context().repo,
            instance: Bytes(vec![0; 128 << 10]),
            state: RepoState::Initialized,
            readable_versions: vec![1],
        });
        p.tx.send(Completion::Answer(t.answer(Ok(&large)).ok().unwrap()))
            .unwrap();
        assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
        // A drain's Close reaches the driver while the answer still fills the
        // pipe. The store fails before the Close can be written.
        p.tx.send(Completion::Close).unwrap();
        tokio::task::yield_now().await;
        p.tx.send(Completion::Halt(Some(ErrorCode::StoreIo)))
            .unwrap();
        assert_eq!(p.json().await["id"], "s");
        p.close(1011, "StoreIo").await;
    });
}

#[test]
fn full_duplex() {
    run(async {
        let mut p = pair(HostLimits::default(), 4096);
        p.ready().await;
        p.text(STATUS).await;
        let Some(Job::Call(t)) = p.jobs.recv().await else {
            panic!()
        };
        let large = Reply::RepoStatus(RepoStatusResult {
            repo: context().repo,
            instance: Bytes(vec![0; 128 << 10]),
            state: RepoState::Initialized,
            readable_versions: vec![1],
        });
        p.tx.send(Completion::Answer(t.answer(Ok(&large)).ok().unwrap()))
            .unwrap();
        assert!(matches!(p.jobs.recv().await, Some(Job::Free)));
        // Neither side can finish its write without the other reading.
        p.text(&format!("{STATUS}{}", " ".repeat(128 << 10))).await;
        let Some(Job::Call(t)) = p.jobs.recv().await else {
            panic!()
        };
        assert_eq!(p.json().await["id"], "s");
        p.tx.send(Completion::Close).unwrap();
        assert_eq!(p.frame(8).await, [3, 233]);
        p.task.await.unwrap().unwrap();
        assert!(matches!(p.jobs.recv().await, Some(Job::Closed)));
        assert_eq!(
            p.tx.send(answer(t, Error::HelloRequired(Empty {}))),
            Err(SendError::Closed)
        );
    });
}

#[test]
fn pong_backpressure() {
    run(async {
        let mut p = pair(HostLimits::default(), 256);
        p.ready().await;
        for n in 0..3 {
            p.io.write_all(&masked(137, &[n; 125])).await.unwrap();
        }
        p.text(STATUS).await;
        // The first two pongs fill 254 bytes. The third must drain
        // before the already buffered repo.status may be read.
        for _ in 0..6 {
            tokio::task::yield_now().await;
        }
        assert!(p.jobs.try_recv().is_err());
        for n in 0..3 {
            assert_eq!(p.frame(10).await, [n; 125]);
        }
        assert!(matches!(p.jobs.recv().await, Some(Job::Call(_))));
        p.tx.send(Completion::Close).unwrap();
        p.close(1001, "").await;
    });
}
