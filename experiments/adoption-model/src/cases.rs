//! The scenarios of DESIGN.md §6, for every candidate. A refused command is
//! a result: the scene goes on without it and records the refusal.

use crate::candidates::{decline, redo, restore, undo, undo_adoption, withdraw};
use crate::commands::{A2, AGENT, D, P, Q, R, adopt, merge_in_full, undo_agent};
use crate::judge::Reject;
use crate::op::{Actor, Branch, Dag, Ix, Kind, MAIN, Node, Piece, Set};
use crate::review::Design;
use crate::scenarios::{
    self, B, DOC, Edit, Scene, Setting, Splice, delete, insert, place, propose, whole, write,
};
use crate::story::reading;
use crate::trace::{Draft, Purpose, Role, Trace};

/// A second proposal.
const C: Branch = Branch(2);

/// A scenario. Its scene records what `MAIN` shows after each step.
pub struct Case {
    pub name: &'static str,
    pub run: fn(Setting) -> Scene,
}

/// A scene that is being played.
struct Play {
    design: Design,
    t: Trace,
    texts: Vec<String>,
}

impl Play {
    fn new(setting: Setting, text: &str) -> Self {
        Self {
            design: setting.design,
            t: scenarios::base_text(setting, text),
            texts: Vec::new(),
        }
    }

    fn all(&self) -> Set {
        self.t.h.all()
    }

    fn end(self) -> Scene {
        Scene {
            t: self.t,
            texts: self.texts,
        }
    }

    /// Records what the actor then sees, or the refusal.
    fn done(&mut self, known: Set, result: Result<Set, Reject>) -> Set {
        match result {
            Ok(new) => {
                self.texts.push(reading(&self.t, known | new));
                new
            }
            Err(e) => {
                self.texts.push(format!("{e:?}"));
                Set::EMPTY
            }
        }
    }

    /// Records what everything together shows.
    fn joined(&mut self) {
        self.texts.push(reading(&self.t, self.all()));
    }

    fn adopt(&mut self, who: Actor, known: Set, refuse: &[Piece]) -> Set {
        let result = adopt(&mut self.t, self.design, who, known, B, refuse);
        self.done(known, result)
    }

    fn merge(&mut self, who: Actor, known: Set) -> Set {
        let result = merge_in_full(&mut self.t, self.design, who, known, B);
        self.done(known, result)
    }

    fn undo_agent(&mut self, who: Actor, known: Set) -> Set {
        let result = undo_agent(&mut self.t, who, known);
        self.done(known, result)
    }

    fn restore(&mut self, who: Actor, known: Set, pieces: &[Piece], own: bool) -> Set {
        let result = restore(&mut self.t, self.design, who, known, B, pieces, own);
        self.done(known, result)
    }

    fn undo(&mut self, who: Actor, known: Set, ops: Set) -> Set {
        let result = undo(&mut self.t, who, known, ops);
        self.done(known, result)
    }

    fn redo(&mut self, who: Actor, known: Set, undos: Set) -> Set {
        let result = redo(&mut self.t, who, known, undos);
        self.done(known, result)
    }

    /// The agent proposes, one element of `parts` per part.
    fn propose(&mut self, known: Set, at: (Branch, Dag), parts: Vec<Vec<Splice>>) -> Vec<Ix> {
        propose(&mut self.t, self.design, known, at, parts).expect("a proposal")
    }

    /// `11` and `22` after `ab`.
    fn two_paragraphs(&mut self) -> Vec<Ix> {
        let parts = [insert(2, "11"), insert(4, "22")];
        let parts = parts.map(|kind| vec![Splice::One(kind)]);
        self.propose(self.all(), (B, DOC), parts.to_vec())
    }

    /// A person types.
    fn edit(&mut self, who: Actor, known: Set, at: (Branch, Dag), kinds: Vec<Kind>) -> Vec<Ix> {
        let (branch, dag) = at;
        let ops = write(&mut self.t, who, known, branch, dag, Role::Person, kinds);
        ops.expect("an edit")
    }

    fn whole(&self, op: Ix) -> Vec<Piece> {
        whole(&self.t, self.design, op)
    }

