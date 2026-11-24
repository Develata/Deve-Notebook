//! Stage 10 of `docs/work/1b-b5.md` §A.7: authorization (§B.4), with the
//! per-kind capabilities of §B.1 and the V3 edge rule of the undo spec.
//!
//! Every check reads the op's own `ledger_past`, never the whole replica: a
//! revocation concurrent with an op is not in its past, so the op passes
//! (§B.4, "Concurrent revocation is accepted").

use crate::reject::{Rejection, Unauthorized};
use crate::state::Level;
use crate::views::Context;
use deve_model::{BranchId, Caps, Payload, ProposalScope, SignerKey};

/// The capability level of a control op (undo spec V3), or `None` for a
/// primary or governance op.
///
/// - `Undo`: `UndoOwn` if its target author is its own author, else
///   `UndoAny`.
/// - `Revert`: the highest `edge(author, t)` over its targets, where
///   `edge(a, t)` is `level(t)` if `t` was written by `a` and `UndoAny`
///   otherwise. `level(t)` and `t`'s author are the values retained when
///   `t` was admitted.
///
/// **Precondition:** for a `Revert`, `targets` are the positions stage 9
/// returned: admitted control ops, so each has a retained level.
pub(crate) fn control_level(cx: &Context<'_>, targets: &[usize]) -> Option<Level> {
    let op = cx.op;
    match &op.payload {
        Payload::Undo { target } if target.author == op.author => Some(Level::UndoOwn),
        Payload::Undo { .. } => Some(Level::UndoAny),
        Payload::Revert { .. } => targets
            .iter()
            .map(|&t| {
                let (level, author) = cx
                    .store
                    .level(t)
                    .expect("stage 9: a Revert target is an admitted control op");
                if author == op.author {
                    level
                } else {
                    Level::UndoAny
                }
            })
            .max(),
        _ => None,
    }
}

/// The capability bit `required(o)` of §B.1, for a kind that is not root
/// signed.
fn required(payload: &Payload, level: Option<Level>) -> u16 {
    match payload {
        Payload::Insert { .. } | Payload::Delete { .. } => Caps::TEXT,
        Payload::Move(_) => Caps::TREE,
        Payload::Anchor(_) => Caps::ANCHOR,
        Payload::Undo { .. } | Payload::Revert { .. } => {
            level.expect("a control op has a level").cap()
        }
        Payload::Grant(_) | Payload::Revocation(_) => {
            unreachable!("root-signed kinds need no capability")
        }
    }
}

/// Stage 10 for the op of `cx`, after stage 9 returned `targets`.
///
/// Root-signed kinds (`Grant`, `Revocation`) must be signed by `root_key`
/// (`RootOnly`); every other kind must not be (`RootCannotWrite`). Then,
/// for an op naming grant `g`, in order:
///
/// 1. `g ∈ ledger_past(o)` (`GrantNotInPast`);
/// 2. `g` is a `Grant` (`NotAGrant`);
/// 3. `g.grantee = o.signer` (`SignerMismatch`);
/// 4. `o.author ∈ g.authors` (`AuthorNotGranted`);
/// 5. `o.branch` is covered: `MAIN` by the `main` flag, any other branch by
///    `proposals` any or listing it (`BranchNotGranted`);
/// 6. `required(o) ⊆ g.caps` (`CapabilityNotGranted`);
/// 7. no `Revocation` in `ledger_past(o)` names `g` (`Revoked`).
///
/// Returns the op's control level (S5 retains it on admission).
///
/// Cost: O(1) for a root-signed kind, which walks no past. Otherwise step 1
/// walks `ledger_past(o)` once if stage 9 has not, then O(authors +
/// proposals) for the grant and O(1) per admitted revocation of `g`.
pub(crate) fn authorize(
    cx: &mut Context<'_>,
    root_key: &SignerKey,
    targets: &[usize],
) -> Result<Option<Level>, Unauthorized> {
    let (store, op) = (cx.store, cx.op);
    if matches!(op.payload, Payload::Grant(_) | Payload::Revocation(_)) {
        return if op.signer == *root_key {
            Ok(None)
        } else {
            Err(Unauthorized::RootOnly)
        };
    }
    if op.signer == *root_key {
        return Err(Unauthorized::RootCannotWrite);
    }
    let g = op
        .grant
        .expect("stage 3: every kind that is not root signed names a grant");
    let gi = cx.in_ledger(&g).ok_or(Unauthorized::GrantNotInPast)?;
    let Payload::Grant(grant) = &store.records[gi].op.payload else {
        return Err(Unauthorized::NotAGrant);
    };
    if grant.grantee != op.signer {
        return Err(Unauthorized::SignerMismatch);
    }
    if !grant.authors.iter().any(|a| a.actor == op.author) {
        return Err(Unauthorized::AuthorNotGranted);
    }
    let covered = if op.branch == BranchId::MAIN {
        grant.main
    } else {
        match &grant.proposals {
            ProposalScope::None => false,
            ProposalScope::Any => true,
            ProposalScope::List(list) => list.contains(&op.branch),
        }
    };
    if !covered {
        return Err(Unauthorized::BranchNotGranted);
    }
    let level = control_level(cx, targets);
    if !grant.caps.contains(required(&op.payload, level)) {
        return Err(Unauthorized::CapabilityNotGranted);
    }
    // Step 1 already walked `ledger_past(o)`, so this reads the kept set.
    let past = cx.ledger();
    if store.revocations_of(&g).iter().any(|&r| past.contains(r)) {
        return Err(Unauthorized::Revoked);
    }
    Ok(level)
}

impl From<Unauthorized> for Rejection {
    fn from(u: Unauthorized) -> Self {
        Self::Unauthorized(u)
    }
}
