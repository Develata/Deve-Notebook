use crate::{Result, environment, git, nextest, output};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
pub struct Source {
    pub commit: String,
    pub dirty: bool,
    pub toolchain: String,
    pub os: String,
    arch: String,
    nextest: String,
}

impl Source {
    pub fn environment(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            &self.toolchain,
            &self.os,
            &self.arch,
            &self.nextest,
        ))?)
    }
    pub fn read(root: &Path) -> Result<Self> {
        Ok(Self {
            commit: git(root, &["rev-parse", "--verify", "HEAD"])?.trim().into(),
            dirty: !git(root, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty(),
            toolchain: output(
                environment::command(root, env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
                    .arg("-Vv"),
            )?
            .trim()
            .into(),
            os: env::consts::OS.into(),
            arch: env::consts::ARCH.into(),
            nextest: nextest::VERSION.into(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    row: String,
    fingerprint: String,
    source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    junit_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_sha256: Option<String>,
    report: PathBuf,
    unix_ns: u64,
    checksum: String,
}

impl Record {
    fn digest(&self) -> Result<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(self)?)))
    }

    fn matches(&mut self, id: &str, fp: &str, source: &Source) -> Result<bool> {
        let checksum = std::mem::take(&mut self.checksum);
        let s = &self.source;
        Ok(self.digest()? == checksum
            && self.row == id
            && self.fingerprint == fp
            && s.toolchain == source.toolchain
            && s.os == source.os
            && s.arch == source.arch
            && s.nextest == source.nextest
            && matches!(s.commit.len(), 40 | 64)
            && s.commit.bytes().all(|c| c.is_ascii_hexdigit())
            && match (&self.junit_sha256, &self.command_sha256) {
                (Some(sha), None) => {
                    self.report.file_name().is_some_and(|f| f == "report.xml")
                        && sha.len() == 64
                        && sha.bytes().all(|c| c.is_ascii_hexdigit())
                }
                (None, Some(_)) => true,
                _ => false,
            }
            && self.unix_ns > 0)
    }
}

pub enum Evidence<'a> {
    Junit(&'a nextest::Run),
    Command(PathBuf, String),
}

pub enum Lookup {
    Missing,
    Invalid,
    Hit(String, bool),
}
pub struct Ledger(PathBuf);

pub struct Pending {
    temp: PathBuf,
    destination: PathBuf,
    expired: Vec<PathBuf>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp);
    }
}

impl Pending {
    pub fn publish(self) -> Result<()> {
        fs::rename(&self.temp, &self.destination)?;
        for path in &self.expired {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

impl Ledger {
    pub fn open(root: &Path) -> Result<Self> {
        let common = git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        let dir = Path::new(common.trim_end()).join("deve/acceptance-ledger");
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    pub fn lock(&self) -> Result<File> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    pub fn revoke(&self, id: &str, fp: &str) -> Result<()> {
        match fs::remove_file(self.0.join(id).join(format!("{fp}.json"))) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn read(&self, id: &str, fp: &str, source: &Source) -> Result<Lookup> {
        let path = self.0.join(id).join(format!("{fp}.json"));
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Lookup::Missing),
            Err(e) => return Err(e.into()),
        };
        if let Ok(mut record) = serde_json::from_slice::<Record>(&data)
            && record.matches(id, fp, source)?
        {
            // The worktree that held the report can be gone. Nothing vouches
            // for the pass any more, so the row runs again (D95).
            match fs::metadata(&record.report) {
                Ok(found) if found.is_file() => {}
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    return Ok(Lookup::Missing);
                }
                _ => return Ok(Lookup::Invalid),
            }
            if let Some(expected) = record.command_sha256 {
                let Ok(bytes) = fs::read(&record.report) else {
                    return Ok(Lookup::Invalid);
                };
                if format!("{:x}", Sha256::digest(&bytes)) != expected {
                    // A fixed artifact path can be superseded by a run with
                    // other inputs at the same source SHA. Never reuse it.
                    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
                        && value["fingerprint"]
                            .as_str()
                            .is_some_and(|other| other != fp)
                    {
                        return Ok(Lookup::Missing);
                    }
                    return Ok(Lookup::Invalid);
                }
            }
            return Ok(Lookup::Hit(record.source.commit, record.source.dirty));
        }
        Ok(Lookup::Invalid)
    }

    // A less frequent row can still cite an older report. Protect it even
    // after many runs of other rows in the same target directory.
    pub fn reports(&self) -> Result<BTreeSet<PathBuf>> {
        let mut retained = BTreeSet::new();
        for entry in fs::read_dir(&self.0)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            for record in fs::read_dir(entry.path())? {
                let record = record?;
                if record.file_type()?.is_file()
                    && record.path().extension().is_some_and(|e| e == "json")
                    && let Ok(record) = serde_json::from_slice::<Record>(&fs::read(record.path())?)
                {
                    retained.insert(record.report);
                }
            }
        }
        Ok(retained)
    }

    pub fn prepare(
        &self,
        id: &str,
        fp: &str,
        source: &Source,
        evidence: Evidence<'_>,
    ) -> Result<Pending> {
        let dir = self.0.join(id);
        fs::create_dir_all(&dir)?;
        let unix_ns = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos() as u64;
        let (report, junit_sha256, command_sha256) = match evidence {
            Evidence::Junit(run) => (run.path.clone(), Some(run.evidence.sha.clone()), None),
            Evidence::Command(path, sha) => (path, None, Some(sha)),
        };
        let mut record = Record {
            row: id.into(),
            fingerprint: fp.into(),
            source: source.clone(),
            junit_sha256,
            command_sha256,
            report,
            unix_ns,
            checksum: String::new(),
        };
        record.checksum = record.digest()?;
        let temp = dir.join(format!(".{unix_ns}.tmp"));
        let destination = dir.join(format!("{fp}.json"));
        let mut records = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json")
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                if path == destination && path.is_file() {
                    continue;
                }
                let time =
                    serde_json::from_slice::<Record>(&fs::read(&path)?).map_or(0, |r| r.unix_ns);
                records.push((time, path));
            }
        }
        records.sort_unstable();
        let expired = records
            .into_iter()
            .rev()
            .skip(7)
            .map(|(_, path)| path)
            .collect();
        let mut file = File::create_new(&temp)?;
        let pending = Pending {
            temp,
            destination,
            expired,
        };
        let write = file
            .write_all(&serde_json::to_vec(&record)?)
            .and_then(|()| file.sync_all());
        drop(file);
        write?;
        Ok(pending)
    }
}
