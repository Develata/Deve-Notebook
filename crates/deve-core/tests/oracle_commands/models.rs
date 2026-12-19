//! The replace and chunk models of studies 2 and 3 on the real engine
//! (`docs/work/2-p5.md`, "The oracle"): bases of a few characters, every set of
//! hidden characters, at most one new character per old gap. Each command that
//! commits runs on a proposal branch of its own, so every case sees one `C`.

use super::edit::{Draft, DraftInput, Limits};
use super::*;
use crate::oracle::edit::diff_v1;
use deve_model::CharId;
use std::collections::BTreeSet;

/// A document whose `B` is `n` characters, with `C`'s new characters.
struct Config {
    doc: NodeId,
    base: Frontier,
    old: Vec<CharId>,
    new: BTreeSet<OpId>,
}

impl Case {
    /// One grant to the host, for every branch.
    fn model() -> Self {
        let mut case = Self::new();
        case.host_grant(&["P"], Caps::ALL_V1, 0);
        case
    }

    /// A document holding `text`, and its base.
    fn document(&mut self, text: &str) -> (NodeId, OpId, Frontier) {
        let name = format!("{}", self.next_intent);
        let doc = NodeId(
            self.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, &name)
                .0,
        );
        let text = text.into();
        let t = self.peer_text(doc, Frontier::root(), Payload::Insert { pos: 0, text });
        let base = self.world.doc_base(BranchId::MAIN, doc);
        (doc, t, base.into_iter().collect())
    }

    /// A whole draft on a branch of its own, so that `C` stays as it was.
    fn whole(
        &mut self,
        doc: NodeId,
        base: &Frontier,
        merge: bool,
        text: &str,
        limits: Limits,
    ) -> Decision {
        self.next_request += 1;
        let mut on = [0xd1; 16];
        on[..8].copy_from_slice(&self.next_request.to_be_bytes());
        let draft = Draft {
            on: BranchId(on),
            base: base.clone(),
            doc,
            merge,
            input: DraftInput::Whole(text.into()),
        };
        let held = self.open(key("K"));
        let intent = self.intent();
        let (decision, _) = self.edit_in(&held, actor("P"), &draft, intent, limits, None);
        decision
    }

    /// `hidden` and `new` are bit sets of characters and gaps; each change is
    /// made at `B`, so all are concurrent.
    fn config(&mut self, n: u32, hidden: u32, new: u32) -> Config {
        let name = format!("{}", self.next_intent);
        let doc = NodeId(
            self.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, &name)
                .0,
        );
        let text = "1234"[..n as usize].to_string();
        let t = self.peer_text(doc, Frontier::root(), Payload::Insert { pos: 0, text });
        let base = self
            .world
            .doc_base(BranchId::MAIN, doc)
            .into_iter()
            .collect();
        for pos in (0..n).filter(|i| (hidden >> i) & 1 == 1) {
            self.peer_text(doc, [t].into(), Payload::Delete { pos, len: 1 });
        }
        let new = (0..=n)
            .filter(|g| (new >> g) & 1 == 1)
            .map(|pos| {
                let text = "X".into();
                self.peer_text(doc, [t].into(), Payload::Insert { pos, text })
            })
            .collect();
        let old = (0..n).map(|offset| CharId { op: t, offset }).collect();
        Config {
            doc,
            base,
            old,
            new,
        }
    }

    /// Runs `draft` on a fresh branch with an intent that gives the first
    /// insert an ID below (or above) every new character's.
    fn ordered(&mut self, draft: &mut Draft, new: &BTreeSet<OpId>, below: bool, limits: Limits) {
        self.next_request += 1;
        let mut on = [0xb7; 16];
        on[..8].copy_from_slice(&self.next_request.to_be_bytes());
        draft.on = BranchId(on);
        let held = self.open(key("K"));
        let intent = loop {
            let intent = self.intent();
            let Decision::Plan(ops, _) =
                self.decide(&held, actor("P"), draft, intent, limits, None)
            else {
                panic!("an accepted case")
            };
            let insert = |op: &&Op| matches!(op.payload, Payload::Insert { .. });
            // A replace on one intent: its first chunk is the first insert.
            let first = op_id(&encode(ops.iter().find(insert).unwrap()));
            if new.iter().all(|x| (first < *x) == below) {
                break intent;
            }
        };
        self.edit_in(&held, actor("P"), draft, intent, limits, None);
    }

    /// The document at the tip of the draft's branch, with `None` for each
    /// character the command inserted.
    fn outcome(&self, draft: &Draft) -> Vec<(Option<CharId>, char)> {
        let view = self.world.text_view(None, draft.on, draft.doc);
        let ours = |c: &CharId| self.world.ops[&c.op].branch == draft.on;
        let text = oracle::World::text(&view).into_iter();
        text.map(|(c, x)| ((!ours(&c)).then_some(c), x)).collect()
    }
}

