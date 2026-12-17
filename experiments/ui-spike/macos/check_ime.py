"""Objective subset only. Images are reserved for independent D64 review."""
import ast
from pathlib import Path
import re
import sys

from analyze import check
from run import IME, FIXTURES


def check_case(case, trace, before, saved, committed=None):
    check(case in IME and before == FIXTURES.get(case, "P|").encode(), "fixture")
    selection = case in ("selection", "unicode")
    prefix = before[:before.rindex(b"\n")+1] if selection else before
    rects = []
    preedit, commits = [], []
    for line in trace.splitlines():
        if not line.startswith("M1 "):
            continue
        if " rect_px " in line:
            _, stamp, _, x, y, w, h, _, scale = line.split()
            check(int(w) > 0 and int(h) > 0 and float(scale) > 0, "invalid rect")
            rects.append([int(stamp), int(x), int(y), int(w), int(h), float(scale)])
            continue
        event, endpoints = line.split(" ime ", 1)[1].rsplit(" selection_bytes ", 1)
        if event.startswith("Preedit("):
            m = re.fullmatch(r'Preedit\((".*"), (?:None|Some\(\((\d+), (\d+)\)\))\)', event)
            check(m is not None, "unknown preedit encoding")
            text = ast.literal_eval(m[1])
            if text:
                if not preedit:
                    check(sorted(map(int, endpoints.split())) == [len(prefix), len(before)],
                          "wrong first composition target")
                check(m[2] is not None, "missing Pinyin cursor")
                start, end = int(m[2]), int(m[3])
                data = text.encode()
                check(0 <= start <= end <= len(data), "cursor out of bounds")
                data[:start].decode()
                data[:end].decode()
                preedit.append((text, start, end))
        elif event.startswith("Commit("):
            commits.append(ast.literal_eval(event[7:-1]))
        else:
            check(event in ("Enabled", "Disabled"), "unknown event")
    check(preedit and rects, "missing real preedit or rect")
    if case == "cancel":
        check(not commits and saved == before, "cancel changed note")
    else:
        check(commits == ["你好"], "expected one 你好 commit, inspect candidates")
        if case == "undo":
            check(committed == prefix + "你好".encode() and saved == before, "one undo")
        else:
            check(saved == prefix + "你好".encode(), "saved bytes")
    if case == "edit":
        check(any(t == u and a > b for (t,a,_), (u,b,_) in zip(preedit, preedit[1:])),
              "no left movement")
        check(any(t == u and a < b for (t,a,_), (u,b,_) in zip(preedit, preedit[1:])),
              "no right movement")
        check(any(len(t) > len(u) for (t,*_), (u,*_) in zip(preedit, preedit[1:])),
              "no preedit shortening")
    return dict(rects=len(rects), preedit=preedit, commits=commits)


if __name__ == "__main__":
    for path in map(Path, sys.argv[1:]):
        mode, kind, case, _ = path.name.split("-")
        check((mode, kind) == ("probe", "IME") and (path/"completed").exists(), "incomplete")
        print(path, check_case(case, (path/"app.log").read_text(), (path/"initial.md").read_bytes(),
                               (path/"note.md").read_bytes(),
                               (path/"committed.md").read_bytes() if case == "undo" else None))
        for file in (["preedit.png", "backspace.png"] if case == "edit" else ["preedit.png"]):
            print(file, "captured, unjudged" if (path/file).exists() else "BLOCKED no screenshot")
