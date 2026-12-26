"""Reconnect by admitted heads, then transfer only the supported residual."""

from collections import defaultdict
from heapq import merge
from itertools import chain, groupby
from types import MappingProxyType

from discovery import BITMAP_BYTES, EXCEPTION_IDS, discover, outside, summarize
from exchange import Cut, Exchange, Sender, Stop


def ordered(source, search):
    """Materialize only residual runs. Use the height of the full L past."""
    heads = chain.from_iterable(search.heads[d] for d in search.changed)
    runs = defaultdict(list)
    for k in outside(source, heads, search.common):
        runs[source.kept[k].op.target].append((source.heights[k], k))
    for run in runs.values():
        run.sort()
    return (k for _, k in merge(*runs.values()))


class PageSender(Sender):
    """Head comparison has already run. Keep the baseline's reply checks."""

    def __init__(self, source, limit, keys, direct):
        eligible = {k: source.kept[k] for k in keys}
        pages = []
        # Adjacent runs preserve order even when an uncertain ancestor
        # must be reconciled before a Bloom-negative child.
        for _, run in groupby(eligible, direct.__contains__):
            pages.extend(limit.pack(eligible[k] for k in run))
        cut = Cut(frozenset(), MappingProxyType(eligible), tuple(pages))
        self._bind(source, limit, cut, lambda k: k not in direct)


class Transfer(Exchange):
    """Same receiver and attempt checks as the sweep, without its gap RPC."""

    def __init__(self, source, sink, limit, keys, direct):
        if source.repo != sink.repo:
            raise Stop("different repository pins")
        sender = PageSender(source, limit, keys, direct)
        self._begin(sink, limit, sender)
        self.candidates = tuple(sender.cut.eligible)
        self.offered = tuple(k for k in self.candidates if k not in direct)


class Delta(Transfer):
    def __init__(self, source, sink, limit, *, cap=BITMAP_BYTES,
                 exception_cap=EXCEPTION_IDS, answers=None):
        if source.repo != sink.repo:
            raise Stop("different repository pins")
        self.search = discover(source, sink, limit)
        self.summary = None
        direct, keys = set(), []
        if self.search.changed:
            self.summary = summarize(sink, self.search.common, cap, exception_cap)
            # Tests can substitute every possible answer vector, even stale
            # negatives. A bitmap overflow always requires the exact path.
            hits = self.summary if answers is None else answers
            exceptions = self.summary.exceptions if self.summary is not None else None
            marked = set()
            for k in ordered(source, self.search):
                op = source.kept[k].op
                if self.summary is not None and k not in hits:
                    marked.add(k)
                    direct.add(k)
                elif exceptions is not None and not marked.isdisjoint(op.deps):
                    # A parked copy blocks a resend, not the implication
                    # that its successors are outside the admitted set.
                    marked.add(k)
                    if k not in exceptions:
                        direct.add(k)
                if op.rules in sink.versions:
                    keys.append(k)
        super().__init__(source, sink, limit, keys, direct)
