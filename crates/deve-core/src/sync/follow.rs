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
    reader: Reader,
    pool: Scratch,
    at: DeliveryPosition,
    slots: usize,
    bytes: usize,
}

impl Offers {
    /// Release the entire plan at End. Only the session can check its reply.
    pub fn follow(self) -> Follow {
        Follow {
            reader: self.reader,
            pool: self.slots.pool.clone(),
            at: self.position,
            slots: self.max_slots,
            bytes: self.max_bytes,
        }
    }
}

impl Follow {
    /// Fix the tip once. Validate even an idle position. The first row
    /// may use the whole spill quota, later candidates need at most one page.
    pub fn batch(&self, versions: &Bytes) -> Result<Option<Offers>> {
        check_versions(versions)?;
        let tip = self.reader.at_cut(|v| v.delivery_position())?;
        let mut plan = Offers::new(&self.reader, &self.pool, self.at, self.slots, self.bytes)?;
        for _ in 0..tip.number.saturating_sub(self.at.number).max(1) {
            let first = plan.position == self.at;
            let mut fits = true;
            let mut tentative = Vec::new();
            let mut bytes = plan.bytes;
            let mut skipped = plan.skipped.clone();
            let next = snapshot(&self.reader, |v| {
                let mut status = Ok(());
                let row = v
                    .visit_commit(plan.position, |id, rules| {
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
            if plan.position == tip {
                break;
            }
            if !fits {
                break;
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
