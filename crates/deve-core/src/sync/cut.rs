use super::*;

/// A local cut retains an instance handle, never a read transaction.
pub struct Cut {
    pub(super) reader: Reader,
    pub(super) position: DeliveryPosition,
    pub(super) covers: Covers,
    pub(super) heads: Frontier,
    pub(super) pending: Option<Vec<OpId>>,
    pub(super) limits: Limits,
    pub(super) budget: Budget,
}

impl Cut {
    /// Run on a reader worker. No peer calls inside the snapshot.
    pub fn capture(reader: &Reader, limits: Limits) -> Result<Self> {
        Self::capture_with(reader, limits, || {})
    }

    pub(super) fn capture_with(
        reader: &Reader,
        limits: Limits,
        after_heads: impl FnOnce(),
    ) -> Result<Self> {
        let mut budget = limits.budget()?;
        budget.charge(4096)?;
        let mut covers = Covers::new();
        let mut pending = Vec::new();
        let cap = limits.bitmap * 8 / 10;
        let mut full = false;
        let position = reader.at_cut(|view| {
            view.visit_raw_heads(|target, _, id| {
                let k = key(target);
                if !covers.contains_key(&k) && budget.charge(1536).is_err()
                    || budget.charge(384).is_err()
                {
                    full = true;
                    return Ok(false);
                }
                covers.entry(k).or_default().insert(id);
                Ok(true)
            })?;
            if !full {
                let mut repo = BTreeSet::new();
                view.visit_history(Target::Repository, None, |_, id| {
                    let op = required(view.op(id)?)?;
                    for d in op.parents.iter().chain(op.auth_deps.iter()) {
                        // Only repository dependencies can be in this set.
                        if repo.remove(d) {
                            budget.release(384);
                        }
                    }
                    if budget.charge(384).is_err() {
                        full = true;
                        return Ok(false);
                    }
                    repo.insert(id);
                    Ok(true)
                })?;
                if !repo.is_empty() {
                    covers.insert(key(Target::Repository), repo);
                }
            }
            if !full {
                view.visit_pending_ids(cap, |id| {
                    if budget.charge(128).is_err() {
                        full = true;
                        return false;
                    }
                    pending.push(id);
                    true
                })?;
            }
            after_heads();
            view.delivery_position()
        })?;
        if full {
            return Err(Error::Limit);
        }
        let heads = covers.values().flatten().copied().collect();
        Ok(Self {
            reader: reader.clone(),
            position,
            covers,
            heads,
            pending: (pending.len() <= cap).then_some(pending),
            limits,
            budget,
        })
    }

    /// Delivery tip at capture.
    pub fn position(&self) -> DeliveryPosition {
        self.position
    }
    /// Union of all target covers.
    pub fn heads(&self) -> &Frontier {
        &self.heads
    }
    /// Inclusive frozen admission, even after appends.
    pub fn contains(&self, id: OpId) -> Result<bool> {
        Ok(self.reader.at_cut(|v| v.contains_l(&self.heads, id))? == Some(true))
    }
}