const WIDE: Limits = Limits {
    d_max: 64,
    w_max: 10_000,
    body: 1 << 20,
};

fn draft(c: &Config, merge: bool, splice: (u32, u32, &str)) -> Draft {
    Draft {
        on: BranchId::MAIN,
        base: c.base.clone(),
        doc: c.doc,
        merge,
        input: DraftInput::Splices(vec![(splice.0, splice.1, splice.2.into())]),
    }
}

/// Every base of 1 to `most` characters with its hidden ones and its gaps
/// with a new one, eight to a store, on four threads: a store spends most of
/// its time in `fsync`.
fn each_batch<T: Send>(most: u32, batch: impl Fn(&[(u32, u32, u32)]) -> T + Sync) -> Vec<T> {
    let configs: Vec<(u32, u32, u32)> = (1..=most)
        .flat_map(|n| (0..1 << n).map(move |h| (n, h)))
        .flat_map(|(n, h)| (0..1 << (n + 1)).map(move |x| (n, h, x)))
        .collect();
    let (configs, batch) = (&configs, &batch);
    std::thread::scope(|scope| {
        let work = |k| move || configs.chunks(8).skip(k).step_by(4).map(batch).collect();
        let threads: Vec<_> = (0..4).map(|k| scope.spawn(work(k))).collect();
        let done = threads.into_iter();
        done.flat_map(|t| -> Vec<T> { t.join().unwrap() }).collect()
    })
}

/// Study 2: every non-empty replaced range of every base of 1 to 4
/// characters. An accepted case gives `C` with the old run replaced, under
/// both orders of its insert and the concurrent ones.
#[test]
fn replace_model() {
    let counts = each_batch(4, |some| {
        let (mut cases, mut accepted) = (0, 0);
        let mut case = Case::model();
        for &(n, hidden, new) in some {
            let c = case.config(n, hidden, new);
            let mut main = draft(&c, false, (0, 0, ""));
            let current = case.outcome(&Draft {
                // No op is on this branch: `C` itself.
                on: BranchId([0xc0; 16]),
                ..draft(&c, false, (0, 0, ""))
            });
            for (p, q) in (0..n).flat_map(|p| (p + 1..=n).map(move |q| (p, q))) {
                cases += 1;
                main.input = DraftInput::Splices(vec![(p, q - p, "Z".into())]);
                main.on = BranchId::MAIN;
                let held = case.open(key("K"));
                let intent = case.intent();
                let decision = case.decide(&held, actor("P"), &main, intent, WIDE, None);
                if matches!(decision, Decision::Refused(..)) {
                    case.edit_in(&held, actor("P"), &main, intent, WIDE, None);
                    continue;
                }
                accepted += 1;
                let run = &c.old[p as usize..q as usize];
                let mut want = current.clone();
                let at = want.iter().position(|(c, _)| *c == Some(run[0])).unwrap();
                let gone = want.splice(at..at + run.len(), [(None, 'Z')]);
                let gone: Vec<CharId> = gone.map(|(c, _)| c.unwrap()).collect();
                assert_eq!(gone, run, "an accepted run is whole in C");
                for below in [false, true] {
                    case.ordered(&mut main, &c.new, below, WIDE);
                    assert_eq!(case.outcome(&main), want);
                }
            }
        }
        (cases, accepted)
    });
    let total = counts.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert_eq!(total, (5992, 943));
}

