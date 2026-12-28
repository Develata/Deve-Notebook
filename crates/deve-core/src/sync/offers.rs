//! Freeze all page boundaries before declaring totals. Originals are
//! borrowed for sizing and copied only as selected parts leave.
use super::{
    DeliveryPosition, Error, Frozen, IdSet, Reader, Result, Source, Target,
    frozen::{name, position, snapshot, target},
    receiver::{mask, positions},
    required,
    scratch::{Run, id_at, named},
    source::{bit, bits, ordered, vertex},
};
use deve_model::{
    NodeId, OpId,
    wire::{
        Bytes,
        sync::{Body, Exceptions, ITEMS, Mode, PART, Slot, Summary, WINDOW},
    },
};

impl Frozen {
    // Bound the number of pages independently of concurrent low-height
    // appends. On exhaustion refuse to publish an incomplete scan.
    pub(super) fn scan(&self, diff: &super::frozen::Difference) -> Result<Run> {
        let mut out = IdSet::new(&self.pool);
        let mut start = 0;
        let candidates = &diff.candidates;
        for _ in 0..candidates.len {
            if start == candidates.len {
                break;
            }
            let key = target(candidates.get(start)?);
            let range = self.heads.range(key)?;
            let slice = candidates.range(key)?;
            start = slice.end;
            let mut skip = true;
            for i in slice {
                let id = name(candidates.get(i)?);
                if !snapshot(&self.reader, |v| diff.prefixes.covers(&v, id))? {
                    skip = false;
                    break;
                }
            }
            if skip {
                continue;
            }
            let dag = match key[0] {
                0 => Target::Repository,
                1 => Target::Tree,
                _ => Target::Doc(NodeId(key[1..].try_into().unwrap())),
            };
            // The last admission in this DAG cannot have a successor
            // there at capture, so it is in the frozen cover (§2).
            // Local seq only bounds enumeration. Sort by full L height.
            let mut last = 0;
            for i in range {
                let id = name(self.heads.get(i)?);
                last = last.max(self.reader.at_cut(|v| v.sync_sequence(dag, id))?);
            }
            for first in (0..=last).step_by(256) {
                snapshot(&self.reader, |v| {
                    for seq in first..=last.min(first.saturating_add(255)) {
                        self.pool.check()?;
                        let (h, id) = v.sync_entry(dag, seq)?;
                        if !diff.prefixes.covers(&v, id)? {
                            out.add(ordered(h, id))?;
                        }
                    }
                    Ok(())
                })?;
            }
        }
        out.sorted()
    }
}

fn direct(
    hint: &Summary,
    marks: &mut IdSet,
    id: OpId,
    deps: impl Iterator<Item = OpId>,
) -> Result<bool> {
    let Summary::Bloom(b) = hint else {
        return Ok(false);
    };
    let positive = !b.bitmap.0.is_empty()
        && positions(&b.salt.0, id, b.bitmap.0.len()).all(|i| bit(&b.bitmap, i));
    if !positive {
        marks.add(named(id))?;
        return Ok(true);
    }
    if let Exceptions::List(ids) = &b.exceptions {
        for d in deps {
            if marks.has(named(d))? {
                marks.add(named(id))?;
                return Ok(ids.binary_search(&id).is_err());
            }
        }
    }
    Ok(false)
}

