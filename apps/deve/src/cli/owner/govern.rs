//! `grant` and `revoke`: a write that the root key signs, in the order of every other write
//! (P7, "One write, from start to end"). The operations are built by the identity code, over
//! a session of its own with the store's host.

use super::{RootFile, check_terminal, grouped, root};
use crate::{
    cli::{
        Found,
        args::{CAPS, Granted, Sign},
        entry::{NO_AUTHOR, Notices, file, hex},
        error::Failure,
        output::{Answer, End, Object, Output, line},
        read::utc,
        write::{self, Own, concluded, confirmed, random},
    },
    drafts,
    entries::{self, EntryError},
    identity_ipc::{HostPlace, HostStore, author_rows},
    identity_store::{AuthorRow, Entry, Opener},
    journal::{Action, GRANT, REVOKE_DEVICE, Target, TargetKind, step::Stand},
    root_file,
    root_payload::RootPayload,
    root_signer::{RootSignError, RootSigner},
    session::{self, Link, Version, spelled, unexpected, within},
};
use deve_ledger::{
    op_id, parse_frame,
    store::{codec::RequestKey, identity::Cut},
};
use deve_local::state::StateRoot;
use deve_model::{
    ActorId, AuthorEntry, Grant, IntentId, OpId, ProposalScope, Revocation,
    wire::{Call, IdentityGrants, Reply},
};
use deve_protocol::client::Response;
use std::{
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::Instant;

/// The method of the entry that revokes one grant.
const REVOKE_GRANT: &str = "revoke grant";

/// One of these commands on its way.
pub struct Govern<'a, 'o> {
    pub found: &'a Found,
    pub link: &'a mut Link,
    pub output: &'a mut Output<'o>,
    pub root: &'a StateRoot,
    pub own: Own<'a>,
    /// `--at`.
    pub at: Version,
}

/// Sign what the line says, and have the host settle it.
pub async fn govern(
    found: &Found,
    link: &mut Link,
    output: &mut Output<'_>,
    key: RootFile,
    (sign, at, new_action): (Sign, Version, bool),
) -> Answer {
    // 1. What can be known without a host.
    if key.passphrase.is_none() {
        check_terminal("the passphrase of the root file is needed")?;
    }
    let asks = matches!(sign, Sign::Grant(_)) && !output.is_json();
    if asks && check_terminal("").is_err() {
        return Err(unconfirmed().into());
    }
    root_file::check_outside(&key.path, &[found.place.real(), &found.root])?;

    // 2. The host. The open requests are told of also where there is none.
    output.notices(Notices::named(write::open(found)?));
    link.client().await?;
    output.reached(found.place.repo, found.place.instance.clone());

    // 3. The earlier requests of the same action. A recorded cut is locked before them, and
    // to the end.
    let root = StateRoot::open(&found.root)?;
    let own = Own::new(&root, found, action(found, &sign), new_action)?;
    let mut command = Govern {
        found,
        link,
        output,
        root: &root,
        own,
        at,
    };
    let mut run = None;
    if let Sign::RevokeDevice {
        device,
        reason,
        batch: true,
    } = sign
    {
        let (repo, instance) = (found.place.repo, &found.place.instance.0);
        let journal = &command.own.journal;
        run = journal.resume_cut(repo, instance, device, reason)?;
        if run.is_some() {
            command.own.stand = Stand::Resumed;
        }
    }
    command.look(&sign).await?;

    // 4. The user's yes to what is about to be signed.
    let grant = match &sign {
        Sign::Grant(granted) => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            Some(grant_of(granted, now.ok().map(|now| now.as_secs()))?)
        }
        _ => None,
    };
    let mut warned = false;
    if let (Some(grant), true) = (&grant, asks) {
        warned = command.takes_default_author(grant).await?;
        confirm(grant, warned, found.until).await?;
    }

    // 5. The root key. No lock of an entry is held meanwhile, so another command can have
    // made one of the same action.
    let payload = root::unlocked(found, &key, found.until.map(|until| until.into_std()))?;
    let mut takes = false;
    loop {
        command.look(&sign).await?;
        let Some(grant) = &grant else { break };
        // What another command granted or revoked meanwhile can change it. This is the last
        // thing before the signature.
        takes = command.takes_default_author(grant).await?;
        if !takes || !asks || warned {
            break;
        }
        warned = true;
        confirm(grant, takes, found.until).await?;
    }

    // 6 to 9. What is signed, its entry, its receipt, and the end of the entry.
    match sign {
        Sign::Grant(_) => {
            let grant = grant.expect("just made");
            // Only what is so is said (D147).
            let more = Object::new().put("takes_default_author", &takes.then_some(true));
            let signed = command.one(payload, more, |store, signer, key, cut, intent| {
                entries::grant(store, signer, key, cut, intent, grant)
            });
            signed.await
        }
        Sign::RevokeGrant { grant, reason } => {
            let revocation = Revocation { grant, reason };
            let more = Object::new();
            let signed = command.one(payload, more, |store, signer, key, cut, intent| {
                entries::revoke_grant(store, signer, key, cut, intent, revocation)
            });
            signed.await
        }
        Sign::RevokeDevice {
            device,
            reason,
            batch: false,
        } => command.revoke_device(payload, device, reason).await,
        Sign::RevokeDevice { device, reason, .. } => {
            command
                .revoke_in_batches(payload, device, reason, run)
                .await
        }
    }
}

