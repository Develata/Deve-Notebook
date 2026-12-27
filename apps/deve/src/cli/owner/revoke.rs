//! `revoke device`: every grant of a device at one cut, in one request or in batches (S2
//! §6.2).

use super::{
    govern::{Govern, open},
    left::{Device, Left, Unchecked, left},
};
use crate::{
    cli::{
        error::Failure,
        output::{Answer, End, Json, Object, Outcome, line},
        write::{Own, random},
    },
    entries::{
        self, DeviceRevocation, EntryError, REQUEST_LIMIT,
        batch::{self, ActionRecord, BatchRecord, Invocation, Preparation, Progress},
    },
    identity_ipc::HostError,
    identity_store::{CutError, IdentityStore, SeamError},
    journal::{
        EntryId, Head,
        cut::{Batch, Cut as Record, CutRun},
        step::Role,
    },
    root_payload::RootPayload,
    root_signer::RootSigner,
    session::{Refusal, spelled},
};
use deve_ledger::store::{Receipt, ReceiptState, RequestStatus, codec::RequestKey, identity::Cut};
use deve_model::{Frontier, IntentId, OpId, RevocationReason, SignerKey, json::Encode};
use deve_protocol::client::ends;
use std::{io::Write, time::Instant};

/// How often the final check starts again after a lost connection.
const RESTARTS: u32 = 3;

/// The part of a revocation that is one request.
struct Part {
    grants: Vec<OpId>,
    state: &'static str,
}

const COMMITTED: &str = "committed";
/// It was recorded, and its request is not over: the next run goes on with it.
const PENDING: &str = "pending";
const UNSENT: &str = "unsent";

/// What became of a device's grants.
struct Revoked {
    /// The governance heads at which they were read.
    cut: Frontier,
    /// Those that were live there, in ID order.
    grants: Vec<OpId>,
    parts: Vec<Part>,
    /// Those that stay as they were after a rejection, in ID order.
    spared: Vec<OpId>,
    /// The host rejected a part, and this command said so.
    rejected: Option<Failure>,
}

impl Revoked {
    fn new(cut: Frontier, grants: Vec<OpId>, parts: Vec<Part>) -> Self {
        Self {
            cut,
            grants,
            parts,
            spared: Vec::new(),
            rejected: None,
        }
    }

    fn table(&self) -> Object {
        let part = |part: &Part| {
            let object = Object::new().put("grants", &part.grants);
            object.put("state", part.state).value()
        };
        Object::new()
            .put("cut", &self.cut)
            .put("batches", &self.parts.iter().map(part).collect::<Vec<_>>())
    }

    /// The part that a request is about to revoke.
    fn is_now(&mut self, state: &'static str) {
        if let Some(last) = self.parts.last_mut() {
            last.state = state;
        }
    }

    /// A part was rejected, and nothing more is sent. Only what is done is still true.
    fn ends_with(&mut self, rejected: Failure) {
        let rest = self.parts.extract_if(.., |part| part.state != COMMITTED);
        self.spared = rest.flat_map(|part| part.grants).collect();
        self.spared.sort_unstable();
        self.rejected = Some(rejected);
    }

    /// `again` of those that were not spared are live again.
    fn line(&self, again: usize) -> String {
        let spared = |grant: &&OpId| self.spared.binary_search(grant).is_ok();
        match self.grants.len() {
            0 => "the device had no grant to revoke".to_owned(),
            all => format!(
                "{} of {all} grants of the device are revoked",
                all - self.grants.iter().filter(spared).count() - again
            ),
        }
    }
}

impl Left {
    fn lines(&self) -> Vec<String> {
        let grants = self.outside.iter().map(|grant| {
            format!(
                "warning: the device still has the grant {0}, which this revocation did not cover: `deve revoke grant {0}` revokes it",
                spelled(grant)
            )
        });
        let again = self.live_again.iter().map(|grant| {
            format!(
                "warning: the grant {} is live again: the store went back to before its revocation",
                spelled(grant)
            )
        });
        let entries = self.journal.iter().map(|id| {
            format!(
                "warning: a grant to the device is not settled, and can still give it rights: `deve request resend {id}`, then revoke the device again"
            )
        });
        again.chain(grants).chain(entries).collect()
    }
}

