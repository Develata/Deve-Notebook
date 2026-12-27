"""Discovery costs on concurrent edits, extremal DAGs and large directories."""

import unittest
from collections import deque
from random import Random

from delta import Delta
from discovery import digests, discover, target_key
from exchange import Limit
from replica import Copy, Op, Outcome
from test_comparison import past, run
from test_traces import peer


PAGE = Limit(4096, 1 << 20)


def typing(writers, delay):
    """Each author names its current heads. Other authors see an edit later."""
    rng = Random(1 if writers == 1 else 7)
    heads = [set() for _ in range(writers)]
    pending = deque()
    for k in range(20_000):
        while pending and pending[0].id + delay <= k:
            older = pending.popleft()
            for i, tips in enumerate(heads):
                if str(i) != older.author:
                    tips.difference_update(older.parents)
                    tips.add(older.id)
        i = rng.randrange(writers)
        op = Op(k, tuple(sorted(heads[i])), author=str(i))
        heads[i] = {k}
        pending.append(op)
        yield op


class Walk(unittest.TestCase):
    def test_typing_with_delayed_delivery(self):
        # Missing suffix, forks there, adaptive rounds, probe IDs, |D|.
        cases = {
            (1, 1): [(10, 0, 4, 4, 15), (100, 0, 7, 7, 127),
                     (1000, 0, 10, 10, 1023), (10000, 0, 14, 14, 16383)],
            (2, 2): [(100, 43, 6, 13, 123), (1000, 506, 9, 20, 1007),
                     (10000, 5020, 13, 28, 16131)],
            (2, 10): [(100, 64, 5, 37, 150), (1000, 661, 8, 61, 1334),
                      (10000, 6634, 11, 84, 10734)],
            (5, 5): [(100, 99, 4, 37, 185), (1000, 947, 7, 63, 1625),
                     (10000, 9533, 10, 86, 13091)],
        }
        for history, checks in cases.items():
            ops = list(typing(*history))
            src = peer(*ops)
            for d, forks, rounds, probes, size in checks:
                with self.subTest(history=history, missing=d):
                    dst = peer(*ops[:-d])
                    self.assertEqual(sum(len(o.deps) > 1 for o in ops[-d:]), forks)
                    search = discover(src, dst, PAGE)
                    residual = src.heights.keys() - past(src, search.common)
                    self.assertTrue(src.heights.keys() - dst.heights.keys() <= residual)
                    self.assertEqual((len(search.probes), sum(map(len, search.probes)),
                                      len(residual)), (rounds, probes, size))
                    self.assertLessEqual(size, 2 * d - 1)
                    # Check the hypothesis of the logarithmic bound itself.
                    self.assertEqual(len(search.growth), rounds - 1)
                    for room, proved in search.growth:
                        self.assertGreaterEqual(4 * proved, 3 * room)

    def test_chain_and_complete_layers_attain_the_residual_bound(self):
        for width in (1, 2, 5):
            for r in range(1, 10):
                d = 2 ** (r - 1) if width == 1 else width * (2**r - 1)
                ops = []
                for start in range(0, 2 * d + width, width):
                    deps = tuple(range(start - width, start)) if start else ()
                    ops.extend(Op(start + i, deps) for i in range(width))
                src, dst = peer(*ops), peer(*ops[:-d])
                x = Delta(src, dst, PAGE, answers=src.heights)
                per_round = 1 if width == 1 else width + 1
                self.assertEqual(list(map(len, x.search.probes)), [per_round] * r)
                self.assertEqual(len(x.offered), 2 * d - 1)
                self.assertEqual(len(run(x)[2]), d)
                self.assertEqual(src.heights, dst.heights)

    def test_missing_spine_attains_round_and_edge_bounds(self):
        # Every arm begins with another binary fork. Neither endpoint
        # can be replaced by two fresh probes within the edge allowance.
        d = 100
        roots = [Op(i) for i in range(2 * (d + 1))]
        arms = [Op(1000 + i, (2 * i, 2 * i + 1)) for i in range(d + 1)]
        spine = [Op(2000 + i, (1001 + i, 1999 + i if i else 1000))
                 for i in range(d)]
        dst = peer(*roots, *arms)
        src = peer(*roots, *arms, *spine)
        x = Delta(src, dst, PAGE)
        self.assertEqual(list(map(len, x.search.probes)), [2] * d)
        self.assertEqual(x.candidates, tuple(op.id for op in spine))

    def test_one_missing_merge_can_probe_every_nonhead(self):
        base = [Op(i) for i in range(513)]
        src = peer(*base, Op(999, tuple(range(513))))
        x = Delta(src, peer(*base), Limit(7, 10))
        self.assertEqual(x.search.probes, (tuple(range(513)),))
        self.assertEqual(x.candidates, (999,))

    def test_refilling_the_entire_budget_each_round_can_offer_quadratically_many(self):
        # One admissible use of a fresh-vertex allowance, including endpoints.
        # At step i we know i missing. Probe the next spine ID and only
        # the root of each old two-edge arm. The skipped middles accumulate.
        d = 16
        old, spine = [Op(d + 1)], []
        positives = {d + 1}
        for i in range(1, d + 1):
            parents = [i + 1]
            for _ in range((i - 1) // 2):
                root = d + 1 + len(old)
                old.extend([Op(root), Op(root + 1, (root,))])
                positives.add(root)
                parents.append(root + 1)
            self.assertLessEqual(1 + 2 * (len(parents) - 1), i)
            spine.append(Op(i, tuple(parents)))
        src = peer(*old, *reversed(spine))
        per_round = src.heights.keys() - past(src, positives)
        self.assertEqual(len(per_round), d + (d - 1) ** 2 // 4)
        self.assertGreater(len(per_round), 2 * d)
        x = Delta(src, peer(*old), PAGE, answers=src.heights)
        self.assertLessEqual(len(x.offered), 2 * d - 1)
        self.assertEqual(len(run(x)[2]), d)


class Directory(unittest.TestCase):
    def test_equal_cuts_in_different_orders_and_one_changed_group(self):
        docs = [Op(k, target=f"doc-{k}") for k in range(10_000)]
        extra = [Op(10000, target="repo"), Op(10001, target="tree"),
                 Op(10002, (0,), target="doc-0", branch="proposal"),
                 Op(10003, auth=(10000, 10002), target="repo")]
        src = peer(*docs, *extra)
        dst = peer(*reversed(extra), *reversed(docs))
        self.assertEqual(digests(src.tips), digests(dst.tips))
        x = Delta(src, dst, PAGE)
        self.assertEqual(x.search.sent_heads, 0)
        self.assertEqual(past(src, x.search.common), src.heights.keys())
        self.assertTrue(x.done)

        doc = docs[1]
        src.put(Copy(Op(10004, (doc.id,), target=doc.target)))
        group = target_key(doc.target)[1]
        count = sum(len(ids) for name, ids in src.tips.items()
                    if target_key(name)[1] == group)
        # Extra receiver heads make a digest differ even in the easy direction.
        reverse = Delta(dst, src, PAGE)
        self.assertEqual(reverse.search.sent_heads, count)
        self.assertFalse(reverse.search.changed)
        x = Delta(src, dst, PAGE)
        self.assertEqual(x.search.sent_heads, count)
        self.assertTrue(1 < count < len(docs))
        self.assertEqual(x.search.changed, {doc.target})
        self.assertEqual(run(x)[2], [10004])
        self.assertEqual(src.heights, dst.heights)

    def test_small_directory_and_parked_record(self):
        ops = [Op(i, target=f"d{i}") for i in range(256)]
        src, dst = peer(*ops), peer(*ops)
        self.assertEqual(discover(src, dst, PAGE).sent_heads, 256)
        older = Op(300, target="late")
        parked = Op(301, (300,), target="late")
        src.put(Copy(older))
        src.put(Copy(parked))
        self.assertEqual(dst.put(Copy(parked)), Outcome.PARKED)
        x = Delta(src, dst, PAGE)
        self.assertEqual(x.search.changed, {"late"})
        self.assertNotIn(301, x.search.common)
        self.assertEqual(run(x)[2], [300])
        self.assertEqual(src.heights, dst.heights)
