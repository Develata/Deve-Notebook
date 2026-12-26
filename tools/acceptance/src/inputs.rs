use crate::{
    Result,
    check::Row,
    environment, git,
    ledger::Source,
    matrix::{BinaryId, Report},
    output, scan,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
    test: Option<bool>,
    #[serde(default, rename = "required-features")]
    required_features: Vec<String>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    features: BTreeMap<String, Vec<String>>,
    manifest_path: PathBuf,
    targets: Vec<Target>,
    dependencies: Vec<Dependency>,
}
#[derive(Deserialize)]
struct Dependency {
    path: Option<PathBuf>,
}

type DigestMap = BTreeMap<String, [u8; 32]>;

pub struct Fingerprint(DigestMap);
impl Fingerprint {
    fn add(&mut self, name: &str, bytes: &[u8]) {
        self.0.insert(name.into(), Sha256::digest(bytes).into());
    }

    pub fn key(&self) -> String {
        let mut hash = Sha256::new();
        for (name, digest) in &self.0 {
            hash.update((name.len() as u64).to_be_bytes());
            hash.update(name.as_bytes());
            hash.update(digest);
        }
        format!("{:x}", hash.finalize())
    }

    pub fn changed(&self, after: &Self, workspace: &Workspace, row: &Row) -> Option<String> {
        self.0
            .keys()
            .chain(after.0.keys())
            // Removing an input is never a seed append. Its reference may
            // no longer resolve in the post-run scan.
            .find(|k| match after.0.get(*k) {
                None => true,
                Some(digest) => self.0.get(*k) != Some(digest) && workspace.affects(row, k),
            })
            .cloned()
    }
}

fn check_patch(name: &str, doc: &toml::Table) -> Result<()> {
    if let Some(patch) = doc.get("patch").and_then(toml::Value::as_table) {
        for registry in patch.values().filter_map(toml::Value::as_table) {
            for (krate, dep) in registry {
                if dep.get("path").is_some() {
                    return Err(format!("{name}: unsupported [patch] path for {krate}").into());
                }
            }
        }
    }
    Ok(())
}

// libtest exits successfully for help, listing and empty selections.
fn bypasses_execution(arg: &str) -> bool {
    matches!(
        arg.split('=').next().unwrap(),
        "--help" | "--list" | "--skip" | "--ignored" | "--bench" | "--exclude-should-panic"
    ) || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('h'))
}

