//! Failed calls and kills share this path. Neither an inode nor the
//! return value of a failed rename decides whether the swap happened.
use super::*;

fn whole(fs: &impl Files, path: &Path, file: Option<Stat>, expected: Fingerprint) -> Result<bool> {
    if !file.is_some_and(|s| s.kind == Kind::File && s.size == expected.len) {
        return Ok(false);
    }
    let (seen, bytes) = fs.fingerprint(path)?;
    if Some(seen) != file {
        return Err(Error::Stale);
    }
    Ok(bytes == expected)
}

pub(in crate::folder) fn sync_parent(fs: &impl Files, parent: &Path) -> Result<()> {
    // The parent may itself have been renamed since Open. The scan
    // supplies its paired path for a second sync before closure. Persist
    // the disappearance of the old name at the first surviving ancestor.
    let mut dir = parent;
    loop {
        match fs.sync(dir, true) {
            Ok(()) => break,
            Err(e) if e.kind() == io::ErrorKind::NotFound && dir.parent().is_some() => {
                dir = dir.parent().unwrap();
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Settle precedes pairing. An interrupted reversal of a directory or
/// symlink gets another chance. It can never become a disposable Old.
pub(in crate::folder) fn settle(fs: &impl Files, path: &Path, open: &Publish) -> Result<()> {
    let parent = public(path)?;
    fs.sync(Path::new(NEW), true)?;
    fs.sync(Path::new(OLD), true)?;
    sync_parent(fs, parent)?;
    if let Publish::Write { stage, old, .. } = open {
        for name in [Some(*stage), *old].into_iter().flatten() {
            let saved = private(OLD, name);
            if stat(fs, &saved)?.is_some_and(|s| s.kind != Kind::File) {
                swap::reverse(fs, path, &saved)?;
            }
        }
    }
    Ok(())
}

/// The scan passes the actual paired path and commits the result with
/// its moves. No paired path includes a two-rename gap.
pub(in crate::folder) fn end_open(
    fs: &impl Files,
    snapshot: Snapshot,
    path: Option<&Path>,
    now: Option<u64>,
) -> Result<Change> {
    let Some(Publish::Write {
        to,
        stage,
        old,
        file,
        version,
    }) = snapshot.open.as_ref()
    else {
        return Err(Error::Stale);
    };
    let staged = version.text;
    let mut record = snapshot.record.clone();
    let previous = record.as_ref().and_then(|r| r.doc.as_deref());
    let mut displaced = Vec::new();
    let mut staged_in_old = false;
    for name in [Some(*stage), *old].into_iter().flatten() {
        let saved = private(OLD, name);
        let Some(attr) = stat(fs, &saved)? else {
            continue;
        };
        if attr.kind != Kind::File {
            return Err(BLOCKED);
        }
        if name == *stage {
            staged_in_old = whole(fs, &saved, Some(attr), staged)?;
        }
        let mut row = Old {
            doc: snapshot.node,
            history: state::history(version.clone(), false),
            expected: staged,
            also: None,
            since: now,
        };
        if let Some(doc) = previous {
            row.history = doc.history.clone();
            row.expected = doc.observed;
            row.also = Some(staged);
        }
        displaced.push((name, row));
    }
    let present = if let Some(path) = path {
        fs.sync(public(path)?, true)?;
        let at = stat(fs, path)?;
        if whole(fs, path, at, staged)? {
            // Another program can have supplied these exact bytes.
            fs.sync(path, false)?;
            fs.sync(public(path)?, true)?;
            if stat(fs, path)? != at {
                return Err(Error::Stale);
            }
            at
        } else {
            None
        }
    } else {
        None
    };
    let shown = present.is_some() || (!staged_in_old && stat(fs, &private(NEW, *stage))?.is_none());
    if shown {
        if present.is_some() || record.is_none() {
            let mut next = observed(
                record.as_ref(),
                to,
                present.map_or(*file, |s| s.id),
                version.clone(),
                present.and_then(|s| reusable(s, now)),
                now,
            );
            if let Some(previous) = record {
                next.answer = previous.answer;
            }
            record = Some(next);
        } else if let Some(doc) = record.as_mut().and_then(|r| r.doc.as_deref_mut()) {
            // It reached P but P changed again. Do not replace the
            // observed bytes until the save is accounted for.
            state::visit(&mut doc.history, version.clone(), false);
            doc.published = now;
            doc.read = None;
        }
    }
    Ok(Change {
        before: snapshot,
        open: None,
        record,
        displaced,
    })
}

/// Names of publishes not yet settled keep their evidence. A failure of
/// one directory sync must not strand the other documents.
pub(in crate::folder) fn tidy(binding: &Bound<'_, impl Files>, writer: &impl Writer) -> Result<()> {
    if let Some(halt) = binding.row.halt {
        return Err(binding::halted(halt));
    }
    let mut keep = BTreeSet::new();
    writer.reader().folder(|rows| {
        rows.visit::<Publish>(&binding.id, |_, open| {
            if let Publish::Write { stage, .. } = open {
                keep.insert(hex(&stage));
            }
            Ok(true)
        })
    })?;
    let dir = Path::new(NEW);
    for name in binding.fs.list(dir)? {
        if !name.to_str().is_some_and(|n| keep.contains(n)) {
            let path = dir.join(&name);
            // A killed re-attach can leave a trial here. The only
            // directory made under new/ contains these three test names.
            if name
                .as_encoded_bytes()
                .strip_prefix(b"trial-")
                .and_then(binding::token)
                .is_some()
                && binding.fs.stat(&path)?.kind == Kind::Directory
            {
                for item in ["one", "two", "moved"] {
                    match binding.fs.remove(&path.join(item), false) {
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                        result => result?,
                    }
                }
                binding.fs.sync(&path, true)?;
                binding.fs.remove(&path, true)?;
            } else {
                binding.fs.remove(&path, false)?;
            }
        }
    }
    binding.fs.sync(dir, true)?;
    Ok(())
}
