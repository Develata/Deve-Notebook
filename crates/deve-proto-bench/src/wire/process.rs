//! The store copy, the device key and the host process of one run.

use crate::spike2::{
    corpus::{SetupMeta, client, sha256_file},
    ids::{Repo, Writer},
};
use anyhow::{Context, Result, ensure};
use deve_model::{OpId, RepoId, json::Encode, wire::Bytes};
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::ledger_copy::copy as copy_ledger;

/// The part of the setup record the driver reads.
#[derive(Deserialize)]
pub(super) struct Setup {
    pub meta: SetupMeta,
    /// The cold documents.
    pub cold: Vec<[u8; 32]>,
    /// Each import's final text, by its trace's name.
    pub oracles: Vec<(String, String)>,
    audit: serde_json::Value,
}

impl Setup {
    /// The pristine store's digest, as setup recorded it.
    pub fn audit_db_sha256(&self) -> Result<String> {
        let digest = self.audit["setup"]["db_sha256"].as_str();
        Ok(digest
            .context("the setup record has no store digest")?
            .to_string())
    }
}

pub(super) fn setup(corpus: &Path) -> Result<Setup> {
    let path = corpus.join("ledger-setup.json");
    let file = fs::File::open(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_json::from_reader(std::io::BufReader::new(file))?)
}

/// The host's device and author: the corpus's first person, which holds a
/// grant. Every client of a run writes as this author, since a command is
/// signed by the host (D103).
pub(super) fn host_writer(meta: &SetupMeta) -> Result<Writer> {
    let person = meta.people.first().context("the corpus has no person")?;
    Ok(client(meta.params.seed, &person.label, OpId([0; 32])))
}

/// The directories of one run.
pub(super) struct Layout {
    pub store: PathBuf,
    pub device: PathBuf,
    pub runtime: PathBuf,
}

impl Layout {
    pub fn at(work: &Path) -> Self {
        Self {
            store: work.join("store"),
            device: work.join("device"),
            runtime: work.join("run"),
        }
    }

    /// The store's directory as the host names itself to its clients.
    pub fn instance(&self) -> Result<Vec<u8>> {
        use std::os::unix::ffi::OsStrExt;
        Ok(self
            .store
            .canonicalize()
            .context("the store directory")?
            .as_os_str()
            .as_bytes()
            .to_vec())
    }

    /// The same store and device key in `work`, which must not exist.
    pub fn copy_to(&self, work: &Path) -> Result<Self> {
        let copy = Self::at(work);
        copy.create(work)?;
        let from = self.store.join("ledger.redb");
        copy_ledger(&from, &copy.store.join("ledger.redb"))
            .with_context(|| format!("copying {}", from.display()))?;
        let device = self.device.join("device.key");
        fs::copy(&device, copy.device.join("device.key"))
            .with_context(|| format!("copying {}", device.display()))?;
        Ok(copy)
    }

    /// The private directories of a run.
    fn create(&self, work: &Path) -> Result<()> {
        let mut private = fs::DirBuilder::new();
        private.mode(0o700);
        private
            .create(work)
            .with_context(|| format!("creating {}", work.display()))?;
        for dir in [&self.store, &self.device, &self.runtime] {
            private.create(dir)?;
        }
        Ok(())
    }

    /// The host's socket, once it is there.
    pub fn socket(&self) -> Option<PathBuf> {
        fs::read_dir(&self.runtime)
            .ok()?
            .flatten()
            .find(|e| e.file_type().is_ok_and(|t| t.is_socket()))
            .map(|e| e.path())
    }

