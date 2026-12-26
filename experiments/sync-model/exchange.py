"""A finite one-way reconciliation experiment, not an implementation.

An Exchange is the joint state of two honest peers for a frozen sweep.
The sender holds Cut and reads only its own originals. The receiver
learns offers and frames, and uses its own ledger for every Have answer.
Objects stand in for distinct authenticated conversations, not wire IDs.
"""

from collections.abc import Callable, Iterable, Mapping, Set
from dataclasses import dataclass
from types import MappingProxyType

from replica import Copy, Outcome, Replica


class Stop(Exception):
    """The conversation must not advance."""


@dataclass(frozen=True, slots=True)
class Limit:
    items: int
    payload: int

    def __post_init__(self):
        if min(self.items, self.payload) <= 0:
            raise ValueError("positive limits required")

    def pack(self, frames: Iterable[Copy]):
        """Reserve for every offered original even if none is requested."""
        page = []
        total = 0
        for frame in frames:
            size = frame.op.weight
            if size > self.payload:
                raise Stop("a supported original cannot fit")
            if len(page) == self.items or total + size > self.payload:
                yield tuple(page)
                page = []
                total = 0
            total += size
            page.append(frame.op.id)
        if page:
            yield tuple(page)

    def chunks(self, keys: Set[int]):
        ordered = sorted(keys)
        for offset in range(0, len(ordered), self.items):
            yield tuple(ordered[offset : offset + self.items])


def covered(count: int, chunks: Iterable[tuple[int, ...]], sink: Replica) -> bool:
    """Check an entire, strictly ordered head advertisement, including its end."""
    seen = 0
    previous = None
    complete = True
    for chunk in chunks:
        if not chunk:
            raise Stop("empty head page")
        for key in chunk:
            if previous is not None and key <= previous:
                raise Stop("duplicate or unordered head")
            previous = key
            seen += 1
            if key not in sink.heights:
                complete = False
    if count != seen:
        raise Stop("wrong number of heads")
    return complete


@dataclass(frozen=True, slots=True)
class Cut:
    # Materialized for exhaustive testing. Append after this point has
    # no effect on the head set, page boundaries or exact gap answers.
    heads: frozenset[int]
    eligible: Mapping[int, Copy]
    pages: tuple[tuple[int, ...], ...]

    @classmethod
    def capture(cls, source: Replica, versions: frozenset[int], limit: Limit):
        order = sorted(source.heights, key=lambda k: (source.heights[k], k))
        eligible = {
            k: source.kept[k] for k in order if source.kept[k].op.rules in versions
        }
        return cls(
            frozenset(source.heads()),
            MappingProxyType(eligible),
            tuple(limit.pack(eligible.values())),
        )


@dataclass(frozen=True, slots=True, eq=False)
class Request:
    # Identity models binding to this sweep, page and attempt.
    sweep: object
    number: int
    direct: bool
    ids: tuple[int, ...]


@dataclass(frozen=True, slots=True)
class Reply:
    request: Request
    frames: tuple[Copy, ...]


@dataclass(frozen=True, slots=True)
class Advertisement:
    # Both counts are transmitted, including zero. The tuples stand
    # for sequences of messages, not an unbounded first message.
    sweep: object
    head_count: int
    page_count: int
    heads: tuple[tuple[int, ...], ...]


def context(peer: Replica):
    return peer.repo, peer.incarnation, peer.versions


class Sender:
    def __init__(self, peer, versions, limit, maybe):
        self._bind(peer, limit, Cut.capture(peer, versions, limit), maybe)

    def _bind(self, peer, limit, cut, maybe):
        self.peer = peer
        self._binding = context(peer)
        self._sweep = object()
        self.cut = cut
        self._maybe = maybe  # None gives exact requests after process loss.
        self._limit = limit

    def _check(self, sweep):
        if self._binding != context(self.peer) or sweep is not self._sweep:
            raise Stop("unknown sweep")

    def advertise(self) -> Advertisement:
        self._check(self._sweep)
        return Advertisement(
            self._sweep,
            len(self.cut.heads),
            len(self.cut.pages),
            tuple(self._limit.chunks(self.cut.heads)),
        )

    def available(self, sweep, ids):
        self._check(sweep)
        return {k: k in self.cut.eligible for k in ids}

    def offer(self, sweep, number, retry):
        self._check(sweep)
        if not 0 <= number < len(self.cut.pages):
            raise Stop("wrong page")
        page = self.cut.pages[number]
        direct = (
            not retry
            and self._maybe is not None
            and not any(self._maybe(k) for k in page)
        )
        return page, direct

    def serve(self, request: Request) -> Reply:
        self._check(request.sweep)
        if not 0 <= request.number < len(self.cut.pages):
            raise Stop("wrong page")
        page = self.cut.pages[request.number]
        wanted = set(request.ids)
        if request.ids != tuple(k for k in page if k in wanted):
            raise Stop("not an ordered subset of this page")
        if request.direct and request.ids != page:
            raise Stop("incomplete direct request")
        return Reply(request, tuple(self.cut.eligible[k] for k in request.ids))


