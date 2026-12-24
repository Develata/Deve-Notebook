"""Three ways to turn a file saved by an outside editor into an edit, on the cases that matter.

  chars       diff v1 as signed (docs/work/2-p5.md, 6b): trim, Myers over characters, a budget, else
              the whole middle is replaced.
  lines       The same search over whole lines first. A line is known by its text without white space at
              its ends. A line that stays, and what lies between two that stay, then goes through
              `chars`; a block of which only crumbs stay is replaced as a whole.
  histogram   as `lines`, but the lines that stay are chosen by git's rule: the rarest line first.

Each case is built by editing characters that have an identity, so it is known which of them truly
stayed. A diff is judged by that, not only by its size:

  lost        characters that stayed, but that the diff deletes and enters again under a new author
  false       characters that were deleted, but that the diff keeps, since a new one looks the same
  islands     kept runs of one to three characters between two changes, inside the edited part

Run with `python3 -I diffs.py [case ...]`. Exit 0 when the assertions at the end hold.
"""
import importlib.util
import pathlib
import random
import re
import sys
import time
from array import array
from collections import Counter

D_MAX, W_MAX = 10**4, 10**7  # the pair proposed in 2-p5.md; not signed yet
CRUMB = 4  # kept runs shorter than this on average mean a block written anew

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("v1", HERE.parent / "2026-12-15-p5-diff" / "diff_v1.py")
v1 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(v1)


class Budget:
    def __init__(self, w=W_MAX, d=D_MAX):
        self.w, self.d, self.used, self.fell = w, d, 0, 0


def myers(a, b, budget):
    """The moves of diff v1's search ('M', 'R' delete, 'D' insert), or None when the budget is spent.

    The same rule as the reference, with arrays for the rounds; `check_reference` compares the two.
    """
    n, m = len(a), len(b)
    if abs(n - m) > budget.d:
        return None
    off = n + m + 1
    v = array("i", [-1]) * (2 * off + 1)
    rounds, w, d = [], budget.used, 0
    while True:
        if d > budget.d:
            budget.used = w
            return None
        lo, hi = max(-d, -m), min(d, n)
        lo += (lo + d) % 2
        row = array("i")
        for k in range(lo, hi + 1, 2):
            if w >= budget.w:
                budget.used = w
                return None
            w += 1
            if d == 0:
                x = 0
            else:
                xr, xd = v[off + k - 1], v[off + k + 1]
                right = 0 <= xr < n
                down = xd >= 0 and xd - k - 1 < m
                if down and (not right or k == -d or (k != d and xr < xd)):
                    x = xd
                elif right:
                    x = xr + 1
                else:
                    v[off + k] = -1
                    row.append(-1)
                    continue
            y = x - k
            start = x
            while x < n and y < m and a[x] == b[y]:
                x += 1
                y += 1
            w += x - start
            if w > budget.w:
                budget.used = budget.w
                return None
            v[off + k] = x
            row.append(x)
            if x == n and y == m:
                rounds.append((lo, row))
                budget.used = w
                return backtrack(n, m, rounds, d, k)
        rounds.append((lo, row))
        d += 1


def backtrack(n, m, rounds, d_end, k):
    def at(d, k):
        lo, row = rounds[d]
        i = (k - lo) // 2
        return row[i] if k >= lo and i < len(row) else -1

    moves, x = [], n
    for d in range(d_end, 0, -1):
        xr, xd = at(d - 1, k - 1), at(d - 1, k + 1)
        right = 0 <= xr < n
        down = xd >= 0 and xd - k - 1 < m
        if down and (not right or k == -d or (k != d and xr < xd)):
            x0, kp, move = xd, k + 1, "D"
        else:
            x0, kp, move = xr + 1, k - 1, "R"
        moves.append("M" * (x - x0))
        moves.append(move)
        x, k = (x0 - 1 if move == "R" else x0), kp
    moves.append("M" * x)
    return "".join(reversed(moves))


