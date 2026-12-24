//! Raw multipart calls. The typed client sends only well-formed uploads in
//! order; the part 5 rows need each message built by hand, so every
//! refusal and every recovery can be provoked and observed at the wire.
use super::host::{
    Raw,
    grant::{grant_op, signed},
    result,
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Frontier, Payload, RepoId, SignerKey, json::Encode,
    request::RequestV1, wire::*,
};

/// The shortest messages that a host takes, with parts that fit them.
pub fn short_messages(limits: &mut Limits) {
    limits.message_bytes = 256 << 10;
    limits.part_bytes = 128 << 10;
    limits.request_bytes = limits.parts * limits.part_bytes;
}

/// The width of the smallest parts that a host takes.
pub const SMALL_PART: usize = 4096;

/// Parts so small that a request, which may be as long as a message, still has only 64.
pub fn small_parts(limits: &mut Limits) {
    limits.message_bytes = 256 << 10;
    limits.part_bytes = SMALL_PART as u32;
    limits.request_bytes = limits.parts * limits.part_bytes;
}

/// A grant with so many authors that it goes up in two of the smallest parts.
pub fn two_parts(repo: RepoId, host_key: SignerKey, id: u8, parents: Frontier) -> Vec<u8> {
    let mut op = grant_op(repo, host_key, id, parents);
    let Payload::Grant(grant) = &mut op.payload else {
        unreachable!()
    };
    let more = (1..=32).map(|n| AuthorEntry {
        actor: ActorId::from_u64(n),
        kind: ActorKind::Person,
        label: "a".repeat(deve_ledger::MAX_LABEL_LEN),
    });
    grant.authors.splice(0..0, more);
    signed(&op)
}

/// A write's identity and its canonical bytes. `digest` is the claim made at
/// begin, part, finish and abort; tests may change any field to break it.
#[derive(Clone)]
pub struct Wire {
    pub key: SignerKey,
    pub id: RequestId,
    pub digest: Digest,
    pub bytes: Vec<u8>,
}

impl Wire {
    /// The honest identity of `request`: its canonical bytes and their digest.
    pub fn new(key: SignerKey, id: RequestId, request: &RequestV1<'_>) -> Self {
        Self {
            key,
            id,
            digest: request.digest(),
            bytes: request.encode(),
        }
    }

    /// Parts of `width` bytes needed for the bytes (at least one).
    pub fn parts(&self, width: usize) -> u32 {
        self.bytes.len().div_ceil(width).max(1) as u32
    }

    /// The base64 text of part `index`, ready for `PartData::new`.
    pub fn chunk(&self, width: usize, index: u32) -> String {
        let start = (index as usize * width).min(self.bytes.len());
        let end = (start + width).min(self.bytes.len());
        base64(&self.bytes[start..end])
    }

    pub fn begin(&self, parts: u32) -> Call<'static> {
        Call::WriteBegin(WriteBegin {
            creating_key: self.key,
            request_id: self.id,
            digest: self.digest,
            total_bytes: self.bytes.len() as u64,
            part_count: parts,
        })
    }

    pub fn part<'a>(&self, upload: u32, index: u32, data: &'a str) -> Call<'a> {
        Call::WritePart(WritePart {
            upload_id: upload,
            creating_key: self.key,
            request_id: self.id,
            digest: self.digest,
            index,
            data: PartData::new(data),
        })
    }

    pub fn finish(&self, upload: u32) -> Call<'static> {
        Call::WriteFinish(WriteFinish {
            upload_id: upload,
            creating_key: self.key,
            request_id: self.id,
            digest: self.digest,
        })
    }

    pub fn abort(&self, upload: u32) -> Call<'static> {
        Call::WriteAbort(WriteAbort {
            upload_id: upload,
            creating_key: self.key,
            request_id: self.id,
            digest: self.digest,
        })
    }
}

/// Base64 as the wire spells it: the JSON string's content, without quotes.
pub fn base64(bytes: &[u8]) -> String {
    let quoted = Bytes(bytes.to_vec()).to_json();
    quoted[1..quoted.len() - 1].to_owned()
}

impl Raw {
    /// `write.begin`, expecting success.
    pub async fn begin(&mut self, wire: &Wire, parts: u32) -> Upload {
        self.call("begin", &wire.begin(parts)).await;
        let text = self.text().await;
        let Reply::WriteBegin(upload) = result(&text, "begin", Method::WriteBegin) else {
            unreachable!()
        };
        upload
    }

    /// `write.part` with the part's own bytes, expecting success; returns `received`.
    pub async fn part(&mut self, wire: &Wire, width: usize, upload: u32, index: u32) -> u32 {
        let data = wire.chunk(width, index);
        self.part_data(wire, upload, index, &data).await
    }

    /// `write.part` with arbitrary base64 text, expecting success.
    pub async fn part_data(&mut self, wire: &Wire, upload: u32, index: u32, data: &str) -> u32 {
        self.call("part", &wire.part(upload, index, data)).await;
        let text = self.text().await;
        let Reply::WritePart(received) = result(&text, "part", Method::WritePart) else {
            unreachable!()
        };
        received.received
    }

    /// `write.finish`; the raw answer text, so a test can expect a result or an error.
    pub async fn finish_text(&mut self, wire: &Wire, upload: u32) -> String {
        self.call("finish", &wire.finish(upload)).await;
        self.text().await
    }

    /// `write.finish`, expecting a settled answer.
    pub async fn finish(&mut self, wire: &Wire, upload: u32) -> WriteAnswer {
        let text = self.finish_text(wire, upload).await;
        let Reply::WriteFinish(answer) = result(&text, "finish", Method::WriteFinish) else {
            unreachable!()
        };
        answer
    }

    /// The whole upload in order: begin, every part, finish.
    pub async fn upload(&mut self, wire: &Wire, width: usize) -> WriteAnswer {
        let parts = wire.parts(width);
        let upload = self.begin(wire, parts).await;
        assert_eq!(upload.received, 0, "a fresh upload holds no part");
        for index in 0..parts {
            assert_eq!(
                self.part(wire, width, upload.upload_id, index).await,
                index + 1
            );
        }
        self.finish(wire, upload.upload_id).await
    }
}
