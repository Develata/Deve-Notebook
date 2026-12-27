"""Which version did the writer of a saved file start from? The rule of docs/work/3-intake.md, on characters.

A file has held the versions V[m], ..., V[1], V[0] = N, one after the other. Each came there because the
host published it (`app`) or because a program outside saved it (`save`). MAIN may be one edit ahead of N,
which no program can have read from the file. A program had loaded one of the versions, edited it, and saves
the whole text E. Nothing in E says which one it was.

The rule (`decide`), with one switch for each part, so that a part can be left out alone:

  return     E is exactly an older version that the file held: an edit of N, with a mark
  evidence   a version is impossible if E has a run of 24 bytes that came to the file only after it
  saves      a version counts as N if only saves from outside lie between them: the last save stands, with a mark
  nearest    of the possible ones the version that needs the smallest edit; two that still differ: asked
  touch      an older one: the edit must touch nothing that MAIN changed since (S2's rule Q9), else asked
  slide      on any base: a hunk that could lie elsewhere, over a place that MAIN changed: asked
  twice      on any base: the edit inserts what MAIN has gained at the same place: asked
  cut        the list of versions was cut, E shows nothing that came since the oldest one left, and it takes
             back a whole edit of the app that is older: asked

A mark names each piece that came to the file since the oldest version on the list and of which E shows
nothing, neither the whole nor a run of 24 bytes; and each piece that went and is back, whole or 24 bytes of it.
`merged`: the same is asked of the document after the save, as MAIN may have deleted what E still shows: a piece has a
mark too if neither all that MAIN had of it nor 24 bytes in a row are left there.
`split`: what came with one publish can be from several writers. An insertion of 24 bytes or more is a piece of its own,
and shorter ones that stand side by side are one piece together. marks.py has the histories for this part.

The work: 10^7 steps for the comparison with N, which never asks, and 10^7 for all older versions together; if these
are used up: asked. A version that cannot be the nearest is not compared (`skip`), which changes no answer.

Each outcome is compared with the merge from the version that was truly loaded:

  right      the same text
  asked      MAIN stays, E lies on a branch
  undone     what the writer never saw is taken back: a text that came is gone, or one that went is there again. The
             second is measured on the characters: the edit enters one that the writer still had and N has not
  kept       the writer saw a text and deleted it; it stays, with a mark
  other      any other difference

Run: python3 -I bases.py [histories | work]. Exit 0 when the assertions at the end hold. `work`: how many steps a list of
256 versions takes.
"""
import importlib.util
import itertools
import multiprocessing
import pathlib
import random
import sys
from collections import Counter

spec = importlib.util.spec_from_file_location("diffs", pathlib.Path(__file__).resolve().parent / "diffs.py")
diffs = importlib.util.module_from_spec(spec)
sys.modules["diffs"] = diffs
spec.loader.exec_module(diffs)

TRACE = 24  # bytes
PARTS = frozenset("return evidence nearest saves touch slide twice cut merged split".split())


class Log:
    """All characters ever, in one order, with the deleted ones; a version is a set of their IDs. An ID is the number of
    the insertion that brought the character, times 2^20, and its place in that."""

    def __init__(self, text):
        self.seq = [(i, c) for i, c in enumerate(text)]

    def text(self, version):
        return "".join(c for i, c in self.seq if i in version)

    def ids(self, version):
        return [i for i, _ in self.seq if i in version]

    def apply(self, base, hunks, onto):
        """The edit `hunks` of `base`, as identities, applied to the version `onto`."""
        ids, onto = self.ids(base), set(onto)
        for p, gone, new in reversed(hunks):
            onto -= set(ids[p:p + gone])
            at = next(i for i, x in enumerate(self.seq) if x[0] == ids[p - 1]) + 1 if p else 0
            fresh = [((len(self.seq) << 20) + i, c) for i, c in enumerate(new)]
            self.seq[at:at] = fresh
            onto |= {i for i, _ in fresh}
        return frozenset(onto)

    def runs(self, of, among):
        """The characters `of`, as runs that stand side by side in the version `among`."""
        out, run = [], []
        for i, c in self.seq:
            if i not in among:
                continue
            if i in of:
                run.append((i, c))
            elif run:
                out.append(run)
                run = []
        return out + [run] if run else out


