#!/usr/bin/env python3
"""The evidence of three rows of the phase exit (P8), from a clean commit:

  python3 -I scripts/p8-evidence.py workspace-store    # build_workspace_store
  python3 -I scripts/p8-evidence.py model-wasm         # build_model_wasm
  python3 -I scripts/p8-evidence.py legacy-mapping     # phase2_legacy_mapping

It prints one JSON object, which goes to the row's artifact. It ends with 1 when the verdict
is FAIL, and says why on stderr. `legacy-mapping --mapping FILE` reads another copy of
docs/work/2-p8.md, for the controls.
"""

import collections
import hashlib
import json
import pathlib
import platform
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MAPPING = ROOT / "docs/work/2-p8.md"
DISPOSITION = re.compile(r"`(test|retire|Phase \d)`")
# Where the files of the named tests are, by the rules of the mapping's "How to read".
PRODUCT = re.compile(r"(cli_\w+|ipc_\w+|host\w*|entry)\.rs$")
LIBRARIES = ["crates/deve-core/tests", "crates/deve-ledger/tests"]


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, cwd=ROOT).stdout


def build(*arguments):
    command = ["cargo", "build", "--locked", *arguments]
    done = subprocess.run(command, stdout=subprocess.PIPE, text=True, cwd=ROOT)
    return " ".join(command), done


def workspace_store():
    features = ["deve-ledger/store"]
    command, done = build("--workspace", "--features", ",".join(features))
    return {"command": command, "enabled_features": features, "exit_code": done.returncode}, []


def model_wasm():
    target = "wasm32-unknown-unknown"
    command, done = build("-p", "deve-model", "--target", target,
                          "--message-format=json-render-diagnostics")
    made = []
    for line in done.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and message["target"]["name"] == "deve_model":
            made += [pathlib.Path(name) for name in message["filenames"] if name.endswith(".rlib")]
    record = {"command": command, "target": target, "exit_code": done.returncode, "output": None}
    if len(made) != 1:
        return record, [f"{len(made)} rlib files of deve-model, not one"]
    record["output"] = {"file": made[0].name, "bytes": made[0].stat().st_size,
                        "sha256": hashlib.sha256(made[0].read_bytes()).hexdigest()}
    return record, []


def tables(text):
    """Each table as (heading over it, header cells, rows of cells)."""
    found, heading, current = [], "", None
    for line in text.split("\n"):
        if line.startswith("#"):
            heading, current = line.lstrip("# "), None
        elif line.startswith("|"):
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            if current is None:
                current = (heading, cells, [])
                found.append(current)
            elif not set("".join(cells)) <= set("-: "):
                current[2].append(cells)
        else:
            current = None
    return found


def case_of(part):
    return re.sub(r"(\.[a-z]|(?<=\d)[a-z])$", "", part)


def input_of(heading):
    for word, name in [("acceptance-cases", "cases"), ("features/", "features"),
                       ("operations/", "operations"), ("plan/", "plan")]:
        if word in heading:
            return name
    return None


def test_file(name, previous):
    """The one source file of `file.rs::path`, or None."""
    file, _, path = name.partition("::")
    file = file or previous
    if file == "cli_recover.rs" and path.startswith("check::"):
        places = ["apps/deve/tests/cli_recover/check.rs"]
    elif file == "initialization.rs":
        places = [f"apps/deve/src/identity_tests/{file}"]
    elif file == "path.rs":
        places = [f"apps/deve/src/cli/{file}"]
    elif PRODUCT.fullmatch(file):
        places = [f"apps/deve/tests/{file}"]
    else:
        places = [f"{library}/{file}" for library in LIBRARIES]
    there = [ROOT / place for place in places if (ROOT / place).is_file()]
    return (file, there[0] if len(there) == 1 else None)


def named_tests(where, problems, part):
    found, file = [], ""
    for name in re.findall(r"`([^`]*::[^`]*)`", where):
        file, source = test_file(name, file)
        function = name.rsplit("::", 1)[1]
        attribute = rf"#\[(?:tokio::)?test[^\]]*\](?:\s*#\[[^\]]*\])*\s*(?:async )?fn {function}\b"
        macro = rf"proptest!.*\bfn {function}\b"
        text = source.read_text() if source else ""
        if not (re.search(attribute, text) or re.search(macro, text, re.S)):
            problems.append(f"{part}: no test {file}::{name.split('::', 1)[1]}")
        found.append(f"{file}::{name.split('::', 1)[1]}")
    return found


