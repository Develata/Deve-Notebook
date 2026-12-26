#!/usr/bin/env python3
"""Pair the pictures of the math tests with LaTeX, for review by eye.

    latex-pairs.py CAPTURE [OUTPUT] [--expect DIGEST]

CAPTURE holds corpus/ and commands/ from the Rust pictures test, with
its --nocapture output in corpus.log and commands.log. With no OUTPUT,
check the capture and print its digest without running TeX. Take the pictures
in a fresh directory on this checkout. A digest detects later changes to
inputs, but cannot date old pictures. OUTPUT must be a new directory.
OUTPUT contains index.html and, on completion, manifest.json. The manifest
binds the page, the exact TeX inputs and both sets of PNGs to the capture.
Only run this on a trusted checkout. Only its own formulas go to TeX.
"""
import argparse
import hashlib
import html
import json
import re
import runpy
import struct
import subprocess
import sys
import zlib
from pathlib import Path

CRATE = Path(__file__).resolve().parents[1]
ROOT = CRATE.parents[1]
STUDY = ROOT / "docs/research/2026-12-21-math-coverage/corpus.txt"
SIZES = CRATE / "scripts/latex-sizes.py"
RULES = runpy.run_path(str(SIZES))
COUNTS = {"corpus": 115, "commands": 88}

# These four need more than the packages used for measuring boxes.
MATH = ("xelatex", r"\usepackage{unicode-math}\setmathfont{latinmodern-math.otf}")
EXTRA = {
    "corpus-067": MATH,
    "corpus-073": ("xelatex", r"\usepackage{xeCJK}\setCJKmainfont{FandolSong-Regular.otf}"),
    "corpus-108": MATH,
    "corpus-114": ("pdflatex", r"\usepackage{braket}"),
}


def cases(name):
    table = CRATE / f"src/math/tests/{name}.txt"
    lines = table.read_text(encoding="utf-8").splitlines()
    study = STUDY.read_text(encoding="utf-8").splitlines()
    if len(lines) != COUNTS[name] or len(study) != COUNTS["corpus"]:
        raise ValueError(f"unexpected sample count in {table} or {STUDY}")
    for i, line in enumerate(lines):
        label, state, _, _, _ = line.split("\t")
        formula = label
        if name == "corpus":
            if label != f"{i:03}":
                raise ValueError(f"expected sample {i:03}, got {label}")
            _, formula = study[i].split("|", 1)
        if not formula or state not in {"Clean", "Marked", "Blank", "Failed"}:
            raise ValueError(f"invalid sample {name}-{i:03}")
        yield formula, state


def check_log(text, samples):
    prefix = "test math::tests::picture::pictures ... "
    summary = "test result: ok. 1 passed; 0 failed; 0 ignored;"
    lines = re.findall(r"^(\d+ .*)$", text.replace(prefix, ""), re.M)
    expected = [f"{i:03} {state} {formula}" for i, (formula, state) in enumerate(samples)]
    if (lines != expected or text.count(prefix) != 1
            or text.count("test result:") != 1 or summary not in text):
        raise ValueError("picture log incomplete or different from current samples")


def ppm(path, blank):
    data = path.read_bytes()
    header = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\n", data)
    if not header:
        raise ValueError(f"bad P6 header in {path}")
    w, h = map(int, header.groups())
    pixels = data[header.end():]
    if not w or not h or len(pixels) != 3 * w * h:
        raise ValueError(f"bad P6 dimensions in {path}")
    if (pixels.count(255) == len(pixels)) != blank:
        raise ValueError(f"expected {'blank' if blank else 'visible'} picture in {path}")
    return w, h, pixels


def at_edge(picture):
    """Ink touching a border can hide part of a zero-sized box."""
    w, _, pixels = picture
    row = 3 * w
    sides = (0, 1, 2, row - 3, row - 2, row - 1)
    return min(pixels[:row] + pixels[-row:]) < 255 or any(min(pixels[i::row]) < 255 for i in sides)


