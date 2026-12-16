use crate::{Result, check::Row, git, matrix::Report, output, scan};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
}
#[derive(Deserialize)]
struct Dependency {
    path: Option<PathBuf>,
}

pub struct Workspace<'a> {
    root: &'a Path,
    pub target: PathBuf,
    dirs: BTreeMap<String, PathBuf>,
    edges: BTreeMap<PathBuf, Vec<PathBuf>>,
    tracked: BTreeSet<String>,
}

impl<'a> Workspace<'a> {
    pub fn load(root: &'a Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Metadata {
            packages: Vec<Package>,
            target_directory: PathBuf,
        }
        // --no-deps still lists all declared edges, including build, dev and
        // optional path dependencies. Intersect with members, never the registry.
        let meta: Metadata =
            serde_json::from_str(&output(Command::new("cargo").current_dir(root).args([
                "metadata",
                "--locked",
                "--format-version",
                "1",
                "--no-deps",
            ]))?)?;
        let mut dirs = BTreeMap::new();
        let mut edges = BTreeMap::new();
        for p in meta.packages {
            let dir = p
                .manifest_path
                .parent()
                .ok_or("missing package directory")?
                .strip_prefix(root)?
                .to_owned();
            dirs.insert(p.name, dir.clone());
            edges.insert(
                dir,
                p.dependencies
                    .into_iter()
                    .filter_map(|d| d.path)
                    .filter_map(|path| path.strip_prefix(root).ok().map(Path::to_owned))
                    .collect(),
            );
        }
        // An unstaged deletion can remove a test target without breaking
        // the build. Discovery owns that diagnosis, not the input scanner.
        let deleted = git(root, &["ls-files", "--deleted", "-z"])?;
        let deleted: BTreeSet<_> = deleted.split_terminator('\0').collect();
        let tracked = git(root, &["ls-files", "-z"])?
            .split_terminator('\0')
            .filter(|p| !deleted.contains(p))
            .map(String::from)
            .collect();
        Ok(Self {
            root,
            target: meta.target_directory,
            dirs,
            edges,
            tracked,
        })
    }

    // Missing packages have no inputs. Their keys must still pass compiled
    // discovery before a fingerprint can be used for lookup or publication.
    fn packages(&self, row: &Row) -> BTreeSet<&PathBuf> {
        row.tests
            .iter()
            .filter_map(|k| self.dirs.get(k.binary.split("::").next().unwrap()))
            .collect()
    }

    pub fn lint(&self, rows: &[Row], report: &mut Report) -> Result<()> {
        let mut scanned = BTreeMap::new();
        for row in rows {
            for dir in self.packages(row) {
                if !scanned.contains_key(dir) {
                    let mut files = BTreeSet::new();
                    for path in self
                        .tracked
                        .iter()
                        .filter(|p| p.ends_with(".rs") && Path::new(p).starts_with(dir))
                    {
                        files.extend(scan::external(self.root, dir, Path::new(path))?);
                    }
                    scanned.insert(dir, files);
                }
                for file in &scanned[dir] {
                    if !row.inputs.contains(file) {
                        report.add(
                            "undeclared_input",
                            &row.id,
                            format!("declare {file:?} in inputs"),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub fn fingerprints(&self, rows: &[&Row], features: &str) -> Result<BTreeMap<String, String>> {
        let mut hashes = BTreeMap::new();
        let mut cache = BTreeMap::new();
        for row in rows {
            let mut dirs = self.packages(row);
            let mut todo: Vec<_> = dirs.iter().copied().collect();
            while let Some(package) = todo.pop() {
                for dep in &self.edges[package] {
                    if self.edges.contains_key(dep) && dirs.insert(dep) {
                        todo.push(dep);
                    }
                }
            }
            let mut files: BTreeSet<&str> = self
                .tracked
                .iter()
                .filter(|p| {
                    let path = Path::new(p);
                    dirs.iter().any(|d| path.starts_with(d))
                        || path.starts_with("tools/acceptance/src")
                })
                .map(String::as_str)
                .collect();
            files.extend([
                "Cargo.toml",
                "Cargo.lock",
                "rust-toolchain.toml",
                "tools/acceptance/Cargo.toml",
                "tools/acceptance/Cargo.lock",
            ]);
            // Explicit tool inputs also cover modules first introduced in an unstaged checkout.
            files.extend([
                "tools/acceptance/src/check.rs",
                "tools/acceptance/src/inputs.rs",
                "tools/acceptance/src/ledger.rs",
                "tools/acceptance/src/nextest.rs",
                "tools/acceptance/src/scan.rs",
            ]);
            files.extend(row.inputs.iter().map(String::as_str));
            let mut hash = Sha256::new();
            for value in [
                "acceptance-v1",
                "cargo:test/nextest:default",
                features,
                &row.text,
            ] {
                field(&mut hash, value.as_bytes());
            }
            for path in files {
                let digest = match cache.entry(path) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let absolute = self.root.join(path);
                        if !absolute
                            .canonicalize()
                            .map_err(|e| format!("{path}: {e}"))?
                            .starts_with(self.root)
                        {
                            return Err(format!("input outside repository: {path}").into());
                        }
                        e.insert(Sha256::digest(fs::read(absolute)?))
                    }
                };
                field(&mut hash, path.as_bytes());
                hash.update(digest);
            }
            hashes.insert(row.id.clone(), format!("{:x}", hash.finalize()));
        }
        Ok(hashes)
    }
}

// Length framing prevents ambiguous concatenations of adjacent fields.
fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}
