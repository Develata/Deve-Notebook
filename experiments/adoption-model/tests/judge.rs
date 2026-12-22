//! What the judge refuses, and one rule that no scenario reaches: the parts
//! of the new op kinds of C1 and C3 that a sound command never tests.

use adoption_model::judge::{History, Reject};
use adoption_model::op::{
    Actor, Adopts, Branch, Dag, Ix, Kind, Link, MAIN, Op, Piece, Receipt, Set,
};
use adoption_model::rights::everything;
use adoption_model::scenarios::{B, DOC, delete, insert};

/// Writes one op after another, each with everything before it in its past.
struct Line {
    h: History,
}

impl Line {
    fn new(h: History) -> Self {
        let mut line = Self { h };
        line.write(MAIN, insert(0, "ab"), None).expect("the base");
        line
    }

    fn write(&mut self, branch: Branch, kind: Kind, link: Option<Link>) -> Result<Ix, Reject> {
        let all = self.h.all();
        let view = self.h.view(all, branch);
        // A first receipt has no parents, since no view holds a receipt.
        let dag = match &kind {
            Kind::Receipt(_) => Dag::Repo,
            _ => DOC,
        };
        let parents = self.h.replay_heads(self.h.in_dag(view, dag));
        let auth: Set = self.h.heads(all) - parents;
        let i = self.h.len();
        self.h.push(Op {
            id: self.h.id_at(i),
            author: Actor(1),
            intent: u32::try_from(i).expect("a short history"),
            branch,
            dag,
            parents,
            auth,
            kind,
            link,
        })
    }

    fn text(&self, branch: Branch) -> String {
        let view = self.h.view(self.h.all(), branch);
        self.h.string(&self.h.visible(view, DOC))
    }
}

fn decline(op: Ix) -> Kind {
    let pieces = vec![Piece { op, k: 0 }];
    Kind::Decline { pieces }
}

/// C1: only what is on the same proposal can be declined.
#[test]
fn a_decline_names_ops_of_its_own_proposal() {
    let mut line = Line::new(History::new(everything));
    let x = line.write(B, insert(2, "1"), None).expect("a proposal");
    assert_eq!(line.write(B, decline(0), None), Err(Reject::InvalidDecline));
    assert_eq!(
        line.write(MAIN, insert(0, "m"), None).map(|_| ()),
        Ok(()),
        "a person's edit"
    );
    assert_eq!(
        line.write(MAIN, decline(0), None),
        Err(Reject::InvalidDecline)
    );
    let of_b = line.write(Branch(2), decline(x), None);
    assert_eq!(of_b, Err(Reject::InvalidDecline));
    assert!(line.write(B, decline(x), None).is_ok());
}

/// A receipt with an empty frontier would adopt nothing.
#[test]
fn a_frontier_is_not_empty() {
    let mut line = Line::new(History::new(everything));
    let x = line.write(B, insert(2, "1"), None).expect("a proposal");
    let receipt = |frontier| {
        Kind::Receipt(Receipt {
            source: B,
            adopts: Adopts::Frontier(frontier),
            generated: Vec::new(),
        })
    };
    let refused = line.write(MAIN, receipt(Set::EMPTY), None);
    assert_eq!(refused, Err(Reject::InvalidReceipt));
    assert!(line.write(MAIN, receipt(Set::one(x)), None).is_ok());
}

/// C1: a `Decline` names parts of primary ops, each once and in order. A
/// control op is refused by a v1 `Revert`.
#[test]
fn a_decline_has_one_form() {
    let mut line = Line::new(History::new(everything));
    let x = line.write(B, insert(2, "12"), None).expect("a proposal");
    let gone = line.write(B, delete(2, 1), None).expect("a proposal");
    let key = line.h.op(gone).key();
    let undo = line.write(B, Kind::Undo { key }, None).expect("an undo");
    let piece = |op, k| Piece { op, k };
    for pieces in [
        vec![],
        vec![piece(x, 2)],
        vec![piece(gone, 1)],
        vec![piece(undo, 0)],
        vec![piece(x, 1), piece(x, 0)],
        vec![piece(x, 0), piece(x, 0)],
    ] {
        let kind = Kind::Decline { pieces };
        let refused = line.write(B, kind.clone(), None);
        assert_eq!(refused, Err(Reject::InvalidDecline), "{kind:?}");
    }
    let pieces = vec![piece(x, 0), piece(x, 1), piece(gone, 0)];
    assert!(line.write(B, Kind::Decline { pieces }, None).is_ok());
    let targets = Set::one(undo);
    assert!(line.write(B, Kind::Revert { targets }, None).is_ok());
}

/// C3: a copy says what its source says.
#[test]
fn a_copy_must_be_true() {
    let mut line = Line::new(History::with_copies(everything));
    let x = line.write(B, insert(2, "12"), None).expect("a proposal");
    let d = line.write(B, delete(0, 1), None).expect("a proposal");
    let of = |source, from| Some(Link { source, from });
    for (kind, link) in [
        (insert(2, "9"), of(x, 0)),
        (insert(2, "1"), of(x, 1)),
        (insert(2, "123"), of(x, 0)),
        (delete(1, 1), of(d, 0)),
        (delete(0, 2), of(d, 0)),
        (delete(0, 1), of(x, 0)),
    ] {
        let refused = line.write(MAIN, kind.clone(), link);
        assert_eq!(refused, Err(Reject::InvalidCopy), "{kind:?}");
    }
    assert!(line.write(MAIN, insert(2, "2"), of(x, 1)).is_ok());
    assert!(line.write(MAIN, delete(0, 1), of(d, 0)).is_ok());
    assert_eq!(line.text(MAIN), "b2");
}
