//! No other test shares the allocator. The streams borrow prebuilt input.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
mod io_support;
use counting::{LIVE, PEAK};
use deve_model::wire::MESSAGE_BYTES as M;
use deve_protocol::{
    limits::{DECODE_PEAK_BYTES, HostLimits},
    server::*,
};
use io_support::*;
use std::sync::atomic::Ordering::Relaxed;
use tokio::io::{self, AsyncReadExt};

fn full(mut text: String) -> Vec<u8> {
    text.extend(std::iter::repeat_n(' ', M - text.len()));
    masked(129, text.as_bytes())
}
fn stream(data: &[u8]) -> impl io::AsyncRead + io::AsyncWrite + Unpin + '_ {
    // A separate read for HTTP, exactly as after a successful upgrade.
    io::join(HTTP.as_bytes().chain(data), io::sink())
}
#[test]
fn driver_peak() {
    runtime().block_on(async {
        let limits = HostLimits {
            calls: 1,
            ..Default::default()
        };
        let a = Admission::new(limits.clone()).unwrap();
        // A legal opening call cannot carry any capabilities. Give its
        // informational name a large escaped value, so retaining even
        // this successful decode across the host wait is observable.
        let name = r"\n".repeat((M - HELLO.len()) / 2);
        let mut first = full(HELLO.replace(r#""name":"""#, &format!(r#""name":"{name}""#)));
        first.extend(full(STATUS.into()));
        // Same maximum empty-string list as deve-model/tests/memory.rs.
        // This decodes successfully, then fails the capability check.
        let count = (M - HELLO.len() + 1) / 3;
        let second = full(HELLO.replace("[]", &format!("[{}\"\"]", "\"\",".repeat(count - 1))));
        let (h1, mut jobs) = host();
        let (h2, mut other) = host();
        let (tx, rx) = channel();
        let (_keep, rx2) = channel();
        let base = LIVE.load(Relaxed);
        PEAK.store(base, Relaxed);
        let permit = a.reserve().unwrap();
        let driver =
            tokio::spawn(async move { serve(stream(&first), permit, context(), h1, rx).await });
        let Job::Open(t) = jobs.recv().await.unwrap() else {
            panic!()
        };
        assert!(jobs.try_recv().is_err());
        let suspended = LIVE.load(Relaxed) - base;
        serve(stream(&second), a.reserve().unwrap(), context(), h2, rx2)
            .await
            .unwrap();
        assert!(matches!(other.recv().await, Some(Job::Closed)));
        let peak = PEAK.load(Relaxed) - base;
        let codec = limits.inbound_bytes();
        assert!(peak as u64 <= 2 * codec + DECODE_PEAK_BYTES);
        // Stronger for these two unfragmented frames: no collector and
        // no simultaneous decodes. Ensure the heavy list really ran.
        assert!(peak > 9 * M && (peak as u64) < DECODE_PEAK_BYTES + 3 * M as u64);
        assert!(suspended < M + (256 << 10));
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        tx.send(Completion::Opened(t, None)).unwrap();
        let Job::Call(t) = jobs.recv().await.unwrap() else {
            panic!()
        };
        assert_eq!(t.bytes(), M);
        let next = PEAK.load(Relaxed) - base;
        eprintln!("suspended={suspended} two_connections={peak} consecutive={next}");
        // A split text itself is invisible. Pinning it across the next
        // read forces another allocation of at least M.
        assert!(next < M + (512 << 10));
        driver.abort();
        assert!(driver.await.unwrap_err().is_cancelled());
    });
}
