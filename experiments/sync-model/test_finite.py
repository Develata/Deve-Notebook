"""Cross-check the abstract exchange using graphs given by edge colours.

Expected closures are computed from the input matrix, never from a
replica's own dependency or head functions. Numeric IDs run backwards.
"""

import unittest
from itertools import combinations, permutations, product

from exchange import Exchange, Limit
from replica import Copy, Op, Outcome, Replica
from test_traces import drain, offer, peer


def graphs(n):
    pairs = list(combinations(range(n), 2))
    for edges in product(range(3), repeat=len(pairs)):
        parents, auth = [[] for _ in range(n)], [[] for _ in range(n)]
        for (earlier, later), kind in zip(pairs, edges, strict=True):
            if kind:
                (parents if kind == 1 else auth)[later].append(n - earlier)
        yield [(n - i, tuple(parents[i]), tuple(auth[i])) for i in range(n)]


def settled(graph, records):
    admitted, tips = set(), set()
    for key, parents, auth in graph:
        requirements = set(parents) | set(auth)
        if key in records and requirements <= admitted:
            admitted.add(key)
            tips.difference_update(requirements)
            tips.add(key)
    return admitted, tips


def expected_states(graph, rules, records):
    """Detect bad edges by transitive closure, independent of arrival order.

    A vertex can witness a regression when its entire past is present.
    A witness rejects every recorded descendant reachable along recorded
    edges, even if a different prerequisite of that descendant is missing.
    """
    past, bad = {}, set()
    for k, parents, auth in graph:
        if k not in records:
            continue
        deps = set(parents + auth)
        past[k] = deps.union(*(past[d] for d in deps if d in records))
        if past[k] <= records and any(rules[d] > rules[k] for d in deps):
            bad.add(k)
    states = {}
    for k, ancestors in past.items():
        if k in bad or not ancestors.isdisjoint(bad):
            states[k] = Outcome.REJECTED
        elif ancestors <= records:
            states[k] = Outcome.ADMITTED
        else:
            states[k] = Outcome.PARKED
    return states


def subsets(keys):
    for n in range(len(keys) + 1):
        for group in combinations(keys, n):
            yield frozenset(group)


class Finite(unittest.TestCase):
    def test_four_ops_all_edge_colours_arrival_subsets_and_hint_answers(self):
        cases = 0
        keys = {1, 2, 3, 4}
        masks = list(subsets(sorted(keys)))
        for graph in graphs(4):
            ops = [Op(i, p, a) for i, p, a in graph]
            source = peer(*reversed(ops))
            _, heads = settled(graph, keys)
            self.assertEqual(source.heads(), heads)
            for known in masks:
                initial, initial_heads = settled(graph, known)
                for hits in masks:
                    # Including stale hints that report a present original absent.
                    sink = peer(*(o for o in reversed(ops) if o.id in known))
                    self.assertEqual(sink.heights.keys(), initial)
                    self.assertEqual(sink.heads(), initial_heads)
                    x = offer(source, sink, hits=hits)
                    sent = drain(x)
                    self.assertTrue(keys - known <= set(sent))
                    self.assertEqual(len(sent), len(set(sent)))
                    if known <= hits:
                        self.assertEqual(set(sent), keys - known)
                    self.assertEqual(sink.heights.keys(), keys)
                    self.assertEqual(sink.heads(), heads)
                    cases += 1
        self.assertEqual(cases, 729 * 16 * 16)

    def test_every_monotone_version_labelling_on_three_ops(self):
        cases = 0
        for graph in graphs(3):
            for values in product((1, 2, 3), repeat=3):
                rules = dict(zip((3, 2, 1), values, strict=True))
                if any(rules[d] > rules[k] for k, p, a in graph for d in p + a):
                    continue
                ops = [Op(k, p, a, rules[k]) for k, p, a in graph]
                source = peer(*reversed(ops), versions=(1, 2, 3))
                for support in subsets((1, 2, 3)):
                    records = {k for k in rules if rules[k] in support}
                    ready, tips = settled(graph, records)
                    sink = Replica(support)
                    x = offer(source, sink, hits=rules)
                    sent = drain(x)
                    self.assertEqual(set(sent), records)
                    for k, p, a in graph:
                        for d in p + a:
                            if k in records and d in records:
                                self.assertLess(sent.index(d), sent.index(k))
                    self.assertEqual(sink.heights.keys(), ready)
                    self.assertEqual(sink.heads(), tips)
                    sink.upgrade((1, 2, 3))
                    added = drain(offer(source, sink, hits=rules))
                    self.assertEqual(set(added), rules.keys() - records)
                    self.assertEqual(sink.heights.keys(), rules.keys())
                    cases += 1
        # By underlying edge count: empty; one; a chain or two forks;
        # complete. Every edge independently takes one of two colours.
        labelings = 27 + 3 * 2 * 18 + 4 * (10 + 14 + 14) + 8 * 10
        self.assertEqual(cases, labelings * 8)

    def test_nonmonotone_labels_missing_records_and_every_arrival_order(self):
        cases = 0
        for graph in graphs(3):
            for values in product((1, 2, 3), repeat=3):
                rules = dict(zip((3, 2, 1), values, strict=True))
                if all(rules[d] <= rules[k] for k, p, a in graph for d in p + a):
                    continue
                ops = [Op(k, p, a, rules[k]) for k, p, a in graph]
                for known in subsets((3, 2, 1)):
                    expected = expected_states(graph, rules, known)
                    ready = {k for k in known if expected[k] == Outcome.ADMITTED}
                    for order in permutations(o for o in ops if o.id in known):
                        source = peer(*order, versions=(1, 2, 3))
                        self.assertEqual(source.state, expected)
                        self.assertEqual(source.heights.keys(), ready)
                        sink = Replica((1, 2, 3))
                        self.assertEqual(set(drain(offer(source, sink))), ready)
                        self.assertEqual(sink.heights.keys(), ready)
                        cases += 1
        # Choose and order any subset of three vertices: 1 + 3 + 6 + 6.
        self.assertEqual(cases, (27 * 27 - 367) * 16)

    def test_opposite_delivery_orders_and_dependencies_first(self):
        ops = (Op(5), Op(2, auth=(5,)), Op(4, auth=(5,)), Op(1, (4,), (2,)))
        for arrival in permutations(ops):
            x = offer(peer(*arrival), Replica(), Limit(1, 1))
            # 2 and 4 tie. Both must precede 1, even on different DAGs.
            self.assertEqual(drain(x), [5, 2, 4, 1])


