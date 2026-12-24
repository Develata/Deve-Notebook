#!/usr/bin/env python3
"""The places where LaTeX puts the letters of formulas, for places.txt and lines.txt
in src/math/tests.

    latex-places.py FORMULAS > PLACES

FORMULAS has one formula to a line, of which only what stands before the first
tab is read, so PLACES can be made anew from itself. A line of PLACES is the
formula, a tab, and `sign x y` for every letter and digit, separated by `;`. x
is measured from the left edge of the formula in display style and y down from
its baseline, in em of 10 points. Signs that are no letters are left out, as
their codes are not those of Unicode. A rule is `- x y width height`, where x, y
is its upper left corner.

In lines.txt a width in em and `|` stand before a formula. It is a display in a line
of this width. x is measured from the left end of the line, and y from the baseline
of an empty line before it.

It needs latex and dvitype (TeX Live 2026 was used), and writes into a temporary
folder only.
"""

import re
import subprocess
import sys
import tempfile
from pathlib import Path

HEAD = r"""\documentclass[10pt]{article}
\usepackage{amsmath,amssymb,mathtools,xfrac}
\begin{document}
"""
# The fonts whose letters and digits have the codes of ASCII.
TEXT = re.compile(r"cm(mi|r|mib|bx)\d+$")
EM = 10 * 65536
SHOWN = r"(setchar|putrule|setrule|down|right|[wxyz]\d|fntnum|fnt\d|push|pop|xxx|level)"


def places(page):
    """Reads the commands of one page as dvitype prints them."""
    h = v = origin = 0
    font = ""
    found = []
    for line in page.splitlines():
        if level := re.match(r"level \d+:\(h=(-?\d+),v=(-?\d+),", line):
            h, v = int(level[1]), int(level[2])
        elif named := re.search(r"current font is (\w+)", line):
            font = named[1]
        elif "xxx 'base'" in line:
            origin = (h, v)
        elif sign := re.search(r"setchar(\d+) h:=(-?\d+)[+-]\d+=(-?\d+)", line):
            code = int(sign[1])
            if TEXT.match(font) and chr(code).isalnum() and code < 128:
                x, y = h - origin[0], v - origin[1]
                found.append(f"{chr(code)} {x / EM:.3f} {y / EM:.3f}")
            h = int(sign[3])
        elif rule := re.search(r"(put|set)rule height (-?\d+), width (-?\d+)", line):
            height, width = int(rule[2]), int(rule[3])
            x, y = h - origin[0], v - origin[1] - height
            if height > 0 and width > 0:
                size = f"{width / EM:.3f} {height / EM:.3f}"
                found.append(f"- {x / EM:.3f} {y / EM:.3f} {size}")
            if rule[1] == "set":
                h += width
        elif moved := re.search(r" ([hv]):=.*?=(-?\d+)", line):
            if moved[1] == "h":
                h = int(moved[2])
            else:
                v = int(moved[2])
    return ";".join(found)


def page(formula):
    if line := re.match(r"([\d.]+)\|", formula):
        sizes = r"\textwidth\hsize\columnwidth\hsize\linewidth\hsize"
        before = rf"\hsize={line[1]}em{sizes}\noindent\special{{base}}\par"
        display = f"{before} {formula[line.end() :]}"
        return rf"\setcounter{{equation}}{{0}}\shipout\vbox{{{display}}}"
    return rf"\shipout\hbox{{\special{{base}}$\displaystyle {formula}$}}"


def main():
    lines = Path(sys.argv[1]).read_text().splitlines()
    formulas = [line.split("\t")[0] for line in lines]
    with tempfile.TemporaryDirectory() as folder:
        Path(folder, "f.tex").write_text(HEAD + "\n".join(map(page, formulas)) + "\n\\end{document}\n")
        command = ["latex", "-no-shell-escape", "-interaction=nonstopmode", "f.tex"]
        subprocess.run(command, cwd=folder, capture_output=True, check=True)
        command = ["dvitype", "-output-level=4", "f.dvi"]
        out = subprocess.run(command, cwd=folder, capture_output=True, check=True)
    read = out.stdout.decode("latin-1").split("beginning of page")[1:]
    assert len(read) == len(formulas), f"{len(read)} pages for {len(formulas)}"
    for formula, commands in zip(formulas, read, strict=True):
        print(f"{formula}\t{places(commands)}")


if __name__ == "__main__":
    main()
