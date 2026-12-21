//! Steps 3 and 3a on arrival. Neither refusal consults the ledger.
use super::engine::Job;
use deve_model::{
    RepoId, SignerKey,
    request::{RequestForm, RequestV1, TAG_REQUEST_DIGEST},
    wire::{CommandCall, ComputedDigest, Digest, EntrySubmit, Error, HostRepo, RequestId},
};
use deve_protocol::server::Ticket;
use sha2::{Digest as _, Sha256};

pub(super) enum Kind {
    Command,
    Entry,
}

struct Encoded {
    repo: RepoId,
    kind: Kind,
    bytes: Vec<u8>,
}

pub(super) fn entry(conn: u64, ticket: Ticket, pin: RepoId, e: EntrySubmit) -> Job {
    // Decode requires at least one frame, and the message bounds both count and lengths below u32::MAX.
    let bytes = RequestV1::encode_signed_entry(e.repo, e.frames.iter())
        .expect("nonempty, message-bounded Frames");
    prepare(
        conn,
        ticket,
        pin,
        e.creating_key,
        e.request_id,
        e.digest,
        Encoded {
            repo: e.repo,
            kind: Kind::Entry,
            bytes,
        },
    )
}

pub(super) fn command(conn: u64, ticket: Ticket, pin: RepoId, c: CommandCall<'_>) -> Job {
    let request = RequestV1 {
        repo: c.repo,
        form: RequestForm::Command(c.command),
    };
    prepare(
        conn,
        ticket,
        pin,
        c.creating_key,
        c.request_id,
        c.digest,
        Encoded {
            repo: c.repo,
            kind: Kind::Command,
            bytes: request.encode(),
        },
    )
}

fn prepare(
    conn: u64,
    ticket: Ticket,
    pin: RepoId,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    request: Encoded,
) -> Job {
    let Encoded { repo, kind, bytes } = request;
    let computed: Digest = Sha256::new()
        .chain_update(TAG_REQUEST_DIGEST)
        .chain_update(&bytes)
        .finalize()
        .into();
    if digest != computed {
        return Job::Refuse(
            conn,
            ticket,
            Error::DigestMismatch(ComputedDigest { computed }),
        );
    }
    if repo != pin {
        return Job::Refuse(
            conn,
            ticket,
            Error::RepositoryMismatch(HostRepo { repo: pin }),
        );
    }
    Job::Write {
        conn,
        ticket,
        creating_key,
        request_id,
        digest,
        repo,
        bytes,
        kind,
    }
}

#[cfg(test)]
mod peak;
#[cfg(test)]
mod retained;
