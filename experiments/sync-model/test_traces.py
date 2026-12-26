"""Trace obligations for the draft. No transport, disk, or real signatures."""

import unittest
from dataclasses import replace
from unittest.mock import patch

from exchange import Exchange, Limit, Reply, Sender, Stop, covered
from replica import Copy, Op, Outcome, Replica


def peer(*ops, versions=(1,), signature=1):
    result = Replica(versions)
    for op in ops:
        if result.put(Copy(op, signature)) == Outcome.REFUSED:
            raise ValueError("wrong fixture")
    return result


def offer(source, sink, limit=Limit(2, 4), hits=()):
    return Exchange(source, sink, limit, hits.__contains__)


def drain(session):
    sent = []
    while not session.done:
        ask = session.request()
        answer = session.sender.serve(ask)
        sent.extend(f.op.id for f in answer.frames)
        session.deliver(answer)
    return sent


class Discovery(unittest.TestCase):
    def test_r11_upgrade_under_a_newer_only_head(self):
        g1 = Op(10, target="repo")
        c0 = Op(9, auth=(10,), target="tree")
        t0 = Op(8, auth=(9,))
        n5 = Op(7, parents=(8,), rules=2)
        h3 = Op(6, parents=(7,), rules=3)
        source = peer(h3, t0, n5, c0, g1, versions=(1, 2, 3))
        self.assertEqual(source.heads(), {6})
        sink = Replica()
        self.assertEqual(drain(offer(source, sink)), [10, 9, 8])
        self.assertNotIn(6, sink.kept)
        self.assertNotIn(7, sink.kept)
        sink.upgrade((1, 2))
        # Even with every ID reported present, the exact pass finds n5.
        self.assertEqual(drain(offer(source, sink, hits=range(20))), [7])
        self.assertEqual(sink.heads(), {7})
        self.assertNotIn(6, sink.kept)
        sink.upgrade((1, 2, 3))
        self.assertEqual(drain(offer(source, sink, hits=range(20))), [6])
        self.assertEqual(sink.heads(), {6})

    def test_all_peers_and_a_parked_version_regression(self):
        g1, n2, n5 = Op(1), Op(2, auth=(1,), rules=2), Op(5, rules=2)
        n3 = Op(3, auth=(2,))
        sink = peer(n3)
        self.assertEqual(sink.put(Copy(n2)), Outcome.REFUSED)
        self.assertEqual(sink.missing(), {2})
        sink.reopen()
        sink.upgrade((1, 2))
        wrong = offer(peer(g1), sink)
        self.assertEqual(wrong.gaps, {2: False})
        drain(wrong)
        self.assertNotIn(5, sink.kept)
        other = offer(peer(n5, n2, g1, versions=(1, 2)), sink)
        self.assertEqual(other.gaps, {2: True})
        drain(other)
        self.assertEqual(sink.state[3], Outcome.REJECTED)
        self.assertEqual(sink.heads(), {2, 5})
        self.assertEqual(sink.missing(), set())

    def test_not_all_supported_bodies_are_ready(self):
        old = Op(1, rules=2)
        recent = Op(2, auth=(1,), rules=3)
        sink = Replica((1, 3))
        source = peer(old, recent, versions=(1, 2, 3))
        self.assertEqual(drain(offer(source, sink)), [2])
        self.assertEqual(sink.state[2], Outcome.PARKED)
        sink.upgrade((1, 2, 3))
        # The only head is already stored, but not admitted.
        self.assertEqual(drain(offer(source, sink, hits={2})), [1])
        self.assertEqual(sink.heads(), {2})

    def test_a_recorded_rejection_outranks_a_missing_dependency(self):
        version_two = Op(1, rules=2)
        older = Op(2, auth=(1,))
        child = Op(3, parents=(2,), auth=(4,))
        sink = peer(child, older, versions=(1, 2))
        self.assertEqual(sink.missing(), {1, 4})
        self.assertEqual(drain(offer(peer(version_two, versions=(1, 2)), sink)), [1])
        self.assertEqual(sink.state[2], Outcome.REJECTED)
        self.assertEqual(sink.state[3], Outcome.REJECTED)
        self.assertEqual(sink.missing(), set())

    def test_governance_and_new_siblings_are_not_hidden(self):
        root = Op(1, target="repo")
        grant = Op(2, auth=(1,), target="repo")
        a = Op(3, auth=(2,))
        b = Op(4, auth=(2,))
        revoke = Op(5, auth=(2,), target="repo")
        source = peer(root, grant, a, b, revoke)
        sink = peer(root, grant, a)
        self.assertEqual(source.heads(), {3, 4, 5})
        self.assertEqual(drain(offer(source, sink, hits=range(6))), [4, 5])
        self.assertEqual(sink.heads(), {3, 4, 5})
        self.assertEqual(drain(offer(source, sink)), [])

    def test_complete_head_sequence_including_an_empty_set(self):
        sink = peer(Op(1), Op(3))
        self.assertTrue(covered(0, [], sink))
        self.assertTrue(covered(2, [(1,), (3,)], sink))
        self.assertFalse(covered(3, [(1, 2), (3,)], sink))
        for parts in [[(1,)], [(1, 1)], [(3,), (1,)], [(1, 3), ()]]:
            with self.assertRaises(Stop):
                covered(2, parts, sink)

    def test_a_parked_record_never_becomes_a_head_by_reopening(self):
        source = peer(Op(2, parents=(8,)))
        source.reopen()
        self.assertEqual(source.heads(), set())
        self.assertEqual(drain(offer(source, Replica())), [])
        sink = peer(Op(3), Op(7))
        session = offer(sink, source)
        self.assertEqual(session.gaps, {8: False})
        drain(session)
        self.assertEqual(source.missing(), {8})