fn unconfirmed() -> Failure {
    Failure::needs_confirmation(
        "a grant needs a typed yes on a terminal, or --json, where the whole key in the line is the statement: nothing was sent",
    )
}

/// The user action of these arguments.
fn action(found: &Found, sign: &Sign) -> Action {
    let (method, kind, id) = match sign {
        Sign::Grant(granted) => (GRANT, TargetKind::Grantee, granted.device.0),
        Sign::RevokeGrant { grant, .. } => (REVOKE_GRANT, TargetKind::Grant, grant.0),
        Sign::RevokeDevice { device, .. } => (REVOKE_DEVICE, TargetKind::Device, device.0),
    };
    Action {
        repo: found.place.repo,
        instance: found.place.instance.0.clone(),
        method: method.to_owned(),
        target: Some(Target {
            kind,
            id: id.to_vec(),
        }),
        input: None,
    }
}

/// When a lease ends that begins now: a grant names the moment, in seconds since 1970 (D46).
/// 0 is for good.
fn end_of_lease(seconds: u64, now: Option<u64>) -> Result<u64, Failure> {
    if seconds == 0 {
        return Ok(0);
    }
    let now = now.ok_or_else(Failure::no_clock)?;
    now.checked_add(seconds)
        .ok_or_else(|| Failure::usage("--lease ends after the last moment that a grant can name"))
}

/// The payload to sign. Its authors stand in the order of their IDs, and new ones are drawn.
fn grant_of(granted: &Granted, now: Option<u64>) -> Result<Grant, Failure> {
    let lease_term = end_of_lease(granted.lease, now)?;
    let mut authors: Vec<AuthorEntry> = Vec::with_capacity(granted.authors.len());
    for named in &granted.authors {
        let actor = match named.actor {
            Some(actor) => actor,
            // 256 random bits are nobody's yet, the root's own included.
            None => ActorId(random()?),
        };
        let label = named.label.as_ref().unwrap_or(&granted.label);
        authors.push(AuthorEntry {
            actor,
            kind: named.kind,
            label: label.clone(),
        });
    }
    authors.sort_by_key(|author| author.actor);
    Ok(Grant {
        grantee: granted.device,
        authors,
        main: granted.main,
        proposals: granted.proposals.clone(),
        caps: granted.caps,
        lease_term,
        enrolment: None,
        label: granted.label.clone(),
    })
}

