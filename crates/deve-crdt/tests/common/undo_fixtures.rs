//! Text undo fixtures: the rules v1 worked examples of
//! `docs/work/1b-undo.md` §6 (E1–E5, E7–E10, E13–E15, E18, E19) and the V1
//! shape errors of §5, with the exact U9 output every text replica must
//! give.
//!
//! Owned by U0 (`docs/work/1b-b3.md`). Implementers must not edit the
//! expected outputs here. They were derived by hand from the spec and
//! `docs/work/1a-semantics.md` §2, never from an implementation; each
//! fixture carries its derivation.
//!
//! Conventions used by every derivation below:
//!
//! - Authors: `A` = 1, `B` = 2, `C` = 3, `H` = 4 (an undoer holding
//!   `undo-any`). Ids are small integers via `from_u64`.
//! - Intents of primary ops are small integers; control ops get intents
//!   from 90 up, so no control op shares an intent key with a primary op.
//!   (Control ops are never coverable anyway, §2.)
//! - Rules v1 (D31): the horizon is empty, so a control op is effective iff
//!   no effective `Revert` lists it, and `effective_on` is all of its reach
//!   or empty (U9). An effective `Revert` reports its whole reach even
//!   where another `Undo` still hides the op (E9, E10).
//! - Each fixture lists its events in a causal order. A checkpoint applies
//!   the first `after` events in that order. For E15 the list order is the
//!   order the spec prescribes (the neutral merge before the probe).
//! - FugueMax placement (1a §2): an insert at visible position `i` of its
//!   parent version takes `leftOrigin` = the `(i−1)`-th visible character
//!   (root for `i = 0`) and `rightOrigin` = the next node in the full
//!   traversal, invisible nodes included, or `end`. If `leftOrigin` has no
//!   right child (counting invisible ones) the new character becomes its
//!   right child; otherwise the left child of `rightOrigin`.

use super::order::delivery_orders;
use deve_crdt::text::{TextReplica, VisibleChar};
use deve_crdt::{ControlState, ReplayError, UndoneOp};
use deve_model::{ActorId, CharId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};

/// Author `A`.
pub const A: u64 = 1;
/// Author `B`.
pub const B: u64 = 2;
/// Author `C`.
pub const C: u64 = 3;
/// Author `H`, the undoer of the spec's examples.
pub const H: u64 = 4;

/// The U9 output of a replica at one version.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextUndoOutput {
    /// Expected `visible()`.
    pub visible: Vec<VisibleChar>,
    /// Expected `undone()`.
    pub undone: Vec<UndoneOp>,
    /// Expected `control()`.
    pub control: Vec<ControlState>,
}

/// An intermediate result the spec states: the output after applying the
/// first `after` events of the fixture, in list order.
pub struct TextCheckpoint {
    /// Number of events applied, from the start of the list.
    pub after: usize,
    /// Output at that version.
    pub expected: TextUndoOutput,
}

/// One undo fixture: an event set and the output after all of it.
pub struct TextUndoFixture {
    /// Name, with the spec locator.
    pub name: String,
    /// The events, listed in a causal order.
    pub events: Vec<TextEvent>,
    /// Output after all events, in every causal delivery order.
    pub expected: TextUndoOutput,
    /// Intermediate results, as prefixes of `events`.
    pub checkpoints: Vec<TextCheckpoint>,
}

/// One validity fixture: a valid setup, then one probe event and the result
/// of applying it. On `Err` the replica must be unchanged.
pub struct TextErrorFixture {
    /// Name, with the spec locator.
    pub name: String,
    /// Valid events, listed in a causal order.
    pub setup: Vec<TextEvent>,
    /// The event under test.
    pub probe: TextEvent,
    /// What `apply(probe)` returns.
    pub expected: Result<(), ReplayError>,
}

/// The op ID `n`.
pub fn op(n: u64) -> OpId {
    OpId::from_u64(n)
}

/// The frontier naming `ids`.
pub fn parents(ids: &[u64]) -> Frontier {
    ids.iter().map(|&p| op(p)).collect()
}

/// The intent key `(author, intent)`.
pub fn key(author: u64, intent: u64) -> IntentKey {
    IntentKey {
        author: ActorId::from_u64(author),
        intent: IntentId::from_u64(intent),
    }
}

fn event(id: u64, author: u64, intent: u64, text_parents: &[u64], op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(author),
        intent: IntentId::from_u64(intent),
        text_parents: parents(text_parents),
        auth_deps: Frontier::root(),
        op,
    }
}

/// An insert with an explicit intent.
pub fn insert(
    id: u64,
    author: u64,
    intent: u64,
    text_parents: &[u64],
    pos: u32,
    text: &str,
) -> TextEvent {
    let text = text.to_owned();
    event(
        id,
        author,
        intent,
        text_parents,
        TextOp::Insert { pos, text },
    )
}

/// A delete with an explicit intent.
pub fn delete(
    id: u64,
    author: u64,
    intent: u64,
    text_parents: &[u64],
    pos: u32,
    len: u32,
) -> TextEvent {
    event(
        id,
        author,
        intent,
        text_parents,
        TextOp::Delete { pos, len },
    )
}

