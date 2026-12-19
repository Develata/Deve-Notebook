use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tungstenite::protocol::{Role, WebSocket, WebSocketConfig};
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct A;
fn up(n: usize) { let l = LIVE.fetch_add(n, Relaxed) + n; PEAK.fetch_max(l, Relaxed); }
unsafe impl GlobalAlloc for A {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { up(l.size()); System.alloc(l) }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { LIVE.fetch_sub(l.size(), Relaxed); System.dealloc(p, l) }
}
#[global_allocator]
static G: A = A;
// Serves queued bytes, then WouldBlock, like an idle socket.
struct S { data: Vec<u8>, at: usize }
impl Read for S {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = b.len().min(self.data.len() - self.at);
        if n == 0 { return Err(std::io::ErrorKind::WouldBlock.into()); }
        b[..n].copy_from_slice(&self.data[self.at..self.at + n]); self.at += n; Ok(n)
    }
}
impl Write for S { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
fn frame(op: u8, len: usize) -> Vec<u8> {
    let mut v = vec![op];
    if len < 126 { v.push(0x80 | len as u8) } else { v.push(0x80 | 127); v.extend((len as u64).to_be_bytes()) }
    v.extend([0u8; 4]); v.extend(std::iter::repeat(b'a').take(len)); v
}
fn run(name: &str, data: Vec<u8>, msgs: usize) {
    let m = 2 << 20;
    let c = WebSocketConfig::default().read_buffer_size(4096).write_buffer_size(0).max_message_size(Some(m)).max_frame_size(Some(m));
    let mut ws = WebSocket::from_raw_socket(S { data, at: 0 }, Role::Server, Some(c));
    let base = LIVE.load(Relaxed); PEAK.store(base, Relaxed);
    for _ in 0..msgs { ws.read().unwrap(); }
    assert!(ws.read().is_err());
    println!("{name}: idle holds {} KiB, peak {} KiB", (LIVE.load(Relaxed) - base) / 1024, (PEAK.load(Relaxed) - base) / 1024);
}
fn main() {
    let m = 2 << 20;
    run("small", frame(0x81, 100), 1);
    run("one 2 MiB frame", frame(0x81, m), 1);
    let mut d = frame(0x81, m); d.extend(frame(0x81, 100)); run("2 MiB then small", d, 2);
    let mut d = frame(0x01, 1 << 20); d.extend(frame(0x80, 1 << 20)); run("2 fragments of 1 MiB", d, 1);
    let mut d = frame(0x01, 1); d.extend(frame(0x80, m - 1)); run("1 byte + rest", d, 1);
    let mut h = vec![0x81u8, 0xFF]; h.extend((m as u64).to_be_bytes()); h.extend([0u8; 4]);
    run("header only, announcing 2 MiB", h, 0);
}