def side_by_side(run, now, where):
    at = 0 if run[0] is None else where.get(run[0])
    return at is not None and now[at:at + len(run)] == run


def touches(log, base, hunks, onto, slide=True, rest=True):
    """S2 §2.2: does the edit of `base` touch what `onto` changed since? `slide`: a hunk on repeated characters
    counts with its whole range and the characters beside it. `rest`: the rules for one that cannot slide."""
    old, now = [None, *log.ids(base), None], [None, *log.ids(onto), None]
    where = {i: p for p, i in enumerate(now) if i is not None}
    ok = lambda lo, hi: side_by_side(old[lo:hi], now, where)
    for (p, gone, new), (lo, hi) in zip(hunks, diffs.v1.slide(log.text(base), hunks)[1]):
        if lo < hi:
            if slide and not ok(lo, hi + gone + 2):
                return True
        elif rest:
            run = not gone or ok(p + 1, p + gone + 1)
            gap = not new or gone > 1 or ok(p, p + 2) or (gone == 1 and ok(p + 1, p + 3))
            if not (run and gap):
                return True
    return False


def bytes_run(chars):
    return len("".join(chars).encode())


def share(a, b):
    """Do two texts share a run of TRACE bytes?"""
    a, b = a.encode(), b.encode()
    return len(b) >= TRACE <= len(a) and not {a[i:i + TRACE] for i in range(len(a) - TRACE + 1)}.isdisjoint(
        b[i:i + TRACE] for i in range(len(b) - TRACE + 1))


def by_insertion(run):
    """A run that came, as pieces: each insertion of 24 bytes or more alone, shorter neighbours together."""
    out, short = [], False
    for _, part in itertools.groupby(run, lambda x: x[0] >> 20):
        part = list(part)
        little = bytes_run(c for _, c in part) < TRACE
        if little and short:
            out[-1] += part
        else:
            out.append(part)
        short = little
    return out


def news(log, versions, split=True):
    """What came to the file, newest first: (index of the version that brought it, by whom, came?, characters)."""
    out = []
    for k in range(len(versions) - 1):
        (new, who), (old, _) = versions[k], versions[k + 1]
        for run in log.runs(new - old, new):
            out += [(k, who, True, part) for part in (by_insertion(run) if split else [run])]
        out += [(k, who, False, run) for run in log.runs(old - new, old)]
    return out


def windows(text):
    text = text.encode()
    return {text[i:i + TRACE] for i in range(len(text) - TRACE + 1)}


def longest(run, held):
    """The most bytes in a row of `run` whose characters pass `held`."""
    best = at = 0
    for i, c in run:
        at = at + len(c.encode()) if held(i) else 0
        best = max(best, at)
    return best


def shows(left, kept):
    """Do the characters `kept` have all of `left`, or 24 bytes in a row?"""
    return all(i in kept for i, _ in left) or longest(left, lambda i: i in kept) >= TRACE


def undone_after(log, pieces, base, hunks, main):
    """The pieces that the merge undoes, whatever E shows."""
    now = Log("")
    now.seq = list(log.seq)
    got = now.apply(base, hunks, main)
    fresh = set().union(*(windows("".join(c for _, c in run)) for run in now.runs(got - main, got)))
    return [p for p in pieces if p[2] and not shows([x for x in p[3] if x[0] in main], got)
            or not p[2] and not fresh.isdisjoint(windows("".join(c for _, c in p[3])))]


def undone(piece, n, kept, text_n, draft):
    """A piece that came: does E show nothing of it? `kept` are the characters of N that stay in E.
    A piece that went: has E the whole of it once more than N, or a run of 24 bytes that N has not?"""
    _, _, came, run = piece
    if came:
        return not shows([x for x in run if x[0] in n], kept)
    text = "".join(c for _, c in run)
    return count(draft, text) > count(text_n, text) or not (windows(text) & windows(draft)) <= windows(text_n)


def count(text, piece):
    """How often it stands there, also where two places overlap. So `near` can tell the difference."""
    return sum(text.startswith(piece, i) for i in range(len(text) - len(piece) + 1))