    /// The host's socket, once it has made it.
    pub fn await_socket(&self, host: &mut Host) -> Result<PathBuf> {
        let ready_by = Instant::now() + Duration::from_secs(600);
        loop {
            host.running()?;
            if let Some(socket) = self.socket() {
                return Ok(socket);
            }
            ensure!(Instant::now() < ready_by, "the host made no socket");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// `work`, which must not exist: a copy of the pristine store, checked against
/// the setup record, the host's device key and its runtime directory.
pub(super) fn prepare(corpus: &Path, work: &Path) -> Result<()> {
    prepare_input(&setup(corpus)?, corpus, work, None).map(|_| ())
}

/// Validate the corpus even when an earlier run provides the actual input.
/// Copy exactly one ledger to a new file. Return the digest of that copy.
pub(super) fn prepare_input(
    setup: &Setup,
    corpus: &Path,
    work: &Path,
    from: Option<&Path>,
) -> Result<String> {
    let layout = Layout::at(work);
    layout.create(work)?;
    let pristine = corpus.join("ledger.redb");
    let mut expected = setup.audit_db_sha256()?;
    let source = if let Some(from) = from {
        ensure!(
            expected == sha256_file(&pristine)?,
            "the store differs from the setup record"
        );
        let source = Layout::at(from).store.join("ledger.redb");
        expected = sha256_file(&source)?;
        source
    } else {
        pristine
    };
    let db = layout.store.join("ledger.redb");
    copy_ledger(&source, &db).with_context(|| format!("copying {}", source.display()))?;
    ensure!(
        expected == sha256_file(&db)?,
        "the store copy differs from what it was copied from"
    );
    let pem = device_key_pem(&host_writer(&setup.meta)?.device.seed);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(layout.device.join("device.key"))?
        .write_all(pem.as_bytes())?;
    // The repository a runner pins when it starts the host itself.
    println!("{}", pin(Repo::from_seed(setup.meta.params.seed).id));
    Ok(expected)
}

/// A repository's id as `deve host --repo` takes it.
fn pin(repo: RepoId) -> String {
    repo.0.iter().map(|b| format!("{b:02x}")).collect()
}

/// PKCS#8 version 1 of an Ed25519 seed (RFC 8410), as PEM. The DER before the
/// seed is fixed, and 48 bytes are one line of base64.
fn device_key_pem(seed: &[u8; 32]) -> String {
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(seed);
    let quoted = Bytes(der).to_json();
    format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        quoted.trim_matches('"')
    )
}

/// What the host holds in memory.
#[derive(Clone, Copy, Default)]
pub(super) struct Memory {
    pub resident: u64,
    /// The kernel's own high-water mark, where it keeps one.
    pub high_water: Option<u64>,
}

/// The host of one run: one the driver started, or one it was pointed at.
pub(super) enum Host {
    Spawned(Child),
    Attached(u32),
}

impl Host {
    /// `cpus`, a list `taskset -c` takes, holds the host to those CPUs: Linux
    /// only. `taskset` becomes the host, so the process stays the same one.
    pub fn spawn(
        binary: &Path,
        cpus: Option<&str>,
        layout: &Layout,
        repo: RepoId,
        log: &Path,
    ) -> Result<Self> {
        let log = fs::File::create(log)?;
        let mut command = match cpus {
            Some(cpus) => {
                let mut taskset = Command::new("taskset");
                taskset.args(["-c", cpus]).arg(binary);
                taskset
            }
            None => Command::new(binary),
        };
        let child = command
            .arg("host")
            // The measured case (D159), whatever this machine has.
            .args(["--memory", "512MB"])
            .arg("--store")
            .arg(&layout.store)
            .args(["--repo", &pin(repo)])
            .arg("--device-dir")
            .arg(&layout.device)
            .arg("--runtime-dir")
            .arg(&layout.runtime)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .with_context(|| format!("starting {}", binary.display()))?;
        Ok(Self::Spawned(child))
    }

    pub fn pid(&self) -> u32 {
        match self {
            Self::Spawned(child) => child.id(),
            Self::Attached(pid) => *pid,
        }
    }

    /// Whether a host the driver started is still running.
    pub fn running(&mut self) -> Result<()> {
        if let Self::Spawned(child) = self
            && let Some(status) = child.try_wait()?
        {
            anyhow::bail!("the host ended: {status}");
        }
        Ok(())
    }

    pub fn memory(&self) -> Option<Memory> {
        let pid = self.pid();
        if cfg!(target_os = "linux") {
            let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            let field = |name: &str| {
                let line = status.lines().find_map(|l| l.strip_prefix(name))?;
                Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
            };
            Some(Memory {
                resident: field("VmRSS:")?,
                high_water: field("VmHWM:"),
            })
        } else {
            let out = Command::new("ps")
                .args(["-o", "rss=", "-p", &pid.to_string()])
                .output()
                .ok()?;
            let kib: u64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
            Some(Memory {
                resident: kib * 1024,
                high_water: None,
            })
        }
    }

    /// Ends a host the driver started, as a user would: `SIGTERM`, and a clean
    /// exit. An attached host is its runner's to stop.
    pub fn stop(&mut self) -> Result<()> {
        let Self::Spawned(child) = self else {
            return Ok(());
        };
        ensure!(
            Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status()?
                .success(),
            "signalling the host"
        );
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "the host ended: {status}");
                return Ok(());
            }
            ensure!(Instant::now() < end, "the host did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Self::Spawned(child) = self {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_key_file_is_pkcs8_of_the_seed() {
        // RFC 8410, section 10.3: the first example.
        let seed = [
            0xd4, 0xee, 0x72, 0xdb, 0xf9, 0x13, 0x58, 0x4a, 0xd5, 0xb6, 0xd8, 0xf1, 0xf7, 0x69,
            0xf8, 0xad, 0x3a, 0xfe, 0x7c, 0x28, 0xcb, 0xf1, 0xd4, 0xfb, 0xe0, 0x97, 0xa8, 0x8f,
            0x44, 0x75, 0x58, 0x42,
        ];
        assert_eq!(
            super::device_key_pem(&seed),
            "-----BEGIN PRIVATE KEY-----\n\
             MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC\n\
             -----END PRIVATE KEY-----\n"
        );
    }
}
