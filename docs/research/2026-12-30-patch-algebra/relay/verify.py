"""Exhaustive finite checks. Graph phase uses event sets, permission phase uses bit masks."""
from collections import Counter
from itertools import product
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent


def checked(name, expected):
    src = (HERE / f"{name}.lean").read_text()
    assert max(map(len, src.splitlines())) <= 100
    declared = sorted(re.findall(r"^theorem (\w+)", src, re.M))
    assert len(declared) == expected
    assert declared == sorted(re.findall(r"^#print axioms (\w+)", src, re.M))
    assert not re.search(r"\b(sorry|admit|axiom|native_decide|unsafe)\b", src)
    return len(declared)


def proofs():
    declarations = {"Scope": checked("Scope", 20), "Exposure": checked("Exposure", 8)}
    with TemporaryDirectory(dir=HERE) as work:
        for folder, name, flags in [(HERE.parent, "Nested", ["-o", f"{work}/Nested.olean"]),
                                    (HERE, "Scope", []), (HERE, "Exposure", [])]:
            p = subprocess.run(["lean", "-DwarningAsError=true", *flags, f"{name}.lean"],
                               cwd=folder, text=True, capture_output=True,
                               env=dict(os.environ, LEAN_PATH=work))
            print(p.stdout, p.stderr, end="")
            p.check_returncode()
            assert "sorryAx" not in p.stdout
            if name in declarations:
                assert p.stdout.count("axioms") == declarations[name]
            for used in re.findall(r"axioms: \[([^]]+)\]", p.stdout):
                assert set(used.split(", ")) <= {"propext", "Classical.choice", "Quot.sound"}


def bits(x):
    while x:
        b = x & -x
        yield b.bit_length() - 1
        x ^= b


def walk(i, parents):
    seen = set()
    todo = [i]
    while todo:
        j = todo.pop()
        if j not in seen:
            seen.add(j)
            todo.extend(parents[j])
    return seen


def joined(table, keys):
    return set().union(*(table[k] for k in keys))


def cached(parents, lines):
    """A pair of lines, indexed by 1 and 2. MAIN is 0. Never scan all old ancestors."""
    carry, behind, idx, outside = [], [], [], []
    for i, (p, line) in enumerate(zip(parents, lines, strict=True)):
        old = tuple(set().union(*(idx[j][k] for j in p)) for k in range(3))
        cut = joined(behind, p)
        delta = joined(outside, p) - cut
        if line:
            carry.append({i} | joined(carry, p) | old[line])
            outside.append(delta | {i})
        else:
            for j in delta:
                old[lines[j]].update(carry[j])
            carry.append(set())
            outside.append(set())
            cut |= delta | {i}
        behind.append(cut)
        idx.append(old)
    return carry, behind, idx, outside


def check_graph(p, lines, full, stats):
    scope, past, idx, outside = cached(p, lines)
    # Independent whole-graph construction of Q. It preserves non-cover input edges.
    direct = [set() if not l else {j for j in ps if lines[j]}
              for l, ps in zip(lines, p, strict=True)]
    q = [ps | {j for j in full[i] if lines[i] and lines[j] == lines[i]}
         for i, ps in enumerate(direct)]
    oracle = [walk(i, q) if l else set() for i, l in enumerate(lines)]
    assert scope == oracle
    for i, l in enumerate(lines):
        base = joined(full, (m for m in full[i] if not lines[m]))
        assert past[i] == base and outside[i] == full[i] - base
        assert outside[i] <= scope[i] <= full[i]
        for k in (1, 2):
            expected = joined(oracle, (j for j in base if lines[j] == k))
            assert idx[i][k] == expected
        if not l:
            continue
        plain = walk(i, direct)
        assert scope[i] == plain.union(*(idx[x][lines[x]] for x in plain))
        if i == len(p) - 1:
            wrong = plain.union(*(idx[i][lines[x]] for x in plain))
            own_only = plain.union(*({j for j in past[x] if lines[j] == lines[x]}
                                     for x in plain))
            assert own_only <= scope[i] <= wrong
            stats["lost"] += own_only != scope[i]
            stats["inflated"] += wrong != scope[i]
    stats["graphs"] += 1
    stats["vertices"] += len(lines)


def graphs():
    stats = Counter()
    for n in range(1, 6):
        for raw in product(*(range(1 << i) for i in range(n))):
            parents = [set(bits(x)) for x in raw]
            full = [walk(i, parents) for i in range(n)]
            for lines in product(range(3), repeat=n):
                check_graph(parents, lines, full, stats)
    assert stats == {"graphs": 254253, "vertices": 1265583, "lost": 624, "inflated": 2192}
    print("graph checks", dict(stats), flush=True)


def posets(n, past=(), cuts=(0,)):
    # Enumerate each strict partial order compatible with the fixed numbering once.
    if len(past) == n:
        yield past, cuts
        return
    for down in cuts:
        new = tuple(v | (1 << len(past)) for v in cuts if not down & ~v)
        yield from posets(n, past + (down,), cuts + new)