def near(a, b, hunks, piece):
    """count(b, piece) - count(a, piece), looking only at the places that the edit `hunks` from a to b touches."""
    def touched(text, places):
        starts = {i for lo, hi in places for i in range(max(0, lo - len(piece) + 1), hi)}
        return sum(text.startswith(piece, i) for i in starts if i + len(piece) <= len(text))
    olds, news, shift = [], [], 0
    for p, gone, new in hunks:  # a place that spans the seam counts: it begins before its end and ends after its start
        olds.append((p, p + max(gone, 0)))
        news.append((p + shift, p + shift + len(new)))
        shift += len(new) - gone
    return touched(b, news) - touched(a, olds)


def decide(log, versions, main, draft, cut=(), parts=PARTS, w=diffs.W_MAX, skip=True):
    """(base, hunks, marks) or (None, why, ()). `versions` newest first; `cut`: those the list has lost."""
    older = diffs.Budget(w)  # for all but N
    texts = [log.text(v) for v, _ in versions]
    n = versions[0][0]
    if draft == log.text(main):
        return n, [], ()
    edits = {0: diffs.lines(texts[0], draft, diffs.Budget(w))}
    size = lambda k: sum(g + len(t) for _, g, t in edits[k])
    ids = log.ids(n)
    kept = set(ids) - {i for p, g, _ in edits[0] for i in ids[p:p + g]}
    split = "split" in parts
    pieces = news(log, versions, split)
    lost = tuple(p for p in pieces if undone(p, n, kept, texts[0], draft))
    k = 0
    if lost and "nearest" in parts:
        exact = [i for i, t in enumerate(texts) if t == draft]
        by_saves = lambda i: all(who == "save" for _, who in versions[:i])
        if not (exact and "return" in parts) and not (skip and "saves" in parts and by_saves(len(texts) - 1)):
            possible, least = [0], size(0)
            for i in range(1, len(texts)):
                if skip and abs(len(texts[i]) - len(draft)) > least:
                    continue  # the distance is not less than that
                edits[i] = diffs.lines(texts[i], draft, older, whole=False)
                if older.spent:
                    return None, "too much work", ()
                if "evidence" not in parts or not any(
                        share(t, "".join(c for _, c in run)) for _, _, t in edits[i] if t
                        for at, _, came, run in pieces if came and at < i):
                    possible.append(i)
                    least = min(least, size(i))
            near = {0 if "saves" in parts and by_saves(i) else i for i in possible if size(i) == least}
            if len({texts[i] for i in near}) > 1:
                return None, "no single base", ()
            k = min(near)
    base = versions[k][0]
    if k and "touch" in parts and touches(log, base, edits[k], main):
        return None, "conflict", ()
    if "slide" in parts and touches(log, base, edits[k], main, rest=False):
        return None, "ambiguous", ()
    if "twice" in parts and stands_twice(log, base, edits[k], main):
        return None, "stands twice", ()
    if cut and "cut" in parts and not any(came and any(i in n for i, _ in run) and not undone(p, n, kept, texts[0], draft)
                                          for p in pieces for _, _, came, run in [p]):
        older = news(log, [versions[-1], *cut], split)
        if any(who == "app" and undone(p, n, kept, texts[0], draft) for p in older for who in [p[1]]):
            return None, "old version unknown", ()
    if "merged" in parts:
        after = undone_after(log, pieces, base, edits[k], main)
        lost = tuple(p for p in pieces if p in lost or p in after)
    return base, edits[k], lost


def kind(piece, k, after):
    """The mark of a piece, if the version k was chosen. `after`: the pieces that the merge undoes."""
    return "Kept" if piece[0] < k and piece not in after else "SavedOver" if piece[1] == "save" else "TakenBack"


def marks_of(log, versions, main, base, hunks, lost):
    """The marks as they are stored: (reason, version, came?, characters). Pieces that stand side by side in one version and
    have one reason get one mark."""
    order = [v for v, _ in versions]
    k, after, out = order.index(base), undone_after(log, lost, base, hunks, main), []
    for p in lost:
        mark = [kind(p, k, after), p[0], p[2], list(p[3])]
        if out and out[-1][:3] == mark[:3] and p[2]:
            ids = log.ids(order[p[0]])
            if ids[ids.index(out[-1][3][-1][0]) + 1:][:1] == [p[3][0][0]]:
                out[-1][3] += p[3]
                continue
        out.append(mark)
    return out


