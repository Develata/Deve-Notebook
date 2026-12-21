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

pub(super) fn entry(conn: u64, ticket: Ticket, pin: RepoId, e: EntrySubmit) -> Job {
    let frames: Vec<_> = e.frames.iter().collect();
    let request =
        RequestV1::signed_entry(e.repo, &frames).expect("nonempty, message-bounded Frames");
    prepare(
        conn,
        ticket,
        pin,
        e.creating_key,
        e.request_id,
        e.digest,
        request,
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
        request,
    )
}

fn prepare(
    conn: u64,
    ticket: Ticket,
    pin: RepoId,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    request: RequestV1<'_>,
) -> Job {
    let mut bytes = request.encode();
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
    if request.repo != pin {
        return Job::Refuse(
            conn,
            ticket,
            Error::RepositoryMismatch(HostRepo { repo: pin }),
        );
    }
    let kind = match request.form {
        RequestForm::Command(_) => Kind::Command,
        RequestForm::SignedEntry(_) => Kind::Entry,
    };
    // The reservation covers length, not the encoder's geometric growth.
    bytes.shrink_to_fit();
    Job::Write {
        conn,
        ticket,
        creating_key,
        request_id,
        digest,
        repo: request.repo,
        bytes,
        kind,
    }
}

#[cfg(test)]
mod retained;