/// An `Undo` of the intent `(target_author, target_intent)`.
pub fn undo(
    id: u64,
    author: u64,
    intent: u64,
    text_parents: &[u64],
    target_author: u64,
    target_intent: u64,
) -> TextEvent {
    let target = key(target_author, target_intent);
    event(id, author, intent, text_parents, TextOp::Undo { target })
}

/// A `Revert` of `targets`, in the order given (fixtures for unsorted lists
/// pass them unsorted on purpose).
pub fn revert(
    id: u64,
    author: u64,
    intent: u64,
    text_parents: &[u64],
    targets: &[u64],
) -> TextEvent {
    let targets = targets.iter().map(|&t| op(t)).collect();
    event(id, author, intent, text_parents, TextOp::Revert { targets })
}

/// Visible characters from runs `(insert op, first offset, text, author)`:
/// the run's characters get consecutive offsets.
pub fn chars(runs: &[(u64, u32, &str, u64)]) -> Vec<VisibleChar> {
    let mut out = Vec::new();
    for &(insert_op, first, text, author) in runs {
        for (k, value) in (0u32..).zip(text.chars()) {
            out.push(VisibleChar {
                id: CharId {
                    op: op(insert_op),
                    offset: first + k,
                },
                value,
                author: ActorId::from_u64(author),
            });
        }
    }
    out
}

/// `undone()` from `(op, covered_by)` pairs.
pub fn undone(list: &[(u64, &[u64])]) -> Vec<UndoneOp> {
    list.iter()
        .map(|&(o, by)| UndoneOp {
            op: op(o),
            covered_by: by.iter().map(|&u| op(u)).collect(),
        })
        .collect()
}

/// `control()` from `(id, author, effective_on)` triples.
pub fn control(list: &[(u64, u64, &[u64])]) -> Vec<ControlState> {
    list.iter()
        .map(|&(c, author, on)| ControlState {
            id: op(c),
            author: ActorId::from_u64(author),
            effective_on: on.iter().map(|&o| op(o)).collect(),
        })
        .collect()
}

fn out(
    visible: Vec<VisibleChar>,
    undone: Vec<UndoneOp>,
    control: Vec<ControlState>,
) -> TextUndoOutput {
    TextUndoOutput {
        visible,
        undone,
        control,
    }
}

fn at(after: usize, expected: TextUndoOutput) -> TextCheckpoint {
    TextCheckpoint { after, expected }
}

/// The non-empty rebuild base E7 fixes after `dw` (spec E7 step 5): the
/// version `{12}` of [`e7`]. It is a critical version (every earlier event
/// is in the past of every later one), `w` is not visible there, and its
/// visible text is `bckLRzQS`. A test using it must reject it, or use it
/// with `w`'s record fetched by stable ID.
pub fn e7_rebuild_base() -> Frontier {
    parents(&[12])
}

