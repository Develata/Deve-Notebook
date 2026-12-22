//! The exhaustive search (DESIGN.md §7): every history of a seed and at most
//! `n` commands at two replicas.
//!
//! Replica 0 hosts the agent, the reviewer `Q` and the device `D`. Replica 1
//! hosts the person `P`, who also reviews. In the tiers where a person undoes
//! an edit of their own, `E` makes the edits there. An op names everything
//! that its replica holds.

use crate::candidates::{decline, redo, restore, undo, undo_adoption, withdraw};
use crate::commands::{AGENT, D, P, Q, adopt, merge_in_full, undo_agent};
use crate::judge::Reject;
use crate::op::{Actor, Branch, Dag, Ix, Kind, MAIN, Node, Piece, Set};
use crate::review::Design;
use crate::scenarios::{B, DOC, Setting, Splice, base_text, delete, insert, place, propose, write};
use crate::trace::{Deps, Ids, Role, Trace};
use std::collections::BTreeMap;

// ---- Seeds ----

/// A base and a proposal over it, which both replicas hold.
pub struct Seed {
    pub name: &'static str,
    pub dag: Dag,
    build: fn(&mut Trace, Design) -> Result<(), Reject>,
}

pub const SEEDS: &[Seed] = &[
    Seed {
        name: "two inserts",
        dag: DOC,
        build: |t, d| {
            let parts = [insert(2, "1"), insert(3, "2")];
            text(t, d, parts.map(|k| vec![Splice::One(k)]).to_vec())
        },
    },
    Seed {
        name: "one insert of two parts",
        dag: DOC,
        build: |t, d| {
            text(t, d, vec![vec![Splice::One(insert(2, "12"))]])?;
            cut(t, |p| p.k);
            Ok(())
        },
    },
    Seed {
        name: "one delete of two parts",
        dag: DOC,
        build: |t, d| {
            text(t, d, vec![vec![Splice::One(delete(0, 2))]])?;
            cut(t, |p| p.k);
            Ok(())
        },
    },
    Seed {
        name: "one replacement of two parts",
        dag: DOC,
        build: |t, d| {
            text(t, d, vec![vec![Splice::Replace(0, 2, "12")]])?;
            cut(t, |p| p.k);
            Ok(())
        },
    },
    Seed {
        name: "a split replacement",
        dag: DOC,
        build: |t, d| {
            let parts = vec![
                vec![Splice::Replace(0, 1, "1")],
                vec![Splice::Replace(1, 1, "2")],
            ];
            text(t, d, parts)
        },
    },
    Seed {
        name: "a delete and an insert in its place",
        dag: DOC,
        build: |t, d| {
            let parts = [delete(1, 1), insert(1, "1")];
            text(t, d, parts.map(|k| vec![Splice::One(k)]).to_vec())
        },
    },
    Seed {
        name: "one node moved twice",
        dag: Dag::Tree,
        build: |t, d| tree(t, d, |[_, q, r, n]| [(n, q, "n"), (n, r, "n")]),
    },
    Seed {
        name: "a directory moved with a node in it",
        dag: Dag::Tree,
        build: |t, d| tree(t, d, |[p, q, _, n]| [(n, q, "n"), (q, p, "Q")]),
    },
];

/// `MAIN` shows `1` of the agent's `12`, and no op showed it: `Q` declined
/// it, the agent deleted it, and `P` cancelled the decline while `D` undid
/// the delete. Not among `SEEDS`: no tier gets there in so few commands.
pub const FREED: Seed = Seed {
    name: "a part that two cancellations freed",
    dag: DOC,
    build: |t, design| {
        text(t, design, vec![vec![Splice::One(insert(2, "12"))]])?;
        let of_agent = t.h.all() - t.base();
        let first = Piece {
            op: of_agent.iter().next().expect("the insert"),
            k: 0,
        };
        text(t, design, vec![vec![Splice::One(delete(2, 1))]])?;
        let gone = t.h.all() - t.base() - of_agent;
        let known = t.h.all();
        adopt(t, design, Q, known, B, &[first])?;
        let known = t.h.all();
        restore(t, design, P, known, B, &[first], false)?;
        undo(t, D, known, gone)?;
        Ok(())
    },
};