def price_table(labels):
    # Bit 0 = Alice OWN, bit 1 = Bob OWN. 0 is empty, 3 means ANY.
    table = [0]
    for label in labels:
        table += [x | label for x in table]
    return table


def prices():
    stats = Counter()
    for n in range(1, 6):
        all_ids = (1 << n) - 1
        for past, cuts in posets(n):
            stats["orders"] += 1
            newer = [sum(1 << i for i, p in enumerate(past) if p & (1 << j))
                     for j in range(n)]
            masks = range(1 << n)
            maximal = [sum(1 << i for i in bits(m) if not newer[i] & m) for m in masks]
            classes, answers = {}, {}
            for tags in product(range(4), repeat=n):
                stats["assignments"] += 1
                table = price_table(tags)
                # Three possible denial sets. ANY passes all. A third OWN actor
                # behaves like a reader with no undo rights on this alphabet.
                all_bad, a_bad, b_bad = (
                    sum(1 << i for i, tag in enumerate(tags) if tag not in ok)
                    for ok in ((0,), (0, 1), (0, 2)))
                core = [maximal[all_bad & m] | maximal[a_bad & m] | maximal[b_bad & m]
                        for m in masks]
                h = core[-1]
                local = sum(1 << i for i, tag in enumerate(tags)
                            if table[newer[i]] | tag != table[newer[i]])
                assert local == h
                # Equivalence of all closed-target tests and principal up-set tests.
                profile = tuple(table[newer[i] | (1 << i)] for i in range(n))
                tests = tuple(table[all_ids ^ v] for v in cuts)
                assert classes.setdefault(profile, tests) == tests
                assert answers.setdefault(tests, profile) == profile
                jumps = price_table([p if (1 << i) & h else 0 for i, p in enumerate(profile)])
                assert all(jumps[all_ids ^ v] == table[all_ids ^ v] for v in cuts)
                for i in bits(h):
                    # Complement of the principal up-set is a legal closed cut.
                    missing = newer[i] | (1 << i)
                    assert all_ids ^ missing in cuts
                    assert table[missing] != table[(h & missing) ^ (1 << i)]
                    assert not any(newer[j] & h for j in bits(newer[i] & h))
                    stats["essential"] += 1
                for v in cuts:
                    remaining = all_ids ^ v
                    assert table[remaining] == table[h & remaining]
                    assert core[remaining] == h & remaining
                stats["targets"] += len(cuts)
                if n <= 4:
                    for left in cuts:
                        for right in cuts:
                            assert core[left | right] == core[core[left] | core[right]]
                    stats["pairs"] += len(cuts) ** 2
            stats["classes"] += len(classes)
            if len(cuts) == n + 1:
                assert len(classes) == (n + 1) ** 2
    assert stats == {"orders": 407, "assignments": 376292, "targets": 5033848,
                     "pairs": 880160, "essential": 983145, "classes": 73786}
    print("permission checks", dict(stats), flush=True)


def lives(targets, mask):
    for i in reversed(range(len(targets))):
        if mask & (1 << i):
            mask &= ~targets[i]
    return mask


def effects():
    """Count arbitrary control incidence graphs, including non-realizable mixed targets."""
    stats = Counter()
    for n in range(1, 6):
        full = (1 << n) - 1
        for targets in product(*(range(1 << i) for i in range(n))):
            final = lives(targets, full)
            ctrl = sum(1 << i for i, row in enumerate(targets) if row)
            changes = [(ctrl & ~v, lives(targets, v) ^ (final & v))
                       for v in range(full + 1)
                       if all(not targets[i] & ~v for i in bits(v))]
            for owners in range(full + 1):
                # The reviewer is Alice. A set bit means Alice, zero means Bob.
                # She has OWN for a controller only if she has it for all targets.
                allowed = 0
                for i, row in enumerate(targets):
                    if owners & (1 << i) and not row & ~allowed:
                        allowed |= 1 << i
                stats["labeled"] += 1
                for incoming, changed in changes:
                    stats["cuts"] += 1
                    if not incoming:
                        assert not changed
                    if not incoming & ~allowed:
                        assert not changed & ~allowed
                        stats["passed"] += 1
                        stats["changed"] += bool(changed)
                    if not incoming & ~owners and changed & ~owners:
                        stats["ignoring_inheritance"] += 1
    assert stats == {"labeled": 33866, "cuts": 359744, "passed": 71312,
                     "changed": 11836, "ignoring_inheritance": 34946}
    # A Bob insertion 0, Alice's old ANY Undo 1, Alice's new Revert 2.
    # Only checking the new controller's author would change Bob's old insertion.
    assert lives((0, 1, 2), 3) == 2 and lives((0, 1, 2), 7) == 5
    print("control checks", dict(stats))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    proofs()
    graphs()
    prices()
    effects()
