"""Stream bounded reference cases to the folder's Rust tests. No generated files."""
import importlib.util
import itertools
import json
from pathlib import Path
import random
import signal
import sys

RESEARCH = Path(__file__).resolve().parents[4] / "docs/research"


def model(folder, name):
    spec = importlib.util.spec_from_file_location(name, RESEARCH / folder / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def send(*fields):
    print(json.dumps(fields, separators=(",", ":")))


def lines():
    d = model("2026-12-24-projection-diff", "diffs")

    def vector(label, a, b, whole=True, work=d.W_MAX):
        budget = d.Budget(work)
        edits = d.lines(a, b, budget, whole=whole)
        assert d.v1.replay(a, edits) == b
        send(label, a, b, whole, work, budget.used, budget.fell, budget.breaks, edits)

    rng = random.Random(73)
    for i in range(1500):
        a, b = ("".join(rng.choices("abc \t\n\r\r\n文😀\x00", k=rng.randrange(70))) for _ in range(2))
        vector(str(i), a, b, i % 2 == 0, rng.choice([20, 300, d.W_MAX]))
    runs = ["".join(x) for i in range(5) for x in itertools.product("\r\n", repeat=i)]
    for x, y in itertools.product(runs, repeat=2):
        vector("two runs", "甲" + x + "乙", "甲" + y + "乙")
    for i in range(1500):
        words = rng.choices(["x", "yy", " ", "\u2028", "图", ""], k=6)
        a, b = ("".join(w + rng.choice(runs) for w in words) for _ in range(2))
        vector("mixed", a, b, i % 2 == 0)
    for name, make in d.CASES.items():
        doc = make(random.Random(1))
        vector(name, doc.old, doc.text)


def bases(walks=False):
    if walks:
        examples = model("2026-12-24-projection-diff", "marks")
        b = examples.bases
    else:
        b = model("2026-12-24-projection-diff", "bases")
    decide = b.decide

    def vector(log, versions, main, draft, *args, **kwargs):
        choice, hunks, marks = answer = decide(log, versions, main, draft, *args, **kwargs)
        if choice is None:
            result = hunks
        elif draft in (log.text(main), log.text(versions[0][0])):
            result = "known"
        else:
            def mark(m):
                _, index, came, chars = m
                at = index + (not came)
                pos = log.ids(versions[at][0]).index(chars[0][0])
                return at, pos, pos + len(chars)
            result = [next(i for i, (v, _) in enumerate(versions) if v == choice),
                      hunks, [mark(m) for m in b.marks_of(log, versions, main, choice, hunks, marks)]]
        masks = [(i, c, sum(1 << j for j, (v, _) in enumerate(versions) if i in v)
                  | (int(i in main) << len(versions))) for i, c in log.seq]
        send(b.TRACE, [who == "save" for _, who in versions], masks, draft, kwargs.get("w", b.diffs.W_MAX), result)
        return answer

    b.decide = vector
    if walks:
        cases = examples.replay("the rule")
        assert [(seed, gone, named) for seed, gone, named, _ in cases] == [
            ("2006", True, True), ("19", True, True)]
        return
    b.small_cases()
    for args in [("a",), ("aa",), ("a", "xy", 1)]:
        b.every_small_history(*args)
    for kind in b.KINDS.values():
        if kind.get("forgotten"):  # the spec stores one witness instead
            continue
        rng = random.Random(37)
        for _ in range(12):
            h = b.history(rng, **kind)
            if h:
                log, held, main, _, mine = h
                vector(log, held, main, log.text(mine))


def names():
    m = model("2026-12-25-projection-names", "names_model")

    def vector(model, s):
        listing = model.listing(s)
        done = s.copy()
        done.marks.clear()
        _, texts, _ = model.decide(done, listing, None)
        keys = list(s.recs)
        ids = {k: i + 1 for i, k in enumerate(keys)}
        ids[None] = 0
        digests = {None: None}

        def text(t):
            return digests.setdefault(t, len(digests))

        def place(p):
            return p and [ids[p[0]], p[1]]

        recs, entries, wanted = [], [], []
        locations = {None: None}
        for d, _, files in listing:
            for x, i, t in files:
                if not m.is_document(x):
                    continue
                locations[i] = len(entries)
                entries.append([locations[d], x, i, text(t)])
        for k in keys:
            r, n = s.recs[k], s.nodes[k]
            recs.append([ids[k], place(r), r.file, text(r.text),
                         r.staged and [r.staged, text(r.due)],
                         r.to and [place(r.to), place(r.to[2])], r.gone,
                         place(r.wanted), None if n.trash else place(n)])
            q = done.recs.get(k)
            # The model retains absent directory records, even when an
            # unidentifiable "d" has become a new "dx" on the same inode.
            if (not q or q.missed or q.gone or q.file not in locations or
                    (q.text is None and s.dirs[None].get(q.name) != q.file)):
                wanted.append(None)
            else:
                wanted.append([locations[q.file], k in done.marks])
        send(model.identity, recs, entries, wanted)

    rng = random.Random(331)
    for identity in [True, False]:
        for folder in [True, False]:
            machine = m.Model(folder=folder, outside=6, app=4, kills=3, identity=identity)
            start = machine.start()
            for _, first in machine.others(start):
                for _, second in machine.others(first):
                    vector(machine, second)
            for _ in range(100):
                state = machine.start()
                for _ in range(64):
                    if not state.old and rng.random() < .4:
                        vector(machine, state)
                    if any(state.budget) and rng.random() < .28 and (moves := machine.others(state)):
                        _, state = rng.choice(moves)
                    else:
                        label, state = machine.step(state)
                        if label == m.IDLE and not any(state.budget):
                            break


if __name__ == "__main__":
    if hasattr(signal, "alarm"):
        signal.alarm(60)
    {"lines": lines, "bases": bases, "marks": lambda: bases(True), "names": names}[sys.argv[1]]()
