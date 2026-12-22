//! A history together with what nobody signs: which command wrote each op,
//! what the command's replica held, and what its author meant (the ghost
//! data of DESIGN.md §1.3).
//!
//! Only `properties.rs` may read ghosts. The judge, the status and the
//! detectors take a `History`, which has none.

use crate::judge::{History, Reject};
use crate::op::{Actor, Adopts, Branch, CharId, Dag, Ix, Kind, MAIN, Op, Set};
use crate::review::Piece;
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
}

#[derive(Clone)]
pub struct Trace {
    pub h: History,
    ghosts: Vec<Ghost>,
    commands: Vec<Command>,
    deps: Deps,
    ids: Ids,
    /// Ops that every replica holds from the start.
    base: Set,
}

/// A command being written: `known` grows with its own ops.
#[derive(Clone, Copy, Debug)]
pub struct Writer {
    pub author: Actor,
    pub known: Set,
    command: usize,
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
            base: Set::EMPTY,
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
            command: self.commands.len() - 1,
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
        };
        let i = self.h.push(Op {
            id: self.h.id_at(rank),
            author: w.author,
            intent: u32::try_from(w.command).expect("few commands"),
            branch: draft.branch,
            dag: draft.dag,
            parents,
            auth: auth - parents,
            kind: draft.kind,
        })?;
        let labels = if draft.labels.is_empty() {
            self.h.chars(i).collect()
        } else {
            assert_eq!(draft.labels.len(), self.h.chars(i).count());
            draft.labels
        };
        self.ghosts.push(Ghost {
            command: w.command,
            role: draft.role,
            labels,
            choice: draft.choice,
        });
        w.known |= self.h.past_plus(i);
        Ok(i)
    }

    /// The fewest dependencies with which the branch rules admit the op:
    /// the creating move of its document, and one receipt for each op that
    /// must be on the op's branch and is there only through adoption. Those
    /// are its parents and, for a listed set, what the set rests on.
    fn witnesses(&self, known: Set, draft: &Draft, parents: Set) -> Set {
        let created = match draft.dag {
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
                Adopts::Frontier(set) => named |= set,
            }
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

    pub fn mark(&self) -> (usize, usize) {
        (self.h.len(), self.commands.len())
    }

    /// Forgets everything written since `mark`.
    pub fn roll_back(&mut self, (ops, commands): (usize, usize)) {
        while self.h.len() > ops {
            self.h.pop();
        }
        self.ghosts.truncate(ops);
        self.commands.truncate(commands);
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
