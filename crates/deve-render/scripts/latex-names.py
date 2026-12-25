#!/usr/bin/env python3
"""What the labels of a document name in LaTeX, for names.txt in src/math/tests.

    latex-names.py DOCUMENTS > NAMES

DOCUMENTS has one document to a line, of which only what stands before the first tab
is read, so NAMES can be made anew from itself. A document is its displays, with ` ;; `
between them. One that is none by itself stands between `\\[` and `\\]`. A line of NAMES
is the document, a tab, how many numbers it takes, and ` key=text` for each label that
LaTeX writes into the .aux file, in this order. `!` follows if LaTeX reports an error.

It needs latex (TeX Live 2026 was used), and writes into a temporary folder only.
"""

import re
import subprocess
import sys
import tempfile
from pathlib import Path

HEAD = r"""\documentclass[10pt]{article}
\usepackage{amsmath,amssymb,mathtools}
\makeatletter
\def\begins#1{\setcounter{equation}{0}\write\@auxout{\string\begins{#1}}\typeout{(begins #1)}}
\def\ends{\typeout{(ends \arabic{equation})}\clearpage}
\makeatother
\begin{document}
"""
# The environments that are displays by themselves.
WHOLE = re.compile(r"\\begin\{(equation|align|alignat|flalign|gather|multline)\*?\}")


def page(number, document):
    displays = document.split(" ;; ")
    shown = (d if WHOLE.match(d) else rf"\[{d}\]" for d in displays)
    text = "\n\nx\n\n".join(shown)
    return rf"\begins{{{number}}} x {text}\ends"


def main():
    lines = Path(sys.argv[1]).read_text().splitlines()
    documents = [line.split("\t")[0] for line in lines]
    pages = "\n".join(page(n, document) for n, document in enumerate(documents))
    with tempfile.TemporaryDirectory() as folder:
        Path(folder, "f.tex").write_text(HEAD + pages + "\n\\end{document}\n")
        # It ends with 1 if there is an error in any of them.
        command = ["latex", "-no-shell-escape", "-interaction=nonstopmode", "f.tex"]
        subprocess.run(command, cwd=folder, capture_output=True, check=False)
        labels = Path(folder, "f.aux").read_text()
        log = Path(folder, "f.log").read_text(errors="replace")
    named = re.split(r"\\begins\{\d+\}", labels)[1:]
    logs = re.findall(r"\(begins \d+\)(.*?)\(ends (\d+)\)", log, re.DOTALL)
    assert len(named) == len(logs) == len(documents), (len(named), len(logs), len(documents))
    for document, aux, (messages, count) in zip(documents, named, logs, strict=True):
        found = re.findall(r"\\newlabel\{(.*?)\}\{\{(.*)\}\{\d+\}\{\}\{[\w.]*\}\{\}\}", aux)
        # The text of a tag has braces of its own.
        names = "".join(f" {key}={re.sub(r'^{(.*)}$', r'\1', text)}" for key, text in found)
        wrong = "!" if re.search(r"^! ", messages, re.MULTILINE) else ""
        print(f"{document}\t{count}{names}{wrong}")


if __name__ == "__main__":
    main()