impl Govern<'_, '_> {
    /// Every grant in one request, or nothing.
    pub async fn revoke_device(
        &mut self,
        payload: RootPayload,
        device: SignerKey,
        reason: RevocationReason,
    ) -> Answer {
        let action = DeviceRevocation {
            cut: self.cut().await?,
            intent: IntentId(random()?),
            device,
            reason,
        };
        let limit = self.limit().await?;
        let store = self.store()?;
        let key = RequestKey {
            creating_key: store.key(),
            request_id: random()?,
        };
        let plan = entries::atomic(&store, &RootSigner::new(&payload), key, &action, limit);
        // Neither is needed while the host settles it.
        drop((store, payload));
        let plan = plan.map_err(|error| self.unsigned(error))?;
        let mut revoked = Revoked::new(plan.heads, plan.grants, Vec::new());
        if let Some(entry) = plan.entry {
            revoked.parts.push(Part {
                grants: revoked.grants.clone(),
                state: PENDING,
            });
            self.output.table(revoked.table().value());
            let request = entry.encode();
            drop(entry);
            let settled = self.own.commit(self.link, self.output, key, request, None);
            match settled.await? {
                None => revoked.is_now(COMMITTED),
                Some(rejected) => revoked.ends_with(rejected),
            }
        }
        self.finished(device, revoked)
    }

    /// The same in as many requests as it takes, at the cut of the first run. `run` is an
    /// action that an earlier one left, whose lock is held since before the journal was
    /// looked at.
    pub async fn revoke_in_batches(
        &mut self,
        payload: RootPayload,
        device: SignerKey,
        reason: RevocationReason,
        mut run: Option<CutRun>,
    ) -> Answer {
        let signer = RootSigner::new(&payload);
        let limit = self.limit().await?;
        let revoked = loop {
            let run = match run.take() {
                Some(run) => {
                    self.output.people(|out| {
                        writeln!(out, "an earlier run began this revocation: it goes on where that one took its cut")
                    })?;
                    run
                }
                None => match self.begin(&signer, limit, device, reason).await? {
                    Ok(run) => run,
                    Err(nothing) => break nothing,
                },
            };
            if let Some(revoked) = self.go_on(run, &signer, limit).await? {
                break revoked;
            }
        };
        drop(payload);
        self.finished(device, revoked)
    }

    /// The most bytes of one signed entry.
    async fn limit(&mut self) -> Result<u64, End> {
        let limits = self.link.client().await?.limits();
        let bytes = limits.expect("known since hello").request_bytes;
        Ok(u64::from(bytes).min(REQUEST_LIMIT))
    }

    /// Take a new cut, and record it. `Err`: there is nothing to revoke, so there is no
    /// action. Nor is there one at a cut where no revocation can be sent: with enough heads
    /// the next run could not even ask the host for it.
    async fn begin(
        &mut self,
        signer: &RootSigner<'_>,
        limit: u64,
        device: SignerKey,
        reason: RevocationReason,
    ) -> Result<Result<CutRun, Revoked>, End> {
        let action = DeviceRevocation {
            cut: self.cut().await?,
            intent: IntentId(random()?),
            device,
            reason,
        };
        let intent = action.intent;
        let (store, instance) = (self.store()?, self.found.place.real());
        let creating_key = store.key();
        let begun = batch::begin(&store, instance, creating_key, action);
        let begun = begun.and_then(|record| record.can_begin(signer, limit).map(|()| record));
        let ActionRecord { heads, grants, .. } = begun.map_err(|error| self.unsigned(error))?;
        if grants.is_empty() {
            return Ok(Err(Revoked::new(heads, grants, Vec::new())));
        }
        let record = Record {
            repo: self.found.place.repo,
            instance: self.found.place.instance.0.clone(),
            device,
            creating_key,
            heads,
            intent,
            reason,
        };
        Ok(Ok(self.own.journal.begin_cut(record, self.until())?))
    }

    /// When nothing more may be published.
    fn until(&self) -> Option<Instant> {
        self.found.until.map(|until| until.into_std())
    }

