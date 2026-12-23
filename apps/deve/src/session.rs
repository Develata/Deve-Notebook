//! One client of one host: how it starts, and the lookups that every command shares (P7,
//! "The pieces"). It touches no file of its own, and prints nothing.

use crate::{host, launch};
use deve_ledger::Descriptor;
use deve_model::{
    BranchId, Frontier, NodeId, OpId, RepoId,
    json::Encode,
    wire::{self, At, Bytes, Call, ErrorCode, FrontierRef, Reply, TreeRoot},
};
use deve_protocol::{
    client::{Failure, Response},
    parts::UploadPlan,
};
use std::{collections::BTreeSet, path::PathBuf, time::Duration};
use tokio::net::UnixStream;

/// The connection of a command to its host.
pub type Client = deve_protocol::client::Client<UnixStream>;

/// The most heads that a message names itself (S2 §5.6).
const INLINE_HEADS: usize = 64;

/// How the host of a store is reached, or started when none answers.
pub struct Place {
    /// The `deve` executable to start.
    pub exe: PathBuf,
    /// The store as the user named it.
    pub store: PathBuf,
    /// Its real path. Empty if it has none: no host is then asked, and the one that is
    /// started says what is wrong.
    pub instance: Bytes,
    /// Its repository.
    pub repo: RepoId,
    /// The private directory of this device's key.
    pub device_dir: PathBuf,
    /// `None` uses the account's default.
    pub runtime_dir: Option<PathBuf>,
    /// The user that the host must belong to.
    pub uid: u32,
    /// The descriptor of a repository that the host is to create.
    pub descriptor: Option<Descriptor>,
}

/// Reach the store's host, or start it, within `limit`.
pub async fn start(place: Place, limit: Duration) -> Result<Client, launch::StartError> {
    let mut config = launch::Config::new(place.repo, place.instance, place.uid, limit);
    config.runtime_dir = place.runtime_dir.clone();
    let mut child = host::Config::new(place.store, place.repo, place.device_dir);
    child.runtime_dir = place.runtime_dir;
    child.descriptor = place.descriptor;
    let env = launch::Env {
        child: Box::new(move || launch::host_command(&place.exe, &child)),
    };
    launch::start(config, env).await
}

/// Why a call gave no result.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// The connection failed, or an answer was not of the protocol.
    #[error("the host connection failed: {0}")]
    Connection(#[from] Failure),
    /// The host's refusal.
    #[error("the host refused: {}", .0.text)]
    Refused(Refusal),
    /// An answer that a correct host cannot give.
    #[error("unexpected host answer: {0}")]
    Unexpected(&'static str),
    /// No branch has this alias.
    #[error("no branch is called {0:?}")]
    NoBranch(String),
}

/// A host's refusal, kept after its message.
#[derive(Debug)]
pub struct Refusal {
    /// The stable code.
    pub code: ErrorCode,
    /// Its detail, as the wire writes it.
    pub detail: String,
    /// The error's own text.
    pub text: String,
}

impl From<wire::Error<'_>> for Refusal {
    fn from(error: wire::Error<'_>) -> Self {
        // An error's object is `{"code":…,"message":…,"data":{"code":…,"detail":…}}`, and
        // both strings before the detail are the code's name.
        let object = error.to_json();
        let detail = object
            .split_once(r#","detail":"#)
            .and_then(|(_, rest)| rest.strip_suffix("}}"));
        Self {
            code: error.code(),
            detail: detail.expect("an error has a detail").to_owned(),
            text: error.to_string(),
        }
    }
}

/// What a response of another kind than the wanted one is.
pub fn unexpected(response: Response<'_>) -> CallError {
    match response {
        Response::Error(error) => CallError::Refused(error.into()),
        Response::Result(_) => CallError::Unexpected("the reply of another method"),
    }
}

/// A branch, as the user names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Branch {
    /// By its ID.
    Id(BranchId),
    /// By its alias on this host.
    Alias(String),
}

