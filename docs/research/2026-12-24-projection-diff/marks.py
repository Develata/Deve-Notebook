"""One publish can bring text of several writers. Does what goes of it still get a mark? The rule is in bases.py.

The host takes in the save of an old file and publishes it together with edits of the app. The program that made the
save goes on with its buffer. It has never seen the app's text, but its own stands right beside it. So one stretch that
came to the file can be half known to the writer.

Five ways to cut such a stretch into pieces, each judged alone:

  whole        not at all
  writers      at the borders between writers; all edits of the app together are one. The host would have to store who
               brought an insertion
  insertions   at the borders between insertions
  the rule     each insertion of 24 bytes or more alone, shorter neighbours together
  strict       the same, and what was joined is also taken back if 24 bytes in a row of it are gone

Counted for each: what comes out; text that the writer never saw and that is gone without a mark (`silent`); the same for
a deletion that it never saw and that is undone; and the marks.

Another question, on the same histories (`listed`): today the version that the save of an old file made is on the list of
that old file, and not on that of the document. What comes out if it is on both?

Run: python3 -I marks.py [histories]. Exit 0 when the assertions at the end hold. `python3 -I marks.py before [histories]`:
the random histories of bases.py, where each version came by one edit, with the old cut and the new one. Two processes.
"""
import importlib.util
import itertools
import multiprocessing
import pathlib
import random
import sys
from collections import Counter

spec = importlib.util.spec_from_file_location("bases", pathlib.Path(__file__).resolve().parent / "bases.py")
bases = importlib.util.module_from_spec(spec)
sys.modules["bases"] = bases
spec.loader.exec_module(bases)
diffs, PARTS = bases.diffs, bases.PARTS

JOINED, SHOWS = bases.by_insertion, bases.shows
WHO = {}  # the writer of each insertion of the history at hand; only `writers` reads it


def alone(key):
    return lambda run: [list(part) for _, part in itertools.groupby(run, lambda x: key(x[0] >> 20))]


CUTS = {"whole": lambda run: [run], "writers": alone(lambda op: WHO.get(op, "app")), "insertions": alone(lambda op: op),
        "the rule": JOINED, "strict": JOINED}


def strict(left, kept):
    if len({i >> 20 for i, _ in left}) > 1 and bases.longest(left, lambda i: i not in kept) >= bases.TRACE:
        return False
    return SHOWS(left, kept)


class Story:
    """A log in which each insertion has a writer."""

    def __init__(self, text):
        self.log = bases.Log(text)
        self.first = frozenset(i for i, _ in self.log.seq)

    def edit(self, who, base, hunks, onto):
        got = self.log.apply(base, hunks, onto)
        WHO.update({i >> 20: who for i in got - onto})
        return got

    def after(self, base, char_id):
        """The place in the text of `base` right behind this character."""
        return self.log.ids(base).index(char_id) + 1


def judge(story, versions, main, seen, mine, cut):
    """What the rule makes of the text `mine`, whose writer had `seen`."""
    log, n = story.log, versions[0][0]
    bases.by_insertion, bases.shows = CUTS[cut], strict if cut == "strict" else SHOWS
    budgets = []

    class Counted(diffs.Budget):
        def __init__(self, *a, **k):
            super().__init__(*a, **k)
            budgets.append(self)
    plain, diffs.Budget = diffs.Budget, Counted
    try:
        base, hunks, marks = bases.decide(log, versions, main, log.text(mine))
        stored = bases.marks_of(log, versions, main, base, hunks, marks) if base is not None else []
    finally:
        diffs.Budget, bases.by_insertion, bases.shows = plain, JOINED, SHOWS
    out = Counter(steps=budgets[0].used if budgets else 0)
    if base is None:
        return "asked", out
    writers, shift, back = log.ids(mine), 0, set()
    for p, gone, new in hunks:
        back.update(i for i in writers[p + shift:p + shift + len(new)] if i in seen and i not in n)
        shift += len(new) - gone
    now = bases.Log("")
    now.seq = list(log.seq)
    got = now.apply(base, hunks, main)
    named = {i for m in stored for i, _ in m[3]}
    lost = {i for i in main & n if i not in seen} - got
    text_n = [x for x in log.seq if x[0] in main]
    out.update(marks=len(stored), entered=1, silent=bool(lost - named), back=bool(back - named),
               **{"bytes": bases.longest(text_n, lambda i: i in lost - named),
                  "back bytes": bases.longest([x for x in log.seq if x[0] in seen], lambda i: i in back - named)})
    truth = (main - (seen - mine)) | (mine - seen)
    if now.text(got) == log.text(truth):
        out["for nothing"] = len(stored)
        return "right", out
    return "undone" if lost or back else "kept" if (seen - mine) & got else "other", out