fn text(t: &mut Trace, design: Design, parts: Vec<Vec<Splice>>) -> Result<(), Reject> {
    let known = t.h.all();
    propose(t, design, known, (B, DOC), parts).map(|_| ())
}

/// Makes a part of the pieces with one `key`.
fn cut(t: &mut Trace, key: fn(&Piece) -> usize) {
    let mut parts: BTreeMap<usize, Vec<Piece>> = BTreeMap::new();
    for p in t.parts().concat() {
        parts.entry(key(&p)).or_default().push(p);
    }
    t.set_parts(parts.into_values().collect());
}

type Moves = fn([Node; 4]) -> [(Node, Node, &'static str); 2];

/// Directories `P`, `Q`, `R` and a node `n` in `P`. The agent makes two
/// moves.
fn tree(t: &mut Trace, design: Design, moves: Moves) -> Result<(), Reject> {
    let mut create = |parent: Node, name: &str| {
        let known = t.h.all();
        let kinds = vec![place(None, parent, name)];
        let author = Actor(0);
        write(t, author, known, MAIN, Dag::Tree, Role::Base, kinds).map(|ops| Node::Of(ops[0]))
    };
    let p = create(Node::Root, "P")?;
    let q = create(Node::Root, "Q")?;
    let r = create(Node::Root, "R")?;
    let n = create(p, "n")?;
    t.seal_base();
    let parts = moves([p, q, r, n]);
    let parts = parts.map(|(node, to, name)| vec![Splice::One(place(Some(node), to, name))]);
    let known = t.h.all();
    propose(t, design, known, (B, Dag::Tree), parts.to_vec()).map(|_| ())
}

impl Seed {
    /// The history that the search starts from. `ids` says how later ops get
    /// their IDs.
    pub fn trace(&self, design: Design, deps: Deps, ids: Ids) -> Trace {
        let setting = Setting::new(design, deps, Ids::Rising);
        let mut t = match self.dag {
            Dag::Tree => setting.trace(),
            _ => base_text(setting, "ab"),
        };
        (self.build)(&mut t, design).expect("a valid seed");
        t.swap_ids(ids);
        t
    }
}

// ---- Commands ----

/// How many commands of each kind a history may have.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Budget {
    pub agent: usize,
    pub withdraw: usize,
    pub person: usize,
    pub undo: usize,
    pub decline: usize,
    pub adopt: usize,
    pub restore: usize,
    /// Undos of one intent of the agent, redos, and redos of one `Undo`. The
    /// default tiers have none.
    pub undo_one: usize,
    pub redo: usize,
    pub redo_one: usize,
    /// A person's undo of an edit of their own, and a reviewer's refusal of a
    /// control op on the proposal. Only the tiers of `findings::OWN` have
    /// them.
    pub undo_own: usize,
    pub decline_control: usize,
}

pub const EVERYTHING: Budget = Budget {
    agent: 1,
    withdraw: 1,
    person: 1,
    undo: 1,
    decline: 2,
    adopt: 2,
    restore: 1,
    undo_one: 0,
    redo: 0,
    redo_one: 0,
    undo_own: 0,
    decline_control: 0,
};

pub const SPIKE_4: Budget = Budget {
    agent: 0,
    withdraw: 0,
    decline: 1,
    ..EVERYTHING
};

pub const REVIEW: Budget = Budget {
    agent: 0,
    person: 0,
    restore: 2,
    ..EVERYTHING
};

/// The release tier for the undos of single intents: the agent deletes its
/// own text, and an undo right alone takes the undos one by one.
pub const UNDOS: Budget = Budget {
    withdraw: 0,
    person: 0,
    undo: 0,
    decline: 1,
    undo_one: 2,
    redo_one: 1,
    ..EVERYTHING
};

/// An edit of one character or one node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Edit {
    Insert(usize),
    Delete(usize),
    Move(Node, Node),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Command {
    Agent(Edit),
    Withdraw,
    Person(Edit),
    UndoAgent,
    /// What this receipt brought.
    UndoAdoption(Ix),
    /// The intent of this op of the agent.
    UndoOne(Ix),
    /// Cancels every effective `Undo` on `MAIN` of the agent's ops.
    Redo,
    /// Cancels this one of them.
    RedoOne(Ix),
    /// The person's intent of this op of theirs.
    UndoOwn(Ix),
    /// One part, without a receipt.
    Decline(usize),
    /// This control op of someone else on the proposal.
    DeclineControl(Ix),
    Adopt,
    /// Adopt without one part, in designs that cannot decline by itself.
    AdoptBut(usize),
    Merge,
    /// One part: every decline of it, or only one's own.
    Restore(usize, bool),
}

impl Command {
    /// The kind, for grouping histories.
    pub fn name(self) -> &'static str {
        match self {
            Self::Agent(_) => "agent's edit",
            Self::Withdraw => "withdraw",
            Self::Person(_) => "person's edit",
            Self::UndoAgent => "undo agent",
            Self::UndoAdoption(_) => "undo adoption",
            Self::UndoOne(_) => "undo one intent",
            Self::Redo => "redo",
            Self::RedoOne(_) => "redo one undo",
            Self::UndoOwn(_) => "undo own edit",
            Self::Decline(_) => "decline",
            Self::DeclineControl(_) => "decline a control op",
            Self::Adopt => "adopt",
            Self::AdoptBut(_) => "adopt but one",
            Self::Merge => "merge",
            Self::Restore(..) => "restore",
        }
    }

    fn spends(self, b: &mut Budget) -> Option<()> {
        let spend = |n: &mut usize| {
            *n = n.checked_sub(1)?;
            Some(())
        };
        match self {
            Self::Agent(_) => spend(&mut b.agent),
            Self::Withdraw => spend(&mut b.withdraw),
            Self::Person(_) => spend(&mut b.person),
            Self::UndoAgent | Self::UndoAdoption(_) => spend(&mut b.undo),
            Self::UndoOne(_) => spend(&mut b.undo_one),
            Self::Redo => spend(&mut b.redo),
            Self::RedoOne(_) => spend(&mut b.redo_one),
            Self::UndoOwn(_) => spend(&mut b.undo_own),
            Self::Decline(_) => spend(&mut b.decline),
            Self::DeclineControl(_) => spend(&mut b.decline_control),
            Self::Adopt | Self::Merge => spend(&mut b.adopt),
            Self::AdoptBut(_) => spend(&mut b.decline).and_then(|()| spend(&mut b.adopt)),
            Self::Restore(..) => spend(&mut b.restore),
        }
    }
}

