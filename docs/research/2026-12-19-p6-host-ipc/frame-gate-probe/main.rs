//! Does a wrapper that withholds a frame header until it has a permit stop
//! tungstenite 0.30.0 from reserving the payload, and can an idle connection
//! give its buffer back? Synchronous, in memory, no sockets.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tungstenite::protocol::{Role, WebSocket, WebSocketConfig};
use tungstenite::{Error, Message};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Count;
fn up(n: usize) {
    let live = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(live, Relaxed);
}
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        up(l.size());
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
}
#[global_allocator]
static G: Count = Count;

/// Serves at most `chunk` bytes a read, then WouldBlock, like an idle socket.
struct Wire {
    data: Vec<u8>,
    at: usize,
    chunk: usize,
}
impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = b.len().min(self.data.len() - self.at).min(self.chunk);
        if n == 0 {
            return Err(ErrorKind::WouldBlock.into());
        }
        b[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Reads each frame header itself and passes it on only with a permit for the
/// payload. It never reads past the current frame.
struct Gate<S> {
    inner: S,
    head: [u8; 14],
    have: usize,
    sent: usize,
    body: u64,
    admitted: bool,
    permits: Rc<Cell<u64>>,
    asked: Rc<Cell<u64>>,
}
fn header_len(h: &[u8]) -> usize {
    if h.len() < 2 {
        return 2;
    }
    let extended = match h[1] & 0x7f {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    2 + extended + if h[1] & 0x80 != 0 { 4 } else { 0 }
}
impl<S: Read> Read for Gate<S> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        if self.sent == self.have {
            if self.body > 0 {
                let n = (b.len() as u64).min(self.body) as usize;
                let n = self.inner.read(&mut b[..n])?;
                self.body -= n as u64;
                return Ok(n);
            }
            self.have = 0;
            self.sent = 0;
            self.admitted = false;
        }
        while self.have < header_len(&self.head[..self.have]) {
            let want = header_len(&self.head[..self.have]);
            let n = self.inner.read(&mut self.head[self.have..want])?;
            if n == 0 {
                return Ok(0);
            }
            self.have += n;
        }
        if !self.admitted {
            let len = match self.head[1] & 0x7f {
                126 => u16::from_be_bytes([self.head[2], self.head[3]]) as u64,
                127 => u64::from_be_bytes(self.head[2..10].try_into().unwrap()),
                n => n as u64,
            };
            self.asked.set(len);
            if len > self.permits.get() {
                return Err(ErrorKind::WouldBlock.into());
            }
            self.body = len;
            self.admitted = true;
        }
        let n = b.len().min(self.have - self.sent);
        b[..n].copy_from_slice(&self.head[self.sent..self.sent + n]);
        self.sent += n;
        Ok(n)
    }
}
impl<S: Write> Write for Gate<S> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.inner.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