# --- the two walks over the real code in which a passage went without a mark

def seeds():
    """The walks of seeds 2006 and 19 over the code of M3, from the last publish on. (a..) is the app's, [s..] a save's."""
    a3, a5 = "(a3 snwiji cnxfxf uvphre tqnrlo wxrcfx m)", "(a5 ktqets evxkow sebvye xfrhkl gpwujb g)\n"
    s2, s6 = "[s2 tyglss ljzsrg bhdchx ubvrht pokaid w]", "[s6 hhgayi oxxjcz voavpu nriiht fxbjnp e]"
    s7, s8 = "[s7 xarxre ktplok leorku mfedpo czukyr b]\n", "[s8 zfozgd yznoqo grryel eqqymz bjqela b]"
    yield ("2006", f"third line{s6}\n{a3}\nthe end{s2}\n", [(s6 + "\n" + a3, s6 + "\n" + a3 + s8)],
           [("app", [(s2 + "\n", s2 + "\n(a4)")]),
            ("save", [("third line" + s6, s7 + "third line[s4]"), ("the end" + s2 + "\n", "")]),
            ("app", [(s7, a5 + s7)])], s7 + "third line[s4]\n[s9]\n", a5)
    a2, a4 = "(a2 wdnxrp sjdrzj tckcmf rkwjbd mgzlyp v)\n", "(a4 qqgqdl sggkhd puncyk alogws nwnear j)\n"
    a5, s4 = "(a5 ajkany bjftsi agqdnb oagcij dpmxav c)\n", "[s4 iunqxy sivxcl zlnvsr hjgjax tffdqj u]\n"
    s5, s7 = "[s5 iprxvl iqwqit slgcyt mhzqfb vsilbb q]\n", "[s7 laxlrb nrskaa jcjept ukpldk rvptrk v]"
    s8, l1, l2 = "[s8 vlrpys zuxdqt tbyhnq kxhuex mipvhh t]\n", "first line of the note\n", "second line, with words[s2]"
    yield ("19", f"{a2}[s1]{s7}\n{l1}{l2}\nthird line\nthe end\n{a4}(a1)", [(a4, a4 + s8)],
           [("app", [(a2, a5 + a2)]),
            ("save", [(a5, s4 + a5), (l2 + "\nthird line\nthe end\n", l2 + "[s3][s6]\n" + s5)])],
           f"{s4}[s9]\n{l1}{l2}[s3]\nthird line\n{s5}(a1)", a5)


def replay(cut):
    """For each walk: is the passage gone from the document, and has it a mark?"""
    out = []
    for name, text, saved, edits, draft, passage in seeds():
        WHO.clear()
        story = Story(text)
        log, versions = story.log, [(story.first, "app")]
        def step(who, base, pairs):
            for old, new in pairs:
                body = log.text(base)
                assert body.count(old) == 1, (name, old)
                at = body.index(old)
                base = story.edit(who, base, [(at + p, g, t) for p, g, t in diffs.lines(old, new, diffs.Budget())], base)
            return base
        versions.insert(0, (step("save", story.first, saved), "save"))
        n = versions[0][0]
        for who, pairs in edits:
            n = step(who, n, pairs)
        versions.insert(0, (n, "app"))
        bases.by_insertion = CUTS[cut]
        base, hunks, marks = bases.decide(log, versions, n, draft)
        bases.by_insertion = JOINED
        got = log.text(log.apply(base, hunks, n)) if base is not None else None
        named = ["".join(c for _, c in m[3]) for m in marks]
        out.append((name, got is not None and passage not in got, any(passage.strip() in m for m in named), len(marks)))
    return out


# --- every small history