    /// Bring a recorded action to its end. `None`: it was over already, by a rejection that
    /// an earlier run gave, and nothing is said of it.
    async fn go_on(
        &mut self,
        mut run: CutRun,
        signer: &RootSigner<'_>,
        limit: u64,
    ) -> Result<Option<Revoked>, End> {
        let cut = run.cut().clone();
        let instance = self.found.place.real().to_owned();
        let invocation = Invocation {
            instance: &instance,
            creating_key: cut.creating_key,
            device: cut.device,
            reason: cut.reason,
        };
        let store = self.store()?;
        if store.key() != cut.creating_key {
            let why = "this revocation was begun under another device key, which is not here";
            return Err(Failure::stuck("JournalKeyUnavailable", why, &run.path()).into());
        }
        let action = DeviceRevocation {
            cut: Cut::Frontier(cut.heads.clone()),
            intent: cut.intent,
            device: cut.device,
            reason: cut.reason,
        };
        let fresh = batch::begin(&store, &instance, cut.creating_key, action);
        drop(store);
        let mut record = fresh.map_err(|error| self.unread(error, &run))?;
        record.batches = run.batches().iter().map(recorded).collect();
        let mut revoked = Revoked::new(cut.heads.clone(), record.grants.clone(), begun(&record));
        self.output.table(revoked.table().value());
        loop {
            // What was sent already has its own entry. Its result comes first, whatever it
            // is, also if the host refused it when this very run looked at the journal, and
            // nothing is signed for it again.
            if let Some((index, id)) = self.sent(&record, &run)? {
                for before in &mut revoked.parts[..index] {
                    before.state = COMMITTED;
                }
                self.output.table(revoked.table().value());
                if let Some(rejected) = self.own.again(self.link, self.output, id).await? {
                    return self.over(run, revoked, rejected).map(Some);
                }
                self.is_over(&mut revoked, index, id);
                continue;
            }
            let store = self.store()?;
            let progress =
                batch::prepare_with_limit(&store, signer, &invocation, &mut record, limit);
            drop(store);
            let progress = match progress {
                Ok(progress) => progress,
                // This action never sent anything. The host took more when its cut was made.
                Err(
                    error @ (EntryError::BaseNotRepresentable(_)
                    | EntryError::RevocationTooLarge { .. }),
                ) if run.batches().is_empty() => {
                    let refused = match error {
                        EntryError::BaseNotRepresentable(draft) => self.kept(*draft)?.into(),
                        error => self.unsigned(error),
                    };
                    run.end()?;
                    return Err(refused);
                }
                Err(error) => return Err(self.unread(error, &run)),
            };
            revoked.parts = parts(&record, &progress, run.batches().len());
            self.output.table(revoked.table().value());
            match progress.next {
                Preparation::Ready(prepared) => {
                    let entry = prepared.entry();
                    if let Some(next) = record.batches.get(run.batches().len()) {
                        run.record(kept(next), self.until())?;
                        revoked.parts[prepared.index].state = PENDING;
                        self.output.table(revoked.table().value());
                    }
                    let (key, request, index) = (entry.key(), entry.encode(), prepared.index);
                    // They are in the request, and in the journal's entry from here on.
                    record.batches[index].frames = None;
                    drop(prepared);
                    let settled = self.own.commit(self.link, self.output, key, request, None);
                    if let Some(rejected) = settled.await? {
                        return self.over(run, revoked, rejected).map(Some);
                    }
                    self.is_over(&mut revoked, index, EntryId(key));
                }
                Preparation::Waiting(_) => {
                    let why = "a batch waits for operations that this store does not have, and its request was given up, so nobody can send it again";
                    return Err(Failure::stuck("RequestWaiting", why, &run.path()).into());
                }
                Preparation::Rejected(receipt) => {
                    let ReceiptState::Rejected { code, .. } = receipt.state else {
                        unreachable!("a commit is no rejection")
                    };
                    if self.own.gave(EntryId(receipt.key)) {
                        return self.over(run, revoked, Failure::refused(&code)).map(Some);
                    }
                    run.end()?;
                    return Ok(None);
                }
                Preparation::Complete(_) => {
                    run.end()?;
                    return Ok(Some(revoked));
                }
            }
        }
    }