/// What the user says yes to: every field of the grant.
fn statement(grant: &Grant) -> Vec<String> {
    let mut lines = vec![
        format!("Let the device \"{}\" write, whose key is", grant.label),
        format!("  {}", grouped(&hex(&grant.grantee.0))),
        "It must be the key that the device shows, digit by digit. It writes for".to_owned(),
    ];
    lines.extend(grant.authors.iter().map(|author| {
        format!(
            "  {} {} \"{}\"",
            spelled(&author.actor),
            spelled(&author.kind),
            author.label
        )
    }));
    let caps = CAPS.iter().filter(|(_, bit)| grant.caps.contains(*bit));
    let caps: Vec<_> = caps.map(|(name, _)| *name).collect();
    lines.push(format!("It may do: {}", caps.join(", ")));
    let mut branches: Vec<String> = Vec::new();
    branches.extend(grant.main.then(|| "the main branch".to_owned()));
    match &grant.proposals {
        ProposalScope::None => {}
        ProposalScope::Any => branches.push("every proposal branch".to_owned()),
        ProposalScope::List(list) => {
            branches.extend(
                list.iter()
                    .map(|branch| format!("proposal {}", spelled(branch))),
            );
        }
    }
    lines.push(format!("On: {}", branches.join(", ")));
    lines.push(match grant.lease_term {
        0 => "For good, until it is revoked".to_owned(),
        end => {
            // Not every second has a number in milliseconds.
            let end = match end.checked_mul(1000) {
                Some(ms) => utc(ms),
                None => format!("second {end} since 1970"),
            };
            format!("Until {end} by the clock of the host, or until it is revoked")
        }
    });
    lines
}

/// Ask for the user's yes. `takes` is [`Govern::takes_default_author`] (D145).
async fn confirm(grant: &Grant, takes: bool, until: Option<Instant>) -> Result<(), End> {
    let mut lines = statement(grant);
    if takes {
        lines.push(NO_AUTHOR.to_owned());
    }
    match confirmed(lines, until).await? {
        Some(true) => Ok(()),
        _ => Err(unconfirmed().into()),
    }
}

impl Govern<'_, '_> {
    /// Look at the journal. It ends a run that found the result of an earlier one. If that one
    /// revoked a device at once, what the device has left is looked for all the same.
    async fn look(&mut self, sign: &Sign) -> Result<(), End> {
        let looked = self.own.look(self.link, self.output).await;
        match (looked, sign) {
            (
                Err(End::Failed(failure)),
                // `--batch` too: without a cut it finds what a run without it left.
                &Sign::RevokeDevice { device, .. },
            ) if failure.is_recovered() => Err(self.recovered(device, failure)),
            (looked, _) => looked,
        }
    }

    /// Whether the device has a default author now, and none after this grant.
    async fn takes_default_author(&mut self, grant: &Grant) -> Result<bool, End> {
        let (until, repo) = (self.found.until, self.found.place.repo);
        let client = self.link.client().await?;
        let rows = within(until, author_rows(client, grant.grantee)).await?;
        let mut rows = rows.map_err(|error| Failure::seam(error, self.found.place.real(), repo))?;
        // It has no ID yet, and nothing revokes what has none.
        let id = OpId([0; 32]);
        let authors = grant.authors.iter();
        let authors = authors.map(|author| (author.actor, author.kind)).collect();
        rows.push(AuthorRow::Grant { id, authors });
        let now = rows.standing(id).expect("just added");
        Ok(now.takes_default_author)
    }

    /// The version of `--at`, by its heads.
    pub async fn cut(&mut self) -> Result<Cut, End> {
        let until = self.found.until;
        let client = self.link.client().await?;
        let heads = match &self.at {
            Version::Tip => return Ok(Cut::Tip),
            Version::Heads(heads) => heads.clone(),
            named @ (Version::Anchor(_) | Version::Ref(_)) => {
                let read = async {
                    let call = Call::IdentityGrants(IdentityGrants {
                        at: session::at(client, named).await?,
                        grantee: None,
                        page: None,
                    });
                    let version = match client.call(&call).await? {
                        Response::Result(Reply::IdentityGrants(answer)) => answer.version,
                        other => return Err(unexpected(other)),
                    };
                    session::heads(client, &version).await
                };
                within(until, read).await??
            }
        };
        Ok(Cut::Frontier(heads))
    }

    /// A session of its own, bound to the device's key. It lasts for one step only, so what
    /// becomes of the host between two steps does not matter.
    pub fn store(&self) -> Result<HostStore, Failure> {
        let place = &self.found.place;
        open(self.found).map_err(|error| Failure::seam(error, place.real(), place.repo))
    }