class Movement(unittest.TestCase):
    def test_unsupported_only_sweep_has_an_explicit_zero_end(self):
        source = peer(Op(1, rules=2), versions=(1, 2))
        x = offer(source, Replica())
        notice = x.sender.advertise()
        self.assertEqual((notice.head_count, notice.page_count), (1, 0))
        self.assertTrue(x.done)
        self.assertEqual(x.sink.kept, {})

    def test_every_lost_reply_prefix_including_all(self):
        source = peer(Op(1), Op(2, auth=(1,)), Op(3, parents=(2,)))
        for cut in range(4):
            sink = Replica()
            session = offer(source, sink, Limit(3, 3))
            first = session.request()
            data = session.sender.serve(first)
            self.assertTrue(first.direct)
            session.deliver(data, lose_after=cut)
            self.assertFalse(session.done)
            retry = session.request()
            self.assertFalse(retry.direct)
            self.assertEqual(retry.ids, (1, 2, 3)[cut:])
            with self.assertRaises(Stop):
                session.deliver(data)
            session.deliver(session.sender.serve(retry))
            self.assertTrue(session.done)
            self.assertEqual(sink.heads(), {3})

    def test_interrupted_source_beyond_both_old_limits(self):
        # Symbolic byte lengths. This is not a measured 16 MiB transfer.
        n = 16_385
        source = Replica()
        for k in range(n):
            source.put(Copy(Op(k, (k - 1,) if k else (), weight=1024)))
        sink = Replica()
        cap = Limit(173, 127 * 1024)
        session = offer(source, sink, cap)
        self.assertEqual(len(session.sender.cut.pages), 130)
        for i in range(90):
            request = session.request()
            self.assertEqual(request.number, i)
            session.deliver(session.sender.serve(request))
        request = session.request()
        session.deliver(session.sender.serve(request), lose_after=11)
        done = 90 * 127 + 11
        self.assertEqual(len(sink.kept), done)
        self.assertEqual(drain(session), list(range(done, n)))
        self.assertEqual(sink.heads(), {n - 1})

        # Swap the binding limit without changing the cut or the byte charges.
        bounded = offer(source, Replica(), Limit(101, 127 * 1024))
        pages = bounded.sender.cut.pages
        self.assertEqual(list(map(len, pages)), [101] * 162 + [23])
        self.assertEqual(drain(bounded), list(range(n)))

    def test_incomplete_commit_retires_the_attempt(self):
        x = offer(peer(Op(1)), Replica())
        request = x.request()
        reply = x.sender.serve(request)
        # Fault outside the honest model. Simulate a successful put with
        # no backing record. The defensive check must allow exact retry.
        with patch.object(x.sink, "put", return_value=Outcome.ADMITTED):
            with self.assertRaisesRegex(Stop, "no durable record"):
                x.deliver(reply)
        self.assertFalse(x.done)
        retry = x.request()
        self.assertFalse(retry.direct)
        self.assertEqual(retry.ids, (1,))
        with self.assertRaises(Stop):
            x.deliver(reply)
        x.deliver(x.sender.serve(retry))
        self.assertTrue(x.done)

    def test_an_empty_answer_is_not_progress_across_arbitrary_restarts(self):
        source = peer(Op(1), Op(2, auth=(1,)))
        sink = Replica()
        for _ in range(3):
            x = Exchange(source, sink, Limit(1, 1))
            ask = x.request()
            x.deliver(x.sender.serve(ask))
            self.assertFalse(x.done)
            sink.reopen()
        self.assertEqual(sink.heads(), {1})
        self.assertEqual(drain(Exchange(source, sink, Limit(1, 1))), [2])

    def test_restart_rechecks_actual_records_even_after_rollback(self):
        source = peer(Op(1), Op(2, auth=(1,)), Op(3, parents=(2,)))
        sink = Replica()
        session = offer(source, sink, Limit(1, 1))
        for _ in range(2):
            request = session.request()
            session.deliver(session.sender.serve(request))
        last = session.request()
        data = session.sender.serve(last)
        sink.reopen([Copy(Op(1))])
        with self.assertRaises(Stop):
            session.deliver(data)
        self.assertEqual(drain(Exchange(source, sink, Limit(1, 1))), [2, 3])
        self.assertEqual(sink.heads(), {3})

    def test_a_promised_dependency_checks_the_advertised_end(self):
        sender = peer(Op(1))
        sink = peer(Op(2, auth=(1,)))
        issue = Sender.advertise

        def omit_pages(source):
            return replace(issue(source), page_count=0)

        with patch.object(Sender, "advertise", omit_pages):
            x = offer(sender, sink)
            self.assertEqual(x.gaps, {1: True})
            with self.assertRaisesRegex(Stop, "promised"):
                drain(x)
        self.assertEqual(sink.missing(), {1})
        self.assertEqual(drain(offer(sender, sink)), [1])

    def test_an_in_flight_append_does_not_change_the_cut(self):
        source, sink = peer(Op(4), Op(5)), Replica()
        x = offer(source, sink, Limit(1, 1))
        request = x.request()
        source.put(Copy(Op(2)))
        x.deliver(x.sender.serve(request))
        self.assertEqual(drain(x), [5])
        self.assertEqual(sink.heads(), {4, 5})
        self.assertEqual(drain(offer(source, sink, hits={4, 5})), [2])

    def test_paginate_by_both_bounds_or_stop(self):
        source = peer(Op(2, weight=4), Op(1), Op(3, weight=2), Op(4), Op(5))
        x = offer(source, Replica(), Limit(2, 4))
        self.assertEqual(x.sender.cut.pages, ((1,), (2,), (3, 4), (5,)))
        with self.assertRaises(Stop):
            offer(source, Replica(), Limit(2, 3))

    def test_proofs_and_page_mismatches_do_not_advance_a_sweep(self):
        a, b = Op(1), Op(2, auth=(1,))
        source, sink = peer(a, b), Replica()
        x = offer(source, sink)
        for bad in [(Copy(a),), (Copy(b), Copy(a)), (Copy(a), Copy(Op(3)))]:
            req = x.request()
            with self.assertRaisesRegex(Stop, "wrong IDs"):
                x.deliver(Reply(req, bad))
            # A delayed good reply to the retired request cannot advance.
            with self.assertRaises(Stop):
                x.deliver(x.sender.serve(req))
            self.assertFalse(x.done)
        with self.assertRaisesRegex(Stop, "bad copy"):
            x.deliver(Reply(x.request(), (Copy(a), Copy(b, 0))))
        self.assertEqual(sink.heads(), {1})
        self.assertEqual(drain(x), [2])
        self.assertEqual(sink.put(Copy(a, 0)), Outcome.REFUSED)
        self.assertEqual(sink.put(Copy(a, 2)), Outcome.DUPLICATE)
        self.assertEqual(sink.kept[1].signature, 1)

    def test_an_in_flight_answer_can_race_another_peer(self):
        op = Op(1)
        sink = Replica()
        x = offer(peer(op, signature=1), sink)
        y = offer(peer(op, signature=2), sink)
        left, right = x.request(), y.request()
        y.deliver(y.sender.serve(right))
        x.deliver(x.sender.serve(left))
        self.assertTrue(x.done and y.done)
        self.assertEqual(sink.kept[1].signature, 2)

    def test_request_must_stay_inside_its_ordered_page(self):
        session = offer(peer(Op(1), Op(2), Op(3)), Replica())
        req = session.request()
        for ids in [(1, 1), (1, 3), (2, 1), (3,)]:
            with self.assertRaises(Stop):
                session.sender.serve(replace(req, ids=ids, direct=False))
        with self.assertRaises(Stop):
            session.sender.serve(replace(req, number=-1))
        with self.assertRaises(Stop):
            session.sender.serve(replace(req, ids=(1,)))

    def test_sender_restart_cannot_recall_an_answer_already_sent(self):
        source = peer(Op(1))
        sink = Replica()
        session = offer(source, sink)
        req = session.request()
        frames = session.sender.serve(req)
        source.reopen([])
        with self.assertRaises(Stop):
            session.sender.serve(req)
        session.deliver(frames)
        self.assertEqual(sink.heads(), {1})
        self.assertEqual(drain(offer(sink, source)), [1])

    def test_no_resume_across_a_different_conversation(self):
        source, sink = peer(Op(1)), Replica()
        with self.assertRaises(Stop):
            offer(source, Replica(repo="other"))
        x = offer(source, sink)
        y = offer(source, sink)
        earlier = x.request()
        y.request()
        with self.assertRaises(Stop):
            y.sender.serve(earlier)
        sink.upgrade((1, 2))
        late = x.sender.serve(earlier)
        with self.assertRaises(Stop):
            x.deliver(late)
        self.assertEqual(sink.kept, {})
