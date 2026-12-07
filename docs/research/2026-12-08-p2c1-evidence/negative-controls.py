#!/usr/bin/env python3
"""P2c-1 negative controls: each a temporary product edit, the named tests
run, the file restored and its SHA-256 checked equal. Usage: negctl-p2c1.py [name...]"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path("/Users/develata/gitclone/Deve-Notebook-p2c")
LOG = pathlib.Path("/private/tmp/claude-501/s/505631173050/scratchpad/negctl-p2c1.log")
ENGINE = "crates/deve-ledger/src/store/engine.rs"
REPLAY = "crates/deve-ledger/src/store/replay.rs"
ST = ["cargo", "test", "--locked", "-p", "deve-ledger", "--features", "store,testkit",
      "--test", "store_reference"]
LIB = ["cargo", "test", "--locked", "-p", "deve-ledger", "--features", "store,testkit", "--lib"]

CONTROLS = [
    ("D text: load_text through the ordinary apply", ENGINE, [(
        "        let applied = text.replica.apply_admitted(&event, &mut past);\n"
        "        past.finish(applied, \"text replay\")?;\n"
        "        text.totals = next;\n"
        "        Ok(())\n",
        "        let _ = (next, past);\n"
        "        text.apply(&event, Limits::default())?\n"
        "            .map_err(|_| StoreError::StoreCorrupt(\"text replay\"))\n")],
     [ST + ["cold_replay"], LIB + ["group_f_1k"]]),
    ("D tree: load_tree through the ordinary apply", ENGINE, [(
        "        let applied = tree.apply_admitted(&event, &mut past);\n"
        "        past.finish(applied, \"tree replay\")\n",
        "        let _ = past;\n"
        "        tree_apply(&mut tree, &event).map_err(|_| StoreError::StoreCorrupt(\"tree replay\"))\n")],
     [ST + ["cold_replay"]]),
    ("E text: LogCorrupt as a panic in load_text", ENGINE, [(
        "        past.finish(applied, \"text replay\")?;\n",
        "        applied.unwrap();\n        past.finish(Ok(()), \"text replay\")?;\n")],
     [ST + ["cold_replay::corruption"]]),
    ("E tree: LogCorrupt as a panic in load_tree", ENGINE, [(
        "        past.finish(applied, \"tree replay\")\n",
        "        applied.unwrap();\n        past.finish(Ok(()), \"tree replay\")\n")],
     [ST + ["cold_replay::corruption"]]),
    ("F: admitted rows decoded with decode_kept", ENGINE, [(
        "        |value| versions.stored_admitted(kept_body(value)?),\n",
        "        |value| {\n"
        "            let Decoded { id, op } = decode_kept(versions, value)?;\n"
        "            Ok(AdmittedRow { id, op })\n"
        "        },\n")],
     [ST + ["cold_replay"], LIB + ["group_f_1k"]]),
    ("M1: the membership source always answers yes", REPLAY, [(
        "        let query = Query::new(self.rows, Index::R);\n",
        "        if candidate != OpId([0; 32]) {\n            return Ok(true);\n        }\n"
        "        let query = Query::new(self.rows, Index::R);\n")],
     [ST + ["cold_replay"]]),
    ("M2: a failed index read dropped when the kernel answers Err", REPLAY, [(
        "    if let Some(error) = error {\n        return Err(error);\n    }\n    result.map_err(|_| StoreError::StoreCorrupt(kernel))\n",
        "    let _ = error;\n    result.map_err(|_| StoreError::StoreCorrupt(kernel))\n")],
     [ST + ["cold_replay::corruption"]]),
    ("M1b: the membership source answers yes where the index says no", REPLAY, [(
        "        answer.map_err(|error| {\n",
        "        let answer = answer.map(|_| true);\n        answer.map_err(|error| {\n")],
     [ST + ["cold_replay"]]),
    ("M1c: for a document, the membership source answers yes where the index says no", REPLAY, [(
        "        answer.map_err(|error| {\n",
        "        let doc = matches!(self.op.target, deve_model::Target::Doc(_));\n        let answer = answer.map(|a| a || doc);\n        answer.map_err(|error| {\n")],
     [ST + ["cold_replay"]]),
    ("M3: a failed index read dropped when the kernel answers Ok (the pre-review finish)", REPLAY, [(
        "    if let Some(error) = error {\n        return Err(error);\n    }\n    result.map_err(|_| StoreError::StoreCorrupt(kernel))\n",
        "    result.map_err(|_| error.unwrap_or(StoreError::StoreCorrupt(kernel)))\n")],
     [LIB + ["settle_every_combination"], ST + ["cold_replay::corruption"]]),
]

want = set(sys.argv[1:])
results = json.loads(LOG.read_text()) if LOG.exists() and want else []
for name, rel, edits, cmds in CONTROLS:
    if want and not any(name.startswith(w) for w in want):
        continue
    f = ROOT / rel
    src = f.read_bytes()
    before = hashlib.sha256(src).hexdigest()
    text = src.decode()
    for old, new in edits:
        assert text.count(old) == 1, (name, old)
        text = text.replace(old, new)
    f.write_text(text)
    runs = []
    try:
        for cmd in cmds:
            r = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
            out = r.stdout + r.stderr
            failed = re.findall(r"^test (\S+) \.\.\. FAILED", out, re.M)
            where = re.findall(r"panicked at ([^\n]+)\n([^\n]*)", out)
            compile_error = "error[E" in out or "error: could not compile" in out
            runs.append({"cmd": " ".join(cmd[2:]), "exit": r.returncode, "failed": failed,
                         "compile_error": compile_error,
                         "where": [f"{a} {b}"[:240] for a, b in where[:6]],
                         "tail": out[-1200:] if not failed else ""})
    finally:
        f.write_bytes(src)
    after = hashlib.sha256(f.read_bytes()).hexdigest()
    results = [x for x in results if x["control"] != name]
    results.append({"control": name, "file": rel, "sha_before": before, "sha_after": after,
                    "restored": before == after, "runs": runs})
    print(name, "restored", before == after)
    for run in runs:
        print("  ", run["cmd"], "exit", run["exit"], "compile_error", run["compile_error"],
              "failed", len(run["failed"]), run["failed"][:6])
        for w in run["where"][:3]:
            print("     ", w)
LOG.write_text(json.dumps(results, indent=1))
