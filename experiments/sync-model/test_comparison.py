"""Repeat the three baseline enumerations, comparing actual transfers."""

import unittest
from itertools import chain, permutations, product
from random import Random

from delta import Delta
from replica import Op, Replica
from test_finite import graphs, subsets
from test_traces import offer, peer

VERSIONS = (1, 2, 3)


def run(exchange):
    slots, exact, bodies = [], [], []
    while not exchange.done:
        request = exchange.request()
        page = exchange.sender.cut.pages[request.number]
        slots.extend(page)
        if not request.direct:
            exact.extend(page)
        reply = exchange.sender.serve(request)
        bodies.extend(f.op.id for f in reply.frames)
        exchange.deliver(reply)
    return slots, exact, bodies


def past(source, tips):
    # Independent oracle, also for K with cross-document dependencies.
    seen, todo = set(), list(tips)
    while todo:
        k = todo.pop()
        if k not in seen:
            seen.add(k)
            op = source.kept[k].op
            todo.extend(op.parents + op.auth)
    return seen


class Comparison(unittest.TestCase):
    def compare(self, source, old, new, hits):
        before = set(new.kept)
        missing = source.heights.keys() - new.heights.keys()
        baseline = offer(source, old, hits=hits)
        delta = Delta(source, new, baseline.limit, answers=hits)
        search = delta.search
        heads = set(chain.from_iterable(search.heads.values()))
        self.assertEqual(past(source, heads), source.heights.keys())
        self.assertTrue(search.common <= new.heights.keys())
        residual = source.heights.keys() - past(source, search.common)
        self.assertTrue(missing <= residual)
        self.assertLessEqual(len(residual), max(0, 2 * len(missing) - 1))
        probes = list(chain.from_iterable(search.probes))
        self.assertEqual(len(set(probes) - heads), len(probes))
        self.assertLessEqual(len(search.probes), len(missing - heads) + bool(missing))
        self.assertLessEqual(len(probes), len(source.heights) - len(heads))
        self.assertLessEqual(len(probes), sum(len(source.kept[k].op.deps) for k in missing))

        old_slots, old_exact, _ = run(baseline)
        slots, exact, sent = run(delta)
        self.assertEqual(slots, [k for k in old_slots if k in residual])
        self.assertLessEqual(len(slots), len(old_slots))
        self.assertTrue(set(exact) <= set(old_exact))
        self.assertLessEqual(len(exact), len(old_exact))
        self.assertEqual(len(sent), len(set(sent)))
        if before.issubset(hits):
            self.assertEqual(set(sent), set(old_slots) - before)
        self.assertEqual(new.kept, old.kept)
        self.assertEqual(new.state, old.state)
        self.assertEqual(new.heights, old.heights)
        self.assertEqual(new.heads(), old.heads())

    def test_four_ops(self):
        cases = 0
        masks = list(subsets((1, 2, 3, 4)))
        for graph in graphs(4):
            ops = [Op(*row) for row in reversed(graph)]
            source = peer(*ops)
            for known in masks:
                initial = [op for op in ops if op.id in known]
                for hits in masks:
                    self.compare(source, peer(*initial), peer(*initial), hits)
                    cases += 1
        self.assertEqual(cases, 186624)

    def test_three_ops_versions_upgrades_and_regressions(self):
        monotone = regressions = 0
        for graph in graphs(3):
            for values in product(VERSIONS, repeat=3):
                labels = dict(zip((3, 2, 1), values, strict=True))
                ops = [Op(k, p, a, labels[k]) for k, p, a in graph]
                if all(labels[d] <= o.rules for o in ops for d in o.deps):
                    source = peer(*reversed(ops), versions=VERSIONS)
                    for support in subsets(VERSIONS):
                        old, new = Replica(support), Replica(support)
                        self.compare(source, old, new, labels)
                        old.upgrade(VERSIONS)
                        new.upgrade(VERSIONS)
                        self.compare(source, old, new, labels)
                        monotone += 1
                else:
                    for known in subsets((3, 2, 1)):
                        for order in permutations(o for o in ops if o.id in known):
                            source = peer(*order, versions=VERSIONS)
                            self.compare(source, Replica(VERSIONS), Replica(VERSIONS), ())
                            regressions += 1
        self.assertEqual((monotone, regressions), (2936, 5792))

    def test_longer_runs_forks_and_rejoining_paths(self):
        # Four vertices miss most overlaps between jumps of different sizes.
        rng = Random(912)
        for _ in range(300):
            ops, own = [], {}
            for k in range(1, 65):
                dag = rng.choice(("repo", "tree", "X", "Y"))
                earlier = own.setdefault(dag, [])
                parents = tuple(earlier[-1:])
                extra = rng.choice(ops).id if ops and rng.randrange(5) == 0 else None
                deps = (extra,) if extra and extra not in parents else ()
                ops.append(Op(k, parents, deps, target=dag))
                earlier.append(k)
            prefix = rng.randrange(65)
            initial = ops[:prefix] + [o for o in ops[prefix:] if rng.randrange(4) == 0]
            hits = {o.id for o in initial} | {o.id for o in ops if rng.randrange(3) == 0}
            self.compare(peer(*ops), peer(*initial), peer(*initial), hits)
