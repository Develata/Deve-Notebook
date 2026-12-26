"""Compare frozen covers, then ask only about admission of individual IDs."""

from collections import defaultdict, deque
from dataclasses import dataclass
from hashlib import blake2b, sha256
from heapq import heapify, heappop, heappush
from itertools import chain
from secrets import token_bytes
from struct import unpack

from exchange import Limit, Stop, covered
from replica import Replica

GROUPS = 256  # One DocId byte. A digest costs as much as a head ID.
BITMAP_BYTES = 64 * 1024
EXCEPTION_IDS = 256


@dataclass(frozen=True)
class Search:
    heads: dict[str, frozenset[int]]  # Local covers, including equal groups.
    sent_heads: int
    changed: frozenset[str]
    common: frozenset[int]  # K, before closing under L
    probes: tuple[tuple[int, ...], ...]  # One entry per adaptive round.
    growth: tuple[tuple[int, int], ...]  # (room, proved) when a probe was negative.


def target_key(name):
    """S1 shape, with a stable symbolic DocId for each model document."""
    if name in ("repo", "tree"):
        return bytes([int(name == "tree")]) + bytes(32)
    return b"\x02" + sha256(name.encode()).digest()


def digests(covers):
    groups = [sha256(b"deve.sync-model.heads\0" + bytes([i])) for i in range(GROUPS)]
    entries = ((target_key(d), ids) for d, ids in covers.items() if ids)
    for target, ids in sorted(entries):
        digest = groups[target[1]]
        digest.update(target)
        digest.update(len(ids).to_bytes(8, "big"))
        for key in sorted(ids):
            digest.update(key.to_bytes(32, "big"))
    return tuple(group.digest() for group in groups)


def matching_groups(heads, receiver):
    if sum(map(len, heads.values())) <= GROUPS:
        return set()
    local = digests(receiver.tips)
    return {i for i, digest in enumerate(digests(heads)) if digest == local[i]}


def answers(ids, receiver, limit):
    """A counted sequence of IDs, returned as exact admission bits."""
    chunks = tuple(limit.chunks(ids))
    if covered(len(ids), chunks, receiver):
        return set(ids)
    return {k for page in chunks for k in page if k in receiver.heights}


def boundary(source, work, seen, changed, room, probe_room):
    """Expand the negatives, then as much of one FIFO as both bounds allow."""
    def fresh(deps):
        return [d for d in deps if d not in seen and source.kept[d].op.target in changed]

    queue = deque()
    for k in sorted(work):
        added = fresh(source.kept[k].op.deps)
        seen.update(added)
        queue.extend(added)

    skipped, probes = [], set()
    while queue and len(skipped) < room:
        k = queue.popleft()
        deps = source.kept[k].op.deps
        added = fresh(deps)
        # Clip at a root, or before a fork would cost too many probes.
        if not deps or len(probes) + len(queue) + len(added) > probe_room:
            probes.add(k)
            continue
        skipped.append(k)
        seen.update(added)
        queue.extend(added)
    probes.update(queue)
    return skipped, probes


def certified(source, skipped, negatives):
    """A negative proves every skipped successor on this round's paths missing."""
    if not skipped or not negatives:
        return set()
    # A later FIFO entry can depend on an earlier one. Visit every join.
    successors = defaultdict(list)
    for k in skipped:
        for d in source.kept[k].op.deps:
            successors[d].append(k)
    todo, proved = list(negatives), set()
    while todo:
        for k in successors.pop(todo.pop(), ()):
            if k not in proved:
                proved.add(k)
                todo.append(k)
    return proved


def discover(source: Replica, receiver: Replica, limit: Limit) -> Search:
    heads = {dag: frozenset(ids) for dag, ids in source.tips.items()}
    equal = matching_groups(heads, receiver)
    known, seen, changed, work = set(), set(), set(), set()
    sent = 0
    for dag, ids in heads.items():
        if equal and target_key(dag)[1] in equal:
            have = ids
        else:
            sent += len(ids)
            have = answers(ids, receiver, limit)
        known.update(have)
        seen.update(ids)
        if have != ids:
            changed.add(dag)
            work.update(ids - have)

    # One extra receiver bit avoids probing an entire fresh installation.
    if not receiver.heights:
        work.clear()
    rounds, growth = [], []
    expanded = missing = probe_room = 0
    proved = ()
    while work:
        # These are cumulative limits. An unproved interior stays charged.
        missing += len(work) + len(proved)
        expanded += len(work)
        probe_room += sum(len(source.kept[k].op.deps) for k in chain(work, proved))
        room = 2 * missing - 1 - expanded
        skipped, probes = boundary(source, work, seen, changed, room, probe_room)
        if not probes:
            break
        rounds.append(tuple(sorted(probes)))
        have = answers(probes, receiver, limit)
        known.update(have)
        work = probes - have
        proved = certified(source, skipped, work)
        if work:
            growth.append((room, len(proved)))
        expanded += len(skipped)
        probe_room -= len(probes)
    return Search(heads, sent, frozenset(changed), frozenset(known),
                  tuple(rounds), tuple(growth))


def outside(peer, heads, common):
    """Yield closure(heads) minus closure(common), without expanding a shared tip.

    A lazy past oracle for the model. Before testing x, expose K's past
    through x's height. Every nonempty path to x comes from strictly above.
    S1 can instead answer a membership probe without this auxiliary walk.
    """
    past = set(common)
    frontier = [(-peer.heights[k], k) for k in past]
    heapify(frontier)
    todo, visited = set(heads), set()
    while todo:
        key = todo.pop()
        if key in past or key in visited:
            continue
        while frontier and -frontier[0][0] > peer.heights[key]:
            _, higher = heappop(frontier)
            for d in peer.kept[higher].op.deps:
                if d not in past:
                    past.add(d)
                    heappush(frontier, (-peer.heights[d], d))
        if key not in past:
            visited.add(key)
            yield key
            todo.update(peer.kept[key].op.deps)


def positions(k, salt, size):
    digest = blake2b(str(k).encode("ascii"), salt=salt, digest_size=28).digest()
    for word in unpack(">7I", digest):
        yield word % (8 * size)


@dataclass(frozen=True)
class Summary:
    salt: bytes
    bits: bytes
    exceptions: frozenset[int] | None  # All of R minus A, or overflow.

    @property
    def closed(self):
        return self.exceptions == frozenset()

    def __contains__(self, key):
        return bool(self.bits) and all(
            self.bits[i // 8] & (1 << (i % 8))
            for i in positions(key, self.salt, len(self.bits))
        )


def summarize(receiver, common, cap=BITMAP_BYTES, exception_cap=EXCEPTION_IDS):
    """Bound the bitmap before allocation. Overflow selects exact IDs."""
    if cap < 0 or exception_cap < 0:
        raise Stop("invalid Bloom budget")
    salt = token_bytes(16)
    heads = chain.from_iterable(receiver.tips.values())
    ids = []
    for k in chain(receiver.pending, outside(receiver, heads, common)):
        if 10 * (len(ids) + 1) > 8 * cap:
            return None
        ids.append(k)
    bits = bytearray((10 * len(ids) + 7) // 8)
    for k in ids:
        for i in positions(k, salt, len(bits)):
            bits[i // 8] |= 1 << (i % 8)
    exceptions = frozenset(receiver.pending) if len(receiver.pending) <= exception_cap else None
    return Summary(salt, bytes(bits), exceptions)