    fn receipts(&self, s: Set) -> Set {
        s.filter(|i| self.t.h.op(i).is_receipt())
    }
}

fn pieces(op: Ix, offsets: impl IntoIterator<Item = usize>) -> Vec<Piece> {
    offsets.into_iter().map(|k| Piece { op, k }).collect()
}

fn old(scene: Result<Scene, Reject>) -> Scene {
    scene.expect("every candidate can run this history")
}

pub const CASES: &[Case] = &[
    // 1
    Case {
        name: "spike 4, edit at the end",
        run: |s| old(scenarios::spike_4(s, Edit::End)),
    },
    Case {
        name: "spike 4, edit at the start",
        run: |s| old(scenarios::spike_4(s, Edit::Start)),
    },
    // 2
    Case {
        name: "one insert, second half wanted",
        run: |s| one_insert(s, false),
    },
    Case {
        name: "one insert, second half wanted, then merged",
        run: |s| one_insert(s, true),
    },
    Case {
        name: "one delete, first half wanted",
        run: |s| one_delete(s, false),
    },
    Case {
        name: "one delete, first half wanted, then merged",
        run: |s| one_delete(s, true),
    },
    Case {
        name: "one replacement, second half wanted",
        run: |s| one_replacement(s, false),
    },
    Case {
        name: "one replacement, second half wanted, then merged",
        run: |s| one_replacement(s, true),
    },
    Case {
        name: "split replacement, second half wanted",
        run: |s| split_replacement(s, false),
    },
    Case {
        name: "split replacement, second half wanted, then merged",
        run: |s| split_replacement(s, true),
    },
    Case {
        name: "two paragraphs by three, first wanted",
        run: two_by_three,
    },
    Case {
        name: "two ops of one intent, second wanted",
        run: two_ops_of_one_intent,
    },
    // 3
    Case {
        name: "r2 item 3: the insert without the delete",
        run: |s| old(scenarios::delete_dependent(s)),
    },
    Case {
        name: "r2 item 4: merge after a pure reuse",
        run: pure_reuse,
    },
    Case {
        name: "r2 item 5: the decline without the receipt",
        run: |s| old(scenarios::decline_without_receipt(s)),
    },
    Case {
        name: "r2 item 8: opposite choices",
        run: |s| old(scenarios::opposite_choices(s)),
    },
    Case {
        name: "r2 item 9: a declined move beside a person's",
        run: declined_move,
    },
    Case {
        name: "r2 item 9 by a late restore",
        run: declined_move_restored,
    },
    // 4
    Case {
        name: "a late op",
        run: late_op,
    },
    Case {
        name: "a late op of a declined intent",
        run: late_op_of_a_declined_intent,
    },
    Case {
        name: "a late withdrawal",
        run: late_withdrawal,
    },
    Case {
        name: "a concurrent rewrite",
        run: concurrent_rewrite,
    },
    Case {
        name: "a declined part proposed again",
        run: proposed_again,
    },
    // 5
    Case {
        name: "text typed inside a declined part",
        run: typed_inside,
    },
    Case {
        name: "a document in a declined directory",
        run: declined_directory,
    },
    // 6
    Case {
        name: "a decline cancelled on the proposal after it was adopted",
        run: adopt_after_a_cancelled_decline,
    },
    Case {
        name: "two declines, each reverted by its author",
        run: |s| joint(s, false),
    },
    Case {
        name: "the same after a receipt that showed the part",
        run: |s| joint(s, true),
    },
    // 7
    Case {
        name: "an edit inside a replaced word",
        run: edit_inside_a_replacement,
    },
    Case {
        name: "a chain beside an adoption",
        run: chain_beside,
    },
    Case {
        name: "an undo beside an adoption",
        run: undo_beside,
    },
    Case {
        name: "an edit, then an adoption",
        run: edit_then_adopt,
    },
    // 8
    Case {
        name: "undo the agent, restore, redo",
        run: undo_restore_redo,
    },
    Case {
        name: "undo an adoption, redo",
        run: undo_one_adoption,
    },
    Case {
        name: "D restores without ADOPT",
        run: restore_without_adopt,
    },
    Case {
        name: "Q undoes the agent, then a merge in full",
        run: merge_after_an_undo,
    },
    Case {
        name: "undoing the agent's own delete",
        run: undo_the_agents_delete,
    },
    Case {
        name: "the agent's own delete, passed by a redo",
        run: |s| undo_both_then_redo(s, false),
    },
    Case {
        name: "the same by an undo and a redo that meet",
        run: |s| undo_both_then_redo(s, true),
    },
    Case {
        name: "two adoptions, undone where one is known",
        run: undo_one_of_two_adoptions,
    },
    // 9
    Case {
        name: "an agent's undo of a person's edit",
        run: undo_of_a_persons_edit,
    },
    // 10
    Case {
        name: "a new document",
        run: new_document,
    },
    Case {
        name: "two proposals, one in the other's past",
        run: two_proposals,
    },
    // 11
    Case {
        name: "a typo fix, then a merge in full",
        run: typo_fix,
    },
];

