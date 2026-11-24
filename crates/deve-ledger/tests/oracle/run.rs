//! The oracle's side of one delivery order: what it stored, the kept
//! signatures, and, after every delivery, the state of every stored op
//! recomputed from scratch.
//!
//! [`Run::deliver`] predicts the exact `Response` of a copy (§A.7, "Five
//! outcomes" and the stage table):
//!
//! 1. stage 1: an incomplete frame is copy-refused `Malformed{framing}`;
//! 2. stage 2: rules 0 is rejected `Malformed{rules}`; another unsupported
//!    version is copy-refused `UnsupportedRules`;
//! 3. stages 3–4: the body's static fault, rejected and not recorded;
//! 4. stage 5: a stored `OpId` answers `duplicate:<state>` for the kept
//!    bytes or another valid signature, and copy-refused `BadSignature`
//!    otherwise;
//! 5. stage 6: a bad signature is copy-refused;
//! 6. otherwise the copy is stored with its signature, every state is
//!    recomputed by [`evaluate`], and the answer is `new:<state>`.
//!
//! Refused and duplicate copies change nothing.

use super::judge::{evaluate, is_control};
use super::model::{Copy, Entry, Sig, Universe};
use deve_ledger::{DocSnapshot, Error, Malformed, OpSnapshot, Response, Snapshot, State};
use deve_model::{DocId, OpId, Target};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The oracle replica of one delivery order.
pub struct Run<'u> {
    u: &'u Universe,
    supported: BTreeSet<u16>,
    arrival: Vec<OpId>,
    stored: HashSet<OpId>,
    kept: HashMap<OpId, [u8; 64]>,
    states: HashMap<OpId, State>,
    /// The last kernel output per DAG, keyed by its admitted set: a cache of
    /// a pure function, so a delivery that admits nothing in a DAG does not
    /// replay it again.
    doc_cache: HashMap<DocId, (Vec<OpId>, DocSnapshot)>,
    tree_cache: Option<(Vec<OpId>, deve_ledger::TreeSnapshot)>,
}

impl<'u> Run<'u> {
    /// A fresh replica that supports `supported`.
    pub fn new(u: &'u Universe, supported: &[u16]) -> Self {
        Self {
            u,
            supported: supported.iter().copied().collect(),
            arrival: Vec::new(),
            stored: HashSet::new(),
            kept: HashMap::new(),
            states: HashMap::new(),
            doc_cache: HashMap::new(),
            tree_cache: None,
        }
    }

    /// Adds supported versions (§A.7, "Upgrading the supported versions"):
    /// stored records need no re-validation, so nothing else changes.
    pub fn upgrade(&mut self, versions: &[u16]) {
        self.supported.extend(versions.iter().copied());
    }

    /// The predicted response to one copy, and the state change it makes.
    pub fn deliver(&mut self, c: Copy) -> Response {
        let e: &Entry = &self.u.entries[c.entry];
        if c.sig == Sig::Truncated {
            return Response::CopyRefused(Error::Malformed(Malformed::Framing));
        }
        if e.op.rules == 0 {
            return Response::Rejected(Error::Malformed(Malformed::Rules));
        }
        if !self.supported.contains(&e.op.rules) {
            return Response::CopyRefused(Error::UnsupportedRules(e.op.rules));
        }
        if let Some(err) = e.static_fault {
            return Response::Rejected(err);
        }
        let sig = e.signature(c.sig);
        let valid = Entry::valid(c.sig);
        let id = e.id;
        if self.stored.contains(&id) {
            return if self.kept[&id] == sig || valid {
                Response::Duplicate(self.states[&id])
            } else {
                Response::CopyRefused(Error::BadSignature)
            };
        }
        if !valid {
            return Response::CopyRefused(Error::BadSignature);
        }
        self.arrival.push(id);
        self.stored.insert(id);
        self.kept.insert(id, sig);
        self.states = evaluate(self.u, &self.stored);
        Response::New(self.states[&id])
    }

    /// The state of a stored op.
    pub fn state(&self, id: &OpId) -> Option<State> {
        self.states.get(id).copied()
    }

    /// The kept signature of a stored op.
    pub fn kept(&self, id: &OpId) -> Option<[u8; 64]> {
        self.kept.get(id).copied()
    }

    /// Every stored op in arrival order.
    pub fn arrival(&self) -> &[OpId] {
        &self.arrival
    }

    /// The predicted [`Snapshot`]: every stored op with its state, kept
    /// signature and retained level (admitted control ops only), no held
    /// document, the kernel output of every DAG's admitted ops, and the
    /// supported versions.
    pub fn snapshot(&mut self) -> Snapshot {
        let u = self.u;
        let mut ops = BTreeMap::new();
        let mut by_doc: BTreeMap<DocId, Vec<OpId>> = BTreeMap::new();
        let mut tree: Vec<OpId> = Vec::new();
        for id in &self.arrival {
            let state = self.states[id];
            let op = u.op(id);
            let admitted = state == State::Admitted;
            let level = (admitted && is_control(op)).then(|| u.level(id));
            ops.insert(
                *id,
                OpSnapshot {
                    state,
                    signature: self.kept[id],
                    level,
                },
            );
            if admitted {
                match op.target {
                    Target::Doc(d) => by_doc.entry(d).or_default().push(*id),
                    Target::Tree => tree.push(*id),
                    Target::Repository => {}
                }
            }
        }
        let mut docs = BTreeMap::new();
        for (d, mut ids) in by_doc {
            ids.sort();
            let hit = matches!(self.doc_cache.get(&d), Some((k, _)) if *k == ids);
            if !hit {
                let out = u.doc_output(&ids);
                self.doc_cache.insert(d, (ids, out));
            }
            docs.insert(d, self.doc_cache[&d].1.clone());
        }
        tree.sort();
        let hit = matches!(&self.tree_cache, Some((k, _)) if *k == tree);
        if !hit {
            let out = u.tree_output(&tree);
            self.tree_cache = Some((tree, out));
        }
        Snapshot {
            ops,
            held: BTreeSet::new(),
            docs,
            tree: self.tree_cache.as_ref().expect("just set").1.clone(),
            supported: self.supported.iter().copied().collect(),
        }
    }
}
