//! Op v1 encoding, signing and validation (`docs/work/1b-b5.md` r9, signed
//! off as D35).
//!
//! The implementation is planned in `docs/work/1b-b5-impl.md`: the codec
//! (L2), then validation with an in-memory store (L3). This crate holds no
//! persistence; the redb prototype is B6.
