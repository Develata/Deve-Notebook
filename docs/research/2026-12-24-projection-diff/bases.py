"""Which version did the outside writer start from? Three rules against known histories.

The host wrote the versions V[m], ..., V[1], V[0] = N to one file, one after the other. A program
outside loaded one of them, edited it and saved the whole text E. If it had loaded an older one, E
takes back what the host wrote since: the program never saw it. Nothing in E says so.

  last        E is always an edit of N
  nearest     E is an edit of the version that needs the smallest diff
  proposed    1. E is exactly an older version: a return to it, so an edit of N.
              2. The nearest version is N: an edit of N. Two different ones equally near: asked.
              3. The nearest is an older V[k], and the edit V[k] -> E touches nothing the host changed
                 since (S2's rule Q9 for a stale agent): an edit of V[k].
              4. It touches such a place. If E shows each piece that the host brought since V[k], whole
                 or by a long run, the writer saw them: an edit of N. Else asked.
              5. The host keeps a list of versions with a bound. If the bound has cut it, and E takes back
                 whole a change that the host made before the oldest one left: asked.

Each outcome is compared with the merge from the version that was truly loaded:

  right       the same text
  asked       a candidate: nothing of the host's or of the file's is taken out of the notebook
  undone      the host's text is gone from the main version, though the writer never saw it
  kept        the writer saw the host's text and deleted it; it stays. The spec marks these.
  other       any other difference

Run with `python3 -I bases.py`. Exit 0 when the assertions at the end hold.
"""
import importlib.util
import pathlib
import random
import sys
from collections import Counter

spec = importlib.util.spec_from_file_location("diffs", pathlib.Path(__file__).resolve().parent / "diffs.py")
diffs = importlib.util.module_from_spec(spec)
sys.modules["diffs"] = diffs
spec.loader.exec_module(diffs)

TRACE = 24  # bytes: a run of the host's text this long in E shows that the writer saw it


class Log:
    """All characters ever, in one order, with the deleted ones; a version is a set of positions' IDs."""

    def __init__(self, text):
        self.seq = [[i, c] for i, c in enumerate(text)]
        self.next = len(text)

    def text(self, version):
        return "".join(c for i, c in self.seq if i in version)

    def ids(self, version):
        return [i for i, _ in self.seq if i in version]

    def apply(self, base, hunks, onto):
        """The edit `hunks` of `base`, as identities, applied to the version `onto`."""
        ids, onto = self.ids(base), set(onto)
        for p, gone, new in reversed(hunks):
            onto -= set(ids[p:p + gone])
            after = ids[p - 1] if p else None
            at = next(i for i, x in enumerate(self.seq) if x[0] == after) + 1 if p else 0
            fresh = [[self.next + i, c] for i, c in enumerate(new)]
            self.next += len(new)
            self.seq[at:at] = fresh
            onto |= {i for i, _ in fresh}
        return frozenset(onto)

    def fits(self, base, hunks, onto):
        """S2's Q9 for a whole text. A repeated character lets a hunk slide; over the whole range where
        it could lie, the characters are still there, side by side, and so are the two beside them."""
        old, now = [None, *self.ids(base), None], [None, *self.ids(onto), None]
        where = {i: p for p, i in enumerate(now) if i is not None}
        for (_, gone, _), (lo, hi) in zip(hunks, diffs.v1.slide(self.text(base), hunks)[1]):
            run = old[lo:hi + gone + 2]
            at = 0 if run[0] is None else where.get(run[0])
            if at is None or now[at:at + len(run)] != run:
                return False
        return True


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
    if len(body) < 40:
        return [(start, 0, "note ")]
    at = r.randrange(0, len(body) - 30)
    if kind == "word":
        return [(start + at, 0, " " + new_text(r, 1)[:r.randint(3, 9)])]
    if kind == "sentence":
        return [(start + at, 0, " " + new_text(r, 1)[:r.randint(30, 80)] + ".")]
    if kind == "typo":
        return [(start + at, 1, r.choice("abcdefgh"))]
    if kind == "cut":
        return [(start + at, r.randint(5, 29), "")]
    return [(start + at, r.randint(5, 29), new_text(r, 1)[:r.randint(5, 40)])]


def way(text, new):
    return diffs.lines(text, new, diffs.Budget())


def size(hunks):
    return sum(g + len(t) for _, g, t in hunks)


def saw(old, last, draft):
    """Does the draft show each piece that the host brought from `old` to `last`: whole, or a long run of it?"""
    gone = {i for p, g, _ in way(last, draft) for i in range(p, p + g)}
    raw, shift, pieces = draft.encode(), 0, 0
    for p, g, new in way(old, last):
        if new:
            pieces += 1
            at, piece = p + shift, new.encode()
            whole = gone.isdisjoint(range(at, at + len(new)))
            if not whole and not any(piece[i:i + TRACE] in raw for i in range(len(piece) - TRACE + 1)):
                return False
        shift += len(new) - g
    return pieces > 0