impl Source {
    /// Consume a finished search. The driver supplies the checked Hello
    /// versions and local page bounds, never a remote reader.
    pub fn plan(self, hint: &Body, versions: &Bytes, slots: usize, bytes: usize) -> Result<Offers> {
        self.end.check()?;
        hint.check().map_err(|_| Error::Invalid)?;
        let Body::Hint { summary } = hint else {
            return Err(Error::Invalid);
        };
        if !self.finished() {
            return Err(Error::Invalid);
        }
        let c = &self.cut;
        let mut plan = Offers::new(&c.reader, &c.pool, c.position, slots, bytes)?;
        check_versions(versions)?;
        if self.all_heads_known() {
            return if matches!(summary, Summary::Exact) {
                Ok(plan)
            } else {
                Err(Error::Invalid)
            };
        }
        let limit = c.pool.walk_limit();
        let diff = c.difference(&self.common)?;
        // A denial below any positive contradicts frozen admission,
        // even when version filtering would hide the missing slot.
        for i in 0..self.denied.len {
            let id = id_at(self.denied.get(i)?);
            if snapshot(&c.reader, |v| diff.prefixes.covers(&v, id))? {
                return Err(Error::Invalid);
            }
        }
        drop(self.denied);
        let order = match c.walk(&diff, limit)? {
            Some(order) => order,
            None => c.scan(&diff)?,
        };
        let mut marks = IdSet::new(&c.pool);
        for i in 0..order.len {
            let id = vertex(order.get(i)?);
            snapshot(&c.reader, |v| {
                let op = required(v.op(id)?)?;
                let send = direct(
                    summary,
                    &mut marks,
                    id,
                    op.parents.iter().chain(op.auth_deps.iter()).copied(),
                )?;
                if !bit(versions, op.rules as usize) {
                    plan.skip(op.rules)
                } else {
                    plan.push(id, required(v.original(id, <[u8]>::len)?)?, send)?
                }
                Ok(())
            })?;
        }
        Ok(plan)
    }
}

