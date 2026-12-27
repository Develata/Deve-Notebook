//! One client of one host: how it starts, and the lookups that every command shares (P7,
//! "The pieces"). It touches no file of its own, and prints nothing.

mod link;
mod pages;

pub(crate) use link::HOST_WAIT;
#[cfg(feature = "owner")]
pub(crate) use link::ends;
pub use link::{Beside, Heard, Link, Stopped, Worked, within};
pub use pages::{Start, ask, pages};

use crate::{host, launch};
use deve_ledger::Descriptor;
use deve_model::{
    BranchId, Frontier, NodeId, NodeKind, OpId, RepoId,
    json::Encode,
    wire::{self, At, Bytes, Call, ErrorCode, FrontierRef, Reply, Token, TreeRoot},
};
use deve_protocol::{
    client::{Failure, Response, fingerprint},
    parts::UploadPlan,
};
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};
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
    /// started says what is wrong. Otherwise this is what a host opens and what the user is
    /// told of, so that a link that changes meanwhile leads to no other store.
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

impl Place {
    /// The store, by its real path if it has one.
    pub fn real(&self) -> &Path {
        match &self.instance.0[..] {
            [] => &self.store,
            real => Path::new(OsStr::from_bytes(real)),
        }
    }
}

/// Reach the store's host, or start it, within `limit`. `damaged` gets whether another one
/// was about to end meanwhile because it had found the store damaged.
pub async fn start(
    place: Place,
    limit: Duration,
    damaged: &mut bool,
) -> Result<Client, launch::StartError> {
    let store = place.real().to_owned();
    let mut config = launch::Config::new(place.repo, place.instance, place.uid, limit);
    config.runtime_dir = place.runtime_dir.clone();
    let mut child = host::Config::new(store, place.repo, place.device_dir);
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
        wire::Error::FolderVersionUnsupported(_) => {
            "a newer program wrote these folder records".into()
        }
        wire::Error::FolderCorrupt(_) => {
            "the folder records cannot be read. Edits in the notebook are still available".into()
        }
        wire::Error::NoFolder(_) => "there is no such folder binding".into(),
        wire::Error::FolderAlreadyAttached(_) => {
            "a folder is attached to this store. Detach it first".into()
        }
        wire::Error::FolderInUse(_) => "this folder is in use".into(),
        wire::Error::FolderIo(wire::FolderIssue {
            deveignore_line: Some(line),
        })
        | wire::Error::NotUtf8(wire::FolderIssue {
            deveignore_line: Some(line),
        }) => {
            format!("check .deveignore line {line}")
        }
        wire::Error::FolderUnsupported(trial) => format!(
            "{} does not support {}",
            String::from_utf8_lossy(&trial.filesystem.0),
            String::from_utf8_lossy(&trial.operation.0)
        ),
        wire::Error::FolderAuthorMissing(need) => match need.device {
            Some(key) => format!(
                "The folder needs an external editor. Run deve grant --root FILE --device {} --author {}:external_editor --caps text,tree --label folder-editor",
                spelled(&key),
                need.author
                    .as_ref()
                    .map_or_else(|| "new".to_owned(), |id| spelled(id))
            ),
            None => "The grant for this folder's external editor is no longer valid".into(),
        },
        wire::Error::NeedsConfirmation(_) => {
            "review the folder records and confirm with --yes".into()
        }
        PathNotFound(at) => format!("component {} of the path names nothing", at.component),
        PathNotADirectory(at) => {
            format!("component {} of the path is below a document", at.component)
        }
        AmbiguousPath(at) => {
            let more = if at.next.is_some() { " and more" } else { "" };
            ambiguous(at.component, &(candidates(at) + more))
        }
        PageCursorInvalidAliasesChanged(_) => {
            "the names changed while they were listed: run the command again".to_owned()
        }
        error => format!("the host refused: {error}"),
    }
}

fn ambiguous(component: u32, nodes: &str) -> String {
    format!("component {component} of the path names {nodes}: go on with the ID of one of them")
}

