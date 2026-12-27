//! Failed calls and kills share this path. Neither an inode nor the
//! return value of a failed rename decides whether the swap happened.
use super::*;

fn whole(fs: &impl Files, path: &Path, file: Stat, expected: Fingerprint) -> Result<bool> {
    if file.kind != Kind::File || file.size != expected.len {
        return Ok(false);
    }
    let (seen, bytes) = fs.fingerprint(path)?;
    if seen != file {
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
            staged_in_old = whole(fs, &saved, attr, staged)?;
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
        if let Some(seen) = stat(fs, path)?
            && whole(fs, path, seen, staged)?
        {
            sync_observed(fs, path, seen)?;
            Some(seen)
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
                keep.insert(stage);
            }
            Ok(true)
        })
    })?;
    let dir = Path::new(NEW);
    for name in binding.fs.list(dir)? {
        let bytes = name.as_encoded_bytes();
        let path = dir.join(&name);
        #[cfg(target_os = "macos")]
        if let Some(token) = bytes.strip_prefix(b"held-").and_then(binding::token) {
            // Neither a prefix nor an inode by itself proves that
            // we made this link. The durable name must survive it.
            if writer
                .reader()
                .folder(|rows| Ok(rows.get::<Old>((binding.id, token))?.is_some()))?
                && let Some(original) = stat(binding.fs, &private(OLD, token))?
                && original.kind == Kind::File
                && original.links > 1
                && stat(binding.fs, &path)? == Some(original)
            {
                binding.fs.remove(&path, false)?;
            }
            continue;
        }
        if let Some(token) = binding::token(bytes) {
            if !keep.contains(&token) && stat(binding.fs, &path)?.is_some_and(single) {
                binding.fs.remove(&path, false)?;
            }
        } else if let Some(number) = bytes.strip_prefix(b"run-")
            && binding::token(number).is_some()
            && let Some(s) = stat(binding.fs, &path)?
            && single(s)
            && s.size <= 32
        {
            let (file, data) = binding.fs.read(&path, 32)?;
            if file == s && number.starts_with(&data) {
                binding.fs.remove(&path, false)?;
            }
        } else if bytes
            .strip_prefix(b"trial-")
            .and_then(binding::token)
            .is_some()
        {
            tidy_probe(binding.fs, &path, false)?;
        } else if bytes
            .strip_prefix(b"spell-")
            .and_then(binding::token)
            .is_some()
        {
            tidy_probe(binding.fs, &path, true)?;
        }
    }
    binding.fs.sync(dir, true)?;
    Ok(())
}

fn single(file: Stat) -> bool {
    file.kind == Kind::File && file.ours && file.links == 1
}

// A killed attach or spelling check can leave its own scratch
// directory. Recognise the whole set before removing any member.
fn tidy_probe(fs: &impl Files, dir: &Path, spelling: bool) -> Result<()> {
    if !stat(fs, dir)?.is_some_and(|s| s.kind == Kind::Directory && s.ours) {
        return Ok(());
    }
    let mut names = fs.list(dir)?;
    let question = if cfg!(target_os = "macos")
        && !spelling
        && let Some(i) = names.iter().position(|n| n == "question")
    {
        let Some(s) = stat(fs, &dir.join(names.swap_remove(i)))? else {
            return Ok(());
        };
        if s.kind != Kind::File || !s.ours || s.links != 2 {
            return Ok(());
        }
        Some(s)
    } else {
        None
    };
    let limit = if spelling { 1 } else { 2 };
    if names.len() > limit {
        return Ok(());
    }
    let mut matched = false;
    for name in &names {
        let path = dir.join(name);
        let Some(entry) = stat(fs, &path)? else {
            return Ok(());
        };
        if !single(entry) {
            if matched || question != Some(entry) {
                return Ok(());
            }
            matched = true;
        }
        if spelling {
            if entry.size != 0 {
                return Ok(());
            }
        } else if !matches!(name.as_encoded_bytes(), b"one" | b"two" | b"moved")
            || entry.size > 1
            || !matches!(fs.read(&path, 1)?.1.as_slice(), b"" | b"A" | b"B")
        {
            return Ok(());
        }
    }
    if question.is_some() {
        if !matched {
            return Ok(());
        }
        fs.remove(&dir.join("question"), false)?;
    }
    for name in names {
        fs.remove(&dir.join(name), false)?;
    }
    fs.sync(dir, true)?;
    match fs.remove(dir, true) {
        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        result => Ok(result?),
    }
}