/// Whether the design has a decline that is a command by itself.
fn declines_alone(design: Design) -> bool {
    !matches!(design, Design::R1 | Design::R2 | Design::C3)
}

fn edits(t: &Trace, view: Set, dag: Dag) -> Vec<Edit> {
    if dag == Dag::Tree {
        let tree = t.h.tree(view);
        let mut found = Vec::new();
        for (&node, entry) in &tree {
            let places = tree.keys().copied().chain([Node::Root, Node::Trash]);
            let other = places.filter(|&to| to != node && to != entry.parent);
            found.extend(other.map(|to| Edit::Move(node, to)));
        }
        return found;
    }
    let len = t.h.visible(view, dag).len();
    let inserts = (0..=len).map(Edit::Insert);
    inserts.chain((0..len).map(Edit::Delete)).collect()
}

/// The effective `Undo`s on `MAIN` of ops of the agent. An `Undo` can also be
/// C2's restore, which is not among them.
fn agents_undos(t: &Trace, known: Set) -> Set {
    let view = t.h.view(known, MAIN);
    t.h.state(view).effective.filter(|u| {
        let op = t.h.op(u);
        let is_agents = |i: Ix| t.role(i) == Role::Agent;
        matches!(op.kind, Kind::Undo { .. })
            && op.branch == MAIN
            && t.h.covers(u).iter().any(is_agents)
    })
}

/// The edits of `editor` on `MAIN` that are not undone.
fn own_edits(t: &Trace, editor: Actor, known: Set) -> Set {
    let view = t.h.view(known, MAIN);
    let edits = view.filter(|i| t.h.op(i).author == editor && t.role(i) == Role::Person);
    edits - t.h.state(view).undone
}

/// The effective control ops on the proposal that someone else than
/// `reviewer` wrote.
fn others_controls(t: &Trace, reviewer: Actor, known: Set) -> Set {
    t.h.state(t.h.view(known, B)).effective.filter(|c| {
        let op = t.h.op(c);
        op.branch == B && op.author != reviewer
    })
}

