use super::super::rights::{MAX_ROOTS, RESERVE};
use super::*;
use deve_ledger::{
    Response,
    store::{DeliverySliceLimits, PeerFrame, Pending, StoreError},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

fn digest(ids: &BTreeSet<OpId>) -> [u8; 32] {
    let mut h = Sha256::new();
    for id in ids {
        h.update(id.0)
    }
    h.finalize().into()
}
fn selected(mask: &Bytes, i: usize) -> bool {
    mask.0[i / 8] & (1 << (i % 8)) != 0
}
fn pages(slots: &[Slot]) -> impl Iterator<Item = &[Slot]> {
    let mut rest = slots;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut size = 0;
        let n = rest
            .iter()
            .take(ITEMS)
            .take_while(|s| {
                size += s.length as u64;
                size <= RESERVE
            })
            .count();
        let (page, next) = rest.split_at(n.max(1));
        rest = next;
        Some(page)
    })
}

#[test]
fn batch_edges() {
    let mut slots = vec![
        Slot {
            id: OpId([1; 32]),
            length: 128,
            received: None
        };
        257
    ];
    let lengths = |s: &[Slot]| pages(s).map(<[Slot]>::len).collect::<Vec<_>>();
    assert_eq!(lengths(&slots), [256, 1]);
    slots.truncate(5);
    for s in &mut slots {
        s.length = 1 << 20
    }
    assert_eq!(lengths(&slots), [4, 1]);
    slots[0].length += 1;
    assert_eq!(lengths(&slots), [3, 2]);
}

