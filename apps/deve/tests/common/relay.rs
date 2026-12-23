//! A relay between the CLI and the product host: it stands at the CLI's socket, and the
//! host serves in another runtime directory. The CLI is not changed for it.

use super::Fixture;
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{Arc, Mutex},
    thread,
};

/// What becomes of one message of the client.
pub enum Fate {
    /// The host gets it, and the client the host's answer.
    Pass,
    /// Nobody gets it, and the client no answer.
    Hold,
    /// The client gets this text as the answer. The host gets nothing.
    Say(String),
}

/// The messages of every client so far.
#[derive(Clone, Default)]
pub struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    pub fn methods(&self) -> Vec<String> {
        let seen = self.0.lock().unwrap();
        let method = |text: &String| {
            let call: serde_json::Value = serde_json::from_str(text).unwrap();
            call["method"].as_str().unwrap().to_owned()
        };
        seen.iter().map(method).collect()
    }
}

/// Stand at the socket of `f`, whose host serves in `run`, until the process ends.
pub fn relay(f: &Fixture, run: &Path, fate: impl Fn(&str) -> Fate + Send + Sync + 'static) -> Seen {
    let listener = UnixListener::bind(f.socket()).unwrap();
    let host = run.join(f.socket().file_name().unwrap());
    let (seen, fate) = (Seen::default(), Arc::new(fate));
    let messages = seen.clone();
    thread::spawn(move || {
        for client in listener.incoming() {
            let (client, host) = (client.unwrap(), UnixStream::connect(&host).unwrap());
            let (messages, fate) = (messages.clone(), fate.clone());
            let back = (host.try_clone().unwrap(), client.try_clone().unwrap());
            thread::spawn(move || {
                let (mut from, mut to) = back;
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(Shutdown::Write);
            });
            // Its end is the client's, or the host's: neither is a failure of the relay.
            thread::spawn(move || {
                let _ = forward(client, &host, &messages, &*fate);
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
) -> std::io::Result<()> {
    let mut upgrade = Vec::new();
    while !upgrade.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        upgrade.push(byte[0]);
    }
    host.write_all(&upgrade)?;
    loop {
        let (raw, text) = frame(&mut client)?;
        // A control frame.
        let Some(text) = text else {
            host.write_all(&raw)?;
            continue;
        };
        seen.0.lock().unwrap().push(text.clone());
        match fate(&text) {
            Fate::Pass => host.write_all(&raw)?,
            Fate::Hold => {}
            Fate::Say(answer) => {
                let mut frame = vec![0x81, 126];
                frame.extend_from_slice(&u16::try_from(answer.len()).unwrap().to_be_bytes());
                assert!(answer.len() > 125, "the short form is not written here");
                frame.extend_from_slice(answer.as_bytes());
                client.write_all(&frame)?;
            }
        }
    }
}

/// The client's next frame as it came, and its text if it holds one.
fn frame(client: &mut UnixStream) -> std::io::Result<(Vec<u8>, Option<String>)> {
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