/// The commands that `replica` can give when it holds `known`.
fn commands(
    t: &Trace,
    design: Design,
    dag: Dag,
    editor: Actor,
    replica: usize,
    known: Set,
) -> Vec<Command> {
    let (main, proposal) = (t.h.view(known, MAIN), t.h.view(known, B));
    let mut found = Vec::new();
    if replica == 0 {
        found.extend(edits(t, proposal, dag).into_iter().map(Command::Agent));
        found.push(Command::Withdraw);
    } else {
        found.extend(edits(t, main, dag).into_iter().map(Command::Person));
        found.extend(own_edits(t, editor, known).iter().map(Command::UndoOwn));
    }
    let controls = others_controls(t, REVIEWER[replica], known);
    found.extend(controls.iter().map(Command::DeclineControl));
    found.push(Command::UndoAgent);
    if design.has_detectors() {
        let receipts = t.h.receipts(known).iter();
        found.extend(receipts.map(Command::UndoAdoption));
    }
    found.push(Command::Redo);
    found.extend(agents_undos(t, known).iter().map(Command::RedoOne));
    let agents = proposal.filter(|i| t.h.op(i).author == AGENT && t.h.op(i).is_primary());
    let is_first = |i: Ix| {
        !agents
            .iter()
            .any(|o| o < i && t.h.op(o).key() == t.h.op(i).key())
    };
    found.extend(agents.filter(is_first).iter().map(Command::UndoOne));
    let is_known = |part: &[Piece]| part.iter().all(|p| known.has(p.op));
    let parts = t.parts().iter().enumerate();
    let parts: Vec<usize> = parts.filter(|(_, p)| is_known(p)).map(|(i, _)| i).collect();
    if declines_alone(design) {
        found.extend(parts.iter().map(|&i| Command::Decline(i)));
    } else {
        found.extend(parts.iter().map(|&i| Command::AdoptBut(i)));
    }
    found.extend([Command::Adopt, Command::Merge]);
    if design.has_detectors() {
        for &i in &parts {
            found.push(Command::Restore(i, false));
            if declines_alone(design) {
                found.push(Command::Restore(i, true));
            }
        }
    }
    found
}

fn edit(
    t: &mut Trace,
    design: Design,
    known: Set,
    dag: Dag,
    who: Actor,
    e: Edit,
) -> Result<Set, Reject> {
    let is_agent = who == AGENT;
    let kind = match e {
        Edit::Insert(pos) => insert(pos, if is_agent { "3" } else { "m" }),
        Edit::Delete(pos) => delete(pos, 1),
        Edit::Move(node, to) => {
            let view = t.h.view(known, if is_agent { B } else { MAIN });
            let name = t.h.tree(view)[&node].name.clone();
            place(Some(node), to, &name)
        }
    };
    let ops = if is_agent {
        propose(t, design, known, (B, dag), vec![vec![Splice::One(kind)]])?
    } else {
        write(t, who, known, MAIN, dag, Role::Person, vec![kind])?
    };
    Ok(ops.into_iter().collect())
}

/// Who reviews at each replica.
const REVIEWER: [Actor; 2] = [Q, P];

/// Runs `command` at `replica`, which holds `known`.
fn run(
    t: &mut Trace,
    design: Design,
    dag: Dag,
    editor: Actor,
    replica: usize,
    known: Set,
    command: Command,
) -> Result<Set, Reject> {
    let reviewer = REVIEWER[replica];
    let b: Branch = B;
    match command {
        Command::Agent(e) => edit(t, design, known, dag, AGENT, e),
        Command::Person(e) => edit(t, design, known, dag, editor, e),
        Command::UndoOwn(i) => undo(t, editor, known, Set::one(i)),
        Command::Withdraw => withdraw(t, AGENT, known, b),
        Command::UndoAgent => undo_agent(t, [D, P][replica], known),
        Command::UndoAdoption(z) => undo_adoption(t, [D, P][replica], known, z),
        Command::UndoOne(i) => undo(t, [D, P][replica], known, Set::one(i)),
        Command::Redo => {
            let undos = agents_undos(t, known);
            redo(t, [D, P][replica], known, undos)
        }
        Command::RedoOne(u) => redo(t, [D, P][replica], known, Set::one(u)),
        Command::Decline(i) => {
            let part = t.parts()[i].clone();
            decline(t, design, reviewer, known, b, &part)
        }
        Command::DeclineControl(op) => {
            decline(t, design, reviewer, known, b, &[Piece { op, k: 0 }])
        }
        Command::Adopt => adopt(t, design, reviewer, known, b, &[]),
        Command::AdoptBut(i) => {
            let part = t.parts()[i].clone();
            adopt(t, design, reviewer, known, b, &part)
        }
        Command::Merge => merge_in_full(t, design, reviewer, known, b),
        Command::Restore(i, own) => {
            let part = t.parts()[i].clone();
            restore(t, design, reviewer, known, b, &part, own)
        }
    }
}

