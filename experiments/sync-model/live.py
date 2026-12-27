"""Source-local S2-style delivery positions and independent byte credit."""

from collections import deque
from dataclasses import dataclass
from hashlib import sha256
from itertools import islice
from secrets import token_bytes
from struct import pack

from delta import Delta, Transfer
from exchange import Stop, context
from pending import Pending
from turns import Places

TAG = b"deve-notebook.delivery\0"


class Reset(Stop):
    """Discard this follow attempt. Start again from both current ledgers."""


@dataclass(frozen=True)
class Position:
    generation: bytes
    number: int
    fingerprint: bytes

    def extend(self, ids):
        # Test symbols stand in for 32-byte OpIds.
        n = self.number + 1
        digest = sha256(TAG + self.fingerprint + pack(">QQ", n, len(ids)))
        for key in ids:
            digest.update(key.to_bytes(32, "big"))
        return Position(self.generation, n, digest.digest())


class Delivery:
    """One writer. Inject eviction and abbreviation instead of modelling time."""

    def __init__(self, peer, *, places=None, pending=Pending()):
        self.peer = peer
        self.pending = pending
        self.places = places if places is not None else Places()
        self.rebuild()

    def rebuild(self):
        generation = token_bytes(16)
        self.tip = self.floor = Position(generation, 0, sha256(TAG + generation).digest())
        self.rows = {}

    def commit(self, *frames, abbreviated=False, quota=None):
        # Replica inserts exactly once into heights, in admission order.
        # Read just the suffix, including old records woken by this batch.
        start = len(self.peer.heights)
        outcomes = tuple(self.peer.put(frame, quota=quota) for frame in frames)
        count = len(self.peer.heights) - start
        if count:
            ids = tuple(islice(reversed(self.peer.heights), count))[::-1]
            self.tip = self.tip.extend(ids)
            self.rows[self.tip.number] = self.tip, ids
            if abbreviated:
                self.evict(self.tip.number)
        return outcomes

    def evict(self, through):
        position, _ = self.rows[through]
        for n in range(self.floor.number + 1, through + 1):
            del self.rows[n]
        self.floor = position

    def after(self, cursor):
        if cursor.generation != self.tip.generation:
            raise Reset("generation")
        if cursor.number > self.tip.number:
            raise Reset("ahead")
        if cursor.number < self.floor.number:
            raise Reset("evicted")
        at = self.floor
        if cursor.number > self.floor.number:
            previous = self.rows.get(cursor.number)
            if previous is None:
                raise Reset("gap at cursor")
            at = previous[0]
        if cursor != at:
            raise Reset("prefix")
        if cursor == self.tip:
            return None
        row = self.rows.get(cursor.number + 1)
        if row is None:
            raise Reset("gap")
        position, ids = row
        if not ids or cursor.extend(ids) != position:
            raise Reset("inconsistent row")
        return row


class Follow:
    """One connection. A Reset retires the connection, including both epochs."""

    def __init__(self, log, sink, limit):
        self.log, self.sink, self.limit = log, sink, limit
        self.binding = context(log.peer), context(sink)
        self.cursor = None
        self.incomplete = False
        # One indivisible read in this sequential model.
        self.target = log.tip
        self.active = Delta(log.peer, sink, limit)

    def check(self):
        if self.binding != (context(self.log.peer), context(self.sink)):
            raise Reset("epoch or support")
        if self.target.generation != self.log.tip.generation:
            raise Reset("generation")

    def next_commit(self):
        self.check()
        if self.active is not None:
            raise Stop("unfinished transfer")
        source = self.log.peer
        keys = []
        size = 0
        # After a checked End, target is the scan position. The covered
        # cursor stays behind if any plan on this lane had a hole.
        end = self.target
        # Check even at tip (or ahead) for eviction and prefix mismatch.
        for _ in range(max(1, self.log.tip.number - end.number)):
            row = self.log.after(end)
            if row is None:
                break
            position, ids = row
            eligible = [k for k in ids if source.kept[k].op.rules in self.sink.versions]
            total = size + sum(source.kept[k].op.weight for k in eligible)
            # A single oversized commit gets a multi-page plan of its own.
            if len(keys) + len(eligible) > self.limit.items or total > self.limit.payload:
                if end != self.target:
                    break
                keys = eligible
                end = position
                break
            keys.extend(eligible)
            size = total
            end = position
        if end != self.target:
            self.target = end
            # Exact offers avoid echoing bodies, including a peer's own edits.
            self.active = Transfer(source, self.sink, self.limit, keys, set())
        return self.active

    def finish(self, transfer):
        self.check()
        if transfer is None or transfer is not self.active or not transfer.scanned:
            raise Stop("incomplete or stale transfer")
        self.incomplete |= not transfer.done
        if not self.incomplete:
            self.cursor = self.target
        self.active = None


class Window:
    """One direction. Charge complete encoded data messages, by sent number."""

    def __init__(self, limit):
        if limit <= 0:
            raise Stop("invalid window")
        self.limit = limit
        self.sent = self.consumed = self.used = 0
        self.sizes = deque()

    def send(self, data: bytes):
        size = len(data)
        if not 0 < size <= self.limit:
            raise Stop("invalid message size")
        if self.used + size > self.limit:
            raise Stop("wait for credit")
        self.sent += 1
        self.used += size
        self.sizes.append(size)
        return self.sent

    def consume(self, through):
        if not 0 <= through <= self.sent:
            raise Stop("bad acknowledgement")
        while self.consumed < through:
            self.used -= self.sizes.popleft()
            self.consumed += 1
