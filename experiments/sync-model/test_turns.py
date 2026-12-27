"""Space and fairness of a receiver shared by otherwise independent links."""

import unittest
from itertools import permutations

import turns
from exchange import Limit, Stop
from live import Delivery
from replica import Copy, Op, Replica
from session import Session
from test_session import events_until_idle
from test_traces import peer


class Capacity(unittest.TestCase):
    def test_an_idle_pair_cannot_exclude_the_third_device(self):
        self.assertGreaterEqual(turns.FOLLOWERS, 4)
        self.assertEqual(turns.FOLLOWERS, 6)
        self.assertEqual(turns.FOLLOWER, 2_686_976)
        self.assertEqual(turns.cost(4, 0), 14 * turns.MIB + 256 * turns.KIB)
        self.assertEqual(turns.cost(4, 2), 18 * turns.MIB + 256 * turns.KIB)
        self.assertEqual(turns.cost(6, 2), 23 * turns.MIB + 384 * turns.KIB)
        self.assertLessEqual(turns.cost(turns.FOLLOWERS, 2), turns.POOL)
        self.assertGreater(turns.cost(turns.FOLLOWERS + 1, 2), turns.POOL)
        self.assertEqual(turns.cost(7, 1), 23 * turns.MIB + 960 * turns.KIB)
        self.assertLessEqual(turns.cost(7, 1), turns.POOL)
        self.assertGreater(turns.cost(8, 1), turns.POOL)

    def test_messages_fit_without_a_larger_idle_codec(self):
        self.assertEqual(turns.PART * 32, turns.PAGE)
        self.assertEqual(turns.MESSAGE, 128 << 10)
        self.assertEqual(turns.CODEC, 1920 << 10)
        self.assertEqual(turns.base64_size(turns.PART), 87_384)
        self.assertEqual(turns.max_payload(), 108_632)
        self.assertLess(turns.max_payload(), turns.MESSAGE)
        self.assertLessEqual(turns.FRAME, turns.PAGE)

    def test_full_queue_rejects_stale_or_duplicate_tickets(self):
        for sizes in ((0, 0), (1, 2)):
            with self.assertRaises(ValueError):
                turns.Places(*sizes)
        pool = turns.Places(3, 1)
        for key in (0, 1, 2):
            pool.join(key, key)
            with self.assertRaises(Stop):
                pool.join(key, 9)
        with self.assertRaises(Stop):
            pool.join(3, 3)
        self.assertTrue(pool.ask(0))
        self.assertFalse(pool.ask(1))
        self.assertFalse(pool.ask(2))
        for key in (0, 1, 3):
            with self.assertRaises(Stop):
                pool.ask(key)
        with self.assertRaises(Stop):
            pool.release(1)
        pool.leave(1)
        pool.join(3, 3)
        self.assertFalse(pool.ask(3))
        pool.leave(0)
        self.assertEqual(pool.active, {2})
        self.assertEqual(list(pool.waiting), [3])
        with self.assertRaises(Stop):
            pool.release(0)
        pool.release(2)
        self.assertEqual(pool.active, {3})

    def test_even_a_continuous_sender_joins_the_tail(self):
        # Six simultaneous arrivals, either grant released first. Keep
        # the other place occupied throughout the next four releases.
        for order in permutations(range(6)):
            for first in order[:2]:
                pool = turns.Places()
                for i, key in enumerate(order):
                    pool.join(key, key)
                    self.assertEqual(pool.ask(key), i < 2)
                current = first
                for expected in order[2:]:
                    pool.release(current)
                    self.assertIn(expected, pool.active)
                    self.assertFalse(pool.ask(current))
                    self.assertEqual(len(pool.active), 2)
                    current = expected


