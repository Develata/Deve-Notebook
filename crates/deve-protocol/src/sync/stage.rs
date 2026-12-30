//! Optional receiving storage, outside the clockless transcript.
use super::*;
use crate::{
    parts,
    server::{Admission, admission::Charge},
};

/// Charged page, movable into a writer job. Keep until its last slice ends.
pub struct Frames {
    slots: Vec<Slot>,
    bytes: Vec<u8>,
    // Rust drops fields in declaration order. Return the budget last.
    _charge: Charge,
}
impl Frames {
    /// Selected originals in slot order, including each sender timestamp.
    pub fn iter(&self) -> impl Iterator<Item = (&Slot, &[u8])> {
        let mut rest = self.bytes.as_slice();
        self.slots.iter().map(move |slot| {
            let (frame, next) = rest.split_at(slot.length as usize);
            rest = next;
            (slot, frame)
        })
    }
}

/// Reserve after Direct or when sending Want, before accepting any parts.
/// No assembly is needed for an empty selection. Times are milliseconds.
pub struct Assembly {
    frames: Frames,
    deadline: u64,
    page: u64,
    next: u64,
}
impl Assembly {
    /// Acquire the charge before allocating the page.
    pub fn new<S>(lane: &Lane<S>, admission: &Admission, now: u64) -> Result<Self> {
        let u = &lane.unit;
        require(matches!(lane.step, Step::Parts) && u.part == 0)?;
        let charge = admission.charge(u.size as u64).ok_or(Abort::Limit)?;
        Ok(Self {
            frames: Frames {
                _charge: charge,
                slots: u
                    .entries
                    .iter()
                    .zip(&u.selected)
                    .filter(|(_, take)| **take)
                    .map(|(slot, _)| slot.clone())
                    .collect(),
                bytes: vec![0; u.size],
            },
            deadline: parts::deadline(now, 60_000),
            page: u.index,
            next: 0,
        })
    }
    /// Arm even when the socket is silent.
    pub fn deadline(&self) -> u64 {
        self.deadline
    }

    /// Stage the validated Part before returning credit.
    pub fn stage(&mut self, body: &Body, now: u64) -> Result<()> {
        if now >= self.deadline {
            return Err(Abort::Timeout);
        }
        let Body::Part { page, index, bytes } = body else {
            return Err(Abort::Protocol);
        };
        let size = self.frames.bytes.len();
        require(
            *page == self.page
                && *index == self.next
                && self.next < parts::count(size as u64, PART as u32),
        )?;
        let range = parts::place(self.next as usize, PART, size);
        require(range.len() == bytes.0.len())?;
        self.frames.bytes[range].copy_from_slice(&bytes.0);
        self.next += 1;
        Ok(())
    }
    /// Verify with the ledger's frame decoder before dispatch.
    pub fn finish(self, mut identify: impl FnMut(&[u8]) -> Result<OpId>) -> Result<Frames> {
        require(self.next == parts::count(self.frames.bytes.len() as u64, PART as u32))?;
        for (slot, frame) in self.frames.iter() {
            if identify(frame)? != slot.id {
                return Err(Abort::Copy);
            }
        }
        Ok(self.frames)
    }
}