/// E7 alone, for tests that need its statistics (U13).
pub fn e7() -> TextUndoFixture {
    // E7, an old delete undone across critical versions. The spec leaves the
    // history open; these values are a choice. L = "L" (op 2), w = "word"
    // (op 3), R = "R" (op 4), each its own intent of A. Every later edit is
    // in the head (left of L: ops 6 and 10 hang off L's left side) or the
    // tail (right of R); nothing lands in the gaps L|w or w|R, nothing but
    // dw deletes a char of w, and nothing deletes L or R.
    //
    //  id  author parents  op                     visible after
    //   1  A      {}       ins "ab" @0            ab
    //   2  A      {1}      ins "L" @2             abL       L right child of b (1,1)
    //   3  A      {2}      ins "word" @3          abLword   w0 right child of L, rO end
    //   4  A      {3}      ins "R" @7             abLwordR  R right child of (3,3)
    //   5  A      {4}      ins "yz" @8            abLwordRyz
    //   6  A      {5}      ins "c" @2             abcLwordRyz  lO b has a right child
    //                                             (L), so c is L's left child
    //   7  B      {5}      ins "Q" @10 (end)      ... Q right child of z (5,1)
    //   8  A      {6,7}    del @0 len 1 (a)       bcLwordRyzQ       critical
    //   9  B      {8}      del @3 len 4 (= dw)    bcLRyzQ           targets (3,0..=3)
    //  10  A      {9}      ins "k" @2             bckLRyzQ  lO c (6,0), no right
    //                                             child, rO = L: k right child of c
    //  11  B      {9}      ins "S" @7 (end)       S right child of Q
    //  12  A      {10,11}  del @5 len 1 (y)       bckLRzQS          critical (base)
    //  13  A      {12}     ins "e" @0             root has a right child (a), rO =
    //                                             a: e is a's left child
    //  14  B      {12}     ins "T" @8 (end)       T right child of S
    //  15  A      {13,14}  ins "f" @1             efbckLRzQST  lO e, no right child,
    //                                             rO a: f right child of e
    //  16  B      {15}     Undo (B, 9)            efbckLwordRzQST
    //  17  A      {16}     ins "!" @15 (end)      efbckLwordRzQST!  lO T (14,0)
    //
    // (B, 9) holds only op 9, so op 16 covers {9} and is effective; w's
    // chars come back with their original ids and author A. Op 17's
    // position 15 is only in range because the undo made w visible again.
    let events = vec![
        insert(1, A, 1, &[], 0, "ab"),
        insert(2, A, 2, &[1], 2, "L"),
        insert(3, A, 3, &[2], 3, "word"),
        insert(4, A, 4, &[3], 7, "R"),
        insert(5, A, 5, &[4], 8, "yz"),
        insert(6, A, 6, &[5], 2, "c"),
        insert(7, B, 7, &[5], 10, "Q"),
        delete(8, A, 8, &[6, 7], 0, 1),
        delete(9, B, 9, &[8], 3, 4),
        insert(10, A, 10, &[9], 2, "k"),
        insert(11, B, 11, &[9], 7, "S"),
        delete(12, A, 12, &[10, 11], 5, 1),
        insert(13, A, 13, &[12], 0, "e"),
        insert(14, B, 14, &[12], 8, "T"),
        insert(15, A, 15, &[13, 14], 1, "f"),
        undo(16, B, 90, &[15], B, 9),
        insert(17, A, 17, &[16], 15, "!"),
    ];
    let before_undo = chars(&[
        (13, 0, "e", A),
        (15, 0, "f", A),
        (1, 1, "b", A),
        (6, 0, "c", A),
        (10, 0, "k", A),
        (2, 0, "L", A),
        (4, 0, "R", A),
        (5, 1, "z", A),
        (7, 0, "Q", B),
        (11, 0, "S", B),
        (14, 0, "T", B),
    ]);
    let after_undo = chars(&[
        (13, 0, "e", A),
        (15, 0, "f", A),
        (1, 1, "b", A),
        (6, 0, "c", A),
        (10, 0, "k", A),
        (2, 0, "L", A),
        (3, 0, "word", A),
        (4, 0, "R", A),
        (5, 1, "z", A),
        (7, 0, "Q", B),
        (11, 0, "S", B),
        (14, 0, "T", B),
    ]);
    let mut final_text = after_undo.clone();
    final_text.extend(chars(&[(17, 0, "!", A)]));
    TextUndoFixture {
        name: "E7: an old delete undone across critical versions".into(),
        events,
        expected: out(final_text, undone(&[(9, &[16])]), control(&[(16, B, &[9])])),
        checkpoints: vec![
            at(
                8,
                out(
                    chars(&[
                        (1, 1, "b", A),
                        (6, 0, "c", A),
                        (2, 0, "L", A),
                        (3, 0, "word", A),
                        (4, 0, "R", A),
                        (5, 0, "yz", A),
                        (7, 0, "Q", B),
                    ]),
                    vec![],
                    vec![],
                ),
            ),
            at(
                9,
                out(
                    chars(&[
                        (1, 1, "b", A),
                        (6, 0, "c", A),
                        (2, 0, "L", A),
                        (4, 0, "R", A),
                        (5, 0, "yz", A),
                        (7, 0, "Q", B),
                    ]),
                    vec![],
                    vec![],
                ),
            ),
            at(
                12,
                out(
                    chars(&[
                        (1, 1, "b", A),
                        (6, 0, "c", A),
                        (10, 0, "k", A),
                        (2, 0, "L", A),
                        (4, 0, "R", A),
                        (5, 1, "z", A),
                        (7, 0, "Q", B),
                        (11, 0, "S", B),
                    ]),
                    vec![],
                    vec![],
                ),
            ),
            at(15, out(before_undo, vec![], vec![])),
            at(
                16,
                out(after_undo, undone(&[(9, &[16])]), control(&[(16, B, &[9])])),
            ),
        ],
    }
}

/// E18 with the ids `[i, u, r, s]` assigned to the four ops: `i` inserts
/// `x`, `u` undoes it, `r = Revert([u])`, `s = Revert([u, r])` (targets
/// sorted by id).
pub fn e18(ids: [u64; 4]) -> TextUndoFixture {
    // s is effective (nothing lists it). r is listed by s, which is
    // effective, so r is not. u is listed by r (not effective) and s
    // (effective), so u is not: x stays visible. reach(u) = reach(r) =
    // reach(s) = {i}, so control() = u: {}, r: {}, s: {i} (spec E18 step 4),
    // sorted by whichever ids the ops got.
    let [i, u, r, s] = ids;
    let mut s_targets = [u, r];
    s_targets.sort_unstable();
    let mut final_control = [(u, A, &[][..]), (r, A, &[][..]), (s, A, &[i][..])];
    final_control.sort_unstable_by_key(|&(id, _, _)| id);
    let mut after_r = [(u, A, &[][..]), (r, A, &[i][..])];
    after_r.sort_unstable_by_key(|&(id, _, _)| id);
    TextUndoFixture {
        name: format!("E18: batch Revert over a chain, ids i={i} u={u} r={r} s={s}"),
        events: vec![
            insert(i, A, 1, &[], 0, "x"),
            undo(u, A, 90, &[i], A, 1),
            revert(r, A, 91, &[u], &[u]),
            revert(s, A, 92, &[r], &s_targets),
        ],
        expected: out(chars(&[(i, 0, "x", A)]), vec![], control(&final_control)),
        checkpoints: vec![
            at(
                2,
                out(vec![], undone(&[(i, &[u])]), control(&[(u, A, &[i])])),
            ),
            at(3, out(chars(&[(i, 0, "x", A)]), vec![], control(&after_r))),
        ],
    }
}

