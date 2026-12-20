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
#[path = "io_support/memory.rs"]
mod memory;
use memory::*;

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
        let second = duplicate_names();
        let [opening] = codec(&limits, &first).await;
        let [other_codec] = codec(&limits, &second).await;
        let codecs = opening + other_codec;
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
        let inbound = limits.inbound_bytes();
        assert!((PEAK.load(Relaxed) - base) as u64 <= inbound + DECODE_PEAK_BYTES);
        // Only the second decode may satisfy the lower bound.
        PEAK.store(base + suspended, Relaxed);
        serve(stream(&second), a.reserve().unwrap(), context(), h2, rx2)
            .await
            .unwrap();
        assert!(matches!(other.recv().await, Some(Job::Closed)));
        let peak = PEAK.load(Relaxed) - base;
        eprintln!("two_connections={peak} codecs={codecs}");
        assert!(peak as u64 <= 2 * inbound + DECODE_PEAK_BYTES);
        // Whole frames need no fragment collector. Bound the baseline too.
        assert!(codecs < 3 * M);
        assert!(peak >= codecs + DUPLICATE_MIN);
        assert!(peak <= codecs + DECODE_PEAK_BYTES as usize);
        assert!(suspended < M + (256 << 10));
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        tx.send(Completion::Opened(t, None)).unwrap();
        let Job::Call(t) = jobs.recv().await.unwrap() else {
            panic!()
        };
        assert_eq!(t.bytes(), M);
        let next = PEAK.load(Relaxed) - base;
        eprintln!("suspended={suspended} consecutive={next}");
        // A split text itself is invisible. Pinning it across the next
        // read forces another allocation of at least M.
        assert!(next < M + (512 << 10));
        driver.abort();
        assert!(driver.await.unwrap_err().is_cancelled());
    });
}
