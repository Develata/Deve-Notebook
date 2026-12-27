//! The reads (P7, "The commands"): the calls of each, and its answer for people. Programs
//! get the wire's own values.

use super::{
    args::{Ask, Cut, Scope},
    error::Failure,
    output::{Answer, End, Object, Output, Paper, line},
    path,
};
use crate::{
    checkout::{Export, Target},
    session::{self, CallError, Client, Node, Start, Version, pages, spelled, unexpected},
};
use deve_model::{
    BranchId, DocId, NodeId, NodeKind, SignerKey,
    json::Encode,
    wire::{self, At, Call, Empty, Reply, TreeRoot},
};
use deve_protocol::client::Response;
use std::io::{self, Write};

/// Ask the host, and write the answer. `target` is where a checkout's file goes, while the
/// `command` has time for it.
pub async fn answer(
    client: &mut Client,
    output: &mut Output<'_>,
    ask: Ask,
    target: Option<Target>,
    command: &super::Found,
) -> Answer {
    match ask {
        Ask::Folder(action) => {
            super::folder::control(client, output, action, target, command).await
        }
        Ask::RepoStatus => repo_status(client, output).await,
        Ask::FolderStatus => super::folder::status(client, output).await,
        Ask::FolderForget(id, yes) => super::folder::forget(client, output, id, yes, command).await,
        Ask::TreeList(cut, node) => tree_list(client, output, &cut, &node).await,
        Ask::TreeResolve(cut, root, names) => {
            tree_resolve(client, output, &cut, &root, &names).await
        }
        Ask::View(cut, scope) => view(client, output, &cut, &scope).await,
        Ask::Checkout(cut, scope, _) => {
            let target = target.as_ref().map(|target| (target, command));
            checkout(client, output, &cut, &scope, target).await
        }
        Ask::History {
            cut,
            node,
            author,
            intent,
        } => {
            // The wire leaves the member out when there is nothing to filter by.
            let given = author.is_some() || intent.is_some();
            let filter = given.then_some(wire::HistoryFilter { author, intent });
            history(client, output, &cut, &node, filter).await
        }
        Ask::AnchorList(cut, name) => anchor_list(client, output, &cut, name.as_deref()).await,
        Ask::BranchList => branch_list(client, output).await,
        Ask::BranchResolve(name) => branch_resolve(client, output, name).await,
        Ask::IdentityGrants(at, grantee) => identity_grants(client, output, &at, grantee).await,
    }
}

/// A version as `--at` takes it.
pub(super) fn version(version: &wire::Version) -> String {
    match &version.heads {
        Some(heads) => {
            let heads: Vec<_> = heads.iter().map(|head| spelled(head)).collect();
            format!("heads:{}", heads.join(","))
        }
        // The host holds it for a while.
        None => format!("ref:{}", spelled(&version.frontier_ref)),
    }
}

/// The branch and the version of a command.
async fn place<'c>(client: &mut Client, cut: &'c Cut) -> Result<(BranchId, Start<'c>), CallError> {
    let branch = session::branch(client, &cut.branch).await?;
    Ok((branch, Start::of(client, &cut.at).await?))
}

/// A node to read.
struct Found<'c> {
    id: NodeId,
    /// Its kind, if a path said it: no method looks up an ID.
    kind: Option<NodeKind>,
    start: Start<'c>,
    /// The tree's version, if a path was looked up in it.
    tree: Option<wire::Version>,
}

/// The node, and the version at which a path leads to it (S2 §7).
async fn find<'c>(
    client: &mut Client,
    branch: BranchId,
    mut start: Start<'c>,
    node: &Node,
) -> Result<Found<'c>, CallError> {
    let (id, kind, tree) = match node {
        Node::Id(id) => (*id, None, None),
        Node::Path(root, names) if names.is_empty() => (top(root), Some(NodeKind::Dir), None),
        Node::Path(root, names) => {
            let found = session::resolve(client, branch, &mut start, root, names).await?;
            (found.id, Some(found.kind), Some(found.version))
        }
    };
    Ok(Found {
        id,
        kind,
        start,
        tree,
    })
}