def last(log, versions, draft):
    return 0, way(log.text(versions[0]), draft)


def nearest(log, versions, draft):
    all_ = [(size(h), k, h) for k, h in ((k, way(log.text(v), draft)) for k, v in enumerate(versions))]
    _, k, h = min(all_, key=lambda x: x[:2])
    return k, h


def proposed(log, versions, draft):
    texts = [log.text(v) for v in versions]
    edits = [way(t, draft) for t in texts]
    if draft in texts:
        return 0, edits[0]
    least = min(map(size, edits))
    near = [k for k, h in enumerate(edits) if size(h) == least]
    k = near[0]
    if len({texts[x] for x in near}) > 1:
        return None, None
    if texts[k] == texts[0]:
        return 0, edits[0]
    if log.fits(versions[k], edits[k], versions[0]):
        return k, edits[k]
    if saw(texts[k], texts[0], draft):
        return 0, edits[0]
    return None, None


RULES = dict(last=last, nearest=nearest, proposed=proposed)


def history(r, stale, wipe):
    new_text = diffs.han if r.random() < 0.4 else diffs.prose
    log = Log(new_text(r, 6))
    versions = [frozenset(i for i, _ in log.seq)]
    for _ in range(r.randint(1, 4)):
        v = versions[0]
        versions.insert(0, log.apply(v, edit(r, log.text(v), new_text), v))
    loaded = r.randrange(1, len(versions)) if stale else 0
    base = versions[loaded]
    text, changes = log.text(base), []
    mine = base
    if wipe:  # on purpose the writer deletes what the host brought last, or a part of it
        gone = versions[loaded] - versions[loaded + 1]
        if not gone:
            return None
        ids = log.ids(mine)
        spots = [i for i, x in enumerate(ids) if x in gone]
        first = r.randrange(0, len(spots) // 2 + 1) if wipe == "part" else 0
        many = r.randint(len(spots) * 3 // 10, len(spots) - first) if wipe == "part" else len(spots)
        changes = [(spots[0] + first, many, "")]
        mine = log.apply(mine, changes, mine)
    if not wipe or r.random() < 0.5:
        mine = log.apply(mine, edit(r, log.text(mine), new_text), mine)
    return log, versions, loaded, mine


def taken_back(log, before, after, last, got, hunks):
    """Is the change `before` -> `after`, which the host made, wholly undone in `got`?"""
    came = (after - before) & last
    went = log.text(before - after)
    return bool(came and longest(log, came & got) < min(4, len(came))) or bool(went and any(went in t for _, _, t in hunks))


def longest(log, ids):
    """The longest run of these characters that stand side by side."""
    best = run = 0
    for i, _ in log.seq:
        run = run + 1 if i in ids else 0
        best = max(best, run)
    return best


def outcome(rule, log, versions, loaded, mine, forgotten=False):
    base = versions[loaded]
    truth = log.text((versions[0] - (base - mine)) | (mine - base))
    draft = log.text(mine)
    if draft == log.text(versions[0]) or draft == log.text(base):
        return None
    k, hunks = rule(log, versions[:loaded] if forgotten else versions, draft)
    if k is None:
        return "asked"
    got = log.apply(versions[k], hunks, versions[0])
    if forgotten and rule is proposed and any(
            taken_back(log, versions[j + 1], versions[j], versions[0], got, hunks) for j in range(loaded - 1, len(versions) - 1)):
        return "asked"
    text = log.text(got)
    if text == truth:
        return "right"
    brought = versions[0] - versions[loaded]
    if brought - got:
        return "undone"
    if (base - mine) & got:
        return "kept"
    return "other"


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1500
    table = {}
    kinds = {
        "it had loaded an older version": (True, False),
        "it had loaded an older version, which has left the list": (True, "forgotten"),
        "it had loaded the last version": (False, False),
        "it had loaded the last version, and cuts what the host wrote last by 30 % or more": (False, "part"),
        "it had loaded the last version, and deletes all that the host wrote last": (False, "all"),
    }
    print("| The writer | Rule | Right | Asked | Undone | Kept | Other |")
    print("|---|---|---|---|---|---|---|")
    for title, (stale, wipe) in kinds.items():
        for name, rule in RULES.items():
            count, r, done = Counter(), random.Random(11), 0
            while done < n:
                h = history(r, stale, wipe if wipe != "forgotten" else False)
                got = h and outcome(rule, *h, wipe == "forgotten")
                if got:
                    count[got] += 1
                    done += 1
            table[title, name] = count
            cells = " | ".join(f"{100 * count[x] / n:.1f} %" for x in ("right", "asked", "undone", "kept", "other"))
            print(f"| {title if name == 'last' else ''} | {name} | {cells} |", flush=True)
    stale = table["it had loaded an older version", "proposed"]
    print(f"\n{n} histories for each kind")
    assert table["it had loaded an older version", "last"]["undone"] > 0.5 * n, "the control does not fail"
    assert stale["undone"] <= 0.02 * n, stale


if __name__ == "__main__":
    main()
