//! Replays Deve-Notebook text histories in Loro (work item W5,
//! `docs/work/1a.md`), so that Loro's character order can be compared with
//! the FugueMax reference. The result is evidence for ADR 0017's Loro
//! fallback condition, not a verdict on either implementation.

use deve_crdt::text::VisibleChar;
use deve_model::TextEvent;

/// Why a history could not be replayed in Loro.
#[derive(Debug)]
pub struct LoroDiffError(pub String);

/// Replays `events` (given in a causal order) in Loro, interpreting each
/// event at its own `text_parents` version. Returns Loro's visible
/// characters, mapped back to Deve-Notebook character identities and
/// authors.
pub fn loro_visible(events: &[TextEvent]) -> Result<Vec<VisibleChar>, LoroDiffError> {
    let _ = events;
    todo!("W5")
}