pub(super) fn top(root: &TreeRoot) -> NodeId {
    match root {
        TreeRoot::Root => NodeId::ROOT,
        TreeRoot::Trash => NodeId::TRASH,
    }
}

/// A document, and the version at which a path leads to it.
pub(super) async fn document<'c>(
    client: &mut Client,
    branch: BranchId,
    mut start: Start<'c>,
    node: &Node,
) -> Result<(DocId, Start<'c>), End> {
    loop {
        let found = find(client, branch, start, node).await?;
        if found.kind == Some(NodeKind::Dir) {
            return Err(Failure::not_a_document().into());
        }
        start = found.start;
        // A version that the user named holds the document too.
        let Some(tree) = found.tree.filter(|_| matches!(start.at, At::Tip)) else {
            return Ok((found.id, start));
        };
        // The newest tree has no texts in it, and the document's own version has both. It is
        // of the same tree if that is still the newest after it, since a ledger only grows.
        let version = text_version(client, branch, &mut start, found.id).await?;
        let now = session::resolve(client, branch, &mut start, &TreeRoot::Root, &[]).await?;
        if now.version.fingerprint == tree.fingerprint {
            start.fixed = Some(version);
            return Ok((found.id, start));
        }
        // Somebody changed the tree in this moment, perhaps on the path.
    }
}

/// The version of a document at `start`, with all its heads. The answer's text goes, and the
/// host keeps the view for the read that follows.
pub(super) async fn text_version(
    client: &mut Client,
    branch: BranchId,
    start: &mut Start<'_>,
    doc: DocId,
) -> Result<wire::Version, CallError> {
    let call = |at| {
        Call::ViewGet(wire::ViewGet {
            branch,
            at,
            scope: wire::Scope::Doc(doc),
            page: None,
        })
    };
    let version = session::ask(client, start, call, |response| match response {
        Response::Result(Reply::ViewGet(page)) => Ok(page.version),
        other => Err(unexpected(other)),
    });
    version.await
}

/// A page that the session gives for another call.
fn other() -> End {
    CallError::Unexpected("the reply of another method").into()
}

async fn repo_status(client: &mut Client, output: &mut Output<'_>) -> Answer {
    let status = match client
        .call(&Call::RepoStatus(Empty {}))
        .await
        .map_err(CallError::from)?
    {
        Response::Result(Reply::RepoStatus(status)) => status,
        other => return Err(unexpected(other).into()),
    };
    output.people(|out| {
        let state = match status.state {
            wire::RepoState::Initialized => "initialized",
            wire::RepoState::Uninitialized => "uninitialized",
        };
        writeln!(
            out,
            "repo: {}\ninstance: {}\nstate: {state}\nreadable_versions: {:?}",
            spelled(&status.repo),
            line(&String::from_utf8_lossy(&status.instance.0)),
            status.readable_versions
        )
    })?;
    super::folder::summary(client, output).await?;
    Ok(Some(Box::new(status)))
}

async fn tree_resolve(
    client: &mut Client,
    output: &mut Output<'_>,
    cut: &Cut,
    root: &TreeRoot,
    names: &[String],
) -> Answer {
    let (branch, mut start) = place(client, cut).await?;
    let found = session::resolve(client, branch, &mut start, root, names).await?;
    output.people(|out| {
        writeln!(
            out,
            "version: {}\nid: {}\nkind: {}",
            version(&found.version),
            spelled(&found.id),
            spelled(&found.kind)
        )
    })?;
    Ok(Some(Box::new(found)))
}

/// How a node in this directory is named on the command line. Below an ID there is no
/// path, so only its own ID names it.
fn named(directory: &Node, name: &str) -> String {
    let (root, names) = match directory {
        Node::Path(root, names) => (root, &names[..]),
        Node::Id(NodeId::ROOT) => (&TreeRoot::Root, &[][..]),
        Node::Id(NodeId::TRASH) => (&TreeRoot::Trash, &[][..]),
        Node::Id(_) => return path::printed([name])[1..].to_owned(),
    };
    let names = names.iter().map(String::as_str).chain([name]);
    let trash = match root {
        TreeRoot::Root => "",
        TreeRoot::Trash => "--trash ",
    };
    format!("{trash}--path-encoded '{}'", path::printed(names))
}