def capture(folder):
    # Bind names to pixels as well as to sources. The Rust log alone cannot
    # distinguish two pictures exchanged after the test wrote them.
    files = [STUDY, SIZES, Path(__file__).resolve(), ROOT / "Cargo.lock", ROOT / "Cargo.toml",
             ROOT / "rust-toolchain.toml",
             CRATE / "Cargo.toml", *(p for p in (CRATE / "src").rglob("*") if p.is_file())]
    inputs = {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
    rows = []
    for name, count in COUNTS.items():
        samples = list(cases(name))
        check_log((folder / f"{name}.log").read_text(encoding="utf-8"), samples)
        images = folder / name
        if {p.name for p in images.iterdir()} != {f"{i:03}.ppm" for i in range(count)}:
            raise ValueError(f"wrong set of pictures in {images}")
        for i, (formula, state) in enumerate(samples):
            key = f"{name}-{i:03}"
            picture = ppm(images / f"{i:03}.ppm", state in {"Blank", "Failed"})
            w, h, pixels = picture
            inputs[key] = [w, h, hashlib.sha256(pixels).hexdigest()]
            rows.append((key, formula, state, picture))
    return rows, hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()


def document(key, formula):
    if key in EXTRA:
        engine, package = EXTRA[key]
        lines = [r"\documentclass[10pt,border=10pt]{standalone}", r"\usepackage{amsmath}",
                 package, r"\begin{document}", rf"$\displaystyle {formula}$", r"\end{document}"]
        return engine, package, "\n".join(lines) + "\n"

    declaration = re.match(RULES["DECLARATION"], formula)
    head = declaration[0] if declaration else ""
    expr = formula[len(head):]
    packages = [p for p, uses in RULES["OWN"].items() if any(cmd in formula for cmd in uses)]
    if head.startswith(r"\DeclarePairedDelimiter{\abs}"):
        packages.remove("physics")  # The example defines its own \abs.
    if re.match(RULES["DISPLAYS"], expr):
        display = expr if expr.startswith(r"\begin{") else rf"\[{expr}\]"
        box = (r"\vbox{\hsize=34.5em\textwidth=\hsize\linewidth=\hsize\columnwidth=\hsize"
               r"\noindent\strut\par " + display + r"\par}")
    else:
        box = r"\hbox{$\displaystyle " + expr + "$}"
    packages = ",".join([RULES["PACKAGES"], *packages])
    lines = [r"\documentclass[10pt]{article}", rf"\usepackage{{{packages}}}", head,
             r"\begin{document}", r"\newbox\DeveCase", r"\setbox\DeveCase=" + box,
             r"\pdfhorigin=10pt\pdfvorigin=10pt",
             r"\pdfpagewidth=\dimexpr\wd\DeveCase+20pt\relax",
             r"\pdfpageheight=\dimexpr\ht\DeveCase+\dp\DeveCase+20pt\relax",
             r"\shipout\box\DeveCase", r"\end{document}"]
    return "pdflatex", "", "\n".join(lines) + "\n"


def reference(folder, engine, source):
    (folder / "ref.tex").write_text(source, encoding="utf-8")
    with (folder / "build.log").open("wb") as log:
        def run(*args):
            subprocess.run(args, cwd=folder, stdout=log, stderr=subprocess.STDOUT,
                           check=True, timeout=40)

        run(engine, "-no-shell-escape", "-halt-on-error", "-interaction=nonstopmode", "ref.tex")
        lines = (folder / "ref.log").read_text(errors="replace").splitlines()
        if any(re.search(r"Missing character:|Overfull |^!", line) for line in lines):
            raise ValueError(f"incomplete rendering in {folder}/ref.log")
        pages = subprocess.check_output(["pdfinfo", "ref.pdf"], cwd=folder, timeout=40)
        if not re.search(rb"^Pages:\s+1$", pages, re.M):
            raise ValueError(f"expected one page in {folder}")
        # 10 TeX points at 289.08 dpi give the same 40 pixels per em as pictures.
        run("pdftoppm", "-r", "289.08", "-singlefile", "ref.pdf", "ref")
    return [line for line in lines if "Warning:" in line]


def png(path, picture):
    """Keep the unscaled RGB pixels in a format browsers can display."""
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    w, h, pixels = picture
    header = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    stride = 3 * w
    scan = b"".join(b"\0" + pixels[i:i + stride] for i in range(0, len(pixels), stride))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(scan)) + chunk(b"IEND", b""))


