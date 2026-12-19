//! S2 owner item 3(g). Only the witnesses are reduced. B5 judges the
//! original frontier, including any redundant members, in the signed trial.
use super::{Context, Decision, auth::Selection, base};
use deve_ledger::store::{CommandCut, Result};
use deve_model::{Anchor, Caps, Frontier, OpId, Payload, Target, request::CommandBase};

/// The maxima of the base and the grant, at about two probes per head.
fn witnesses(cut: &CommandCut<'_>, base: &Frontier, grant: OpId) -> Result<Frontier> {
    let heads = base::maxima(cut, base)?;
    if base::contains(cut, &heads, grant)? {
        return Ok(heads);
    }
    let mut witnesses = vec![grant];
    for &head in heads.iter() {
        if cut.covers_l(grant, head)? != Some(true) {
            witnesses.push(head);
        }
    }
    Ok(witnesses.into_iter().collect())
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn anchor(
        self,
        base: &CommandBase,
        name: &str,
        message: &str,
    ) -> Result<Decision<'a>> {
        let grant = match self.signing(base.branch, Caps::ANCHOR)? {
            Selection::Continue(id) => id,
            Selection::Break(answer) => return Ok(answer),
        };
        let auth_deps = witnesses(self.cut, &base.base, grant)?;
        let payload = Payload::Anchor(Anchor {
            name: name.into(),
            message: message.into(),
            frontier: base.base.clone(),
        });
        self.single(self.op(
            base,
            Target::Repository,
            grant,
            Frontier::root(),
            auth_deps,
            payload,
        ))
    }
}
