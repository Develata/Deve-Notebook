//! Op v1 encoding, signing and validation (`docs/work/1b-b5.md` r9, signed
//! off as D35).
//!
//! The implementation is planned in `docs/work/1b-b5-impl.md`. The crate
//! holds:
//!
//! - **the codec (L2):** the canonical encoding of [`Op`](deve_model::Op),
//!   hashing and the domain tags, strict Ed25519, the enrolment request, and
//!   the static stages of the validation pipeline;
//! - **the ledger (L3):** [`Ledger`], an in-memory store that runs every
//!   stage of §A.7 on each delivered copy, with the five outcomes, the
//!   re-evaluation fixpoint, holds, limit raising and version upgrades, the
//!   branch views and anchors of §B.3, and the authorization of §B.4.
//!
//! | Stage | Check | Entry point |
//! |---|---|---|
//! | 1 | framing | [`parse_frame`] |
//! | 2 | rules prefix | [`rules_version`] |
//! | 3 | the rules-1 body | [`decode_body`] ([`check_static`] for steps 3–5) |
//! | 4 | repository binding | [`check_binding`] |
//! | 5 | `OpId` known | [`Ledger::deliver`] |
//! | 6 | strict signature | [`verify_op`] |
//! | 7–12 | dependencies, versions, structure, authorization, kernel, limits | [`Ledger::deliver`] |
//!
//! [`decode_frame`] runs stages 1–3 for a replica that supports rules 1
//! only. Stages 11 and 12 call `deve-crdt`'s replicas. The optional
//! `store` feature adds the persistent backend specified by S1 and P2a.

mod authz;
mod check;
mod crypto;
mod decode;
mod encode;
mod enrol;
mod error;
mod frame;
mod hash;
mod layout;
mod ledger;
mod reject;
mod rules;
mod state;
#[cfg(feature = "store")]
pub mod store;
mod views;
mod wire;

pub use check::{check_binding, check_static};
pub use crypto::{
    SIGNATURE_LEN, key_is_valid, public_key, sign_op, sign_request, verify_ed25519, verify_op,
    verify_request,
};
/// Test seam (`testkit` only): see the function's docs.
#[cfg(feature = "testkit")]
pub use decode::decode_body_with_rules1_grammar;
pub use decode::{Decoded, decode_body};
pub use encode::encode;
pub use enrol::{
    EnrolmentRequest, MAX_ACCOUNT_LEN, MAX_REQUEST_LEN, MAX_SERVER_LEN, REQUEST_VERSION,
    RequestedScope, decode_request, encode_request, request_digest,
};
pub use error::{Error, Malformed};
pub use frame::{Frame, decode_frame, encode_frame, parse_frame, rules_version};
pub use hash::{
    TAG_ENROL_DIGEST, TAG_ENROL_SIG, TAG_OP_ID, TAG_OP_SIG, TAG_REPO, TAGS, op_id, repo_id,
};
pub use layout::{
    MAX_ANCHOR_MESSAGE_LEN, MAX_ANCHOR_NAME_LEN, MAX_BODY_LEN, MAX_LABEL_LEN, MAX_NAME_LEN,
    RULES_V1,
};
pub use ledger::{Descriptor, Ledger, LedgerError};
/// Whole-replica snapshots for tests (`testkit`): they cover every branch
/// and are not branch views (§B.3).
#[cfg(feature = "testkit")]
pub use ledger::{DocSnapshot, OpSnapshot, Snapshot, TreeSnapshot};
pub use reject::{AnchorFault, Hold, Rejection, Response, State, Unauthorized};
pub use state::Level;
pub use views::visible;
