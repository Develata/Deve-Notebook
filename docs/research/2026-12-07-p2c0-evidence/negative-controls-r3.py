#!/usr/bin/env python3
"""Round-3 controls: each a temporary edit of testkit/invalid.rs, the generator
test run, the file restored and its SHA-256 checked."""
import hashlib
import json
import pathlib
import subprocess

ROOT = pathlib.Path("/Users/develata/gitclone/Deve-Notebook-p2c")
F = ROOT / "crates/deve-crdt/src/testkit/invalid.rs"
CONTROLS = [
    ("X3 next ID without wrapping", "*next_id = next_id.wrapping_add(1);", "*next_id += 1;"),
    ("X4 the first intent sentinel assumed free",
     "            .find(|&i| !self.intents.contains(&(author, i)))",
     "            .find(|&_i| true)"),
]
out = []
for name, old, new in CONTROLS:
    src = F.read_bytes()
    before = hashlib.sha256(src).hexdigest()
    text = src.decode()
    assert text.count(old) == 1, name
    F.write_text(text.replace(old, new))
    try:
        r = subprocess.run(
            ["cargo", "test", "--locked", "-p", "deve-crdt", "--all-features",
             "--test", "trusted_replay", "--", "trusted_generator_covers_every_defect"],
            cwd=ROOT, capture_output=True, text=True)
    finally:
        F.write_bytes(src)
    after = hashlib.sha256(F.read_bytes()).hexdigest()
    tail = r.stdout[-1500:] + r.stderr[-1500:]
    msg = [l for l in (r.stdout + r.stderr).splitlines() if "panicked" in l or "case panicked" in l]
    out.append({"control": name, "exit": r.returncode, "sha_before": before,
                "sha_after": after, "restored": before == after, "panics": msg[:4],
                "failed": "trusted_generator_covers_every_defect ... FAILED" in r.stdout})
    print(name, r.returncode, before == after, msg[:3])
json.dump(out, open("/private/tmp/claude-501/s/505631173050/scratchpad/negctl5.log", "w"), indent=1)