const M: usize = 2 << 20;
fn config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_message_size(Some(M))
        .max_frame_size(Some(M))
}
fn frame(op: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![op];
    match body.len() {
        n if n < 126 => v.push(0x80 | n as u8),
        n if n < 65536 => {
            v.push(0x80 | 126);
            v.extend((n as u16).to_be_bytes());
        }
        n => {
            v.push(0x80 | 127);
            v.extend((n as u64).to_be_bytes());
        }
    }
    let mask = [7u8, 1, 200, 33];
    v.extend(mask);
    v.extend(body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    v
}
type Gated = WebSocket<Gate<Wire>>;
fn gate(data: Vec<u8>, chunk: usize, permits: u64) -> (Gated, Rc<Cell<u64>>, Rc<Cell<u64>>) {
    let permits = Rc::new(Cell::new(permits));
    let asked = Rc::new(Cell::new(0));
    let gate = Gate {
        inner: Wire { data, at: 0, chunk },
        head: [0; 14],
        have: 0,
        sent: 0,
        body: 0,
        admitted: false,
        permits: permits.clone(),
        asked: asked.clone(),
    };
    let ws = WebSocket::from_raw_socket(gate, Role::Server, Some(config()));
    (ws, permits, asked)
}
fn blocked(r: Result<Message, Error>) -> bool {
    matches!(r, Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock)
}
fn kib(base: usize) -> usize {
    LIVE.load(Relaxed).saturating_sub(base) / 1024
}

fn main() {
    // 1. A header announcing 2 MiB without a permit, then with one.
    let big = vec![b'a'; M];
    let (mut ws, permits, asked) = gate(frame(0x81, &big), usize::MAX, 0);
    let base = LIVE.load(Relaxed);
    for _ in 0..3 {
        assert!(blocked(ws.read()));
    }
    println!(
        "header seen ({} bytes announced), no permit: holds {} KiB",
        asked.get(),
        kib(base)
    );
    permits.set(M as u64);
    let got = ws.read().unwrap();
    assert_eq!(got.len(), M);
    drop(got);
    assert!(blocked(ws.read()));
    println!("admitted, read, dropped: idle holds {} KiB", kib(base));
    let inner = ws.into_inner();
    let mut ws = WebSocket::from_raw_socket(inner, Role::Server, Some(config()));
    assert!(blocked(ws.read()));
    println!(
        "codec rebuilt over the same gate: idle holds {} KiB",
        kib(base)
    );

    // 2. Rebuilding after every message loses nothing, at any read size, with
    //    pings between fragments: the messages equal the ungated library's.
    let text = |i: usize, n: usize| {
        (0..n)
            .map(|k| b'a' + ((i + k) % 26) as u8)
            .collect::<Vec<_>>()
    };
    let mut stream = Vec::new();
    let sizes = [0, 1, 125, 126, 127, 4096, 65535, 65536, 300_000];
    for (i, n) in sizes.into_iter().enumerate() {
        stream.extend(frame(0x81, &text(i, n)));
        stream.extend(frame(0x01, &text(i, n)));
        stream.extend(frame(0x89, b"ping"));
        stream.extend(frame(0x00, &text(i + 1, 3)));
        stream.extend(frame(0x80, &text(i + 2, n)));
    }
    let wire = Wire {
        data: stream.clone(),
        at: 0,
        chunk: usize::MAX,
    };
    let mut plain = WebSocket::from_raw_socket(wire, Role::Server, Some(config()));
    let mut want = Vec::new();
    while let Ok(m) = plain.read() {
        want.push(m);
    }
    assert_eq!(want.len(), 3 * sizes.len());
    for chunk in [1, 2, 3, 7, 13, 14, 15, 4096, usize::MAX] {
        let (mut ws, _, _) = gate(stream.clone(), chunk, M as u64);
        let mut got = Vec::new();
        let mut rebuilt = 0;
        loop {
            match ws.read() {
                // A whole text message: no fragment is pending in the codec.
                Ok(m @ Message::Text(_)) => {
                    got.push(m);
                    ws.flush().unwrap();
                    ws = WebSocket::from_raw_socket(ws.into_inner(), Role::Server, Some(config()));
                    rebuilt += 1;
                }
                Ok(m) => got.push(m),
                Err(_) => {
                    if ws.get_ref().inner.at == stream.len() {
                        break;
                    }
                }
            }
        }
        assert!(got == want, "chunk {chunk}");
        println!(
            "read size {chunk}: {} messages equal, codec rebuilt {rebuilt} times",
            got.len()
        );
    }

    // 3. The peak per fragmentation, which an admission charge must cover.
    for (name, parts) in [
        ("one frame", vec![M]),
        ("halves", vec![M / 2, M / 2]),
        ("1 byte + rest", vec![1, M - 1]),
        ("rest + 1 byte", vec![M - 1, 1]),
        ("64 KiB parts", vec![65536; 32]),
    ] {
        let mut data = Vec::new();
        let last = parts.len() - 1;
        for (i, n) in parts.iter().enumerate() {
            let op = if i == 0 { 1 } else { 0 } | if i == last { 0x80 } else { 0 };
            data.extend(frame(op, &big[..*n]));
        }
        let (mut ws, _, _) = gate(data, usize::MAX, M as u64);
        let base = LIVE.load(Relaxed);
        PEAK.store(base, Relaxed);
        assert_eq!(ws.read().unwrap().len(), M);
        println!("{name}: peak {} KiB", (PEAK.load(Relaxed) - base) / 1024);
    }
}