def small(start, own, others, trace, cut):
    """One publish brings the edit of an outside save and one of the app for each of `others`, all concurrent and in both
    orders where they meet; MAIN is there or one edit ahead. Then a program that had made the save, or loaded the
    publish or the version before it, makes one edit."""
    bases.TRACE, total = trace, Counter()
    for hx, *hs in itertools.product(bases.one_edit(start, own), *(bases.one_edit(start, t) for t in others)):
        for save_first in (True, False):
            WHO.clear()
            story = Story(start)
            v0 = story.first
            order = [("save", hx), *(("app", h) for h in hs)]
            n, s = v0, None
            for who, h in order if save_first else order[::-1]:
                before = {i for i, _ in story.log.seq}
                n = story.edit(who, v0, h, n)
                if who == "save":
                    fresh = {i for i, _ in story.log.seq} - before
                    p, gone, _ = h[0]
                    s = frozenset((v0 - set(story.log.ids(v0)[p:p + gone])) | fresh)
            versions, seq = [(n, "app"), (v0, "app")], list(story.log.seq)
            for ahead in [None, *bases.one_edit(story.log.text(n), "q")]:
                story.log.seq = list(seq)
                main = story.edit("app", n, ahead, n) if ahead else n
                state = list(story.log.seq)
                for seen in (s, n, v0):
                    for h in bases.one_edit(story.log.text(seen), "w"):
                        story.log.seq = list(state)
                        mine = story.edit("save", seen, h, seen)
                        what, more = judge(story, versions, main, seen, mine, cut)
                        total.update(more)
                        total[what] += 1
                        total["all"] += 1
    bases.TRACE = 24
    return total


# --- random histories

KINDS = {
    "goes on with its own save; the app wrote passages": dict(own=True),
    "goes on with its own save; the app typed": dict(own=True, typed=True),
    "goes on with its own saves, two short ones; the app typed": dict(own=True, typed=True, short=True),
    "loaded the publish, any edit": dict(),
    "loaded the publish, any edit; the app typed": dict(typed=True),
    "loaded the publish, cuts 30 % or more of what came": dict(wipe=True),
    "loaded the publish, cuts 30 % or more of what came; the app typed": dict(wipe=True, typed=True),
    "ten publishes of typing, no outside save; corrects what was typed": dict(day=True),
}
LISTED = [k for k, v in KINDS.items() if not v.get("day")]


def pieces_of(r, text, typed):
    """A passage as one insertion, or as typing makes it: one to six characters each."""
    if not typed:
        return [text]
    out = []
    while text:
        k = r.randint(1, 6)
        out.append(text[:k])
        text = text[k:]
    return out


def put(story, r, who, base, at, text, typed):
    for part in pieces_of(r, text, typed):
        base = story.edit(who, base, [(at, 0, part)], base)
        at += len(part)
    return base