    /// Why nothing was signed. What did not fit one operation is in a draft by then.
    pub fn unsigned(&mut self, error: EntryError) -> End {
        let error = match error {
            EntryError::BaseNotRepresentable(draft) => match self.kept(*draft) {
                Ok(refused) => refused,
                Err(error) => return error,
            },
            error => {
                let (place, at_tip) = (&self.found.place, self.at == Version::Tip);
                Failure::unsigned(error, place.real(), place.repo, at_tip)
            }
        };
        error.into()
    }

    /// Keep what does not fit one operation, and say so.
    pub fn kept(&mut self, draft: entries::Draft) -> Result<Failure, End> {
        let refused = RootSignError::BaseNotRepresentable(Box::new(draft.detail.clone()));
        self.found.in_time()?;
        let path = drafts::unsigned(self.root, self.found.place.repo, draft)?;
        let path = file(&path);
        self.output
            .table(Object::new().put("draft", path.as_str()).value());
        self.output
            .people(|out| writeln!(out, "draft {}", line(&path)))?;
        Ok(refused.into())
    }

    /// Sign one operation, and have it settled. `more` is what the result says beside it.
    async fn one(
        &mut self,
        payload: RootPayload,
        more: Object,
        build: impl FnOnce(
            &HostStore,
            &RootSigner<'_>,
            RequestKey,
            &Cut,
            IntentId,
        ) -> Result<Entry, EntryError>,
    ) -> Answer {
        let cut = self.cut().await?;
        let store = self.store()?;
        let key = RequestKey {
            creating_key: store.key(),
            request_id: random()?,
        };
        let signer = RootSigner::new(&payload);
        let built = build(&store, &signer, key, &cut, IntentId(random()?));
        // Neither is needed while the host settles it.
        drop((store, payload));
        let entry = built.map_err(|error| self.unsigned(error))?;
        let op = op_of(entry.frames().last().expect("it has one"));
        let request = entry.encode();
        let settled = self.own.commit(self.link, self.output, key, request, None);
        let rejected = settled.await?;
        concluded(self.output, rejected)?;
        self.output
            .people(|out| writeln!(out, "op {}", spelled(&op)))?;
        Ok(Some(Box::new(more.put("op", &op).value())))
    }
}

/// The store through its host, under the device's key.
pub fn open(found: &Found) -> Result<HostStore, crate::identity_store::SeamError> {
    let place = HostPlace {
        exe: found.place.exe.clone(),
        device_dir: found.place.device_dir.clone(),
        runtime_dir: found.place.runtime_dir.clone(),
        until: found.until,
    };
    place.open(&found.place.store, found.place.repo)
}

/// The ID of an operation in a frame of this program's own making.
fn op_of(frame: &[u8]) -> OpId {
    op_id(parse_frame(frame).expect("just signed").body)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D46: a lease is told as a duration, and signed as the moment at which it ends.
    #[test]
    fn a_lease_ends_at_a_moment() {
        let ends = |seconds, now| end_of_lease(seconds, now).map_err(|failure| failure.code);
        let code = |code: &str| Err(code.to_owned());
        assert_eq!(ends(60, Some(1_800_000_000)), Ok(1_800_000_060));
        assert_eq!(ends(u64::MAX - 7, Some(7)), Ok(u64::MAX));
        assert_eq!(ends(u64::MAX - 7, Some(8)), code("Usage"));
        assert_eq!(ends(1, None), code("ClockUnavailable"));
        // One that is for good asks no clock.
        assert_eq!(ends(0, None), Ok(0));
    }

    /// Nobody says yes to another moment than the one that is signed.
    #[test]
    fn a_lease_is_shown_as_it_is_signed() {
        let shown = |lease_term| {
            let lines = statement(&Grant {
                grantee: deve_model::SignerKey([1; 32]),
                authors: Vec::new(),
                main: true,
                proposals: ProposalScope::None,
                caps: deve_model::Caps(1),
                lease_term,
                enrolment: None,
                label: "x".to_owned(),
            });
            lines.last().unwrap().clone()
        };
        let last = u64::MAX / 1000;
        assert!(shown(1_800_000_060).starts_with("Until 2027-01-15T08:01:00.000Z by"));
        assert_ne!(shown(last), shown(last - 1));
        for end in [last + 1, 20_000_000_000_000_000, u64::MAX] {
            assert!(shown(end).starts_with(&format!("Until second {end} since 1970 by")));
        }
    }
}
