#!/usr/bin/env python3
"""P2c-0 negative controls: apply a temporary source edit, run the trusted
replay tests, record which tests fail and where, restore, check SHA-256."""
import hashlib, json, re, subprocess, sys

ROOT = "/Users/develata/gitclone/Deve-Notebook-p2c"
SRC = ROOT + "/crates/deve-crdt/src/"
OUT = "/private/tmp/claude-501/s/505631173050/scratchpad/negctl4.log"

EG = "text/egwalker.rs"
WK = "text/egwalker/walker.rs"
CT = "text/egwalker/control.rs"
MT = "tree/moveop.rs"

CONTROLS = [
    ("A1-text cover ignores past", EG, [(
        "                    if past.contains(candidate, metrics)? {",
        "                    if past.contains(candidate, metrics)? || !admission {")],
     "group A", False),
    ("A1-tree cover ignores past", MT, [(
        "                if metrics.question(past, event.id, candidate)? {",
        "                if metrics.question(past, event.id, candidate)? || true {")],
     "group A", False),
    ("A2 k* = 0 in the entry", EG, [(
        "        let at = self.latest_critical(&parents, admission, metrics)?;",
        "        let at = if admission { self.latest_critical(&parents, admission, metrics)? } else { 0 };")],
     "group A or B", False),
    ("B1-text apply's pre-checks in the entry", EG, [(
        "        if admission {\n            metrics.judgment();\n            if self.store.find(&event.id).is_some() {",
        "        if true {\n            metrics.judgment();\n            if self.store.find(&event.id).is_some() {")],
     "group B", False),
    ("B2-text cover answered by Past", EG, [(
        "        if let Some(past) = self.supplied.as_deref_mut() {",
        "        let cover = matches!(self.source, WalkSource::Cover);\n        if let Some(past) = self.supplied.as_deref_mut().filter(|_| !cover) {")],
     "group B", False),
    ("B2-tree cover answered by a walk", MT, [(
        "        if let Some(past) = past {\n            for &candidate in candidates {",
        "        if let Some(past) = past.filter(|_| false) {\n            for &candidate in candidates {")],
     "group B", False),
    ("C1 no Lamport guard on tree Revert targets", MT, [(
        "                if applied.lamport >= lamport {\n                    return Err(\"tree revert: target Lamport order\".into());\n                }\n",
        "")],
     "trusted_tree_revert_later_lamport", True),
    ("C2 shift precondition as debug_assert", WK, [(
        "        if counts.get(i)? != 0 {\n            return Err(if r.kind.is_control() {\n                \"walker shift: moving control is ineffective\"\n            } else {\n                \"walker shift: moving primary is undone\"\n            });\n        }\n",
        "        debug_assert!(counts.get(i)? == 0, \"shift precondition\");\n")],
     "trusted_text_shift_after_incorrect_cover, trusted_point_shift_moving_control", True),
    ("C3 no past question for tree Revert targets", MT, [(
        "                if !metrics.question(past, event.id, target)? {",
        "                if false && !metrics.question(past, event.id, target)? {")],
     "trusted_tree_revert_cross_branch", True),
    ("C4 no ascending check on tree targets", MT, [(
        "        if targets.windows(2).any(|w| w[0] >= w[1]) {\n            return Err(invalid(\"tree revert: target order\"));",
        "        if admission && targets.windows(2).any(|w| w[0] >= w[1]) {\n            return Err(invalid(\"tree revert: target order\"));")],
     "trusted_rows_tree", True),
    ("C5 empty tree cover accepted", MT, [(
        "        if covers.is_empty() {\n            return Err(if admission {",
        "        if admission && covers.is_empty() {\n            return Err(if admission {")],
     "trusted_tree_undo_empty_cover", True),
    ("C6 unchecked subtraction in count_targets", WK, [(
        "                    p.dels\n                        .checked_sub(1)\n                        .ok_or(\"walker count targets: delete count underflow\")?",
        "                    p.dels - 1")],
     "trusted_text_count_targets_underflow", True),
    ("C7 unchecked subtraction in the prepare propagation", CT, [(
        "            old.checked_sub(1)\n                .ok_or(\"control contribute: count underflow\")?",
        "            old - 1")],
     "trusted_point_contribute_underflow", True),
    ("C8 walker delete locate back to expect", WK, [(
        "                        .locate(op.pos as usize, prep_metric)\n                        .map_err(|e| {\n                            if e == \"sequence locate: out of range\" {\n                                path.delete_position(false)\n                            } else {\n                                e\n                            }\n                        })?\n                        .ok_or_else(|| path.delete_position(true))?;",
        "                        .locate(op.pos as usize, prep_metric)\n                        .ok()\n                        .flatten()\n                        .expect(\"position validated against the prepare length\");")],
     "trusted_range_kept_walker, trusted_range_rebuild", True),
    ("C9 End as success for a delete with characters left", WK, [
        ("                    let (c, off) = self\n                        .seq\n                        .locate(op.pos as usize, prep_metric)",
         "                    let Some((c, off)) = self\n                        .seq\n                        .locate(op.pos as usize, prep_metric)"),
        ("                        .ok_or_else(|| path.delete_position(true))?;",
         "                    else {\n                        break;\n                    };")],
     "trusted_range_kept_walker, trusted_range_rebuild", True),
    ("R-text no past question for text Revert targets", EG, [(
        "                    if !past.contains(i, metrics)? {\n                        return Err(invalid(\"text revert: target outside past\"));",
        "                    if admission && !past.contains(i, metrics)? {\n                        return Err(invalid(\"text revert: target outside past\"));")],
     "trusted_text_revert_outside_past", True),
    ("R-tree empty tree Revert targets accepted", MT, [(
        "        if targets.is_empty() {\n            return Err(invalid(\"tree revert: empty targets\"));",
        "        if admission && targets.is_empty() {\n            return Err(invalid(\"tree revert: empty targets\"));")],
     "trusted_tree_revert_no_target", True),
    ("D1 effect flips accept a control target", WK, [(
        "                Kind::Undo | Kind::Revert => return Err(\"walker effect flips: control target\"),",
        "                Kind::Undo | Kind::Revert => {}")],
     "trusted_defensive_flips_of_a_control_op (lib)", False),
    ("G1 generator delete past the end made valid", "testkit/invalid.rs", [(
        "text(id, last, TextOp::Delete { pos: 0, len: far }),",
        "text(id, last, TextOp::Delete { pos: 0, len: 1 }),")],
     "trusted_generator_covers_every_defect", False),
    ("X1 tree Revert target asked twice", MT, [(
        "                if !metrics.question(past, event.id, target)? {",
        "                if !metrics.question(past, event.id, target)? || !metrics.question(past, event.id, target)? {")],
     "tree_ (exhaustive)", False),
    ("G2 generator sentinel ID not checked against applied IDs", "testkit/invalid.rs", [(
        ".find(|&v| v != id && !self.ids.contains(&OpId::from_u64(v)))",
        ".find(|&v| v != id)")],
     "trusted_generator_covers_every_defect", False),
    ("X2 text Revert target asked twice", EG, [(
        "                    if !past.contains(i, metrics)? {\n                        return Err(invalid(\"text revert: target outside past\"));",
        "                    if !past.contains(i, metrics)? || !past.contains(i, metrics)? {\n                        return Err(invalid(\"text revert: target outside past\"));")],
     "text_ (exhaustive)", False),
]


