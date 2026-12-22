//! A history together with what nobody signs: which command wrote each op,
//! what the command's replica held, and what its author meant (the ghost
//! data of DESIGN.md §1.3).
//!
//! Only `properties.rs` may read ghosts. The judge, the status and the
//! detectors take a `History`, which has none.

use crate::judge::{Fault, History, Reject};
use crate::op::{Actor, Adopts, Branch, CharId, Dag, Ix, Kind, Link, MAIN, Op, Piece, Set};
use crate::review::Design;
use crate::rights::Rights;

/// Why an op exists, by the command that wrote it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Role {
    Base,
    /// Written by the agent, or a copy of what it wrote.
    Agent,
    /// A decline, in whatever form the design gives it.
    Review,
    /// Undo, redo, restore, receipt.
    Control,
    Person,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    Keep,
    Refuse,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    UndoAgent,
    Other,
}

/// One command: its ops are appended together, and it read `known`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Command {
    known: Set,
    purpose: Purpose,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Ghost {
    command: usize,
    role: Role,
    /// Insert: per character, the character whose content it carries. A
    /// character that nobody had written before carries itself.
    labels: Vec<CharId>,
    /// Approving op: what its author wants of the pieces they saw.
    choice: Vec<(Piece, Want)>,
}

/// How a command fills `auth_deps`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deps {
    /// An op names everything its replica holds.
    Full,
    /// S2 §2.6: only the witnesses that the op's own admission needs.
    Minimal,
}

/// Where the ID of a new op falls among the older ones.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ids {
    Rising,
    Falling,
    /// As `Trace::script` says. The search runs a command once per script.
    Scripted,
}

/// The choices of one run of a command: `(taken, of how many)`.
#[derive(Clone, Debug, Default)]
pub struct Script {
    choices: Vec<(usize, usize)>,
    next: usize,
}

impl Script {
    fn choose(&mut self, of: usize) -> usize {
        if self.next == self.choices.len() {
            self.choices.push((0, of));
        }
        let (taken, n) = self.choices[self.next];
        assert_eq!(n, of, "a command makes the same choices when it runs again");
        self.next += 1;
        taken
    }

    /// Moves to the next script. `false` after the last one.
    pub fn advance(&mut self) -> bool {
        self.next = 0;
        while let Some((taken, of)) = self.choices.pop() {
            if taken + 1 < of {
                self.choices.push((taken + 1, of));
                return true;
            }
        }
        false
    }
}

#[derive(Clone)]
pub struct Trace {
    pub h: History,
    ghosts: Vec<Ghost>,
    commands: Vec<Command>,
    deps: Deps,
    ids: Ids,
    pub script: Script,
    /// Whether a scripted ID is chosen among every older op of the graph,
    /// and not only among the concurrent ones (DESIGN.md §7.1, point 3).
    pub all_ranks: bool,
    /// Ops that every replica holds from the start.
    base: Set,
    /// How many intents exist.
    intents: u32,
    /// What a reviewer decides on as one part: a paragraph, or a move.
    parts: Vec<Vec<Piece>>,
}

/// A command being written: `known` grows with its own ops.
#[derive(Clone, Copy, Debug)]
pub struct Writer {
    pub author: Actor,
    pub known: Set,
    pub intent: u32,
    command: usize,
}

/// A place to roll back to.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    ops: usize,
    commands: usize,
    intents: u32,
    parts: usize,
}

/// An op to be written. The writer adds the author, the intent, the parents
/// and the dependencies.
#[derive(Clone, Debug)]
pub struct Draft {
    pub branch: Branch,
    pub dag: Dag,
    pub kind: Kind,
    pub role: Role,
    /// Insert: what the characters carry, if it is not new content.
    pub labels: Vec<CharId>,
    /// Own-DAG parents, if not the heads of what the author sees.
    pub parents: Option<Set>,
    /// Dependencies to name beyond those that the admission rules need.
    pub witnesses: Set,
    pub choice: Vec<(Piece, Want)>,
    /// C3: what the op copies.
    pub link: Option<Link>,
}

impl Draft {
    pub fn new(branch: Branch, dag: Dag, role: Role, kind: Kind) -> Self {
        Self {
            branch,
            dag,
            kind,
            role,
            labels: Vec::new(),
            parents: None,
            witnesses: Set::EMPTY,
            choice: Vec::new(),
            link: None,
        }
    }
}

impl Trace {
    pub fn new(rights: Rights, deps: Deps, ids: Ids) -> Self {
        Self::over(History::new(rights), deps, ids)
    }

    /// Starts from an empty history.
    pub fn over(h: History, deps: Deps, ids: Ids) -> Self {
        assert!(h.is_empty());
        Self {
            h,
            ghosts: Vec::new(),
            commands: Vec::new(),
            deps,
            ids,
            script: Script::default(),
            all_ranks: false,
            base: Set::EMPTY,
            intents: 0,
            parts: Vec::new(),
        }
    }

    /// Makes every op so far part of the base.
    pub fn seal_base(&mut self) {
        self.base = self.h.all();
    }

