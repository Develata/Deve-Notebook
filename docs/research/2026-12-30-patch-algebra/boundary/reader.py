"""Boundary-only receiver. IDs are opaque. No event order, graph or oracle callback."""
from typing import NamedTuple


class Missing(Exception):
    """Missing evidence, not an admission failure."""


class Kept(NamedTuple):
    tracks: frozenset
    direct: frozenset


class Boundary(NamedTuple):
    # Flatten the union of other-track covers. The walk never needs their order.
    other: frozenset
    seen: int  # Set of proposal character IDs in this finite model.


class View(NamedTuple):
    live: frozenset
    touched: frozenset
    named: frozenset
    history: int

    def cover(self):
        """Restrict this union to each track. May contain redundant names."""
        return self.live | self.named


class Image(NamedTuple):
    kept: dict       # event -> Kept
    deleted: frozenset
    rows: dict       # boundary event -> Boundary

    def read(self, roots):
        """All references bind to this cut. A missing boundary must not mean no."""
        waiting = set(roots)
        visited, live, touched, named = set(), set(), set(), set()
        seen = 0
        while waiting:
            x = waiting.pop()
            if x in visited:
                continue
            visited.add(x)
            if x in self.kept:
                item = self.kept[x]
                live.add(x)
                touched.update(item.tracks)
                waiting.update(item.direct)
            elif x in self.deleted and x in self.rows:
                row = self.rows[x]
                seen |= row.seen
                named.add(x)
                named.update(row.other)
                # Do not recursively ask for a second deleted event's row.
                waiting.update(row.other - self.deleted)
            else:
                raise Missing(x)
        return View(frozenset(live), frozenset(touched), frozenset(named), seen)

    def windows(self, roots, marks):
        """marks is evaluated separately on projected retained versions."""
        view = self.read(roots)
        seen = view.history
        for e in view.live:
            if e not in marks:
                raise Missing(e)
            seen |= marks[e]
        return seen

    def maxima(self, selected, tops):
        """Maxima of all starts plus the selected live events. One batched walk.

        tops[d] is exactly max_L(C_d). Each member of these sets has a row.
        The selected live events need not themselves be an antichain.
        """
        candidates = set(selected)
        frontier = set()
        named = set()
        for x in selected:
            if x not in self.kept:
                raise Missing(x)
            frontier.update(self.kept[x].direct)
        for group in tops.values():
            candidates.update(group)
            for y in group:
                if y not in self.rows:
                    raise Missing(y)
                other = self.rows[y].other
                named.update(other)
                frontier.update(other - self.deleted)
        # Use strict pasts only. Seeding the candidates would remove them all.
        below = self.read(frontier)
        for d in below.touched:
            named.update(tops.get(d, ()))
        return candidates.difference(named, below.live, below.named)


def covered(view, track, p_heads, l_heads=None):
    """p_heads are from the start. l_heads, if available, are exact and trusted."""
    if track in view.touched or p_heads <= view.named:
        return True
    if l_heads is None:
        return None
    return l_heads <= view.named