def legacy_mapping(mapping):
    text = mapping.read_text()
    all_tables, problems, parts, seen = tables(text), [], [], collections.Counter()
    for heading, header, rows in all_tables:
        kind = input_of(heading)
        if not kind or "Disposition" not in header:
            continue
        for row in rows:
            cells = dict(zip(header, row))
            key = cells.get("Part") or f"{heading.split(',')[0].strip('`')} {cells.get('Section')}"
            seen[key] += 1
            disposition = cells.get("Disposition", "")
            if disposition == "As above" and kind == "plan":
                continue
            match = DISPOSITION.fullmatch(disposition)
            if not match:
                problems.append(f"{key}: not one disposition: {disposition!r}")
                continue
            parts.append({"part": key, "input": kind, "disposition": match[1],
                          "where": cells.get("Where", "")})
    problems += [f"{key}: {times} rows" for key, times in seen.items() if times != 1]

    by_name = {part["part"]: part for part in parts}
    retirements = {row[0] for heading, header, rows in all_tables
                   if heading == "Retirements" for row in rows}
    used = set()
    for part in parts:
        where = part["where"]
        if part["disposition"] == "test":
            part["tests"] = named_tests(where, problems, part["part"])
            if not part["tests"]:
                # A section may name the parts whose tests answer it.
                names = re.findall(r"STORE-\d{3}[A-Z]?|\w+_\w+\.[a-z]\b", where)
                answers = [p for p in parts if p["part"] in names or case_of(p["part"]) in names]
                if not names or any(p["disposition"] != "test" for p in answers) or not all(
                        any(n in (p["part"], case_of(p["part"])) for p in answers) for n in names):
                    problems.append(f"{part['part']}: names no test")
                part["answered_by"] = names
        elif part["disposition"] == "retire":
            items = re.findall(r"\bR\d+\b", where)
            used.update(items)
            if not items or set(items) - retirements:
                problems.append(f"{part['part']}: no retirement of the table: {where!r}")
    problems += [f"{item}: no part is retired by it" for item in sorted(retirements - used)]
    # A reason may rest on tests too.
    for heading, _, rows in all_tables:
        for row in rows if heading == "Retirements" else []:
            named_tests(row[-1], problems, row[0])

    counts = collections.Counter((p["input"], p["disposition"].split()[0]) for p in parts)
    rows = [[counts[kind, d] for d in ("test", "Phase", "retire")]
            for kind in ("cases", "features", "operations", "plan")]
    rows.append([sum(column) for column in zip(*rows)])
    rows = [[sum(row), *row] for row in rows]
    cases = collections.defaultdict(set)
    for part in parts:
        if part["input"] != "plan" and " item " not in part["part"]:
            cases[case_of(part["part"])].add(part["disposition"])
    whole = collections.Counter(
        "Split" if len(d) > 1 else
        {"test": "`test`", "retire": "`retire`"}.get(min(d), "A later phase")
        for d in cases.values())
    later = collections.Counter(int(p["disposition"].split()[1]) for p in parts
                                if p["disposition"].startswith("Phase"))

    stated = {}
    for _, header, table in all_tables:
        if header[0] in ("Input", "Whole case"):
            stated[header[0]] = table
    said_rows = [[int(cell.strip("*")) for cell in row[1:]] for row in stated.get("Input", [])]
    if said_rows != rows:
        problems.append(f"the counts by part are {rows}, the file says {said_rows}")
    said_whole = {row[0]: int(row[1]) for row in stated.get("Whole case", [])}
    if said_whole != dict(whole):
        problems.append(f"the counts by case are {dict(whole)}, the file says {said_whole}")
    sentence = re.search(r"The later phases are (.*?)\. The", text)
    said_later = {}
    if sentence:
        for phases, count in re.findall(r"([\d, and]+)\((\d+)", sentence[1].replace(" parts", "")):
            said_later.update({int(n): int(count) for n in re.findall(r"\d", phases)})
    if said_later != dict(later):
        problems.append(f"the later phases are {dict(later)}, the file says {said_later}")

    baseline = re.search(r"\*\*Baseline:\*\* `[^`]+` at `([0-9a-f]+)`", text)
    if not baseline:
        problems.append("no baseline")
    record = {
        "command": "python3 -I scripts/p8-evidence.py legacy-mapping",
        "legacy_baseline": baseline and baseline[1],
        "dispositions": {"parts": len(parts), "test": rows[-1][1], "later_phase": rows[-1][2],
                         "retire": rows[-1][3], "cases": len(cases)},
        "disposition_evidence": parts,
    }
    return record, problems


def main(arguments):
    mapping = MAPPING
    if len(arguments) == 3 and arguments[:2] == ["legacy-mapping", "--mapping"]:
        mapping, arguments = pathlib.Path(arguments[2]).resolve(), arguments[:1]
    rows = {"workspace-store": workspace_store, "model-wasm": model_wasm,
            "legacy-mapping": lambda: legacy_mapping(mapping)}
    if len(arguments) != 1 or arguments[0] not in rows:
        sys.exit(__doc__)
    record, problems = rows[arguments[0]]()
    if record.get("exit_code"):
        problems.append(f"cargo ended with {record['exit_code']}")
    for problem in problems:
        print(f"FAIL: {problem}", file=sys.stderr)
    head = {
        "source_sha": output("git", "rev-parse", "HEAD").strip(),
        "dirty": bool(output("git", "status", "--porcelain", "--untracked-files=no").strip()),
        "toolchain": output("rustc", "--version").strip(),
        "os": f"{platform.system()} {platform.release()} {platform.machine()}",
    }
    print(json.dumps({**head, **record, "verdict": "FAIL" if problems else "PASS"}, indent=2))
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