// ---- 2. Granularity ----

/// `1122` in one op, `22` wanted. The host did not split it: also the case
/// of a wish inside one paragraph.
fn one_insert(s: Setting, merged: bool) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.propose(
        p.all(),
        (B, DOC),
        vec![vec![Splice::One(insert(2, "1122"))]],
    );
    refuse_then_undo(p, &pieces(x[0], 0..2), merged)
}

fn one_delete(s: Setting, merged: bool) -> Scene {
    let mut p = Play::new(s, "PPQQ");
    let x = p.propose(p.all(), (B, DOC), vec![vec![Splice::One(delete(0, 4))]]);
    refuse_then_undo(p, &pieces(x[0], 2..4), merged)
}

/// `PPQQ` becomes `ppqq` in one splice, and only `qq` for `QQ` is wanted.
fn one_replacement(s: Setting, merged: bool) -> Scene {
    let mut p = Play::new(s, "PPQQ");
    let x = p.propose(p.all(), (B, DOC), vec![vec![Splice::Replace(0, 4, "ppqq")]]);
    let refuse = [pieces(x[0], 0..2), pieces(x[1], 0..2)].concat();
    refuse_then_undo(p, &refuse, merged)
}

/// The same in one splice per paragraph.
fn split_replacement(s: Setting, merged: bool) -> Scene {
    let mut p = Play::new(s, "PPQQ");
    let parts = vec![
        vec![Splice::Replace(0, 2, "pp")],
        vec![Splice::Replace(2, 2, "qq")],
    ];
    let x = p.propose(p.all(), (B, DOC), parts);
    let refuse = [p.whole(x[0]), p.whole(x[1])].concat();
    refuse_then_undo(p, &refuse, merged)
}

/// `PPQQ` becomes `ppqqrr`. Only `pp` for `PP` is wanted.
fn two_by_three(s: Setting) -> Scene {
    let mut p = Play::new(s, "PPQQ");
    let x = p.propose(
        p.all(),
        (B, DOC),
        vec![vec![Splice::Replace(0, 4, "ppqqrr")]],
    );
    let refuse = [pieces(x[0], 2..4), pieces(x[1], 2..6)].concat();
    refuse_then_undo(p, &refuse, false)
}

fn two_ops_of_one_intent(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let part = vec![Splice::One(insert(2, "11")), Splice::One(insert(4, "22"))];
    let x = p.propose(p.all(), (B, DOC), vec![part]);
    let refuse = p.whole(x[0]);
    refuse_then_undo(p, &refuse, false)
}

fn refuse_then_undo(mut p: Play, refuse: &[Piece], merged: bool) -> Scene {
    p.adopt(P, p.all(), refuse);
    if merged {
        p.merge(P, p.all());
    }
    p.undo_agent(D, p.all());
    p.end()
}

// ---- 3. r2's items ----

fn pure_reuse(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.two_paragraphs();
    p.adopt(P, p.all(), &[]);
    p.merge(P, p.all());
    p.end()
}

/// `n` goes from `P` to `Q` by the proposal, declined, and to `R` by a
/// person. `k` goes to `Q`.
fn declined_move(s: Setting) -> Scene {
    let (mut scene, _) = scenarios::declined_move(s).expect("every candidate can");
    scene.texts.push(reading(&scene.t, scene.t.h.all()));
    scene
}

