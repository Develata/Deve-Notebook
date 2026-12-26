"""Convert the reviewed acceptance matrix layout (D89). Python 3.11+."""
import argparse
import json
import os
import re
import tempfile
import tomllib
from pathlib import Path

HEADER = re.compile(r"(?m)^\[\[flows\]\]$")
REQUIRED = set("id outcome surface due spec covers state lane".split())
OPTIONAL = set("audience phase quote kind condition mode mode_reason tests external "
               "features heavy inputs packages control legacy".split())
LISTS = set("covers features inputs packages legacy".split())


def require(ok, message):
    if not ok:
        raise ValueError(message)


def strings(value):
    return isinstance(value, list) and all(isinstance(v, str) and v.strip() for v in value)


def compact_arrays(block, table):
    # Keep comments and commands verbatim. Only rewrite a known assignment
    # with one physical item line, and validate the result against parsed TOML.
    for key, value in table.items():
        if not isinstance(value, list) or len(value) != 1:
            continue
        lines = re.findall(rf"(?m)^{key} = .*", block)
        require(len(lines) == 1, f"unexpected {key} layout")
        if lines[0].rstrip().endswith("]"):
            require(tomllib.loads(lines[0]) == {key: value}, f"unexpected {key} line")
            continue
        pattern = rf"(?m)^{key} = \[\n[ \t]+(.+)\n\]$"
        block, count = re.subn(pattern, lambda m: f"{key} = [{m[1].rstrip().removesuffix(',')}]", block)
        require(count == 1, f"unsupported singleton {key}")
    return block


def compact(source, evidence):
    doc = tomllib.loads(source)
    require({"flows", "due", "closed"} <= doc.keys() <= {"flows", "due", "closed", "obligations"},
            "unknown or incomplete matrix")
    require(strings(doc["due"]) and strings(doc["closed"]), "expected lists of work items")
    for source_spec in doc.get("obligations", []):
        require({"spec", "kind"} <= source_spec.keys() <= {"spec", "kind", "prefix", "column", "surface"}
                and source_spec["kind"] in ("headings", "table", "literals"), "unknown obligation")
    rows = doc["flows"]
    parts = HEADER.split(source)
    require(rows and len(parts) == len(rows) + 1, "expected [[flows]] headers")
    parts[0] = compact_arrays(parts[0], {k: v for k, v in doc.items() if k != "flows"})
    seen = set()
    for i, row in enumerate(rows, 1):
        name = row["id"]
        require(REQUIRED <= row.keys() <= REQUIRED | OPTIONAL, f"{name}: unexpected fields")
        require(row["state"] in ("required", "planned", "conditional"), f"{name}: unknown state")
        require(all(strings(row[k]) and row[k] for k in row.keys() & LISTS), f"{name}: expected array")
        if "control" in row:
            require(row["control"].keys() == {"spec", "quote"}, f"{name}: unknown control")
        require(re.fullmatch("[a-z0-9_]+", name) and name not in seen, f"invalid or duplicate {name}")
        seen.add(name)
        block = parts[i]
        drop = []
        if "phase" in row or "audience" in row:
            require(row["audience"] in ("agent", "both", "human") and
                    row["phase"] in "1a 1b 2 3 4 5 5b 6a 6b 7 8 9".split(), f"{name}: old fields")
            drop.extend(["phase", "audience"])
        if "tests" in row:
            tests = row["tests"]
            require(isinstance(tests, list) and tests and "external" not in row and
                    all(t.keys() == {"binary", "test"} and
                        all(isinstance(v, str) and v.strip() for v in t.values()) for t in tests),
                    f"{name}: unexpected tests")
            if drop or "mode" in row:
                require(row["mode"] == "automated", f"{name}: non-automated tests")
                drop.append("mode")
        else:
            require(row["mode"] in ("automated", "agent", "review", "manual"), f"{name}: mode")
        if "external" in row:
            external = row["external"]
            require({"artifact", "fields"} <= external.keys() <= {"artifact", "fields", "reuse", "command"}
                    and strings(external["fields"]) and external["artifact"].startswith(("target/acceptance/", "evidence/")),
                    f"{name}: unknown external contract")
            if evidence and external["artifact"].startswith("target/acceptance/"):
                prefix = 'external = { artifact = "target/acceptance/'
                require(block.count("\n" + prefix) == 1, f"{name}: unexpected artifact layout")
                block = block.replace("\n" + prefix, '\nexternal = { artifact = "evidence/', 1)
                external["artifact"] = "evidence/" + external["artifact"].removeprefix("target/acceptance/")
        for key in drop:
            line = f'{key} = "{row.pop(key)}"\n'
            require(block.count("\n" + line) == 1, f"{name}: unexpected {key} layout")
            block = block.replace("\n" + line, "\n", 1)
        parts[i] = compact_arrays(block, row)
    result = "[[flows]]".join(parts)
    require(json.dumps(tomllib.loads(result), sort_keys=True) == json.dumps(doc, sort_keys=True),
            "unexpected change during conversion")
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("matrix", type=Path)
    cli.add_argument("--write", action="store_true", help="atomically replace the input after validation")
    cli.add_argument("--evidence", action="store_true", help="also migrate artifact paths (D99)")
    args = cli.parse_args()
    path = args.matrix
    source = path.read_bytes().decode()
    result = compact(source, args.evidence)
    if not args.write:
        print(result, end="")
    elif source != result:
        require(not path.is_symlink() and path.is_file(), "expected a regular matrix file")
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
            temp = Path(output.name)
            try:
                output.write(result.encode())
                output.close()
                temp.chmod(path.stat().st_mode & 0o777)
                require(path.read_bytes() == source.encode(), "matrix changed during conversion")
                os.replace(temp, path)
            finally:
                temp.unlink(missing_ok=True)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, AttributeError, OSError) as error:
        raise SystemExit(f"conversion refused: {error}") from None
