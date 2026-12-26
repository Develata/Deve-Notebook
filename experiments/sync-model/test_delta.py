"""Costs, counterexamples and non-ideal deliveries for the new exchange."""

import unittest
from itertools import chain
from unittest.mock import patch

from delta import Delta
from discovery import summarize
from exchange import Limit, Reply, Stop
from probe import probe
from replica import Copy, Op, Outcome, Replica
from test_comparison import past, run
from test_traces import drain, peer

ONE = Limit(1, 1)
PAGE = Limit(173, 127 * 1024)


def line(size):
    return [Op(i, (i - 1,) if i > 1 else ()) for i in range(1, size + 1)]


class Discovery(unittest.TestCase):
    def test_truncated_heads_or_probes_never_authorize_a_skip(self):
        src, dst = peer(*line(3)), peer(*line(2))
        for chunks in ([[]], [[(3,)], []]):
            with patch.object(Limit, "chunks", side_effect=chunks):
                with self.assertRaisesRegex(Stop, "number of heads"):
                    Delta(src, dst, ONE)
            self.assertEqual(dst.heads(), {2})

    def test_one_missing_tail_counts_metadata_too(self):
        for n in (1000, 4000, 16000):
            self.assertEqual(probe(n), (n, (n + 172) // 173, n, 1, 1, 0, 1, 1, 1, 1, 1, 0))

    def test_geometric_search_including_local_edits(self):
        ops = line(129)
        src = peer(*ops)
        for d in range(1, len(ops) + 1):
            common = len(ops) - d
            own = Op(300, (common,) if common else ())
            dst = peer(*ops[:common], own)
            x = Delta(src, dst, PAGE, answers=range(400))
            self.assertLessEqual(len(x.search.probes), d.bit_length())
            self.assertLessEqual(len(x.offered), 2 * d)
            self.assertEqual(drain(x), list(range(common + 1, 130)))

    def test_all_branches_repository_anchors_and_a_skipped_document(self):
        g = Op(1, target="repo")
        doc = Op(2, auth=(1,), target="X")
        main = Op(3, (2,), target="X")
        other = Op(4, (3,), target="X", branch="proposal")
        anchor = Op(5, auth=(4,), target="repo", branch="proposal")
        y = Op(6, auth=(2,), target="Y")
        src = peer(anchor, other, y, main, doc, g)
        sink = peer(g, doc, main, other)
        x = Delta(src, sink, ONE)
        self.assertEqual(x.search.heads, {"repo": {1, 5}, "X": {3, 4}, "Y": {6}})
        self.assertEqual(x.search.changed, {"repo", "Y"})
        self.assertFalse(x.search.probes)
        self.assertEqual(drain(x), [6, 5])
        self.assertFalse(Delta(src, sink, ONE).search.changed)

    def test_both_sides_of_a_merge_and_cross_document_order(self):
        # One covered fork, two new ones and a shared ancestor. The two
        # documents impose opposite order at different points in the past.
        root = Op(8, target="repo")
        a = Op(7, auth=(8,), target="X")
        b = Op(6, auth=(7,), target="Y")
        c = Op(5, (7,), (6,), target="X")
        sibling = Op(4, (7,), target="X")
        join = Op(3, (4, 5), target="X")
        end = Op(2, (6,), (3,), target="Y")
        src = peer(end, join, sibling, c, b, a, root)
        dst = peer(root, a, sibling, Op(1, (4,), target="X"))
        x = Delta(src, dst, ONE, answers={4, 5, 6, 7})
        self.assertTrue({4, 7} <= x.search.common)
        self.assertEqual(drain(x), [6, 5, 3, 2])
        self.assertEqual(dst.heads(), {1, 2})

    def test_cost_on_overlapping_runs_and_broad_cuts(self):
        # Eight independent histories. Some jump endpoints and interiors
        # can also be reached directly from another head.
        arms = [Op(i, (i - 8,) if i > 8 else ()) for i in range(1, 129)]
        heads = [Op(200 + i, (121 + i, 73 + (i + 1) % 8)) for i in range(8)]
        src = peer(*arms, *heads)
        for width in range(16):
            dst = peer(*arms[:8 * width + 3])
            d = len(src.heights) - len(dst.heights)
            x = Delta(src, dst, ONE)
            common = past(src, x.search.common)
            self.assertTrue(common <= dst.heights.keys())
            self.assertEqual(set(x.candidates), src.heights.keys() - common)
            self.assertLessEqual(len(x.candidates), 2 * d)
            flat = list(chain.from_iterable(x.search.probes))
            self.assertEqual(len(flat), len(set(flat)))
            self.assertEqual(len(drain(x)), d)

    def test_upgrade_with_opaque_head_and_parked_regression(self):
        base = Op(1)
        n2, n5 = Op(2, (1,), rules=2), Op(5, (1,), rules=2)
        h3 = Op(6, (5,), rules=3)
        src = peer(base, n2, n5, h3, versions=(1, 2, 3))
        sink = peer(base, Op(3, (2,)))
        self.assertEqual(drain(Delta(src, sink, ONE)), [])
        sink.upgrade((1, 2))
        self.assertEqual(drain(Delta(peer(base), sink, ONE)), [])
        x = Delta(src, sink, ONE, answers=range(7))
        self.assertEqual(x.search.heads["text"], {2, 6})
        self.assertEqual(drain(x), [2, 5])
        self.assertEqual(sink.state[3], Outcome.REJECTED)
        self.assertNotIn(6, sink.kept)

    def test_static_and_relay_paths_keep_authors_and_first_signatures(self):
        g = Op(1, target="repo")
        tree = Op(2, auth=(1,), target="tree")
        left = Op(3, auth=(2,), author="Lee", target="X")
        right = Op(4, auth=(2,), author="Jo", target="Y")
        joined = Op(5, (3,), (4,), target="X")
        for links in (((0, 1), (1, 2), (2, 0)), ((0, 3), (1, 3), (2, 3))):
            peers = [peer(g, tree, left), peer(g, tree, right, signature=2),
                     peer(joined), Replica()]
            active = set(chain.from_iterable(links))
            for _ in range(len(active)):
                for i, j in links:
                    for a, b in ((i, j), (j, i)):
                        drain(Delta(peers[a], peers[b], ONE))
            for i in active:
                self.assertEqual(peers[i].heads(), {5})
                self.assertEqual([peers[i].kept[k].op.author for k in (3, 4)], ["Lee", "Jo"])
            self.assertEqual([peers[i].kept[1].signature for i in (0, 1)], [1, 2])

    def test_parked_head_and_hole_in_support(self):
        src = peer(Op(5), Op(4, (5,), rules=2), Op(3, (4,), rules=3), versions=(1, 2, 3))
        dst = Replica((1, 3))
        # Even through an omitted version, 5 precedes 3 and clears its hint.
        self.assertEqual(run(Delta(src, dst, ONE, answers={3, 4})), ([5, 3], [], [5, 3]))
        self.assertEqual(dst.state[3], Outcome.PARKED)
        self.assertEqual(drain(Delta(dst, Replica((1, 2, 3)), ONE)), [5])
        dst.upgrade((1, 2, 3))
        x = Delta(src, dst, ONE)
        self.assertNotIn(3, x.search.common)
        self.assertEqual(drain(x), [4])
        self.assertEqual(dst.heads(), {3})


class Hints(unittest.TestCase):
    def test_real_false_positive_has_no_negative_below_it(self):
        # Fixed salt for this vector only. One unrelated receiver edit sets
        # all seven positions tested for 27503. No ancestry probe names it.
        base = Op(10)
        src = peer(base, Op(27503, (10,)), Op(12, (27503,)), Op(13, (12,)))
        dst = peer(base, Op(1, (10,)))
        with patch("discovery.token_bytes", return_value=bytes(16)):
            x = Delta(src, dst, PAGE)
        self.assertEqual(x.search.common, {10})
        self.assertNotIn(27503, dst.kept)
        self.assertNotIn(27503, set(chain.from_iterable(x.search.probes)))
        self.assertIn(27503, x.summary)
        self.assertNotIn(12, x.summary)
        self.assertEqual(run(x), ([27503, 12, 13], [27503], [27503, 12, 13]))
        self.assertEqual(dst.heads(), {1, 13})

    def test_salt_scope_bitmap_bound_and_exact_fallback(self):
        base, parent, mine = line(3)
        src = peer(base, parent, Op(4, (2,)))
        dst = peer(base, Op(30, (1,)))
        with patch("discovery.token_bytes", side_effect=[b"a" * 16, b"b" * 16]):
            first, second = [Delta(src, dst, ONE, cap=2) for _ in range(2)]
        self.assertNotEqual(first.summary.salt, second.summary.salt)
        self.assertEqual(first.search.common, {1})
        self.assertEqual(len(first.summary.bits), 2)
        self.assertIn(30, first.summary)
        dst.put(Copy(mine))  # Parked because 2 is missing.
        self.assertIn(3, summarize(dst, {1}, 3))
        x = Delta(src, dst, ONE, cap=2, answers=())
        self.assertIsNone(x.summary)
        self.assertEqual(run(x), ([2, 4], [2, 4], [2, 4]))

    def test_successors_and_the_parked_counterexample(self):
        src = peer(*line(3))
        self.assertEqual(run(Delta(src, Replica(), ONE, answers={2, 3})),
                         ([1, 2, 3], [], [1, 2, 3]))
        parked = peer(Op(3, (2,)))
        x = Delta(src, parked, ONE, answers={3})
        self.assertFalse(x.summary.closed)
        self.assertEqual(run(x), ([1, 2, 3], [3], [1, 2]))
        self.assertEqual(parked.heads(), {3})

    def test_recorded_rejection_does_not_break_propagation(self):
        # A permanent rules regression in an unrelated DAG and a false
        # positive on every tenth op of the missing chain.
        dst = peer(Op(500, target="X", rules=2), Op(501, (500,), target="X"),
                   versions=(1, 2))
        self.assertEqual(dst.state[501], Outcome.REJECTED)
        src = peer(*line(100))
        hits = set(dst.kept) | set(range(10, 101, 10))
        x = Delta(src, dst, PAGE, answers=hits, exception_cap=1)
        self.assertEqual(x.summary.exceptions, {501})
        self.assertIn(501, x.summary)
        self.assertEqual(x.offered, ())
        self.assertEqual(drain(x), list(range(1, 101)))
        self.assertEqual(dst.state[501], Outcome.REJECTED)

    def test_propagation_crosses_parked_records_and_stops_on_list_overflow(self):
        ops = line(6)
        src = peer(*ops)
        for cap in (1, 2):
            dst = peer(ops[1], ops[3])
            x = Delta(src, dst, ONE, answers={2, 3, 4, 5, 6}, exception_cap=cap)
            if cap == 2:
                self.assertEqual(x.summary.exceptions, {2, 4})
                self.assertEqual(x.offered, (2, 4))
            else:
                self.assertIsNone(x.summary.exceptions)
                self.assertEqual(x.offered, (2, 3, 4, 5, 6))
            self.assertEqual(drain(x), [1, 3, 5, 6])
            self.assertEqual(src.heights, dst.heights)
        with self.assertRaises(Stop):
            summarize(dst, set(), exception_cap=-1)


class Interruptions(unittest.TestCase):
    def test_an_empty_first_page_does_not_make_progress(self):
        src, dst = peer(*line(8)), peer(*line(3))
        for _ in range(3):
            x = Delta(src, dst, ONE, answers=range(9))
            self.assertEqual(x.search.common, {1})
            req = x.request()
            self.assertFalse(req.ids)
            x.deliver(x.sender.serve(req))
            dst.reopen()
        self.assertEqual(dst.heads(), {3})

    def test_one_committed_original_per_connection_is_enough(self):
        src, dst = peer(*line(33)), peer(Op(32, (31,)))
        for _ in range(32):
            x = Delta(src, dst, ONE, answers=range(34))
            before = len(dst.heights)
            while True:
                req = x.request()
                x.deliver(x.sender.serve(req), lose_after=1 if req.ids else None)
                if req.ids:
                    break
            dst.reopen()
            self.assertGreater(len(dst.heights), before)
        self.assertEqual(dst.heads(), {33})
        self.assertTrue(Delta(src, dst, ONE).done)

    def test_large_cut_restart_rollback_and_stale_attempt(self):
        n = 16385
        src, dst = Replica(), Replica()
        for i in range(n):
            src.put(Copy(Op(i, (i - 1,) if i else (), weight=1024)))
        x = Delta(src, dst, PAGE)
        self.assertEqual(len(x.sender.cut.pages), 130)
        for _ in range(90):
            x.deliver(x.sender.serve(x.request()))
        req = x.request()
        reply = x.sender.serve(req)
        x.deliver(reply, lose_after=11)
        kept = 90 * 127 + 11
        self.assertEqual(len(dst.kept), kept)
        dst.reopen(list(dst.kept.values())[:-1])
        with self.assertRaises(Stop):
            x.deliver(reply)
        y = Delta(src, dst, PAGE)
        src.put(Copy(Op(n)))
        self.assertEqual(drain(y), list(range(kept - 1, n)))
        self.assertEqual(drain(Delta(src, dst, PAGE)), [n])

    def test_failed_copy_and_bad_pin(self):
        src = peer(Op(1))
        with self.assertRaises(Stop):
            Delta(src, Replica(repo="other"), ONE)
        x = Delta(src, Replica(), ONE)
        req = x.request()
        with self.assertRaises(Stop):
            x.deliver(Reply(req, (Copy(Op(1), 0),)))
        self.assertFalse(x.done)
        self.assertEqual(drain(x), [1])
