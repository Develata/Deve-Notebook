//! What every run shares: its work directory and host, and the head of the
//! artifact it writes.

use super::{
    client::Target,
    process::{self, Host, Layout, Setup},
};
use crate::{
    args::Args,
    host::{build_info, host_info},
    spike2::{
        corpus::{SetupParams, sha256_file},
        ids::Repo,
    },
};
use anyhow::{Context, Result, ensure};
use deve_model::{ActorId, NodeId, RepoId};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A run of `ready`, `writer` or `idle`: a copy of a store, and the binary
/// that hosts it.
pub(super) struct Prepared {
    pub setup: Setup,
    pub layout: Layout,
    pub repo: RepoId,
    pub author: ActorId,
    pub seed: u64,
    /// The digest of the store the run starts from.
    pub store_db: String,
    pub binary: PathBuf,
    /// Where `--host-cpus` holds the host, if it does.
    pub host_cpus: Option<String>,
    pub work: PathBuf,
}

impl Prepared {
    /// `work`, which must not exist: the corpus's pristine store, or with
    /// `--from` the store an earlier run left in its own work directory.
    pub fn new(args: &Args, corpus: &Path, work: &Path) -> Result<Self> {
        let binary: PathBuf = args.get("host").context("missing --host")?.into();
        process::prepare(corpus, work)?;
        let setup = process::setup(corpus)?;
        let layout = Layout::at(work);
        let mut store_db = setup.audit_db_sha256()?;
        if let Some(from) = args.get("from") {
            let db = Layout::at(Path::new(from)).store.join("ledger.redb");
            let copy = layout.store.join("ledger.redb");
            std::fs::copy(&db, &copy).with_context(|| format!("copying {}", db.display()))?;
            store_db = sha256_file(&copy)?;
        }
        let seed = setup.meta.params.seed;
        Ok(Self {
            author: process::host_writer(&setup.meta)?.author,
            setup,
            layout,
            repo: Repo::from_seed(seed).id,
            seed,
            store_db,
            binary,
            host_cpus: args.get("host-cpus").map(str::to_string),
            work: work.to_path_buf(),
        })
    }

    /// The head of this run's artifact, with where the run is placed.
    /// `host_cpus` is filled once the host runs.
    pub fn header(&self, scenario: &str, scale: &str, corpus: &Path) -> Result<Value> {
        let Self {
            seed,
            store_db,
            binary,
            ..
        } = self;
        let mut head = header(scenario, scale, corpus, *seed, store_db, binary)?;
        head["placement"] = json!({
            "driver_cpus": allowed_cpus("self"),
            "host_cpus_asked": self.host_cpus,
            "host_cpus": null,
            "cgroup": cgroup(""),
        });
        Ok(head)
    }

    /// A cold document for a run's small commands, one that no other part
    /// writes: A's last step takes the last ones and B's requests the first, so
    /// on A's store it has the corpus's size.
    pub fn quiet_doc(&self) -> Result<NodeId> {
        let cold = &self.setup.cold;
        let doc = cold.get(cold.len() / 2).context("no cold document")?;
        Ok(NodeId(*doc))
    }

    /// The host on the run's store, and where its clients reach it.
    pub fn spawn(&self) -> Result<(Host, Target)> {
        let log = self.work.join("host.log");
        let cpus = self.host_cpus.as_deref();
        let mut host = Host::spawn(&self.binary, cpus, &self.layout, self.repo, &log)?;
        let socket = self.layout.await_socket(&mut host)?;
        Ok((host, self.target(socket)?))
    }

    pub fn target(&self, socket: PathBuf) -> Result<Target> {
        Ok(Target {
            socket,
            repo: self.repo,
            instance: self.layout.instance()?,
            author: self.author,
        })
    }
}

/// The limits and counters of the memory cgroup under `root`, as far as they
/// can be read: the driver's own, or through `/proc/PID/root` the host's.
pub(super) fn cgroup(root: &str) -> Value {
    let read = |file: &str| {
        std::fs::read_to_string(format!("{root}/sys/fs/cgroup/{file}"))
            .ok()
            .map(|s| s.trim().to_string())
    };
    json!({
        "memory_max": read("memory.max"),
        "memory_swap_max": read("memory.swap.max"),
        "memory_peak": read("memory.peak"),
        "memory_events": read("memory.events"),
        "cpuset": read("cpuset.cpus.effective"),
    })
}

/// The CPUs a process may run on, as Linux lists them: none elsewhere.
pub(super) fn allowed_cpus(pid: &str) -> Option<String> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"));
    line.map(|cpus| cpus.trim().to_string())
}

/// Whether the corpus is the plan's: a run on another is not `full`.
pub(super) fn planned_corpus(setup: &Setup) -> bool {
    let planned = SetupParams {
        seed: setup.meta.params.seed,
        ..SetupParams::default()
    };
    setup.meta.params == planned
}

/// What a run is called in its artifact.
pub(super) fn scale(smoke: bool, as_planned: bool) -> &'static str {
    match (smoke, as_planned) {
        (true, _) => "smoke",
        (false, true) => "full",
        (false, false) => "other",
    }
}

/// The head of a run's artifact. Only a smoke may run on a build that names no
/// commit.
pub(super) fn header(
    scenario: &str,
    scale: &str,
    corpus: &Path,
    seed: u64,
    store_db: &str,
    host_binary: &Path,
) -> Result<Value> {
    let driver = sha256_file(&std::env::current_exe()?)?;
    let host = sha256_file(host_binary)?;
    let build = build_info();
    let source = build.build_commit.clone().or(build.git_commit.clone());
    let source = source.context("no source commit: build with DEVE_BUILD_COMMIT")?;
    if scale != "smoke" {
        ensure!(
            build.build_commit.is_some() && build.profile == "release",
            "a run that is not a smoke needs a release build with DEVE_BUILD_COMMIT"
        );
    }
    let command: Vec<String> = std::env::args().collect();
    let machine = host_info();
    Ok(json!({
        "scenario": scenario,
        "scale": scale,
        "source_sha": source,
        "source_dirty": build.git_source_dirty,
        "toolchain": env!("DEVE_P2D_RUSTC"),
        "profile": env!("DEVE_P2D_PROFILE"),
        "os": format!("{} {}", machine.os, machine.os_version.unwrap_or_default()),
        "hardware": machine.cpu_model.unwrap_or(machine.arch),
        "command": command,
        "seed": seed,
        "binary_identity": host,
        "inputs_sha256": {
            "host_binary": host,
            "driver_binary": driver,
            "store_db": store_db,
            "setup_record": sha256_file(&corpus.join("ledger-setup.json"))?,
        },
    }))
}

/// Adds `fields` to the head and writes the artifact.
pub(super) fn write(out: &Path, mut head: Value, fields: Value) -> Result<()> {
    let Value::Object(fields) = fields else {
        anyhow::bail!("an artifact's fields are an object")
    };
    head.as_object_mut()
        .context("an artifact's head is an object")?
        .extend(fields);
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Through a file beside it: a write that does not end leaves the artifact
    // there before.
    let beside = out.with_extension("writing");
    std::fs::write(&beside, serde_json::to_vec_pretty(&head)?)
        .and_then(|()| std::fs::rename(&beside, out))
        .with_context(|| format!("writing {}", out.display()))
}
