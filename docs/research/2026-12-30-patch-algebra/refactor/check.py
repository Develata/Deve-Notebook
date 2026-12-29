"""Build a standalone study against locked workspace libraries and public test vectors."""
import json
import os
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]


def run(work):
    env = dict(os.environ, CARGO_BUILD_JOBS="4", CARGO_INCREMENTAL="0", TMPDIR=str(work))
    build = ["cargo", "build", "--locked", "--offline", "-p", "deve-core", "--features",
             "testkit", "--message-format=json", "--target-dir", str(work)]
    output = subprocess.check_output(build, text=True, cwd=ROOT, env=env)
    crates = {}
    for line in output.splitlines():
        msg = json.loads(line)
        if msg["reason"] != "compiler-artifact":
            continue
        name = msg["target"]["name"]
        if name in ("deve_core", "deve_ledger", "deve_model"):
            lib, = [file for file in msg["filenames"] if file.endswith(".rlib")]
            assert name not in crates
            crates[name] = lib
    assert len(crates) == 3
    probe = HERE / "probe.rs"
    flags = ["--edition=2024", "--test", "-Dwarnings", "-L", f"dependency={work}/debug/deps"]
    for name, path in crates.items():
        flags.extend(["--extern", f"{name}={path}"])
    driver = subprocess.check_output(["rustup", "which", "clippy-driver"], text=True).strip()
    for args in [["rustfmt", "--edition=2024", "--check", probe],
                 [driver, *flags, "--emit=metadata", "-o", "probe.rmeta", probe],
                 ["rustc", *flags, "-o", "probe", probe]]:
        subprocess.run(args, cwd=work, env=env, check=True)
    b5 = json.loads((ROOT / "docs/research/2026-11-24-b5-vectors/vectors.json").read_text())
    p5 = json.loads((ROOT / "docs/research/2026-12-15-p5-vectors/vectors.json").read_text())
    with tempfile.TemporaryDirectory(dir=work) as sandbox:
        for name, row in [("g1", b5["ops"]["g1"]), ("gH", p5["p5_fixture_ops"]["gH"])]:
            for key in ("body", "op_id"):
                (Path(sandbox) / f"{name}.{key}").write_bytes(bytes.fromhex(row[key]))
        subprocess.run([work / "probe", "--test-threads=1", "--nocapture"],
                       cwd=sandbox, env=env, check=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        run(Path(tmp))
