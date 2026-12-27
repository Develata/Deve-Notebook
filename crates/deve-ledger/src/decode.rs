//! The rules-1 body decoder: stage 3 of `docs/work/1b-b5.md` §A.7.
//!
//! Stage 3 runs, in this order, and reports the first failure:
//!
//! 1. size: the body is at most [`MAX_BODY_LEN`] bytes (`Malformed{size}`);
//! 2. canonical decode in byte order ([`parse`]): the first failing field;
//!    a `Revert`'s targets out of order or repeated are `InvalidRevert`, a
//!    reserved payload tag is `ReservedKind`, leftover bytes are
//!    `Malformed{trailing}`;
//! 3. – 5. combinations, `parents ∩ auth_deps = ∅`, and the per-kind
//!    predicates ([`check_static`]), after the `OpId` is computed.
//!
//! **Uniqueness.** `decode(b) = Ok(op) ⇒ encode(op) = b`: every field is
//! read at a fixed width or with an explicit length, every tag, flag and
//! option byte has one accepted spelling, every set is strictly increasing
//! on its raw bytes, and no byte is left over. Together with the round trip
//! `decode(encode(op)) = op`, each op value has exactly one encoding (§A.1).

use crate::check::check_static;
use crate::crypto::key_is_valid;
use crate::error::{Error, Malformed};
use crate::hash::op_id;
use crate::layout::{
    AUTHOR_ENTRY_MIN_LEN, MAX_ANCHOR_MESSAGE_LEN, MAX_ANCHOR_NAME_LEN, MAX_BODY_LEN, MAX_LABEL_LEN,
    MAX_NAME_LEN, RULES_V1, actor, child, kind, proposals, reason, target,
};
use crate::wire::Reader;
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, IntentKey,
    NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Revocation,
    RevocationReason, SignerKey, Target, TreeMove,
};

/// A body that passed stage 3, with its `OpId`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Decoded {
    /// The decoded op.
    pub op: Op,
    /// `SHA-256(TAG_OP_ID ‖ body)`.
    pub id: OpId,
}

/// Stage 3 of a rules-1 body.
///
/// **Precondition:** stage 2 accepted `body` (normally through
/// [`rules_version`](crate::rules_version)). The prefix is checked again so
/// that a direct call is safe: `0` gives `Malformed{rules}` and any other
/// version but 1 gives `UnsupportedRules`, as on a replica that supports
/// rules 1 only.
///
/// **Postcondition:** on `Ok(d)`, `encode(&d.op) == body`, `d.id` is the
/// body's `OpId`, and `d.op` passes every stage-3 check.
///
/// # Errors
///
/// The first failing check of stage 3, in the order of the module docs.
pub fn decode_body(body: &[u8]) -> Result<Decoded, Error> {
    match rules_prefix(body)? {
        RULES_V1 => stage3(body),
        other => Err(Error::UnsupportedRules(other)),
    }
}

/// Stage 3 with the rules-1 grammar, for a body of any nonzero prefix.
///
/// **Test seam (`testkit` only).** The §F fixtures simulate a later rules
/// version ("rules 2": the rules-1 grammar under prefix `0x0002`), standing
/// in for that version's own decoder. A replica that simulates the upgrade
/// (`Ledger::upgrade_simulated`) decodes such bodies here after its stage 2
/// accepted the version. The returned `op.rules` is the body's prefix.
///
/// It is absent from the default build: decoding a real later version with
/// the rules-1 grammar would be wrong (§A.7 stage 2 dispatches each version
/// to its own decoder). Production code calls [`decode_body`].
///
/// # Errors
///
/// `Malformed{rules}` for prefix 0; otherwise as [`decode_body`].
#[cfg(feature = "testkit")]
pub fn decode_body_with_rules1_grammar(body: &[u8]) -> Result<Decoded, Error> {
    rules_prefix(body)?;
    stage3(body)
}

/// The rules prefix of a body: its first two bytes, which are its rules
/// version in every rules version (§A.3). `Malformed{rules}` if it is 0 or
/// missing.
pub(crate) fn rules_prefix(body: &[u8]) -> Result<u16, Error> {
    let prefix = body.first_chunk::<2>().ok_or(Malformed::Rules)?;
    match u16::from_be_bytes(*prefix) {
        0 => Err(Malformed::Rules.into()),
        v => Ok(v),
    }
}

/// Stage 3, steps 1–5, on a body whose prefix stage 2 accepted.
fn stage3(body: &[u8]) -> Result<Decoded, Error> {
    let op = parse(body, key_is_valid)?;
    let id = op_id(body);
    #[cfg(all(feature = "store", feature = "testkit"))]
    crate::store::stored_row_predicate();
    check_static(&op, id)?;
    Ok(Decoded { op, id })
}

