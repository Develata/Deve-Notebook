//! Only subscription mechanics are common. Document proof and backup
//! state never decide what a tree version contains.
use crate::{
    shell::{Peer, Port},
    tree,
};
use deve_editor::{Access, Code};
use deve_model::{BranchId, wire::Scope};
use std::{sync::Arc, time::Duration};

pub(in crate::connection) enum Endpoint {
    Document(Arc<Port>),
    Tree(Arc<tree::Port>),
}

impl Endpoint {
    pub fn document(&self) -> Option<&Port> {
        match self {
            Self::Document(p) => Some(p),
            Self::Tree(_) => None,
        }
    }

    pub fn address(&self) -> (BranchId, Scope) {
        match self {
            Self::Document(p) => (p.address.branch, Scope::Doc(p.address.doc)),
            Self::Tree(p) => (p.branch, Scope::Tree),
        }
    }

    pub fn access(&self, peer: Peer, access: Access) {
        match self {
            Self::Document(p) => p.access(Some(peer), access),
            Self::Tree(p) => p.access(Some(peer), access),
        }
    }

    pub fn active(&self) -> (Duration, bool) {
        match self {
            Self::Document(p) => p.active(),
            Self::Tree(p) => p.active(),
        }
    }

    pub fn end(&self, code: Code) {
        match self {
            Self::Document(p) => p.end(code),
            Self::Tree(p) => p.end(code),
        }
    }

    pub fn ended(&self) -> bool {
        match self {
            Self::Document(p) => p.ended(),
            Self::Tree(p) => p.ended(),
        }
    }

    pub fn full(&self) -> bool {
        match self {
            Self::Document(p) => p.full(),
            Self::Tree(p) => p.full(),
        }
    }
}
