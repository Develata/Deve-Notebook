"""Exercise arrivals independently of the sender's topological sort."""

import unittest
from itertools import permutations
from unittest.mock import patch

from delta import Transfer
from exchange import Limit, Stop
from live import Delivery, Reset
from pending import Pending
from replica import Copy, Op, Outcome, Replica
from session import Session
from test_finite import graphs, settled
from test_session import events_until_idle
from test_traces import peer


class Pressure(unittest.TestCase):
    def test_full_by_count_or_bytes_still_takes_the_parent(self):
        limits = Pending()
        for count, weight in ((1024, 256), (32, 1 << 20)):
            with self.subTest(count=count):
                log = Delivery(peer(*(Op(k, (0,), weight=weight) for k in range(1, count + 1))))
                self.assertEqual(len(log.peer.pending), count)
                parent = Copy(Op(0, weight=(1 << 20) + 68))
                self.assertEqual(limits.prefix(log.peer, [parent]), 1)
                self.assertEqual(log.commit(parent), (Outcome.ADMITTED,))
                self.assertFalse(log.peer.pending)
                self.assertEqual(len(log.rows[1][1]), count + 1)

    def test_ready_ancestor_even_when_nobody_names_it(self):
        pending = Pending(1, 1)
        log = Delivery(peer(Op(1, auth=(2,))))
        self.assertEqual(log.peer.missing(), {2})
        root = Copy(Op(3, weight=4))
        parent = Copy(Op(2, (3,), weight=3))
        self.assertEqual(pending.prefix(log.peer, [root, parent]), 1)
        log.commit(root)
        self.assertEqual(log.peer.pending, {1})
        self.assertEqual(pending.prefix(log.peer, [parent]), 1)
        log.commit(parent)
        self.assertEqual(log.rows[2][1], (2, 1))
        self.assertFalse(log.peer.pending)

    def test_the_reserve_cannot_be_spent_on_an_extra_pending_row(self):
        for bad in ((-1, 1), (1, -1)):
            with self.assertRaises(ValueError):
                Pending(*bad)
        q = Pending(2, 4)
        log = Delivery(peer(Op(1, auth=(9,), weight=2)))
        with self.assertRaises(ValueError):
            list(q.receive(log, [], 0))
        small = Copy(Op(2, (9,), weight=2))
        big = Copy(Op(3, (9,), weight=3))
        self.assertEqual(q.prefix(log.peer, [small]), 1)
        self.assertEqual(q.prefix(log.peer, [big]), 0)
        self.assertEqual(Pending(4, 6).prefix(log.peer, [small, big]), 1)
        self.assertEqual(Pending(2, 6).prefix(log.peer, [small, small]), 1)
        self.assertEqual(Pending(1, 20).prefix(log.peer, [small]), 0)
        root = Copy(Op(9))
        self.assertEqual(q.prefix(log.peer, [small, big, root]), 1)
        steps = list(q.receive(log, [small, big, root, big], 4))
        self.assertEqual(steps, [
            ("transaction", (2,)), ("withheld", 3),
            ("transaction", (9,)), ("transaction", (3,)),
        ])
        self.assertFalse(log.peer.pending)
        self.assertEqual(log.rows[1][1][0], 9)
        self.assertEqual(set(log.rows[1][1][1:]), {1, 2})
        self.assertEqual(log.rows[2][1], (3,))
        self.assertEqual(log.peer.kept[3], big)

    def test_a_permanent_rejection_cannot_consume_the_repair_turn(self):
        old, regression = Op(1, rules=2), Op(2, auth=(1,))
        sink = peer(old, regression, versions=(1, 2))
        self.assertEqual(sink.state[2], Outcome.REJECTED)
        # The reopened record still consumes its place.
        sink.reopen()
        log = Delivery(sink, pending=Pending(1, 1))
        q = log.pending
        invalid = Copy(Op(3, auth=(2,)))
        parked = Copy(Op(4, (7,)))
        good = Copy(Op(5))
        duplicate = Copy(regression, 99)
        before = dict(sink.kept)
        self.assertEqual(q.prefix(sink, [invalid]), 0)
        self.assertEqual(q.prefix(sink, [parked]), 0)
        self.assertEqual(q.prefix(sink, [good]), 1)
        self.assertEqual(q.prefix(sink, [duplicate]), 1)
        self.assertEqual(sink.kept, before)
        self.assertEqual(list(q.receive(log, [invalid, parked, good, duplicate], 2)), [
            ("withheld", 3), ("withheld", 4),
            ("transaction", (5,)), ("transaction", (2,)),
        ])
        self.assertEqual(sink.pending, {2})
        self.assertEqual(sink.kept, before | {5: good})
        self.assertEqual(log.tip.number, 1)
        for refused in (Copy(regression, 0), Copy(Op(6, rules=3))):
            with self.assertRaisesRegex(Stop, "copy refused"):
                list(q.receive(log, [refused], 1))
        self.assertEqual(sink.kept, before | {5: good})

    def test_full_suffix_with_earlier_room_respects_the_slice_boundary(self):
        log = Delivery(Replica(), pending=Pending(2, 5))
        frames = [Copy(Op(k, (7,), weight=2)) for k in range(1, 4)] + [Copy(Op(7))]
        self.assertEqual(list(log.pending.receive(log, frames, 1)), [
            ("transaction", (1,)), ("transaction", (2,)),
            ("withheld", 3), ("transaction", (7,)),
        ])
        self.assertEqual(log.peer.heights.keys(), {1, 2, 7})


