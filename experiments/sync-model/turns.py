"""Receiver reservation estimates in bytes and rotation of continuously ready jobs."""

from collections import deque

from discovery import BITMAP_BYTES, EXCEPTION_IDS
from exchange import Stop

KIB = 1024
MIB = 1024 * KIB
POOL = 24 * MIB
ENGINE = 4 * MIB
PAGE = 2 * MIB
SLACK = 64 * KIB
PART = 64 * KIB
MESSAGE = 2 * PART
CODEC = 4 * MESSAGE + MIB + 2 * (MESSAGE + SLACK)
# Keep codec high-water marks even at the tip. One parse, one output,
# two lanes of metadata and a streaming send buffer need no receive place.
SMALL = 64 * KIB
FOLLOWER = CODEC + SLACK + 4 * MESSAGE + PART + SMALL
FRAME = 4 + MIB + 64
PLACES = 2
FOLLOWERS = (POOL - ENGINE - PLACES * PAGE) // FOLLOWER


def base64_size(raw):
    return 4 * ((raw + 2) // 3)


def max_payload():
    # Include the envelope, including delimiters. Charge an ID as
    # 64 hex digits, two quotes and a comma. Allow 16 more for a length.
    return 4 * KIB + max(
        base64_size(PART),
        base64_size(BITMAP_BYTES) + EXCEPTION_IDS * 67,
        256 * (67 + 16),
        base64_size(1 << 13),  # The set of supported u16 values.
    )


def cost(followers, places):
    return ENGINE + followers * FOLLOWER + places * PAGE


def rotation(initial, arrivals, count):
    """Locals are named. A single None stands for all backlogged peers."""
    ring = deque(initial)
    peers = deque(range(FOLLOWERS))
    for i in range(count):
        slot = ring.popleft()
        if slot is None:
            yield peers[0]
            peers.rotate(-1)
        else:
            yield slot
        ring.extend(arrivals.get(i, ()))
        ring.append(slot)


class Places:
    """One FIFO at a receiver. Tickets identify connection attempts."""

    def __init__(self, followers=FOLLOWERS, places=PLACES):
        if not 1 <= places <= followers:
            raise ValueError("empty or oversized pool")
        self.followers = followers
        self.places = places
        self.live = {}  # Attempt -> session, even while at tip.
        self.idle = {}  # In order of becoming idle, independent of polling.
        self.active = set()
        self.waiting = deque()

    def join(self, ticket, session):
        if ticket in self.live:
            raise Stop("busy")
        if len(self.live) >= self.followers:
            oldest = next((s for s in self.idle.values() if s.at_tip()), None)
            if oldest is None:
                raise Stop("busy")
            oldest.close("stop")
        self.live[ticket] = session

    def ask(self, ticket):
        if ticket not in self.live or ticket in self.waiting or ticket in self.active:
            raise Stop("no new page")
        if len(self.active) < self.places:
            self.active.add(ticket)
            return True
        self.waiting.append(ticket)
        return False

    def release(self, ticket):
        """Last owner gone, including any dispatched writer. No renewal in place."""
        if ticket not in self.active:
            raise Stop("no grant")
        self.active.remove(ticket)
        if self.waiting:
            self.active.add(self.waiting.popleft())

    def leave(self, ticket):
        if ticket in self.active:
            self.release(ticket)
        elif ticket in self.waiting:
            self.waiting.remove(ticket)
        self.live.pop(ticket, None)
        self.idle.pop(ticket, None)
