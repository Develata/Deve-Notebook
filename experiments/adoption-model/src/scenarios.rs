//! The recorded histories (DESIGN.md §6), as functions of the design and of
//! how ops get their dependencies and IDs.

use crate::commands::{A2, AGENT, D, E, P, Q, R, adopt, merge_in_full, undo_agent};
use crate::judge::{Fault, History, Reject};
use crate::op::{Actor, Branch, Dag, Ix, Kind, MAIN, Node, Piece, Set};
use crate::review::Design;
use crate::rights::Caps;
use crate::trace::{Deps, Draft, Ids, Purpose, Role, Trace, Want, Writer};

/// A document that is there from the start.
pub const DOC: Dag = Dag::Text(None);
/// The proposal.
pub const B: Branch = Branch(1);
/// Who wrote the base.
const BASE: Actor = Actor(0);

/// Who may do what (DESIGN.md §4). The base is written before the roles
/// matter.
pub fn roles(actor: Actor, branch: Branch) -> Caps {
    match actor {
        AGENT if branch == MAIN => Caps::NONE,
        AGENT => Caps::TEXT.and(Caps::TREE).and(Caps::UNDO_OWN),
        A2 if branch == MAIN => Caps::NONE,
        A2 => Caps::TEXT.and(Caps::TREE).and(Caps::UNDO_ANY),
        R if branch == MAIN => Caps::ADOPT,
        R => Caps::NONE,
        D if branch == MAIN => Caps::UNDO_ANY.and(Caps::UNDO_OWN),
        D => Caps::NONE,
        E if branch == MAIN => Caps::TEXT.and(Caps::TREE).and(Caps::UNDO_OWN),
        E => Caps::NONE,
        _ => Caps::ALL,
    }
}

/// How a run fills what the scenarios leave open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Setting {
    pub design: Design,
    pub deps: Deps,
    pub ids: Ids,
    /// A wrong rule, for the tests of the checks.
    pub fault: Option<Fault>,
}

impl Setting {
    pub fn new(design: Design, deps: Deps, ids: Ids) -> Self {
        let fault = None;
        Self {
            design,
            deps,
            ids,
            fault,
        }
    }

    /// Both dependency modes and both ID orders.
    pub fn all(design: Design) -> Vec<Self> {
        let mut found = Vec::new();
        for deps in [Deps::Full, Deps::Minimal] {
            for ids in [Ids::Rising, Ids::Falling] {
                found.push(Self::new(design, deps, ids));
            }
        }
        found
    }

    pub(crate) fn trace(self) -> Trace {
        let h = match self.design {
            Design::C3 => History::with_copies(roles),
            Design::C1Guarded => History::new(roles).guarded(),
            _ => History::new(roles),
        };
        let h = match self.fault {
            Some(fault) => h.broken(fault),
            None => h,
        };
        Trace::over(h, self.deps, self.ids)
    }
}

/// A finished scenario: the history and what `MAIN` read at each step.
pub struct Scene {
    pub t: Trace,
    pub texts: Vec<String>,
}

/// The text of `DOC` on `MAIN` at `v`.
pub fn reading(t: &Trace, v: Set) -> String {
    t.h.string(&t.h.visible(t.h.view(v, MAIN), DOC))
}

pub fn insert(pos: usize, text: &str) -> Kind {
    let text = text.into();
    Kind::Insert { pos, text }
}

pub fn delete(pos: usize, len: usize) -> Kind {
    Kind::Delete { pos, len }
}

pub fn place(child: Option<Node>, parent: Node, name: &str) -> Kind {
    let name = name.into();
    Kind::Move {
        child,
        parent,
        name,
    }
}

/// One command of `author` that writes `kinds` in one graph.
pub fn write(
    t: &mut Trace,
    author: Actor,
    known: Set,
    branch: Branch,
    dag: Dag,
    role: Role,
    kinds: Vec<Kind>,
) -> Result<Vec<Ix>, Reject> {
    t.atomically(|t| {
        let mut w = t.begin(author, known, Purpose::Other);
        let one =
            |t: &mut Trace, w: &mut Writer, kind| t.write(w, Draft::new(branch, dag, role, kind));
        kinds.into_iter().map(|kind| one(t, &mut w, kind)).collect()
    })
}

pub(crate) fn base_text(setting: Setting, text: &str) -> Trace {
    let mut t = setting.trace();
    if !text.is_empty() {
        let kinds = vec![insert(0, text)];
        write(&mut t, BASE, Set::EMPTY, MAIN, DOC, Role::Base, kinds).expect("the base");
    }
    t.seal_base();
    t
}