/// A child of a directory, for people. It waits for the one after it: only then is it known
/// whether another one has its name, since those come together.
struct Child {
    kind: String,
    id: String,
    name: String,
    shared: bool,
}

impl Child {
    /// A name that several have leads to none of them, so the ID is the way to it.
    fn show(&self, out: &mut Paper<'_>, directory: &Node) -> io::Result<()> {
        let Self { kind, id, name, .. } = self;
        match self.shared {
            true => writeln!(
                out,
                "{kind} {id} {} --id {id}",
                &path::printed([name.as_str()])[1..]
            ),
            false => writeln!(out, "{kind} {id} {}", named(directory, name)),
        }
    }
}

async fn tree_list(client: &mut Client, output: &mut Output<'_>, cut: &Cut, node: &Node) -> Answer {
    let (branch, start) = place(client, cut).await?;
    let mut found = find(client, branch, start, node).await?;
    if found.kind == Some(NodeKind::Doc) {
        return Err(Failure::not_a_directory().into());
    }
    if let Some(tree) = found.tree.take() {
        // The tree's own version is most often narrow enough for a message to name, also
        // where the user's is not.
        if !matches!(found.start.at, At::Tip) {
            found.start.at = session::again(&tree);
        }
        found.start.fixed = Some(tree);
    }
    let parent = found.id;
    let call = |at, page| {
        Call::TreeList(wire::TreeList {
            branch,
            at,
            parent,
            page,
        })
    };
    let mut first = true;
    let mut held: Option<Child> = None;
    pages(client, found.start, call, |reply| {
        let Reply::TreeList(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            head(out, &mut first, &page.version)?;
            for row in &page.nodes {
                let shared = held.as_ref().is_some_and(|last| last.name == *row.name);
                let child = Child {
                    kind: spelled(&row.kind),
                    id: spelled(&row.id),
                    name: row.name.to_string(),
                    shared,
                };
                if let Some(mut last) = held.replace(child) {
                    last.shared |= shared;
                    last.show(out, node)?;
                }
            }
            Ok(())
        })
    })
    .await?;
    output.people(|out| held.map_or(Ok(()), |last| last.show(out, node)))?;
    Ok(None)
}

/// The version of a listing, once.
fn head(out: &mut Paper<'_>, first: &mut bool, at: &wire::Version) -> io::Result<()> {
    if std::mem::take(first) {
        writeln!(out, "version: {}", version(at))?;
    }
    Ok(())
}

/// Nodes in no order of their paths.
fn nodes(out: &mut Paper<'_>, nodes: &[wire::Node<'_>]) -> io::Result<()> {
    for node in nodes {
        writeln!(
            out,
            "{} {} in {} {}",
            spelled(&node.kind),
            spelled(&node.id),
            spelled(&node.parent),
            &path::printed([&*node.name])[1..]
        )?;
    }
    Ok(())
}

/// What is read, and where.
async fn wire_scope<'c>(
    client: &mut Client,
    branch: BranchId,
    start: Start<'c>,
    scope: &Scope,
) -> Result<(wire::Scope, Start<'c>), End> {
    Ok(match scope {
        Scope::Node(node) => {
            let (doc, start) = document(client, branch, start, node).await?;
            (wire::Scope::Doc(doc), start)
        }
        Scope::Tree => (wire::Scope::Tree, start),
        Scope::Repository => (wire::Scope::Repository, start),
    })
}

async fn view(client: &mut Client, output: &mut Output<'_>, cut: &Cut, scope: &Scope) -> Answer {
    let (branch, start) = place(client, cut).await?;
    let (scope, start) = wire_scope(client, branch, start, scope).await?;
    let call = |at, page| {
        Call::ViewGet(wire::ViewGet {
            branch,
            at,
            scope: scope.clone(),
            page,
        })
    };
    let one = matches!(scope, wire::Scope::Doc(_));
    let mut first = true;
    let mut open = None;
    pages(client, start, call, |reply| {
        let Reply::ViewGet(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            head(out, &mut first, &page.version)?;
            for part in &page.parts {
                match part {
                    wire::ViewPart::Tree(part) => nodes(out, part)?,
                    wire::ViewPart::Doc(part) => {
                        if open != Some(part.doc) {
                            open = Some(part.doc);
                            match one {
                                true => writeln!(out)?,
                                false => writeln!(out, "\ndoc {}\n", spelled(&part.doc))?,
                            }
                        }
                        out.content(&part.text)?;
                    }
                }
            }
            Ok(())
        })
    })
    .await?;
    Ok(None)
}