def char_hunks(a, b, base, budget):
    """diff v1 without its slide: hunks (position, deleted, inserted) in the coordinates of a + base."""
    p, s = v1.trim(a, b)
    mid_a, mid_b = a[p:len(a) - s], b[p:len(b) - s]
    if not mid_a and not mid_b:
        return []
    moves = myers(mid_a, mid_b, budget) if mid_a and mid_b else "R" * len(mid_a) + "D" * len(mid_b)
    if moves is None:
        budget.fell += 1
        return [(base + p, len(mid_a), mid_b)]
    return grouped(moves, mid_b, base + p)


def grouped(moves, b, base):
    out, x, y = [], 0, 0
    for run in re.finditer("M+|[RD]+", moves):
        text = run[0]
        if text[0] == "M":
            x, y = x + len(text), y + len(text)
        else:
            gone, new = text.count("R"), text.count("D")
            out.append((base + x, gone, b[y:y + new]))
            x, y = x + gone, y + new
    return out


def chars(a, b, budget):
    return v1.slide(a, char_hunks(a, b, 0, budget))[0]


LINE = re.compile(r"([^\r\n]*)(\r\n|\r|\n|$)")


def split(text):
    """[(start, what the line is known by)]: its text without white space at its ends."""
    return [(m.start(), m[1].strip(" \t")) for m in LINE.finditer(text) if m[0]]


def by_lines(a, b, budget, kept_lines, care=True):
    la, lb = split(a), split(b)
    pairs = kept_lines([x[1] for x in la], [x[1] for x in lb], budget)
    if pairs is None:
        budget.fell += 1
        pairs = []
    out, i, j = [], 0, 0
    ends_a, ends_b = [x[0] for x in la] + [len(a)], [x[0] for x in lb] + [len(b)]
    for x, y in [*pairs, (len(la), len(lb))]:
        out += block(a[ends_a[i]:ends_a[x]], b[ends_b[j]:ends_b[y]], ends_a[i], budget)
        if x < len(la):
            out += char_hunks(a[ends_a[x]:ends_a[x + 1]], b[ends_b[y]:ends_b[y + 1]], ends_a[x], budget)
        i, j = x + 1, y + 1
    return v1.slide(a, joined(out))[0]


def block(a, b, base, budget):
    """The characters between two lines that stay. If what stays of them comes in crumbs, the block
    was written anew: it is replaced as a whole."""
    hunks = char_hunks(a, b, base, budget)
    kept = len(a) - sum(gone for _, gone, _ in hunks)
    if len(hunks) > 1 and kept < CRUMB * (len(hunks) - 1):
        return [(base, len(a), b)]
    return hunks


def joined(hunks):
    """Two hunks that touch become one, as the slide expects hunks with something kept between them."""
    out = []
    for p, d, t in hunks:
        if out and out[-1][0] + out[-1][1] == p:
            q, e, s = out[-1]
            out[-1] = (q, e + d, s + t)
        else:
            out.append((p, d, t))
    return out


def lines(a, b, budget):
    def kept(x, y, budget):
        p, s = v1.trim(x, y)
        mid_x, mid_y = x[p:len(x) - s], y[p:len(y) - s]
        moves = myers(mid_x, mid_y, budget) if mid_x and mid_y else "R" * len(mid_x) + "D" * len(mid_y)
        if moves is None:
            return None
        pairs, i, j = [(k, k) for k in range(p)], p, p
        for move in moves:
            if move == "M":
                pairs.append((i, j))
            i, j = i + (move != "D"), j + (move != "R")
        return pairs + [(len(x) - s + k, len(y) - s + k) for k in range(s)]
    return by_lines(a, b, budget, kept)