def history(r, own=False, typed=False, short=False, wipe=False, day=False, listed=False):
    make = diffs.han if r.random() < 0.4 else diffs.prose
    line = lambda lo, hi: make(r, 1).replace("\n", " ").strip()[:r.randint(lo, hi)]
    WHO.clear()
    story = Story(make(r, 6))
    log, v0 = story.log, story.first
    if day:
        versions, at = [(v0, "app")], r.randrange(len(log.text(v0)))
        for _ in range(10):
            text = line(20, 60)
            versions.insert(0, (put(story, r, "app", versions[0][0], at, text, True), "app"))
            at += len(text)
        n = versions[0][0]
        first, gone = at - r.randint(1, 150), r.randint(3, 40)
        first = max(0, first)
        mine = story.edit("save", n, [(first, min(gone, at - first), "" if r.random() < 0.5 else line(3, 20))], n)
        return story, versions, n, n, mine
    body = log.text(v0)
    gap = r.choice([0, *(i + 2 for i in range(len(body)) if body.startswith("\n\n", i)), len(body)])
    # The outside save, or two of them with short texts that stand side by side
    s = v0
    if r.random() < 0.7:
        for k in range(2 if short else 1):
            text = line(2, 8) if short else line(30, 90) + ("\n\n" if r.random() < 0.5 else " ")
            s = story.edit(f"save {k}", s, [(gap if not k else at + size, 0, text)], s)
            at, size = gap if not k else at + size, len(text)
    else:
        s = story.edit("save 0", s, bases.edit(r, body, make), s)
    # What the app wrote meanwhile, half of it at the same place
    n, app, displaced_by = s, v0, None
    for _ in range(r.randint(2, 4)):
        if r.random() < 0.5:
            here = min(gap, len(log.text(app)))
            fresh = put(story, r, "app", app, here, line(3, 60) + ("\n\n" if r.random() < 0.3 else " "), typed)
        else:
            fresh = story.edit("app", app, bases.edit(r, log.text(app), make), app)
        n = frozenset((n - (app - fresh)) | (fresh - app))
        app = fresh
        displaced_by = displaced_by or app  # this was published over the save, which so came into an old file
    # The save has been taken in, and the app writes once more, at or in the text of the save
    mark = [i for i in log.ids(n) if i in s - v0]
    if mark and r.random() < 0.5:
        n = put(story, r, "app", n, story.after(n, r.choice(mark)), line(2, 30), typed)
    versions = [(n, "app"), (displaced_by, "app"), *([(s, "save")] if listed else []), (v0, "app")]
    seen = s if own else n
    mine = seen
    if wipe:
        spots = [i for i, x in enumerate(log.ids(seen)) if x not in v0]
        if not spots:
            return None
        first = r.randrange(0, len(spots) // 2 + 1)
        ids = log.ids(seen)
        gone = {ids[i] for i in spots[first:first + r.randint(max(1, len(spots) * 3 // 10), len(spots))]}
        mine = frozenset(seen - gone)
    if not wipe or r.random() < 0.5:
        mine = story.edit("save", mine, bases.edit(r, log.text(mine), make), mine)
    main = n
    if r.random() < 0.3:
        main = story.edit("app", n, bases.edit(r, log.text(n), make), n)
    return story, versions, main, seen, mine


def measure(job):
    title, n, listed = job
    r, done, total = random.Random(7), 0, {cut: Counter() for cut in (["the rule"] if listed else CUTS)}
    while done < n:
        h = history(r, **KINDS[title], listed=listed)
        if not h or h[0].log.text(h[4]) in (h[0].log.text(h[1][0][0]), h[0].log.text(h[2])):
            continue
        done += 1
        for cut in total:
            what, more = judge(*h, cut)
            most = {x: more.pop(x, 0) for x in ("bytes", "back bytes")}
            total[cut].update(more)
            total[cut][what] += 1
            for x in most:
                total[cut][x] = max(total[cut][x], most[x])
    return title, listed, total


def before(job):
    """The random histories of bases.py, where each version came by one edit, with the old cut and the new one."""
    title, n = job
    out = {}
    for cut, parts in (("whole", PARTS - {"split"}), ("the rule", PARTS)):
        r, done, t = random.Random(11), 0, Counter()
        while done < n:
            h = bases.history(r, **bases.KINDS[title])
            forgotten = bases.KINDS[title].get("forgotten")
            got = h and bases.outcome(*h, forgotten, parts)
            if not got:
                continue
            done += 1
            t[got[0]] += 1
            log, versions, top, loaded, mine = h
            known, lost = (versions[:loaded], versions[loaded:]) if forgotten else (versions, ())
            base, hunks, marks = bases.decide(log, known, top, log.text(mine), lost, parts)
            t["marks"] += len(bases.marks_of(log, known, top, base, hunks, marks)) if base is not None else 0
        out[cut] = t
    return title, out


def long_list(make, versions=256, size=6000):
    """A list as an afternoon in the app makes it: each publish has some typing, and half of them a passage of an agent
    right beside it."""
    r = random.Random(3)
    WHO.clear()
    text = ""
    while len(text) < size:
        text += make(r, 6).strip() + "\n\n"
    story, pool = Story(text[:size]), "".join(make(r, 6) for _ in range(3)).replace("\n", " ")
    out, at = [(story.first, "app")], size // 2
    cut = lambda lo, hi: pool[(i := r.randrange(len(pool) - 100)):i + r.randint(lo, hi)]
    while len(out) < versions:
        v, typed = out[0][0], cut(20, 60)
        v = put(story, r, "app", v, at, typed, True)
        if r.random() < 0.5:
            v = story.edit("app", v, [(at, 0, cut(30, 60))], v)
        at = r.randrange(size) if r.random() < 0.05 else at + len(typed)
        out.insert(0, (v, "app"))
    n = story.log.text(out[0][0])
    last = [i for i, x in enumerate(story.log.ids(out[0][0])) if x not in out[1][0]]
    lo, hi, far = last[0], last[-1] + 1, 100
    saves = {"12 characters of the last publish go, a sentence comes elsewhere": n[:far] + pool[:60] + n[far:lo] + n[lo + 12:],
             "all of the last publish goes, a sentence comes elsewhere": n[:far] + pool[:60] + n[far:lo] + n[hi:],
             "300 characters around it are written anew": n[:lo - 150] + pool[100:400] + n[lo + 150:]}
    for what, draft in saves.items():
        for cut_ in ("whole", "the rule"):
            bases.by_insertion = CUTS[cut_]
            pieces = len(bases.news(story.log, out))
            bases.by_insertion = JOINED
            seq, mine = list(story.log.seq), None
            mine = story.edit("save", out[0][0], diffs.lines(n, draft, diffs.Budget()), out[0][0])
            result, more = judge(story, out, out[0][0], out[0][0], mine, cut_)
            story.log.seq = seq
            yield what, cut_, pieces, more["steps"], result, more["marks"]


def one_edit_each(n):
    print(f"{n} random histories for each kind of bases.py\n\n| The writer | Cut | Right | Asked | Undone | Kept | Marks |\n"
          "|---|---|---|---|---|---|---|")
    with multiprocessing.get_context("fork").Pool(2) as pool:
        for title, cuts in pool.imap(before, [(k, n) for k in bases.KINDS]):
            for cut, t in cuts.items():
                shares = " | ".join(f"{100 * t[x] / n:.1f} %" for x in ("right", "asked", "undone", "kept"))
                print(f"| {title if cut == 'whole' else ''} | {cut} | {shares} | {t['marks']} |", flush=True)


def main():
    if sys.argv[1:2] == ["before"]:
        return one_edit_each(int(sys.argv[2]) if len(sys.argv) > 2 else 1500)
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 400
    print("| Walk | Cut | The passage is gone | with a mark | Marks |\n|---|---|---|---|---|")
    for cut in ("whole", "the rule"):
        for name, gone, marked, marks in replay(cut):
            print(f"| {name} | {cut} | {gone} | {marked} | {marks} |")
            assert gone and marked == (cut == "the rule")

    print("\n| All small histories | Cut | Number | Asked | Silent | A deletion undone, silent | Marks |\n|---|---|---|---|---|---|---|")
    for title, args in {"`ab`; a save of 2, the app 1": ("ab", "xy", ("z",), 2), "`ab`; a save of 2, the app 2": ("ab", "xy", ("zu",), 2),
                        "`a`; a save of 2, the app 1 and 1": ("a", "xy", ("z", "u"), 2)}.items():
        for cut in CUTS:
            t = small(*args, cut)
            print(f"| {title} | {cut} | {t['all']:,} | {t['asked']:,} | {t['silent']:,} | {t['back']:,} | {t['marks']:,} |", flush=True)
            assert bool(t["silent"]) == (cut == "whole"), "the control does not fail, or the rule does"

    print(f"\n{n} random histories for each kind; marks for 100 saves that were entered, and for 100 that came out right\n")
    print("| The writer | Cut | Right | Asked | Undone | Kept | Silent | in a row | A deletion undone, silent | in a row | Marks | for nothing | "
          "Steps, older versions |\n" + "|---" * 13 + "|")
    table = {}
    with multiprocessing.get_context("fork").Pool(2) as pool:
        for title, listed, total in pool.imap(measure, [(k, n, False) for k in KINDS] + [(k, n, True) for k in LISTED]):
            for cut, t in total.items():
                table[title, listed, cut] = t
                shares = " | ".join(f"{100 * t[x] / n:.1f} %" for x in ("right", "asked", "undone", "kept", "silent"))
                print(f"| {title if cut == 'whole' or listed else ''}{'; the save is on the list' if listed else ''} | {cut} | {shares} | "
                      f"{t['bytes']} | {100 * t['back'] / n:.1f} % | {t['back bytes']} | {100 * t['marks'] / max(1, t['entered']):.0f} | "
                      f"{100 * t['for nothing'] / max(1, t['right']):.0f} | {t['steps'] // n:,} |", flush=True)

    print("\n| 256 publishes | The save | Cut | Pieces | Steps, older versions | What comes out | Marks |\n|---|---|---|---|---|---|---|")
    for name, make in (("English", diffs.prose), ("Chinese", diffs.han)):
        for what, cut, pieces, steps, result, marks in long_list(make):
            print(f"| {name} | {what} | {cut} | {pieces} | {steps:,} | {result} | {marks} |", flush=True)

    own, typed, short, *_, day = KINDS
    for k in (own, typed):
        assert table[k, False, "whole"]["silent"] > n / 10, "the control does not fail"
        assert table[k, False, "the rule"]["bytes"] < 24 and table[k, False, "the rule"]["silent"] <= n / 100
    assert table[short, False, "strict"]["bytes"] < 24
    assert table[day, False, "the rule"]["marks"] == table[day, False, "whole"]["marks"]


if __name__ == "__main__":
    main()
