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
//!     [--no-reference] [--date YYYY-MM-DD] [--label L]
//!   Driver: for each trace, runs `run` twice in child processes (egwalker,
//!   then reference), strictly one at a time, and writes
//!   OUT_DIR/<date>-<L>-<trace>.json (L defaults to `b1`).
//!
//! deve-proto-bench spike2-setup ... | spike2-run ... | spike2-report ...
//!     | spike2-build-receipt ... | b3 ...
//!   B6 (`docs/work/1b-b6.md`): the persistence prototype's setup, the
//!   measured run, the report built from its receipt outside the cgroup, the
//!   build receipt, and the B3 micro-benchmarks. See each module's docs.
//! ```
//!
//! One trace per process, because peak figures cover a process's lifetime.

use anyhow::{Context, Result, bail};
use deve_proto_bench::args::Args;
use deve_proto_bench::convert::IdScheme;
use deve_proto_bench::measure::ReplayOptions;
use deve_proto_bench::run::{Mode, ModeOutput, build_artifact, run_file};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const ALL_TRACES: [&str; 8] = ["S1", "S2", "S3", "C1", "C2", "A1", "A2", "automerge-paper"];

/// The B1 replay options from `--cap-secs` (or `cap_flag`), `--mem-cap-mb`,
/// `--visible-every` and `--id-scheme`.
fn opts(args: &Args, cap_flag: &str, cap_default: f64) -> Result<ReplayOptions> {
    let cap: f64 = args.num(cap_flag, cap_default)?;
    let mem_mb: u64 = args.num("mem-cap-mb", 4096)?;
    Ok(ReplayOptions {
        cap: Duration::from_secs_f64(cap),
        visible_every: args.num("visible-every", 100)?,
        mem_cap_bytes: mem_mb * 1_000_000,
        id_scheme: IdScheme::parse(args.get("id-scheme").unwrap_or("trace"))?,
    })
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
    let opts = opts(args, "cap-secs", 600.0)?;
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
    // The file-name prefix: `b1` for the B1 campaign, `b2` for a rerun after
    // kernel work, and so on (B2 follow-up). The artifact's `schema` names
    // its format, not the campaign, and does not change.
    let label = args.get("label").unwrap_or("b1");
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
        let file = out_dir.join(format!(
            "{}-{label}-{name}{suffix}.json",
            art.generated_utc_date
        ));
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
        bail!(
            "usage: deve-proto-bench run|artifact|spike2-setup|spike2-run|spike2-report|spike2-build-receipt|b3|p0|p1 ... (see the crate README)"
        );
    };
    match cmd.as_str() {
        "run" => cmd_run(&Args::parse(rest, &[])?),
        "artifact" => cmd_artifact(&Args::parse(rest, &["no-reference"])?),
        "spike2-setup" => deve_proto_bench::spike2::cmd_setup(rest),
        "spike2-run" => deve_proto_bench::spike2::cmd_run(rest),
        "spike2-report" => deve_proto_bench::spike2::cmd_report(rest),
        #[cfg(feature = "metrics")]
        "spike2-saturate" => deve_proto_bench::spike2::cmd_saturate(rest),
        #[cfg(feature = "metrics")]
        "spike2-calibrate" => deve_proto_bench::spike2::cmd_calibrate(rest),
        #[cfg(feature = "metrics")]
        name if name.starts_with("p2d-") => deve_proto_bench::p2d::cmd(name, rest),
        "spike2-build-receipt" => deve_proto_bench::spike2::cmd_build_receipt(rest),
        "b3" => deve_proto_bench::b3::cmd(rest),
        "p0" => deve_proto_bench::p0::cmd(rest),
        "p1" => deve_proto_bench::p1::cmd(rest),
        other => {
            bail!(
                "unknown command `{other}` (run | artifact | spike2-setup | spike2-run | spike2-report | spike2-build-receipt | b3 | p0 | p1)"
            )
        }
    }
}
