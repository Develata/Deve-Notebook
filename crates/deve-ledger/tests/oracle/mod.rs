//! The P3 oracle (L3.5, `docs/work/1b-b5-impl.md`): an independent model
//! of the Op v1 validation pipeline, written from the spec
//! (`docs/work/1b-b5.md` r9 §A.4–§A.7, §B.1–§B.4; `docs/work/1b-undo.md`
//! §1, §2, §5), and a generator of histories for it.
//!
//! **Independence.** The oracle decides every outcome from the generator's
//! own `Op` values. It calls no decoder, judge, view, store or
//! authorization code of `deve-ledger`; from that crate it uses only the
//! builders (`encode`, `op_id`, `sign_op`, `public_key`, `encode_frame`,
//! `repo_id`, the `TAG_OP_SIG` constant) and the public outcome and
//! snapshot types, so its predictions compare with `==`. Kernel semantics
//! (stage 11) come from `deve-crdt`'s replicas, replayed afresh per op.
//!
//! - [`model`]: the universe of a history, bodies, signatures and frames;
//! - [`judge`]: stages 3–4 (fault classes the generators make), stage 7
//!   from scratch, stages 8–11;
//! - [`run`]: the per-delivery oracle replica and its predicted snapshot;
//! - [`history`]: the history generator and delivery orders;
//! - [`rng`]: a fixed-seed generator.
#![allow(dead_code)]

pub mod history;
pub mod judge;
pub mod model;
pub mod rng;
pub mod run;
