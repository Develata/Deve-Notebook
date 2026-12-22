//! Alias CAS and authorization share the writer transaction.
use super::{Context, Decision, auth::Selection, refuse};
use deve_ledger::store::{AliasChange, Prepared, Result, codec::Detail};
use deve_model::{BranchId, code::Code};

impl<'a> Context<'a, '_, '_> {
    pub(super) fn alias(
        self,
        name: &str,
        expected: Option<BranchId>,
        to: Option<BranchId>,
    ) -> Result<Decision<'a>> {
        let current = self.cut.alias(name)?;
        if current != expected {
            return Ok(refuse(Code::AliasChanged, Detail::None));
        }
        #[cfg(feature = "testkit")]
        let authorization = crate::Point::AuthorizationBegin.enter();
        let grants = self.cut.grants(self.call.session.key)?;
        for branch in current
            .into_iter()
            .chain(to.filter(|b| Some(*b) != current))
        {
            if let Selection::Break(answer) = self.select(&grants, branch, None)? {
                return Ok(answer);
            }
        }
        #[cfg(feature = "testkit")]
        drop(authorization);
        Ok(Prepared::Alias(match to {
            Some(branch) => AliasChange::Put {
                name: name.into(),
                branch,
            },
            None => AliasChange::Remove(name.into()),
        }))
    }
}