pub(super) fn check_versions(v: &Bytes) -> Result<()> {
    if v.0.len() != 8192 || bit(v, 0) {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// Immutable metadata plus a forward-only page cursor. Keep the selected
/// page alive until its last Part. Lane owns acknowledgements and credit.
pub struct Offers {
    pub(super) ended: bool,
    pub(super) end: super::Terminal,
    pub(super) reader: Reader,
    pub(super) position: DeliveryPosition,
    pub(super) slots: Run,
    pub(super) skipped: Bytes,
    pub(super) bytes: u64,
    pages: u64,
    width: usize,
    size: usize,
    direct: bool,
    pub(super) max_slots: usize,
    pub(super) max_bytes: usize,
    cursor: usize,
    index: u64,
    current: Vec<Slot>,
}

impl Offers {
    pub(super) fn new(
        reader: &Reader,
        pool: &super::Scratch,
        p: DeliveryPosition,
        slots: usize,
        bytes: usize,
    ) -> Result<Self> {
        if !(1..=ITEMS).contains(&slots) || !(1..=WINDOW).contains(&bytes) {
            return Err(Error::Limit);
        }
        Ok(Self {
            ended: false,
            end: Default::default(),
            reader: reader.clone(),
            position: p,
            slots: pool.run(),
            skipped: Bytes(vec![0; 8192]),
            pages: 0,
            bytes: 0,
            width: 0,
            size: 0,
            direct: false,
            max_slots: slots,
            max_bytes: bytes,
            cursor: 0,
            index: 0,
            current: Vec::new(),
        })
    }
    pub(super) fn skip(&mut self, rules: u16) {
        self.skipped.0[rules as usize / 8] |= 1 << (rules % 8)
    }
    pub(super) fn push(&mut self, id: OpId, len: usize, direct: bool) -> Result<()> {
        if len > self.max_bytes {
            return Err(Error::Limit);
        }
        if self.width == 0
            || self.width == self.max_slots
            || self.size + len > self.max_bytes
            || self.direct != direct
        {
            self.pages += 1;
            self.width = 0;
            self.size = 0;
            self.direct = direct;
        }
        let mut b = named(id);
        b[32..40].copy_from_slice(&self.pages.to_be_bytes());
        b[40..44].copy_from_slice(&(len as u32).to_be_bytes());
        b[44] = u8::from(direct);
        self.slots.push(b)?;
        self.width += 1;
        self.size += len;
        self.bytes = self.bytes.checked_add(len as u64).ok_or(Error::Limit)?;
        Ok(())
    }

    /// Proposed scan position. Completion still requires the checked reply.
    pub fn position(&self) -> Result<DeliveryPosition> {
        self.end.check()?;
        Ok(self.position)
    }

    /// Complete totals, before Want.
    pub fn declaration(&self) -> Result<Body> {
        self.end.check()?;
        Ok(Body::Plan {
            position: position(self.position),
            pages: self.pages,
            slots: self.slots.len as u64,
            bytes: self.bytes,
            skipped_versions: self.skipped.clone(),
        })
    }

    /// On a grant (or the private place), emit one Page or the counted End.
    pub fn page(&mut self) -> Result<Body> {
        self.end.check()?;
        let result = self.try_page();
        self.end.record(result)
    }
    fn try_page(&mut self) -> Result<Body> {
        if self.ended {
            return Err(Error::Invalid);
        }
        self.current.clear();
        if self.cursor == self.slots.len {
            self.ended = true;
            return Ok(Body::End {
                pages: self.pages,
                slots: self.slots.len as u64,
            });
        }
        let index = self.index;
        self.index += 1;
        for i in self.cursor..self.slots.len.min(self.cursor + self.max_slots) {
            let b = self.slots.get(i)?;
            if b[32..40] != self.index.to_be_bytes() {
                break;
            }
            self.direct = b[44] != 0;
            let id = id_at(b);
            let received = self.reader.at_cut(|v| v.received(id))?;
            self.current.push(Slot {
                id,
                length: u32::from_be_bytes(b[40..44].try_into().unwrap()),
                received,
            });
            self.cursor += 1;
        }
        Ok(Body::Page {
            index,
            mode: if self.direct {
                Mode::Direct
            } else {
                Mode::Exact
            },
            slots: self.current.clone(),
        })
    }

    /// Read at most one part. None at the exact selected end, including empty Want.
    pub fn part(&self, want: Option<&Body>, index: u64) -> Result<Option<Body>> {
        self.end.check()?;
        let result = self.try_part(want, index);
        self.end.record(result)
    }
    fn try_part(&self, want: Option<&Body>, index: u64) -> Result<Option<Body>> {
        if self.current.is_empty() {
            return Err(Error::Invalid);
        }
        let selection = match (self.direct, want) {
            (true, None) => None,
            (false, Some(Body::Want { mask })) => {
                bits(mask, self.current.len())?;
                Some(mask)
            }
            _ => return Err(Error::Invalid),
        };
        let mut skip = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_mul(PART))
            .ok_or(Error::Invalid)?;
        let mut out = Vec::with_capacity(PART);
        for (i, slot) in self.current.iter().enumerate() {
            if selection.is_some_and(|m| !bit(m, i)) {
                continue;
            }
            let len = slot.length as usize;
            if skip >= len {
                skip -= len;
                continue;
            }
            self.reader.at_cut(|v| {
                required(v.original(slot.id, |raw| {
                    if raw.len() != len {
                        return Err(deve_ledger::store::StoreError::StoreCorrupt(
                            "sync frame length",
                        ));
                    }
                    out.extend_from_slice(&raw[skip..len.min(skip + PART - out.len())]);
                    Ok(())
                })?)?
            })?;
            skip = 0;
            if out.len() == PART {
                break;
            }
        }
        Ok((!out.is_empty()).then(|| Body::Part {
            page: self.index - 1,
            index,
            bytes: Bytes(out),
        }))
    }
}

/// Current durable records decide exact selection, including rejections.
pub fn want(reader: &Reader, page: &Body) -> Result<Body> {
    page.check().map_err(|_| Error::Invalid)?;
    let Body::Page {
        mode: Mode::Exact,
        slots,
        ..
    } = page
    else {
        return Err(Error::Invalid);
    };
    snapshot(reader, |v| {
        Ok(Body::Want {
            mask: mask(slots.len(), |i| Ok(v.record_state(slots[i].id)?.is_none()))?,
        })
    })
}
