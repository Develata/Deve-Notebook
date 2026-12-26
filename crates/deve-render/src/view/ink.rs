//! Scroll flow. Keep the ink selected by the last update apart from
//! the layouts used for hit testing and cursor movement.

use super::*;

pub(super) struct Extra {
    block: usize,
    top: Units,
    laid: Arc<Laid>,
}

/// Screen positions before an update under the same press.
pub(super) struct Held {
    first: usize,
    y: Units,
}

impl View {
    /// Printed blocks already belong to their sheets.
    pub(super) fn spill(&self, laid: &Laid) -> Spill {
        if self.sheets.is_some() {
            Spill::default()
        } else {
            laid.spill(self.shot_in(laid))
        }
    }

    pub(super) fn has_bitmap(&self, laid: &Laid) -> bool {
        let unknown = |block: &Laid| block.overhangs.iter().any(|o| o.uncertain);
        unknown(laid) || self.shot_in(laid).is_some_and(unknown)
    }

    fn shot_in(&self, laid: &Laid) -> Option<&Laid> {
        laid.basis.room?;
        Some(&self.companion.as_ref()?.shot()?.laid)
    }

    /// Paint may need the companion of a block whose text is already
    /// offscreen. Never take a layout prepared for a later update.
    pub(super) fn placed(&self, block: usize) -> Option<(Units, &Laid)> {
        if let Ok(i) = self.ink.binary_search_by_key(&block, |e| e.block) {
            let e = &self.ink[i];
            return Some((e.top, &e.laid));
        }
        let laid = self.laid.get(&self.slots[block].id)?;
        Some((self.heights.before(block).height - self.top, laid))
    }

    #[cfg(test)]
    pub(super) fn ink_only_count(&self) -> usize {
        self.ink
            .iter()
            .filter(|e| !self.laid.contains_key(&self.slots[e.block].id))
            .count()
    }

    /// Reuse the last frame, subject to the usual invalidation of
    /// widths, macros, external sizes, numbering and changed blocks.
    pub(super) fn restore_ink(&mut self, same: bool) -> Option<Held> {
        let mut held = None;
        if same
            && self.press.is_some()
            && self.sheets.is_none()
            && let Some(first) = self.heights.at(self.top)
        {
            held = Some(Held {
                first,
                y: self.heights.before(first).height - self.top,
            });
        }
        for extra in &self.ink {
            let id = self.slots[extra.block].id;
            self.laid
                .entry(id)
                .or_insert_with(|| Arc::clone(&extra.laid));
        }
        held
    }

    /// Only measured heights have ink. Neither a new estimate nor a
    /// deferred layout can move the current frame while it is painted.
    pub(super) fn collect_ink(&mut self, doc: &Document, res: &mut Resources, held: Option<Held>) {
        if self.sheets.is_some() || self.screen() == 0 {
            self.ink.clear();
            return;
        }
        let (top, h) = (self.top, self.screen());
        let mut hits = Vec::new();
        self.heights
            .overhangs(top..top + h, |block, y| hits.push((block, y)));
        // Colour glyphs can use host bitmaps with no known outline at
        // this scale. Keep those in the already laid out margin, too.
        for &i in &self.uncertain {
            let y = self.heights.before(i).height - top;
            if (y >= h || y + self.heights.get(i).height <= 0)
                && self.near.contains(&self.slots[i].id)
            {
                hits.push((i, y));
            }
        }
        hits.sort_unstable_by_key(|p| p.0);
        hits.dedup_by_key(|p| p.0);
        if let Some(old) = held {
            self.keep_ink(old, &mut hits);
        }
        // A press can release a deferred correction without changing
        // the logical viewport or rebuilding either layout.
        let old = self.ink.iter().map(|e| (e.block, e.top));
        self.is_news |= hits.iter().copied().ne(old);
        self.ink.clear();
        for (block, y) in hits {
            debug_assert_eq!(self.heights.get(block).guesses, 0);
            let laid = self.lay(doc, res, block);
            let id = self.slots[block].id;
            if !self.near.contains(&id) {
                self.laid.remove(&id);
            }
            self.ink.push(Extra {
                block,
                top: y,
                laid,
            });
        }
    }

    /// A corrected estimate can separate visible ink from its owner.
    /// Follow the motion of a visible block, not the change in the
    /// document offset, which includes corrections above the viewport.
    fn keep_ink(&self, old: Held, hits: &mut Vec<(usize, Units)>) {
        let h = self.screen();
        let shift = self.heights.before(old.first).height - self.top - old.y;
        if shift == 0 {
            hits.clear();
        } else if -h < shift && shift < h {
            // Defer a new measurement that would have appeared on
            // the part of the previous screen that is still visible.
            let first = self.top + shift;
            let mut prior = Vec::new();
            self.heights
                .overhangs(first..first + h, |block, _| prior.push(block));
            hits.retain(|&(i, _)| {
                prior.binary_search(&i).is_err()
                    || self.ink.binary_search_by_key(&i, |e| e.block).is_ok()
            });
        }

        // Held ink wins only while it is still in view. After a jump
        // fresh ink of the same owner may be all that reaches the screen.
        let n = hits.len();
        for extra in &self.ink {
            let i = extra.block;
            let moved = extra.top + shift;
            if !self.still_visible(extra, moved) {
                continue;
            }
            if let Ok(j) = hits[..n].binary_search_by_key(&i, |p| p.0) {
                hits[j].1 = moved;
            } else {
                hits.push((i, moved));
            }
        }
        if n > 0 && hits.len() > n {
            hits.sort_unstable_by_key(|p| p.0);
        }
    }

    fn still_visible(&self, extra: &Extra, y: Units) -> bool {
        let i = extra.block;
        let id = self.slots[i].id;
        let laid = &extra.laid;
        // A press beginning in source mode does not freeze numbers.
        // New references can invalidate the layout or move it onto
        // the screen even when the first line has not moved at all.
        if self.heights.get(i).guesses != 0
            || !self
                .laid
                .get(&id)
                .is_some_and(|current| Arc::ptr_eq(current, laid))
        {
            return false;
        }
        let h = self.screen();
        let now = self.heights.before(i).height - self.top;
        if now < h && now + laid.height > 0 {
            return false;
        }
        let near = self.near.contains(&id);
        laid.reaches(-y..h - y, near)
            || self
                .shot_in(laid)
                .is_some_and(|shot| shot.reaches(-y - laid.room..h - y - laid.room, near))
    }

    pub(crate) fn extra_ink(&self, above: bool) -> impl Iterator<Item = (Units, &Laid)> {
        let split = if self.ink.is_empty() {
            0
        } else {
            let first = self.heights.at(self.top).unwrap_or(self.slots.len());
            self.ink.partition_point(|item| item.block < first)
        };
        let items = if above {
            &self.ink[..split]
        } else {
            &self.ink[split..]
        };
        items.iter().map(|x| (x.top, x.laid.as_ref()))
    }
}