def histogram(a, b, budget):
    def kept(x, y, budget):
        out, todo = [], [(0, len(x), 0, len(y))]
        while todo:
            x0, x1, y0, y1 = todo.pop()
            while x0 < x1 and y0 < y1 and x[x0] == y[y0]:
                out.append((x0, y0))
                x0, y0 = x0 + 1, y0 + 1
            while x0 < x1 and y0 < y1 and x[x1 - 1] == y[y1 - 1]:
                x1, y1 = x1 - 1, y1 - 1
                out.append((x1, y1))
            if x0 == x1 or y0 == y1:
                continue
            count, where, best = Counter(x[x0:x1]), {}, None
            budget.used += x1 - x0 + y1 - y0
            for i in range(x0, x1):
                where.setdefault(x[i], []).append(i)
            for j in range(y0, y1):
                if count.get(y[j], 65) > 64 or (best and count[y[j]] > best[0]):
                    continue
                for i in where[y[j]]:
                    n = 0
                    while i + n < x1 and j + n < y1 and x[i + n] == y[j + n]:
                        n += 1
                    if best is None or (count[y[j]], -n) < (best[0], -best[1]):
                        best = (count[y[j]], n, i, j)
            if best:
                _, n, i, j = best
                out += [(i + k, j + k) for k in range(n)]
                todo += [(x0, i, y0, j), (i + n, x1, j + n, y1)]
        return sorted(out)
    return by_lines(a, b, budget, kept)


WAYS = {"chars": chars, "lines": lines, "histogram": histogram}

# --- the cases: a text of characters with identities, and an edit of it

class Doc:
    """A text whose characters have identities: positions in the old text, or None for a new one."""

    def __init__(self, text):
        self.old, self.text, self.ids = text, text, list(range(len(text)))

    def put(self, at, gone, new):
        self.text = self.text[:at] + new + self.text[at + gone:]
        self.ids[at:at + gone] = [None] * len(new)

    def each(self, pattern, new):
        """Replaces every match, from the back; `new` is a text or a function of the match."""
        for m in reversed(list(re.finditer(pattern, self.text))):
            self.put(m.start(), len(m[0]), new(m) if callable(new) else new)

    def around(self, what, new, start=0):
        self.put(self.text.index(what, start), len(what), new)


WORDS = ("the a of and to in is that for it as was with be by on not he his but at are this have from or "
         "graph random percolation cluster threshold lattice bound measure limit rate function event edge "
         "vertex path open closed probability tail moment large deviation proof lemma apply above below").split()
HAN = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定行学法所民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期根论运农指几九区强放决西被干做必战先回则任取完"


def prose(r, paragraphs, width=0, end="\n"):
    out = []
    for _ in range(paragraphs):
        words = [r.choice(WORDS) for _ in range(r.randint(30, 90))]
        if width:
            row, rows = "", []
            for word in words:
                if row and len(row) + 1 + len(word) > width:
                    rows.append(row)
                    row = word
                else:
                    row = f"{row} {word}" if row else word
            out.append(end.join([*rows, row]))
        else:
            out.append(" ".join(words) + ".")
    return (end * 2).join(out) + end


def han(r, paragraphs):
    return "\n\n".join("".join(r.choice(HAN) if r.random() < 0.93 else "，" for _ in range(r.randint(60, 200))) + "。"
                       for _ in range(paragraphs)) + "\n"


CASES = {}


def case(f):
    CASES[f.__name__.replace("_", " ")] = f
    return f


@case
def one_word_changed(r):
    d = Doc(prose(r, 40))
    d.around("percolation", "bootstrap percolation", 4000)
    return d


@case
def a_paragraph_added(r):
    d = Doc(prose(r, 40))
    d.put(d.text.index("\n\n", 5000) + 2, 0, prose(r, 1) + "\n")
    return d


@case
def a_paragraph_moved(r):
    d = Doc(prose(r, 40))
    parts = d.text.split("\n\n")
    start = sum(len(p) + 2 for p in parts[:10])
    text = parts[10] + "\n\n"
    d.put(start, len(text), "")
    d.put(d.text.index("\n\n", 9000) + 2, 0, text)
    return d


