"""Offline Linux probe. Mount only this directory and the two pinned crate archives."""
import hashlib
import tempfile
import os
from pathlib import Path
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
IMAGE = "rust@sha256:b92b8c8574f8f3b207fcb0912fb3e2de4041580b5934d90312d53938c9a038a9"
LIMIT = 512_000_000


def docker(study):
    return ["docker", "run", "--pull=never", "--rm", "-i", "--network=none",
            "-v", f"{study}:/study:ro", "-w", "/work"]


DOCKER = docker(HERE)

BUILD = r"""
test "$(uname -m)" = aarch64
rustc -V >&2
tar -xzf /redb.crate
tar -xzf /libc.crate
mkdir src
cp /study/*.rs src/
cat >Cargo.toml <<'TOML'
[workspace]
exclude = ["redb-5.0.0", "libc-0.2.191"]

[package]
name = "probe"
version = "0.0.0"
edition = "2024"

[[bin]]
name = "probe"
path = "src/probe.rs"

[dependencies]
redb = { path = "./redb-5.0.0" }
libc = "=0.2.191"

[patch.crates-io]
libc = { path = "./libc-0.2.191" }
TOML
cargo generate-lockfile --offline >&2
cargo rustc --offline --locked --release -- -D warnings >&2
cat target/release/probe
"""

RUN = r"""
test "$(cat /sys/fs/cgroup/memory.max)" = 512000000
test "$(cat /sys/fs/cgroup/memory.swap.max)" = 0
test "$(cat /sys/fs/cgroup/cpuset.cpus.effective)" = 0-1
cat >probe
chmod +x probe
if [ "$1" = crash ]; then
    python3 -B /study/crash.py
else
    ./probe capacity "$1" "$2"
fi
printf 'cgroup_peak=%s swap_peak=%s ' "$(cat /sys/fs/cgroup/memory.peak)" "$(cat /sys/fs/cgroup/memory.swap.peak)"
awk '{printf "%s=%s ",$1,$2} END {printf "\n"}' /sys/fs/cgroup/memory.events
test "$(cat /sys/fs/cgroup/memory.swap.peak)" = 0
awk '$1 ~ /^oom/ && $2 != 0 {exit 1}' /sys/fs/cgroup/memory.events
"""


def compile_probe(lint=False, study=HERE):
    lock = tomllib.loads((HERE.parents[3] / "Cargo.lock").read_text())
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/cache"
    mounts, sources = [], []
    for name, version in [("redb", "5.0.0"), ("libc", "0.2.191")]:
        package, = [p for p in lock["package"] if (p["name"], p["version"]) == (name, version)]
        src = next((p for p in cache.glob(f"*/{name}-{version}.crate")
                    if hashlib.sha256(p.read_bytes()).hexdigest() == package["checksum"]), None)
        if src is None:
            raise FileNotFoundError(f"missing pinned archive for {name} {version}")
        mounts.extend(["-v", f"{src}:/{name}.crate:ro"])
        sources.append(src)
    if lint:
        # The pinned official compiler image lacks Clippy. Use the repository's
        # pinned toolchain outside it, in a fresh, discarded workspace.
        with tempfile.TemporaryDirectory(dir=study) as d:
            path = Path(d)
            manifest = BUILD.split("<<'TOML'\n")[1].split("\nTOML")[0]
            (path / "Cargo.toml").write_text(manifest)
            (path / "src").mkdir()
            for f in study.glob("*.rs"):
                (path / "src" / f.name).write_bytes(f.read_bytes())
            for src in sources:
                subprocess.run(["tar", "-xzf", src], cwd=path, check=True)
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=path, check=True)
            for target in ([], ["--target", "x86_64-unknown-linux-gnu"]):
                subprocess.run(["cargo", "clippy", "--offline", "--locked", "--no-deps",
                                *target, "--", "-D", "warnings"], cwd=path, check=True)
        return
    binary = subprocess.check_output([*docker(study), *mounts, IMAGE, "sh", "-ec", BUILD])
    if not binary.startswith(b"\x7fELF"):
        raise ValueError("compiler did not produce an ELF file")
    return binary


def main():
    mode = sys.argv[1:] or ["all"]
    if mode == ["lint"]:
        compile_probe(lint=True)
        return
    if mode not in (["crash"], ["capacity"], ["all"]):
        raise SystemExit("run.py [all|crash|capacity|lint]")
    binary = compile_probe()
    print("binary", hashlib.sha256(binary).hexdigest(), flush=True)

    def run(*args):
        subprocess.run([*DOCKER, f"--memory={LIMIT}", f"--memory-swap={LIMIT}",
                        "--cpuset-cpus=0,1", IMAGE, "sh", "-ec", RUN, "--", *args],
                       input=binary, check=True)

    if mode != ["capacity"]:
        run("crash")
    if mode != ["crash"]:
        for trial in range(3):
            for size in (1024, 16384, 131072):
                layouts = ("packed", "normalized", "repeated")
                for layout in layouts[trial:] + layouts[:trial]:
                    run(layout, str(size))
        run("links", "4096")


if __name__ == "__main__":
    main()