/// What programs get when a checkout went to a file.
struct Exported(wire::Version);

impl Encode for Exported {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(Object::new().put("version", &self.0).end().as_bytes())
    }
}

async fn checkout(
    client: &mut Client,
    output: &mut Output<'_>,
    cut: &Cut,
    scope: &Scope,
    target: Option<(&Target, &super::Found)>,
) -> Answer {
    let (branch, start) = place(client, cut).await?;
    let (scope, mut start) = wire_scope(client, branch, start, scope).await?;
    let lines = !matches!(scope, wire::Scope::Doc(_));
    let mut draft = target.map(|(target, _)| target.begin()).transpose()?;
    // Programs get the pages, and people the bytes that a file would get.
    let paged = draft.is_none() && output.is_json();
    let mut put = |output: &mut Output<'_>, text: &str| match &mut draft {
        Some(draft) => Ok(draft.write(text)?),
        None => output.people(|out| match lines {
            true => out.json(text),
            false => out.content(text),
        }),
    };
    let mut export = Export::Text;
    let all;
    if lines {
        // An export in lines starts with every head of its version, so those come first.
        let version = whole(client, branch, &mut start, &scope).await?;
        all = match start.known(&version) {
            Some(known) => known.clone(),
            None => session::heads(client, &version).await?,
        };
        if !paged {
            let put = &mut |text: &str| put(output, text);
            export = Export::lines(&all, &version.fingerprint, put)?;
        }
        start = Start {
            at: session::again(&version),
            heads: Some(&all),
            fixed: Some(version),
        };
    }
    let call = |at, page| {
        Call::ViewCheckout(wire::ViewCheckout {
            branch,
            at,
            scope: scope.clone(),
            page,
        })
    };
    let mut exported = None;
    pages(client, start, call, |reply| {
        let Reply::ViewCheckout(page) = reply else {
            return Err(other());
        };
        // The last page's: the host may have dropped the reference of an earlier one.
        exported = Some(page.version.clone());
        if paged {
            return output.page(page, |_| Ok(()));
        }
        let put = &mut |text: &str| put(output, text);
        page.parts
            .iter()
            .try_for_each(|part| export.part(part, put))
    })
    .await?;
    if !paged {
        export.end(&mut |text: &str| put(output, text))?;
    }
    let Some((draft, (_, command))) = draft.zip(target) else {
        return Ok(None);
    };
    let exported = exported.expect("a read has a page");
    draft.publish(|| command.in_time().map_err(End::from))?;
    output.people(|out| writeln!(out, "version: {}", version(&exported)))?;
    Ok(Some(Box::new(Exported(exported))))
}

/// The version of the tree, or of the tree with every document.
pub(super) async fn whole(
    client: &mut Client,
    branch: BranchId,
    start: &mut Start<'_>,
    scope: &wire::Scope,
) -> Result<wire::Version, CallError> {
    if matches!(scope, wire::Scope::Tree) {
        let found = session::resolve(client, branch, start, &TreeRoot::Root, &[]).await?;
        return Ok(found.version);
    }
    let call = |at| {
        Call::ViewInclusion(wire::ViewInclusion {
            branch,
            at,
            ops: Vec::new(),
        })
    };
    let version = session::ask(client, start, call, |response| match response {
        Response::Result(Reply::ViewInclusion(answer)) => Ok(answer.version),
        other => Err(unexpected(other)),
    });
    version.await
}