// ---- The search ----

/// A command of the history, and where it was given.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Step {
    pub replica: usize,
    pub command: Command,
    /// The ops it wrote.
    pub new: Set,
}

pub struct Search<'a> {
    pub design: Design,
    pub dag: Dag,
    /// Who edits `MAIN` at replica 1: `P`, or `E`.
    pub editor: Actor,
    /// The search panics above this many histories.
    pub cap: usize,
    pub histories: usize,
    /// Commands that the judge refused, with an example.
    pub refused: BTreeMap<(&'static str, String), usize>,
    /// Sees every history, seed excluded, when its last command is written.
    pub visit: &'a mut dyn FnMut(&mut Trace, &[Step]),
}

impl Search<'_> {
    fn count(&mut self) {
        self.histories += 1;
        let Self { histories, cap, .. } = self;
        assert!(*histories <= *cap, "more than {cap} histories");
    }

    /// Runs `command` with every choice of IDs, and `then` on each result.
    fn each_run(
        &mut self,
        t: &mut Trace,
        steps: &mut Vec<Step>,
        (replica, known): (usize, Set),
        command: Command,
        then: &mut dyn FnMut(&mut Self, &mut Trace, &mut Vec<Step>),
    ) {
        t.script = Default::default();
        loop {
            let mark = t.mark();
            let (design, dag, editor) = (self.design, self.dag, self.editor);
            match run(t, design, dag, editor, replica, known, command) {
                Err(e) => {
                    let key = (command.name(), format!("{e:?}"));
                    *self.refused.entry(key).or_insert(0) += 1;
                }
                Ok(new) if new.is_empty() => {}
                Ok(new) => {
                    steps.push(Step {
                        replica,
                        command,
                        new,
                    });
                    let script = std::mem::take(&mut t.script);
                    then(self, t, steps);
                    t.script = script;
                    steps.pop();
                }
            }
            t.roll_back(mark);
            if !t.script.advance() {
                return;
            }
        }
    }

    /// Every history that adds at most `n` commands within `budget`, once
    /// each. `held[r]` is what replica `r` held at its last command.
    pub fn reduced(
        &mut self,
        t: &mut Trace,
        steps: &mut Vec<Step>,
        held: [Set; 2],
        budget: Budget,
        n: usize,
    ) {
        if n == 0 {
            return;
        }
        for replica in [0, 1] {
            for known in t.versions() {
                if !held[replica].within(known) {
                    continue;
                }
                // Independent of the last command: the other order is the
                // one that is searched.
                if let (0, Some(last)) = (replica, steps.last())
                    && last.replica == 1
                    && !known.meets(last.new)
                {
                    continue;
                }
                let (design, dag, editor) = (self.design, self.dag, self.editor);
                for command in commands(t, design, dag, editor, replica, known) {
                    let mut left = budget;
                    if command.spends(&mut left).is_none() {
                        continue;
                    }
                    let at = (replica, known);
                    self.each_run(t, steps, at, command, &mut |s, t, steps| {
                        s.count();
                        (s.visit)(t, steps);
                        let mut held = held;
                        held[replica] = known | steps.last().expect("a step").new;
                        s.reduced(t, steps, held, left, n - 1);
                    });
                }
            }
        }
    }

    /// The same without any reduction: every order of steps, where a step
    /// delivers one op or gives a command with everything that its replica
    /// holds, and every ID rank (`Trace::all_ranks`).
    pub fn unreduced(
        &mut self,
        t: &mut Trace,
        steps: &mut Vec<Step>,
        held: [Set; 2],
        budget: Budget,
        n: usize,
    ) {
        if n == 0 {
            return;
        }
        for replica in [0, 1] {
            let known = held[replica];
            for i in (t.h.all() - known).iter() {
                if t.h.past(i).within(known) {
                    let mut held = held;
                    held[replica] = known.with(i);
                    self.unreduced(t, steps, held, budget, n);
                }
            }
            let (design, dag, editor) = (self.design, self.dag, self.editor);
            for command in commands(t, design, dag, editor, replica, known) {
                let mut left = budget;
                if command.spends(&mut left).is_none() {
                    continue;
                }
                let at = (replica, known);
                self.each_run(t, steps, at, command, &mut |s, t, steps| {
                    s.count();
                    (s.visit)(t, steps);
                    let mut held = held;
                    held[replica] = known | steps.last().expect("a step").new;
                    s.unreduced(t, steps, held, left, n - 1);
                });
            }
        }
    }
}