/// Decode an admitted row after dispatch to the rules-1 grammar.
/// `signer_is_valid` answers §A.5 check 1 for the row's signer.
#[cfg(feature = "store")]
pub(crate) fn parse_admitted(
    body: &[u8],
    signer_is_valid: impl FnOnce(&SignerKey) -> bool,
) -> Result<AdmittedRow, Error> {
    let op = parse(body, signer_is_valid)?;
    Ok(AdmittedRow {
        op,
        id: op_id(body),
    })
}

/// The parsed fields and ID of a stored row for replica replay.
#[cfg(feature = "store")]
pub(crate) struct AdmittedRow {
    pub(crate) op: Op,
    pub(crate) id: OpId,
}

/// Stage 3, steps 1 and 2: the size bound, then every field in byte order,
/// then no leftover bytes. The predicates of steps 3–5 are not run here.
fn parse(body: &[u8], signer_is_valid: impl FnOnce(&SignerKey) -> bool) -> Result<Op, Error> {
    if body.len() > MAX_BODY_LEN {
        return Err(Malformed::Size.into());
    }
    let mut r = Reader::new(body);
    let (rules, repo, target) = target_prefix(&mut r)?;
    let branch = BranchId(r.array(Malformed::Branch)?);
    let signer = checked_key(&mut r, Malformed::Signer, signer_is_valid)?;
    let author = ActorId(r.array(Malformed::Author)?);
    let grant = r.option(Malformed::Grant)?.map(OpId);
    let intent = IntentId(r.array(Malformed::Intent)?);
    let parents = parse_frontier(&mut r, Malformed::Parents)?;
    let auth_deps = parse_frontier(&mut r, Malformed::AuthDeps)?;
    let payload = parse_payload(&mut r)?;
    r.finish()?;
    Ok(Op {
        rules,
        repo,
        target,
        branch,
        signer,
        author,
        grant,
        intent,
        parents,
        auth_deps,
        payload,
    })
}

fn target_prefix(r: &mut Reader<'_>) -> Result<(u16, RepoId, Target), Error> {
    let rules = r.u16(Malformed::Rules)?;
    let repo = RepoId(r.array(Malformed::Repo)?);
    Ok((rules, repo, parse_target(r)?))
}

/// A v1 grant must target the repository (§A.6). A negative answer
/// only rules out a grant. It says nothing about frame validity.
#[cfg(feature = "store")]
pub(crate) fn could_be_grant(body: &[u8]) -> bool {
    !matches!(
        target_prefix(&mut Reader::new(body)),
        Ok((RULES_V1, _, Target::Doc(_) | Target::Tree))
    )
}

fn parse_target(r: &mut Reader<'_>) -> Result<Target, Error> {
    match r.u8(Malformed::Target)? {
        target::REPOSITORY => Ok(Target::Repository),
        target::TREE => Ok(Target::Tree),
        target::DOC => Ok(Target::Doc(NodeId(r.array(Malformed::Target)?))),
        _ => Err(Malformed::Target.into()),
    }
}

/// A `SignerKey` that passes §A.5 check 1 at its position in the body.
pub(crate) fn parse_key(r: &mut Reader<'_>, field: Malformed) -> Result<SignerKey, Error> {
    checked_key(r, field, key_is_valid)
}

fn checked_key(
    r: &mut Reader<'_>,
    field: Malformed,
    is_valid: impl FnOnce(&SignerKey) -> bool,
) -> Result<SignerKey, Error> {
    let key = SignerKey(r.array(field)?);
    if is_valid(&key) {
        Ok(key)
    } else {
        Err(field.into())
    }
}

/// A `set<OpId>`, strictly increasing on its raw bytes. The `Frontier` is
/// built only after the order check, since building it would sort and
/// deduplicate (§A.1).
fn parse_frontier(r: &mut Reader<'_>, field: Malformed) -> Result<Frontier, Error> {
    Ok(r.id_set::<32>(field, field.into())?
        .into_iter()
        .map(OpId)
        .collect())
}