/// One edit of an agent's draft.
#[derive(Clone, Debug)]
pub enum Splice {
    One(Kind),
    /// `Delete(pos, len)` and the new text inside the run, with the same
    /// parents (S2 §2.2).
    Replace(usize, usize, &'static str),
}

/// The agent writes on `branch` with one intent, or in C4 with one per part.
/// Each element of `parts` becomes one part.
pub fn propose(
    t: &mut Trace,
    design: Design,
    known: Set,
    (branch, dag): (Branch, Dag),
    parts: Vec<Vec<Splice>>,
) -> Result<Vec<Ix>, Reject> {
    t.atomically(|t| {
        let mut w = t.begin(AGENT, known, Purpose::Other);
        let mut ops = Vec::new();
        for part in parts {
            if design == Design::C4 {
                w.intent = t.fresh_intent();
            }
            let from = ops.len();
            for splice in part {
                let draft = |kind| Draft::new(branch, dag, Role::Agent, kind);
                match splice {
                    Splice::One(kind) => ops.push(t.write(&mut w, draft(kind))?),
                    Splice::Replace(pos, len, text) => {
                        let view = t.h.view(w.known, branch);
                        let parents = t.h.replay_heads(t.h.in_dag(view, dag));
                        let gap = if len > 1 { pos + 1 } else { pos };
                        for kind in [delete(pos, len), insert(gap, text)] {
                            let mut draft = draft(kind);
                            draft.parents = Some(parents);
                            ops.push(t.write(&mut w, draft)?);
                        }
                    }
                }
            }
            let pieces = ops[from..].iter().flat_map(|&i| whole(t, design, i));
            let pieces = pieces.collect();
            t.add_part(pieces);
        }
        Ok(ops)
    })
}

/// A proposal over `text`, one part per op, with full knowledge.
pub fn proposed(setting: Setting, text: &str, kinds: Vec<Kind>) -> (Trace, Vec<Ix>) {
    let mut t = base_text(setting, text);
    let known = t.h.all();
    let parts = kinds.into_iter().map(|kind| vec![Splice::One(kind)]);
    let ops = propose(&mut t, setting.design, known, (B, DOC), parts.collect());
    (t, ops.expect("a proposal"))
}

/// Every piece of `op`.
pub fn whole(t: &Trace, design: Design, op: Ix) -> Vec<Piece> {
    t.review(design).pieces(op).collect()
}

/// Which character of the kept paragraph the person changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    End,
    Start,
}

/// Roadmap Phase 4, spike 4: adopt the second paragraph only, change one of
/// its characters, merge in full, undo the agent on another device.
pub fn spike_4(setting: Setting, edit: Edit) -> Result<Scene, Reject> {
    let design = setting.design;
    let (mut t, x) = proposed(setting, "ab", vec![insert(2, "11"), insert(4, "22")]);
    let mut texts = Vec::new();
    let refuse = whole(&t, design, x[0]);
    let known = t.h.all();
    adopt(&mut t, design, P, known, B, &refuse)?;
    texts.push(reading(&t, t.h.all()));
    let at = match edit {
        Edit::End => 3,
        Edit::Start => 2,
    };
    let kinds = vec![delete(at, 1), insert(at, "3")];
    let known = t.h.all();
    write(&mut t, P, known, MAIN, DOC, Role::Person, kinds)?;
    texts.push(reading(&t, t.h.all()));
    let known = t.h.all();
    merge_in_full(&mut t, design, P, known, B)?;
    texts.push(reading(&t, t.h.all()));
    let known = t.h.all();
    undo_agent(&mut t, D, known)?;
    texts.push(reading(&t, t.h.all()));
    Ok(Scene { t, texts })
}

/// r1's fixture A-2 and the review's blocker 6: `x1` reused and `x2`
/// rewritten with other words, then `x2` adopted by a second receipt.
/// Written by hand, because the words are the approver's.
pub fn r1_mixed(setting: Setting) -> Result<Scene, Reject> {
    use crate::op::{Adopts, Receipt};
    let (mut t, x) = proposed(
        setting,
        "hello",
        vec![insert(5, " big"), insert(9, " world")],
    );
    let mut texts = Vec::new();
    // The approver keeps what a receipt lists or maps.
    let receipt = |t: &mut Trace, w: &mut Writer, listed: Set, generated: Vec<(Ix, Ix)>| {
        let sources: Set = generated.iter().map(|&(_, source)| source).collect();
        let kept = (listed | sources).iter();
        let pieces = kept.flat_map(|i| whole(t, setting.design, i));
        let choice = pieces.map(|p| (p, Want::Keep)).collect();
        let body = Receipt {
            source: B,
            adopts: Adopts::Listed(listed),
            generated,
        };
        let mut draft = Draft::new(MAIN, Dag::Repo, Role::Control, Kind::Receipt(body));
        draft.choice = choice;
        t.write(w, draft)
    };
    let mut w = t.begin(P, t.h.all(), Purpose::Other);
    receipt(&mut t, &mut w, Set::one(x[0]), Vec::new())?;
    let mut rewrite = Draft::new(MAIN, DOC, Role::Agent, insert(9, " there"));
    rewrite.labels = t.h.chars(x[1]).collect();
    let y = t.write(&mut w, rewrite)?;
    receipt(&mut t, &mut w, Set::one(x[0]), vec![(y, x[1])])?;
    texts.push(reading(&t, t.h.all()));
    let mut w = t.begin(P, t.h.all(), Purpose::Other);
    receipt(&mut t, &mut w, Set::one(x[1]), Vec::new())?;
    texts.push(reading(&t, t.h.all()));
    let known = t.h.all();
    undo_agent(&mut t, D, known)?;
    texts.push(reading(&t, t.h.all()));
    Ok(Scene { t, texts })
}

