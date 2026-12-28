//! Step 8. Only a row, one link, no remaining writer and a fresh read
//! of expected bytes can authorize removing an old file.
use super::*;
use crate::folder::jobs;
use deve_ledger::store::folder::Write;

#[derive(Debug, Clone)]
pub(in crate::folder) struct Displaced {
    pub name: Token,
    pub row: Old,
}

/// Compare successive scans across our own link and unlink. Only
/// the post-question stat may authorize a read or a deletion.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(in crate::folder) struct Sample {
    pub seen: Stat,
    pub before: Time,
    pub held: bool,
    pub digest: Option<crate::folder::Digest>,
}

impl From<Stat> for Sample {
    fn from(seen: Stat) -> Self {
        Self {
            seen,
            before: seen.ctime,
            held: false,
            digest: None,
        }
    }
}

fn question(
    fs: &impl Files,
    path: &Path,
    name: Token,
    before: Stat,
    unsupported: impl FnOnce() -> Result<()>,
) -> Result<(Option<bool>, Stat)> {
    #[cfg(target_os = "macos")]
    let answer = crate::folder::files::ask(
        fs,
        path,
        &Path::new(NEW).join(format!("held-{}", hex(&name))),
    );
    #[cfg(target_os = "linux")]
    let answer = {
        let _ = name;
        fs.open_elsewhere(path)
    };
    let held = match answer {
        Ok(held) => Some(held),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => None,
        Err(e)
            if e.kind() == io::ErrorKind::Unsupported
                || matches!(
                    e.raw_os_error(),
                    Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
                )
                || e.raw_os_error() == Some(libc::EOPNOTSUPP) =>
        {
            unsupported()?;
            None
        }
        Err(e) => return Err(e.into()),
    };
    #[cfg(target_os = "macos")]
    let file = fs.stat(path)?;
    #[cfg(target_os = "linux")]
    let file = before;
    if file.kind != Kind::File || file.id != before.id || file.links != 1 {
        return Err(Error::Stale);
    }
    Ok((held, file))
}

#[derive(Debug, Eq, PartialEq)]
pub(in crate::folder) enum Inspection {
    /// A known text, but the writer, link or grace period remains.
    Waiting { timed: bool },
    /// The scan must first enter this text (or keep unenterable bytes).
    Changed(Sample),
    /// Missing also requires a sync before forgetting the row.
    Retire(Option<Stat>),
}

impl Displaced {
    pub fn path(&self) -> PathBuf {
        private(OLD, self.name)
    }

    pub fn read(writer: &impl Writer, id: Token, name: Token) -> Result<Self> {
        let row = writer
            .reader()
            .folder(|rows| {
                let row = rows.get::<Old>((id, name))?;
                if let Some(old) = &row
                    && parked(rows.get::<Publish>((id, old.doc))?.as_ref(), name)
                {
                    return Ok(None);
                }
                Ok(row)
            })?
            .ok_or(Error::Stale)?;
        Ok(Self { name, row })
    }

    pub fn inspect(
        &self,
        fs: &impl Files,
        writer: &mut impl Writer,
        id: Token,
        folder: &mut Folder,
        now: Option<u64>,
    ) -> Result<Inspection> {
        let can_ask = folder.can_ask;
        let path = self.path();
        let Some(file) = stat(fs, &path)? else {
            return Ok(Inspection::Retire(None));
        };
        if file.kind != Kind::File {
            return Err(BLOCKED);
        }
        let single = file.links == 1;
        let before = file.ctime;
        let (open, file) = if single && can_ask {
            question(fs, &path, self.name, file, || {
                // Permission can vary by file. A missing kernel operation
                // invalidates the trial for the entire binding.
                let mut next = folder.clone();
                next.can_ask = false;
                jobs::replace(writer, id, Some(folder.clone()), next.clone(), false)?;
                *folder = next;
                Ok(())
            })?
        } else {
            (None, file)
        };
        let probed = cfg!(target_os = "macos") && single && can_ask;
        let mut sample = Sample {
            before,
            held: probed && open == Some(true),
            ..file.into()
        };
        let timed = !can_ask || (single && open.is_none());
        let elapsed = now
            .zip(self.row.since)
            .is_some_and(|(n, t)| n.saturating_sub(t) >= WAIT);
        let safe = single && open.map_or(elapsed, |held| !held);
        // A held descriptor or second name bars deletion, but does not
        // prevent us from noticing a save or taking it in after quiet.
        if file.size != self.row.expected.len
            && self.row.also.is_none_or(|f| f.len != file.size)
            && (!probed || file.size > crate::folder::intake::MAX_FILE as u64)
        {
            return Ok(Inspection::Changed(sample));
        }
        let (seen, bytes) = fs.fingerprint(&path)?;
        if seen != file {
            return Err(Error::Stale);
        }
        Ok(
            if bytes != self.row.expected && self.row.also != Some(bytes) {
                // HFS+ times can repeat. A same-size write can be
                // visible only in the bytes between two questions.
                sample.digest = probed.then_some(bytes.hash);
                Inspection::Changed(sample)
            } else if safe {
                Inspection::Retire(Some(file))
            } else {
                Inspection::Waiting { timed }
            },
        )
    }

    /// A successful probe leaves no durable extra name behind when
    /// the original is removed. The final stat and unlink stay adjacent.
    fn unlink(&self, fs: &impl Files, file: Option<Stat>, can_ask: bool) -> Result<bool> {
        #[cfg(target_os = "macos")]
        if can_ask && file.is_some() {
            fs.sync(Path::new(NEW), true)?;
        }
        let path = self.path();
        if stat(fs, &path)? != file {
            return Err(Error::Stale);
        }
        if file.is_some() {
            match crate::folder::files::remove_old(fs, &path, can_ask) {
                Err(e) if e.raw_os_error() == Some(libc::EBUSY) => return Ok(false),
                result => result?,
            }
        }
        fs.sync(Path::new(OLD), true)?;
        Ok(true)
    }

    /// Recheck even if a previous pass found no changes. The last
    /// writer can have written between that pass and closing its file.
    pub fn retire(
        &self,
        binding: &mut Bound<'_, impl Files>,
        writer: &mut impl Writer,
        now: Option<u64>,
    ) -> Result<Inspection> {
        let fs = binding.fs;
        let id = binding.id;
        if binding.row.halt.is_some() || Self::read(writer, id, self.name)?.row != self.row {
            return Err(Error::Stale);
        }
        let found = self.inspect(fs, writer, id, &mut binding.row, now)?;
        let folder = binding.row.clone();
        match &found {
            Inspection::Retire(file) => {
                if !self.unlink(fs, *file, folder.can_ask)? {
                    return Ok(Inspection::Waiting { timed: false });
                }
            }
            Inspection::Waiting { timed: true } if self.row.since.is_none() && now.is_some() => {}
            _ => return Ok(found),
        }
        let key = (id, self.name);
        let expected = self.row.clone();
        let retire = matches!(found, Inspection::Retire(_));
        jobs::local(writer, move |_, view, changes, _, _| {
            if view.get::<Folder>(id)?.as_ref() != Some(&folder)
                || view.get::<Old>(key)?.as_ref() != Some(&expected)
            {
                return Ok(Write::Skip(Err(Error::Stale)));
            }
            if retire {
                changes.remove::<Old>(key);
            } else {
                // An unavailable clock cannot count towards ten minutes.
                changes.set(
                    key,
                    &Old {
                        since: now,
                        ..expected
                    },
                )?;
            }
            Ok(Write::Rows(Ok(())))
        })?;
        Ok(found)
    }
}
