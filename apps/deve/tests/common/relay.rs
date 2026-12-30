//! A relay between the CLI and the product host: it stands at the CLI's socket, and the
//! host serves in another runtime directory. The CLI is not changed for it.

use super::{Fixture, WAIT, private, until};
use deve_model::{json::Encode, wire::Error};
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// What becomes of one message of the client.
pub enum Fate {
    /// The host gets it, and the client the host's answer.
    Pass,
    /// Forward it and count all host bytes from here to EOF, including
    /// any incomplete reply. Arm only once per connection.
    Count(Arc<AtomicUsize>),
    /// Nobody gets it, and the client no answer.
    Hold,
    /// The host gets it and answers. The client's connection ends in place of the answer.
    Lose,
    /// Nobody gets it, and the client's connection ends.
    Cut,
    /// The client gets this text as the answer. The host gets nothing.
    Say(String),
    /// The client gets a Close with this code and reason. The host gets nothing.
    Close(u16, &'static str),
}

/// Holds the client's calls until the test has done its own steps, however slow they are.
/// All that come before that wait, so a client that connects again does not get past.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn pass(&self) {
        let (open, turn) = &*self.0;
        let limit = Duration::from_secs(120);
        let shut = turn.wait_timeout_while(open.lock().unwrap(), limit, |open| !*open);
        assert!(*shut.unwrap().0, "the test never opened its gate");
    }

    pub fn open(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }
}

pub fn method(text: &str) -> String {
    let call: Value = serde_json::from_str(text).unwrap();
    call["method"].as_str().unwrap().to_owned()
}

/// The messages of every client so far.
#[derive(Clone, Default)]
pub struct Seen(Arc<Mutex<Vec<String>>>, Arc<AtomicU32>);

/// How many bytes the product's host takes in one request, as its `hello` has it.
const REQUEST_BYTES: &[u8] = b"\"request_bytes\":16777216";

impl Seen {
    /// From now on, the host says to each new client that it takes only so many bytes in
    /// one request. No host can be started with less than one message.
    pub fn limit_requests(&self, bytes: u32) {
        self.1.store(bytes, Ordering::SeqCst);
    }

    fn limited(&self, answer: &mut [u8]) {
        let limit = self.1.load(Ordering::SeqCst);
        let at = answer
            .windows(REQUEST_BYTES.len())
            .position(|there| there == REQUEST_BYTES);
        if let (Some(at), 1..) = (at, limit) {
            // As long as it was, so that the frame around it stays whole.
            let place = &mut answer[at..at + REQUEST_BYTES.len()];
            place.copy_from_slice(format!("\"request_bytes\":{limit:>8}").as_bytes());
        }
    }

    pub fn methods(&self) -> Vec<String> {
        let seen = self.0.lock().unwrap();
        seen.iter().map(|text| method(text)).collect()
    }

    pub fn calls(&self) -> Vec<Value> {
        let seen = self.0.lock().unwrap();
        let call = |text: &String| serde_json::from_str(text).unwrap();
        seen.iter().map(call).collect()
    }

