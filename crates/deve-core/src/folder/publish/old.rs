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

#[derive(Debug, Eq, PartialEq)]
pub(in crate::folder) enum Inspection {
    /// A known text, but the writer, link or grace period remains.
    Waiting { timed: bool },
    /// The scan must first enter this text (or keep unenterable bytes).
    Changed(Stat),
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

    pub fn inspect(&self, fs: &impl Files, can_ask: bool, now: Option<u64>) -> Result<Inspection> {
        let path = self.path();
        let Some(file) = stat(fs, &path)? else {
            return Ok(Inspection::Retire(None));
        };
        if file.kind != Kind::File {
            return Err(BLOCKED);
        }
        let single = file.links == 1;
        let open = if single && can_ask {
            fs.open_elsewhere(&path).ok()
        } else {
            None
        };
        let timed = !can_ask || (single && open.is_none());
        let elapsed = now
            .zip(self.row.since)
            .is_some_and(|(n, t)| n.saturating_sub(t) >= WAIT);
        let safe = single && open.map_or(elapsed, |held| !held);
        // A held descriptor or second name bars deletion, but does not
        // prevent us from noticing a save or taking it in after quiet.
        if file.size != self.row.expected.len && self.row.also.is_none_or(|f| f.len != file.size) {
            return Ok(Inspection::Changed(file));
        }
        let (seen, bytes) = fs.fingerprint(&path)?;
        if seen != file {
            return Err(Error::Stale);
        }
        Ok(
            if bytes != self.row.expected && self.row.also != Some(bytes) {
                Inspection::Changed(file)
            } else if safe {
                Inspection::Retire(Some(file))
            } else {
                Inspection::Waiting { timed }
            },
        )
    }

    /// Recheck even if a previous pass found no changes. The last
    /// writer can have written between that pass and closing its file.
    pub fn retire(
        &self,
        binding: &Bound<'_, impl Files>,
        writer: &mut impl Writer,
        now: Option<u64>,
    ) -> Result<Inspection> {
        let fs = binding.fs;
        let id = binding.id;
        let folder = binding.row.clone();
        if folder.halt.is_some() || Self::read(writer, id, self.name)?.row != self.row {
            return Err(Error::Stale);
        }
        let found = self.inspect(fs, folder.can_ask, now)?;
        match &found {
            Inspection::Retire(file) => {
                let path = self.path();
                if stat(fs, &path)? != *file {
                    return Err(Error::Stale);
                }
                if file.is_some() {
                    match fs.remove(&path, false) {
                        Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                            return Ok(Inspection::Waiting { timed: false });
                        }
                        result => result?,
                    }
                }
                fs.sync(Path::new(OLD), true)?;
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
