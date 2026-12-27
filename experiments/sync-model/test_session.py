"""Message cuts, simultaneous arrivals and cancellation at writer boundaries."""

import unittest
from unittest.mock import patch

from exchange import Limit, Stop
from live import Delivery, Reset
from replica import Copy, Op, Replica
from session import Session
from test_traces import peer


def connect(logs, frames=1):
    return Session(*logs, Limit(3, 9), part=2, window=3, slice_frames=frames)


def fork(shared=()):
    base = (*shared, Op(1))
    left = peer(*base, *(Op(i, (i - 1,), weight=3, author="A") for i in (2, 3, 4)))
    right = peer(*base, Op(5, (1,), author="B", weight=3), Op(6, (5,), author="B", weight=3))
    return Delivery(left), Delivery(right)


def wide_fork():
    # One equal digest group and a differing one on each side.
    return fork(Op(i, target="shared") for i in range(100, 357))


def parked_fork():
    logs = fork()
    logs[0].commit(Copy(Op(7, auth=(8,), target="X")))
    return logs


def events_until_idle(session):
    # Quiescent includes waiting for another link to release a place.
    for _ in range(4096):
        step = session.step()
        if step is None:
            return
        yield step
    raise AssertionError("the finite trace did not end")


class Duplex(unittest.TestCase):
    def test_wrong_plan_bytes_cannot_complete(self):
        for declared in (65536, 65538):
            left, right = Delivery(peer(Op(1, weight=65537))), Delivery(Replica())
            s = Session(left, right, Limit(256, 2 << 20), part=65536,
                        window=2 << 20, slice_frames=256)
            trace = []
            with patch("session.offered_bytes",
                       side_effect=lambda cut: declared if cut.pages else 0):
                with self.assertRaisesRegex(Stop, "plan bytes"):
                    trace.extend(events_until_idle(s))
            self.assertFalse(any(e.lane == 0 and e.kind == "done" for e in trace))
            # Understatement must fail before staging. Overstatement
            # is detected at End and cannot undo a committed page.
            self.assertEqual(1 in right.peer.kept, declared == 65538)
            self.assertFalse(right.places.live or right.places.active)

    def test_live_bursts_use_one_plan(self):
        left, right = Delivery(Replica()), Delivery(Replica())
        session = Session(left, right, Limit(256, 2 << 20), part=65536,
                          window=2 << 20, slice_frames=256)
        self.finish(session)
        for count in (1, 10, 100):
            for _ in range(count):
                left.commit(Copy(Op(len(left.peer.heights), weight=300)))
            trace = [e for e in self.finish(session) if e.lane == 0]
            self.assertEqual([e.value[0] for e in trace if e.kind == "plan"], [left.tip])
            self.assertEqual(sum(e.kind == "page" for e in trace), 1)
            self.assertEqual([e.kind for e in trace if e.kind not in ("credit", "transaction")],
                             ["plan", "page", "want", "part", "recorded", "end", "done"])
            self.assertEqual(left.peer.kept, right.peer.kept)

    def finish(self, session):
        events = list(events_until_idle(session))
        for i, log in enumerate(session.logs):
            self.assertEqual(session.follow[i].cursor, log.tip)
            self.assertIsNone(session.follow[i].active)
        return events

    def assert_agreement(self, logs, originals):
        for log in logs:
            self.assertEqual(log.peer.kept, originals)
            self.assertEqual(log.peer.heights.keys(), originals.keys())
        self.assertEqual(logs[0].peer.heads(), logs[1].peer.heads())

    @patch("discovery.token_bytes", bytes)
    def test_every_message_cut_preserves_exactly_the_committed_prefix(self):
        # A late root sorts before the residual and forces a live Want.
        late = Copy(Op(0, target="tree"))
        first = connect(wide_fork())
        trace = []
        for step in events_until_idle(first):
            trace.append(step)
            if step.kind == "cut" and step.lane == 0:
                first.logs[0].commit(late)
        self.assertEqual({e.kind for e in trace}, {
            "hello", "cut", "diff", "dir", "heads", "have", "probe", "boundary",
            "hint", "plan", "page", "want", "part", "transaction", "recorded",
            "end", "done", "credit",
        })
        self.assertEqual((len(trace), sum(e.kind == "transaction" for e in trace)), (128, 6))
        self.assertTrue(any(e.kind == "want" and e.value for e in trace))
        self.assertTrue(any(e.kind == "want" and not e.value for e in trace))
        # Losing a message on an ordered connection delivers just the prefix
        # before it. Include both sides of every local transaction as well.
        for cut in range(len(trace) + 1):
            with self.subTest(cut=cut):
                logs = wide_fork()
                session = connect(logs)
                retained = [dict(log.peer.kept) for log in logs]
                originals = retained[0] | retained[1]
                positions = [None, None]
                plans = [None, None]
                for event in trace[:cut]:
                    step = session.step()
                    self.assertEqual((step.lane, step.kind), (event.lane, event.kind))
                    if step.kind == "cut" and step.lane == 0:
                        logs[0].commit(late)
                        originals[late.op.id] = late
                        retained[0][late.op.id] = late
                    elif step.kind == "plan":
                        plans[step.lane] = step.value[0]
                    elif step.kind == "transaction":
                        for key in step.value:
                            retained[1 - step.lane][key] = originals[key]
                    elif step.kind == "done":
                        self.assertEqual(step.value, plans[step.lane])
                        positions[step.lane] = plans[step.lane]
                    if session.follow:
                        self.assertEqual([x.cursor for x in session.follow], positions)
                session.close()
                for i, log in enumerate(logs):
                    self.assertEqual(log.peer.kept, retained[i])
                fresh = connect(logs)
                self.assertFalse(fresh.follow)
                replay = self.finish(fresh)
                self.assertEqual([e.lane for e in replay if e.kind == "cut"], [0, 1])
                for i in range(2):
                    bodies = [k for e in replay if e.lane == i and e.kind == "transaction"
                              for k in e.value]
                    self.assertCountEqual(bodies, originals.keys() - retained[1 - i].keys())
                self.assert_agreement(logs, originals)

    @patch("discovery.token_bytes", bytes)
    def test_append_at_every_boundary_including_idle_and_both_handovers(self):
        trace = self.finish(connect(parked_fork()))
        self.assertEqual(len(trace), 109)
        for cut in range(len(trace) + 1):
            with self.subTest(cut=cut):
                logs = parked_fork()
                session = connect(logs)
                events = [session.step() for _ in range(cut)]
                if cut == len(trace):
                    self.assertIsNone(session.step())
                logs[0].commit(Copy(Op(8, target="repo")))
                self.assertEqual(logs[0].rows[logs[0].tip.number][1], (8, 7))
                logs[1].commit(Copy(Op(0, target="tree")))
                expected = logs[0].peer.kept | logs[1].peer.kept
                events += self.finish(session)
                self.assertEqual([e.lane for e in events if e.kind == "cut"], [0, 1])
                self.assertEqual([e.lane for e in events if e.kind == "dir"], [0, 1])
                # Exact echoes must terminate without creating more admissions.
                bodies = [k for e in events if e.kind == "transaction" for k in e.value]
                self.assertCountEqual(bodies, [2, 3, 4, 5, 6, 8, 7, 0])
                self.assertLess(bodies.index(8), bodies.index(7))
                self.assert_agreement(logs, expected)

    def test_stop_and_abort_between_transactions_of_one_page(self):
        for how in ("stop", "abort", "loss"):
            logs = Delivery(peer(Op(1), Op(2, (1,)), Op(3, (2,)))), Delivery(Replica())
            session = connect(logs, frames=2)
            event = next(e for e in events_until_idle(session) if e.kind == "transaction")
            self.assertEqual(event.value, (1, 2))
            link = session.follow[0]
            self.assertFalse(link.active.done)
            self.assertIsNone(link.cursor)
            session.close(how)
            with self.assertRaisesRegex(Stop, "retired"):
                session.step()
            self.assertEqual(logs[1].tip.number, 1)
            self.assertEqual(logs[1].rows[1][1], (1, 2))
            self.assertEqual(logs[1].peer.kept.keys(), {1, 2})
            events = self.finish(connect(logs))
            self.assertEqual([e.value for e in events if e.kind == "transaction"], [(3,)])
            self.assert_agreement(logs, logs[0].peer.kept)

    def test_one_reset_discards_both_lanes_even_with_credit_outstanding(self):
        for reason in ("support", "evicted"):
            logs = fork()
            session = connect(logs)
            parts = set()
            for event in events_until_idle(session):
                if event.kind == "part":
                    parts.add(event.lane)
                if len(parts) == 2:
                    break
            self.assertEqual(parts, {0, 1})
            self.assertEqual([log.tip.number for log in logs], [0, 0])
            if reason == "support":
                logs[1].peer.upgrade((1, 2))
            else:
                logs[0].commit(Copy(Op(8)), abbreviated=True)
            expected = logs[0].peer.kept | logs[1].peer.kept
            with self.assertRaisesRegex(Reset, reason):
                self.finish(session)
            with self.assertRaisesRegex(Stop, "retired"):
                session.step()
            self.finish(connect(logs))
            self.assert_agreement(logs, expected)