impl<S: AsyncRead + AsyncWrite + Unpin> Proof<'_, S> {
    pub(super) fn verify(&self, wire: &[u8]) -> Result<(OpId, Kind)> {
        let (d, sig) = deve_ledger::decode_frame(wire).map_err(|_| Abort::Copy)?;
        let root = self.auth.root;
        if d.op.signer != root {
            return Err(Abort::Copy);
        }
        deve_ledger::check_binding(&d.op, &self.auth.reader.repo(), &root)
            .map_err(|_| Abort::Copy)?;
        deve_ledger::verify_op(&wire[4..wire.len() - 64], &root, sig).map_err(|_| Abort::Copy)?;
        Ok((d.id, Kind::of(&d.op.payload).ok_or(Abort::Copy)?))
    }
    pub(super) fn copy(&self, s: &Slot, out: &mut Vec<u8>) -> Result<()> {
        self.auth
            .reader
            .at_cut(|cut| cut.original(s.id, |b| out.extend_from_slice(b)))
            .map_err(|e| self.failed(e))?
            .ok_or(Abort::Reset)
    }
    pub(super) async fn offer(&mut self) -> Result<()> {
        let peer = self.peer.ok_or(Abort::Protocol)?;
        let mut revisions = self.auth.changes();
        let (mut disclosure, trust, slots, revocations) = self.auth.inspect(|r, t| {
            revisions.borrow_and_update();
            let disclosure = r.disclosure(peer, &self.shown);
            let trust = disclosure(t);
            let slots = r.offer(peer, trust);
            let revocations = slots
                .iter()
                .take_while(|s| matches!(r.records[&s.id].kind, Kind::Revoke(_)))
                .count() as u64;
            (disclosure, trust, slots, revocations)
        });
        if trust == Trust::Stranger {
            return Err(Abort::Authority);
        }
        let mut allowed = |p: &Self, r: &Rights, t| {
            if revisions.has_changed().unwrap_or(true) {
                revisions.borrow_and_update();
                if !r.has_offer(&slots) {
                    return false;
                }
                disclosure = r.disclosure(peer, &p.shown);
            }
            disclosure(t) == trust
        };
        let hash = digest(&slots.iter().map(|s| s.id).collect());
        self.write(
            Msg::RootDigest {
                digest: hash,
                count: slots.len() as u64,
                revocations,
            },
            &mut allowed,
        )
        .await?;
        for page in pages(&slots) {
            self.write(
                Msg::RootIds {
                    slots: page.to_vec(),
                },
                &mut allowed,
            )
            .await?;
            let Msg::RootWant { mask } = self.read().await? else {
                return Err(Abort::Protocol);
            };
            if mask.0.len() != page.len().div_ceil(8)
                || (page.len()..mask.0.len() * 8).any(|i| selected(&mask, i))
            {
                return Err(Abort::Protocol);
            }
            for (i, s) in page.iter().enumerate() {
                if !selected(&mask, i) {
                    continue;
                }
                for offset in (0..s.length as usize).step_by(PART) {
                    let end = (offset + PART).min(s.length as usize);
                    let bytes = self
                        .auth
                        .reader
                        .at_cut(|cut| {
                            cut.original(s.id, |raw| {
                                Bytes(raw.get(offset..end).unwrap_or_default().to_vec())
                            })
                        })
                        .map_err(|e| self.failed(e))?
                        .ok_or(Abort::Reset)?;
                    if bytes.0.is_empty() {
                        return Err(Abort::Reset);
                    }
                    self.write(Msg::RootPart { bytes }, &mut allowed).await?;
                }
            }
        }
        Ok(())
    }
    pub(super) async fn receive(&mut self, msg: Msg) -> Result<()> {
        let Msg::RootDigest {
            digest: hash,
            count,
            revocations,
        } = msg
        else {
            return Err(Abort::Protocol);
        };
        if count > MAX_ROOTS as u64 || revocations > count {
            return Err(Abort::Limit);
        }
        let mut ids = BTreeSet::new();
        let mut previous = None;
        // One large receive turn for this direction of the exchange.
        // Each writer keeps a reference even if the socket times out.
        let mut held = None;
        for _ in 0..count {
            if ids.len() as u64 == count {
                break;
            }
            let Msg::RootIds { slots } = self.read().await? else {
                return Err(Abort::Protocol);
            };
            if ids.len() + slots.len() > count as usize {
                return Err(Abort::Protocol);
            }
            let mut mask = Bytes(vec![0; slots.len().div_ceil(8)]);
            let mut wants = Vec::new();
            let mut size = 0;
            let mut offered = 0;
            for (i, s) in slots.into_iter().enumerate() {
                let rev = (ids.len() as u64) < revocations;
                let order = (!rev, s.id);
                if !ids.insert(s.id) || previous.is_some_and(|x| x >= order) {
                    return Err(Abort::Protocol);
                }
                previous = Some(order);
                offered += s.length as u64;
                if !(70..=1048644).contains(&s.length) || offered > RESERVE {
                    return Err(Abort::Limit);
                }
                if let Some(known) = self.auth.inspect(|r, _| r.is_revocation(s.id)) {
                    if known != rev {
                        return Err(Abort::Copy);
                    }
                } else {
                    mask.0[i / 8] |= 1 << (i % 8);
                    size += s.length as u64;
                    wants.push((rev, s))
                }
            }
            if ids.len() == count as usize && digest(&ids) != hash {
                return Err(Abort::Protocol);
            }
            let ticket = if let Some(ticket) = &held {
                Arc::clone(ticket)
            } else {
                let t = Arc::new(self.place.ticket(size, true).ok_or(Abort::Busy)?);
                t.ready().await;
                if size > PART as u64 {
                    held = Some(t.clone());
                }
                t
            };
            self.write(Msg::RootWant { mask }, |p, r, t| {
                p.class(r, t) != Trust::Stranger
            })
            .await?;
            if wants.is_empty() {
                continue;
            }
            let mut data = Vec::with_capacity(wants.len());
            for (rev, s) in wants {
                let len = s.length as usize;
                let mut wire = Vec::with_capacity(len);
                for _ in 0..len.div_ceil(PART) {
                    let Msg::RootPart { bytes } = self.read().await? else {
                        return Err(Abort::Protocol);
                    };
                    if bytes.0.len() != PART.min(len - wire.len()) {
                        return Err(Abort::Protocol);
                    }
                    wire.extend(bytes.0);
                }
                let (id, k) = self.verify(&wire)?;
                if id != s.id || rev != matches!(k, Kind::Revoke(_)) {
                    return Err(Abort::Copy);
                }
                data.push((s, wire))
            }
            let auth = self.auth.clone();
            let deadline = self.deadline;
            let runtime = tokio::runtime::Handle::current();
            let peer = self.peer.ok_or(Abort::Protocol)?;
            let shown = self.shown.clone();
            self.queue
                .visit(&self.place.attempt, false, move |engine| {
                    let _ticket = ticket;
                    let expired = {
                        let _clock = runtime.enter();
                        Instant::now() >= deadline
                    };
                    if expired {
                        return Ok(Err(Abort::Timeout));
                    }
                    if auth.inspect(|r, t| r.trust(peer, &shown, t) == Trust::Stranger) {
                        return Ok(Err(Abort::Authority));
                    }
                    store(&auth, engine, &data)
                })
                .await
                .map_err(|_| Abort::Reset)??;
        }
        if count == 0 && hash != digest(&ids) {
            return Err(Abort::Protocol);
        }
        Ok(())
    }
}

// Validate every original before dispatch. Reserve for every new frame
// staying parked. Disable the soft slice clock for this one bounded batch.
fn store(
    auth: &Authority,
    engine: &mut deve_core::Engine,
    data: &[(Slot, Vec<u8>)],
) -> std::result::Result<Result<()>, StoreError> {
    let mut input = Vec::with_capacity(data.len());
    auth.reader.at_cut(|cut| {
        for (s, wire) in data {
            if cut.record_state(s.id)?.is_none() {
                input.push(PeerFrame {
                    wire,
                    received: s.received,
                })
            }
        }
        Ok(())
    })?;
    if input.is_empty() {
        return Ok(Ok(()));
    }
    if !auth.room(input.iter().map(|f| f.wire.len() as u64).sum()) {
        return Ok(Err(Abort::Limit));
    }
    let limits = DeliverySliceLimits {
        time: Duration::MAX,
        ..Default::default()
    };
    let slice = engine.deliver_peer_slice(
        &input,
        Pending {
            rows: u64::MAX,
            bytes: u64::MAX,
        },
        limits,
    )?;
    if slice.consumed != input.len()
        || slice
            .slots
            .iter()
            .any(|x| !matches!(x, Some(Response::New(_) | Response::Duplicate(_))))
    {
        return Ok(Err(Abort::Copy));
    }
    Ok(Ok(()))
}
