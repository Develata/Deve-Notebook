"""Independently compare a matrix and its D89 conversion. Python 3.11+."""
import argparse
import json
import re
import tomllib
from pathlib import Path


def check(ok, message):
    if not ok:
        raise ValueError(message)


def typed(value):
    # TOML true and 1 compare equal as Python values.
    return json.dumps(value, sort_keys=True)


def check_layout(table, text):
    for key, items in table.items():
        if isinstance(items, list) and len(items) == 1:
            lines = re.findall(rf"(?m)^{re.escape(key)}[ \t]*=[ \t]*(.*)$", text)
            check(len(lines) == 1 and typed(tomllib.loads("v = " + lines[0])["v"]) == typed(items),
                  f"expected one-line {key}")


def compare(before, after, evidence):
    old, new = tomllib.loads(before), tomllib.loads(after)
    rows, converted = old.pop("flows"), new.pop("flows")
    check(typed(old) == typed(new), "top-level declarations changed")
    check(rows and len(rows) == len(converted), f"rows {len(rows)} -> {len(converted)}")
    parts = re.split(r"(?m)^\[\[flows\]\]$", after)
    check(len(parts) == 1 + len(rows), "unexpected flow headers")
    check_layout(new, parts[0])
    seen = set()
    for i, (a, b) in enumerate(zip(rows, converted, strict=True), 1):
        name = a["id"]
        check(name not in seen, f"duplicate ID {name}")
        seen.add(name)
        if "phase" in a or "audience" in a:
            del a["phase"], a["audience"]
            check("mode" in a, f"{name}: old mode missing")
        if "tests" in a:
            check(a.pop("mode", "automated") == "automated", f"{name}: unexpected test mode")
        else:
            check("mode" in a, f"{name}: missing mode")
        if evidence and "external" in a:
            path = a["external"]["artifact"]
            match = re.fullmatch(r"(?:target/acceptance|evidence)/(.+)", path)
            check(match, f"{name}: unknown artifact prefix")
            a["external"]["artifact"] = f"evidence/{match[1]}"
        for key in sorted(a.keys() | b.keys()):
            check(key in a and key in b and typed(a[key]) == typed(b[key]),
                  f"row {i} ({name}): {key} changed")
        check_layout(b, parts[i])
    print(f"{len(rows)} rows, {sum(len(r.get('tests', [])) for r in rows)} bindings, "
          f"{sum('external' in r for r in rows)} artifacts, "
          f"{len(before.splitlines())} -> {len(after.splitlines())} lines")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("before", type=Path)
    cli.add_argument("after", type=Path)
    cli.add_argument("--evidence", action="store_true", help="require the D99 artifact prefix")
    args = cli.parse_args()
    try:
        compare(args.before.read_bytes().decode(), args.after.read_bytes().decode(), args.evidence)
    except (ValueError, KeyError, TypeError, AttributeError, OSError) as error:
        raise SystemExit(f"comparison failed: {error}") from None