/// What the hidden-order query meets in a case of [`partly_hidden_model`]: is
/// it called; does one hidden run hold characters deleted at the base and
/// since; does one hold two intervals of the base's characters; does such an
/// interval continue past the new character.
fn hidden_shape(state: &[u32; 4], gap: usize) -> [bool; 4] {
    let left = state[..gap].iter().rposition(|x| *x == 0);
    let right = state[gap..].iter().position(|x| *x == 0);
    let slot = [
        &state[left.map_or(0, |i| i + 1)..gap],
        &state[gap..right.map_or(4, |i| gap + i)],
    ];
    let called = slot.iter().any(|run| run.contains(&2));
    let mixed = |run: &&[u32]| run.contains(&1) && run.contains(&2);
    let split = |run: &&[u32]| {
        let ends = run.iter().position(|x| *x == 2);
        let ends = ends.zip(run.iter().rposition(|x| *x == 2));
        ends.is_some_and(|(a, b)| run[a..b].contains(&1))
    };
    let over = slot[0].last() == Some(&2) && slot[1].first() == Some(&2);
    [called, slot.iter().any(mixed), slot.iter().any(split), over]
}

/// Hidden runs that only partly lie in the base (D70). Each of four characters
/// is kept, already deleted at the base, or deleted since; one new character is
/// made beside any of them. The whole base is replaced, with and without
/// `--merge`. Each case has a document of its own, so `C` stays as it was.
#[test]
fn partly_hidden_model() {
    let states: Vec<[u32; 4]> = (0..81u32)
        .map(|k| [k % 3, k / 3 % 3, k / 9 % 3, k / 27])
        .filter(|s| s.contains(&2) && s.iter().filter(|x| **x != 1).count() > 1)
        .collect();
    // Refused and committed commands, commits that record a range at an inner
    // gap, then the cases of each shape.
    let run = |some: &[[u32; 4]]| {
        let mut case = Case::model();
        let mut counts = [0; 7];
        for (state, gap) in some.iter().flat_map(|s| (0..=4).map(move |g| (s, g))) {
            for (n, is) in counts[3..].iter_mut().zip(hidden_shape(state, gap)) {
                *n += usize::from(is);
            }
            let (doc, t, _) = case.document("abcd");
            let delete = |case: &mut Case, when| {
                for pos in (0..4).filter(|i| state[*i as usize] == when) {
                    case.peer_text(doc, [t].into(), Payload::Delete { pos, len: 1 });
                }
            };
            delete(&mut case, 1);
            let base = case.world.doc_base(BranchId::MAIN, doc);
            delete(&mut case, 2);
            let (pos, text) = (gap as u32, "X".into());
            case.peer_text(doc, [t].into(), Payload::Insert { pos, text });
            let n = state.iter().filter(|x| **x != 1).count() as u32;
            for merge in [false, true] {
                let held = case.open(key("K"));
                let draft = Draft {
                    on: BranchId([0xb7; 16]),
                    base: base.iter().copied().collect(),
                    doc,
                    merge,
                    input: DraftInput::Splices(vec![(0, n, "Z".into())]),
                };
                let intent = case.intent();
                let (decision, _) = case.edit_in(&held, actor("P"), &draft, intent, WIDE, None);
                match decision {
                    Decision::Refused(..) if !merge => counts[0] += 1,
                    Decision::Plan(_, Detail::Overlaps(list)) if merge => {
                        counts[1] += 1;
                        counts[2] += usize::from(list.iter().any(|r| r.lo == r.hi));
                    }
                    other => panic!("{state:?} {gap} {merge}: {other:?}"),
                }
            }
        }
        counts
    };
    let (states, run) = (&states, &run);
    let counts = std::thread::scope(|scope| {
        let work = |k| move || states.chunks(4).skip(k).step_by(4).map(run).collect();
        let threads: Vec<_> = (0..4).map(|k| scope.spawn(work(k))).collect();
        let done = threads.into_iter();
        done.flat_map(|t| -> Vec<[usize; 7]> { t.join().unwrap() })
            .fold([0; 7], |a, b| std::array::from_fn(|i| a[i] + b[i]))
    });
    assert_eq!(counts, [305, 305, 145, 222, 114, 18, 27]);
}