    pub fn base(&self) -> Set {
        self.base
    }

    /// Starts a command at a replica that holds `known`. It takes a fresh
    /// intent.
    pub fn begin(&mut self, author: Actor, known: Set, purpose: Purpose) -> Writer {
        assert!(self.h.is_version(known), "a replica holds a version");
        self.commands.push(Command { known, purpose });
        Writer {
            author,
            known,
            intent: self.fresh_intent(),
            command: self.commands.len() - 1,
        }
    }

    pub fn fresh_intent(&mut self) -> u32 {
        self.intents += 1;
        self.intents - 1
    }

    pub fn add_part(&mut self, part: Vec<Piece>) {
        self.parts.push(part);
    }

    pub fn set_parts(&mut self, parts: Vec<Vec<Piece>>) {
        self.parts = parts;
    }

    pub fn parts(&self) -> &[Vec<Piece>] {
        &self.parts
    }

    /// How IDs are chosen, which a check may change and restore.
    pub fn swap_ids(&mut self, ids: Ids) -> Ids {
        std::mem::replace(&mut self.ids, ids)
    }

    /// The global rank for the ID of an op with these parents. Only inserts
    /// of one document and moves of one Lamport value are ever compared by
    /// ID, and only concurrent ones.
    fn scripted_rank(&mut self, draft: &Draft, parents: Set) -> usize {
        let before = self.h.replay_closure(parents);
        let compared = |i: Ix| {
            let op = self.h.op(i);
            let same = match (&draft.kind, &op.kind) {
                (Kind::Insert { .. }, Kind::Insert { .. }) => true,
                (Kind::Move { .. }, Kind::Move { .. }) => {
                    self.all_ranks || self.h.lamport(i) == self.h.next_lamport(parents)
                }
                _ => false,
            };
            same && op.dag == draft.dag && (self.all_ranks || !before.has(i))
        };
        let rank = |i: Ix| {
            self.h
                .all()
                .filter(|o| self.h.op(o).id < self.h.op(i).id)
                .len()
        };
        let mut ranks: Vec<usize> = self.h.all().filter(compared).iter().map(rank).collect();
        ranks.sort_unstable();
        // Below all of them, or right above one.
        match self.script.choose(ranks.len() + 1) {
            0 => ranks.first().copied().unwrap_or(self.h.len()),
            c => ranks[c - 1] + 1,
        }
    }

    pub fn write(&mut self, w: &mut Writer, draft: Draft) -> Result<Ix, Reject> {
        let seen = self.h.view(w.known, draft.branch);
        let parents = draft.parents.unwrap_or_else(|| {
            // A receipt follows every Repository op its author holds.
            let held = match draft.dag {
                Dag::Repo => w.known,
                _ => seen,
            };
            self.h.replay_heads(self.h.in_dag(held, draft.dag))
        });
        let auth = match self.deps {
            Deps::Full => self.h.heads(w.known),
            Deps::Minimal => self.witnesses(w.known, &draft, parents),
        };
        let rank = match self.ids {
            Ids::Rising => self.h.len(),
            Ids::Falling => 0,
            Ids::Scripted => self.scripted_rank(&draft, parents),
        };
        let i = self.h.push(Op {
            id: self.h.id_at(rank),
            author: w.author,
            intent: w.intent,
            branch: draft.branch,
            dag: draft.dag,
            parents,
            auth: auth - parents,
            kind: draft.kind,
            link: draft.link,
        })?;
        let labels = if draft.labels.is_empty() {
            self.h.chars(i).collect()
        } else {
            assert_eq!(draft.labels.len(), self.h.chars(i).count());
            draft.labels
        };
        let mut choice = draft.choice;
        choice.extend(self.brought_back(i).map(|p| (p, Want::Keep)));
        self.ghosts.push(Ghost {
            command: w.command,
            role: draft.role,
            labels,
            choice,
        });
        w.known |= self.h.past_plus(i);
        Ok(i)
    }

