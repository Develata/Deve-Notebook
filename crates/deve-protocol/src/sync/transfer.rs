//! One plan at a time. Counts include offers even when Want selects none.
use super::*;
use crate::parts;

#[derive(Default)]
pub(super) struct Unit {
    pub plan: u64,
    pub page: u64,
    pub slots: u64,
    number: u64,
    pages: u64,
    bytes: u64,
    pub index: u64,
    offered: u64,
    sum: u64,
    large: bool,
    exact: bool,
    pub entries: Vec<Slot>,
    pub selected: Vec<bool>,
    pub size: usize,
    pub part: u64,
}
fn feasible(pages: u64, slots: u64, bytes: u64) -> Result<()> {
    require(
        pages <= slots
            && slots.div_ceil(ITEMS as u64) <= pages
            && slots <= bytes / 70
            && bytes.div_ceil(WINDOW as u64) <= pages,
    )
}

impl Unit {
    pub fn begin(&mut self, m: u64, body: &Body, exact: bool) -> Result<Step> {
        let Body::Plan {
            position,
            pages,
            slots,
            bytes,
            ..
        } = body
        else {
            unreachable!()
        };
        feasible(*pages, *slots, *bytes)?;
        *self = Self {
            plan: m,
            number: position.number,
            pages: *pages,
            slots: *slots,
            bytes: *bytes,
            exact,
            large: *bytes > PART as u64,
            ..Self::default()
        };
        Ok(self.next_page())
    }
    fn next_page(&self) -> Step {
        if self.index == self.pages {
            Step::End
        } else if self.large {
            Step::Grant(false)
        } else {
            Step::Page
        }
    }
    fn select(&mut self, mask: Option<&Bytes>) -> Result<Step> {
        if let Some(v) = mask {
            bits(v, self.entries.len())?;
        }
        self.size = 0;
        self.part = 0;
        for (i, e) in self.entries.iter().enumerate() {
            let take = mask.is_none_or(|v| bit(v, i));
            self.selected.push(take);
            if take {
                self.size += e.length as usize;
            }
        }
        Ok(if self.size == 0 {
            Step::Receipt
        } else {
            Step::Parts
        })
    }
    pub fn next(
        &mut self,
        step: &Step,
        m: u64,
        body: &Body,
        scratch: &mut impl Scratch,
        gap: &mut bool,
    ) -> Result<Step> {
        match (step, body) {
            (Step::Grant(false), Body::Queued { index }) if *index == self.index => {
                Ok(Step::Grant(true))
            }
            (Step::Grant(_), Body::Ready { index }) if *index == self.index => Ok(Step::Page),
            (Step::Page, Body::Page { index, mode, slots }) => {
                require(*index == self.index && (!self.exact || *mode == Mode::Exact))?;
                self.offered = add(self.offered, slots.len() as u64)?;
                self.sum = add(self.sum, slots.iter().map(|s| u64::from(s.length)).sum())?;
                require(self.sum <= self.bytes && self.offered <= self.slots)?;
                feasible(
                    self.pages - self.index - 1,
                    self.slots - self.offered,
                    self.bytes - self.sum,
                )?;
                for slot in slots {
                    scratch.insert(Some(self.number), slot.id)?;
                }
                self.page = m;
                self.entries.clone_from(slots);
                if *mode == Mode::Exact {
                    Ok(Step::Want)
                } else {
                    self.select(None)
                }
            }
            (Step::Want, Body::Want { mask }) => self.select(Some(mask)),
            (Step::Parts, Body::Part { page, index, bytes }) => {
                require(*page == self.index && *index == self.part)?;
                require(bytes.0.len() == parts::place(self.part as usize, PART, self.size).len())?;
                self.part += 1;
                Ok(
                    if self.part == parts::count(self.size as u64, PART as u32) {
                        Step::Receipt
                    } else {
                        Step::Parts
                    },
                )
            }
            (Step::Receipt, Body::Recorded { page } | Body::Deferred { page, .. }) => {
                require(*page == self.index)?;
                if let Body::Deferred { mask, .. } = body {
                    bits(mask, self.entries.len())?;
                    require(
                        mask.0.iter().any(|&b| b != 0)
                            && self
                                .selected
                                .iter()
                                .enumerate()
                                .all(|(i, &take)| take || !bit(mask, i)),
                    )?;
                    *gap = true;
                }
                self.entries.clear();
                self.selected.clear();
                self.index += 1;
                Ok(self.next_page())
            }
            (Step::End, Body::End { pages, slots }) => {
                require(
                    *pages == self.pages
                        && *slots == self.slots
                        && self.sum == self.bytes
                        && self.index == *pages
                        && self.offered == *slots,
                )?;
                Ok(Step::Finish(m))
            }
            _ => Err(Abort::Protocol),
        }
    }
}