def stands_twice(log, base, hunks, main):
    ids, now = [None, *log.ids(base), None], [(None, ""), *((i, c) for i, c in log.seq if i in main), (None, "")]
    for p, gone, new in hunks:
        if not new:
            continue
        left = next((x for x in range(p, -1, -1) if ids[x] is None or ids[x] in main), 0)
        right = next(x for x in range(p + gone + 1, len(ids)) if ids[x] is None or ids[x] in main)
        a = 0 if ids[left] is None else next(x for x, (i, _) in enumerate(now) if i == ids[left])
        b = len(now) - 1 if ids[right] is None else next(x for x, (i, _) in enumerate(now) if i == ids[right])
        came = "".join(c for i, c in now[a + 1:b] if i not in base)
        if came and (came in new or new in came):
            return True
    return False


# --- histories

def edit(r, text, new_text):
    """One change a person or an agent makes."""
    paragraphs = text.split("\n\n")
    i = r.randrange(len(paragraphs))
    start = sum(len(p) + 2 for p in paragraphs[:i])
    kind = r.choice(["word", "word", "paragraph", "sentence", "append", "typo", "cut", "rewrite"])
    if kind == "paragraph":
        return [(start, 0, new_text(r, 1).strip() + "\n\n")]
    if kind == "append":
        return [(len(text), 0, "- " + new_text(r, 1)[:60].strip() + "\n")]
    body = paragraphs[i]
    if len(body) < 60:
        return [(start, 0, "note ")]
    at = r.randrange(0, len(body) - 50)
    if kind == "word":
        return [(start + at, 0, " " + new_text(r, 1)[:r.randint(3, 9)])]
    if kind == "sentence":
        return [(start + at, 0, " " + new_text(r, 1)[:r.randint(30, 80)] + ".")]
    if kind == "typo":
        return [(start + at, 1, r.choice("abcdefgh"))]
    if kind == "cut":
        return [(start + at, r.randint(5, 49), "")]
    return [(start + at, r.randint(5, 29), new_text(r, 1)[:r.randint(5, 40)])]


# What the writer had loaded, who wrote since, and what it deletes on purpose
KINDS = {
    "an older version, of the app": dict(stale=True),
    "an older version, which has left the list": dict(stale=True, forgotten=True),
    "an older one, and another program has saved since": dict(stale=True, who="save"),
    "the last version": dict(mixed=True),
    "the last, and cuts 30 % or more of what the app wrote last": dict(wipe="part"),
    "the last, and deletes all that the app wrote last": dict(wipe="all"),
    "the last, and deletes all that it saved last itself": dict(wipe="all", who="save"),
    "the last, saved since, and deletes a passage of the app from before": dict(wipe="all", later=True),
}


