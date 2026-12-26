"""One directional cut. Membership queries are the only input to the search."""

from dataclasses import dataclass
from hashlib import blake2b
from heapq import heapify, heappop, heappush
from itertools import chain
from secrets import token_bytes
from struct import unpack

from exchange import Limit, Stop, covered
from replica import Replica


@dataclass(frozen=True)
class Search:
    heads: dict[str, frozenset[int]]
    changed: frozenset[str]
    common: frozenset[int]  # K, before closing under L
    probes: tuple[tuple[int, ...], ...]  # One entry per adaptive round.


def answers(ids, receiver, limit):
    """A counted sequence of IDs, returned as exact admission bits."""
    chunks = tuple(limit.chunks(ids))
    if covered(len(ids), chunks, receiver):
        return set(ids)
    return {k for page in chunks for k in page if k in receiver.heights}


def jump(peer, key, stride, seen, changed):
    """Claim a fresh unary run, stopping before an overlap or at a fork."""
    for _ in range(stride):
        deps = peer.kept[key].op.deps
        if len(deps) != 1:
            break
        key = deps[0]
        if key in seen or peer.kept[key].op.target not in changed:
            return None  # Already reached, or covered by a skipped DAG.
        seen.add(key)
    return key


def discover(source: Replica, receiver: Replica, limit: Limit) -> Search:
    heads = {dag: frozenset(ids) for dag, ids in source.tips.items()}
    known, seen, changed, work = set(), set(), set(), {}
    for dag, ids in heads.items():
        have = answers(ids, receiver, limit)
        known.update(have)
        seen.update(ids)
        if have != ids:
            changed.add(dag)
            work.update((k, 1) for k in ids - have)

    # One extra receiver bit avoids probing an entire fresh installation.
    if not receiver.heights:
        work.clear()
    rounds = []
    while work:
        probes = {}
        for k, stride in sorted(work.items()):
            deps = source.kept[k].op.deps
            if len(deps) == 1:
                end = jump(source, k, stride, seen, changed)
                if end is not None:
                    probes[end] = 2 * stride
            else:
                for d in deps:
                    if d not in seen and source.kept[d].op.target in changed:
                        seen.add(d)
                        probes[d] = 1
        if not probes:
            break
        rounds.append(tuple(sorted(probes)))
        have = answers(probes.keys(), receiver, limit)
        known.update(have)
        work = {k: stride for k, stride in probes.items() if k not in have}
    return Search(heads, frozenset(changed), frozenset(known), tuple(rounds))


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
    closed: bool

    def __contains__(self, key):
        return bool(self.bits) and all(
            self.bits[i // 8] & (1 << (i % 8))
            for i in positions(key, self.salt, len(self.bits))
        )


def summarize(receiver, common, cap=65536):
    """Bound the bitmap before allocation. Overflow selects exact IDs."""
    if cap < 0:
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
    return Summary(salt, bytes(bits), not receiver.pending)
