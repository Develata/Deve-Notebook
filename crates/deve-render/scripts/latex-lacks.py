#!/usr/bin/env python3
"""The commands that LaTeX lacks, for LATEX_LACKS in src/math/macros.rs.

    latex-lacks.py FOLDER... > NAMES

Reads the names of commands from the strings of the Rust sources in the folders,
which are those of ratex-parser, ratex-font and src/math, and prints the ones
that LaTeX does not define, also not with the packages of the dialect. Names with
an `@` are left out. Some of them are only mentioned in the sources: the test
`provide_replaces_what_latex_does_not_have` names every one that is no command
here, and it is to be dropped from the list.

It needs pdflatex with the packages named below (TeX Live 2026 was used), and
writes into a temporary folder only.
"""

import re
import subprocess
import sys
import tempfile
from pathlib import Path

# As in latex-sizes.py, and hyperref for \href.
PACKAGES = "amsmath,amssymb,mathtools,bm,bbm,dsfont,mathrsfs,xfrac,tensor,mathdots,cancel,xcolor"

names = set()
for folder in sys.argv[1:]:
    for path in Path(folder).rglob("*.rs"):
        text = path.read_text()
        names.update(re.findall(r"\\\\([A-Za-z]+)", text))
        for raw in re.findall(r'r"([^"]*)"|r#"(.*?)"#', text, re.DOTALL):
            names.update(re.findall(r"\\([A-Za-z]+)", "".join(raw)))

lines = [
    r"\documentclass{article}",
    rf"\usepackage{{{PACKAGES}}}",
    r"\usepackage{hyperref}",
    r"\begin{document}",
    r"\def\ask#1{\ifcsname#1\endcsname\else\typeout{LACKS #1}\fi}",
    *(rf"\ask{{{name}}}" for name in sorted(names)),
    r"\end{document}",
]
with tempfile.TemporaryDirectory() as folder:
    Path(folder, "f.tex").write_text("\n".join(lines))
    command = ["pdflatex", "-no-shell-escape", "-interaction=nonstopmode", "f.tex"]
    subprocess.run(command, cwd=folder, capture_output=True, check=True)
    log = Path(folder, "f.log").read_text(errors="replace")
print("\n".join("\\" + name for name in re.findall(r"^LACKS (\w+)$", log, re.MULTILINE)))
