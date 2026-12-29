"""Exact OR observations on one fixed universe. No probabilities or source removal.

An event set is a nonnegative bit mask. None denotes a contradiction. The
identity of each event, character, rule and history is fixed by the caller.
"""
from typing import NamedTuple


class State(NamedTuple):
    absent: int
    required: tuple[int, ...]


EMPTY = State(0, ())


def reduce_ranges(absent, required):
    residual = {p & ~absent for p in required}
    if 0 in residual:
        return None
    # Small finite model. Keep the sorted inclusion-minimal nonempty sets.
    return State(absent, tuple(sorted(
        r for r in residual if not any(t != r and not t & ~r for t in residual)
    )))


def evidence(region, yes):
    return reduce_ranges(0, (region,)) if yes else State(region, ())


def merge(a, b):
    if a is None or b is None:
        return None
    return reduce_ranges(a.absent | b.absent, a.required + b.required)


def answer(a, query):
    if a is None:
        return "conflict"
    if not query & ~a.absent:
        return "no"
    if any(not r & ~query for r in a.required):
        return "yes"
    return "unknown"


def select(mask):
    while mask:
        bit = mask & -mask
        yield bit.bit_length() - 1
        mask ^= bit


def down(order, mask):
    result = 0
    for i in select(mask):
        result |= order[i]
    return result


def recover(order, ideals, values):
    """All pasts in the evidence must have been downsets on this known order."""
    if "conflict" in values.values():
        return None
    absent = sum(1 << i for i, p in enumerate(order) if values[p] == "no")
    return reduce_ranges(absent, (p for p in ideals if values[p] == "yes"))


def head_answer(order, negative, positive, query):
    """Sources give exact answers on principal ideals only. Query is a downset."""
    assert down(order, query) == query
    absent = down(order, negative)
    if positive & absent:
        return "conflict"
    if positive & query:
        return "yes"
    return "no" if not query & ~absent else "unknown"
