#!/usr/bin/env python3
"""Markdown summary of negctl-p2c1.log. Usage: negsum-p2c1.py <log> <out.md> <sha>"""
import json
import sys

log = json.load(open(sys.argv[1]))
out = [f"# P2c-1 negative controls on `{sys.argv[3]}`", "",
       "Each a temporary product edit, the tests run, the file restored with its SHA-256 checked.", ""]
for r in log:
    out.append(f"## {r['control']}")
    out.append("")
    out.append(f"- file `{r['file']}`; SHA-256 before `{r['sha_before']}`, after `{r['sha_after']}`, restored: {r['restored']}")
    for run in r["runs"]:
        failed = ", ".join(f"`{f.split('::')[-1]}`" for f in run["failed"])
        out.append(f"- `cargo test {run['cmd']}`: exit {run['exit']}, compile error {run['compile_error']}; failed: {failed}")
        for w in run["where"][:4]:
            out.append("  - " + " ".join(w.split())[:220])
    out.append("")
open(sys.argv[2], "w").write("\n".join(out))
print(len(log))
