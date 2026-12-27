//! The two cut commits in K6 and H11, and K6's clean reopen.
//! The transaction option and the work done at open are separate facts.
//! In these disposable directories no other process writes between the
//! inspection and the open.

use super::redb_header::{self, Header};
use anyhow::{Result, ensure};
use deve_ledger::store::Store;
use deve_model::{BranchId, Target};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Reopen {
    Killed { quick: bool },
    Clean,
}

impl Reopen {
    pub(crate) fn inspect(self, db: &Path) -> Result<Header> {
        let header = redb_header::read(db)?;
        self.check(&header, db.with_file_name("ledger.sums").try_exists()?)?;
        Ok(header)
    }

    fn check(self, header: &Header, sums: bool) -> Result<()> {
        let valid = match self {
            Self::Killed { quick } => {
                header.recovery_required && header.two_phase_commit == quick && !sums
            }
            // Presence alone does not show that the table is usable.
            // Check the work on open too. D119 allows a product close
            // without publication but that would lose this control.
            // The two-phase flag reports the last commit. A normal
            // close need not preserve the killed checkpoint's setting.
            Self::Clean => !header.recovery_required && sums,
        };
        ensure!(
            valid,
            "{self:?}: recovery_required={}, two_phase_commit={}, ledger.sums={sums}",
            header.recovery_required,
            header.two_phase_commit
        );
        Ok(())
    }

    /// The witness must be a usable, nonempty fixture. For an empty
    /// database, zero callbacks would not establish a clean reopen.
    pub(crate) fn witness(self, store: &Store, callbacks: u64) -> Result<usize> {
        let heads = store.heads(Target::Tree, BranchId::MAIN)?;
        ensure!(!heads.is_empty(), "reopened store has no MAIN tree heads");
        self.check_callbacks(callbacks)?;
        Ok(heads.len())
    }

    /// D119 asks redb to check the file in full after either kill, even
    /// if the transaction recorded the allocator state. Only the clean
    /// control with a usable checksum table should skip that work.
    fn check_callbacks(self, count: u64) -> Result<()> {
        ensure!(
            (count > 0) == matches!(self, Self::Killed { .. }),
            "{self:?}: {count} full-repair callbacks"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Header, Reopen::*};

    /// The same clean, committed database with four different sidecars.
    /// All present files pass inspection. Only one passes the witness.
    #[test]
    fn clean_control_needs_more_than_the_presence_of_the_table() -> anyhow::Result<()> {
        use crate::p2d::fixture::{Stream, ingest, options};
        use deve_ledger::store::Store;
        use std::fs;

        let dir = std::env::temp_dir().join(format!("p2d-table-{}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        struct Cleanup<'a>(&'a std::path::Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(self.0);
            }
        }

        builder.create(&dir)?;
        let cleanup = Cleanup(&dir);
        let mut stream = Stream::new();
        let mut store = Store::create(&dir, &stream.descriptor, stream.pin, options(0), &|| None)?;
        assert!(Clean.witness(&store, 0).is_err());
        let grant = stream.grant();
        let doc = stream.doc(grant.id, None);
        ingest(&mut store, &[grant, doc])?;
        store.close()?;

        let full = fs::read(dir.join("ledger.sums"))?;
        let mut damaged = full.clone();
        *damaged.last_mut().unwrap() ^= 1;
        for (name, table, good) in [
            ("complete", Some(&full[..]), true),
            ("short", Some(&full[..full.len() - 1]), false),
            ("bad-trailer", Some(&damaged[..]), false),
            ("absent", None, false),
        ] {
            let path = dir.join(name);
            builder.create(&path)?;
            let db = path.join("ledger.redb");
            fs::copy(dir.join("ledger.redb"), &db)?;
            if let Some(bytes) = table {
                fs::write(path.join("ledger.sums"), bytes)?;
            }
            assert_eq!(Clean.inspect(&db).is_ok(), table.is_some(), "{name}");
            let (store, profile) = Store::metrics_open(&path, stream.pin, options(0), &|| None)?;
            assert_eq!(
                store
                    .heads(super::Target::Tree, super::BranchId::MAIN)?
                    .len(),
                1
            );
            assert_eq!(profile.repair_callbacks == 0, good, "{name}");
            assert_eq!(
                Clean.witness(&store, profile.repair_callbacks).is_ok(),
                good
            );
            store.close()?;
        }
        drop(cleanup);
        assert!(!dir.try_exists()?);
        Ok(())
    }

    #[test]
    fn commit_flags_and_repair_work_are_independent() {
        for (open, allowed) in [
            (Killed { quick: false }, &[(true, false, false)][..]),
            (Killed { quick: true }, &[(true, true, false)][..]),
            (Clean, &[(false, false, true), (false, true, true)][..]),
        ] {
            for recovery_required in [false, true] {
                for two_phase_commit in [false, true] {
                    let header = Header {
                        page_size: 4096,
                        recovery_required,
                        two_phase_commit,
                    };
                    for sums in [false, true] {
                        let flags = (recovery_required, two_phase_commit, sums);
                        assert_eq!(
                            open.check(&header, sums).is_ok(),
                            allowed.contains(&flags),
                            "{open:?}, {flags:?}"
                        );
                    }
                }
            }
        }
        for quick in [false, true] {
            assert!(Killed { quick }.check_callbacks(0).is_err());
            assert!(Killed { quick }.check_callbacks(3).is_ok());
        }
        assert!(Clean.check_callbacks(3).is_err());
        assert!(Clean.check_callbacks(0).is_ok());
    }
}
