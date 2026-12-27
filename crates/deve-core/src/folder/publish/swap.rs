use super::*;

/// The host alone owns names in old/. A collision here means the
/// premise of recovery no longer holds. Never claim the other file.
pub(in crate::folder) fn move_out(fs: &impl Files, from: &Path, to: &Path) -> Result<()> {
    match fs.rename(from, to, Move::Exclusive) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(Error::Code(Code::FolderHalted)),
        result => Ok(result?),
    }
}

fn durable(fs: &impl Files, path: &Path) -> Result<()> {
    fs.sync(Path::new(OLD), true)?;
    fs.sync(public(path)?, true)?;
    Ok(())
}

// Reversible even after a kill. Do not follow a link or descend into a
// directory that appeared between the look and the rename.
pub(super) fn reverse(fs: &impl Files, path: &Path, displaced: &Path) -> Result<()> {
    if let Some(at) = stat(fs, path)? {
        // If another directory or link arrived while this reversal was
        // waiting, leave both in place. Trading them would hide a new
        // tree on each recovery attempt.
        if at.kind != Kind::File {
            return Err(BLOCKED);
        }
        fs.rename(displaced, path, Move::Exchange)?;
    } else {
        fs.rename(displaced, path, Move::Exclusive)?;
    }
    durable(fs, path)
}

impl Staged {
    // 4 Move. Only a file that has durably left new/ may reach P.
    fn move_stage(&self, fs: &impl Files, stage: Token) -> Result<()> {
        super::move_out(fs, &private(NEW, stage), &private(OLD, stage))?;
        fs.sync(Path::new(NEW), true)?;
        fs.sync(Path::new(OLD), true)?;
        Ok(())
    }

    // 5 Swap. Return the name of what left P. An exclusive rename of S
    // distinguishes a free path from a program making another file in the gap.
    fn swap(
        &self,
        fs: &impl Files,
        strategy: Strategy,
        stage: Token,
        old: Option<Token>,
    ) -> Result<Option<Token>> {
        let path = &self.path;
        let staged = private(OLD, stage);
        let mut displaced = None;
        if self.replacing {
            // The file may have moved since Look. Re-pair before
            // creating anything at its former name.
            let now = stat(fs, path)?.ok_or(Error::Stale)?;
            if now.kind != Kind::File {
                return Err(BLOCKED);
            }
            if now.links != 1 {
                return Err(Error::Code(Code::HardLinked));
            }
            match strategy {
                Strategy::Exchange => {
                    fs.rename(&staged, path, Move::Exchange)?;
                    if fs.stat(&staged)?.kind != Kind::File {
                        reverse(fs, path, &staged)?;
                        return Err(BLOCKED);
                    }
                    return Ok(Some(stage));
                }
                Strategy::TwoRenames => {
                    let name = old.ok_or(Error::Stale)?;
                    let saved = private(OLD, name);
                    super::move_out(fs, path, &saved)?;
                    #[cfg(feature = "testkit")]
                    crate::folder::probe::at("Gap")?;
                    if fs.stat(&saved)?.kind != Kind::File {
                        reverse(fs, path, &saved)?;
                        return Err(BLOCKED);
                    }
                    durable(fs, path)?;
                    displaced = Some(name);
                }
                Strategy::ReplaceFile => return Err(BLOCKED),
            }
        }
        fs.rename(&staged, path, Move::Exclusive)?;
        Ok(displaced)
    }

    pub(super) fn install(
        self,
        fs: &impl Files,
        strategy: Strategy,
        now: Option<u64>,
    ) -> Result<Change> {
        let Some(Publish::Write {
            ref to,
            stage,
            old,
            file,
            ref version,
        }) = self.snapshot.open
        else {
            return Err(Error::Stale);
        };
        self.move_stage(fs, stage)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Move")?;
        let displaced = match self.swap(fs, strategy, stage, old) {
            Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => return Err(Error::Stale),
            result => result?,
        };
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Swap")?;
        // 6 Durable. The record advances only on this side of both syncs.
        durable(fs, &self.path)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Durable")?;
        let previous = self.snapshot.record.as_ref();
        let record = observed(previous, to, file, version.clone(), None, now);
        let mut files = Vec::new();
        if let Some(name) = displaced {
            let doc = previous
                .and_then(|r| r.doc.as_deref())
                .ok_or(Error::Stale)?;
            files.push((
                name,
                Old {
                    doc: self.snapshot.node,
                    history: doc.history.clone(),
                    expected: doc.observed,
                    also: None,
                    since: now,
                },
            ));
        }
        Ok(Change {
            before: self.snapshot,
            record: Some(record),
            open: None,
            displaced: files,
        })
    }
}
