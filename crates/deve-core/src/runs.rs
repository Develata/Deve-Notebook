//! Source identity intervals shared by document pages, edits and controls.
use deve_ledger::store::codec::Run;
use deve_model::OpId;

/// An insertion fixes the scalar and author of each offset permanently.
/// Maximal identity runs thus compare all three fields without copying text.
pub(crate) fn maximal(runs: impl Iterator<Item = (OpId, u32, u32)>) -> impl Iterator<Item = Run> {
    let mut runs = runs.peekable();
    std::iter::from_fn(move || {
        let (op, offset, mut len) = runs.next()?;
        while let Some((_, _, n)) =
            runs.next_if(|&(id, start, _)| id == op && start == offset + len)
        {
            len += n;
        }
        Some(Run { op, offset, len })
    })
}