/// Milliseconds since 1970 as a time that people read, in UTC.
pub(super) fn utc(ms: u64) -> String {
    let (days, ms) = (ms / 86_400_000, ms % 86_400_000);
    // Howard Hinnant's `civil_from_days`, for days from 1970 on: eras of 400 years that
    // start on the first of March, so that a leap day is the last of its year.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, year) = match month < 10 {
        true => (month + 3, era * 400 + year),
        false => (month - 9, era * 400 + year + 1),
    };
    let (seconds, ms) = (ms / 1000, ms % 1000);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("{year:04}-{month:02}-{date:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

async fn history(
    client: &mut Client,
    output: &mut Output<'_>,
    cut: &Cut,
    node: &Node,
    filter: Option<wire::HistoryFilter>,
) -> Answer {
    let (branch, start) = place(client, cut).await?;
    let (doc, start) = document(client, branch, start, node).await?;
    let call = |at, page| {
        Call::HistoryList(wire::HistoryList {
            branch,
            at,
            doc,
            filter: filter.clone(),
            page,
        })
    };
    let mut first = true;
    // Whether the last fragment left its row open.
    let mut open = false;
    pages(client, start, call, |reply| {
        let Reply::HistoryList(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            head(out, &mut first, &page.version)?;
            for row in &page.rows {
                history_row(out, row, open)?;
                open = row.more;
            }
            Ok(())
        })
    })
    .await?;
    Ok(None)
}

/// A row, or what a fragment adds to it.
fn history_row(out: &mut Paper<'_>, row: &wire::HistoryRow<'_>, open: bool) -> io::Result<()> {
    use wire::HistoryPayload::{Delete, Insert, Revert, Undo};
    if !open {
        let what = match &row.payload {
            Insert(insert) => format!("insert at {}", insert.pos),
            Delete(delete) => format!("delete {} at {}", delete.len, delete.pos),
            Undo(undo) => format!(
                "undo {} of {}",
                spelled(&undo.target_intent),
                spelled(&undo.target_author)
            ),
            Revert(_) => "revert".to_owned(),
        };
        let when = row.received_ms_local.map_or_else(|| "-".to_owned(), utc);
        writeln!(
            out,
            "{} {what}\n  author {} intent {} received {when}",
            spelled(&row.op_id),
            spelled(&row.author),
            spelled(&row.intent)
        )?;
        if matches!(row.payload, Insert(_)) {
            write!(out, "  ")?;
        }
    }
    match &row.payload {
        Insert(insert) => {
            // In one line, so that a row cannot look like another.
            write!(out, "{}", line(&insert.text))?;
            if !row.more {
                writeln!(out)?;
            }
        }
        Revert(revert) => {
            for target in revert.targets.iter() {
                writeln!(out, "  of {}", spelled(target))?;
            }
        }
        Delete(_) | Undo(_) => {}
    }
    Ok(())
}

async fn anchor_list(
    client: &mut Client,
    output: &mut Output<'_>,
    cut: &Cut,
    name: Option<&str>,
) -> Answer {
    let (branch, start) = place(client, cut).await?;
    let call = |at, page| {
        Call::AnchorList(wire::AnchorList {
            branch,
            at,
            name: name.map(Into::into),
            page,
        })
    };
    let mut first = true;
    pages(client, start, call, |reply| {
        let Reply::AnchorList(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            head(out, &mut first, &page.version)?;
            for anchor in &page.anchors {
                writeln!(
                    out,
                    "anchor:{} {}\n  at {}",
                    spelled(&anchor.id),
                    line(&anchor.name),
                    version(&anchor.frontier)
                )?;
                if !anchor.message.is_empty() {
                    writeln!(out, "  {}", line(&anchor.message))?;
                }
            }
            Ok(())
        })
    })
    .await?;
    Ok(None)
}

async fn branch_list(client: &mut Client, output: &mut Output<'_>) -> Answer {
    let call = |_, page| Call::BranchAliasList(wire::BranchAliasList { page });
    let mut open = false;
    // The names have no versions.
    pages(client, At::Tip.into(), call, |reply| {
        let Reply::BranchAliasList(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            for row in &page.aliases {
                if !open {
                    write!(out, "{} ", spelled(&row.branch))?;
                }
                write!(out, "{}", line(&row.name))?;
                open = row.more;
                if !open {
                    writeln!(out)?;
                }
            }
            Ok(())
        })
    })
    .await?;
    Ok(None)
}

