//! A published rejection is self-contained. The request supplies the
//! repository and method. Its file name binds the remaining identity.
use super::{HEADER, Record, filename};
use crate::{
    seal::{Input, checked},
    submission::limit,
};
use deve_model::{
    NodeId, OpId, RepoId, SignerKey,
    code::Code,
    request::{Command, CommandMethod, RequestForm, RequestV1, request_digest},
    wire::{Bytes, Digest, FailingOp, Receipt, ReceiptState, Rejection, RequestId},
};
use std::{fs, io};

/// The original material, for inspection or copying only.
#[derive(Debug)]
pub struct RejectedRequest {
    /// Repository in the original command.
    pub repo: RepoId,
    /// The key for which the command was made.
    pub key: SignerKey,
    /// Request ID in this key's namespace.
    pub id: RequestId,
    /// Digest of the canonical request.
    pub digest: Digest,
    /// Resolved v1 method.
    pub method: CommandMethod,
    /// Document or target, or the parent for a create. An undo or redo
    /// names intents or operations and carries no document ID.
    pub node: Option<NodeId>,
    /// Exact canonical RequestV1 bytes.
    pub request: Vec<u8>,
    /// The full recorded refusal code, or RequestConflict.
    pub code: Code,
    /// All detail pages joined locally. None only for RequestConflict.
    pub receipt: Option<Receipt>,
}

impl Record {
    /// Reopen and check the entire rejection, even after the inventory
    /// has been taken. Never read a link in place of a published record.
    pub fn read(&self) -> io::Result<RejectedRequest> {
        if !self.path().symlink_metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.decode(&fs::read(self.path())?)
    }

    pub(super) fn decode(&self, data: &[u8]) -> io::Result<RejectedRequest> {
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        let body = checked(data).ok_or_else(bad)?;
        let mut input = Input(
            body.strip_prefix(&HEADER[..HEADER.len() - 1])
                .ok_or_else(bad)?,
        );
        if input.fixed::<1>().ok_or_else(bad)?[0] != HEADER[HEADER.len() - 1] {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let key = SignerKey(input.fixed().ok_or_else(bad)?);
        let id = input.fixed().ok_or_else(bad)?;
        if !self
            .path()
            .ends_with(filename(key, id, &data[body.len()..]))
        {
            return Err(bad());
        }
        let digest = input.fixed().ok_or_else(bad)?;
        let request = input.blob().ok_or_else(bad)?;
        if request.len() > limit() || request_digest(request) != digest {
            return Err(bad());
        }
        let decoded = RequestV1::decode_command(request).map_err(|_| bad())?;
        let repo = decoded.repo;
        let RequestForm::Command(c) = decoded.form else {
            return Err(bad());
        };
        let method = c.command().command_method();
        let node = match c.into_command() {
            Command::DocEdit { doc, .. } => Some(doc),
            Command::DocCreate { parent, .. } | Command::DirCreate { parent, .. } => Some(parent),
            Command::TreeRename { node, .. }
            | Command::TreeMove { node, .. }
            | Command::TreeDelete { node, .. }
            | Command::TreeRestore { node, .. } => Some(node),
            Command::UndoIntent { .. }
            | Command::RedoOps { .. }
            | Command::AnchorCreate { .. }
            | Command::BranchAliasPut { .. }
            | Command::BranchAliasRemove { .. } => None,
        };
        let (code, receipt) = match input.fixed().ok_or_else(bad)? {
            [1] => {
                let fingerprint = input.fixed().ok_or_else(bad)?;
                let rejection = rejection(&mut input).ok_or_else(bad)?;
                let detail_tag = u16::from_be_bytes(input.fixed().ok_or_else(bad)?);
                if rejection.code.detail_tag() != Some(detail_tag) {
                    return Err(bad());
                }
                let detail = input.blob().ok_or_else(bad)?;
                (
                    rejection.code,
                    Some(Receipt {
                        repo,
                        creating_key: key,
                        request_id: id,
                        digest,
                        state: ReceiptState::Rejected(rejection),
                        op_count: 0,
                        ops: Vec::new(),
                        detail_tag,
                        detail_bytes: detail.len() as u64,
                        detail: Some(Bytes(detail.to_vec())),
                        fingerprint,
                    }),
                )
            }
            [2] => (Code::RequestConflict, None),
            _ => return Err(bad()),
        };
        if !input.0.is_empty() {
            return Err(bad());
        }
        Ok(RejectedRequest {
            repo,
            key,
            id,
            digest,
            method,
            node,
            request: request.to_vec(),
            code,
            receipt,
        })
    }
}

fn rejection(input: &mut Input<'_>) -> Option<Rejection> {
    let code = Code::from_recorded_name(str::from_utf8(input.blob()?).ok()?)?;
    let failing = match input.fixed()? {
        [0] => None,
        [1] => {
            let index = u32::from_be_bytes(input.fixed()?);
            let op = match input.fixed()? {
                [0] => None,
                [1] => Some(OpId(input.fixed()?)),
                _ => return None,
            };
            Some(FailingOp { index, op })
        }
        _ => return None,
    };
    Some(Rejection { code, failing })
}