class Orders(unittest.TestCase):
    def test_all_four_vertex_graphs_in_every_arrival_order(self):
        # Each reoffer is a fresh pass over absences. Give even the
        # retry the same potentially adverse order, without sorting.
        totals = [0] * 4
        for graph in graphs(4):
            frames = [Copy(Op(k, p, a, weight=k)) for k, p, a in graph]
            for order in permutations(frames):
                for cap in (Pending(0, 0), Pending(1, 16), Pending(4, 3)):
                    sink = Replica()
                    log = Delivery(sink, pending=cap)
                    for attempt in range(4):
                        before = len(sink.heights)
                        missing = [f for f in order if f.op.id not in sink.kept]
                        previous = dict(sink.kept)
                        for _ in cap.receive(log, missing, 2):
                            self.assertLessEqual(len(sink.pending), cap.records)
                            self.assertLessEqual(
                                sum(sink.kept[k].op.weight for k in sink.pending), cap.octets)
                            self.assertTrue(previous.items() <= sink.kept.items())
                            admitted, heads = settled(graph, sink.kept)
                            self.assertEqual(sink.heights.keys(), admitted)
                            self.assertEqual(sink.heads(), heads)
                        self.assertGreater(len(sink.heights), before)
                        if len(sink.heights) == 4:
                            totals[attempt] += 1
                            break
                    else:
                        self.fail((graph, order, cap))
        self.assertEqual(sum(totals), 3 * 729 * 24)
        self.assertEqual(totals, [23_728, 23_672, 4_872, 216])


def interrupted_pair():
    # The receiver cannot use rules 2 yet. A prior op 5 fills its quota.
    # Op 2 has a missing auth dependency and sorts before the usable
    # repair 4. A long reverse plan must get its turn even on deferral.
    left = peer(Op(1, rules=2, target="repo"), Op(2, auth=(1,), rules=3),
                Op(3), Op(4, (3,)), Op(5, auth=(4,)), versions=(1, 2, 3))
    right = peer(Op(5, auth=(4,)), *(Op(k, weight=4) for k in range(10, 32)),
                 versions=(1, 3))
    return Delivery(left), Delivery(right, pending=Pending(1, 1))


def start(logs):
    return Session(*logs, Limit(4, 12), part=2, window=3, slice_frames=4)


