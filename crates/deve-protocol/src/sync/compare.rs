//! Directory and probe counters. S1 order puts group zero first, so a
//! single running hash suffices even for a wide directory.
use super::*;

#[derive(Default)]
pub(super) struct Search {
    heads: u64,
    targets: u64,
    digests: Vec<Digest>,
    diff: Option<Bytes>,
    group: usize,
    hash: Option<Group>,
    target: Option<Bytes>,
    total: u64,
    offset: u64,
    last: Option<OpId>,
    rounds: u64,
    probes: u64,
    pub missing: u64,
    negative: bool,
    pub exact: bool,
}

impl Search {
    pub fn cut(&mut self, m: u64, heads: u64, digests: &Option<Vec<Digest>>) -> Step {
        self.heads = heads;
        if let Some(d) = digests {
            self.digests = d.clone();
            Step::Diff(m)
        } else {
            Step::Dir
        }
    }

    fn listed(&self, i: usize) -> bool {
        self.diff.as_ref().is_none_or(|v| bit(v, i))
    }

    fn close_before(&mut self, end: usize) -> Result<()> {
        while self.group < end {
            if !self.digests.is_empty() && self.listed(self.group) {
                let g = self
                    .hash
                    .take()
                    .unwrap_or_else(|| Group::new(self.group as u8));
                require(g.finish() == self.digests[self.group])?;
            }
            self.group += 1;
        }
        Ok(())
    }

    fn directory(&mut self) -> Result<Step> {
        if self.targets == 0 {
            require(self.heads == 0 && self.offset == 0)?;
            self.close_before(ITEMS)?;
            self.digests = Vec::new();
            self.target = None;
            Ok(Step::Search)
        } else {
            require(self.heads >= self.targets)?;
            Ok(Step::Heads)
        }
    }

    fn ids(
        &mut self,
        total: u64,
        offset: u64,
        ids: &[OpId],
        scratch: &mut impl Scratch,
    ) -> Result<()> {
        if self.offset == 0 {
            self.total = total;
            self.last = None;
        }
        require(self.total == total && offset == self.offset)?;
        self.offset = add(offset, ids.len() as u64)?;
        require(self.offset <= total)?;
        for &id in ids {
            require(self.last.is_none_or(|last| last < id))?;
            scratch.insert(None, id)?;
            self.last = Some(id);
        }
        if self.offset == total {
            self.offset = 0;
        }
        Ok(())
    }

    pub fn next(
        &mut self,
        step: &Step,
        m: u64,
        body: &Body,
        scratch: &mut impl Scratch,
    ) -> Result<Step> {
        match (step, body) {
            (Step::Diff(_), Body::Diff { mask }) => {
                self.diff = Some(mask.clone());
                for (i, &digest) in self.digests.iter().enumerate() {
                    if !self.listed(i) {
                        self.heads = self
                            .heads
                            .checked_sub(scratch.inferred(i as u8, digest)?)
                            .ok_or(Abort::Protocol)?;
                    }
                }
                Ok(Step::Dir)
            }
            (Step::Dir, Body::Dir { targets, heads }) => {
                require(*heads == self.heads)?;
                self.targets = *targets;
                self.directory()
            }
            (
                Step::Heads,
                Body::Heads {
                    target,
                    total,
                    offset,
                    ids,
                },
            ) => {
                if self.offset == 0 {
                    require(
                        self.target.as_ref().is_none_or(|t| t.0 < target.0)
                            && *total <= self.heads - (self.targets - 1),
                    )?;
                    let i = target.0[1] as usize;
                    require(self.listed(i))?;
                    self.close_before(i)?;
                    if !self.digests.is_empty() {
                        self.hash
                            .get_or_insert_with(|| Group::new(i as u8))
                            .target(&target.0, *total);
                    }
                    self.target = Some(target.clone());
                } else {
                    require(self.target.as_ref() == Some(target))?;
                }
                self.ids(*total, *offset, ids, scratch)?;
                if let Some(g) = &mut self.hash {
                    g.heads(ids);
                }
                self.heads -= ids.len() as u64;
                if self.offset == 0 {
                    self.targets -= 1;
                }
                Ok(Step::Have(m, ids.len()))
            }
            (Step::Have(_, n), Body::Have { mask }) => {
                bits(mask, *n)?;
                let absent = (0..*n).filter(|&i| !bit(mask, i)).count() as u64;
                self.missing = add(self.missing, absent)?;
                self.negative |= absent != 0;
                if self.target.is_some() {
                    self.directory()
                } else {
                    if self.offset == 0 {
                        self.rounds = add(self.rounds, 1)?;
                    }
                    Ok(Step::Search)
                }
            }
            (
                Step::Search,
                Body::Probe {
                    round,
                    total,
                    offset,
                    ids,
                },
            ) => {
                require(*round == self.rounds)?;
                if self.offset == 0 {
                    require(self.negative)?;
                    self.negative = false;
                }
                self.ids(*total, *offset, ids, scratch)?;
                self.probes = add(self.probes, ids.len() as u64)?;
                Ok(Step::Have(m, ids.len()))
            }
            (Step::Search, Body::Boundary { rounds, probes }) => {
                require(self.offset == 0 && *rounds == self.rounds && *probes == self.probes)?;
                Ok(Step::Hint(m))
            }
            (Step::Hint(_), Body::Hint { summary }) => {
                self.exact = matches!(summary, Summary::Exact);
                require(self.missing != 0 || self.exact)?;
                Ok(Step::Plan)
            }
            _ => Err(Abort::Protocol),
        }
    }
}