class EngineTurns(unittest.TestCase):
    def test_continuous_writes_and_an_edit_becoming_runnable_mid_visit(self):
        # None is the single sync place. A and B always have work.
        for order in permutations(("A", "B", None)):
            for arrival in range(len(order)):
                visits = list(turns.rotation(order, {arrival: ["edit"]}, 32))
                self.assertEqual([v for v in visits if isinstance(v, int)][:7],
                                 [0, 1, 2, 3, 4, 5, 0])
                self.assertNotIn("edit", visits[:arrival + 1])
                waiting = visits[arrival:]
                for _ in range(3):
                    turn = waiting.index("edit")
                    self.assertLessEqual(turn, 3)
                    self.assertLessEqual(sum(isinstance(v, int) for v in waiting[:turn]), 1)
                    waiting = waiting[turn + 1:]


def link(source, hub):
    return Session(source, hub, Limit(1, turns.PAGE), part=turns.PART,
                   window=turns.PAGE, slice_frames=1)


def reach(s, kind, lane=0):
    for e in events_until_idle(s):
        if e.kind == kind and e.lane == lane:
            return e.value
    raise AssertionError(f"no {kind} for lane {lane}")


class SharedReceiver(unittest.TestCase):
    def test_small_plan_bypasses_two_stalls_at_exact_limit(self):
        hub = Delivery(Replica())
        stalled = [link(Delivery(peer(Op(k, weight=65537))), hub) for k in (1, 2)]
        for s in stalled:
            self.assertEqual(reach(s, "plan")[1:], (1, 65537))
            reach(s, "ready")
        leaf = Delivery(peer(Op(3, weight=65536)))
        s = link(leaf, hub)
        events = [e for e in events_until_idle(s) if e.lane == 0 and e.kind != "credit"]
        plan = next(e for e in events if e.kind == "plan")
        self.assertEqual(plan.value[1:], (1, 65536))
        self.assertEqual(events[events.index(plan) + 1].kind, "page")
        self.assertEqual(hub.peer.kept, leaf.peer.kept)
        self.assertEqual(hub.places.active, {other.ticket for other in stalled})
        # Two pages individually small, but the cut as a whole needs places.
        large = link(Delivery(peer(Op(4, weight=32768), Op(5, weight=32769))), hub)
        self.assertEqual(reach(large, "plan")[1:], (2, 65537))
        reach(large, "queued")
        self.assertNotIn(4, hub.peer.kept)

    def test_authority_winner_replaces_busy_attempt_before_capacity_check(self):
        leaf, hub = Delivery(peer(Op(1, weight=65537))), Delivery(Replica())
        hub.places = turns.Places(1, 1)
        first = link(leaf, hub)
        reach(first, "ready")
        self.assertEqual(hub.places.active, {first.ticket})
        # Authority supplies the winning dial (hub has the smaller key).
        second = link(hub, leaf)
        self.assertFalse(first.lanes or hub.places.active)
        reach(second, "ready", 1)
        first.close()
        for log in (leaf, hub):
            self.assertEqual(set(log.places.live), {second.ticket})
        self.assertEqual(hub.places.active, {second.ticket})
        self.assertTrue(any(e.kind == "recorded" for e in events_until_idle(second)))
        self.assertEqual(hub.peer.heights, leaf.peer.heights)
        second.close()
        self.assertFalse(leaf.places.live or hub.places.live)

    def test_idle_overflow_and_disconnection(self):
        hub = Delivery(Replica())
        self.assertEqual((hub.places.followers, hub.places.places), (6, 2))
        sessions = [link(Delivery(Replica()), hub) for _ in range(6)]
        leaf = Delivery(Replica())
        # No finished comparison yet. No connection is idle.
        with self.assertRaisesRegex(Stop, "busy"):
            link(leaf, hub)
        self.assertFalse(leaf.places.live)
        for s in reversed(sessions):
            self.assertFalse(any(e.kind == "ready" for e in events_until_idle(s)))
        self.assertFalse(hub.places.active or hub.places.waiting)
        # The longest idle resumes work. Its next oldest neighbour
        # has a pending wake, even though nobody polled it yet.
        sessions[5].logs[0].commit(Copy(Op(5)))
        reach(sessions[5], "plan")
        sessions[4].logs[0].commit(Copy(Op(4)))
        replacement = link(leaf, hub)
        self.assertFalse(sessions[3].lanes)
        self.assertTrue(all(s.lanes for s in sessions if s is not sessions[3]))
        self.assertFalse(sessions[3].logs[0].places.live)
        leaf.commit(Copy(Op(1)))
        self.assertIn("recorded", {e.kind for e in events_until_idle(replacement)})
        self.assertEqual(hub.peer.heads(), {1})
        self.assertEqual(len(hub.places.live), 6)

    def test_idle_order_is_independent_of_join_order_and_polling(self):
        hub = Delivery(Replica())
        sessions = [link(Delivery(Replica()), hub) for _ in range(6)]
        for i in (3, 1, 5, 4, 0, 2, 3):
            list(events_until_idle(sessions[i]))
        link(Delivery(Replica()), hub)
        self.assertFalse(sessions[3].lanes)
        self.assertEqual(len(hub.places.live), 6)

    def test_queued_upload_is_not_idle(self):
        hub = Delivery(Replica(), places=turns.Places(2, 1))
        holder, queued = [link(Delivery(peer(Op(i, weight=65537))), hub) for i in (1, 2)]
        reach(holder, "ready")
        list(events_until_idle(queued))
        with self.assertRaisesRegex(Stop, "busy"):
            link(Delivery(Replica()), hub)
        self.assertIn(queued.ticket, hub.places.waiting)

    def test_six_links_with_one_stalled_and_one_waiter_lost(self):
        hub = Delivery(peer(Op(50)))
        leaves = [Delivery(peer(Op(k, weight=65537), Op(k + 1, (k,), weight=65537)))
                  for k in range(0, 12, 2)]
        links = [link(leaf, hub) for leaf in leaves]
        for i, s in enumerate(links):
            self.assertEqual(reach(s, "ready" if i < 2 else "queued"), 0)
        self.assertEqual(len(hub.places.active), 2)
        self.assertEqual(list(hub.places.waiting), [s.ticket for s in links[2:]])

        # All reverse senders have work. No sender needs a second place
        # at its own end, including the last in the waiting line.
        tail = links[-1]
        reverse = []
        for e in events_until_idle(tail):
            if e.lane == 0:
                self.assertEqual(e.kind, "credit")
            reverse.append(e)
        self.assertTrue(any(e.kind == "done" and e.lane == 1 for e in reverse))
        self.assertIn(50, leaves[-1].peer.heights)
        self.assertIsNone(tail.follow[0].cursor)
        self.assertIn(tail.ticket, hub.places.waiting)
        self.assertEqual(hub.peer.heads(), {50})

        # Cancel an assembly and a waiter. The second grant remains
        # stalled. A sender gets just one page before the next takes over.
        reach(links[0], "part")
        links[0].close("abort")
        links[3].close()
        self.assertNotIn(links[3].ticket, hub.places.waiting)
        self.assertIn(links[2].ticket, hub.places.active)
        self.assertEqual(hub.peer.heads(), {50})
        for i in (2, 4, 5):
            s = links[i]
            self.assertEqual(reach(s, "ready"), 0)
            self.assertEqual(reach(s, "recorded"), 0)
            self.assertNotIn(s.ticket, hub.places.active)
            self.assertEqual(reach(s, "queued"), 1)
        links[1].close()
        for _ in range(1024):
            steps = [links[i].step() for i in (2, 4, 5)]
            if all(e is None for e in steps):
                break
        else:
            self.fail("the live links never drained")
        self.assertEqual(hub.peer.heights.keys(), {50, 4, 5, 8, 9, 10, 11})
        for i in (2, 4, 5):
            self.assertEqual(leaves[i].peer.heads(), hub.peer.heads())
            for log, follow in zip(links[i].logs, links[i].follow):
                self.assertEqual(log.tip, follow.cursor)
            links[i].close()
        self.assertFalse(hub.places.live or hub.places.active or hub.places.waiting)
