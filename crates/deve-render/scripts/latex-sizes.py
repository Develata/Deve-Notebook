#!/usr/bin/env python3
"""The sizes that LaTeX gives to formulas, for the tables in src/math/tests.

    latex-sizes.py FORMULAS > SIZES

FORMULAS has one formula to a line; in the corpus of the coverage study a name
and `|` stand before it. A line of SIZES is the width, height and depth of the
box that pdflatex makes of it in display style, in em of 10 points. It is `-` if
LaTeX reports an error, or if the formula is an environment that makes a display
of its own. The test `write_table` joins the sizes with those of the crate.

It needs pdflatex with the packages named below (TeX Live 2026 was used), and
writes into a temporary folder only.
"""

import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PACKAGES = "amsmath,amssymb,mathtools,bm,bbm,dsfont,mathrsfs,xfrac,tensor,mathdots,cancel,xcolor"

# These change commands of the others, so they are loaded where they are needed.
OWN = {
    "esint": [r"\fint", r"\oiint"],
    "amscd": [r"\begin{CD}"],
    "tikz-cd": ["tikzcd"],
    "mhchem": [r"\ce{"],
    "physics": [r"\dv", r"\pdv", r"\qty", r"\abs", r"\norm", r"\order", r"\ev"]
    + [r"\comm", r"\dd", r"\bra", r"\grad"],
}
DISPLAYS = r"\\begin\{(align|alignat|equation|gather|multline|flalign|eqnarray)\*?\}|.*\\tag"
# LaTeX wants these before the document.
DECLARATION = r"\\Declare\w+\*?\{\\\w+\}\{[^{}]*\}(\{[^{}]*\})?"
SIZE = r"SIZE ([-\d.]+)pt([-\d.]+)pt([-\d.]+)pt"


def size(formula, folder):
    if re.match(DISPLAYS, formula):
        return "-"
    packages = [p for p, uses in OWN.items() if any(use in formula for use in uses)]
    declared = re.match(DECLARATION, formula)
    head = declared[0] if declared and "physics" not in packages else ""
    lines = [
        r"\documentclass[10pt]{article}",
        rf"\usepackage{{{PACKAGES}}}",
        *(rf"\usepackage{{{package}}}" for package in packages),
        head,
        r"\begin{document}",
        rf"\setbox0\hbox{{$\displaystyle {formula[len(head):]}$}}",
        r"\typeout{SIZE \the\wd0 \the\ht0 \the\dp0}",
        r"\end{document}",
    ]
    folder.mkdir()
    (folder / "f.tex").write_text("\n".join(lines))
    command = ["pdflatex", "-no-shell-escape", "-interaction=nonstopmode", "f.tex"]
    subprocess.run(command, cwd=folder, capture_output=True, check=False)
    log = (folder / "f.log").read_text(errors="replace")
    found = re.search(SIZE, log)
    if found is None or re.search("^!", log, re.MULTILINE):
        return "-"
    return " ".join(f"{float(points) / 10:.3f}" for points in found.groups())


def main():
    lines = Path(sys.argv[1]).read_text().splitlines()
    formulas = [re.sub(r"^[a-z0-9-]+\|", "", line) for line in lines]
    with tempfile.TemporaryDirectory() as root, ThreadPoolExecutor(4) as pool:
        folders = (Path(root) / str(number) for number in range(len(formulas)))
        print("\n".join(pool.map(size, formulas, folders)))


if __name__ == "__main__":
    main()
