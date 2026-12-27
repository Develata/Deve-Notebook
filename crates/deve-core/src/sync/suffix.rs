use super::*;

/// One whole-row live batch. Its position is a proposed end, not evidence
/// of recording. Every slot is exact, even an echo.
pub(super) struct Suffix {
    /// End of the final included row.
    pub position: DeliveryPosition,
    pub budget: Budget,
    /// Supported admissions in delivery order.
    pub slots: Vec<Slot>,
    /// Unsupported versions anywhere in these rows.
    pub skipped: BTreeSet<u16>,
}

impl Cut {
    /// Read through at most the tip observed on entry. The caller must
    /// finish the previous plan before scanning from its checked end.
    pub(super) fn suffix(
        &self,
        source: &Reader,
        at: DeliveryPosition,
        receiver: &Reader,
    ) -> Result<Option<Suffix>> {
        if !self.reader.same_instance(source)
            || source.repo() != receiver.repo()
            || at.generation != self.position.generation
            || at.number < self.position.number
        {
            return Err(Error::Reset);
        }
        let tip = source.at_cut(|v| v.delivery_position())?;
        let mut budget = self.limits.budget()?;
        budget.charge(4096)?;
        let mut batch = Suffix {
            position: at,
            budget,
            slots: Vec::new(),
            skipped: BTreeSet::new(),
        };
        let mut bytes = 0;
        // Validate even a position at (or past) tip.
        for _ in 0..tip.number.saturating_sub(at.number).max(1) {
            let next = source
                .delivery_commit(batch.position)?
                .map_err(|_| Error::Reset)?;
            if batch.position.number == tip.number {
                break;
            }
            let row = next
                .filter(|r| r.follows(batch.position))
                .ok_or(Error::Reset)?;
            let start = batch.slots.len();
            let mut skipped = BTreeSet::new();
            let mut fits = true;
            let mut limit = false;
            source.at_cut(|v| {
                for a in &row.admissions {
                    let rules = required(v.header(a.id)?)?.rules;
                    if receiver.supported_versions().binary_search(&rules).is_err() {
                        if !batch.skipped.contains(&rules) && !skipped.contains(&rules) {
                            if batch.budget.charge(128).is_err() {
                                limit = true;
                                break;
                            }
                            skipped.insert(rules);
                        }
                        continue;
                    }
                    let offer = slot(&v, a.id)?;
                    bytes += offer.bytes;
                    fits &= batch.slots.len() < self.limits.slots && bytes <= self.limits.bytes;
                    if !fits && batch.position != at {
                        break;
                    }
                    if offer.bytes > self.limits.bytes || batch.budget.charge(512).is_err() {
                        limit = true;
                        break;
                    }
                    batch.slots.push(offer);
                }
                Ok(())
            })?;
            if limit {
                return Err(Error::Limit);
            }
            if !fits && batch.position != at {
                batch.slots.truncate(start);
                break;
            }
            batch.position = row.position();
            batch.skipped.extend(skipped);
            if !fits {
                break;
            }
        }
        Ok((batch.position != at).then_some(batch))
    }
}
