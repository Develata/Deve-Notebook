//! Map the selected prefix back to full-page slot numbers.
use deve_core::Engine;
use deve_ledger::{
    Response,
    store::{DeliverySliceLimits, PeerFrame, Pending, StoreError},
};
use deve_model::wire::{Bytes, sync::Abort};

pub(super) struct Intake {
    selected: Vec<usize>,
    pub consumed: usize,
    pub withheld: Bytes,
}

impl Intake {
    pub fn new(slots: usize, selected: Vec<usize>) -> Self {
        Self {
            selected,
            consumed: 0,
            withheld: Bytes(vec![0; slots.div_ceil(8)]),
        }
    }
    pub fn complete(&self) -> bool {
        self.consumed == self.selected.len()
    }

    pub fn slice(
        &mut self,
        engine: &mut Engine,
        remaining: &[PeerFrame<'_>],
        caps: Pending,
        limits: DeliverySliceLimits,
    ) -> Result<Result<(), Abort>, StoreError> {
        if remaining.is_empty() || self.selected.len() - self.consumed != remaining.len() {
            return Ok(Err(Abort::Protocol));
        }
        let report = engine.deliver_peer_slice(remaining, caps, limits)?;
        if report.consumed == 0 || report.consumed != report.slots.len() {
            return Ok(Err(Abort::Limit));
        }
        for (slot, &index) in report.slots.iter().zip(&self.selected[self.consumed..]) {
            match slot {
                Some(Response::New(_) | Response::Duplicate(_)) => {}
                None => self.withheld.0[index / 8] |= 1 << (index % 8),
                Some(_) => return Ok(Err(Abort::Copy)),
            }
        }
        self.consumed += report.consumed;
        Ok(Ok(()))
    }
}