@patch("discovery.token_bytes", bytes)
class MixedPlan(unittest.TestCase):
    def test_skip_the_unusable_slot_without_confirmation_and_finish_reverse(self):
        logs = interrupted_pair()
        left, right = logs
        session = start(logs)
        events = []
        with self.assertRaisesRegex(Reset, "deferred"):
            for e in events_until_idle(session):
                events.append(e)
                self.assertLessEqual(len(right.peer.pending), 1)
                if e.kind == "incomplete":
                    self.assertIsNone(session.follow[0].cursor)
                    self.assertFalse(session.follow[0].active.done)
                    self.assertNotIn(2, right.peer.kept)
                    self.assertFalse(right.peer.pending)
                    self.assertEqual(right.rows[2][1], (4, 5))
                    self.assertIsNone(session.follow[1].cursor)
        kinds = [(e.lane, e.kind) for e in events]
        self.assertNotIn((0, "done"), kinds)
        self.assertIn((0, "deferred"), kinds)
        self.assertIn((0, "recorded"), kinds)
        self.assertLess(kinds.index((0, "deferred")), kinds.index((0, "recorded")))
        self.assertEqual([e.value for e in events if e.kind == "deferred"],
                         [(0, (False, True, False))])
        self.assertLess(kinds.index((0, "withheld")), kinds.index((0, "deferred")))
        self.assertIn((0, "incomplete"), kinds)
        self.assertIn((1, "done"), kinds)
        self.assertLess(kinds.index((0, "incomplete")), kinds.index((1, "done")))
        self.assertEqual([e.value for e in events if e.kind == "withheld"], [2])
        self.assertFalse(any(log.places.live or log.places.active for log in logs))
        self.assertEqual([e.lane for e in events if e.kind == "plan"], [0, 1])
        self.assertTrue(right.peer.kept.keys() <= left.peer.kept.keys())

        # A fresh comparison can now store the deferred body. It is
        # recorded but stays parked until a further comparison on upgrade.
        fresh = start(logs)
        trace = list(events_until_idle(fresh))
        self.assertEqual([e.value for e in trace if e.kind == "transaction"], [(2,)])
        self.assertEqual(right.peer.pending, {2})
        self.assertEqual(right.peer.missing(), {1})
        self.assertEqual(fresh.follow[0].cursor, left.tip)
        fresh.close()
        right.peer.upgrade((1, 2, 3))
        trace = list(events_until_idle(start(logs)))
        self.assertEqual([e.value for e in trace if e.kind == "transaction"], [(1,)])
        self.assertFalse(right.peer.pending)
        self.assertEqual(left.peer.heights, right.peer.heights)
        self.assertEqual(left.peer.kept, right.peer.kept)

    def test_live_row_keeps_the_old_cursor_until_a_new_comparison(self):
        left = Delivery(peer(Op(1, rules=2), versions=(1, 2, 3)))
        right = Delivery(Replica((1, 3)), pending=Pending(0, 0))
        session = start((left, right))
        list(events_until_idle(session))
        link = session.follow[0]
        previous = link.cursor
        self.assertEqual(previous, left.tip)
        left.commit(Copy(Op(2, auth=(1,), rules=3)), Copy(Op(3)))
        trace = []
        with self.assertRaisesRegex(Reset, "deferred"):
            for e in events_until_idle(session):
                trace.append(e)
                if e.kind == "withheld":
                    left.commit(Copy(Op(4)))
        self.assertEqual([e.value for e in trace if e.kind == "deferred"],
                         [(0, (True, False))])
        self.assertFalse(any(e.lane == 0 and e.kind in ("recorded", "done") for e in trace))
        self.assertEqual(link.cursor, previous)
        self.assertEqual(right.peer.heights.keys(), {3})
        self.assertEqual(left.tip.number, 2)
        right.peer.upgrade((1, 2, 3))
        fresh = start((left, right))
        trace = list(events_until_idle(fresh))
        self.assertTrue(any(e.kind == "cut" for e in trace))
        self.assertEqual(right.peer.heights.keys(), {1, 2, 3, 4})
        self.assertEqual(fresh.follow[0].cursor, left.tip)

    def test_both_directions_defer_and_recover_after_every_prefix(self):
        def pair():
            logs = []
            for i, rules in ((1, 2), (3, 3)):
                root = Op(i, rules=rules)
                child = Op(i + 1, auth=(i,), rules=4)
                logs.append(Delivery(peer(root, child, versions=(1, rules, 4)),
                                     pending=Pending(0, 0)))
            return logs

        events = []
        with self.assertRaisesRegex(Reset, "deferred"):
            events.extend(events_until_idle(start(pair())))
        for kind in ("withheld", "deferred", "incomplete"):
            self.assertEqual([e.lane for e in events if e.kind == kind], [0, 1])
        self.assertFalse(any(e.kind in ("recorded", "done", "transaction") for e in events))
        for cut in range(len(events) + 1):
            logs = pair()
            original = [dict(log.peer.kept) for log in logs]
            s = start(logs)
            for event in events[:cut]:
                step = s.step()
                self.assertEqual((step.kind, step.lane), (event.kind, event.lane))
                self.assertTrue(all(f.cursor is None for f in s.follow))
            s.close()
            for log, kept in zip(logs, original, strict=True):
                self.assertFalse(log.places.live or log.places.active or log.places.waiting)
                self.assertEqual(log.peer.kept, kept)
                self.assertEqual(log.tip.number, 0)
                log.peer.reopen()
                log.peer.upgrade((1, 2, 3, 4))
            fresh = start(logs)
            list(events_until_idle(fresh))
            for log in logs:
                self.assertEqual(log.peer.kept, original[0] | original[1])
                self.assertEqual(log.peer.heights.keys(), {1, 2, 3, 4})
            fresh.close()

    def test_only_selected_slots_can_be_deferred_and_no_hole_can_finish(self):
        source = peer(Op(1), Op(2), Op(3))
        sink = peer(Op(2))
        x = Transfer(source, sink, Limit(2, 4), [1, 2, 3], set())
        q = x.request()
        self.assertEqual(q.ids, (1,))
        for mask in ((2,), (3,)):
            with self.assertRaisesRegex(Stop, "invalid deferral"):
                x.advance(q, mask)
        x.advance(q, (1,))
        self.assertFalse(x.done)
        self.assertFalse(x.scanned)
        q = x.request()
        with self.assertRaisesRegex(Stop, "no durable record"):
            x.record_page(q)
        q = x.request()
        sink.put(Copy(Op(3)))
        x.record_page(q)
        self.assertTrue(x.scanned)
        self.assertFalse(x.done)
        with self.assertRaisesRegex(Stop, "no new page"):
            x.request()
