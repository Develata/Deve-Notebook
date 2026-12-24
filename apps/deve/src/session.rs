//! One client of one host: how it starts, and the lookups that every command shares (P7,
//! "The pieces"). It touches no file of its own, and prints nothing.

mod link;

pub use link::{Heard, Link, Stopped, Worked, within};

use crate::{host, launch};
use deve_ledger::Descriptor;
use deve_model::{
    BranchId, Frontier, NodeId, NodeKind, OpId, RepoId,
    json::Encode,
    wire::{self, At, Bytes, Call, ErrorCode, FrontierRef, Reply, Token, TreeRoot},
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
#[derive(Clone, Debug)]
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

/// Reach the store's host, or start it, within `limit`. `damaged` gets whether another one
/// was about to end meanwhile because it had found the store damaged.
pub async fn start(
    place: Place,
    limit: Duration,
    damaged: &mut bool,
) -> Result<Client, launch::StartError> {
    let mut config = launch::Config::new(place.repo, place.instance, place.uid, limit);
    config.runtime_dir = place.runtime_dir.clone();
    let mut child = host::Config::new(place.store, place.repo, place.device_dir);
    child.runtime_dir = place.runtime_dir;
    child.descriptor = place.descriptor;
    let env = launch::Env {
        child: Box::new(move || launch::host_command(&place.exe, &child)),
    };
    launch::start_after(config, env, damaged).await
}

/// Why a call gave no result.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// The connection failed, or an answer was not of the protocol.
    #[error("the host connection failed: {0}")]
    Connection(#[from] Failure),
    /// The host's refusal.
    #[error("{}", .0.text)]
    Refused(Refusal),
    /// An answer that a correct host cannot give.
    #[error("unexpected host answer: {0}")]
    Unexpected(&'static str),
    /// No branch has this alias.
    #[error("no branch is called {0:?}")]
    NoBranch(String),
}

/// A host's refusal, kept after its message.
#[derive(Clone, Debug)]
pub struct Refusal {
    /// The stable code.
    pub code: ErrorCode,
    /// What stopped the store, where the code is that it was stopped.
    pub cause: Option<ErrorCode>,
    /// Its detail, as the wire writes it.
    pub detail: String,
    /// What it means, for people.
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
        let cause = match &error {
            wire::Error::StoreStopped(stop) => Some(stop.cause),
            _ => None,
        };
        Self {
            code: error.code(),
            cause,
            detail: detail.expect("an error has a detail").to_owned(),
            text: explained(&error),
        }
    }
}

/// A refusal in one line. A path's says where the lookup stopped, and an ambiguous one
/// names what it found: the user goes on with one of the IDs (S2 §7).
fn explained(error: &wire::Error<'_>) -> String {
    use wire::Error::{
        AmbiguousPath, PageCursorInvalidAliasesChanged, PathNotADirectory, PathNotFound,
    };
    match error {
        PathNotFound(at) => format!("component {} of the path names nothing", at.component),
        PathNotADirectory(at) => {
            format!("component {} of the path is below a document", at.component)
        }
        AmbiguousPath(at) => {
            let mut text = format!("component {} of the path names", at.component);
            for (n, node) in at.candidates.iter().enumerate() {
                text.push_str(if n == 0 { " " } else { ", " });
                text.push_str(&format!("{} {}", spelled(&node.kind), spelled(&node.id)));
            }
            if at.next.is_some() {
                text.push_str(" and more");
            }
            text + ": go on with the ID of one of them"
        }
        PageCursorInvalidAliasesChanged(_) => {
            "the names changed while they were listed: run the command again".to_owned()
        }
        error => format!("the host refused: {error}"),
    }
}

/// An ID, a key or a choice in the wire's own spelling.
pub fn spelled(value: &dyn Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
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

impl Version {
    /// Its heads, if a message cannot name them: the host may forget them.
    pub fn registered(&self) -> Option<&Frontier> {
        match self {
            Self::Heads(heads) if heads.len() > INLINE_HEADS => Some(heads),
            _ => None,
        }
    }
}

/// The version as a read names it.
pub async fn at(client: &mut Client, version: &Version) -> Result<At, CallError> {
    Ok(match version {
        Version::Tip => At::Tip,
        Version::Heads(heads) if heads.len() <= INLINE_HEADS => At::Frontier(heads.clone()),
        Version::Heads(heads) => {
            let plan = UploadPlan::frontier(heads)
                .ok_or(CallError::Unexpected("heads over the request limit"))?;
            At::FrontierRef(register(client, &plan).await?.frontier_ref)
        }
        Version::Anchor(anchor) => At::Anchor(*anchor),
        Version::Ref(held) => At::FrontierRef(*held),
    })
}

/// A version that the host answered with, as a later read names it.
pub fn again(version: &wire::Version) -> At {
    match &version.heads {
        Some(heads) => At::Frontier(heads.iter().copied().collect()),
        None => At::FrontierRef(version.frontier_ref),
    }
}

/// Give the host more heads than a message names (`frontier.begin`).
async fn register(client: &mut Client, plan: &UploadPlan) -> Result<wire::Version, CallError> {
    match client.upload(plan).await? {
        Response::Result(Reply::FrontierFinish(answer)) => Ok(answer.version),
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

/// Where a listing is read.
pub struct Start<'a> {
    /// What the first call names.
    pub at: At,
    /// The version's heads, where they are known and a message cannot name them all. They
    /// are registered again if the host has dropped the version (S2 §5.6).
    pub heads: Option<&'a Frontier>,
    /// The version, where an earlier answer fixed it. `at` may be the tip all the same: that
    /// is the cheapest to read, and most often still this version.
    pub fixed: Option<wire::Version>,
}

/// Read a listing to its end. `call` makes the call for one page, and `each` gets its
/// answer. Every page is at the version of `start`, or else at the first answer's.
pub async fn pages<'c, E: From<CallError>>(
    client: &mut Client,
    start: Start<'_>,
    call: impl Fn(At, Option<Token>) -> Call<'c>,
    mut each: impl FnMut(&Reply<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let Start {
        mut at,
        heads,
        mut fixed,
    } = start;
    let mut page = None;
    let mut registered = false;
    loop {
        let call = call(at.clone(), page.clone());
        let refusal = match client.call(&call).await.map_err(CallError::from)? {
            Response::Error(error) => Refusal::from(error),
            Response::Result(reply) => {
                let (version, next) =
                    place(&reply).ok_or(CallError::Unexpected("the reply of another method"))?;
                if let Some(version) = version {
                    let fixed = fixed.get_or_insert_with(|| version.clone());
                    if fixed.fingerprint == version.fingerprint {
                        // By the reference of this answer: the host may have dropped the
                        // first one's.
                        at = again(version);
                    } else if matches!(at, At::Tip) {
                        // Something is newer by now, so the version is named.
                        at = again(fixed);
                        continue;
                    } else {
                        return Err(CallError::Unexpected("a page at another version").into());
                    }
                }
                each(&reply)?;
                if next.is_some() && next == page.as_ref() {
                    // It would be read for ever.
                    return Err(CallError::Unexpected("a page that is followed by itself").into());
                }
                page = next.cloned();
                registered = false;
                if page.is_none() {
                    return Ok(());
                }
                continue;
            }
        };
        let dropped = refusal.code == ErrorCode::FrontierRefExpired && !registered;
        // More heads than the plan takes have no other name than the host's own.
        let plan = heads.filter(|_| dropped).and_then(UploadPlan::frontier);
        let Some(plan) = plan else {
            return Err(CallError::Refused(refusal).into());
        };
        let version = register(client, &plan).await?;
        let other = |fixed: &wire::Version| fixed.fingerprint != version.fingerprint;
        if fixed.as_ref().is_some_and(other) {
            return Err(CallError::Refused(refusal).into());
        }
        at = At::FrontierRef(version.frontier_ref);
        registered = true;
    }
}

/// The version of a page, for a method that has one, and where the next page starts.
fn place<'r>(reply: &'r Reply<'_>) -> Option<(Option<&'r wire::Version>, Option<&'r Token>)> {
    Some(match reply {
        Reply::TreeList(page) => (Some(&page.version), page.next.as_ref()),
        Reply::ViewGet(page) => (Some(&page.version), page.next.as_ref()),
        Reply::ViewCheckout(page) => (Some(&page.version), page.next.as_ref()),
        Reply::HistoryList(page) => (Some(&page.version), page.next.as_ref()),
        Reply::AnchorList(page) => (Some(&page.version), page.next.as_ref()),
        Reply::IdentityGrants(page) => (Some(&page.version), page.next.as_ref()),
        Reply::BranchAliasList(page) => (None, page.next.as_ref()),
        _ => return None,
    })
}

/// A node, as the user names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node {
    /// By its names from a root down.
    Path(TreeRoot, Vec<String>),
    /// By its ID, which is never looked up as a name.
    Id(NodeId),
}

/// Look up a path from `root` down. The empty one is there at every version.
pub async fn resolve(
    client: &mut Client,
    branch: BranchId,
    at: At,
    root: &TreeRoot,
    names: &[String],
) -> Result<wire::TreeResolveResult, CallError> {
    let call = Call::TreeResolve(wire::TreeResolve {
        branch,
        at,
        root: root.clone(),
        components: names.iter().collect(),
        page: None,
    });
    match client.call(&call).await? {
        Response::Result(Reply::TreeResolve(found)) => Ok(found),
        other => Err(unexpected(other)),
    }
}

/// The node's ID, its kind if a path said it, and the version at which it was looked up. An
/// ID stays as it is given, known or not: only a path is resolved.
pub async fn node(
    client: &mut Client,
    branch: BranchId,
    at: At,
    node: &Node,
) -> Result<(NodeId, Option<NodeKind>, wire::Version), CallError> {
    let (id, root, names) = match node {
        Node::Path(root, names) => (None, root, &names[..]),
        Node::Id(id) => (Some(*id), &TreeRoot::Root, &[][..]),
    };
    let found = resolve(client, branch, at, root, names).await?;
    Ok(match id {
        Some(id) => (id, None, found.version),
        None => (found.id, Some(found.kind), found.version),
    })
}