/// `Q` restores the declined move of `n` without having seen the person's.
fn declined_move_restored(s: Setting) -> Scene {
    let (scene, nodes) = scenarios::declined_move(s).expect("every candidate can");
    let mut p = Play {
        design: s.design,
        t: scene.t,
        texts: scene.texts,
    };
    let of_n = |i: Ix| p.t.h.child(i) == Some(nodes.n);
    let persons = p.all().filter(|i| p.t.role(i) == Role::Person);
    let ops = p.all().filter(|i| of_n(i) && p.t.role(i) == Role::Agent);
    let proposal = ops.filter(|i| p.t.h.op(i).branch == B);
    let known = p.all() - persons;
    let refused = p.whole(proposal.iter().next().expect("the declined move"));
    p.restore(Q, known, &refused, false);
    p.joined();
    p.end()
}

// ---- 4. Late and repeated proposals ----

fn late_op(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let known = p.all();
    let refuse = p.whole(x[0]);
    p.adopt(P, known, &refuse);
    p.propose(known, (B, DOC), vec![vec![Splice::One(insert(6, "33"))]]);
    p.joined();
    p.adopt(P, p.all(), &[]);
    p.undo_agent(D, p.all());
    p.end()
}

/// The agent goes on with the intent of a part that is being declined.
fn late_op_of_a_declined_intent(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let known = p.all();
    let refuse = p.whole(x[0]);
    p.adopt(P, known, &refuse);
    let mut w = p.t.begin(AGENT, known, Purpose::Other);
    w.intent = p.t.h.op(x[0]).intent;
    let draft = Draft::new(B, DOC, Role::Agent, insert(3, "9"));
    p.t.write(&mut w, draft).expect("a late op");
    p.joined();
    p.adopt(P, p.all(), &[]);
    p.merge(P, p.all());
    p.end()
}

/// Two proposals of the agent. It withdraws the second while `P` adopts.
fn late_withdrawal(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    for (pos, text) in [(2, "11"), (4, "22")] {
        p.propose(
            p.all(),
            (B, DOC),
            vec![vec![Splice::One(insert(pos, text))]],
        );
    }
    let known = p.all();
    p.adopt(P, known, &[]);
    withdraw(&mut p.t, AGENT, known, B).expect("the agent's own intent");
    p.joined();
    p.adopt(P, p.all(), &[]);
    p.merge(P, p.all());
    p.end()
}

/// While `P` keeps only `22`, the agent replaces it by `zz`.
fn concurrent_rewrite(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let known = p.all();
    let refuse = p.whole(x[0]);
    p.adopt(P, known, &refuse);
    p.propose(known, (B, DOC), vec![vec![Splice::Replace(4, 2, "zz")]]);
    p.joined();
    p.adopt(P, p.all(), &[]);
    p.undo_agent(D, p.all());
    p.end()
}

/// After `11` is declined, the agent proposes the same text again.
fn proposed_again(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    p.adopt(P, p.all(), &refuse);
    let mut w = p.t.begin(AGENT, p.all(), Purpose::Other);
    let mut draft = Draft::new(B, DOC, Role::Agent, insert(2, "11"));
    draft.labels = p.t.h.chars(x[0]).collect();
    p.t.write(&mut w, draft).expect("a second proposal");
    p.adopt(P, p.all(), &[]);
    p.merge(P, p.all());
    p.end()
}

// ---- 5. What rests on a declined part ----

/// `Q` types `m` inside `11` on the proposal. `P` declines `11`.
fn typed_inside(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    p.edit(Q, p.all(), (B, DOC), vec![insert(3, "m")]);
    let refuse = p.whole(x[0]);
    refuse_then_undo(p, &refuse, false)
}