/// Every permutation of `[1, 2, 3, 4]`, in lexicographic order.
fn permutations4() -> Vec<[u64; 4]> {
    let mut all = Vec::new();
    for a in 1..=4 {
        for b in 1..=4 {
            for c in 1..=4 {
                for d in 1..=4 {
                    let p = [a, b, c, d];
                    if (1..=4).all(|n| p.contains(&n)) {
                        all.push(p);
                    }
                }
            }
        }
    }
    all
}

/// All rules v1 text undo fixtures.
pub fn text_undo_fixtures() -> Vec<TextUndoFixture> {
    let mut v = Vec::new();

    // E1, concurrent deletes. o1 = A inserts "ab" (a, b = (1,0), (1,1)).
    // d1 (B, b1) and d2 (C, c1) both delete b at {o1}. u1 = B undoes (B, 1)
    // after d1: covers d1 only, so d2 still hides b: "a". u2 = C undoes
    // (C, 1) after d2: covers d2. Both deletes undone, b back with id (1,1)
    // and author A. Undoers are the deleters (undo-own): a choice.
    v.push(TextUndoFixture {
        name: "E1: concurrent deletes".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "ab"),
            delete(2, B, 1, &[1], 1, 1),
            delete(3, C, 1, &[1], 1, 1),
            undo(4, B, 90, &[2], B, 1),
            undo(5, C, 90, &[3], C, 1),
        ],
        expected: out(
            chars(&[(1, 0, "ab", A)]),
            undone(&[(2, &[4]), (3, &[5])]),
            control(&[(4, B, &[2]), (5, C, &[3])]),
        ),
        checkpoints: vec![
            at(3, out(chars(&[(1, 0, "a", A)]), vec![], vec![])),
            at(
                4,
                out(
                    chars(&[(1, 0, "a", A)]),
                    undone(&[(2, &[4])]),
                    control(&[(4, B, &[2])]),
                ),
            ),
        ],
    });

    // E2, others' text survives. o1 = A inserts "hello" (chain (1,0..=4)).
    // o2 = B inserts X at 2 of {o1}: lO = e (1,1), which already has a right
    // child (1,2), so X is the left child of rO = (1,2): heXllo. u = H
    // undoes (A, 1): covers o1 only, so only X stays visible. r = H reverts
    // u: u cancelled, every CharId unchanged. reach(r) = reach(u) = {o1}.
    let hexllo = chars(&[(1, 0, "he", A), (2, 0, "X", B), (1, 2, "llo", A)]);
    v.push(TextUndoFixture {
        name: "E2: others' text survives".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "hello"),
            insert(2, B, 1, &[1], 2, "X"),
            undo(3, H, 90, &[2], A, 1),
            revert(4, H, 91, &[3], &[3]),
        ],
        expected: out(
            hexllo.clone(),
            vec![],
            control(&[(3, H, &[]), (4, H, &[1])]),
        ),
        checkpoints: vec![
            at(2, out(hexllo, vec![], vec![])),
            at(
                3,
                out(
                    chars(&[(2, 0, "X", B)]),
                    undone(&[(1, &[3])]),
                    control(&[(3, H, &[1])]),
                ),
            ),
        ],
    });

    // E3, a new undo beats a concurrent revert of an older one. o1 = A
    // inserts x. u0 = H undoes (A, 1); r = A reverts u0. u = H undoes
    // (A, 1) again with parents {o1}, concurrent with u0 and r. r is
    // effective, u0 is not, u is effective and covers o1: empty text. Both
    // of H's devices are modelled as the one actor H (a choice).
    v.push(TextUndoFixture {
        name: "E3: a new undo beats a concurrent revert of an older one".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, A, 91, &[2], &[2]),
            undo(4, H, 92, &[1], A, 1),
        ],
        expected: out(
            vec![],
            undone(&[(1, &[4])]),
            control(&[(2, H, &[]), (3, A, &[1]), (4, H, &[1])]),
        ),
        checkpoints: vec![at(
            3,
            out(
                chars(&[(1, 0, "x", A)]),
                vec![],
                control(&[(2, H, &[]), (3, A, &[1])]),
            ),
        )],
    });

    // E4, coverage is the replay past. o1 = A inserts p in (A, 1); u1 = H
    // undoes (A, 1) at {o1}; o2 = A inserts q at 1 of {o1}, also in (A, 1),
    // concurrent with u1 (q is the right child of p). u1 covers o1 only:
    // the text is q. Delivery orders cover both arrival orders.
    v.push(TextUndoFixture {
        name: "E4: coverage is the replay past".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "p"),
            undo(2, H, 90, &[1], A, 1),
            insert(3, A, 1, &[1], 1, "q"),
        ],
        expected: out(
            chars(&[(3, 0, "q", A)]),
            undone(&[(1, &[2])]),
            control(&[(2, H, &[1])]),
        ),
        checkpoints: vec![at(
            2,
            out(vec![], undone(&[(1, &[2])]), control(&[(2, H, &[1])])),
        )],
    });

    // E5, author-scoped intents. o1 = A inserts m and o2 = B inserts n,
    // concurrently at 0 of {}, both with IntentId 7. Both are right children
    // of the root with rO end; ascending CharId puts m first: mn. u = H
    // undoes (A, 7): covers o1 only: n.
    v.push(TextUndoFixture {
        name: "E5: author-scoped intents".into(),
        events: vec![
            insert(1, A, 7, &[], 0, "m"),
            insert(2, B, 7, &[], 0, "n"),
            undo(3, H, 90, &[1, 2], A, 7),
        ],
        expected: out(
            chars(&[(2, 0, "n", B)]),
            undone(&[(1, &[3])]),
            control(&[(3, H, &[1])]),
        ),
        checkpoints: vec![at(
            2,
            out(chars(&[(1, 0, "m", A), (2, 0, "n", B)]), vec![], vec![]),
        )],
    });

    v.push(e7());

    // E8, insert and delete in one intent. o1 = A inserts "abc"; d1 = A
    // deletes b at {o1}, also in (A, 1). u = A undoes (A, 1): covers o1 and
    // d1; o1 undone hides a, b, c: empty. r = A reverts u: both back: ac.
    v.push(TextUndoFixture {
        name: "E8: insert and delete in one intent".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "abc"),
            delete(2, A, 1, &[1], 1, 1),
            undo(3, A, 90, &[2], A, 1),
            revert(4, A, 91, &[3], &[3]),
        ],
        expected: out(
            chars(&[(1, 0, "a", A), (1, 2, "c", A)]),
            vec![],
            control(&[(3, A, &[]), (4, A, &[1, 2])]),
        ),
        checkpoints: vec![
            at(
                2,
                out(chars(&[(1, 0, "a", A), (1, 2, "c", A)]), vec![], vec![]),
            ),
            at(
                3,
                out(
                    vec![],
                    undone(&[(1, &[3]), (2, &[3])]),
                    control(&[(3, A, &[1, 2])]),
                ),
            ),
        ],
    });

    // E9, revert one specific undo. o1 = A inserts x in (A, 1); U0 = A
    // undoes (A, 1): covers {o1}. o2 = A inserts y at 0 of {o1, U0}, in
    // (A, 1): nothing is visible there; lO = root, which has a right child
    // (x), so y is the left child of rO = x. U1 = A undoes (A, 1): covers
    // {o1, o2}: empty. R = Revert([U1]): U1 cancelled; U0 still covers o1:
    // y. R is effective, so it reports its whole reach {o1, o2}.
    v.push(TextUndoFixture {
        name: "E9: revert one specific undo".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            insert(3, A, 1, &[2], 0, "y"),
            undo(4, A, 91, &[3], A, 1),
            revert(5, A, 92, &[4], &[4]),
        ],
        expected: out(
            chars(&[(3, 0, "y", A)]),
            undone(&[(1, &[2])]),
            control(&[(2, A, &[1]), (4, A, &[]), (5, A, &[1, 3])]),
        ),
        checkpoints: vec![
            at(
                2,
                out(vec![], undone(&[(1, &[2])]), control(&[(2, A, &[1])])),
            ),
            at(
                3,
                out(
                    chars(&[(3, 0, "y", A)]),
                    undone(&[(1, &[2])]),
                    control(&[(2, A, &[1])]),
                ),
            ),
            at(
                4,
                out(
                    vec![],
                    undone(&[(1, &[2, 4]), (3, &[4])]),
                    control(&[(2, A, &[1]), (4, A, &[1, 3])]),
                ),
            ),
        ],
    });

    // E20, an undone insert still counts for placement (found by U1).
    // x (op 1, intent (A,1)); U (op 2) undoes (A,1): x hidden. y (op 3,
    // intent (A,2)) at 0 of {x, U}: nothing visible, lO = root, which has
    // a right child (x, invisible but inserted), so y is the left child of
    // rO = x: y precedes x. R (op 4) reverts U: x reappears after y. A
    // replica that skips undone characters when choosing origins makes y a
    // right sibling of x under root and, with id(y) > id(x), orders it
    // after x.
    v.push(TextUndoFixture {
        name: "E20: undone inserts count for placement".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            insert(3, A, 2, &[2], 0, "y"),
            revert(4, A, 91, &[3], &[2]),
        ],
        expected: out(
            chars(&[(3, 0, "y", A), (1, 0, "x", A)]),
            vec![],
            control(&[(2, A, &[]), (4, A, &[1])]),
        ),
        checkpoints: vec![at(
            3,
            out(
                chars(&[(3, 0, "y", A)]),
                undone(&[(1, &[2])]),
                control(&[(2, A, &[1])]),
            ),
        )],
    });

    // E10, concurrent undos are distinct. i (op 1) = A inserts x. U1
    // (op 2, H) and U2 (op 3, A) both undo (A, 1) at {i}. R (op 4, H)
    // reverts U1 at {U1}. Listed as i, U1, R, U2. All applied: U2 is
    // effective and covers i: hidden. R is effective with reach {i}.
    // With only i, U1, R: x visible.
    let e10_events = vec![
        insert(1, A, 1, &[], 0, "x"),
        undo(2, H, 90, &[1], A, 1),
        revert(4, H, 91, &[2], &[2]),
        undo(3, A, 92, &[1], A, 1),
    ];
    let e10_control = control(&[(2, H, &[]), (3, A, &[1]), (4, H, &[1])]);
    let e10_after_r = out(
        chars(&[(1, 0, "x", A)]),
        vec![],
        control(&[(2, H, &[]), (4, H, &[1])]),
    );
    v.push(TextUndoFixture {
        name: "E10: concurrent undos are distinct".into(),
        events: e10_events.clone(),
        expected: out(vec![], undone(&[(1, &[3])]), e10_control.clone()),
        checkpoints: vec![
            at(
                2,
                out(vec![], undone(&[(1, &[2])]), control(&[(2, H, &[1])])),
            ),
            at(3, e10_after_r.clone()),
        ],
    });

    // E13, the prepare and effect versions differ. E10 plus y (op 5, B)
    // inserted at 1 with parents {R}: at {i, U1, R}, x is visible, so
    // position 1 is valid; lO = x, which has no right child: y is x's right
    // child with rO end. Listed as i, U1, R, y, U2. All applied: x hidden
    // by U2, y visible: "y".
    let mut e13_events = e10_events;
    e13_events.insert(3, insert(5, B, 1, &[4], 1, "y"));
    v.push(TextUndoFixture {
        name: "E13: the prepare and effect versions differ".into(),
        events: e13_events,
        expected: out(chars(&[(5, 0, "y", B)]), undone(&[(1, &[3])]), e10_control),
        checkpoints: vec![
            at(3, e10_after_r),
            at(
                4,
                out(
                    chars(&[(1, 0, "x", A), (5, 0, "y", B)]),
                    vec![],
                    control(&[(2, H, &[]), (4, H, &[1])]),
                ),
            ),
        ],
    });

    // E14, a three-level chain: i inserts x, u undoes it, r reverts u, s
    // reverts r. Reverse topological evaluation: s effective; r cancelled;
    // u effective; x hidden. After each step: x, "", x, "".
    v.push(TextUndoFixture {
        name: "E14: a three-level chain".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            revert(3, A, 91, &[2], &[2]),
            revert(4, A, 92, &[3], &[3]),
        ],
        expected: out(
            vec![],
            undone(&[(1, &[2])]),
            control(&[(2, A, &[1]), (3, A, &[]), (4, A, &[1])]),
        ),
        checkpoints: vec![
            at(1, out(chars(&[(1, 0, "x", A)]), vec![], vec![])),
            at(
                2,
                out(vec![], undone(&[(1, &[2])]), control(&[(2, A, &[1])])),
            ),
            at(
                3,
                out(
                    chars(&[(1, 0, "x", A)]),
                    vec![],
                    control(&[(2, A, &[]), (3, A, &[1])]),
                ),
            ),
        ],
    });

    // E15, retreat of one of two competing reverts. i (1) inserts x; u (2)
    // undoes it; r1 (3) and r2 (4) each revert u at {u}; r3 (5) = Revert([u])
    // at {r1, r2}, a neutral merge; y (6, B) at 1 with parents {r2}. At
    // {i, u, r2}, u is cancelled by r2, so x is visible and position 1 is
    // valid: y is x's right child, rO end. To interpret y the walker
    // retreats r1 and r3, and u must stay cancelled by r2. The list order is
    // the prescribed one (r3 before y). All reverts are effective, u is not:
    // xy.
    let e15_control = control(&[(2, H, &[]), (3, H, &[1]), (4, H, &[1]), (5, H, &[1])]);
    v.push(TextUndoFixture {
        name: "E15: retreat of one of two competing reverts".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, H, 90, &[1], A, 1),
            revert(3, H, 91, &[2], &[2]),
            revert(4, H, 92, &[2], &[2]),
            revert(5, H, 93, &[3, 4], &[2]),
            insert(6, B, 1, &[4], 1, "y"),
        ],
        expected: out(
            chars(&[(1, 0, "x", A), (6, 0, "y", B)]),
            vec![],
            e15_control.clone(),
        ),
        checkpoints: vec![
            at(
                2,
                out(vec![], undone(&[(1, &[2])]), control(&[(2, H, &[1])])),
            ),
            at(
                4,
                out(
                    chars(&[(1, 0, "x", A)]),
                    vec![],
                    control(&[(2, H, &[]), (3, H, &[1]), (4, H, &[1])]),
                ),
            ),
            at(5, out(chars(&[(1, 0, "x", A)]), vec![], e15_control)),
        ],
    });

    // E18 in every assignment of the ids 1..=4 to (i, u, r, s). The
    // identity assignment is the first.
    for ids in permutations4() {
        v.push(e18(ids));
    }

    // E19, multi-document scope, text part. Intent K = (A, 5) inserts x in
    // D1 (op 11) and y in D2 (op 21) and makes no tree move. A text fixture
    // is one document, so each document is its own fixture; the two Undos
    // (12, 22) share the undoer's own intent 95, and each takes effect in
    // its own document. The tree half (a tree Undo of K is EmptyUndo; with
    // one tree move in K, a third Undo covers it) is in
    // `tree_undo_fixtures`.
    v.push(TextUndoFixture {
        name: "E19: multi-document intent, document D1".into(),
        events: vec![insert(11, A, 5, &[], 0, "x"), undo(12, A, 95, &[11], A, 5)],
        expected: out(vec![], undone(&[(11, &[12])]), control(&[(12, A, &[11])])),
        checkpoints: vec![at(1, out(chars(&[(11, 0, "x", A)]), vec![], vec![]))],
    });
    v.push(TextUndoFixture {
        name: "E19: multi-document intent, document D2".into(),
        events: vec![insert(21, A, 5, &[], 0, "y"), undo(22, A, 95, &[21], A, 5)],
        expected: out(vec![], undone(&[(21, &[22])]), control(&[(22, A, &[21])])),
        checkpoints: vec![at(1, out(chars(&[(21, 0, "y", A)]), vec![], vec![]))],
    });

    // E22, control ops are not coverable (U4 review). x (op 1) is in
    // (A, 1). u1 (op 2) undoes (A, 1) with its own intent (A, 5): x
    // hidden. y (op 3) is a primary op in (A, 5), the same key as u1. u2
    // (op 4) undoes (A, 5): it covers y only, never u1, so x stays hidden
    // and y is hidden too. A replica that lets u2 cover u1 cancels u1 and
    // shows x.
    v.push(TextUndoFixture {
        name: "E22: control ops are not coverable".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 5, &[1], A, 1),
            insert(3, A, 5, &[2], 0, "y"),
            undo(4, A, 6, &[3], A, 5),
        ],
        expected: out(
            vec![],
            undone(&[(1, &[2]), (3, &[4])]),
            control(&[(2, A, &[1]), (4, A, &[3])]),
        ),
        checkpoints: vec![at(
            3,
            out(
                chars(&[(3, 0, "y", A)]),
                undone(&[(1, &[2])]),
                control(&[(2, A, &[1])]),
            ),
        )],
    });

    // E21, a hidden right origin orders concurrent siblings (U1 review).
    // a (op 1, A) and b (op 2, B) are concurrent roots: right children of
    // root with right origin end, so a before b by CharId. u (op 3, B)
    // undoes b. x (op 6) at 1 of {1}: lO = a, rO = end (b is not in that
    // version), a has no right child: x is a's right child with rO = end.
    // y (op 5) at 1 of {1, 3}: lO = a, rO = the hidden b, a has no right
    // child there: y is a's right child with rO = b. Right siblings go by
    // right origin in reverse list order, end last in the list, so x (end)
    // precedes y (b): after R (op 7) reverts u, "axyb". The delete (op 8)
    // at 1 of {7} removes x: "ayb". A replica that skips the hidden right
    // origin gives y rO = end too, orders y before x by id (5 < 6), and
    // deletes y instead.
    v.push(TextUndoFixture {
        name: "E21: a hidden right origin orders concurrent siblings".into(),
        events: vec![
            insert(1, A, 1, &[], 0, "a"),
            insert(2, B, 1, &[], 0, "b"),
            undo(3, B, 90, &[2], B, 1),
            insert(6, A, 2, &[1], 1, "x"),
            insert(5, A, 3, &[1, 3], 1, "y"),
            revert(7, B, 91, &[5, 6], &[3]),
            delete(8, A, 4, &[7], 1, 1),
        ],
        expected: out(
            chars(&[(1, 0, "a", A), (5, 0, "y", A), (2, 0, "b", B)]),
            vec![],
            control(&[(3, B, &[]), (7, B, &[2])]),
        ),
        checkpoints: vec![at(
            6,
            out(
                chars(&[
                    (1, 0, "a", A),
                    (6, 0, "x", A),
                    (5, 0, "y", A),
                    (2, 0, "b", B),
                ]),
                vec![],
                control(&[(3, B, &[]), (7, B, &[2])]),
            ),
        )],
    });

    v
}

