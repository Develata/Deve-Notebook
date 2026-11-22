//! `deve-proto-bench`: Phase 1b benchmark entry (`docs/work/1b.md`, B1).
//!
//! ```text
//! deve-proto-bench run --trace PATH --mode egwalker|reference [--name N]
//!     [--cap-secs S] [--mem-cap-mb M] [--visible-every K] [--sha-file PATH]
//!     [--id-scheme trace|agent-asc|agent-desc]
//!   One trace, one mode, in this process. Prints the run as JSON on stdout.
//!
//! deve-proto-bench artifact --trace-dir DIR --out-dir DIR [--traces S1,S2,..]
//!     [--cap-secs S] [--ref-cap-secs S] [--mem-cap-mb M] [--visible-every K]
//!     [--no-reference] [--date YYYY-MM-DD]
//!   Driver: for each trace, runs `run` twice in child processes (egwalker,
//!   then reference), strictly one at a time, and writes
//!   OUT_DIR/<date>-b1-<trace>.json.
//! ```
//!
//! One trace per process, because peak figures cover a process's lifetime.

use anyhow::{Context, Result, bail};
use deve_proto_bench::convert::IdScheme;
use deve_proto_bench::measure::ReplayOptions;
use deve_proto_bench::run::{Mode, ModeOutput, build_artifact, run_file};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const ALL_TRACES: [&str; 8] = ["S1", "S2", "S3", "C1", "C2", "A1", "A2", "automerge-paper"];

/// Parsed `--flag value` pairs and bare `--flag`s.
struct Args {
    values: HashMap<String, String>,
    switches: Vec<String>,
}

impl Args {
    fn parse(args: &[String]) -> Result<Self> {
        let mut values = HashMap::new();
        let mut switches = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let Some(flag) = a.strip_prefix("--") else {
                bail!("unexpected argument `{a}`");
            };
            if flag == "no-reference" {
                switches.push(flag.to_string());
            } else {
                let v = it
                    .next()
                    .with_context(|| format!("`--{flag}` needs a value"))?;
                values.insert(flag.to_string(), v.clone());
            }
        }
        Ok(Self { values, switches })
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.values.get(k).map(String::as_str)
    }

    fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T> {
        self.get(k).map_or(Ok(default), |v| {
            v.parse()
                .map_err(|_| anyhow::anyhow!("bad value for `--{k}`: {v}"))
        })
    }

    fn switch(&self, k: &str) -> bool {
        self.switches.iter().any(|s| s == k)
    }

    fn opts(&self, cap_flag: &str, cap_default: f64) -> Result<ReplayOptions> {
        let cap: f64 = self.num(cap_flag, cap_default)?;
        let mem_mb: u64 = self.num("mem-cap-mb", 4096)?;
        Ok(ReplayOptions {
            cap: Duration::from_secs_f64(cap),
            visible_every: self.num("visible-every", 100)?,
            mem_cap_bytes: mem_mb * 1_000_000,
            id_scheme: IdScheme::parse(self.get("id-scheme").unwrap_or("trace"))?,
        })
    }
}

fn cmd_run(args: &Args) -> Result<()> {
    let trace = PathBuf::from(args.get("trace").context("`--trace` is required")?);
    let mode = Mode::parse(args.get("mode").context("`--mode` is required")?)?;
    let name = args.get("name").map_or_else(
        || {
            trace
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
        },
        str::to_string,
    );
    let opts = args.opts("cap-secs", 600.0)?;
    let sha = args.get("sha-file").map(PathBuf::from);
    let out = run_file(&trace, &name, sha.as_deref(), mode, &opts)?;
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

/// Runs this executable's `run` command on one trace and returns its output.
fn child(trace: &Path, name: &str, mode: &str, cap_secs: f64, args: &Args) -> Result<ModeOutput> {
    let exe = std::env::current_exe().context("locating the current executable")?;
    let mut cmd = Command::new(exe);
    cmd.args(["run", "--trace"])
        .arg(trace)
        .args(["--name", name, "--mode", mode, "--cap-secs"])
        .arg(cap_secs.to_string());
    for k in ["mem-cap-mb", "visible-every", "sha-file", "id-scheme"] {
        if let Some(v) = args.get(k) {
            cmd.arg(format!("--{k}")).arg(v);
        }
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::inherit());
    eprintln!("[{name}] {mode}: start (cap {cap_secs} s)");
    let t = std::time::Instant::now();
    let out = cmd.output().context("spawning the child run")?;
    if !out.status.success() {
        bail!("[{name}] {mode}: child failed with {}", out.status);
    }
    eprintln!(
        "[{name}] {mode}: done in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    serde_json::from_slice(&out.stdout).context("parsing the child's JSON")
}

fn cmd_artifact(args: &Args) -> Result<()> {
    let trace_dir = PathBuf::from(
        args.get("trace-dir")
            .unwrap_or("crates/deve-proto-bench/traces"),
    );
    let out_dir = PathBuf::from(args.get("out-dir").unwrap_or("docs/research"));
    let names: Vec<String> = args.get("traces").map_or_else(
        || ALL_TRACES.iter().map(ToString::to_string).collect(),
        |s| s.split(',').map(str::to_string).collect(),
    );
    let cap: f64 = args.num("cap-secs", 600.0)?;
    let ref_cap: f64 = args.num("ref-cap-secs", 300.0)?;
    std::fs::create_dir_all(&out_dir)?;
    for name in names {
        let path = trace_dir.join(format!("{name}.json"));
        let eg = child(&path, &name, "egwalker", cap, args)?;
        let reference = if args.switch("no-reference") {
            None
        } else {
            Some(child(&path, &name, "reference", ref_cap, args)?)
        };
        let art = build_artifact(eg, reference, args.get("date"))?;
        // A non-default ID scheme is an investigation, not the B1 run: it
        // gets its own file name.
        let suffix = match art.trace.id_scheme.as_str() {
            "trace" => String::new(),
            other => format!("-{other}"),
        };
        let file = out_dir.join(format!("{}-b1-{name}{suffix}.json", art.generated_utc_date));
        std::fs::write(&file, serde_json::to_string_pretty(&art)? + "\n")?;
        let a = &art.egwalker.apply_pass;
        eprintln!(
            "[{name}] wrote {}: events {}/{}, endContent {:?}, replay {:.2} s, B2 fires: {}",
            file.display(),
            a.events_reached,
            a.events_total,
            a.end_content.matched,
            a.total_replay_ns as f64 / 1e9,
            art.b2_triggered_on_this_trace
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = argv.split_first() else {
        bail!("usage: deve-proto-bench run|artifact ... (see the crate README)");
    };
    let args = Args::parse(rest)?;
    match cmd.as_str() {
        "run" => cmd_run(&args),
        "artifact" => cmd_artifact(&args),
        other => bail!("unknown command `{other}` (run | artifact)"),
    }
}