    /// The entry of the first batch that has one, if every batch before it has committed: a
    /// later one chains on it, so its entry has to wait.
    fn sent(
        &mut self,
        record: &ActionRecord,
        run: &CutRun,
    ) -> Result<Option<(usize, EntryId)>, End> {
        let id = |batch: &BatchRecord| {
            EntryId(RequestKey {
                creating_key: record.creating_key,
                request_id: batch.request_id,
            })
        };
        let ids: Vec<_> = record.batches.iter().map(id).collect();
        let Some(index) = self.own.first_of(&ids)? else {
            return Ok(None);
        };
        if index > 0 {
            let store = self.store()?;
            for (before, id) in record.batches[..index].iter().zip(&ids) {
                let status = store.status(id.0, before.digest);
                let committed = |receipt: &Receipt| receipt.state == ReceiptState::Committed;
                match status.map_err(|error| self.unread(error.into(), run))? {
                    RequestStatus::Receipt(receipt) if committed(&receipt) => {}
                    _ => return Ok(None),
                }
            }
        }
        Ok(Some((index, ids[index])))
    }

    /// A batch whose receipt was given says so at once, whatever comes next.
    fn is_over(&mut self, revoked: &mut Revoked, index: usize, id: EntryId) {
        // Otherwise another command finished it, and the host knows how.
        if self.own.gave(id) {
            revoked.parts[index].state = COMMITTED;
            self.output.table(revoked.table().value());
        }
    }

    /// The end of a run that found the result of an earlier one, which is no batch. The final
    /// check is made all the same. What that request covered is not known here, so each live
    /// grant is named.
    pub fn recovered(&mut self, device: SignerKey, recovered: Failure) -> End {
        let device = Device {
            key: device,
            covered: &[],
            spared: &[],
        };
        let left = match self.left(&device) {
            Ok(left) => left,
            Err(why) => return recovered.also(&why.unchecked().text).into(),
        };
        let table = Object::new()
            .put("outside", &left.outside)
            .put("journal", &left.journal);
        self.output.table(table.value());
        let lines = left.lines();
        let said = self.output.people(|out| {
            let mut lines = lines.iter();
            lines.try_for_each(|said| writeln!(out, "{}", line(said)))
        });
        said.map_or_else(|error| error, |()| recovered.into())
    }

    /// A rejected batch ends its action, once its result was given (D101).
    fn over(
        &mut self,
        run: CutRun,
        mut revoked: Revoked,
        rejected: Failure,
    ) -> Result<Revoked, End> {
        revoked.ends_with(rejected);
        self.output.table(revoked.table().value());
        run.end()?;
        Ok(revoked)
    }

    /// Why a recorded action cannot go on.
    fn unread(&mut self, error: EntryError, run: &CutRun) -> End {
        let stuck = match &error {
            EntryError::JournalCorrupt => Some((
                "JournalCorrupt",
                "the store's answer about a batch does not fit its record",
            )),
            EntryError::Read(CutError::UnknownBase(_)) => Some((
                "UnknownBase",
                "the store does not have every operation of the version at which this revocation began",
            )),
            _ => None,
        };
        match stuck {
            Some((code, why)) => Failure::stuck(code, why, &run.path()).into(),
            None => self.unsigned(error),
        }
    }

    /// The final check, and the end of the command.
    fn finished(&mut self, device: SignerKey, revoked: Revoked) -> Answer {
        let device = Device {
            key: device,
            covered: &revoked.grants,
            spared: &revoked.spared,
        };
        let left = self.left(&device);
        let again = left.as_ref().map_or(0, |left| left.live_again.len());
        let (table, mut lines) = (revoked.table(), vec![revoked.line(again)]);
        let table = match &left {
            Ok(left) => {
                lines.extend(left.lines());
                let table = table
                    .put("outside", &left.outside)
                    .put("journal", &left.journal);
                match again {
                    0 => table.value(),
                    _ => table.put("live_again", &left.live_again).value(),
                }
            }
            Err(_) => table.value(),
        };
        // It failed only if nobody says it: the revocation itself is settled.
        if left.is_ok() || revoked.rejected.is_some() {
            let outcome = match revoked.rejected.is_some() || again > 0 {
                true => Outcome::Refused,
                false => Outcome::Done,
            };
            self.output.concluded(outcome);
        }
        self.output.table(Json(table.to_json()));
        self.output.people(|out| {
            let mut lines = lines.iter();
            lines.try_for_each(|said| writeln!(out, "{}", line(said)))
        })?;
        match (revoked.rejected, left) {
            // A rejection has its receipt in the output already, and this has nothing yet.
            (_, Ok(_)) if again > 0 => Err(Failure::revocation_lost(again).into()),
            (None, Ok(_)) => Ok(Some(Box::new(table))),
            (None, Err(why)) => Err(why.unchecked().into()),
            (Some(rejected), Ok(_)) => Err(rejected.into()),
            (Some(rejected), Err(why)) => Err(rejected.also(&why.unchecked().text).into()),
        }
    }

