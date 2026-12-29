"""Run a read-only experiment against the locked Op v1 ledger and public B5 vectors."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
VECTORS = ROOT / "docs/research/2026-11-24-b5-vectors/vectors.json"


def run(work, source=HERE / "ledger.rs"):
    # No new manifest or dependency. Cargo supplies the precise files for this build.
    args = ["cargo", "build", "--offline", "--locked", "-p", "deve-ledger",
            "--features", "testkit", "--target-dir", str(work), "--message-format=json"]
    result = subprocess.check_output(args, cwd=ROOT, text=True,
                                     env=dict(os.environ, CARGO_BUILD_JOBS="4", CARGO_INCREMENTAL="0"))
    libraries = {}
    for line in result.splitlines():
        entry = json.loads(line)
        if entry["reason"] != "compiler-artifact":
            continue
        name = entry["target"]["name"]
        if name in ("deve_ledger", "deve_model"):
            lib, = [p for p in entry["filenames"] if p.endswith(".rlib")]
            assert name not in libraries
            libraries[name] = lib
    assert set(libraries) == {"deve_ledger", "deve_model"}
    flags = ["--edition=2024", "--test", "-Dwarnings", "-L", f"dependency={work}/debug/deps"]
    for name, path in libraries.items():
        flags.extend(["--extern", f"{name}={path}"])
    flags.append(str(source))
    driver = subprocess.check_output(["rustup", "which", "clippy-driver"], text=True).strip()
    subprocess.run([driver, *flags, "--emit=metadata", "-o", str(work / "check.rmeta")],
                   check=True, cwd=work)
    subprocess.run(["rustc", *flags, "-o", str(work / "check")], cwd=work, check=True)
    vectors = json.loads(VECTORS.read_text())
    (work / "R1").write_bytes(bytes.fromhex(vectors["repos"]["R1"]))
    (work / "root").write_bytes(bytes.fromhex(vectors["keys"]["R"]))
    for name in "g1 g2 c0 t0 uP k1 uA v1 tX g7 e1".split():
        op = vectors["ops"][name]
        for field in ("body", "signature", "op_id"):
            (work / f"{name}.{field}").write_bytes(bytes.fromhex(op[field]))
    subprocess.run([work / "check", "--test-threads=1", "--nocapture"], cwd=work, check=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with tempfile.TemporaryDirectory(dir=HERE) as tmp:
        run(Path(tmp))
