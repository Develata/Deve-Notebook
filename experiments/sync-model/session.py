"""Interruptible duplex trace for the unsigned session draft.

Each event is a message, credit or writer visit. No bytes, clocks or
speculative writes. Discovery uses the joint oracle from test_comparison
on two frozen cuts. Requests, writer decisions and page checks use the
receiver's current durable records.
"""

from dataclasses import dataclass

from discovery import GROUPS, digests, target_key
from exchange import Stop, context
from live import Follow, Reset, Window
from turns import SMALL


@dataclass(frozen=True)
class Step:
    lane: int  # Source endpoint, also on replies.
    kind: str
    value: object = None


def offered_bytes(cut):
    return sum(f.op.weight for f in cut.eligible.values())


def directory(search, other, limit):
    """Yield the transcript, omitting exactly the groups inferred locally."""
    heads = search.heads
    equal = set()
    if sum(map(len, heads.values())) > GROUPS:
        a, b = digests(heads), digests(other.heads)
        equal = {i for i in range(GROUPS) if a[i] == b[i]}
        yield "diff", frozenset(range(GROUPS)) - equal
    targets = sorted((t for t in heads if target_key(t)[1] not in equal), key=target_key)
    count = sum(len(heads[t]) for t in targets)
    if count != search.sent_heads:
        raise Stop("inconsistent frozen directory")
    yield "dir", (len(targets), count)
    for target in targets:
        for ids in limit.chunks(heads[target]):
            yield "heads", (target, ids)
            yield "have", tuple(k in search.common for k in ids)
    for r, probes in enumerate(search.probes):
        for ids in limit.chunks(probes):
            yield "probe", (r, ids)
            yield "have", tuple(k in search.common for k in ids)
    yield "boundary", len(search.probes)


class Session:
    """A fair serialized interleaving of two independent lane machines.

    The fixture gives metadata one unit and parts an extra unit of
    envelope. Return credit at the next turn of that lane, even mid-page.
    A local slice is indivisible. Its frame count can be cut short to
    simulate the soft writer deadline.
    """

    def __init__(self, left, right, limit, *, part, window, slice_frames):
        if min(part, slice_frames) < 1 or part + 1 > window:
            raise Stop("incompatible bounds")
        # Input is the winner supplied by authority after proof. Both
        # endpoints of an older link have the same ticket in this model.
        for old in left.places.live.keys() & right.places.live.keys():
            left.places.live[old].close("stop")
        self.ticket = object()
        left.places.join(self.ticket, self)
        try:
            right.places.join(self.ticket, self)
        except Stop:
            left.places.leave(self.ticket)
            raise
        self.logs = (left, right)
        self.binding = tuple(context(log.peer) for log in self.logs)
        self.limit = limit
        self.part = part
        self.window = window
        self.slice_frames = slice_frames
        self.turn = 0
        self.follow = ()
        self.lanes = tuple(self._credited(i) for i in range(2))

    def _lane(self, i):
        yield "hello", self.binding[i]
        if not self.follow:
            # Both Hellos have arrived. In this schedule the two endpoints
            # capture back to back, each using one cut for both roles.
            left, right = self.logs
            self.follow = (
                Follow(left, right.peer, self.limit),
                Follow(right, left.peer, self.limit),
            )
        sink = self.logs[1 - i]
        link = self.follow[i]
        cut = link.active
        other = self.follow[1 - i].active
        yield "cut", link.target
        yield from directory(cut.search, other.search, link.limit)
        yield "hint", cut.summary
        del cut, other

        while True:
            x = link.active
            if x is None:
                x = link.next_commit()
                if x is None:
                    yield None
                    continue
            pages = x.sender.cut.pages
            remaining = offered_bytes(x.sender.cut)
            needs_place = remaining > SMALL
            yield "plan", (link.target, len(pages), remaining)
            for number, ids in enumerate(pages):
                # Only the sink lends a place. The reverse direction can
                # continue even while this sender waits for its grant.
                pool = sink.places
                if needs_place:
                    if not pool.ask(self.ticket):
                        yield "queued", number
                        while self.ticket not in pool.active:
                            yield None
                    yield "ready", number
                request = x.request()
                yield "page", (number, request.direct, ids)
                # Check every offered length, even for an empty Want.
                remaining -= sum(x.sender.cut.eligible[k].op.weight for k in ids)
                if remaining < 0:
                    raise Stop("page exceeds plan bytes")
                if not request.direct:
                    yield "want", request.ids
                answer = x.sender.serve(request)
                size = sum(frame.op.weight for frame in answer.frames)
                for offset in range(0, size, self.part):
                    yield "part", (offset, min(self.part, size - offset))

                # No partial assembly is visible to the writer. A completed
                # slice, including wake-ups, feeds the opposite live log.
                frames = x.checked_frames(answer)
                holes = set()
                for action, value in sink.pending.receive(sink, frames, self.slice_frames):
                    if action == "withheld":
                        holes.add(value)
                    yield action, value
                x.advance(request, holes)
                del answer, frames, request
                if needs_place:
                    pool.release(self.ticket)
                if holes:
                    yield "deferred", (number, tuple(k in holes for k in ids))
                else:
                    yield "recorded", number
            if not x.scanned:
                raise Stop("short transfer")
            yield "end", len(pages)
            if remaining:
                raise Stop("short of plan bytes")
            link.finish(x)
            del x, pages
            if link.incomplete:
                yield "incomplete", link.target
            else:
                yield "done", link.cursor

    def _credited(self, i):
        windows = {False: Window(self.window), True: Window(self.window)}
        for action in self._lane(i):
            if action is None:
                yield None
                continue
            kind, value = action
            if kind in ("transaction", "withheld"):
                yield Step(i, kind, value)
                continue
            reply = kind in (
                "diff", "have", "hint", "queued", "ready", "want",
                "recorded", "deferred", "incomplete", "done",
            )
            credit = windows[reply]
            size = 1 + (value[1] if kind == "part" else 0)
            n = credit.send(bytes(size))
            yield Step(i, kind, value)
            credit.consume(n)
            yield Step(i, "credit", (reply, n))

    def at_tip(self):
        # Recheck wakes even before the next poll of an idle link.
        return bool(self.follow) and all(
            f.active is None and f.target == f.log.tip for f in self.follow
        )

    def step(self):
        """Return None if both directions are at tip or waiting for a grant."""
        if not self.lanes:
            raise Stop("retired")
        try:
            if not self.follow and self.binding != tuple(context(log.peer) for log in self.logs):
                raise Reset("epoch or support")
            for link in self.follow:
                link.check()
            for _ in self.lanes:
                i = self.turn
                self.turn = 1 - i
                event = next(self.lanes[i])
                if event is not None:
                    for log in self.logs:
                        log.places.idle.pop(self.ticket, None)
                    return event
            if self.at_tip():
                for log in self.logs:
                    log.places.idle.setdefault(self.ticket, self)
            return None
        except Stop:
            self.close("abort")
            raise

    def close(self, reason="loss"):
        """Terminal controls need no credit. Loss can also swallow that control."""
        if reason not in ("loss", "stop", "abort"):
            raise ValueError(reason)
        for lane in self.lanes:
            lane.close()
        for log in self.logs:
            log.places.leave(self.ticket)
        self.lanes = self.follow = ()
