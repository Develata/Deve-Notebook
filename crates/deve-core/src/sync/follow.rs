//! A short-lived scan handle bound to the Reader of the prior unit.
//! The session decides when the checked reply permits scanning again.
use super::{
    frozen::{snapshot, visiting},
    offers::check_versions,
    source::bit,
    *,
};
use deve_model::wire::Bytes;

/// Local scan position. No prefix-coverage claim, including after Incomplete.
pub struct Follow {
    pub(super) end: super::Terminal,
    reader: Reader,
    pool: Scratch,
    at: DeliveryPosition,
    slots: usize,
    bytes: usize,
}

impl Offers {
    /// Release the entire plan at End. Only the session can check its reply.
    pub fn follow(self) -> Result<Follow> {
        self.end.check()?;
        if !self.ended {
            return Err(Error::Invalid);
        }
        Ok(Follow {
            end: Default::default(),
            reader: self.reader,
            pool: self.slots.pool.clone(),
            at: self.position,
            slots: self.max_slots,
            bytes: self.max_bytes,
        })
    }
}

impl Follow {
    /// Fix the tip once. Validate even an idle position. The first row
    /// may use the whole spill quota, later candidates need at most one page.
    pub fn batch(&self, versions: &Bytes) -> Result<Option<Offers>> {
        self.end.check()?;
        let result = self.try_batch(versions);
        self.end.record(result)
    }
    fn try_batch(&self, versions: &Bytes) -> Result<Option<Offers>> {
        check_versions(versions)?;
        let tip = self.reader.at_cut(|v| v.delivery_position())?;
        let mut plan = Offers::new(&self.reader, &self.pool, self.at, self.slots, self.bytes)?;
        if self.at.number >= tip.number {
            return if self.at == tip {
                Ok(None)
            } else {
                Err(Error::Reset)
            };
        }
        for _ in self.at.number..tip.number {
            let first = plan.position == self.at;
            let mut fits = true;
            let mut tentative = Vec::new();
            let mut bytes = plan.bytes;
            let mut skipped = plan.skipped.clone();
            let mut next = None;
            let mut complete = false;
            // S1 encodes the row count as u32. Recheck the entire prefix
            // on every slice, including after concurrent eviction.
            for offset in (0..u32::MAX as usize).step_by(256) {
                let piece = snapshot(&self.reader, |v| {
                    let mut status = Ok(());
                    let row = v
                        .visit_commit(plan.position, offset, |id, rules, last| {
                            complete = last;
                            if !bit(versions, rules as usize) {
                                skipped.0[rules as usize / 8] |= 1 << (rules % 8);
                                return Ok(true);
                            }
                            let len = required(v.original(id, <[u8]>::len)?)?;
                            if first {
                                return visiting(&mut status, plan.push(id, len, false));
                            }
                            bytes += len as u64;
                            if tentative.len() + plan.slots.len == self.slots
                                || bytes > self.bytes as u64
                            {
                                fits = false;
                                return Ok(false);
                            }
                            tentative.push((id, len));
                            Ok(true)
                        })?
                        .map_err(|_| Error::Reset)?;
                    status?;
                    Ok(row)
                })?;

                if piece.is_none() || (next.is_some() && piece != next) {
                    return Err(Error::Reset);
                }
                next = piece;
                if !fits || complete {
                    break;
                }
            }
            if !fits {
                break;
            }

            if !complete {
                return Err(Error::Reset);
            }
            let end = next.ok_or(Error::Reset)?;
            if end.number == tip.number && end != tip {
                return Err(Error::Reset);
            }
            for (id, len) in tentative {
                plan.push(id, len, false)?
            }
            plan.skipped = skipped;
            plan.position = end;
            if plan.slots.len > self.slots || plan.bytes > self.bytes as u64 {
                break;
            }
        }
        Ok((plan.position != self.at).then_some(plan))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::World;
    use crate::sync::{
        scratch::tests::Memory,
        tests::{create, put},
    };
    #[test]
    fn wrong_row_or_position_never_advances() {
        let w = World::build();
        let (_d, mut a) = create(Default::default());
        let s = Scratch::new(4096, 1 << 26, Memory);
        let mut v = Bytes(vec![0; 8192]);
        v.0[0] = 2;
        let reader = a.reader();
        let at = |p| Follow {
            reader: reader.clone(),
            pool: s.clone(),
            slots: 256,
            bytes: 2 << 20,
            at: p,
            end: Default::default(),
        };
        let start = at(reader.at_cut(|v| v.delivery_position()).unwrap());
        put(&mut a, &w, &["g1"]);
        let tip = reader.at_cut(|v| v.delivery_position()).unwrap();
        let at = |p| at(p).batch(&v);
        let mut bad = tip;
        bad.fingerprint[0] ^= 1;
        assert!(matches!(at(bad), Err(Error::Reset)), "prefix at tip");
        bad = tip;
        bad.number += 1;
        assert!(matches!(at(bad), Err(Error::Reset)), "ahead of tip");
        bad = tip;
        bad.generation[0] ^= 1;
        assert!(matches!(at(bad), Err(Error::Reset)), "generation");
        // A complete row whose fingerprint does not cover its admissions.
        let mut row = vec![1, 1];
        row.extend([0; 33]);
        row.extend(1u32.to_be_bytes());
        row.extend(w.id("g1").0);
        row.extend(0u32.to_be_bytes());
        a.test_edit_raw_row("delivery", &1u64.to_be_bytes(), Some(&row))
            .unwrap();
        // The tip comparison can also catch this. Require rejection
        // before any admission is exposed, even on the last row.
        let row = reader
            .at_cut(|v| v.visit_commit(start.at, 0, |_, _, _| panic!("exposed invalid row")))
            .unwrap();
        assert!(row.is_err());
        assert!(matches!(start.batch(&v), Err(Error::Reset)), "row");
    }
}