class Topologies(unittest.TestCase):
    def test_static_neighbours_or_only_a_relay(self):
        # Siblings share author and causal context, but have distinct bodies.
        root = Op(1, target="repo")
        a, b = Op(2, auth=(1,), author="X"), Op(3, auth=(1,), author="X")
        join = Op(4, parents=(2,), auth=(3,), author="Y")
        expected = {1: "Ada", 2: "X", 3: "X", 4: "Y"}
        for links in [
            ((0, 1), (1, 2), (2, 0)),
            ((0, 3), (1, 3), (2, 3)),
        ]:
            ends = sorted({i for edge in links for i in edge})
            nodes = [peer(a, root), peer(root, b, signature=2), peer(join), Replica()]
            self.assertEqual(nodes[2].missing(), {2, 3})
            nodes[2].reopen()
            for _ in range(len(ends)):
                for left, right in links:
                    for i, j in [(right, left), (left, right)]:
                        x = offer(nodes[i], nodes[j], Limit(1, 1), hits=expected)
                        if not x.done:
                            ask = x.request()
                            data = x.sender.serve(ask)
                            x.deliver(data, lose_after=len(data.frames))
                        drain(x)
            for index in ends:
                node = nodes[index]
                self.assertEqual(node.heads(), {4})
                self.assertEqual({k: node.kept[k].op.author for k in node.heights}, expected)
            self.assertEqual(nodes[0].kept[1].signature, 1)
            self.assertEqual(nodes[1].kept[1].signature, 2)

    def test_incompatible_relay_is_not_a_path_for_newer_ops(self):
        leaf = peer(Op(1, rules=2), versions=(1, 2))
        relay, sink = Replica(), Replica((1, 2))
        for _ in range(2):
            drain(offer(leaf, relay))
            drain(offer(relay, sink))
        self.assertEqual(sink.kept, {})
        relay.upgrade((1, 2))
        drain(offer(leaf, relay))
        drain(offer(relay, sink))
        self.assertEqual(sink.state[1], Outcome.ADMITTED)

    def test_a_relay_must_support_the_entire_dependency_path(self):
        p = Op(1, rules=2)
        x = Op(2, auth=(1,), rules=3)
        y = Op(3, auth=(2,), rules=3)
        source = peer(p, x, versions=(1, 2, 3))
        relay = Replica((1, 3))
        sink = peer(p, y, versions=(1, 2, 3))
        for _ in range(2):
            drain(offer(source, relay))
            missing = offer(relay, sink)
            self.assertEqual(missing.gaps, {2: False})
            drain(missing)
            drain(offer(sink, relay))
            drain(offer(relay, source))
        self.assertEqual(relay.state[2], Outcome.PARKED)
        self.assertEqual(sink.state[3], Outcome.PARKED)
        relay.upgrade((1, 2, 3))
        drain(offer(source, relay))
        again = offer(relay, sink)
        self.assertEqual(again.gaps, {2: True})
        drain(again)
        self.assertEqual(sink.heads(), {3})

    def test_delivery_does_not_turn_an_invalid_relay_copy_into_an_original(self):
        sink = peer(Op(2, auth=(1,)))
        self.assertEqual(sink.put(Copy(Op(1), 0)), Outcome.REFUSED)
        self.assertEqual(sink.state[2], Outcome.PARKED)
        self.assertEqual(sink.missing(), {1})
        self.assertEqual(drain(Exchange(peer(Op(1)), sink, Limit(1, 1))), [1])
        self.assertEqual(sink.heads(), {2})
