//! P6 part 9's driver (`docs/work/2-p6-9.md`, "The wire driver"): spike 2's
//! workload through a product `deve host`, over `deve.v1`. It links nothing
//! of the host: it runs the binary it is given, or attaches to one that
//! already serves, as in a container of its own.
//!
//! ```text
//! wire prepare --corpus DIR --work NEW_DIR
//! wire load --corpus DIR --work NEW_DIR --host DEVE --out FILE
//! wire load --corpus DIR --work PREPARED_DIR --attach PID --out FILE
//!   (attached, the host's binary is read from /proc/PID/exe)
//! ```
//!
//! `DIR` is what `spike2-setup --backend ledger` wrote. `load` takes
//! `--people` and `--agents` (4 and 8), `--warmup-secs` and `--minutes` (120
//! and 30), `--smoke` (seconds of a small load), and `--memory-limit` and
//! `--peak-line` in bytes, which it records and judges by.
//! With `--key-evidence EXE --joint-out FILE`, it also observes one owner
//! unlock after the load, while the host remains up.

mod artifact;
mod background;
mod beside;
mod board;
mod client;
mod idle;
mod joint;
mod ledger_copy;
mod load;
mod process;
mod ready;
mod script;
mod stress;
mod writer;

pub use script::{Scripted, scripted_refusals};

use crate::{
    args::Args,
    spike2::host_check::{self, Held},
};
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

/// One run of the driver, from the command line.
pub fn run() -> Result<()> {
    let mut cli = std::env::args().skip(1);
    let command = cli
        .next()
        .context("wire <prepare|load|writer|ready|idle> --corpus DIR ...")?;
    let args = Args::parse(&cli.collect::<Vec<_>>(), &["smoke"])?;
    let path = |key: &str| -> Result<PathBuf> {
        Ok(args
            .get(key)
            .with_context(|| format!("missing --{key}"))?
            .into())
    };
    // `load` refuses its own.
    if matches!(command.as_str(), "writer" | "ready" | "idle") && !args.switch("smoke") {
        for out in ["out", "latency-out"]
            .iter()
            .filter_map(|key| args.get(key))
        {
            ensure!(
                !Path::new(out).exists(),
                "{out} exists: move it away to measure again"
            );
        }
    }
    match command.as_str() {
        "prepare" => process::prepare(&path("corpus")?, &path("work")?),
        "load" => load::run(&args, &path("corpus")?, &path("work")?, &path("out")?),
        "writer" => writer::run(&args, &path("corpus")?, &path("work")?, &path("out")?),
        "ready" => ready::run(&args, &path("corpus")?, &path("work")?, &path("out")?),
        "idle" => idle::run(&args, &path("corpus")?, &path("work")?, &path("out")?),
        "hold" => ready::hold(&args),
        "host-check" => {
            let held = match args.get("held") {
                None => Held::Limited,
                Some("memory") => Held::Memory,
                Some("native") => Held::Native,
                Some(other) => bail!("--held is memory or native, not {other}"),
            };
            host_check::check(&path("host-evidence")?, held)
        }
        other => bail!("unknown command {other}"),
    }
}
