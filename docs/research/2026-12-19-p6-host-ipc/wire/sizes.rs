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
