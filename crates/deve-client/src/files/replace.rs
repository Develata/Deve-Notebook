//! Publication and takeover follow the same barriers. A crash can leave
//! any subset of the unlinks visible. Until all of them are durable there
//! must be one durable file covering every predecessor, even if empty.

use super::{FileId, Temp, Window, sync};
use crate::backup::Backup;
use std::{
    fs,
    io::{self, BufWriter},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Create,
    Write { covers: bool },
    Flush,
    Publish,
    Remove(FileId),
    Barrier,
}

pub(super) fn replace(
    id: FileId,
    found: &[FileId],
    empty: bool,
    mut apply: impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    use Step::*;
    let publish = |covers| [Create, Write { covers }, Flush, Publish, Barrier];
    if !found.is_empty() {
        for step in publish(true) {
            apply(step)?;
        }
        for &old in found {
            apply(Remove(old))?;
        }
        apply(Barrier)?;
    }
    if empty {
        apply(Remove(id))?;
        apply(Barrier)?;
    } else {
        for step in publish(false) {
            apply(step)?;
        }
    }
    Ok(())
}

impl Window {
    pub(crate) fn save(&mut self, backup: &Backup) -> io::Result<()> {
        self.save_with(backup, |_| ())
    }

    pub(super) fn save_with(&mut self, backup: &Backup, after: impl FnMut(Step)) -> io::Result<()> {
        self.save_using(backup, after, fs::File::sync_all, sync)
    }

    pub(super) fn save_using(
        &mut self,
        backup: &Backup,
        mut after: impl FnMut(Step),
        flush: impl Fn(&fs::File) -> io::Result<()>,
        barrier: impl Fn(&std::path::Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let home = &self.files.0.home;
        let mut writing = None;
        replace(self.id, &self.found, backup.entries.is_empty(), |step| {
            match step {
                Step::Create => writing = Some(Temp::new(home)?),
                Step::Write { covers } => {
                    let file = &writing.as_ref().expect("created").file;
                    let names = if covers {
                        &self.takes
                    } else {
                        &Default::default()
                    };
                    backup.write_with(BufWriter::new(file), names)?;
                }
                Step::Flush => flush(&writing.as_ref().expect("written").file)?,
                Step::Publish => writing
                    .take()
                    .expect("synced")
                    .publish(self.path(self.id))?,
                Step::Remove(id) => match fs::remove_file(self.path(id)) {
                    // A retry can come after any of the unlinks.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    result => result?,
                },
                Step::Barrier => barrier(home)?,
            }
            after(step);
            Ok(())
        })?;
        self.retire();
        Ok(())
    }
}
