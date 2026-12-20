//! H15 isolates one settlement from the caller's slice vector and digest.
#![cfg(all(feature = "store", feature = "testkit"))]
#![allow(unsafe_code)]

extern crate deve_ledger as reference_crate;
mod persistent;

use deve_ledger::store::codec::{Failing, RequestKey};
use deve_ledger::store::{Options, ReceiptState, RequestStatus, Settlement, Store};
use deve_ledger::{Descriptor, encode_frame, parse_frame, public_key, repo_id};
use deve_model::RepoId;
use deve_model::request::RequestV1;
use persistent::{Directory, NO_TIME};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: allocation and deallocation forward the pointer/layout contracts
// unchanged to System. The inherited zeroing method uses the accounted alloc.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
            PEAK.fetch_max(live, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller supplies the pointer and layout of this allocation.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller supplies the pointer, layout and valid new size.
        let ptr = unsafe { System.realloc(ptr, layout, size) };
        if !ptr.is_null() {
            if size >= layout.size() {
                let live = LIVE.fetch_add(size - layout.size(), Relaxed) + size - layout.size();
                PEAK.fetch_max(live, Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        ptr
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn widest(repo: RepoId, frame: &[u8]) -> Vec<&[u8]> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let length = |frames: &[&[u8]]| RequestV1::signed_entry(repo, frames).unwrap().encoded_len();
    let one = length(&[frame]);
    let stride = length(&[frame, frame]) - one;
    let count = 1 + usize::try_from((LIMIT - one) / stride).unwrap();
    let mut frames = vec![frame; count + 1];
    assert!(length(&frames) > LIMIT);
    frames.pop();
    assert!(length(&frames) <= LIMIT);
    frames
}

#[test]
fn empty_frames_widest_entry_bounds_live_heap() {
    let descriptor = Descriptor {
        root_key: public_key(&[1; 32]),
        nonce: [0; 16],
    };
    let repo = repo_id(&descriptor.root_key, &descriptor.nonce);
    let shortest = encode_frame(&[0; 2], &[0; 64]);
    assert_eq!(shortest.len(), 70);
    assert!(parse_frame(&shortest).is_ok());
    for n in 0..shortest.len() {
        assert!(parse_frame(&shortest[..n]).is_err());
    }
    // Even with the correct length prefix, a shorter body cannot pass.
    for body in [&[][..], &[0]] {
        assert!(parse_frame(&encode_frame(body, &[0; 64])).is_err());
    }
    assert_eq!(widest(repo, &shortest).len(), 226_718);
    let frames = widest(repo, &[]);
    assert_eq!(frames.len(), 4_194_294);
    let digest = RequestV1::signed_entry(repo, &frames).unwrap().digest();
    let key = RequestKey {
        creating_key: descriptor.root_key,
        request_id: [1; 16],
    };
    let dir = Directory::new();
    let mut store = Store::create(&dir.0, &descriptor, repo, Options::default(), NO_TIME).unwrap();

    let baseline = LIVE.load(Relaxed);
    PEAK.store(baseline, Relaxed);
    let answer = store.settle_signed_entry(key, repo, digest, &frames, NO_TIME);
    let growth = PEAK.load(Relaxed) - baseline;

    eprintln!("empty_frames peak live heap growth = {growth} B");
    let Settlement::Receipt(receipt) = answer.unwrap() else {
        panic!("expected a recorded rejection");
    };
    assert_eq!(
        receipt.state,
        ReceiptState::Rejected {
            code: "Malformed{framing}".into(),
            failing: Some(Failing { index: 0, op: None }),
        }
    );
    assert_eq!(
        store.request_status(key, digest).unwrap(),
        RequestStatus::Receipt(receipt)
    );
    // Allow transaction overhead, but not even one byte per empty frame.
    assert!(growth < 2 * 1024 * 1024, "peak growth = {growth} B");
}
