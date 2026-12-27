//! The in-process peer holds the immutable plan by ownership. A failed
//! attempt consumes it. No free-standing reply or cursor can close another.
use super::*;
use deve_ledger::{Response, State};

/// Observations at the page checks. Later wake-ups can change them.
#[derive(Default, Debug)]
pub struct States {
    /// At least one slot was admitted.
    pub admitted: bool,
    /// At least one slot was parked.
    pub parked: bool,
    /// At least one slot was held.
    pub held: bool,
    /// At least one slot was a recorded rejection.
    pub rejected: bool,
}

/// A checked end in this direction. No claim about archival or recovery.
pub struct Done {
    source: Reader,
    receiver: Reader,
    limits: Limits,
    position: DeliveryPosition,
    /// States at the page checks.
    pub states: States,
    /// Any source head still outside admission, for the initial cut only.
    pub head_gap: Option<bool>,
}

impl Done {
    /// Contiguous recorded prefix, including fully filtered rows.
    pub fn position(&self) -> DeliveryPosition {
        self.position
    }

    /// Continue from this checked end, exact-only. None means caught up
    /// through the observed tip. A reopen retires the old handles.
    pub fn follow(&self) -> Result<Option<Plan<'_>>> {
        self.receiver.at_cut(|_| Ok(()))?;
        let Some(batch) = suffix::read(&self.source, self.position, &self.receiver, self.limits)?
        else {
            return Ok(None);
        };
        let mut plan = Plan::new(
            &self.source,
            &self.receiver,
            self.limits,
            batch.position,
            batch.budget,
        );
        plan.skipped = batch.skipped;
        for offer in batch.slots {
            if !plan.push(Mode::Exact, offer) {
                return Err(Error::Limit);
            }
        }
        Ok(Some(plan))
    }
}

impl Plan<'_> {
    /// Give requested originals to the receiver's ledger delivery path,
    /// one page per call. Returning false after a page simulates disconnect:
    /// the recorded writes stand, but there is no checked end.
    pub fn exchange(
        self,
        mut deliver: impl FnMut(&[&[u8]]) -> store::Result<Vec<Response>>,
        mut proceed: impl FnMut(usize) -> bool,
    ) -> Result<Option<Done>> {
        let mut states = States::default();
        let mut totals = (0, 0u64);
        for (index, page) in self.pages.iter().enumerate() {
            let wanted = self.requests(index)?;
            let frames = self.source.at_cut(|v| {
                let mut frames = Vec::with_capacity(wanted.len());
                for offer in &wanted {
                    let frame = required(v.original(offer.id, <[u8]>::to_vec)?)?;
                    if frame.len() != offer.bytes {
                        return Err(StoreError::StoreCorrupt("changed original length"));
                    }
                    frames.push(frame);
                }
                Ok(frames)
            })?;
            if !frames.is_empty() {
                let responses = deliver(&frames.iter().map(Vec::as_slice).collect::<Vec<_>>())?;
                if responses.len() != wanted.len()
                    || responses
                        .iter()
                        .any(|r| matches!(r, Response::CopyRefused(_) | Response::Rejected(_)))
                {
                    return Err(Error::Invalid);
                }
            }
            let complete = self.receiver.at_cut(|v| {
                for offer in &page.slots {
                    match v.record_state(offer.id)? {
                        None => return Ok(false),
                        Some(State::Admitted) => states.admitted = true,
                        Some(State::Parked) => states.parked = true,
                        Some(State::Held(_)) => states.held = true,
                        Some(State::Rejected(_)) => states.rejected = true,
                    }
                    totals.0 += 1;
                    totals.1 += offer.bytes as u64;
                }
                Ok(true)
            })?;
            if !complete {
                return Err(Error::Invalid);
            }
            if !proceed(index) {
                return Ok(None);
            }
        }
        if totals != self.totals() {
            return Err(Error::Invalid);
        }
        self.source.at_cut(|_| Ok(()))?;
        let head_gap = self.receiver.at_cut(|v| {
            let Some(heads) = self.initial_heads else {
                return Ok(None);
            };
            let mut gap = false;
            for &id in heads.iter() {
                gap |= v.record_state(id)? != Some(State::Admitted);
            }
            Ok(Some(gap))
        })?;
        Ok(Some(Done {
            source: self.source.clone(),
            receiver: self.receiver.clone(),
            limits: self.limits,
            position: self.position,
            states,
            head_gap,
        }))
    }
}