/// Study 3's claim: an insert's chain of chunks lands where the single insert
/// does. Every insert and replace on bases of 1 and 2 characters, under
/// `--merge`, so that old characters may be hidden and the new text may share
/// its gap with a concurrent one, in both orders; three chunkings of 60
/// characters (one chunk, then two and four compared with it).
#[test]
fn chunk_model() {
    let z: String = "abcdé".repeat(12);
    let done = each_batch(2, |some| {
        let (mut commands, mut comparisons) = (0, 0);
        let mut case = Case::model();
        for &(n, hidden, new) in some {
            let c = case.config(n, hidden, new);
            for (p, q) in (0..=n).flat_map(|p| (p..=n).map(move |q| (p, q))) {
                for below in [false, true] {
                    let mut whole = None;
                    // The first chunk's envelope is 277 bytes, a later one's 245.
                    for (body, chunks) in [(1 << 20, 1), (320, 2), (278, 4)] {
                        let limits = Limits { body, ..WIDE };
                        case.limit_bodies(body);
                        let mut d = draft(&c, true, (p, q - p, &z));
                        case.ordered(&mut d, &c.new, below, limits);
                        let on = case.world.ops.values().filter(|op| op.branch == d.on);
                        let inserts = on.filter(|op| matches!(op.payload, Payload::Insert { .. }));
                        assert_eq!(inserts.count(), chunks);
                        commands += 1;
                        let got = case.outcome(&d);
                        let Some(want) = &whole else {
                            whole = Some(got);
                            continue;
                        };
                        assert_eq!(&got, want, "{n} {hidden:b} {new:b} [{p}, {q}) {body}");
                        comparisons += 1;
                    }
                }
            }
        }
        (commands, comparisons)
    });
    let total = done.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert_eq!(total, (1296, 864));
}

/// The named whole-draft vectors of `docs/work/2-p5.md` 6b through the
/// command, each with `D_max` at `D - 1` and `D` and `W_max` at `W - 1` and
/// `W`, and at 6b's own limits: at the current base, and with a concurrent
/// character in front or in the middle, with and without `--merge`. The long
/// runs are short here, and a stop reason that leaves the same splices does not
/// show: `diff_v1`'s tests compare the traces.
#[test]
fn whole_vectors() {
    let azb = |x, n, y| format!("{x}{}{y}", "z".repeat(n));
    let long = "a".repeat(400);
    let vectors = [
        ("ab".into(), "ba".into()),
        ("aa".into(), "bab".into()),
        ("aab".into(), "aaab".into()),
        ("x\ny\nz\n".into(), "x\nz\n".into()),
        ("abbaab".into(), "bba".into()),
        ("a".into(), "b".repeat(100)),
        ("a".into(), "b".repeat(500)),
        (azb('a', 0, 'b'), azb('c', 0, 'd')),
        (azb('a', 10, 'b'), azb('c', 10, 'd')),
        (azb('a', 200, 'b'), azb('c', 200, 'd')),
        ("xaaaaay".into(), "xby".into()), // the pre-check refuses `D_max` 3
        (long.clone(), format!("{long}a")),
        (String::from("équ\u{1f642}"), "éq\u{1f642}ù".into()),
    ];
    let mut codes = BTreeSet::new();
    for (a, b) in &vectors {
        let chars = |s: &str| s.chars().collect::<Vec<_>>();
        let full = diff_v1::diff(&chars(a), &chars(b), u32::MAX.into(), u64::MAX);
        let (d, w) = (full.trace.d.unwrap_or(0) as u32, full.trace.w);
        let mut limits = BTreeSet::from([(d, w)]);
        limits.extend(d.checked_sub(1).map(|d| (d, w)));
        limits.extend(w.checked_sub(1).map(|w| (d, w)));
        limits.extend([(3, 10_000), (4, 10_000), (6, 10_000), (1_000, 10_000)]);
        for (d_max, w_max) in limits {
            let mut case = Case::with_limits(&[fixture("g1")], d_max, w_max);
            case.host_grant(&["P"], Caps::ALL_V1, 0);
            let limits = Limits {
                d_max,
                w_max,
                ..WIDE
            };
            let (doc, _, base) = case.document(a);
            for merge in [false, true] {
                case.whole(doc, &base, merge, b, limits);
                case.whole(doc, &base, merge, a, limits);
            }
            for (pos, text) in [(0, "X"), (a.chars().count() as u32 / 2, "Q")] {
                let (doc, t, base) = case.document(a);
                let text = text.into();
                case.peer_text(doc, [t].into(), Payload::Insert { pos, text });
                for merge in [false, true] {
                    codes.insert(match case.whole(doc, &base, merge, b, limits) {
                        Decision::Refused(code, _) => code,
                        Decision::Plan(..) => "committed",
                        Decision::Unrecorded(code) | Decision::Rejected(code, _) => code,
                    });
                }
            }
        }
    }
    let want = [
        "BaseConflict:AmbiguousSlide",
        "BaseConflict:GapBroken",
        "BaseConflict:RunBroken",
        "committed",
    ];
    assert_eq!(codes, want.into());
}

