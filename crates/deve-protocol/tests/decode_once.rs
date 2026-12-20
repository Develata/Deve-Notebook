//! D76 on one I/O thread. A scratch kept only across the author read
//! would be empty: neither hello nor session.bind fills it, and bind is
//! refused after any command. Measure the wait for a command separately.
//! Requested heap bytes cannot reveal a split text sharing codec storage.
//! driver_peak checks for that pin on the next read.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
mod io_support;
#[path = "io_support/memory.rs"]
mod memory;

use counting::{LIVE, PEAK};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, EditInput, RequestForm, RequestV1, Splice},
    wire::{Call, CommandCall, MESSAGE_BYTES as M, Method},
};
use deve_protocol::{
    limits::{DECODE_PEAK_BYTES, HostLimits},
    server::*,
    transport,
};
use futures_util::StreamExt;
use io_support::*;
use memory::*;
use std::sync::atomic::Ordering::Relaxed;
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};

fn edit(text: &str) -> String {
    let request = RequestV1::command(
        context().repo,
        ActorId([5; 32]),
        Command::DocEdit {
            doc: NodeId([6; 32]),
            base: CommandBase {
                branch: BranchId::MAIN,
                base: Frontier::root(),
                intent: IntentId([1; 16]),
            },
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 0,
                text,
            }]),
        },
    )
    .unwrap();
    let digest = request.digest();
    let RequestForm::Command(command) = request.form else {
        unreachable!()
    };
    Outgoing::Call(
        "a",
        &Call::Command(CommandCall {
            creating_key: context().host_key,
            request_id: [0; 16],
            digest,
            repo: context().repo,
            method_version: 1,
            command,
        }),
    )
    .to_json()
}

// Drop each whole frame before measuring exactly the same read allocation
// the driver should retain. Source bytes are already live in both runs.
async fn codec<const N: usize>(limits: &HostLimits, data: &[u8]) -> [usize; N] {
    let base = LIVE.load(Relaxed);
    let mut ws = WebSocketStream::from_raw_socket(
        tokio::io::join(data, tokio::io::sink()),
        Role::Server,
        Some(transport::config(limits)),
    )
    .await;
    let mut samples = [0; N];
    for sample in &mut samples {
        assert_eq!(ws.next().await.unwrap().unwrap().len(), M);
        *sample = LIVE.load(Relaxed) - base;
    }
    samples
}

fn waiting(label: &str, base: usize, bare: usize) {
    let live = LIVE.load(Relaxed) - base;
    // The spawned task, timer, ticket and (after hello) small reply buffer.
    eprintln!("{label}: live={live} bare={bare}");
    assert!(
        live.abs_diff(bare) <= 16 * 1024,
        "{label}: live={live} bare={bare}"
    );
}

#[test]
fn decode_once() {
    runtime().block_on(async {
        let limits = HostLimits {
            calls: 1,
            ..Default::default()
        };
        let admission = Admission::new(limits.clone()).unwrap();
        // One two-byte escape forces the entire string into owned storage
        // at the cost of just one byte of decoded length.
        let name = format!(r"\n{}", "x".repeat(M - HELLO.len() - 2));
        let mut a = full(HELLO.replace(r#""name":"""#, &format!(r#""name":"{name}""#)));
        let command = edit(&format!("\n{}", "x".repeat(M - edit("\n").len())));
        assert_eq!(command.len(), M);
        a.extend(masked(129, command.as_bytes()));
        let b = worst_hello();
        let [opening, ready] = codec(&limits, &a).await;
        let [other] = codec(&limits, &b).await;
        let (h1, mut jobs) = host();
        let (h2, mut closed) = host();
        let (tx, rx) = channel();
        let (_keep, rx2) = channel();
        let permit = admission.reserve().unwrap();
        let base = LIVE.load(Relaxed);
        let driver =
            tokio::spawn(async move { serve(stream(&a), permit, context(), h1, rx).await });
        let Some(Job::Open(t)) = jobs.recv().await else {
            panic!()
        };
        waiting("author", base, opening);
        tx.send(Completion::Opened(t, Some(ActorId([5; 32]))))
            .unwrap();
        let Some(Job::Call(ticket)) = jobs.recv().await else {
            panic!()
        };
        assert_eq!(ticket.bytes(), M);
        assert!(matches!(ticket.method(), Some(Method::Command(_))));
        waiting("command", base, ready);

        // With the only ticket outstanding, A cannot read again. B decodes
        // the largest list and closes on its missing capability.
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        serve(stream(&b), admission.reserve().unwrap(), context(), h2, rx2)
            .await
            .unwrap();
        let peak = PEAK.load(Relaxed) - base;
        assert!(matches!(closed.recv().await, Some(Job::Closed)));
        let codecs = ready + other;
        eprintln!("two_connections={peak} codecs={codecs}");
        assert!(peak > codecs + 7 * M);
        assert!(peak <= codecs + DECODE_PEAK_BYTES as usize);
        assert!(!driver.is_finished());
        driver.abort();
        assert!(driver.await.unwrap_err().is_cancelled());
    });
}