@case
def a_section_written_anew_8_KB(r):
    d = Doc(prose(r, 60))
    at = d.text.index("\n\n", 6000) + 2
    end = d.text.index("\n\n", at + 8000)
    d.put(at, end - at, prose(r, 25)[:8000])
    return d


@case
def a_new_text_100_KB(r):
    d = Doc(prose(r, 300))
    d.put(0, len(d.text), prose(r, 300))
    return d


@case
def LF_to_CRLF_3000_lines(r):
    d = Doc(prose(r, 500, 70))
    d.each(r"\n", lambda m: "\n")  # touches nothing's looks, but see below
    d = Doc(d.old)
    for m in reversed(list(re.finditer(r"\n", d.text))):
        d.put(m.start(), 0, "\r")
    return d


@case
def LF_to_CRLF_30000_lines(r):
    d = Doc(prose(r, 4300, 70))
    ends = [m.start() for m in re.finditer(r"\n", d.text)]
    ids, old = [], 0
    for at in ends:
        ids += [*range(old, at), None, at]
        old = at + 1
    d.text, d.ids = d.text.replace("\n", "\r\n"), ids + list(range(old, len(d.old)))
    return d


@case
def LF_to_CRLF_and_an_edit(r):
    d = Doc(prose(r, 500, 70))
    for m in reversed(list(re.finditer(r"\n", d.text))):
        d.put(m.start(), 0, "\r")
    d.around("percolation", "bootstrap", 50000)
    return d


@case
def CRLF_to_LF_3000_lines(r):
    d = Doc(prose(r, 500, 70, "\r\n"))
    d.each(r"\r(?=\n)", "")
    return d


@case
def CRLF_to_CR(r):
    d = Doc(prose(r, 20, 70, "\r\n"))
    d.each(r"(?<=\r)\n", "")
    return d


@case
def the_last_line_break_taken_away(r):
    d = Doc(prose(r, 40))
    d.put(len(d.text) - 1, 1, "")
    return d


@case
def rewrapped_at_60_instead_of_72(r):
    d = Doc(prose(r, 60, 72))
    d.each(r"(?<=[^\n])\n(?=[^\n])", " ")
    paragraphs = d.text.split("\n\n")
    at = 0
    for p in paragraphs:
        row = 0
        for m in list(re.finditer(r"[^ ]+", p)):
            if m.end() - row > 60:
                d.put(at + m.start() - 1, 1, "\n")
                row = m.start()
        at += len(p) + 2
    return d


