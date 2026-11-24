//! The static checks after decoding: stage 3 steps 3–5 and stage 4 of
//! `docs/work/1b-b5.md` §A.7. None of them reads the past.

use crate::error::{Error, Malformed};
use deve_model::{
    ActorId, BranchId, Caps, Grant, NodeId, NodeRef, Op, OpId, Payload, ProposalScope, RepoId,
    SignerKey, Target,
};

/// Stage 3, steps 3–5, on a parsed op whose `OpId` is `id`:
///
/// 3. the combinations of §A.6 (`Malformed{combination}`);
/// 4. `parents ∩ auth_deps = ∅` (`Malformed{deps}`);
/// 5. the per-kind predicates: `EmptyOperation` (insert, delete);
///    `InvalidName`, then `ReservedNode` on the resolved child (move);
///    `Malformed{undo-target}` (undo); `InvalidRevert` for no targets
///    (revert); `Malformed{anchor-name}` (anchor); and for a grant, in field
///    order, `Malformed{authors}`, `Malformed{scope}`, `Malformed{caps}`.
///
/// **Precondition:** `op` came from the decoder, which checked the field
/// bounds, keys, tags and raw orders (steps 1–2). On a value built by hand
/// those are not re-checked here. `id` is the op's `OpId`; a test may inject
/// another value to reach `ReservedNode` for a `New` child.
///
/// # Errors
///
/// The first failing check, in the order above.
pub fn check_static(op: &Op, id: OpId) -> Result<(), Error> {
    check_combination(op)?;
    if op.parents.iter().any(|p| op.auth_deps.contains(p)) {
        return Err(Malformed::Deps.into());
    }
    check_payload(&op.payload, id)
}

/// §A.6, "Combinations": the target by kind, and `grant`, `author` and
/// `branch` by kind.
fn check_combination(op: &Op) -> Result<(), Error> {
    let target_fits = match op.payload {
        Payload::Insert { .. } | Payload::Delete { .. } => matches!(op.target, Target::Doc(_)),
        Payload::Move(_) => op.target == Target::Tree,
        Payload::Undo { .. } | Payload::Revert { .. } => {
            matches!(op.target, Target::Doc(_) | Target::Tree)
        }
        Payload::Anchor(_) | Payload::Grant(_) | Payload::Revocation(_) => {
            op.target == Target::Repository
        }
    };
    let envelope_fits = if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
        op.grant.is_none() && op.author == ActorId::ROOT && op.branch == BranchId::MAIN
    } else {
        op.grant.is_some() && op.author != ActorId::ROOT
    };
    if target_fits && envelope_fits {
        Ok(())
    } else {
        Err(Malformed::Combination.into())
    }
}

fn check_payload(payload: &Payload, id: OpId) -> Result<(), Error> {
    match payload {
        Payload::Insert { text, .. } if text.is_empty() => Err(Error::EmptyOperation),
        Payload::Delete { len: 0, .. } => Err(Error::EmptyOperation),
        Payload::Move(m) => {
            if !name_is_valid(&m.name) {
                return Err(Error::InvalidName);
            }
            let resolved = match m.child {
                NodeRef::New(_) => NodeId(id.0),
                NodeRef::Existing(node) => node,
            };
            if resolved.is_reserved() {
                return Err(Error::ReservedNode);
            }
            Ok(())
        }
        Payload::Undo { target } if target.author == ActorId::ROOT => {
            Err(Malformed::UndoTarget.into())
        }
        Payload::Revert { targets } if targets.is_empty() => Err(Error::InvalidRevert),
        Payload::Anchor(a) if a.name.is_empty() => Err(Malformed::AnchorName.into()),
        Payload::Grant(g) => check_grant(g),
        _ => Ok(()),
    }
}

/// G9's lower bound and character rules for a tree name: non-empty, no
/// `/`, no U+0000, not `.` or `..`. The upper bound (255 bytes) is a decode
/// error.
fn name_is_valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// §B.4's static rules, in field order.
fn check_grant(g: &Grant) -> Result<(), Error> {
    if g.authors.is_empty() || g.authors.iter().any(|a| a.actor == ActorId::ROOT) {
        return Err(Malformed::Authors.into());
    }
    check_scope(g.main, &g.proposals)?;
    check_caps(g.caps)
}

/// A proposal list is non-empty and excludes `MAIN`, and `main` and
/// `proposals` are not both empty (`Malformed{scope}`). Shared with the
/// enrolment request's `requested` scope (§B.5).
pub(crate) fn check_scope(main: bool, proposals: &ProposalScope) -> Result<(), Error> {
    let fits = match proposals {
        ProposalScope::None => main,
        ProposalScope::Any => true,
        ProposalScope::List(list) => !list.is_empty() && !list.contains(&BranchId::MAIN),
    };
    if fits {
        Ok(())
    } else {
        Err(Malformed::Scope.into())
    }
}

/// `caps` is not empty, and UNDO_ANY comes with UNDO_OWN
/// (`Malformed{caps}`). Unknown bits are a decode error. Shared with the
/// enrolment request (§B.5).
pub(crate) fn check_caps(caps: Caps) -> Result<(), Error> {
    if caps.0 == 0 || (caps.contains(Caps::UNDO_ANY) && !caps.contains(Caps::UNDO_OWN)) {
        Err(Malformed::Caps.into())
    } else {
        Ok(())
    }
}

/// Stage 4, the repository binding, which needs the pinned descriptor:
/// `op.repo` equals the pinned `RepoId` (`WrongRepository`), then, for a
/// `Grant`, the grantee is not the root key (`Malformed{grantee}`).
///
/// **Precondition:** `root_key` is the root key of the descriptor the
/// replica checked against its pin (`repo_id(root_key, nonce) == pinned`,
/// §B.2), and `op` passed stage 3.
///
/// # Errors
///
/// The first failing check, in the order above.
pub fn check_binding(op: &Op, pinned: &RepoId, root_key: &SignerKey) -> Result<(), Error> {
    if op.repo != *pinned {
        return Err(Error::WrongRepository);
    }
    match &op.payload {
        Payload::Grant(g) if g.grantee == *root_key => Err(Malformed::Grantee.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{Frontier, IntentId, NodeKind, TreeMove};

    fn new_move(name: &str) -> Op {
        Op {
            rules: 1,
            repo: RepoId([1; 32]),
            target: Target::Tree,
            branch: BranchId::MAIN,
            signer: SignerKey([2; 32]),
            author: ActorId::from_u64(1),
            grant: Some(OpId::from_u64(9)),
            intent: IntentId::from_u64(1),
            parents: Frontier::root(),
            auth_deps: Frontier::root(),
            payload: Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: name.to_owned(),
            }),
        }
    }

    /// §A.6, "Testing `ReservedNode` for `New`": a `New` move's resolved
    /// child is its own `OpId`, which needs a SHA-256 preimage to be
    /// reserved, so the `OpId` is injected.
    #[test]
    fn reserved_node_for_a_new_child_uses_the_op_id() {
        let op = new_move("a.md");
        assert_eq!(check_static(&op, OpId::from_u64(7)), Ok(()));
        assert_eq!(
            check_static(&op, OpId([0xff; 32])),
            Err(Error::ReservedNode)
        );
        assert_eq!(
            check_static(&op, OpId([0x00; 32])),
            Err(Error::ReservedNode)
        );
    }

    /// `InvalidName` comes before `ReservedNode` (§A.7 stage 3).
    #[test]
    fn invalid_name_before_reserved_node() {
        let op = new_move("");
        assert_eq!(check_static(&op, OpId([0xff; 32])), Err(Error::InvalidName));
    }
}