/// r2 item 3: the agent deletes `b` and inserts `X` in its place. Only the
/// insert is wanted. Then the agent is undone.
pub fn delete_dependent(setting: Setting) -> Result<Scene, Reject> {
    let design = setting.design;
    let (mut t, x) = proposed(setting, "ab", vec![delete(1, 1), insert(1, "X")]);
    let mut texts = Vec::new();
    let refuse = whole(&t, design, x[0]);
    let known = t.h.all();
    adopt(&mut t, design, P, known, B, &refuse)?;
    texts.push(reading(&t, t.h.all()));
    let known = t.h.all();
    undo_agent(&mut t, D, known)?;
    texts.push(reading(&t, t.h.all()));
    Ok(Scene { t, texts })
}

/// r2 item 4: everything is adopted. Merging in full afterwards is left to
/// the caller.
pub fn pure_reuse(setting: Setting) -> Result<Scene, Reject> {
    let (mut t, _) = proposed(setting, "ab", vec![insert(2, "11"), insert(4, "22")]);
    let known = t.h.all();
    adopt(&mut t, setting.design, P, known, B, &[])?;
    let texts = vec![reading(&t, t.h.all())];
    Ok(Scene { t, texts })
}

/// r2 item 5: `P` adopts the second paragraph only. On a second device, `Q`
/// has the decline but not the receipt, and merges in full. Then the device
/// gets the rest.
pub fn decline_without_receipt(setting: Setting) -> Result<Scene, Reject> {
    let design = setting.design;
    let (mut t, x) = proposed(setting, "ab", vec![insert(2, "11"), insert(4, "22")]);
    let refuse = whole(&t, design, x[0]);
    let known = t.h.all();
    let review = adopt(&mut t, design, P, known, B, &refuse)?;
    let prefix = known | review.filter(|i| !t.h.op(i).is_receipt());
    let merge = merge_in_full(&mut t, design, Q, prefix, B)?;
    let texts = vec![reading(&t, prefix | merge), reading(&t, t.h.all())];
    Ok(Scene { t, texts })
}

/// r2 item 8: of `XY`, `P` keeps `X` and `Q` keeps `Y`, concurrently.
pub fn opposite_choices(setting: Setting) -> Result<Scene, Reject> {
    let design = setting.design;
    let (mut t, x) = proposed(setting, "", vec![insert(0, "X"), insert(1, "Y")]);
    let known = t.h.all();
    let mut texts = Vec::new();
    for (reviewer, refused) in [(P, x[1]), (Q, x[0])] {
        let refuse = whole(&t, design, refused);
        let new = adopt(&mut t, design, reviewer, known, B, &refuse)?;
        texts.push(reading(&t, known | new));
    }
    texts.push(reading(&t, t.h.all()));
    Ok(Scene { t, texts })
}

/// The nodes of `declined_move`.
pub struct Nodes {
    pub p: Node,
    pub q: Node,
    pub r: Node,
    pub n: Node,
    pub k: Node,
}

/// r2 item 9: `n` is in `P`. The proposal moves it to `Q` (`m1`), then, on
/// top of that, `k` to `Q` (`m2`). Only `m2` is wanted. Concurrently a
/// person moves `n` to `R` on `MAIN`.
pub fn declined_move(setting: Setting) -> Result<(Scene, Nodes), Reject> {
    let design = setting.design;
    let mut t = setting.trace();
    let create = |t: &mut Trace, parent: Node, name: &str| {
        let kinds = vec![place(None, parent, name)];
        let known = t.h.all();
        write(t, BASE, known, MAIN, Dag::Tree, Role::Base, kinds).map(|ops| Node::Of(ops[0]))
    };
    let p = create(&mut t, Node::Root, "P")?;
    let q = create(&mut t, Node::Root, "Q")?;
    let r = create(&mut t, Node::Root, "R")?;
    let n = create(&mut t, p, "n")?;
    let k = create(&mut t, Node::Root, "k")?;
    t.seal_base();
    let base = t.h.all();
    let moves = [place(Some(n), q, "n"), place(Some(k), q, "k")];
    let parts = moves.map(|m| vec![Splice::One(m)]).to_vec();
    let m = propose(&mut t, design, base, (B, Dag::Tree), parts)?;
    let seen = t.h.all();
    let kinds = vec![place(Some(n), r, "n")];
    write(&mut t, P, base, MAIN, Dag::Tree, Role::Person, kinds)?;
    let refuse = whole(&t, design, m[0]);
    adopt(&mut t, design, Q, seen, B, &refuse)?;
    let texts = Vec::new();
    Ok((Scene { t, texts }, Nodes { p, q, r, n, k }))
}