// ---- Classes of histories (DESIGN.md §7.1) ----

/// The history with `K(·)` and what each command meant, up to the order of
/// independent steps and to ID changes that keep every order that the judge
/// reads (`History::is_order_read`).
pub fn class_of(t: &Trace, steps: &[Step]) -> String {
    let h = &t.h;
    let written = steps.iter().fold(Set::EMPTY, |s, step| s | step.new);
    // Ops by replica, then by command, then as written.
    let mut order: Vec<Ix> = (h.all() - written).iter().collect();
    for replica in [0, 1] {
        for step in steps.iter().filter(|s| s.replica == replica) {
            order.extend(step.new.iter());
        }
    }
    let place = |i: Ix| order.iter().position(|&o| o == i).expect("an op");
    let set = |s: Set| -> Set { s.iter().map(place).collect() };
    let node = |n: Node| match n {
        Node::Of(i) => Node::Of(place(i)),
        other => other,
    };
    // An intent is named by its first op.
    let key = |k: crate::op::Key| {
        let ops = h.all().filter(|i| h.op(i).key() == k);
        ops.iter().map(place).min()
    };
    let mut name = String::new();
    // The command says what its author meant.
    for replica in [0, 1] {
        for step in steps.iter().filter(|s| s.replica == replica) {
            let command = match step.command {
                Command::UndoAdoption(z) => Command::UndoAdoption(place(z)),
                Command::UndoOne(i) => Command::UndoOne(place(i)),
                Command::RedoOne(u) => Command::RedoOne(place(u)),
                Command::UndoOwn(i) => Command::UndoOwn(place(i)),
                Command::DeclineControl(c) => Command::DeclineControl(place(c)),
                other => other,
            };
            name += &format!("{replica}{command:?};");
        }
    }
    for &i in &order {
        let op = h.op(i);
        let kind = match &op.kind {
            Kind::Insert { pos, text } => format!("I{pos}{text}"),
            Kind::Delete { pos, len } => format!("D{pos},{len}"),
            Kind::Move { child, parent, .. } => {
                format!("M{:?}{:?}", child.map(node), node(*parent))
            }
            Kind::Undo { key: k } => format!("U{:?}", key(*k)),
            Kind::Revert { targets } => format!("R{:?}", set(*targets)),
            Kind::Decline { pieces } => {
                let pieces: Vec<_> = pieces.iter().map(|p| (place(p.op), p.k)).collect();
                format!("X{pieces:?}")
            }
            Kind::Receipt(r) => {
                let adopts = match r.adopts {
                    crate::op::Adopts::Listed(s) | crate::op::Adopts::Frontier(s) => set(s),
                };
                let pairs = r.generated.iter().map(|&(a, b)| (place(a), place(b)));
                format!("A{adopts:?}{:?}", pairs.collect::<Vec<_>>())
            }
        };
        let link = op.link.map(|l| (place(l.source), l.from));
        let (parents, auth, read) = (set(op.parents), set(op.auth), set(t.read_by(i)));
        name += &format!(
            "{:?}{:?}{kind}{link:?}{parents:?}{auth:?}{read:?}{:?};",
            op.author,
            op.branch,
            key(op.key())
        );
    }
    for (a, &x) in order.iter().enumerate() {
        for &y in &order[a + 1..] {
            if !h.is_order_read(x, y) {
                continue;
            }
            let concurrent = !h.replay_past(x).has(y) && !h.replay_past(y).has(x);
            assert!(concurrent, "only concurrent ops are compared by ID");
            name.push(if h.op(x).id < h.op(y).id { '<' } else { '>' });
        }
    }
    name
}
