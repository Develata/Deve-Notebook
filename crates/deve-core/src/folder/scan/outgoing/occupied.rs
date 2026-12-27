//! A rename of a directory cannot replace somebody else's directory.
//! Leave its unrelated children alone on both sides. An open parent
//! gives recovery both roots. A moved child either still has the
//! recorded identity at the source, or already reached the destination.
use super::*;
use crate::folder::files::Kind;
use publish::{public, stat};

pub(in crate::folder::scan) fn split<F: Files>(
    binding: &Bound<'_, F>,
    writer: &mut impl Writer,
    root: Rename,
    report: &Report,
) -> Result<()> {
    let fs = binding.fs;
    let rules = walk::rules(fs)?;
    let catalog = Catalog::load(writer.reader(), binding.id)?;
    let mut children: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for (&id, info) in &catalog.rows {
        if !info.gone {
            children.entry(info.at.parent).or_default().push(id);
        }
    }
    if stat(fs, &root.to)?.is_none_or(|v| v.kind != Kind::Directory) {
        return Err(BLOCKED);
    }
    let mut stack = vec![(root.node, root.from.clone(), root.to.clone())];
    let mut visited = BTreeSet::new();
    let mut dirs = vec![];
    while let Some((parent, from, to)) = stack.pop() {
        if !visited.insert(parent) {
            return Err(CORRUPT);
        }
        let dest = fs.stat(&to)?;
        if dest.kind != Kind::Directory {
            return Err(BLOCKED);
        }
        dirs.push((parent, dest.id));
        for &id in children.get(&parent).into_iter().flatten() {
            let info = &catalog.rows[&id];
            let src = from.join(&info.at.name);
            let dst = to.join(&info.at.name);
            let dir = info.kind == NodeKind::Dir;
            if let Some(&code) = report.problems.get(&id) {
                return Err(Error::Code(code));
            }
            if rules.ignored(&src, dir) || rules.ignored(&dst, dir) {
                return Err(Error::Code(Code::Ignored));
            }
            if info.kind == NodeKind::Dir {
                let mode = fs.stat(&to)?.mode;
                binding::directory(fs, &dst, mode)?;
                stack.push((id, src, dst));
                continue;
            }
            let target = stat(fs, &dst)?;
            let source = stat(fs, &src)?;
            if target.is_some_and(|f| f.id == info.file && f.kind == Kind::File) {
                publish::restart::sync_parent(fs, public(&src)?)?;
                fs.sync(public(&dst)?, true)?;
                continue;
            }
            let Some(file) = source else {
                continue;
            };
            if file.id != info.file || file.kind != Kind::File {
                return Err(BLOCKED);
            }
            if info.pause.is_some() {
                return Err(Error::Stale);
            }
            let at = if target.is_none() {
                info.at.clone()
            } else {
                let mut found = None;
                for proposal in proposals(id, NodeKind::Doc, &info.at.name, false) {
                    let Some(name) = spelling(fs, proposal)? else {
                        continue;
                    };
                    if !rules.ignored(&to.join(&name), false)
                        && stat(fs, &to.join(&name))?.is_none()
                    {
                        found = Some(Place { parent, name });
                        break;
                    }
                }
                found.ok_or(BLOCKED)?
            };
            let transfer = Rename {
                node: id,
                from: src,
                to: to.join(&at.name),
                via: None,
                location: Destination {
                    at,
                    chosen_for: info.chosen.clone().unwrap_or_else(|| info.at.clone()),
                },
            };
            match catalog.opens.get(&id) {
                None => transfer.start(binding, writer)?,
                Some(Publish::Rename { to, via: None }) if *to == transfer.location => {}
                Some(_) => return Err(Error::Stale),
            }
            transfer.finish(binding, writer)?;
        }
    }
    // No ledger callback is open during the potentially slow moves.
    let mut changes = Vec::with_capacity(dirs.len());
    for (node, file) in dirs {
        let mut change = Snapshot::read(writer, binding.id, node)?.change();
        let row = change.record.as_mut().ok_or(CORRUPT)?;
        row.file = file;
        if node == root.node {
            row.at = root.location.at.clone();
            row.chosen_for = Some(root.location.chosen_for.clone());
            change.open = None;
        }
        changes.push(change);
    }
    publish::restart::sync_parent(fs, public(&root.from)?)?;
    fs.sync(public(&root.to)?, true)?;
    state::commit(writer, binding.id, &binding.row, changes)
}