def sha(b):
    return hashlib.sha256(b).hexdigest()


def run(release, lib=False):
    cmd = ["cargo", "test", "--locked"] + (["--release"] if release else []) + [
        "-p", "deve-crdt", "--all-features"] + (["--lib", "trusted_"] if lib == "lib" else ["--test", "exhaustive"] if lib == "exhaustive" else ["--test", "trusted_replay"])
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=1500)
    out = p.stdout + p.stderr
    failed = re.findall(r"^    (\S*(?:trusted_|tree_|text_)\S+)$", out, re.M)
    if not failed:
        failed = sorted(set(re.findall(r"^test (\S*(?:trusted_|tree_|text_)\S+) \.\.\. FAILED$", out, re.M)))
    panics = {}
    for m in re.finditer(r"thread '(\S*(?:trusted_|tree_|text_)[^']+)' \(\d+\) panicked at ([^\n]+):\n([^\n]*(?:\n[^\n]*){0,2})", out):
        panics.setdefault(m.group(1), (m.group(2), m.group(3).strip()))
    compile_err = "error[" in out or "could not compile" in out
    summary = re.findall(r"^test result: .*$", out, re.M)
    return p.returncode, failed, panics, compile_err, summary, out


def main():
    only = set(sys.argv[1:])
    log = []
    for name, rel, edits, expect, release_too in CONTROLS:
        if only and not any(name.startswith(o) for o in only):
            continue
        path = SRC + rel
        orig = open(path, "rb").read()
        before = sha(orig)
        text = orig.decode()
        for old, new in edits:
            n = text.count(old)
            if n != 1:
                raise SystemExit(f"{name}: edit matches {n} times")
            text = text.replace(old, new)
        rec = {"control": name, "file": "crates/deve-crdt/src/" + rel, "expected": expect,
               "sha_before": before, "runs": []}
        try:
            open(path, "wb").write(text.encode())
            for release in ([False, True] if release_too else [False]):
                code, failed, panics, cerr, summary, out = run(release, "lib" if "(lib)" in expect else "exhaustive" if "(exhaustive)" in expect else "")
                rec["runs"].append({
                    "profile": "release" if release else "debug",
                    "exit": code, "compile_error": cerr, "failed": failed,
                    "where": {t: panics.get(t) for t in failed}, "summary": summary,
                    "tail": out[-1500:] if cerr or not failed else ""})
        finally:
            open(path, "wb").write(orig)
        after = sha(open(path, "rb").read())
        rec["sha_after"] = after
        rec["restored"] = before == after
        log.append(rec)
        print(json.dumps(rec, indent=1), flush=True)
        if not rec["restored"]:
            raise SystemExit(f"{name}: SHA mismatch after restore")
    with open(OUT, "a") as f:
        f.write(json.dumps(log, indent=1) + "\n")


main()