/// The agent makes a directory with a document in it. Only the document is
/// wanted.
fn declined_directory(s: Setting) -> Scene {
    let mut p = Play::new(s, "");
    let tree = (B, Dag::Tree);
    let folder = vec![Splice::One(place(None, Node::Root, "G"))];
    let g = p.propose(p.all(), tree, vec![folder]);
    let doc = vec![Splice::One(place(None, Node::Of(g[0]), "F"))];
    let f = p.propose(p.all(), tree, vec![doc]);
    let text = vec![Splice::One(insert(0, "t"))];
    p.propose(p.all(), (B, Dag::Text(Some(f[0]))), vec![text]);
    let refuse = p.whole(g[0]);
    p.adopt(P, p.all(), &refuse);
    p.merge(P, p.all());
    p.end()
}

// ---- 6. Two declines of one part ----

fn joint(s: Setting, shown_before: bool) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    if shown_before {
        p.adopt(Q, p.all(), &[]);
    }
    let known = p.all();
    if s.design == Design::C3 {
        // No declines: both leave the part out, and both copy it later.
        for who in [P, Q] {
            p.adopt(who, known, &refuse);
        }
    } else {
        for who in [P, Q] {
            let result = decline(&mut p.t, s.design, who, known, B, &refuse);
            p.done(known, result);
        }
        p.adopt(P, p.all(), &[]);
    }
    let known = p.all();
    for who in [P, Q] {
        p.restore(who, known, &refuse, true);
    }
    p.joined();
    p.end()
}

/// `Q` declines `11` and adopts. `P`, who has seen the decline and not the
/// receipt, cancels it on the proposal. The agent adds `33`, and `Q` adopts
/// again.
fn adopt_after_a_cancelled_decline(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refused = p.whole(x[0]);
    let new = p.adopt(Q, p.all(), &refused);
    let known = p.all() - p.receipts(new);
    p.restore(P, known, &refused, false);
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "33"))]]);
    p.adopt(Q, p.all(), &[]);
    p.end()
}

// ---- 7. Edits beside an adoption ----

/// The audit's `dogr`: `cat` becomes `dog` while a person makes it `cart`.
fn edit_inside_a_replacement(s: Setting) -> Scene {
    let mut p = Play::new(s, "cat");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::Replace(0, 3, "dog")]]);
    let known = p.all();
    p.adopt(P, known, &[]);
    p.edit(Q, p.t.base(), (MAIN, DOC), vec![insert(2, "r")]);
    p.joined();
    p.end()
}

/// The left neighbour of `11` goes, by the second op of a chain.
fn chain_beside(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    p.adopt(P, p.all(), &[]);
    let kinds = vec![insert(0, "XXXX"), delete(5, 1)];
    p.edit(Q, p.t.base(), (MAIN, DOC), kinds);
    p.joined();
    p.end()
}

/// `P` adopts text inside `11` while `D` undoes the agent.
fn undo_beside(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    p.adopt(P, p.all(), &[]);
    let first = p.all();
    p.propose(first, (B, DOC), vec![vec![Splice::One(insert(3, "2"))]]);
    p.adopt(P, p.all(), &[]);
    p.undo_agent(D, first);
    p.joined();
    p.end()
}

/// `P` types `m`, then adopts. The receipt was signed over `amb`.
fn edit_then_adopt(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    p.edit(P, p.t.base(), (MAIN, DOC), vec![insert(1, "m")]);
    p.adopt(P, p.all(), &[]);
    p.end()
}

// ---- 8. Undo, redo and restore ----

fn undo_restore_redo(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    p.adopt(P, p.all(), &refuse);
    let undos = p.undo_agent(D, p.all());
    p.restore(P, p.all(), &refuse, false);
    p.redo(P, p.all(), undos);
    p.end()
}

/// A second adoption brings `33`. Undoing it leaves the first one.
fn undo_one_adoption(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    p.adopt(P, p.all(), &refuse);
    let end = p.t.h.visible(p.t.h.view(p.all(), B), DOC).len();
    p.propose(
        p.all(),
        (B, DOC),
        vec![vec![Splice::One(insert(end, "33"))]],
    );
    let new = p.adopt(P, p.all(), &[]);
    let receipt = p.receipts(new).iter().next().expect("a second receipt");
    let known = p.all();
    let result = undo_adoption(&mut p.t, D, known, receipt);
    let undos = p.done(known, result);
    p.redo(D, p.all(), undos);
    p.end()
}

