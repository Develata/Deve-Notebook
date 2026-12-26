#!/usr/bin/env python3
"""ADR 0026. Run the public editor and renderer tests in an outside host.

Requires Python 3.11+ and a populated Cargo cache. Print the dependency
tree on stdout and test results on stderr. --controls also checks that an
unbuilt platform dependency and a disabled layout suite cannot pass.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import tomllib


ROOT = Path(__file__).resolve().parents[1]
CRATES = ROOT / "crates"
FORBIDDEN = {"deve-core", "deve-ledger", "redb"}
REQUIRED = {
    "two_hosts::both_hosts_replay_one_stream",
    "visual::delimiter_conversion_preserves_inner_characters_and_is_atomic_at_the_limit",
    "visual::the_last_hit_and_the_selection_follow_different_neighbors",
    "visual::unicode_selection_is_erased_even_if_a_formula_is_near_the_head",
}


def quote(path):
    return json.dumps(str(path), ensure_ascii=False)


def fixture(directory):
    # A fresh resolver keeps features of workspace siblings out. Reuse
    # exactly the public API tests, without their crate's dev-dependencies.
    tests = CRATES / "deve-editor/tests"
    (directory / "public.rs").write_text(
        f"""#[path = {quote(tests / "replay/session.rs")}]
pub mod session;
#[path = {quote(tests / "replay/two_hosts.rs")}]
pub mod two_hosts;
#[path = {quote(tests / "visual.rs")}]
pub mod visual;
""", encoding="utf-8")
    (directory / "Cargo.toml").write_text(
        f"""[workspace]
resolver = "3"

[package]
name = "outside-host"
version = "0.0.0"
edition = "2024"
publish = false

[features]
default = ["layout"]
layout = ["deve-editor/layout"]

[dependencies]
deve-editor = {{ path = {quote(CRATES / "deve-editor")}, default-features = false }}
deve-render = {{ path = {quote(CRATES / "deve-render")} }}

[[test]]
name = "public"
path = "public.rs"
""", encoding="utf-8")


def pins(directory):
    with (directory / "Cargo.lock").open("rb") as file:
        return {(p["name"], p["version"], p.get("source"), p.get("checksum"))
                for p in tomllib.load(file)["package"]}


def cargo(directory, command, *args):
    # Invoke at ROOT to use the project's toolchain also for the temporary host.
    return subprocess.check_output(
        ["cargo", command, "--manifest-path", directory / "Cargo.toml",
         "--offline", "--color", "never", *args],
        cwd=ROOT, text=True,
        env={**os.environ, "CARGO_TARGET_DIR": str(directory / "target"),
             "CARGO_INCREMENTAL": "0"},
    )


def tree(directory):
    # The extra root requires its own lock entry. Seed it with the workspace
    # lock and reject every new package or changed version before building.
    (directory / "Cargo.lock").write_bytes((ROOT / "Cargo.lock").read_bytes())
    args = ("--prefix", "none", "--target", "all", "-e", "normal,build,dev")
    cargo(directory, "tree", *args)
    extra = pins(directory) - pins(ROOT) - {("outside-host", "0.0.0", None, None)}
    if extra:
        raise ValueError(f"unreviewed dependencies {extra}")
    return cargo(directory, "tree", "--locked", *args)


def packages(output):
    names = [line.split()[0] for line in output.splitlines() if line.strip()]
    if not names or names[0] != "outside-host":
        raise ValueError("wrong root")
    if not {"deve-editor", "deve-render", "comrak"} <= set(names):
        raise ValueError("missing library")
    bad = set(names) & FORBIDDEN
    if bad:
        raise ValueError(f"forbidden packages {sorted(bad)}")


def tests(directory, *options):
    return cargo(directory, "test", "--locked", "--test", "public", *options,
                 "--", "--format", "pretty", "--test-threads=1")


def passed(output):
    prefix, suffix = "test ", " ... ok"
    names = {s[len(prefix):-len(suffix)] for s in output.splitlines()
             if s.startswith(prefix) and s.endswith(suffix)}
    missing = REQUIRED - names
    if missing:
        raise ValueError(f"missing tests {sorted(missing)}")
    summary = (f"test result: ok. {len(names)} passed; 0 failed; 0 ignored; "
               "0 measured; 0 filtered out;")
    if summary not in output:
        raise ValueError("incomplete test run")


def rejected(check, data, reason):
    try:
        check(data)
    except ValueError as error:
        if reason not in str(error):
            raise
        print("Rejected", error, file=sys.stderr)
        return
    raise ValueError(f"negative control passed for {reason}")


def controls(directory, graph):
    for name in sorted(FORBIDDEN):
        rejected(packages, graph + f"\n{name} v0.0.0\n", name)
    rejected(packages, "", "wrong root")
    rejected(packages, "outside-host v0.0.0\n", "missing library")
    rejected(passed, tests(directory, "--no-default-features"), "missing tests")
    # This dependency is invisible to a host-only tree on macOS and Linux.
    with (directory / "Cargo.toml").open("a", encoding="utf-8") as file:
        file.write(f"""
[target.'cfg(windows)'.dependencies]
deve-ledger = {{ path = {quote(CRATES / "deve-ledger")} }}
""")
    rejected(packages, tree(directory), "deve-ledger")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--controls", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="deve-outside-") as tmp:
        directory = Path(tmp).resolve()
        fixture(directory)
        graph = tree(directory)
        packages(graph)
        print(graph, end="")
        results = tests(directory)
        print(results, file=sys.stderr)
        passed(results)
        if args.controls:
            controls(directory, graph)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        if error.stdout:
            print(error.stdout, file=sys.stderr)
        sys.exit(str(error))
    except (OSError, ValueError) as error:
        sys.exit(str(error))