fn parse_payload(r: &mut Reader<'_>) -> Result<Payload, Error> {
    let tag = r.u8(Malformed::Payload)?;
    match tag {
        kind::INSERT => Ok(Payload::Insert {
            pos: r.u32(Malformed::Pos)?,
            // No field bound beyond the body's (§A.2, F1).
            text: r.str(usize::MAX, Malformed::Text)?,
        }),
        kind::DELETE => Ok(Payload::Delete {
            pos: r.u32(Malformed::Pos)?,
            len: r.u32(Malformed::Len)?,
        }),
        kind::MOVE => Ok(Payload::Move(parse_move(r)?)),
        kind::UNDO => Ok(Payload::Undo {
            target: IntentKey {
                author: ActorId(r.array(Malformed::TargetAuthor)?),
                intent: IntentId(r.array(Malformed::TargetIntent)?),
            },
        }),
        kind::REVERT => Ok(Payload::Revert {
            // Out of order or repeated is `InvalidRevert` (undo spec V1);
            // a count that does not fit is a decode error.
            targets: r
                .id_set::<32>(Malformed::Targets, Error::InvalidRevert)?
                .into_iter()
                .map(OpId)
                .collect(),
        }),
        kind::ANCHOR => Ok(Payload::Anchor(Anchor {
            name: r.str(MAX_ANCHOR_NAME_LEN, Malformed::Name)?,
            message: r.str(MAX_ANCHOR_MESSAGE_LEN, Malformed::Message)?,
            frontier: parse_frontier(r, Malformed::Frontier)?,
        })),
        kind::GRANT => Ok(Payload::Grant(parse_grant(r)?)),
        kind::REVOCATION => Ok(Payload::Revocation(Revocation {
            grant: OpId(r.array(Malformed::Grant)?),
            reason: match r.u8(Malformed::Reason)? {
                reason::REVOKED => RevocationReason::Revoked,
                reason::LEASE_EXPIRED => RevocationReason::LeaseExpired,
                _ => return Err(Malformed::Reason.into()),
            },
        })),
        kind::ADOPTION_RECEIPT | kind::EPOCH_FIRST..=kind::EPOCH_LAST => {
            Err(Error::ReservedKind(tag))
        }
        _ => Err(Malformed::Payload.into()),
    }
}

fn parse_move(r: &mut Reader<'_>) -> Result<TreeMove, Error> {
    let child = match r.u8(Malformed::Child)? {
        child::NEW => NodeRef::New(match r.u8(Malformed::NodeKind)? {
            child::DIR => NodeKind::Dir,
            child::DOC => NodeKind::Doc,
            _ => return Err(Malformed::NodeKind.into()),
        }),
        child::EXISTING => NodeRef::Existing(NodeId(r.array(Malformed::Child)?)),
        _ => return Err(Malformed::Child.into()),
    };
    Ok(TreeMove {
        child,
        new_parent: NodeId(r.array(Malformed::NewParent)?),
        // The upper bound is a decode error; the empty name and the
        // character rules are the `InvalidName` predicate.
        name: r.str(MAX_NAME_LEN, Malformed::Name)?,
    })
}

fn parse_grant(r: &mut Reader<'_>) -> Result<Grant, Error> {
    let grantee = parse_key(r, Malformed::Grantee)?;
    let authors = parse_authors(r)?;
    let (main, proposals, caps) = parse_scope(r)?;
    Ok(Grant {
        grantee,
        authors,
        main,
        proposals,
        caps,
        lease_term: r.u64(Malformed::LeaseTerm)?,
        enrolment: r.option(Malformed::Enrolment)?,
        label: r.str(MAX_LABEL_LEN, Malformed::Label)?,
    })
}

/// A grant's `authors`, strictly increasing by `actor` on the raw bytes.
/// The count is pre-checked against the 37-byte minimum entry; each
/// entry's actual length is checked as it is read (§A.1).
fn parse_authors(r: &mut Reader<'_>) -> Result<Vec<AuthorEntry>, Error> {
    let count = r.count(AUTHOR_ENTRY_MIN_LEN, Malformed::Authors)?;
    let mut authors: Vec<AuthorEntry> = Vec::with_capacity(count);
    for _ in 0..count {
        let actor = ActorId(r.array(Malformed::Authors)?);
        if authors.last().is_some_and(|prev| prev.actor >= actor) {
            return Err(Malformed::Authors.into());
        }
        let kind = match r.u8(Malformed::ActorKind)? {
            actor::PERSON => ActorKind::Person,
            actor::AGENT => ActorKind::Agent,
            actor::EXTERNAL_EDITOR => ActorKind::ExternalEditor,
            actor::PLUGIN => ActorKind::Plugin,
            actor::PEER => ActorKind::Peer,
            _ => return Err(Malformed::ActorKind.into()),
        };
        let label = r.str(MAX_LABEL_LEN, Malformed::Label)?;
        authors.push(AuthorEntry { actor, kind, label });
    }
    Ok(authors)
}

/// `main`, `proposals` and `caps`, as in a grant and an enrolment request.
/// A proposal list is strictly increasing on its raw bytes; `caps` has no
/// bit outside the five rules 1 defines.
pub(crate) fn parse_scope(r: &mut Reader<'_>) -> Result<(bool, ProposalScope, Caps), Error> {
    let main = r.flag(Malformed::Main)?;
    let scope = match r.u8(Malformed::Proposals)? {
        proposals::NONE => ProposalScope::None,
        proposals::ANY => ProposalScope::Any,
        proposals::LIST => ProposalScope::List(
            r.id_set::<16>(Malformed::Proposals, Malformed::Proposals.into())?
                .into_iter()
                .map(BranchId)
                .collect(),
        ),
        _ => return Err(Malformed::Proposals.into()),
    };
    let caps = r.u16(Malformed::Caps)?;
    if caps & !Caps::ALL_V1 != 0 {
        return Err(Malformed::Caps.into());
    }
    Ok((main, scope, Caps(caps)))
}
