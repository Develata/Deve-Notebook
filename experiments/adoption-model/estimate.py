#!/usr/bin/env python3
"""Counts the command histories of the planned search (DESIGN.md §7).

An abstract count, not the model: the text length is `ab` plus the known
inserts minus the known deletes, a seed is a proposal of two parts, and every
command the replica could issue is taken to be enabled. It is therefore close
to an upper bound. Per seed, for a design whose review commands write no insert
(C1, C4's main path); the others also take ID ranks there and have more.

  reduced    one fixed order for independent commands; an insert takes one ID
             rank per concurrent insert, plus one
  unreduced  every step order with explicit deliveries; an insert takes a rank
             among all inserts; states are counted, not histories
"""
from collections import Counter

SEED = ("agent+", "agent+")
NONE = dict(undo_one=0, redo=0, redo_one=0, undo_own=0, decline_control=0)
FULL = dict(NONE, agent=3, withdraw=1, undo=1, person=1, decline=2, adopt=2, restore=1)
SPIKE = dict(FULL, agent=2, withdraw=0, decline=1)
REVIEW = dict(FULL, agent=2, person=0, restore=2)
UNDOS = dict(FULL, withdraw=0, undo=0, person=0, decline=1, undo_one=2, redo_one=1)
DEFAULT = [("everything", FULL, 2), ("spike 4's commands", SPIKE, 3)]
RELEASE = [
    ("everything", dict(FULL, undo_one=1, redo=1, redo_one=1), 4),
    ("spike 4's commands", SPIKE, 5),
    ("everything but edits, 2 restores, 1 redo", dict(REVIEW, redo=1), 5),
    ("undos of single intents", UNDOS, 5),
]
OWN = [("everything, 1 own undo, 1 declined control op", dict(FULL, undo_own=1, decline_control=1), 4)]
SEEDS, CANDIDATES, CONTROLS = 8, 6, 2


def role(command):
    return command.rstrip("+-")


def commands(replica, known, ranks):
    """(command, number of variants) enabled at `replica` when it knows `known`."""
    length = max(2 + sum(c.endswith("+") for c in known) - sum(c.endswith("-") for c in known), 0)
    parts = sum(role(c) == "agent" for c in known)
    declines = known.count("decline")
    editor = "agent" if replica == 1 else "person"
    yield editor + "+", (length + 1) * ranks
    yield editor + "-", length
    if parts:
        if replica == 1:
            yield "withdraw", 1
        yield "undo", 2  # the agent, or one adoption
        yield "decline", parts
        yield "adopt", 2 if declines else 1  # keep the declines, or merge in full
        yield "undo_one", parts
    if replica == 2:
        yield "undo_own", sum(role(c) == "person" for c in known)
    yield "decline_control", known.count("withdraw") + declines  # not one's own: an upper bound
    if known.count("undo") + known.count("undo_one"):
        yield "redo", 1
        yield "redo_one", 2 * known.count("undo") + known.count("undo_one")  # one per `Undo`
    if declines:
        yield "restore", 2 * declines  # every decline of the part, or one's own


def step(chains, replica, prefix, budget, ranks):
    """Every command `replica` can append when it knows `prefix` ops of the other."""
    own, other = chains[replica - 1], chains[2 - replica]
    used = Counter(role(c) for c in own + other)
    for command, variants in commands(replica, own + other[:prefix], ranks):
        if variants > 0 and used[role(command)] < budget[role(command)]:
            yield tuple(c + (command,) if r == replica else c for r, c in enumerate(chains, 1)), variants


def reduced(budget, n):
    # state: chains, how much each replica knows of the other, replica of the last command
    layer, out = Counter({((SEED, ()), (0, 0), 1): 1}), []
    for depth in range(n):
        after = Counter()
        for (chains, knows, last), weight in layer.items():
            for replica in (1, 2):
                other = chains[2 - replica]
                for prefix in range(knows[replica - 1], len(other) + 1):
                    if depth and (replica, last) == (1, 2) and prefix < len(other):
                        continue  # independent of the last command: the other order is the fixed one
                    ranks = 1 + sum(c.endswith("+") for c in other[prefix:])
                    now = (prefix, knows[1]) if replica == 1 else (knows[0], prefix)
                    for grown, variants in step(chains, replica, prefix, budget, ranks):
                        after[(grown, now, replica)] += weight * variants
        layer = after
        out.append(sum(layer.values()))
    return out


def unreduced(budget, n):
    layer, out = Counter({((SEED, ()), (0, 0)): 1}), []
    for depth in range(n + 1):
        delivered = Counter()
        for (chains, knows), weight in layer.items():
            for i in range(knows[0], len(chains[1]) + 1):
                for j in range(knows[1], len(chains[0]) + 1):
                    delivered[(chains, (i, j))] += weight
        out.append(sum(delivered.values()))
        layer = Counter()
        for (chains, knows), weight in delivered.items():
            ranks = 1 + sum(c.endswith("+") for c in chains[0] + chains[1])
            for replica in (1, 2):
                for grown, variants in step(chains, replica, knows[replica - 1], budget, ranks):
                    layer[(grown, knows)] += weight * variants
    return out[1:]


if __name__ == "__main__":
    for title, tiers, designs in (("default", DEFAULT, CANDIDATES + CONTROLS), ("release", RELEASE, 2), ("own", OWN, 2)):
        counts = [reduced(budget, n)[-1] for _, budget, n in tiers]
        for (name, _, n), count in zip(tiers, counts):
            print(f"{title}: {name}, n = {n}: {count} histories")
        print(f"{title}: {SEEDS} seeds, {designs} designs: {sum(counts) * SEEDS * designs} histories")
    print(f"unreduced: everything, n = 1..3: {unreduced(FULL, 3)} states")