fn candidates(at: &wire::AmbiguousDetail<'_>) -> String {
    let nodes = at.candidates.iter();
    let nodes = nodes.map(|node| format!("{} {}", spelled(&node.kind), spelled(&node.id)));
    nodes.collect::<Vec<_>>().join(", ")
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
            At::FrontierRef(register(client, &plan, heads).await?.frontier_ref)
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

/// Give the host more heads than a message names (`frontier.begin`). The plan is of these
/// heads.
async fn register(
    client: &mut Client,
    plan: &UploadPlan,
    heads: &Frontier,
) -> Result<wire::Version, CallError> {
    match client.upload(plan).await? {
        Response::Result(Reply::FrontierFinish(answer)) => match is(&answer.version, heads) {
            true => Ok(answer.version),
            false => Err(CallError::Unexpected("a reference to other heads")),
        },
        other => Err(unexpected(other)),
    }
}

/// Whether two answers are of one version.
fn same(one: &wire::Version, other: &wire::Version) -> bool {
    (one.count, one.fingerprint) == (other.count, other.fingerprint)
}

/// Whether the version is the one with these heads.
fn is(version: &wire::Version, heads: &Frontier) -> bool {
    heads.len() == version.count as usize
        && fingerprint(version.count, heads.iter()) == version.fingerprint
}

/// All heads of a version, also of one with too many to come with it: those that its
/// fingerprint was made of.
pub async fn heads(client: &mut Client, version: &wire::Version) -> Result<Frontier, CallError> {
    if let Some(heads) = &version.heads {
        return Ok(heads.iter().copied().collect());
    }
    let mut heads: Vec<OpId> = Vec::new();
    let mut page = 0;
    while heads.len() < version.count as usize {
        let call = Call::FrontierHeads(wire::FrontierHeads {
            frontier_ref: version.frontier_ref,
            page,
        });
        let before = heads.len();
        match client.call(&call).await? {
            Response::Result(Reply::FrontierHeads(answer)) => heads.extend(answer.heads.iter()),
            other => return Err(unexpected(other)),
        }
        // So the loop ends, whatever the host answers.
        if heads.len() == before {
            return Err(CallError::Unexpected("a page of heads with nothing new"));
        }
        page += 1;
    }
    let in_order = heads.is_sorted_by(|a, b| a < b);
    let heads: Frontier = heads.into_iter().collect();
    match in_order && is(version, &heads) {
        true => Ok(heads),
        false => Err(CallError::Unexpected("heads of another version")),
    }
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
    start: &mut Start<'_>,
    root: &TreeRoot,
    names: &[String],
) -> Result<wire::TreeResolveResult, CallError> {
    let call = |at, page| {
        Call::TreeResolve(wire::TreeResolve {
            branch,
            at,
            root: root.clone(),
            components: names.iter().collect(),
            page,
        })
    };
    let found = ask(
        client,
        start,
        |at| call(at, None),
        |response| match response {
            Response::Result(Reply::TreeResolve(found)) => Ok(Ok(found)),
            Response::Error(wire::Error::AmbiguousPath(found)) => Ok(Err(Several {
                component: found.component,
                nodes: candidates(&found),
                last: found.candidates.last().map(|node| node.id),
                next: found.next.clone(),
                version: found.version.clone(),
                refusal: wire::Error::AmbiguousPath(found).into(),
            })),
            other => Err(unexpected(other)),
        },
    );
    let mut several = match found.await? {
        Ok(found) => return Ok(found),
        Err(several) => several,
    };
    // Each of them may be the one that the user means (S2 §7), so people get them all. The
    // refusal's detail stays the first one's, as the host gave it to a program.
    while let Some(page) = several.next.take() {
        let call = call(again(&several.version), Some(page));
        match client.call(&call).await? {
            Response::Error(wire::Error::AmbiguousPath(more)) => {
                if more.candidates.first().map(|node| node.id) <= several.last
                    || !same(&more.version, &several.version)
                {
                    return Err(CallError::Unexpected("pages that do not fit together"));
                }
                several.nodes.push_str(", ");
                several.nodes.push_str(&candidates(&more));
                several.last = more.candidates.last().map(|node| node.id);
                several.version = more.version;
                several.next = more.next;
            }
            // The host has dropped the version. What is known by now is of use all the same.
            Response::Error(wire::Error::FrontierRefExpired(_)) => {
                several.nodes.push_str(" and more");
            }
            Response::Result(_) => {
                return Err(CallError::Unexpected("one node for an ambiguous path"));
            }
            other => return Err(unexpected(other)),
        }
    }
    several.refusal.text = ambiguous(several.component, &several.nodes);
    Err(CallError::Refused(several.refusal))
}

/// The nodes that an ambiguous path can mean, as far as they are known.
struct Several {
    component: u32,
    nodes: String,
    last: Option<NodeId>,
    next: Option<Token>,
    version: wire::Version,
    refusal: Refusal,
}

/// The node's ID, its kind if a path said it, and the version at which it was looked up. An
/// ID stays as it is given, known or not: only a path is resolved.
pub async fn node(
    client: &mut Client,
    branch: BranchId,
    start: &mut Start<'_>,
    node: &Node,
) -> Result<(NodeId, Option<NodeKind>, wire::Version), CallError> {
    let (id, root, names) = match node {
        Node::Path(root, names) => (None, root, &names[..]),
        Node::Id(id) => (Some(*id), &TreeRoot::Root, &[][..]),
    };
    let found = resolve(client, branch, start, root, names).await?;
    Ok(match id {
        Some(id) => (id, None, found.version),
        None => (found.id, Some(found.kind), found.version),
    })
}
