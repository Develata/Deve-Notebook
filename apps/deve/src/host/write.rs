//! Check single writes on arrival. Pass assembled writes intact to the engine.
use super::engine::{Job, Source};
use deve_model::{
    RepoId, SignerKey,
    request::{RequestForm, RequestV1, request_digest},
    wire::{CommandCall, ComputedDigest, Digest, EntrySubmit, Error, HostRepo, RequestId},
};
use deve_protocol::{
    parts::{Identity, Payload},
    server::Ticket,
};

struct Encoded {
    repo: RepoId,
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
    let Encoded { repo, bytes } = request;
    let computed = request_digest(&bytes);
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
        repo: pin,
        source: Source::Bytes(bytes),
    }
}

pub(super) fn finish(conn: u64, ticket: Ticket, pin: RepoId, payload: Payload) -> Job {
    let Identity::Write {
        creating_key,
        request_id,
        digest,
    } = payload.identity()
    else {
        unreachable!("frontier uploads are dispatched separately")
    };
    Job::Write {
        conn,
        ticket,
        creating_key,
        request_id,
        digest,
        repo: pin,
        source: Source::Assembled(payload),
    }
}

#[cfg(test)]
mod peak;
#[cfg(test)]
mod retained;

#[test]
fn request_digest_is_the_formula_of_the_host() {
    use deve_model::wire::{Call, Frames};
    let frames: [&[u8]; 2] = [b"first", b"second"];
    let request = RequestV1::signed_entry(peak::REPO, &frames).unwrap();
    let call = Call::EntrySubmit(EntrySubmit {
        creating_key: peak::KEY,
        request_id: [3; 16],
        digest: request.digest(),
        repo: request.repo,
        frames: Frames::new(frames).unwrap(),
    });
    let Job::Write { digest, .. } = peak::capture(&call) else {
        panic!("host refused a single entry with the model digest")
    };
    assert_eq!(digest, request.digest());
}