    /// Look for what the device has left. After a lost connection all of it is done again:
    /// the journal can be another by then.
    fn left(&mut self, device: &Device<'_>) -> Result<Left, Failure> {
        let place = &self.found.place;
        let here = |head: &Head| self.found.has(Some(head));
        let Own {
            journal, action, ..
        } = &mut self.own;
        let grants = |head: &Head| action.role(head) == Some(Role::Revocation);
        let mut lost = String::new();
        for _ in 0..=RESTARTS {
            let looked = open(self.found)
                .map_err(|error| Unchecked::Store(error.into()))
                .and_then(|store| left(journal, grants, here, &store, store.key(), device));
            match looked {
                Ok(left) => return Ok(left),
                Err(Unchecked::State(error)) => return Err(error.into()),
                Err(Unchecked::Store(error)) if is_lost(&error) => lost = error.to_string(),
                Err(Unchecked::Store(error)) => {
                    return Err(Failure::unsigned(error, place.real(), place.repo, true));
                }
            }
        }
        Err(Failure::unanswered(&lost))
    }
}

/// Whether a new connection may give the answer.
fn is_lost(error: &EntryError) -> bool {
    let (EntryError::Store(SeamError::Host(error))
    | EntryError::Read(CutError::Seam(SeamError::Host(error)))) = error
    else {
        return false;
    };
    let ends = |refusal: &Refusal| ends(Ok((refusal.code, refusal.cause))).is_some();
    match error {
        HostError::Connection(_) => true,
        HostError::Refused(refusal) => ends(refusal),
        _ => false,
    }
}

/// What the journal keeps of a batch.
fn kept(batch: &BatchRecord) -> Batch {
    Batch {
        request_id: batch.request_id,
        digest: batch.digest,
        grants: batch.grants.clone(),
        start: batch.start,
        end: batch.end,
    }
}

/// The same read back. Its frames are signed again if they are needed.
fn recorded(batch: &Batch) -> BatchRecord {
    BatchRecord {
        request_id: batch.request_id,
        digest: batch.digest,
        grants: batch.grants.clone(),
        frames: None,
        start: batch.start,
        end: batch.end,
    }
}

/// How far a recorded action is known to be before the host was asked.
fn begun(record: &ActionRecord) -> Vec<Part> {
    let sent = record.batches.iter().map(|batch| Part {
        grants: batch.grants.clone(),
        state: PENDING,
    });
    let mut parts: Vec<_> = sent.collect();
    let is_sent = |grant: &OpId| parts.iter().any(|part| part.grants.contains(grant));
    let unsent = record.grants.iter().filter(|grant| !is_sent(grant));
    let unsent: Vec<_> = unsent.copied().collect();
    if !unsent.is_empty() {
        parts.push(Part {
            grants: unsent,
            state: UNSENT,
        });
    }
    parts
}

/// How far the action is. The first `sent` batches are in the journal.
fn parts(record: &ActionRecord, progress: &Progress, sent: usize) -> Vec<Part> {
    let planned = record.batches.iter().enumerate().map(|(n, batch)| Part {
        grants: batch.grants.clone(),
        state: match n {
            _ if progress.done.contains(&n) => COMMITTED,
            _ if n < sent => PENDING,
            _ => UNSENT,
        },
    });
    let unsent = progress.unsent.iter().map(|grants| Part {
        grants: grants.clone(),
        state: UNSENT,
    });
    planned.chain(unsent).collect()
}
