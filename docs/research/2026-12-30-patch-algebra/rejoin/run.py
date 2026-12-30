"""Build in a fresh directory against the pinned, non-product adoption model."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
MODEL = HERE.parents[3] / "experiments" / "adoption-model"
SUITES = ("atomic", "start", "rights", "controls", "control_refusals", "release_causes",
          "agreement")


def build(work):
    env = dict(os.environ, TMPDIR=str(work), CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="4")
    args = ["cargo", "test", "--manifest-path", MODEL / "Cargo.toml", "--release", "--no-run",
            "--target-dir", work, "--offline", "--locked", "--message-format=json"]
    for name in SUITES:
        args.extend(["--test", name])
    logs = subprocess.check_output(args, cwd=HERE, env=env, text=True)
    libraries = {"adoption_model", "deve_crdt", "deve_model"}
    deps, tests = {}, {}
    for line in logs.splitlines():
        msg = json.loads(line)
        if msg["reason"] == "compiler-message":
            print(msg["message"]["rendered"])
        if msg["reason"] != "compiler-artifact":
            continue
        name = msg["target"]["name"]
        if name in libraries:
            artifact, = [f for f in msg["filenames"] if f.endswith(".rlib")]
            assert name not in deps
            deps[name] = artifact
        if name in SUITES:
            tests[name] = msg["executable"]
    assert tests.keys() == set(SUITES) and deps.keys() == libraries
    for name in SUITES:
        print("suite", name, flush=True)
        subprocess.run([tests[name], "--quiet", "--include-ignored"], env=env, cwd=work,
                       check=True, timeout=240)
    # The study library is dependency-free. Take the two kernel crates from the
    # ledger build as well, so all three workspace libraries use the same lockfile.
    wanted = {"deve_ledger", "deve_model", "deve_crdt"}
    args = ["cargo", "build", "-p", "deve-ledger", "--features", "testkit", "--locked",
            "--offline", "--target-dir", work / "ledger", "--message-format=json"]
    built = subprocess.check_output(args, cwd=HERE, env=env, text=True)
    deps = {"adoption_model": deps["adoption_model"]}
    for line in built.splitlines():
        msg = json.loads(line)
        if msg["reason"] == "compiler-artifact" and msg["target"]["name"] in wanted:
            lib = msg["target"]["name"]
            assert lib not in deps
            deps[lib], = [f for f in msg["filenames"] if f.endswith(".rlib")]
    assert deps.keys() == wanted | {"adoption_model"}
    return env, deps


def probe(work, env, deps, *, src=HERE / "probe.rs"):
    # A sibling experiment can reuse the same locked compiler inputs.
    flags = ["--edition=2024", "-Dwarnings", "-Copt-level=2", "-Coverflow-checks=yes",
             "-L", f"dependency={work}/ledger/debug/deps"]
    for lib, path in deps.items():
        flags.extend(["--extern", f"{lib}={path}"])
    driver = subprocess.check_output(["rustup", "which", "clippy-driver"], text=True).strip()
    for cmd in [["rustfmt", "--edition=2024", "--check", src],
                [driver, *flags, "--emit=metadata", "-o", "probe.rmeta", src],
                ["rustc", *flags, "-o", "probe", src],
                [work / "probe"]]:
        subprocess.run(cmd, env=env, cwd=work, check=True, timeout=150)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with TemporaryDirectory(dir=HERE) as folder:
        root = Path(folder)
        probe(root, *build(root))