// Walk both tables and arrays of overrides, including dotted TOML keys.
fn check_nextest(value: &toml::Value) -> Result<()> {
    match value {
        toml::Value::Array(items) => {
            for item in items {
                check_nextest(item)?;
            }
        }
        toml::Value::Table(table) => {
            for (key, value) in table {
                let forbidden = match key.as_str() {
                    "on-timeout" => true,
                    "flaky-result" | "result" => value.as_str() == Some("pass"),
                    "flaky-fail-status" => value.as_str() == Some("success"),
                    "run-extra-args" => value.as_array().is_some_and(|args| {
                        args.iter()
                            .filter_map(toml::Value::as_str)
                            .any(bypasses_execution)
                    }),
                    _ => false,
                };
                if forbidden {
                    return Err(format!(
                        ".config/nextest.toml: forbidden acceptance setting {key}"
                    )
                    .into());
                }
                check_nextest(value)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn configuration(root: &Path) -> Result<BTreeMap<String, CachedFile>> {
    let mut config = BTreeMap::new();
    let mut dirs = root
        .ancestors()
        .enumerate()
        .map(|(depth, dir)| (format!("{}.cargo", "../".repeat(depth)), dir.join(".cargo")))
        .collect::<Vec<_>>();
    if let Some(home) = env::var_os("CARGO_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".cargo")))
    {
        dirs.push(("CARGO_HOME".into(), root.join(home)));
    }
    let mut paths = vec![(
        ".config/nextest.toml".to_owned(),
        root.join(".config/nextest.toml"),
    )];
    for (label, dir) in dirs {
        for file in ["config", "config.toml"] {
            paths.push((format!("{label}/{file}"), dir.join(file)));
        }
    }
    for (label, path) in paths {
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{label}: {e}").into()),
        };
        let doc = std::str::from_utf8(&bytes)?.parse::<toml::Table>()?;
        if label == ".config/nextest.toml" {
            if let Some(profiles) = doc.get("profile").and_then(toml::Value::as_table) {
                for profile in profiles.values() {
                    check_nextest(profile)?;
                }
            }
        } else {
            check_patch(&label, &doc)?;
            if doc
                .get("env")
                .and_then(toml::Value::as_table)
                .is_some_and(|vars| vars.keys().any(|k| k.starts_with("PROPTEST_")))
            {
                return Err(format!(
                    "{label}: [env] would inject PROPTEST_* into acceptance tests"
                )
                .into());
            }
        }
        config.insert(label, CachedFile::new(&path, &bytes, BTreeSet::new())?);
    }
    Ok(config)
}

#[cfg(unix)]
fn executable_bits(path: &Path) -> Result<u8> {
    use std::os::unix::fs::PermissionsExt;
    Ok((fs::metadata(path)?.permissions().mode() & 0o111) as u8)
}

#[cfg(not(unix))]
fn executable_bits(_: &Path) -> Result<u8> {
    Ok(0)
}

struct CachedFile {
    digest: [u8; 32],
    executable: u8,
    names: BTreeSet<String>,
}

impl CachedFile {
    fn new(path: &Path, bytes: &[u8], names: BTreeSet<String>) -> Result<Self> {
        Ok(Self {
            digest: Sha256::digest(bytes).into(),
            executable: executable_bits(path)?,
            names,
        })
    }

    fn digest(&self, row: &Row) -> [u8; 32] {
        if row.command().is_some() {
            Sha256::new()
                .chain_update(self.digest)
                .chain_update([self.executable])
                .finalize()
                .into()
        } else {
            self.digest
        }
    }
}

pub struct Workspace<'a> {
    root: &'a Path,
    pub target: PathBuf,
    dirs: BTreeMap<String, PathBuf>,
    edges: BTreeMap<PathBuf, Vec<PathBuf>>,
    targets: BTreeMap<PathBuf, Vec<Target>>,
    files: BTreeSet<String>,
    features: BTreeSet<String>,
    config: BTreeMap<String, CachedFile>,
    scanned: BTreeMap<PathBuf, Result<scan::References>>,
    present: BTreeSet<String>,
    cache: BTreeMap<String, CachedFile>,
}

impl<'a> Workspace<'a> {
    // A failing property can append a seed during execution. Scope this
    // exception to the post-run comparison, never the stored cache key.
    fn affects(&self, row: &Row, input: &str) -> bool {
        if row.command().is_some() {
            return true;
        }
        let Some(file) = input.strip_prefix("file ") else {
            return true;
        };
        if let Some((dir, name)) = file.rsplit_once("/proptest-regressions/")
            && let Some(target) = name.strip_suffix(".txt")
            && !target.contains('/')
            && !row.inputs.iter().any(|p| p == file)
            && let Some((package, _)) = self.dirs.iter().find(|(_, path)| path == &Path::new(dir))
        {
            return row
                .tests
                .iter()
                .filter_map(|test| BinaryId::parse(&test.binary))
                .any(|id| {
                    id.package == package && id.integration.is_none_or(|name| name == target)
                })
                || self.closure(row).into_iter().any(|dir| {
                    self.scanned[dir].as_ref().is_ok_and(|refs| {
                        refs.data.contains(file)
                            || refs.code.contains(file)
                            || refs.dirs.iter().any(|d| Path::new(file).starts_with(d))
                    })
                });
        }
        true
    }

    pub fn load(root: &'a Path, rows: &[Row]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Metadata {
            packages: Vec<Package>,
            target_directory: PathBuf,
        }
        // --no-deps still lists all declared edges, including build, dev and
        // optional path dependencies. Intersect with members, never the registry.
        let config = configuration(root)?;
        check_patch(
            "Cargo.toml",
            &fs::read_to_string(root.join("Cargo.toml"))?.parse()?,
        )?;
        let mut features = BTreeSet::new();
        let meta: Metadata =
            serde_json::from_str(&output(environment::command(root, "cargo").args([
                "metadata",
                "--locked",
                "--format-version",
                "1",
                "--no-deps",
            ]))?)?;
        let mut dirs = BTreeMap::new();
        let mut edges = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
        let mut targets = BTreeMap::new();
        for p in meta.packages {
            let dir = p
                .manifest_path
                .parent()
                .ok_or("missing package directory")?
                .strip_prefix(root)?
                .to_owned();
            features.extend(p.features.keys().map(|f| format!("{}/{f}", p.name)));
            dirs.insert(p.name, dir.clone());
            targets.insert(dir.clone(), p.targets);
            edges.insert(
                dir,
                p.dependencies
                    .into_iter()
                    .filter_map(|d| d.path)
                    .map(|path| {
                        path.strip_prefix(root).map(Path::to_owned).map_err(|_| {
                            format!("path dependency outside workspace: {}", path.display())
                        })
                    })
                    .collect::<std::result::Result<_, _>>()?,
            );
        }
        for dep in edges.values().flatten() {
            if !edges.contains_key(dep) {
                return Err(format!(
                    "path dependency is not a workspace member: {}",
                    dep.display()
                )
                .into());
            }
        }
        // An unstaged deletion can remove a test target without breaking
        // the build. Discovery owns that diagnosis, not the input scanner.
        let deleted = git(root, &["ls-files", "--deleted", "-z"])?;
        let deleted: BTreeSet<_> = deleted.split_terminator('\0').collect();
        let mut files: BTreeSet<_> = git(root, &["ls-files", "-z"])?
            .split_terminator('\0')
            .filter(|p| !deleted.contains(p))
            .map(String::from)
            .collect();
        files.extend(
            git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?
                .split_terminator('\0')
                .map(String::from),
        );
        let mut workspace = Self {
            root,
            target: meta.target_directory,
            dirs,
            edges,
            targets,
            files,
            features,
            config,
            scanned: BTreeMap::new(),
            present: env::vars_os()
                .filter_map(|(k, _)| k.into_string().ok())
                .collect(),
            cache: BTreeMap::new(),
        };
        let packages: BTreeSet<_> = rows
            .iter()
            .flat_map(|row| workspace.closure(row).into_iter().cloned())
            .collect();
        for dir in packages {
            let references = workspace.scan_package(&dir);
            workspace.scanned.insert(dir, references);
        }
        Ok(workspace)
    }

    // Missing test packages are diagnosed in discovery. Command packages
    // must resolve before a fingerprint can be used.
    fn packages(&self, row: &Row) -> BTreeSet<&PathBuf> {
        row.tests
            .iter()
            .filter_map(|k| self.dirs.get(BinaryId::parse(&k.binary)?.package))
            .chain(row.packages.iter().filter_map(|p| self.dirs.get(p)))
            .collect()
    }

    fn scan_package(&self, dir: &Path) -> Result<scan::References> {
        // Cargo can name a linked member for which Git lists no files.
        scan::check_path(self.root, dir)?;
        // One rule for every way Cargo can compile a source that the file
        // list misses: ignored, nested in another repository, outside the
        // package, or a member path that differs only in case.
        for target in &self.targets[dir] {
            let name = target
                .src_path
                .strip_prefix(self.root)
                .map_err(|_| format!("{}: target source outside repository", dir.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            if !Path::new(&name).starts_with(dir) || !self.files.contains(&name) {
                return Err(format!(
                    "{name}: target source must be in {} and listed by Git",
                    dir.display()
                )
                .into());
            }
        }
        let mut found = scan::References::default();
        let mut todo: Vec<_> = self
            .files
            .iter()
            .filter(|p| p.ends_with(".rs") && Path::new(p).starts_with(dir))
            .cloned()
            .collect();
        while let Some(path) = todo.pop() {
            if !found.code.insert(path.clone()) {
                continue;
            }
            let refs = scan::references(self.root, dir, Path::new(&path))
                .map_err(|error| format!("{path}: {error}"))?;
            found.data.extend(refs.data);
            found.dirs.extend(refs.dirs);
            todo.extend(refs.code);
        }
        Ok(found)
    }

    pub fn lint(&self, rows: &[Row], report: &mut Report) {
        for row in rows {
            if row.required()
                && let Err(e) = self.check_packages(row)
            {
                report.add("invalid_input", &row.id, e.to_string());
            }
            for feature in &row.features {
                if !self.features.contains(feature) {
                    report.add(
                        "discovery",
                        &row.id,
                        format!("unknown workspace feature {feature}"),
                    );
                }
            }
            let mut redundant = BTreeSet::new();
            for dir in self.closure(row) {
                match self.scanned_paths(dir, row) {
                    Err(error) => report.add("invalid_input", &row.id, error.to_string()),
                    Ok(paths) if !row.inputs.is_empty() => {
                        redundant
                            .extend(paths.filter(|p| row.inputs.iter().any(|input| input == p)));
                    }
                    Ok(_) => {}
                }
            }
            for input in &row.inputs {
                if redundant.contains(input.as_str()) {
                    report.add(
                        "redundant_input",
                        &row.id,
                        format!("scanner already fingerprints {input:?}"),
                    );
                }
                if self.root.join(input).is_dir()
                    && !self.files.iter().any(|p| Path::new(p).starts_with(input))
                {
                    report.warnings.push(format!(
                        "{}: input directory {input:?} has no tracked or non-ignored files",
                        row.id
                    ));
                }
            }
        }
    }

    fn check_packages(&self, row: &Row) -> Result<()> {
        for name in &row.packages {
            if !self.dirs.contains_key(name) {
                return Err(format!("unknown workspace package {name}").into());
            }
        }
        Ok(())
    }

    fn closure(&self, row: &Row) -> BTreeSet<&PathBuf> {
        let mut dirs = self.packages(row);
        let mut todo: Vec<_> = dirs.iter().copied().collect();
        while let Some(package) = todo.pop() {
            for dep in &self.edges[package] {
                if dirs.insert(dep) {
                    todo.push(dep);
                }
            }
        }
        dirs
    }

    fn scanned_paths<'b>(
        &'b self,
        dir: &'b Path,
        row: &Row,
    ) -> Result<impl Iterator<Item = &'b str>> {
        let refs = self.scanned[dir].as_ref().map_err(|e| e.to_string())?;
        // Rust tests include even ignored files they reference. Commands
        // declare ignored package-local files explicitly.
        Ok(refs
            .code
            .iter()
            .chain(&refs.data)
            .filter(move |path| !row.tests.is_empty() || !Path::new(path).starts_with(dir))
            .map(String::as_str))
    }

    fn paths(&self, row: &Row) -> Result<BTreeSet<String>> {
        self.check_packages(row)?;
        let dirs = self.closure(row);
        let mut files: BTreeSet<&str> = self
            .files
            .iter()
            .filter(|p| {
                let path = Path::new(p);
                dirs.iter().any(|d| path.starts_with(d)) || path.starts_with("tools/acceptance/src")
            })
            .map(String::as_str)
            .collect();
        for dir in dirs {
            files.extend(self.scanned_paths(dir, row)?);
        }
        files.extend([
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "tools/acceptance/Cargo.toml",
            "tools/acceptance/Cargo.lock",
        ]);
        let mut paths: BTreeSet<_> = files.into_iter().map(str::to_owned).collect();
        paths.extend(
            self.dirs
                .values()
                .map(|dir| dir.join("Cargo.toml").to_string_lossy().replace('\\', "/")),
        );
        for input in &row.inputs {
            let path = self.root.join(input);
            if path.is_dir() {
                if path.canonicalize()? != path {
                    return Err(format!("redirected input directory: {input}").into());
                }
                paths.extend(
                    self.files
                        .iter()
                        .filter(|p| Path::new(p).starts_with(input))
                        .cloned(),
                );
            } else {
                paths.insert(input.clone());
            }
        }
        Ok(paths)
    }

    fn clippy_configs(&self, row: &Row, fp: &mut Fingerprint) -> Result<()> {
        // Each linted member starts lookup at its own manifest directory.
        // Read candidate files directly, including those ignored by Git.
        let mut dirs: BTreeSet<_> = self.root.ancestors().map(Path::to_owned).collect();
        if let Some(dir) = env::var_os("CLIPPY_CONF_DIR") {
            dirs.extend(self.root.join(dir).ancestors().map(Path::to_owned));
        }
        for package in self.closure(row) {
            dirs.extend(package.ancestors().map(|dir| self.root.join(dir)));
        }
        for dir in dirs {
            for file in ["clippy.toml", ".clippy.toml"] {
                let path = dir.join(file);
                if path.try_exists()? {
                    let config = CachedFile::new(&path, &fs::read(&path)?, BTreeSet::new())?;
                    fp.0.insert(format!("clippy {}", path.display()), config.digest(row));
                }
            }
        }
        Ok(())
    }

    fn named_targets(&self, name: &str) -> Vec<(&str, &Target)> {
        self.dirs
            .iter()
            .flat_map(|(package, dir)| {
                self.targets[dir]
                    .iter()
                    .filter(|t| t.name == name)
                    .map(move |target| (package.as_str(), target))
            })
            .collect()
    }

    // Cargo's --test matches across the workspace and accepts globs. A
    // missing or gated target can fail the entire Cargo invocation instead
    // of letting discovery diagnose only the affected row.
    pub fn release_targets<'b>(
        &self,
        binaries: impl Iterator<Item = &'b str>,
    ) -> Option<BTreeSet<&str>> {
        binaries
            .map(|binary| {
                let id = BinaryId::parse(binary)?;
                let name = id.integration?;
                let targets = self.named_targets(name);
                let [(owner, target)] = targets.as_slice() else {
                    return None;
                };
                (*owner == id.package
                    && target.kind == ["test"]
                    && target.test == Some(true)
                    && target.required_features.is_empty()
                    && !name.starts_with('-')
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
                .then_some(target.name.as_str())
            })
            .collect()
    }

    // Cargo discovers new targets even without a manifest edit. A namesake
    // outside this row's package closure changes discovery and heavy hits.
    fn fingerprint_targets(&self, row: &Row, fp: &mut Fingerprint) -> Result<()> {
        let mut names = BTreeSet::new();
        for id in row.tests.iter().filter_map(|k| BinaryId::parse(&k.binary)) {
            if let Some(name) = id.integration {
                names.insert(name);
            } else if let Some(dir) = self.dirs.get(id.package) {
                // A library's short name can differ from its package name.
                names.extend(self.targets[dir].iter().map(|t| t.name.as_str()));
            }
        }
        for name in names {
            let owners = self
                .named_targets(name)
                .into_iter()
                .map(|(pkg, target)| (pkg, &target.kind))
                .collect::<Vec<_>>();
            fp.add(
                &format!("test targets named {name}"),
                &serde_json::to_vec(&owners)?,
            );
        }
        Ok(())
    }

    pub fn fingerprint(&mut self, row: &Row, source: &Source) -> Result<Fingerprint> {
        let mut fp = Fingerprint(
            self.config
                .iter()
                .map(|(label, file)| (label.clone(), file.digest(row)))
                .collect(),
        );
        let clippy = row
            .command()
            .is_some_and(|cmd| cmd.split_whitespace().any(|word| word == "clippy"));
        if let Some(command) = row.command() {
            fp.add("bash -c", command.as_bytes());
            if clippy {
                self.clippy_configs(row, &mut fp)?;
            }
        } else {
            fp.add("build", row.build().to_string().as_bytes());
            self.fingerprint_targets(row, &mut fp)?;
        }
        fp.add("matrix row", row.text.as_bytes());
        fp.add("toolchain / OS / arch / nextest", &source.environment()?);
        let mut literals = BTreeSet::new();
        for path in self.paths(row)? {
            if !self.cache.contains_key(&path) {
                let absolute = self.root.join(&path);
                let resolved = absolute
                    .canonicalize()
                    .map_err(|e| format!("{path}: {e}"))?;
                if !resolved.starts_with(self.root) || resolved.starts_with(self.root.join(".git"))
                {
                    return Err(format!("input outside repository: {path}").into());
                }
                let bytes = fs::read(&absolute).map_err(|e| format!("{path}: {e}"))?;
                // Tool sources invalidate every row on edit, but their string
                // literals are not environment reads by the package under test.
                let code = path.ends_with(".rs")
                    || self
                        .scanned
                        .values()
                        .flatten()
                        .any(|refs| refs.code.contains(&path));
                let names = if code && !path.starts_with("tools/acceptance/src/") {
                    scan::environment(std::str::from_utf8(&bytes)?, &self.present)
                } else {
                    BTreeSet::new()
                };
                self.cache
                    .insert(path.clone(), CachedFile::new(&absolute, &bytes, names)?);
            }
            let file = &self.cache[&path];
            literals.extend(file.names.iter().cloned());
            fp.0.insert(format!("file {path}"), file.digest(row));
        }
        for (key, value) in env::vars_os() {
            let key = key.to_string_lossy();
            if row.command().is_some() && environment::shell_override(&key) {
                continue;
            }
            let shell = row.command().is_some()
                && (matches!(key.as_ref(), "PATH" | "RIPGREP_CONFIG_PATH")
                    || clippy && key == "CLIPPY_CONF_DIR");
            if environment::tracked(&key, shell || literals.contains(key.as_ref())) {
                fp.add(&format!("env {key}"), value.as_encoded_bytes());
            }
        }
        Ok(fp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unambiguous_enabled_integration_groups_narrow() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/workspace")
            .canonicalize()?;
        let mut ws = Workspace::load(&root, &[])?;
        let gate = "sample::gate";
        let plan = |ws: &Workspace<'_>, other: &str| {
            ws.release_targets([gate, other].into_iter()).is_some()
        };
        assert_eq!(
            ws.release_targets([gate, gate].into_iter()),
            Some(BTreeSet::from(["gate"]))
        );
        for other in [
            "sample",
            "sample::bin/gate",
            "other::gate",
            "sample::missing",
            "helper::helper",
        ] {
            assert!(!plan(&ws, other), "{other}");
        }
        for (name, enabled, required, kind) in [
            ("off", Some(false), vec![], "test"),
            ("unknown", None, vec![], "test"),
            ("gated", Some(true), vec!["feature"], "test"),
            ("lib", Some(true), vec![], "lib"),
            ("g*", Some(true), vec![], "test"),
            ("-option", Some(true), vec![], "test"),
        ] {
            ws.targets
                .get_mut(Path::new("sample"))
                .unwrap()
                .push(Target {
                    name: name.into(),
                    kind: vec![kind.into()],
                    src_path: PathBuf::new(),
                    test: enabled,
                    required_features: required.into_iter().map(str::to_owned).collect(),
                });
            assert!(!plan(&ws, &format!("sample::{name}")), "{name}");
        }
        ws.targets.get_mut(Path::new("other")).unwrap()[0].name = "gate".into();
        assert!(!plan(&ws, gate));
        // A first-match lookup also fails when the correct owner sorts first.
        let other = ws.dirs.remove("other").unwrap();
        ws.dirs.insert("z".into(), other);
        assert!(!plan(&ws, gate));
        Ok(())
    }

    fn fingerprint_for(binary: &str, root: &Path) -> Result<Fingerprint> {
        let mut row = Row::default();
        row.tests.push(crate::check::Key {
            binary: binary.into(),
            test: "fixture".into(),
        });
        let mut workspace = Workspace::load(root, std::slice::from_ref(&row))?;
        workspace.fingerprint(&row, &Source::read(root)?)
    }

    /// The P5 diff tests read the reference digests through a
    /// `CARGO_MANIFEST_DIR` join; the row's fingerprint covers the file with
    /// no `inputs` entry.
    #[test]
    fn scanned_data_is_fingerprinted_without_declaration() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()?;
        let fp = fingerprint_for("deve-core::diff", &root)?;
        let path = "docs/research/2026-12-15-p5-diff/trace_digests.json";
        let digest: [u8; 32] = Sha256::digest(fs::read(root.join(path))?).into();
        assert_eq!(fp.0.get(&format!("file {path}")), Some(&digest));
        Ok(())
    }

    #[test]
    fn ledger_fingerprint_covers_both_p1_oracle_sources() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()?;
        let fp = fingerprint_for("deve-ledger::command", &root)?;
        for name in ["index", "trie"] {
            let path = format!("crates/deve-proto-bench/src/p1/{name}.rs");
            let digest: [u8; 32] = Sha256::digest(fs::read(root.join(&path))?).into();
            assert_eq!(fp.0.get(&format!("file {path}")), Some(&digest), "{path}");
        }
        Ok(())
    }
}
