//! The evidence for the staged sizes of ../../../work/2-p6-wire.md ("Streams"), run by hand:
//! `rustc -O sizes.rs && ./sizes` on aarch64-apple-darwin prints
//! `run 72 node 96 text 104 tree 152 content 32 snap 48`. Part 1 asserts the real types instead.
#![allow(dead_code)]
use std::mem::size_of;
type Id = [u8; 32];
enum Kind {
    Dir,
    Doc,
}
struct Run {
    op: Id,
    offset: u32,
    len: u32,
    author: Id,
}
struct Node {
    id: Id,
    parent: Id,
    name: String,
    kind: Kind,
}
enum TextChange {
    Insert {
        pos: u32,
        op: Id,
        offset: u32,
        len: u32,
        author: Id,
        text: String,
    },
    Delete {
        pos: u32,
        len: u32,
    },
}
struct Placement {
    parent: Id,
    name: String,
}
struct TreeChange {
    id: Id,
    kind: Kind,
    before: Option<Placement>,
    after: Option<Placement>,
}
enum Content {
    Text(Vec<TextChange>),
    Tree(Vec<TreeChange>),
}
enum Snap {
    Tree(Vec<Node>),
    Text { text: String, runs: Vec<Run> },
}

// A possible fixed staging record. Each block starts on an eight-byte boundary.
// The list links and payload headers inside each part come out of its 128 bytes.
#[repr(C)]
struct Stage {
    cursor: [u8; 219],
    cursor_padding: [u8; 5],
    fingerprint: Id,
    frontier_ref: [u8; 16],
    count: u32,
    flags: u32,
    counters: [u64; 8],
    paging: [u64; 4],
    heads: Vec<Id>,
    first_last: [usize; 2],
    last_id: Id,
    hash_workspace: [u64; 16],
}
const _: () = {
    assert!(size_of::<Stage>() == 576);
    assert!(size_of::<Stage>() <= 1024);
    assert!(size_of::<Run>() <= 72);
    assert!(size_of::<Node>() <= 96);
    assert!(size_of::<TextChange>() <= 104);
    assert!(size_of::<TreeChange>() <= 152);
    assert!(size_of::<Snap>() + 32 <= 128);
    assert!(size_of::<Content>() + 32 <= 128);
};

fn main() {
    println!(
        "run {} node {} text {} tree {} content {} snap {}",
        size_of::<Run>(),
        size_of::<Node>(),
        size_of::<TextChange>(),
        size_of::<TreeChange>(),
        size_of::<Content>(),
        size_of::<Snap>()
    );
}
