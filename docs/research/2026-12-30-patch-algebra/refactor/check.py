"""Build a standalone study against locked workspace libraries and public test vectors."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]


def build(work, release, probe, *, test, extra=()):
    env = dict(os.environ, CARGO_BUILD_JOBS="4", CARGO_INCREMENTAL="0", TMPDIR=str(work))
    build = ["cargo", "build", "--locked", "--offline", "-p", "deve-core", "--features",
             "testkit", "--message-format=json", "--target-dir", str(work)]
    profile = "release" if release else "debug"
    if release:
        build.append("--release")
    output = subprocess.check_output(build, text=True, cwd=ROOT, env=env)
    required = {"deve_core", "deve_ledger", "deve_model", *extra}
    crates = {}
    for line in output.splitlines():
        msg = json.loads(line)
        if msg["reason"] != "compiler-artifact":
            continue
        name = msg["target"]["name"]
        if name in required:
            lib, = [file for file in msg["filenames"] if file.endswith(".rlib")]
            assert name not in crates
            crates[name] = lib
    assert crates.keys() == required
    flags = ["--edition=2024", "-Dwarnings", "-L", f"dependency={work}/{profile}/deps"]
    if test:
        flags.append("--test")
    if release:
        # The workspace produces ThinLTO inputs. Let the pinned Rust compiler
        # consume their bitcode before invoking the platform linker.
        flags.extend(["-O", "-Clto=thin", "-Ccodegen-units=1"])
    for name, path in crates.items():
        flags.extend(["--extern", f"{name}={path}"])
    driver = subprocess.check_output(["rustup", "which", "clippy-driver"], text=True).strip()
    for args in [["rustfmt", "--edition=2024", "--check", probe],
                 [driver, *flags, "--emit=metadata", "-o", "probe.rmeta", probe],
                 ["rustc", *flags, "-o", "probe", probe]]:
        subprocess.run(args, cwd=work, env=env, check=True)
    return env


def seed(sandbox):
    b5 = json.loads((ROOT / "docs/research/2026-11-24-b5-vectors/vectors.json").read_text())
    p5 = json.loads((ROOT / "docs/research/2026-12-15-p5-vectors/vectors.json").read_text())
    for name, row in [("g1", b5["ops"]["g1"]), ("gH", p5["p5_fixture_ops"]["gH"])]:
        for key in ("body", "op_id"):
            (Path(sandbox) / f"{name}.{key}").write_bytes(bytes.fromhex(row[key]))


def run(work, release=False):
    env = build(work, release, HERE / "probe.rs", test=True)
    with tempfile.TemporaryDirectory(dir=work) as sandbox:
        seed(sandbox)
        tests = [work / "probe", "--test-threads=1", "--nocapture"]
        if release:
            tests.append("--include-ignored")
        subprocess.run(tests, cwd=sandbox, env=env, check=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="optimize both the libraries and study")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        run(Path(tmp), release=args.release)