def compare(rows, digest, output):
    output.mkdir()
    records = []
    page = ['<!doctype html><html lang="en"><meta charset="utf-8"><title>Deve and LaTeX</title>',
            '<style>body{font:16px system-ui;margin:2rem;color:#182b34;background:white}'
            'h2{border-top:1px solid #ccd6da;padding-top:1em;font-size:1.1em}'
            'a{color:#116469}code{white-space:pre-wrap;overflow-wrap:anywhere}'
            'div{overflow:auto}table{width:100%}th,td{padding:8px;text-align:left;width:50%}'
            'small{color:#854211}section:target h2{border-color:#116469}</style>',
            '<h1 id="top">Deve and LaTeX</h1><p>One formula per document, 40 pixels per em. '
            'Display widths differ. Deve has no host fonts in this test. '
            'A failed formula leaves an empty picture.</p>',
            f'<p>Capture digest <code>{digest}</code></p>']
    for name in COUNTS:
        links = [f'<a href="#{key}">{key[-3:]}</a>' for key, *_ in rows if key.startswith(name)]
        page.append(f'<details><summary>{name} ({len(links)})</summary>{" ".join(links)}</details>')
    for key, formula, state, picture in rows:
        folder = output / key
        folder.mkdir()
        engine, extra, source = document(key, formula)
        warnings = reference(folder, engine, source)
        ref = ppm(folder / "ref.ppm", state == "Blank")
        for name, image in [("Deve", picture), ("LaTeX", ref)]:
            if at_edge(image):
                warnings.append(f"{name} ink reaches the edge. Check for clipping.")
        png(folder / "deve.png", picture)
        png(folder / "ref.png", ref)
        files = ("deve.png", "ref.png", "ref.tex")
        records.append({
            "id": key, "formula": formula, "state": state,
            "engine": engine, "warnings": warnings,
            "sha256": {f: hashlib.sha256((folder / f).read_bytes()).hexdigest() for f in files},
        })
        label = f"{engine} · {extra}" if extra else engine
        page.append(f'<section id="{key}"><h2>{key} · {html.escape(state)} · '
                    f'<a href="#top">Index</a></h2>'
                    f'<code>{html.escape(formula)}</code><div><table><tr><th>Deve</th>'
                    f'<th>{html.escape(label)}</th></tr><tr>'
                    f'<td><img alt="Deve" src="{key}/deve.png">'
                    f'</td><td><img alt="LaTeX" src="{key}/ref.png"></td></tr></table></div>'
                    f'<small>{html.escape(" ".join(warnings))}</small></section>')
    page.append('</html>')
    index = output / "index.html"
    index.write_text("\n".join(page), encoding="utf-8")
    manifest = {"capture": digest, "index_sha256": hashlib.sha256(index.read_bytes()).hexdigest(),
                "cases": records}
    (output / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("output", type=Path, nargs="?")
    parser.add_argument("--expect", help="require a previously recorded capture digest")
    args = parser.parse_args()
    rows, digest = capture(args.capture)
    if args.expect is not None and args.expect != digest:
        parser.error("capture or renderer inputs changed")
    for key, _, _, picture in rows:
        if at_edge(picture):
            print(f"{key} ink reaches the edge. Check for clipping.", file=sys.stderr)
    print(digest, flush=True)
    if args.output:
        compare(rows, digest, args.output)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