/// The branch's ID.
pub async fn branch(client: &mut Client, branch: &Branch) -> Result<BranchId, CallError> {
    let name = match branch {
        Branch::Id(id) => return Ok(*id),
        Branch::Alias(name) => name,
    };
    let call = Call::BranchAliasResolve(wire::BranchAliasResolve {
        name: name.as_str().into(),
    });
    match client.call(&call).await? {
        Response::Result(Reply::BranchAliasResolve(answer)) => answer
            .branch
            .ok_or_else(|| CallError::NoBranch(name.clone())),
        other => Err(unexpected(other)),
    }
}

/// A version, as the user names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Version {
    /// The newest.
    Tip,
    /// By its heads.
    Heads(Frontier),
    /// The one an anchor names.
    Anchor(OpId),
    /// One that this host still holds.
    Ref(FrontierRef),
}

/// The version as a read names it.
pub async fn at(client: &mut Client, version: &Version) -> Result<At, CallError> {
    Ok(match version {
        Version::Tip => At::Tip,
        Version::Heads(heads) if heads.len() <= INLINE_HEADS => At::Frontier(heads.clone()),
        Version::Heads(heads) => At::FrontierRef(register(client, heads).await?),
        Version::Anchor(anchor) => At::Anchor(*anchor),
        Version::Ref(held) => At::FrontierRef(*held),
    })
}

/// Give the host more heads than a message names (`frontier.begin`).
async fn register(client: &mut Client, heads: &Frontier) -> Result<FrontierRef, CallError> {
    let plan =
        UploadPlan::frontier(heads).ok_or(CallError::Unexpected("heads over the request limit"))?;
    match client.upload(&plan).await? {
        Response::Result(Reply::FrontierFinish(answer)) => Ok(answer.version.frontier_ref),
        other => Err(unexpected(other)),
    }
}

/// All heads of a version, also of one with too many to come with it.
pub async fn heads(client: &mut Client, version: &wire::Version) -> Result<Frontier, CallError> {
    if let Some(heads) = &version.heads {
        return Ok(heads.iter().copied().collect());
    }
    let mut heads = BTreeSet::new();
    let mut page = 0;
    while heads.len() < version.count as usize {
        let call = Call::FrontierHeads(wire::FrontierHeads {
            frontier_ref: version.frontier_ref,
            page,
        });
        let before = heads.len();
        match client.call(&call).await? {
            Response::Result(Reply::FrontierHeads(answer)) => heads.extend(answer.heads),
            other => return Err(unexpected(other)),
        }
        // So the loop ends, whatever the host answers.
        if heads.len() == before {
            return Err(CallError::Unexpected("a page of heads with nothing new"));
        }
        page += 1;
    }
    Ok(heads.into_iter().collect())
}

/// A node, as the user names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node {
    /// By its names from a root down.
    Path(TreeRoot, Vec<String>),
    /// By its ID, which is never looked up as a name.
    Id(NodeId),
}

/// The node's ID, and the version at which it was looked up. An ID stays as it is given,
/// known or not: only a path is resolved.
pub async fn node(
    client: &mut Client,
    branch: BranchId,
    at: At,
    node: &Node,
) -> Result<(NodeId, wire::Version), CallError> {
    // The empty path is there at every version.
    let (id, root, names) = match node {
        Node::Path(root, names) => (None, root, &names[..]),
        Node::Id(id) => (Some(*id), &TreeRoot::Root, &[][..]),
    };
    let call = Call::TreeResolve(wire::TreeResolve {
        branch,
        at,
        root: root.clone(),
        components: names.iter().collect(),
        page: None,
    });
    match client.call(&call).await? {
        Response::Result(Reply::TreeResolve(found)) => Ok((id.unwrap_or(found.id), found.version)),
        other => Err(unexpected(other)),
    }
}