/// `D` holds `UNDO_OWN` and `UNDO_ANY` on `MAIN`, and tries to restore.
fn restore_without_adopt(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    p.adopt(P, p.all(), &refuse);
    p.restore(D, p.all(), &refuse, false);
    p.end()
}

fn merge_after_an_undo(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let x = p.two_paragraphs();
    let refuse = p.whole(x[0]);
    p.adopt(P, p.all(), &refuse);
    p.undo_agent(Q, p.all());
    p.merge(P, p.all());
    p.end()
}

/// `P` and `Q` adopt the same text. `D` knows only of `P`, and undoes the
/// agent.
fn undo_one_of_two_adoptions(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    let known = p.all();
    let first = p.adopt(P, known, &[]);
    p.adopt(Q, known, &[]);
    p.undo_agent(D, known | first);
    p.joined();
    p.end()
}

/// The agent writes `11` and deletes it in a later intent. `P` adopts both
/// and sees `ab`. `D` undoes the second intent.
fn undo_the_agents_delete(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    let x = p.propose(p.all(), (B, DOC), vec![vec![Splice::One(delete(2, 2))]]);
    p.adopt(P, p.all(), &[]);
    p.undo(D, p.all(), Set::one(x[0]));
    p.end()
}

/// The same proposal. `D` undoes the first intent, then the second, then
/// cancels the first undo. If they meet, `D` does the last two on two
/// devices, neither of which has seen the other.
fn undo_both_then_redo(s: Setting, meet: bool) -> Scene {
    let mut p = Play::new(s, "ab");
    let text = p.propose(p.all(), (B, DOC), vec![vec![Splice::One(insert(2, "11"))]]);
    let gone = p.propose(p.all(), (B, DOC), vec![vec![Splice::One(delete(2, 2))]]);
    p.adopt(P, p.all(), &[]);
    let first = p.undo(D, p.all(), Set::one(text[0]));
    let known = p.all();
    let second = p.undo(D, known, Set::one(gone[0]));
    p.redo(D, if meet { known } else { known | second }, first);
    p.joined();
    p.end()
}

// ---- 9. An agent that may undo ----

fn undo_of_a_persons_edit(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    let m = p.edit(P, p.all(), (MAIN, DOC), vec![insert(1, "m")]);
    let key = p.t.h.op(m[0]).key();
    let mut w = p.t.begin(A2, p.all(), Purpose::Other);
    let draft = Draft::new(B, DOC, Role::Control, Kind::Undo { key });
    p.t.write(&mut w, draft)
        .expect("agent 2 holds UNDO_ANY on b");
    let known = p.all();
    p.adopt(R, known, &[]);
    p.adopt(P, known, &[]);
    p.end()
}

// ---- 10. Several graphs, several proposals ----

fn new_document(s: Setting) -> Scene {
    let mut p = Play::new(s, "");
    let doc = vec![Splice::One(place(None, Node::Root, "F"))];
    let f = p.propose(p.all(), (B, Dag::Tree), vec![doc]);
    let parts = [insert(0, "1"), insert(1, "2")];
    let parts = parts.map(|kind| vec![Splice::One(kind)]).to_vec();
    let x = p.propose(p.all(), (B, Dag::Text(Some(f[0]))), parts);
    let refuse = p.whole(x[0]);
    refuse_then_undo(p, &refuse, true)
}

/// The agent writes on `b2`, then on `b` with that in its past. `P` adopts
/// `b` only.
fn two_proposals(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.propose(p.all(), (C, DOC), vec![vec![Splice::One(insert(2, "c"))]]);
    p.two_paragraphs();
    p.adopt(P, p.all(), &[]);
    p.undo_agent(D, p.all());
    p.end()
}

// ---- 11. A reviewer's own edit on the proposal ----

fn typo_fix(s: Setting) -> Scene {
    let mut p = Play::new(s, "ab");
    p.two_paragraphs();
    p.edit(P, p.all(), (B, DOC), vec![delete(3, 1), insert(3, "l")]);
    p.adopt(P, p.all(), &[]);
    p.merge(P, p.all());
    p.end()
}
