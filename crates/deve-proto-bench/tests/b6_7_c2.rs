//! B6.7 (D41, `docs/work/1b-b6.md`): the contract's C2 check. The C2
//! trace is replayed from the empty document through
//! `EgWalkerText::apply_reporting` only, and a viewer text is maintained
//! from the reported changes alone; at the end the viewer must equal the
//! trace's `endContent`, character by character, and `visible()`.
//!
//! The trace is fetched, never committed (`README.md`). The test is
//! ignored by default; when ignored tests are requested it needs the trace
//! and cannot pass without it: a missing `traces/C2.json` fails, the
//! SHA-256 of the bytes read must equal its `traces.sha256` pin, and the
//! event count and final length must be C2's (160,700 and 528,700). Run it
//! in release:
//!
//! ```text
//! cargo test --release -p deve-proto-bench --test b6_7_c2 -- --ignored --nocapture
//! ```

use deve_crdt::text::{EgWalkerText, VisibleChange};
use deve_proto_bench::b3::sha256;
use deve_proto_bench::convert::convert;
use deve_proto_bench::trace::TraceFile;
use std::path::Path;
use std::time::Instant;

/// The split threshold: an insert that leaves a chunk longer than this
/// splits it once, in half. It is not a bound on chunk length (one insert
/// can add more than `CHUNK` characters, and a half can still exceed it).
const CHUNK: usize = 2048;

/// A viewer text: chunks of characters, so that an edit costs a scan of
/// the chunk lengths plus a splice inside one chunk, not a splice of the
/// whole document. Positions follow `VisibleChange`: each change at the
/// text as it stands then.
#[derive(Default)]
struct Viewer {
    chunks: Vec<Vec<char>>,
    len: usize,
}

impl Viewer {
    /// The chunk holding position `pos` and the offset in it; `pos = len`
    /// gives the end of the last chunk (a new one if there is none).
    fn locate(&mut self, pos: usize) -> (usize, usize) {
        assert!(pos <= self.len, "position {pos} past the end {}", self.len);
        let mut left = pos;
        for (i, c) in self.chunks.iter().enumerate() {
            if left < c.len() {
                return (i, left);
            }
            left -= c.len();
        }
        if self.chunks.is_empty() {
            self.chunks.push(Vec::new());
        }
        let last = self.chunks.len() - 1;
        (last, self.chunks[last].len())
    }

    fn apply(&mut self, change: &VisibleChange) {
        match change {
            VisibleChange::Insert { pos, chars } => {
                assert!(!chars.is_empty(), "empty insert");
                let (i, off) = self.locate(usize::try_from(*pos).unwrap());
                let chunk = &mut self.chunks[i];
                chunk.splice(off..off, chars.iter().map(|c| c.value));
                self.len += chars.len();
                if chunk.len() > CHUNK {
                    let tail = chunk.split_off(chunk.len() / 2);
                    self.chunks.insert(i + 1, tail);
                }
            }
            VisibleChange::Delete { pos, len } => {
                let (pos, mut left) = (
                    usize::try_from(*pos).unwrap(),
                    usize::try_from(*len).unwrap(),
                );
                assert!(left > 0, "empty delete");
                assert!(pos + left <= self.len, "delete past the end");
                self.len -= left;
                let (mut i, off) = self.locate(pos);
                let take = left.min(self.chunks[i].len() - off);
                self.chunks[i].drain(off..off + take);
                left -= take;
                i += 1;
                while left > 0 {
                    let take = left.min(self.chunks[i].len());
                    self.chunks[i].drain(..take);
                    left -= take;
                    i += 1;
                }
                self.chunks.retain(|c| !c.is_empty());
            }
        }
    }

    fn text(&self) -> Vec<char> {
        self.chunks.iter().flatten().copied().collect()
    }
}