def history(r, stale=False, forgotten=False, mixed=False, wipe=None, who="app", later=False):
    """(log, versions, main, index of the version that was loaded, the writer's text as a version)."""
    new_text = diffs.han if r.random() < 0.4 else diffs.prose
    log = Log(new_text(r, 6))
    versions = [(frozenset(i for i, _ in log.seq), "app")]
    for i in range(r.randint(2, 4) if later else r.randint(1, 4)):
        v = versions[0][0]
        by = r.choice(["app", "save"]) if mixed else "save" if later and i else who
        versions.insert(0, (log.apply(v, edit(r, log.text(v), new_text), v), by))
    loaded = r.randrange(1, len(versions)) if stale else 0
    mine = versions[loaded][0]
    if wipe:
        gone = (versions[-2][0] - versions[-1][0]) & mine if later else versions[0][0] - versions[1][0]
        if not gone or later and len(log.runs(gone, mine)) > 1:
            return None
        spots = [i for i, x in enumerate(log.ids(mine)) if x in gone]
        first = r.randrange(0, len(spots) // 2 + 1) if wipe == "part" else 0
        many = r.randint(len(spots) * 3 // 10, len(spots) - first) if wipe == "part" else len(spots)
        mine = log.apply(mine, [(spots[0] + first, many, "")], mine)
    if not wipe or r.random() < 0.5:
        mine = log.apply(mine, edit(r, log.text(mine), new_text), mine)
    main = versions[0][0]
    if r.random() < 0.3:  # confirmed in the app, and not in the file yet
        main = log.apply(main, edit(r, log.text(main), new_text), main)
    return log, versions, main, loaded, mine


def promise(log, versions, main, got, marks):
    """What came to the file and is gone from MAIN has a mark, and so has a whole piece that is back. Checked apart
    from `decide`, by identities for what came, and by the texts for what is back."""
    named = [m[3] for m in marks]
    for _, _, came, run in news(log, versions):
        there = {i for i, _ in run} & main
        if came and there and there.isdisjoint(got):
            assert run in named, "gone without a mark"
        if not came and bytes_run(c for _, c in run) >= TRACE and "".join(c for _, c in run) in "\0".join(
                "".join(c for _, c in new) for new in log.runs(got - main, got)):
            assert run in named, "back without a mark"


def outcome(log, versions, main, loaded, mine, forgotten, parts):
    base = versions[loaded][0]
    truth = (main - (base - mine)) | (mine - base)
    draft = log.text(mine)
    if draft in (log.text(main), log.text(versions[0][0])) or draft == log.text(base):
        return None  # nothing to decide, or an unchanged buffer: that is a return, by the spec's choice
    known, cut = (versions[:loaded], versions[loaded:]) if forgotten else (versions, ())
    chosen, hunks, marks = decide(log, known, main, draft, cut, parts)
    if parts == PARTS:
        assert (chosen, hunks, marks) == decide(log, known, main, draft, cut, skip=False), "a version that was skipped was the nearest"
    if chosen is None:
        return "asked", hunks
    writers, shift, back = log.ids(mine), 0, set()
    for p, gone, new in hunks:
        back.update(i for i in writers[p + shift:p + shift + len(new)] if i in base and i not in versions[0][0])
        shift += len(new) - gone
    got = log.apply(chosen, hunks, main)
    if parts == PARTS:
        promise(log, known, main, got, marks)
    if log.text(got) == log.text(truth):
        return "right", None
    if (truth - mine) - got or back:
        return "undone", "marked" if marks else "silent"
    if (base - mine) & got:
        return "kept", "marked" if marks else "silent"
    return "other", "marked" if marks else "silent"


RULES = {"always the last version": frozenset(), "the nearest, and nothing else": frozenset({"nearest"}), "the rule": PARTS} | {
    f"without `{x}`": PARTS - {x} for x in ("return", "evidence", "saves", "touch", "cut")}  # `merged` has a control of its own in `main`, and `split` in marks.py


def measure(job):
    title, n = job
    kind, rows = KINDS[title], []
    for name, parts in RULES.items():
        count, r, done = Counter(), random.Random(11), 0
        while done < n:
            h = history(r, **kind)
            got = h and outcome(*h, kind.get("forgotten"), parts)
            if got:
                done += 1
                count[got[0]] += 1
                if got[0] != "asked" and got[1] == "silent":
                    count["silent"] += got[0] == "undone"
        rows.append((name, count))
    return title, rows


def small_cases():
    """Sequences with two possible writers, each with what the rule has to say."""
    def case(versions, main, draft, w=diffs.W_MAX, kinds=False):
        log, ids = Log(""), []
        for i, (text, who) in enumerate(reversed(versions)):
            old = ids[-1][0] if ids else frozenset()
            ids.append((log.apply(old, diffs.lines(log.text(old), text, diffs.Budget()), old), who))
        ids = ids[::-1]
        n = ids[0][0]
        top = log.apply(n, diffs.lines(log.text(n), main, diffs.Budget()), n)
        base, hunks, marks = decide(log, ids, top, draft, w=w)
        if base is None:
            return hunks, 0
        if kinds:
            marks = [m[0] for m in marks_of(log, ids, top, base, hunks, marks)]
        return log.text(log.apply(base, hunks, top)), marks if kinds else len(marks)
    app, save = "app", "save"
    # The app's X was published, 1234 is confirmed and not in the file. The text is not taken for an edit of that.
    assert case([("Xabcdef", app), ("abcdef", app)], "Xabcdef1234", "abcdef123") == ("conflict", 0)
    # The same, if a publish that never got to its swap put its version on the list: X and 4 go.
    assert case([("Xabcdef1234", app), ("Xabcdef", app), ("abcdef", app)], "Xabcdef1234", "abcdef123") == ("abcdef123", 2)
    # Two programs loaded abcdef; one saved X, the other saves Y. The last save stands, and X is marked.
    assert case([("Xabcdef", save), ("abcdef", app)], "Xabcdef", "abcdefY") == ("abcdefY", 1)
    # The same bytes when the app brought X: it stays, with the mark.
    assert case([("Xabcdef", app), ("abcdef", app)], "Xabcdef", "abcdefY") == ("XabcdefY", 1)
    # Equally near to two versions. If a save brought the newer one, both answers give the same text.
    assert case([("ac", app), ("ab", app)], "ac", "ad") == ("no single base", 0)
    assert case([("ac", save), ("ab", app)], "ac", "ad") == ("ad", 1)
    # The app put XY in the place of b; a program that still has b types XY after it. b is there again, and marked.
    assert case([("aXY", app), ("ab", app)], "aXY", "abXY") == ("abXY", 1)
    # One of two equal letters goes, and MAIN has something between them: also when N is the base, or for a return
    assert case([("aa", app)], "aXa", "a") == ("ambiguous", 0)
    assert case([("aa", app), ("a", app)], "aXa", "a") == ("ambiguous", 0)
    # A long piece shows in part: its writer had it, however much of the rest is gone
    long = "the agent wrote this whole passage, and most of it is not wanted. "
    assert case([("ab" + long * 2, app), ("ab", app)], "ab" + long * 2, "ab" + long[:30]) == ("ab" + long[:30], 0)
    # The same, but the app has deleted meanwhile what the save still shows: nothing of the piece is left, and it is marked
    assert case([("a" + "x" * 24 + "b", app), ("a", app)], "ab", "a" + "x" * 24) == ("a", 1)
    # A program had read XY, and a loss of power took that version out of the file and off the list: asked
    assert case([("ab", app)], "abXY", "abXYc") == ("stands twice", 0)
    # A passage went, and a save has its halves on both sides of q. MAIN has lost q, so they stand side by side again, and
    # that is marked. If MAIN has an X there, they do not
    a, b = "A" * 12, "B" * 12
    halves = [("startqrest", app), ("startqrest" + a + b, app)]
    assert case(halves, "startrest", f"start{a}q{b}rest") == (f"start{a}{b}rest", 1)
    assert case(halves, "startXrest", f"start{a}q{b}rest") == (f"start{a}X{b}rest", 0)
    # An older version comes out, and what came since stays, whoever brought it: `Kept`
    two = [("SabPcd", app), ("Sabcd", save), ("abcd", app)]
    assert case(two, "SabPcd", "abcdW", kinds=True) == ("SabPcdW", ["Kept", "Kept"])
    assert case([("Xabcdef", save), ("abcdef", app)], "Xabcdef", "abcdefY", kinds=True) == ("abcdefY", ["SavedOver"])
    assert case([("aXY", app), ("ab", app)], "aXY", "abXY", kinds=True) == ("abXY", ["TakenBack"])
    # The work. A passage is written anew, beyond what a search may take: an edit of N, since nothing came back or went
    old, new = "the quick brown fox jumps over it", "pack my box with five dozen jugs"
    assert case([(old, app)], old, new, w=50) == (new, 0)
    # The same if the app has written elsewhere since: nothing of that goes, so no older version is compared
    since = "Written by the app since. "
    assert case([(since + old, app), (old, app)], since + old, since + new, w=50) == (since + new, 0)
    # The same where something of the app's goes, so that older versions count: asked
    assert case([(old, app), (old[4:], app)], old, new, w=50) == ("too much work", 0)
    # No version is compared if only saves came to the file: whichever is the nearest counts as N
    assert case([(old, save), (old[4:], app)], old, new, w=50) == (new, 1)


def check_near(n=20_000):
    """Whether a piece stands there once more can be seen near the changes."""
    r = random.Random(5)
    for _ in range(n):
        a, b = ("".join(r.choice("ab") for _ in range(r.randint(0, 14))) for _ in "ab")
        piece = "".join(r.choice("ab") for _ in range(r.randint(1, 4)))
        assert near(a, b, diffs.lines(a, b, diffs.Budget()), piece) == count(b, piece) - count(a, piece), (a, b, piece)


def session(r, make, size, versions=256):
    """The texts of a list, newest first, as typing in the app makes it: 20 to 60 characters for each publish, for some time
    in one place, at times a new paragraph, a word replaced, or some of it deleted again."""
    text = ""
    while len(text) < size:
        text += make(r, 6).strip() + "\n\n"
    out, spot, left, pool = [text[:size]], 0, 0, make(r, 6).replace("\n", " ")
    while len(out) < versions:
        text = out[-1]
        if not left:
            spot, left = text.find("\n\n", r.randrange(len(text))), r.randint(5, 40)
            spot = len(text) if spot < 0 else spot
        what, at = r.random(), r.randrange(len(text) - 40)
        if what < 0.8:
            i = r.randrange(len(pool) - 70)
            new = pool[i:i + r.randint(20, 60)] + ("" if r.random() < 0.9 else "\n\n")
            text, spot = text[:spot] + new + text[spot:], spot + len(new)
        elif what < 0.9:
            text = text[:at] + pool[:r.randint(3, 12)] + text[at + r.randint(3, 12):]
        else:
            cut = min(spot, r.randint(5, 40))
            text, spot = text[:spot - cut] + text[spot:], spot - cut
        left -= 1
        out.append(text)
    return out[::-1]


def work():
    """How many steps the two budgets of one save are asked for."""
    print("| Written anew in one save | N: steps |\n|---|---|")
    for name, make in (("English", diffs.prose), ("Chinese", diffs.han)):
        r = random.Random(5)
        head, tail, pool = make(r, 6), make(r, 6), "".join(make(r, 6) for _ in range(20)).replace("\n", " ")
        for size in (1000, 2000, 3000, 4000, 5000):
            b = diffs.Budget()
            diffs.lines(head + pool[:size] + tail, head + pool[-size:] + tail, b)
            print(f"| {size:,} characters, {name} | {'used up' if b.spent else f'{b.used:,}'} |", flush=True)
    print("\n| 256 versions of the app | The save | N: steps | compared | steps |\n|---|---|---|---|---|")
    for name, make in (("English", diffs.prose), ("Chinese", diffs.han)):
        for size in (20_000, 100_000):
            r = random.Random(3)
            texts = session(r, make, size)
            n, pool = texts[0], "".join(make(r, 6) for _ in range(3)).replace("\n", " ")
            at = next(i for i in range(len(n)) if i >= len(texts[1]) or n[i] != texts[1][i])  # where the app wrote last
            far = len(n) // 3 if at > len(n) // 2 else 2 * len(n) // 3
            gone = n[:max(0, at - 5)] + n[at + 7:]
            for what, e in (("12 characters of the last piece go, a sentence comes elsewhere", gone[:far] + " " + pool[:60] + gone[far:]),
                            ("300 characters around it are written anew", n[:max(0, at - 150)] + pool[100:400] + n[at + 150:]),
                            ("1,500 characters around it are written anew", n[:max(0, at - 750)] + pool[100:1600] + n[at + 750:])):
                first, older, seen = diffs.Budget(), diffs.Budget(), 0
                size_of = lambda hunks: sum(g + len(t) for _, g, t in hunks)
                least = size_of(diffs.lines(n, e, first))
                for text in texts[1:]:
                    if abs(len(text) - len(e)) <= least and not older.spent:
                        seen, least = seen + 1, min(least, size_of(diffs.lines(text, e, older, whole=False)))
                print(f"| {size:,} characters, {name} | {what} | {first.used:,} | {seen} | {'used up: asked' if older.spent else f'{older.used:,}'} |", flush=True)
    print("\n| Written anew around what the app wrote last, 40 versions of 6,000 characters | with 10^7 steps | without a bound | of 12 |\n|---|---|---|---|")
    for size in (300, 800):
        both = Counter()
        for seed in range(12):
            r = random.Random(seed)
            make = diffs.prose if seed % 2 else diffs.han
            texts = session(r, make, 6000, 40)
            log = Log(texts[-1])
            versions = [(frozenset(i for i, _ in log.seq), "app")]
            for text in reversed(texts[:-1]):
                v = versions[0][0]
                versions.insert(0, (log.apply(v, diffs.lines(log.text(v), text, diffs.Budget()), v), "app"))
            n, pool = texts[0], "".join(make(r, 6) for _ in range(3)).replace("\n", " ")
            at = next((i for i in range(len(n)) if i >= len(texts[1]) or n[i] != texts[1][i]), len(n))
            e = n[:max(0, at - size // 2)] + pool[100:100 + size] + n[at + size // 2:]
            got = [decide(log, versions, versions[0][0], e, w=w) for w in (diffs.W_MAX, 10**10)]
            both[tuple("an edit" if base is not None else f"asked, {why}" for base, why, _ in got)] += 1
        for (bound, free), count in both.most_common():
            print(f"| {size} characters | {bound} | {free} | {count} |", flush=True)


def one_edit(text, fresh):
    for p in range(len(text) + 1):
        yield [(p, 0, fresh)]
        if p < len(text):
            yield [(p, 1, "")]
            yield [(p, 1, fresh)]


def every_small_history(start, x="x", trace=24, parts=PARTS):
    """All histories of two versions after `start`, each one edit, of the app or a save; MAIN at N or one edit ahead;
    a program that had loaded any of the three makes one edit. The promise holds for each. `x`: what the first edit
    brings; `trace`: how many bytes in a row show a piece."""
    global TRACE
    seen, asked, named, TRACE = 0, 0, 0, trace
    first = Log(start)
    v0 = frozenset(i for i, _ in first.seq)
    for h1 in one_edit(start, x):
        for h2, by1, by2 in ((h, a, b) for h in one_edit(diffs.v1.replay(start, h1), "y") for a in ("app", "save") for b in ("app", "save")):
            log = Log("")
            log.seq = list(first.seq)
            v1 = log.apply(v0, h1, v0)
            v2 = log.apply(v1, h2, v1)
            versions = [(v2, by2), (v1, by1), (v0, "app")]
            for ahead in [None, *one_edit(log.text(v2), "z")]:
                here = Log("")
                here.seq = list(log.seq)
                main = here.apply(v2, ahead, v2) if ahead else v2
                for loaded in range(3):
                    text = here.text(versions[loaded][0])
                    for h in one_edit(text, "w"):
                        now = Log("")
                        now.seq = list(here.seq)
                        base, hunks, marks = decide(now, versions, main, diffs.v1.replay(text, h), parts=parts)
                        seen += 1
                        if base is None:
                            asked += 1
                        else:
                            named += len(marks_of(now, versions, main, base, hunks, marks))
                            promise(now, versions, main, now.apply(base, hunks, main), marks)
    TRACE = 24
    return f"all {seen:,} small histories from `{start}` with `{x}`, {trace} bytes: nothing is gone without a mark; {100 * asked / seen:.0f} % asked, {named:,} marks"


def main():
    if sys.argv[1:] == ["work"]:
        return work()
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1500
    check_near()
    small_cases()
    print("the sequences with two possible writers come out as the spec says")
    for args in (("a",), ("aa",), ("a", "xy", 1)):
        print(every_small_history(*args))
    try:
        every_small_history("a", "xy", 1, PARTS - {"merged"})
        sys.exit("MISSED: the marks go by the save alone")
    except AssertionError as e:
        print(f"caught: the marks go by the save alone: {e}")
        globals()["TRACE"] = 24
    print()
    print("| The writer had loaded | Rule | Right | Asked | Undone | without a mark | Kept | Other |\n|---|---|---|---|---|---|---|---|")
    table = {}
    with multiprocessing.get_context("fork").Pool(4) as pool:
        for title, rows in pool.imap(measure, [(k, n) for k in KINDS]):
            for name, count in rows:
                table[title, name] = count
                cells = " | ".join(f"{100 * count[x] / n:.1f} %" for x in ("right", "asked", "undone", "silent", "kept", "other"))
                print(f"| {title if name == 'always the last version' else ''} | {name} | {cells} |", flush=True)
    print(f"\n{n} histories for each kind")
    old, lost, two, last, _, wiped, own, before = KINDS
    get = lambda kind, rule, what: table[kind, rule][what] / n
    assert get(old, "always the last version", "undone") > 0.5, "the control does not fail"
    assert get(old, "the rule", "undone") <= 0.005 and get(last, "the rule", "undone") == 0
    assert all(get(k, "the rule", "silent") <= 0.002 for k in KINDS)
    # each part alone, on the writers it is there for
    assert get(lost, "without `cut`", "undone") > 0.5 and get(lost, "the rule", "undone") < 0.05
    assert get(wiped, "the rule", "right") > get(wiped, "without `return`", "right") + 0.2
    assert get(own, "the rule", "right") > get(own, "without `saves`", "right") + 0.2
    assert get(before, "the rule", "asked") < get(before, "without `evidence`", "asked") - 0.05
    assert get(wiped, "the rule", "kept") < get(wiped, "without `touch`", "kept") - 0.05


if __name__ == "__main__":
    main()
