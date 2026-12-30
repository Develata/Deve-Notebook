"""Small state graph for overlapping starts. No IO. Each step is one commit."""
from collections import deque

# Slots 1 and 2 are competing jobs prepared on the same base. 3 can
# return to the same logical text base as 0. All physical slots are fresh.
PARENT = (None, 0, 0, 1)
LOGICAL = ("x", "y", "y", "x")
START = (0, 3, 1)  # head, two validated pages per generation, receipt bitmap


def full(g):
    return 3 << (2 * g)


def moves(state, mutant):
    root, data, replies = state
    for g in range(1, 4):
        if replies & (1 << g):
            # A duplicate returns its frozen result without a state change.
            continue
        present = data & full(g)
        same = root == PARENT[g]
        # Starting a transfer requires a matching base. An already
        # running job can continue staging after another job wins.
        if (same or present) and g > root:
            for i in (0, 1):
                page = 1 << (2*g+i)
                if not data & page:
                    yield f"put{g}.{i}", (root, data | page, replies)
        if mutant == "logical":
            same = LOGICAL[root] == LOGICAL[PARENT[g]]
        if same and (present == full(g) or mutant == "partial" and present):
            yield f"publish{g}", (g, data, replies | (1 << g))
    limit = (data.bit_length()-1)//2 if mutant == "reserved" else root
    for g in range(limit):
        for i in (0, 1):
            page = 1 << (2*g+i)
            if data & page:
                yield f"gc{g}.{i}", (root, data ^ page, replies)
    if mutant == "unsealed" and root:
        # A late different payload invalidates a previously verified page.
        yield "overwrite", (root, data & ~(1 << (2*root)), replies)


def search(mutant=None):
    queue = deque([(START, ())])
    reached, edges, published = {START}, 0, set()
    while queue:
        state, path = queue.popleft()
        root, data, replies = state
        published.add(root)
        if data & full(root) != full(root) or root != replies.bit_length()-1:
            return path
        for label, after in moves(state, mutant):
            edges += 1
            if after not in reached:
                reached.add(after)
                queue.append((after, path+(label,)))
    assert published == {0, 1, 2, 3}
    print("states", len(reached), "edges", edges)
    return None


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    assert search() is None
    for fault in ("reserved", "partial", "logical", "unsealed"):
        example = search(fault)
        assert example
        print(fault, *example)
