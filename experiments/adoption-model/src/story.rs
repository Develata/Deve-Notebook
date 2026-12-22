//! A history in words, one line per command, for the results.

use crate::commands::{A2, AGENT, D, E, P, Q, R};
use crate::interference::alarms;
use crate::op::{Actor, Adopts, Branch, CharId, Dag, Ix, Kind, MAIN, Node, Set};
use crate::review::Design;
use crate::trace::Trace;

pub fn actor(who: Actor) -> &'static str {
    match who {
        AGENT => "agent",
        A2 => "agent 2",
        P => "P",
        Q => "Q",
        D => "D",
        R => "R",
        E => "E",
        _ => "base",
    }
}

fn branch(b: Branch) -> String {
    match b {
        MAIN => "MAIN".into(),
        Branch(1) => "b".into(),
        Branch(n) => format!("b{n}"),
    }
}

fn node(n: Node) -> String {
    match n {
        Node::Root => "root".into(),
        Node::Trash => "trash".into(),
        Node::Of(i) => format!("n{i}"),
    }
}

fn set(s: Set) -> String {
    let names: Vec<String> = s.iter().map(|i| format!("o{i}")).collect();
    format!("{{{}}}", names.join(", "))
}

/// The op `i` as it was signed.
pub fn op(t: &Trace, i: Ix) -> String {
    let h = &t.h;
    let op = h.op(i);
    let targets = || -> String {
        let of = |c: &CharId| h.value(*c);
        h.targets(i).iter().map(of).collect()
    };
    let what = match &op.kind {
        Kind::Insert { pos, text } => format!("Insert({pos}, {text:?})"),
        Kind::Delete { pos, len } => format!("Delete({pos}, {len}) of {:?}", targets()),
        Kind::Move {
            child,
            parent,
            name,
        } => match child {
            Some(c) => format!("Move({} to {}/{name})", node(*c), node(*parent)),
            None => format!("Create(n{i} at {}/{name})", node(*parent)),
        },
        Kind::Undo { key } => {
            let covers = h.covers(i);
            let who = actor(key.author);
            format!("Undo({who}, intent {}) of {}", key.intent, set(covers))
        }
        Kind::Revert { targets } => format!("Revert({})", set(*targets)),
        Kind::Decline { pieces } => {
            let names: Vec<String> = pieces
                .iter()
                .map(|p| format!("o{}.{}", p.op, p.k))
                .collect();
            format!("Decline({})", names.join(", "))
        }
        Kind::Receipt(r) => {
            let adopts = match r.adopts {
                Adopts::Listed(s) => set(s),
                Adopts::Frontier(s) => format!("up to {}", set(s)),
            };
            format!("Receipt({}, {adopts})", branch(r.source))
        }
    };
    let link = op
        .link
        .map_or(String::new(), |l| format!(" copying o{}", l.source));
    format!("o{i} = {what}{link} on {}", branch(op.branch))
}

/// What `MAIN` shows at `v`: the texts, then the tree.
pub fn reading(t: &Trace, v: Set) -> String {
    let shown = t.h.main(v);
    let mut found: Vec<String> = Vec::new();
    for (dag, chars) in &shown.text {
        let text = t.h.string(chars);
        found.push(match dag {
            Dag::Text(Some(m)) => format!("n{m}:{text}"),
            _ => text,
        });
    }
    let entries = shown
        .tree
        .iter()
        .map(|(n, e)| format!("{}@{}", node(*n), node(e.parent)));
    found.extend(entries);
    found.join(" ")
}

/// What the detectors report at `v`: disputed pieces, and approving ops with
/// interference.
pub fn reports(t: &Trace, design: Design, v: Set) -> (usize, usize) {
    let review = t.review(design);
    let ops = v.filter(|i| t.h.op(i).author == AGENT);
    let pieces = ops.iter().flat_map(|i| review.pieces(i));
    let disputed = pieces.filter(|&p| review.disputed(p, v)).count();
    let approving = review.approving(v).iter();
    let alarmed = approving.filter(|&z| !alarms(&review, z, v).is_empty());
    (disputed, alarmed.count())
}

/// One line per command after the base.
pub fn story(t: &Trace) -> Vec<String> {
    let ops = t.h.all() - t.base();
    let mut commands: Vec<usize> = ops.iter().map(|i| t.command_of(i)).collect();
    commands.dedup();
    let line = |c: usize| {
        let own = ops.filter(|i| t.command_of(i) == c);
        let first = own.iter().next().expect("a command writes something");
        let before = t.h.all().filter(|i| i < first);
        let missing = before - t.read_by(first);
        let unseen = if missing.is_empty() {
            String::new()
        } else {
            format!(" (has not seen {})", set(missing))
        };
        let written: Vec<String> = own.iter().map(|i| op(t, i)).collect();
        let who = actor(t.h.op(first).author);
        format!("{who}{unseen}: {}", written.join("; "))
    };
    commands.into_iter().map(line).collect()
}
