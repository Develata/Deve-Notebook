"""Handover, reset and credit traces. The messages here are symbolic."""

import unittest
from copy import deepcopy

from exchange import Limit, Stop
from live import Delivery, Follow, Reset, Window
from replica import Copy, Op, Replica
from test_traces import drain, peer

PAGE = Limit(1, 2)


def connect(log, sink):
    follow = Follow(log, sink, PAGE)
    drain(follow.active)
    follow.finish(follow.active)
    return follow


class Stream(unittest.TestCase):
    def test_pack_whole_rows_at_both_limits_and_keep_the_last_prefix(self):
        log = Delivery(Replica((1, 2)))
        link = Follow(log, Replica(), Limit(3, 6))
        link.finish(link.active)
        for k, weight in enumerate((2, 4, 1)):
            log.commit(Copy(Op(k, weight=weight)))
        log.commit(Copy(Op(3, rules=2)))
        log.commit(Copy(Op(4)), Copy(Op(5)))
        log.commit(Copy(Op(6)), Copy(Op(7)))
        log.commit(Copy(Op(8)), Copy(Op(9)))
        log.commit(Copy(Op(10, weight=4)), Copy(Op(11, weight=4)))
        for end, keys in ((2, [0, 1]), (5, [2, 4, 5]), (6, [6, 7]),
                          (7, [8, 9]), (8, [10, 11])):
            x = link.next_commit()
            self.assertEqual(link.target, log.rows[end][0])
            self.assertEqual(drain(x), keys)
            link.finish(x)
            self.assertEqual(link.cursor, log.rows[end][0])
        self.assertIsNone(link.next_commit())

    def test_handover_wakeups_and_invisible_admissions(self):
        log = Delivery(Replica((1, 2)))
        root = Copy(Op(8, target="repo"))
        log.commit(root)
        cut = log.tip
        sink = Replica()
        link = Follow(log, sink, PAGE)
        sleeper = Copy(Op(1, auth=(4,), target="Y"))
        log.commit(root, sleeper, Copy(Op(6), 0))
        self.assertEqual(log.tip, cut)
        log.commit(Copy(Op(4, auth=(8,), target="X")), Copy(Op(7, rules=2)))
        self.assertEqual(drain(link.active), [8])
        link.finish(link.active)
        self.assertEqual(link.cursor, cut)
        self.assertEqual(log.rows[2][1], (4, 1, 7))
        active = link.next_commit()
        self.assertEqual(active.offered, (4, 1))
        self.assertEqual(drain(active), [4, 1])
        link.finish(active)
        log.commit(Copy(Op(2, rules=2, target="repo")))
        zero = link.next_commit()
        self.assertEqual(zero.candidates, ())
        self.assertNotEqual(link.cursor, log.tip)
        link.finish(zero)
        self.assertEqual(link.cursor, log.tip)
        self.assertIsNone(link.next_commit())
        sink.upgrade((1, 2))
        with self.assertRaisesRegex(Reset, "support"):
            link.next_commit()
        connect(log, sink)
        self.assertEqual(sink.heights, log.peer.heights)

    def test_last_evicted_prefix_is_usable_but_no_gap_can_be_crossed(self):
        log = Delivery(Replica())
        lagging = connect(log, Replica())
        log.commit(Copy(Op(1)))
        current = connect(log, Replica())
        log.commit(Copy(Op(2, (1,))))
        log.evict(1)
        self.assertEqual(drain(current.next_commit()), [2])
        current.finish(current.active)
        with self.assertRaisesRegex(Reset, "evicted"):
            lagging.next_commit()
        log.commit(Copy(Op(3)), abbreviated=True)
        with self.assertRaisesRegex(Reset, "evicted"):
            current.next_commit()
        recovered = connect(log, current.sink)
        log.commit(Copy(Op(4)))
        self.assertEqual(drain(recovered.next_commit()), [4])
        self.assertEqual(recovered.sink.heights, log.peer.heights)

    def test_eviction_during_initial_cut_and_rebuild_at_idle(self):
        log = Delivery(peer(Op(1)))
        link = Follow(log, Replica(), PAGE)
        log.commit(Copy(Op(2)), abbreviated=True)
        self.assertEqual(drain(link.active), [1])
        link.finish(link.active)
        with self.assertRaisesRegex(Reset, "evicted"):
            link.next_commit()
        link = connect(log, link.sink)
        log.rebuild()
        with self.assertRaisesRegex(Reset, "generation"):
            link.next_commit()
        self.assertEqual(connect(log, link.sink).cursor.number, 0)
        self.assertEqual(link.sink.heights.keys(), {1, 2})

    def test_restore_with_reused_number_and_reordered_or_missing_row(self):
        log = Delivery(Replica())
        backup = deepcopy(log)
        link = connect(log, Replica())
        log.commit(Copy(Op(3)), Copy(Op(2)))
        with self.assertRaisesRegex(Reset, "ahead"):
            backup.after(log.tip)
        backup.commit(Copy(Op(2)), Copy(Op(3)))
        with self.assertRaisesRegex(Reset, "prefix"):
            backup.after(log.tip)
        log.rows[1] = log.tip, (2, 3)
        with self.assertRaisesRegex(Reset, "inconsistent"):
            link.next_commit()
        del log.rows[1]
        with self.assertRaisesRegex(Reset, "gap"):
            link.next_commit()
        with self.assertRaisesRegex(Reset, "gap at cursor"):
            log.after(log.tip)

    def test_connection_loss_restarts_from_recovered_records(self):
        log = Delivery(Replica())
        sink = Replica()
        link = connect(log, sink)
        log.commit(Copy(Op(1)), Copy(Op(2, (1,))))
        commit = link.next_commit()
        first = commit.request()
        commit.deliver(commit.sender.serve(first))
        sink.reopen([])
        with self.assertRaises(Reset):
            link.finish(commit)
        link = connect(log, sink)
        self.assertEqual(sink.heights.keys(), {1, 2})
        log.peer.reopen()  # Ordinary open keeps delivery, loses connection.
        with self.assertRaises(Reset):
            link.next_commit()
        link = connect(log, sink)
        sink.put(Copy(Op(3)))
        log.commit(Copy(Op(3)))  # Heard first on the opposite direction.
        self.assertEqual(drain(link.next_commit()), [])
        link.finish(link.active)
        self.assertEqual(link.cursor, log.tip)

    def test_credit_returns_while_one_commit_still_exceeds_window(self):
        log = Delivery(Replica())
        link = connect(log, Replica())
        cut = link.cursor
        log.commit(*(Copy(Op(i)) for i in range(3)))
        transfer = link.next_commit()
        credit = Window(8)
        credit.send(b"env0")
        credit.send(b"env1")
        with self.assertRaisesRegex(Stop, "wait"):
            credit.send(b"env2")
        for count in (1, 1, 0):
            credit.consume(count)
            self.assertEqual(credit.used, 4)
        with self.assertRaises(Stop):
            credit.consume(3)
        with self.assertRaises(Stop):
            credit.send(b"9-or-more")
        credit.send(b"env2")
        credit.consume(3)
        self.assertEqual(credit.used, 0)
        first = transfer.request()
        transfer.deliver(transfer.sender.serve(first))
        with self.assertRaises(Stop):
            link.finish(transfer)
        with self.assertRaises(Stop):
            link.next_commit()
        self.assertEqual(link.cursor, cut)
        self.assertEqual(drain(transfer), [1, 2])
        link.finish(transfer)
        self.assertEqual(link.cursor, log.tip)
        with self.assertRaises(Stop):
            link.finish(transfer)