class Exchange:
    """Receiver progress. Access the sender only through its messages."""

    def __init__(
        self,
        source: Replica,
        sink: Replica,
        limit: Limit,
        maybe: Callable[[int], bool] | None = None,
    ):
        if source.repo != sink.repo:
            raise Stop("different repository pins")
        notice = self._begin(sink, limit, Sender(source, sink.versions, limit, maybe))
        # A positive gap answer promises an ID in the ordered sweep.
        for chunk in limit.chunks(sink.missing()):
            self.gaps.update(self.sender.available(self._sweep, chunk))
        if covered(notice.head_count, notice.heads, sink):
            self._index = self._end

    def _begin(self, sink, limit, sender):
        self.sink = sink
        self.limit = limit
        self._receiver = context(sink)
        self.sender = sender
        self._index = 0
        self.incomplete = False
        self._outstanding = None
        self._page = ()
        self._retry = False
        notice = self.sender.advertise()
        self._sweep = notice.sweep
        self._end = notice.page_count
        self.gaps = {}
        return notice

    def _check_receiver(self):
        if self._receiver != context(self.sink):
            raise Stop("receiver changed")

    @property
    def scanned(self) -> bool:
        self._check_receiver()
        return self._index == self._end

    @property
    def done(self) -> bool:
        if not self.scanned or self.incomplete:
            return False
        if any(found and k not in self.sink.kept for k, found in self.gaps.items()):
            raise Stop("missing a promised dependency")
        return True

    def request(self) -> Request:
        """A direct offer and reply model one message with no return trip."""
        if self.scanned or self._outstanding is not None:
            raise Stop("no new page can start")
        page, direct = self.sender.offer(self._sweep, self._index, self._retry)
        ids = page if direct else tuple(k for k in page if k not in self.sink.kept)
        self._page = page
        self._outstanding = Request(self._sweep, self._index, direct, ids)
        return self._outstanding

    def disconnect(self):
        """Keep the next position, retire the attempt, recheck the whole page."""
        self._check_receiver()
        self._outstanding = None
        self._retry = True

    def checked_frames(self, answer: Reply):
        """Check a staged page before giving any part of it to a writer."""
        # A sender can restart after sending. Receipt depends only on the
        # receiver's own epoch and the attempt it still recognizes.
        self._check_receiver()
        if self._outstanding is None or answer.request is not self._outstanding:
            raise Stop("no matching live attempt")
        frames = answer.frames
        if tuple(f.op.id for f in frames) != answer.request.ids:
            self.disconnect()
            raise Stop("wrong IDs, order or end")
        if sum(f.op.weight for f in frames) > self.limit.payload:
            self.disconnect()
            raise Stop("oversized reply")
        return frames

    def record_page(self, request: Request):
        self.advance(request, ())

    def advance(self, request: Request, withheld):
        """Count the page. A hole forever disqualifies this plan for Done."""
        self._check_receiver()
        if request is None or request is not self._outstanding:
            raise Stop("no matching live attempt")
        holes = set(withheld)
        if not holes.issubset(request.ids):
            raise Stop("invalid deferral")
        if not all(k in self.sink.kept or k in holes for k in self._page):
            self.disconnect()
            raise Stop("no durable record")
        self.incomplete |= bool(holes)
        self._outstanding = None
        self._index += 1
        self._retry = False

    def deliver(self, answer: Reply, lose_after=None):
        """Commit one original at a time. A disconnect may lose the last reply."""
        frames = self.checked_frames(answer)
        if lose_after is not None and not 0 <= lose_after <= len(frames):
            raise ValueError("not a cut of this reply")
        for n, frame in enumerate(frames):
            if n == lose_after:
                self.disconnect()
                return
            if self.sink.put(frame) == Outcome.REFUSED:
                self.disconnect()
                raise Stop("bad copy")
        if lose_after is not None:
            self.disconnect()
            return
        self.record_page(answer.request)