async fn branch_resolve(client: &mut Client, output: &mut Output<'_>, name: String) -> Answer {
    let branch = session::branch(client, &session::Branch::Alias(name)).await?;
    output.people(|out| writeln!(out, "id: {}", spelled(&branch)))?;
    Ok(Some(Box::new(wire::BranchAliasResolveResult {
        branch: Some(branch),
    })))
}

async fn identity_grants(
    client: &mut Client,
    output: &mut Output<'_>,
    named: &Version,
    grantee: Option<SignerKey>,
) -> Answer {
    let start = Start::of(client, named).await?;
    let call = |at, page| Call::IdentityGrants(wire::IdentityGrants { at, grantee, page });
    let mut first = true;
    let mut open = false;
    pages(client, start, call, |reply| {
        let Reply::IdentityGrants(page) = reply else {
            return Err(other());
        };
        output.page(page, |out| {
            if first {
                head(out, &mut first, &page.version)?;
                writeln!(out, "governance: {}", version(&page.governance))?;
            }
            for row in &page.rows {
                grant_row(out, row, open)?;
                open = row.more;
            }
            Ok(())
        })
    })
    .await?;
    Ok(None)
}

/// A row, or what a fragment adds to it.
fn grant_row(out: &mut Paper<'_>, row: &wire::GrantRow<'_>, open: bool) -> io::Result<()> {
    let grant = match &row.payload {
        wire::GrantPayload::Grant(grant) => grant,
        wire::GrantPayload::Revocation(revocation) if !open => {
            return writeln!(
                out,
                "{} revokes {} {}",
                spelled(&row.op_id),
                spelled(&revocation.grant),
                spelled(&revocation.reason)
            );
        }
        wire::GrantPayload::Revocation(_) => return Ok(()),
    };
    if !open {
        writeln!(
            out,
            "{} grants {} {}\n  main {} caps {:#06x} lease_term {}",
            spelled(&row.op_id),
            spelled(&grant.grantee),
            line(&grant.label),
            grant.main,
            grant.caps,
            grant.lease_term
        )?;
    }
    for author in &grant.authors {
        writeln!(
            out,
            "  author {} {} {}",
            spelled(&author.actor),
            spelled(&author.kind),
            line(&author.label)
        )?;
    }
    match &grant.proposals {
        wire::ProposalScope::None => {}
        wire::ProposalScope::Any if open => {}
        wire::ProposalScope::Any => writeln!(out, "  every proposal branch")?,
        wire::ProposalScope::List(branches) => {
            for branch in branches {
                writeln!(out, "  proposal branch {}", spelled(branch))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_for_people() {
        for (ms, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (951_868_800_000, "2000-03-01T00:00:00.000Z"),
            (1_703_980_799_999, "2023-12-30T23:59:59.999Z"),
            (1_798_675_200_000, "2026-12-31T00:00:00.000Z"),
            (4_107_542_399_000, "2100-02-28T23:59:59.000Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
        ] {
            assert_eq!(utc(ms), text);
        }
        // Nothing overflows.
        assert!(utc(u64::MAX).ends_with('Z'));
    }

    #[test]
    fn a_node_is_named_as_the_command_line_takes_it() {
        let below = |root, names: &[&str]| {
            Node::Path(root, names.iter().map(|&name| name.to_owned()).collect())
        };
        for (directory, text) in [
            (below(TreeRoot::Root, &[]), "--path-encoded '/a%0A%27b'"),
            (
                below(TreeRoot::Root, &["x y"]),
                "--path-encoded '/x%20y/a%0A%27b'",
            ),
            (
                below(TreeRoot::Trash, &[]),
                "--trash --path-encoded '/a%0A%27b'",
            ),
            (Node::Id(NodeId::ROOT), "--path-encoded '/a%0A%27b'"),
            (
                Node::Id(NodeId::TRASH),
                "--trash --path-encoded '/a%0A%27b'",
            ),
            (Node::Id(NodeId::from_u64(7)), "a%0A%27b"),
        ] {
            assert_eq!(named(&directory, "a\n'b"), text);
        }
    }
}