@case
def indented_differently_2000_lines(r):
    d = Doc("".join(f"{'  ' * r.randint(1, 3)}- {' '.join(r.choice(WORDS) for _ in range(6))}\n" for _ in range(2000)))
    d.each(r"(?m)^ +", lambda m: "\t" * (len(m[0]) // 2))
    return d


@case
def a_word_replaced_900_times(r):
    d = Doc(prose(r, 600))
    d.each(r"\bvertex\b", "node")
    return d


@case
def an_item_added_to_a_list_of_equals(r):
    d = Doc("- [ ] \n" * 200)
    d.put(7 * 100 + 6, 1, "call\n")
    return d


@case
def three_tasks_done(r):
    d = Doc("".join(f"- [ ] {r.choice(WORDS)} {r.choice(WORDS)}\n" for _ in range(400)))
    for line in (50, 51, 300):
        d.put([m.start() for m in re.finditer(r"\[ \]", d.text)][line] + 1, 1, "x")
    return d


@case
def a_column_added_to_a_table_of_500_rows(r):
    d = Doc("".join(f"| {r.choice(WORDS)} | {r.randint(0, 999)} | {r.choice(WORDS)} |\n" for _ in range(500)))
    d.each(r"\|(?= \w+ \|\n)", lambda m: "| 0 |")
    # the first bar stayed
    return d


@case
def Chinese_with_three_edits(r):
    d = Doc(han(r, 60))
    for at in (700, 3000, 6000):
        d.put(at, 4, "随机图")
    return d


@case
def a_Chinese_section_written_anew(r):
    d = Doc(han(r, 60))
    at = d.text.index("\n\n", 2000) + 2
    end = d.text.index("\n\n", at + 1200)
    d.put(at, end - at, han(r, 10)[:1200])
    return d


@case
def both_ends_of_1_MB(r):
    d = Doc(prose(r, 3200))
    d.put(10, 0, "x")
    d.put(len(d.text) - 10, 1, "y")
    return d


@case
def trailing_spaces_removed(r):
    d = Doc("".join(f"{' '.join(r.choice(WORDS) for _ in range(9))}{'  ' if i % 4 == 0 else ''}\n" for i in range(3000)))
    d.each(r"(?m) +$", "")
    return d


def judge(d, hunks):
    kept_old, at, out = set(), 0, []
    for p, gone, new in hunks:
        assert p >= at
        kept_old.update(range(at, p))
        out += [d.old[at:p], new]
        at = p + gone
    kept_old.update(range(at, len(d.old)))
    out.append(d.old[at:])
    assert "".join(out) == d.text, "the hunks do not give the draft"
    truly = {i for i in d.ids if i is not None}
    islands = sum(1 for (p, g, _), (q, _, _) in zip(hunks, hunks[1:]) if q - p - g <= 3)
    return dict(lost=len(truly - kept_old), false=len(kept_old - truly), hunks=len(hunks), islands=islands,
                breaks=sum(1 for i in kept_old - truly if d.old[i] in "\r\n"),
                size=sum(g + len(t) for _, g, t in hunks))


def check_reference(cases=3000):
    r = random.Random(7)
    for _ in range(cases):
        a = "".join(r.choice("ab\n") for _ in range(r.randint(0, 14)))
        b = "".join(r.choice("ab\n") for _ in range(r.randint(0, 14)))
        d, w = r.choice([(99, 9999), (4, 9999), (99, 20)])
        hunks, _, trace = v1.diff(a, b, d, w)
        budget = Budget(w, d)
        assert chars(a, b, budget) == hunks, (a, b, d, w)
        if trace["reason"] == "myers":
            assert budget.used == trace["w"]
        for way in (lines, histogram):
            judge(type("D", (), dict(old=a, text=b, ids=[]))(), way(a, b, Budget(w, d)))


def main():
    check_reference()
    print("diff v1 here equals the reference on 3,000 random pairs, and all three replay to the draft\n")
    wanted = sys.argv[1:] or list(CASES)
    print("| Case (characters) | Way | Lost | False | Hunks | Islands | Work | Gave up |")
    print("|---|---|---|---|---|---|---|---|")
    got = {}
    for name in wanted:
        d = CASES[name](random.Random(1))
        for way, f in WAYS.items():
            budget, start = Budget(), time.time()
            j = got[name, way] = judge(d, f(d.old, d.text, budget)) | dict(fell=budget.fell)
            label = f"{name} ({len(d.old):,})" if way == "chars" else ""
            print(f"| {label} | {way} | {j['lost']:,} | {j['false']:,} | {j['hunks']:,} | {j['islands']:,} "
                  f"| {budget.used:,} | {budget.fell or ''} |", flush=True)
            if time.time() - start > 20:
                print(f"slow: {time.time() - start:.0f} s", file=sys.stderr)
    # What ADR 0022 asks: a change of line breaks changes nothing but line breaks. Nothing is lost, and no
    # line break is taken for another. (Two words may share letters: that is `false`, and no fault here.)
    for name in wanted:
        if name.startswith(("LF to", "CRLF to")):
            print(f"\n{name}: " + ", ".join(
                f"{way} {'exact' if got[name, way]['lost'] == 0 and got[name, way]['breaks'] == 0 else 'NOT exact'}"
                for way in WAYS))
            assert got[name, "lines"]["lost"] == 0 and got[name, "lines"]["breaks"] == 0


if __name__ == "__main__":
    main()