    /// The whole messages.
    pub fn messages(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// The host in `run`. Its socket is named after its own device directory, which need not be
/// the one that the clients know.
fn served_in(run: &Path) -> Option<UnixStream> {
    let mut names = std::fs::read_dir(run).unwrap();
    names.find_map(|name| UnixStream::connect(name.unwrap().path()).ok())
}

/// Stand at the socket of `f`, whose host serves in `run`, until the process ends.
pub fn relay(f: &Fixture, run: &Path, fate: impl Fn(&str) -> Fate + Send + Sync + 'static) -> Seen {
    let listener = UnixListener::bind(f.socket()).unwrap();
    let run = run.to_owned();
    let (seen, fate) = (Seen::default(), Arc::new(fate));
    let messages = seen.clone();
    thread::spawn(move || {
        for client in listener.incoming() {
            // The host may be the next one, which is not there yet.
            let mut there = None;
            until(Instant::now() + WAIT, || {
                there = served_in(&run);
                there.is_some()
            });
            let (client, host) = (client.unwrap(), there.unwrap());
            let (messages, fate) = (messages.clone(), fate.clone());
            let back = (host.try_clone().unwrap(), client.try_clone().unwrap());
            // Set before the host gets the message, so whatever it says next is the answer.
            let lost = Arc::new(AtomicBool::new(false));
            let losing = lost.clone();
            let count = Arc::new(OnceLock::<Arc<AtomicUsize>>::new());
            let counting = count.clone();
            let limits = messages.clone();
            thread::spawn(move || {
                let (mut from, mut to) = back;
                let mut bytes = [0; 1 << 14];
                let mut end = Shutdown::Write;
                while let Ok(n @ 1..) = from.read(&mut bytes) {
                    if let Some(counter) = counting.get() {
                        counter.fetch_add(n, Ordering::SeqCst);
                    }
                    if losing.load(Ordering::SeqCst) {
                        end = Shutdown::Both;
                        break;
                    }
                    limits.limited(&mut bytes[..n]);
                    if to.write_all(&bytes[..n]).is_err() {
                        break;
                    }
                }
                let _ = to.shutdown(end);
            });
            // Its end is the client's, or the host's: neither is a failure of the relay.
            thread::spawn(move || {
                let _ = forward(client, &host, &messages, &*fate, &lost, &count);
                let _ = host.shutdown(Shutdown::Write);
            });
        }
    });
    seen
}

fn forward(
    mut client: UnixStream,
    mut host: &UnixStream,
    seen: &Seen,
    fate: &dyn Fn(&str) -> Fate,
    lost: &AtomicBool,
    count: &OnceLock<Arc<AtomicUsize>>,
) -> std::io::Result<()> {
    let mut upgrade = Vec::new();
    while !upgrade.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        upgrade.push(byte[0]);
    }
    host.write_all(&upgrade)?;
    loop {
        let (raw, text) = frame_of(&mut client)?;
        // A control frame.
        let Some(text) = text else {
            host.write_all(&raw)?;
            continue;
        };
        seen.0.lock().unwrap().push(text.clone());
        match fate(&text) {
            Fate::Pass => host.write_all(&raw)?,
            Fate::Count(bytes) => {
                count.set(bytes).unwrap();
                host.write_all(&raw)?;
            }
            Fate::Hold => {}
            Fate::Lose => {
                lost.store(true, Ordering::SeqCst);
                host.write_all(&raw)?;
            }
            Fate::Cut => return client.shutdown(Shutdown::Both),
            Fate::Say(answer) => {
                let length = u16::try_from(answer.len()).unwrap();
                let mut frame = vec![0x81];
                match length {
                    ..126 => frame.push(length as u8),
                    _ => {
                        frame.push(126);
                        frame.extend_from_slice(&length.to_be_bytes());
                    }
                }
                frame.extend_from_slice(answer.as_bytes());
                client.write_all(&frame)?;
            }
            Fate::Close(code, reason) => {
                let mut frame = vec![0x88, u8::try_from(reason.len() + 2).unwrap()];
                frame.extend_from_slice(&code.to_be_bytes());
                frame.extend_from_slice(reason.as_bytes());
                client.write_all(&frame)?;
                // The client's own Close comes back, and then the end of its stream.
                while frame_of(&mut client).is_ok() {}
                return Ok(());
            }
        }
    }
}

/// An error of the host's, in answer to `call`.
pub fn answered(call: &str, error: &Error<'_>) -> Fate {
    let call: Value = serde_json::from_str(call).unwrap();
    Fate::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{},"error":{}}}"#,
        call["id"],
        error.to_json()
    ))
}

/// The CLI's side of a host that serves elsewhere from now on. A relay with this `fate`
/// stands at its place.
pub fn behind(
    f: &mut Fixture,
    fate: impl Fn(&str) -> Fate + Send + Sync + 'static,
) -> (Fixture, Seen) {
    let mut elsewhere = f.base.path().join("elsewhere");
    while elsewhere.exists() {
        elsewhere.as_mut_os_string().push("1");
    }
    private(&elsewhere);
    let front = Fixture {
        base: tempfile::tempdir().unwrap(),
        repo: f.repo,
        store: f.store.clone(),
        device: f.device.clone(),
        run: std::mem::replace(&mut f.run, elsewhere.clone()),
    };
    let seen = relay(&front, &elsewhere, fate);
    (front, seen)
}

/// The client's next frame as it came, and its text if it holds one.
fn frame_of(client: &mut UnixStream) -> std::io::Result<(Vec<u8>, Option<String>)> {
    let mut raw = vec![0; 2];
    client.read_exact(&mut raw)?;
    let more = |raw: &mut Vec<u8>, client: &mut UnixStream, count: usize| {
        let start = raw.len();
        raw.resize(start + count, 0);
        client.read_exact(&mut raw[start..]).map(|()| start)
    };
    assert_ne!(raw[1] & 0x80, 0, "a client masks its frames");
    let length = match raw[1] & 0x7f {
        126 => {
            let start = more(&mut raw, client, 2)?;
            usize::from(u16::from_be_bytes(raw[start..].try_into().unwrap()))
        }
        127 => {
            let start = more(&mut raw, client, 8)?;
            u64::from_be_bytes(raw[start..].try_into().unwrap()) as usize
        }
        short => usize::from(short),
    };
    let mask = more(&mut raw, client, 4)?;
    let start = more(&mut raw, client, length)?;
    let text = (raw[0] == 0x81).then(|| {
        let key = &raw[mask..start];
        let bytes = raw[start..].iter().zip(key.iter().cycle());
        String::from_utf8(bytes.map(|(byte, key)| byte ^ key).collect()).unwrap()
    });
    Ok((raw, text))
}

/// A message as the typed call that it is, if it is one.
pub fn typed<R>(message: &str, see: impl FnOnce(&deve_model::wire::Call<'_>) -> R) -> Option<R> {
    use deve_model::json::{self, Scratch};
    let mut scratch = Scratch::default();
    let options = json::Options {
        whole_text: true,
        ..Default::default()
    };
    let method = json::parse_call(message).unwrap().unwrap().method(true);
    let call = method.unwrap().decode(options, &mut scratch);
    call.ok().as_ref().map(see)
}