#[test]
fn viewer_applies_changes_in_sequence() {
    let chars = |s: &str| {
        let mut r = EgWalkerText::new();
        let e = deve_model::TextEvent {
            id: deve_model::OpId::from_u64(1),
            author: deve_model::ActorId::from_u64(1),
            intent: deve_model::IntentId::from_u64(1),
            text_parents: deve_model::Frontier::root(),
            auth_deps: deve_model::Frontier::root(),
            op: deve_model::TextOp::Insert {
                pos: 0,
                text: s.into(),
            },
        };
        deve_crdt::text::TextReplica::apply(&mut r, &e).unwrap();
        deve_crdt::text::TextReplica::visible(&r)
    };
    let mut v = Viewer::default();
    let long: String = "x".repeat(3 * CHUNK);
    v.apply(&VisibleChange::Insert {
        pos: 0,
        chars: chars(&long),
    });
    v.apply(&VisibleChange::Insert {
        pos: 1,
        chars: chars("ab"),
    });
    v.apply(&VisibleChange::Delete {
        pos: 0,
        len: u32::try_from(2 * CHUNK).unwrap(),
    });
    assert_eq!(v.len, CHUNK + 2);
    assert_eq!(v.text().len(), CHUNK + 2);
    v.apply(&VisibleChange::Insert {
        pos: u32::try_from(CHUNK + 2).unwrap(),
        chars: chars("z"),
    });
    assert_eq!(v.text().last(), Some(&'z'));
}

/// C2's converted events and `endContent` characters (README.md, trace
/// table).
const C2_EVENTS: usize = 160_700;
const C2_CHARS: usize = 528_700;

#[test]
#[ignore = "needs the fetched C2 trace; run in release by hand"]
fn c2_viewer_text_from_reported_changes_equals_end_content() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("traces/C2.json");
    // Ignored tests run only when requested, and then the trace is
    // required: a missing file fails instead of skipping.
    let bytes = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "{} is required for this test (fetch it as in README.md): {e}",
            path.display()
        )
    });
    let pins = std::fs::read_to_string(dir.join("traces.sha256")).unwrap();
    let pinned = pins
        .lines()
        .find_map(|l| {
            let (digest, file) = l.split_once(char::is_whitespace)?;
            (file.trim() == "traces/C2.json").then_some(digest)
        })
        .expect("traces.sha256 pins traces/C2.json");
    let got_digest = sha256::hex(&bytes);
    assert_eq!(got_digest, pinned, "C2.json differs from its pin");
    eprintln!("C2 SHA-256 {got_digest} matches traces.sha256");

    let trace = TraceFile::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let converted = convert(&trace).unwrap();
    let mut replica = EgWalkerText::new();
    let mut viewer = Viewer::default();
    let mut changes = Vec::new();
    let (mut reported, mut max_per_event) = (0usize, 0usize);
    let started = Instant::now();
    for (i, e) in converted.events.iter().enumerate() {
        replica
            .apply_reporting(e, &mut changes)
            .unwrap_or_else(|err| panic!("event {i}: {err}"));
        for c in &changes {
            viewer.apply(c);
        }
        reported += changes.len();
        max_per_event = max_per_event.max(changes.len());
    }
    let replay = started.elapsed();
    let got = viewer.text();
    let want: Vec<char> = trace.end_content.chars().collect();
    let first_diff = got.iter().zip(&want).position(|(a, b)| a != b);
    eprintln!(
        "C2: {} events, {} changes reported (at most {max_per_event} per event), \
         viewer {} characters, endContent {} characters, replay {replay:?}",
        converted.events.len(),
        reported,
        got.len(),
        want.len()
    );
    assert_eq!(converted.events.len(), C2_EVENTS, "C2 event count");
    assert_eq!(got.len(), C2_CHARS, "C2 final length");
    assert!(
        first_diff.is_none() && got.len() == want.len(),
        "the viewer differs from endContent: first difference at {first_diff:?}, \
         lengths {} and {}",
        got.len(),
        want.len()
    );
    let visible: Vec<char> = deve_crdt::text::TextReplica::visible(&replica)
        .iter()
        .map(|c| c.value)
        .collect();
    assert!(got == visible, "the viewer differs from visible()");
}