/// Every base of 1 to 3 characters over `ab`, one concurrent character in
/// every gap, every draft of at most 4, with and without `--merge`: all small
/// slides, and (twice) a slide whose intruder also lies in an overlap that
/// `--merge` skips.
#[test]
fn slide_model() {
    let words = |len: usize| {
        (0..1u32 << len).map(move |bits| {
            let letter = |i| if (bits >> i) & 1 == 0 { 'a' } else { 'b' };
            (0..len).map(letter).collect::<String>()
        })
    };
    let drafts: Vec<String> = (0..=4).flat_map(words).collect();
    let (mut committed, mut slides, mut others, mut mixed) = (0, 0, 0, 0);
    for base in (1..=3).flat_map(words) {
        let mut case = Case::model();
        for pos in 0..=base.len() as u32 {
            let (doc, t, at) = case.document(&base);
            let text = "a".into();
            case.peer_text(doc, [t].into(), Payload::Insert { pos, text });
            for draft in &drafts {
                match case.whole(doc, &at, false, draft, WIDE) {
                    Decision::Plan(..) => committed += 1,
                    Decision::Refused("BaseConflict:AmbiguousSlide", _) => slides += 1,
                    Decision::Refused(..) => others += 1,
                    Decision::Unrecorded(code) | Decision::Rejected(code, _) => panic!("{code}"),
                }
                // The first failing range names the reason: here a gap.
                if let Decision::Refused("BaseConflict:AmbiguousSlide", Detail::BaseConflict(c)) =
                    case.whole(doc, &at, true, draft, WIDE)
                {
                    let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
                        panic!("a slide's ranges")
                    };
                    if [("aab", "baba"), ("bba", "abab")].contains(&(&*base, &**draft)) && pos == 0
                    {
                        assert_eq!((hunks.len(), hunks[0].intruding.len()), (1, 1));
                        mixed += 1;
                    }
                }
            }
        }
    }
    assert_eq!(committed + slides + others, 31 * (2 * 2 + 4 * 3 + 8 * 4));
    assert!(committed > 0 && slides > 0 && others > 0);
    assert_eq!(mixed, 2);

    // A slide first, then a gap: both listed, but under `--merge` the slide.
    let mut case = Case::model();
    let (doc, t, at) = case.document("aab");
    for pos in [0, 3] {
        let text = "Q".into();
        case.peer_text(doc, [t].into(), Payload::Insert { pos, text });
    }
    for (merge, listed) in [(false, 2), (true, 1)] {
        let Decision::Refused("BaseConflict:AmbiguousSlide", Detail::BaseConflict(c)) =
            case.whole(doc, &at, merge, "abX", WIDE)
        else {
            panic!("an ambiguous slide")
        };
        let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
            panic!("a slide's ranges")
        };
        assert_eq!(hunks.len(), listed);
    }
}
