"""Check both exports against the pinned Git tree, including every non-patch path."""
import difflib
import hashlib
from pathlib import Path
import subprocess
import tarfile

REV = "7264efc68b994d59d3f0671571b5f629ee2f21ec"
ORIGIN = Path.home() / "gitclone/StickyMD"
ROOT = Path(__file__).resolve().parents[1]
exports = {
    "stickymd-src": ("scroll-latency", {"apps/stickymd-mac/src/platform/macos/input_latency.rs"}),
    "ime-src": ("ime-trace", {"crates/stickymd-desktop/src/shell/" + name + ".rs"
                              for name in ("handler", "presentation")}),
}
expected = {}
with subprocess.Popen(["git", "-C", ORIGIN, "archive", REV], stdout=subprocess.PIPE) as proc:
    with tarfile.open(fileobj=proc.stdout, mode="r|") as archive:
        for entry in archive:
            if entry.isfile():
                expected[entry.name] = hashlib.sha256(archive.extractfile(entry).read()).digest()
            elif not entry.isdir():
                raise ValueError(entry.name)
    if proc.wait():
        raise RuntimeError("archive failed")

print("source", REV, "files", len(expected))
for tree, (label, allowed) in exports.items():
    base = ROOT / "target" / tree
    actual = {str(p.relative_to(base)): hashlib.sha256(p.read_bytes()).digest()
              for p in base.rglob("*") if p.is_file()}
    diff = {p for p in expected.keys() | actual.keys() if expected.get(p) != actual.get(p)}
    print(tree, sorted(diff))
    if diff != allowed:
        raise ValueError("unexpected export delta")
    patch = ROOT / "patches" / f"stickymd-{label}.patch"
    delta = []
    for path in sorted(allowed):
        orig = subprocess.check_output(["git", "-C", ORIGIN, "show", f"{REV}:{path}"])
        delta.extend(difflib.diff_bytes(difflib.unified_diff, orig.splitlines(True),
                                        (base / path).read_bytes().splitlines(True),
                                        f"a/{path}".encode(), f"b/{path}".encode()))
    if b"".join(delta) != patch.read_bytes():
        raise ValueError("patch differs from rebuilt diff")
    print("verified", patch.name, hashlib.sha256(patch.read_bytes()).hexdigest())