/// V1 shape errors (spec §5) and their non-errors. Every probe has a single
/// fault and all of its parents present, except the two precedence
/// fixtures, which say so.
pub fn text_undo_errors() -> Vec<TextErrorFixture> {
    let mut v = Vec::new();
    let ab = || insert(1, A, 1, &[], 0, "ab");
    // Two sequential undos of (A, 1), both valid Revert targets.
    let two_undos = || vec![ab(), undo(2, H, 90, &[1], A, 1), undo(3, H, 91, &[2], A, 1)];
    let fixture = |name: &str, setup, probe, expected| TextErrorFixture {
        name: name.to_owned(),
        setup,
        probe,
        expected,
    };

    v.push(fixture(
        "V1 EmptyUndo: the target intent has no op at all",
        vec![ab()],
        undo(2, A, 90, &[1], A, 2),
        Err(ReplayError::EmptyUndo(op(2))),
    ));
    v.push(fixture(
        "V1 EmptyUndo: the intent id exists, but for another author",
        vec![ab()],
        undo(2, H, 90, &[1], B, 1),
        Err(ReplayError::EmptyUndo(op(2))),
    ));
    v.push(fixture(
        "V1 EmptyUndo: the intent's only op is concurrent, not in the past",
        vec![ab(), insert(2, A, 2, &[], 0, "c")],
        undo(3, A, 90, &[1], A, 2),
        Err(ReplayError::EmptyUndo(op(3))),
    ));
    v.push(fixture(
        "V1 EmptyUndo: an Undo at the empty version",
        vec![ab()],
        undo(2, A, 90, &[], A, 1),
        Err(ReplayError::EmptyUndo(op(2))),
    ));
    v.push(fixture(
        "V1 EmptyUndo: control ops are not coverable",
        vec![ab(), undo(2, H, 90, &[1], A, 1)],
        undo(3, H, 91, &[2], H, 90),
        Err(ReplayError::EmptyUndo(op(3))),
    ));
    v.push(fixture(
        "V1/V3: an Undo of another author's intent is not a replica error",
        vec![ab()],
        undo(2, H, 90, &[1], A, 1),
        Ok(()),
    ));
    v.push(fixture(
        "V1 precedence: MissingParent before EmptyUndo",
        vec![ab()],
        undo(2, A, 90, &[50], A, 2),
        Err(ReplayError::MissingParent {
            event: op(2),
            parent: op(50),
        }),
    ));
    v.push(fixture(
        "V1 precedence: DuplicateEvent before EmptyUndo",
        vec![ab()],
        undo(1, A, 90, &[], A, 2),
        Err(ReplayError::DuplicateEvent(op(1))),
    ));

    v.push(fixture(
        "V1 InvalidRevert: empty target list",
        two_undos(),
        revert(4, H, 92, &[3], &[]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: unsorted target list",
        two_undos(),
        revert(4, H, 92, &[3], &[3, 2]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: duplicate target",
        two_undos(),
        revert(4, H, 92, &[3], &[2, 2]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: the target is a primary op",
        two_undos(),
        revert(4, H, 92, &[3], &[1]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: a primary op mixed into a valid list",
        two_undos(),
        revert(4, H, 92, &[3], &[1, 2]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: the target is a control op on a sibling branch",
        vec![ab(), undo(2, H, 90, &[1], A, 1), undo(3, H, 91, &[1], A, 1)],
        revert(4, H, 92, &[2], &[3]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1 InvalidRevert: the target was never applied",
        two_undos(),
        revert(4, H, 92, &[3], &[99]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v.push(fixture(
        "V1: a sorted Revert of two control ops in its past is valid",
        two_undos(),
        revert(4, H, 92, &[3], &[2, 3]),
        Ok(()),
    ));
    // Control ops reach their targets through text_parents only; auth_deps
    // never count (U1 review).
    let mut via_auth = undo(2, A, 90, &[], A, 1);
    via_auth.auth_deps = parents(&[1]);
    v.push(fixture(
        "V1 EmptyUndo: the intent's op is reachable only through auth_deps",
        vec![ab()],
        via_auth,
        Err(ReplayError::EmptyUndo(op(2))),
    ));
    let mut via_auth = revert(3, A, 91, &[1], &[2]);
    via_auth.auth_deps = parents(&[2]);
    v.push(fixture(
        "V1 InvalidRevert: the target is reachable only through auth_deps",
        vec![ab(), undo(2, A, 90, &[1], A, 1)],
        via_auth,
        Err(ReplayError::InvalidRevert(op(3))),
    ));
    // A valid first target does not excuse an invalid later one.
    v.push(fixture(
        "V1 InvalidRevert: a valid control op followed by a primary op",
        vec![
            insert(1, A, 1, &[], 0, "x"),
            undo(2, A, 90, &[1], A, 1),
            insert(3, A, 2, &[2], 0, "y"),
        ],
        revert(4, A, 91, &[3], &[2, 3]),
        Err(ReplayError::InvalidRevert(op(4))),
    ));
    v
}

fn output<R: TextReplica>(replica: &R) -> TextUndoOutput {
    out(replica.visible(), replica.undone(), replica.control())
}

/// Runs every undo fixture in its list order, in up to `limit` causal
/// delivery orders, and at every checkpoint, comparing all three U9
/// outputs.
pub fn check_text_undo_fixtures<R: TextReplica>(limit: usize) {
    for f in text_undo_fixtures() {
        let list_order: Vec<usize> = (0..f.events.len()).collect();
        let mut orders = delivery_orders(&f.events, limit);
        orders.push(list_order);
        for order in orders {
            let mut replica = R::default();
            for &i in &order {
                replica
                    .apply(&f.events[i])
                    .unwrap_or_else(|e| panic!("{}: order {order:?}: {e}", f.name));
            }
            assert_eq!(output(&replica), f.expected, "{}: order {order:?}", f.name);
        }
        for cp in &f.checkpoints {
            let mut replica = R::default();
            for e in &f.events[..cp.after] {
                replica
                    .apply(e)
                    .unwrap_or_else(|err| panic!("{}: after {}: {err}", f.name, cp.after));
            }
            assert_eq!(
                output(&replica),
                cp.expected,
                "{}: after {} events",
                f.name,
                cp.after
            );
        }
    }
}

/// Runs every validity fixture: the setup must apply, the probe must give
/// the expected result, and an error must leave the U9 output unchanged.
pub fn check_text_undo_errors<R: TextReplica>() {
    for f in text_undo_errors() {
        let mut replica = R::default();
        for e in &f.setup {
            replica
                .apply(e)
                .unwrap_or_else(|err| panic!("{}: setup: {err}", f.name));
        }
        let before = output(&replica);
        let got = replica.apply(&f.probe);
        assert_eq!(got, f.expected, "{}", f.name);
        if got.is_err() {
            assert_eq!(output(&replica), before, "{}: state changed", f.name);
        }
    }
}