    /// Who brings hidden proposal text back onto `MAIN` wants there all that
    /// the op brings back.
    fn brought_back(&self, i: Ix) -> impl Iterator<Item = Piece> + use<'_> {
        let review = self.review(Design::C1Guarded);
        let ops = if self.h.uncovers(i).is_empty() {
            Set::EMPTY
        } else {
            self.h.view(self.h.past(i), MAIN)
        };
        let pieces = ops.iter().flat_map(move |o| review.pieces(o));
        pieces.filter(move |&p| review.releases(i, p) && review.keeps(i, p))
    }

    /// The fewest dependencies with which the branch rules admit the op:
    /// the creating move of its document, and one receipt for each op that
    /// must be on the op's branch and is there only through adoption. Those
    /// are its parents and, for a listed set, what the set rests on.
    fn witnesses(&self, known: Set, draft: &Draft, parents: Set) -> Set {
        let on_branch = self.h.view(known, draft.branch);
        let created = match draft.dag {
            // In C3 a copy of the creating move does as well.
            Dag::Text(Some(m)) if !on_branch.has(m) => {
                let mut view = on_branch.iter();
                let copy = view.find(|&o| self.h.op(o).link.is_some_and(|l| l.source == m));
                Set::one(copy.unwrap_or(m))
            }
            Dag::Text(Some(m)) => Set::one(m),
            _ => Set::EMPTY,
        };
        // A receipt depends on every op it names.
        let (mut named, mut listed) = (Set::EMPTY, Set::EMPTY);
        if let Kind::Receipt(receipt) = &draft.kind {
            let mapped = receipt.generated.iter().flat_map(|&(op, of)| [op, of]);
            named = mapped.collect();
            match receipt.adopts {
                Adopts::Listed(set) => listed = set,
                Adopts::Frontier(set) => {
                    named |= set;
                    if !self.h.has_fault(Fault::HeadsUnnamed) {
                        // The reviewed `MAIN` heads.
                        named |= self.h.heads(self.h.view(known, MAIN));
                    }
                }
            }
        }
        if let Some(link) = draft.link {
            named = named.with(link.source);
        }
        let rests_on = |s: Set, i| s | self.h.op(i).parents | self.h.creating_move(i);
        let outside = listed.iter().fold(Set::EMPTY, rests_on) - listed;
        let mut auth = draft.witnesses | named | listed;
        for p in (parents | created | outside).iter() {
            let past = self.h.closure(parents | auth);
            if !past.has(p) {
                auth = auth.with(p);
            }
            let past = self.h.closure(parents | auth);
            if !self.h.view(past, draft.branch).has(p) {
                let mut receipts = self.h.receipts(known).iter();
                let adopting = receipts.find(|&r| self.h.adopted(r).has(p));
                // Without one the op is refused, as it should be.
                auth |= adopting.map_or(Set::EMPTY, Set::one);
            }
        }
        self.h.heads(auth - self.h.closure(parents))
    }

    /// Runs a command that writes all of its ops or none.
    pub fn atomically<T>(
        &mut self,
        command: impl FnOnce(&mut Self) -> Result<T, Reject>,
    ) -> Result<T, Reject> {
        let mark = self.mark();
        let done = command(self);
        if done.is_err() {
            self.roll_back(mark);
        }
        done
    }

    pub fn mark(&self) -> Mark {
        Mark {
            ops: self.h.len(),
            commands: self.commands.len(),
            intents: self.intents,
            parts: self.parts.len(),
        }
    }

    /// Forgets everything written since `mark`.
    pub fn roll_back(&mut self, mark: Mark) {
        while self.h.len() > mark.ops {
            self.h.pop();
        }
        self.ghosts.truncate(mark.ops);
        self.commands.truncate(mark.commands);
        self.intents = mark.intents;
        self.parts.truncate(mark.parts);
    }

    // ---- Ghosts ----

    pub fn role(&self, i: Ix) -> Role {
        self.ghosts[i].role
    }

    pub fn label(&self, c: CharId) -> CharId {
        self.ghosts[c.op].labels[c.k]
    }

    pub fn choice(&self, z: Ix) -> &[(Piece, Want)] {
        &self.ghosts[z].choice
    }

    /// What the replica held when the command of `i` started: `K(c)`.
    pub fn read_by(&self, i: Ix) -> Set {
        self.commands[self.ghosts[i].command].known
    }

    pub fn same_command(&self, i: Ix, j: Ix) -> bool {
        self.ghosts[i].command == self.ghosts[j].command
    }

    /// The last op that the command of `w` wrote, if any.
    pub fn previous(&self, w: &Writer) -> Set {
        let own = self.h.all().filter(|i| self.ghosts[i].command == w.command);
        own.iter().last().map_or(Set::EMPTY, Set::one)
    }

    /// The number of the command that wrote `i`.
    pub fn command_of(&self, i: Ix) -> usize {
        self.ghosts[i].command
    }

    /// `(K, U)` for every "undo the agent" command.
    pub fn undos_of_agent(&self) -> Vec<(Set, Set)> {
        let ops = |c: usize| self.h.all().filter(|i| self.ghosts[i].command == c);
        let undos = self.commands.iter().enumerate();
        undos
            .filter(|(_, c)| c.purpose == Purpose::UndoAgent)
            .map(|(n, c)| (c.known, ops(n)))
            .collect()
    }

    /// Every version that holds the base.
    pub fn versions(&self) -> Vec<Set> {
        let mut found = vec![self.base];
        for i in (self.h.all() - self.base).iter() {
            for n in 0..found.len() {
                if self.h.past(i).within(found[n]) {
                    found.push(found[n].with(i));
                }
            }
        }
        found
    }

    /// The proposals of the history.
    pub fn proposals(&self) -> Vec<Branch> {
        let mut branches: Vec<Branch> = self.h.all().iter().map(|i| self.h.op(i).branch).collect();
        branches.sort_unstable();
        branches.dedup();
        branches.retain(|&b| b != MAIN);
        branches
    }
}
