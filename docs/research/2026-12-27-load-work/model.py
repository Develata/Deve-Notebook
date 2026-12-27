"""Count the baseline D114 work in logical units. No I/O, timing or signing.

Integer bit sets speed the checker up. Model costs count Rust operations
or the specified candidate's word operations, never Python instructions.
"""
from bisect import bisect_left, insort
from collections import Counter, defaultdict
from heapq import heappop, heappush


def bits(mask):
    while mask:
        bit = mask & -mask
        yield bit.bit_length() - 1
        mask ^= bit


def mask_of(items):
    return sum(1 << i for i in items)


def prefix(i):
    return (1 << i) - 1


class Graph:
    def __init__(self, events):
        self.events = events
        self.n = len(events)
        self.edges = sum(len(e.parents) for e in events)
        self.targets = sum(len(e.targets) for e in events)
        self.critical = []
        self.frontier_work = 0
        self.ts = []
        self.past = []
        self.controls = 0
        self.cover = {}  # reference primary masks by undo
        self.lists = {}  # reference cover or revert targets
        self.low = []
        self.keys = defaultdict(list)
        self.active_cache = {}
        assert len({e.oid for e in events}) == self.n
        heads = set()
        stack = [(0, ())]
        for i, e in enumerate(events):
            assert all(0 <= p < i for p in e.parents)
            self.ts.append((1 + max((self.ts[p][0] for p in e.parents), default=0), e.oid))
            past = 0
            for p in e.parents:
                past |= self.past[p] | (1 << p)
            self.past.append(past)
            if e.kind == "U":
                # Independent definition by DFS, without the candidate index.
                seen = set()
                pending = list(e.parents)
                while pending:
                    v = pending.pop()
                    if v not in seen:
                        seen.add(v)
                        pending.extend(events[v].parents)
                assert mask_of(seen) == past
                cover = mask_of(v for v in seen
                                if events[v].kind in "ID" and events[v].key == e.key)
                assert cover
                self.cover[i] = self.lists[i] = cover
            elif e.kind == "R":
                ids = tuple(events[t].oid for t in e.targets)
                assert ids and ids == tuple(sorted(set(ids)))
                self.lists[i] = mask_of(e.targets)
                assert self.lists[i] & ~(past & self.controls) == 0
            else:
                assert e.kind == "I" or (e.kind == "D" and e.parents == (0,))
                self.keys[e.key].append(i)
            if i in self.lists:
                self.controls |= 1 << i
                self.low.append(min(self.low[t] for t in bits(self.lists[i])))
            else:
                self.low.append(i if e.kind == "I" else 0)
            # EgWalkerText::latest_critical, checked against prefix inclusion.
            high = max(e.parents, default=-1)
            while True:
                k, frontier = stack[-1]
                keep = high >= k or all(j in e.parents for j in frontier)
                assert keep == (prefix(k) & ~past == 0)
                if keep:
                    break
                stack.pop()
            self.critical.append(k)
            self.frontier_work += len(heads)
            heads.difference_update(e.parents)
            heads.add(i)
            self.frontier_work += len(heads)
            stack.append((i+1, tuple(heads)))
        self.c = sum(a.bit_count() for a in self.cover.values())

    def state(self, version):
        """v1 reverse-topological definition. Absent primaries have zero counts."""
        ctrls = version & self.controls
        if ctrls not in self.active_cache:
            disabled = effective = undone = 0
            todo = ctrls
            while todo:
                v = todo.bit_length() - 1
                todo ^= 1 << v
                if not (disabled >> v) & 1:
                    effective |= 1 << v
                    if v in self.cover:
                        undone |= self.cover[v]
                    else:
                        disabled |= self.lists[v]
            self.active_cache[ctrls] = effective, undone
        return self.active_cache[ctrls]

    def counts(self, version):
        counts = Counter()
        for v in bits(self.state(version)[0]):
            counts.update(bits(self.lists[v]))
        return counts

    def stable(self):
        """Compare by immutable IDs across deliveries."""
        effective, hidden = self.state(prefix(self.n))
        ids = lambda m: tuple(sorted(self.events[t].oid for t in bits(m)))
        return (ids(effective), ids(hidden),
                sorted((self.events[u].oid, ids(mask)) for u, mask in self.cover.items()))


class Covers:
    """Model selection and actual stored forms, including late insertions."""
    def __init__(self, graph, text, limit=None):
        self.g, self.text = graph, text
        self.limit = (64 if text else 8) if limit is None else limit
        self.cost = Counter()
        self.forms = {}
        self.moves = defaultdict(list)
        self.order = list(range(graph.n)) if text else graph.ts
        self.position = {}
        self.recovery = {}
        newest = {}
        shared = {}
        listers = defaultdict(list)
        for i, e in enumerate(graph.events):
            floor = graph.critical[i] if text else 0
            if e.kind in "ID":
                key = self.moves[e.key]
                index = bisect_left(key, self.order[i], key=self.order.__getitem__)
                self.cost["move_shifts"] += len(key) - index
                key.insert(index, i)
                if text:
                    self.position[i] = index
                continue
            if e.kind == "R":
                self.cost["revert_q"] += sum(t >= floor for t in e.targets)
                if not text:
                    for t in e.targets:
                        self.cost["reverse_shifts"] += len(listers[t])-bisect_left(listers[t], e.oid)
                        insort(listers[t], e.oid)
                continue
            key = self.moves[e.key]
            last = newest.get(e.key)
            q, inherited = 0, ()
            if last is not None:
                q += int(last not in e.parents and last >= floor)
                if graph.past[i] >> last & 1:
                    inherited = self.at_hand(last)
            if last is None or self.order[last] < self.order[i]:
                newest[e.key] = i
            known = set(inherited)
            assert known.issubset(bits(graph.cover[i]))
            passed = []
            for j in key:
                if j not in known and j >= floor:
                    q += 1
                    if not (graph.past[i] >> j) & 1:
                        continue
                passed.append(j)
            found = mask_of(passed)
            assert found == graph.cover[i]
            # Sharing across different arrivals of logically identical parents.
            group = e.key, e.parents
            if group not in shared:
                shared[group] = found
                self.cost["shared_q"] += q
                self.cost["shared_pairs"] += len(passed)
            assert shared[group] == found
            self.cost["undo_q"] += q
            self.cost["intent"] += len(key) - (0 if text or not inherited or self.forms[last][2]
                                                  else len(inherited))
            stored = len(passed) <= self.limit or (text and len(passed) <= 2)
            self.forms[i] = (len(passed), passed if stored else (passed[0], passed[-1]), stored)
            self.cost["cover_bytes"] += ((4 if text else 32)*len(passed) if stored
                                          else 8 if text else 96)
        self.cost["q"] = self.cost["undo_q"] + self.cost["revert_q"]
        self.cost["shared_q"] += self.cost["revert_q"]
        self.cost["groups"] = len(shared)
        for i in self.forms:
            # Later arrivals cannot change an old text chain or walk.
            self.recovery[i] = self.recover(i)
        if not text:
            self.settle()

    def at_hand(self, i):
        n, data, stored = self.forms[i]
        if stored:
            return data
        key = self.moves[self.g.events[i].key]
        if self.text:
            self.cost["inherit_chain"] += min(n+1, self.position[data[-1]]+1)
        return key[:n] if key[n-1] == data[-1] else ()

    def recover(self, u):
        """Returns stack pops, intent items examined and a complete-prefix flag."""
        g = self.g
        size, data, stored = self.forms[u]
        key = self.moves[g.events[u].key]
        if stored:
            assert mask_of(data) == g.cover[u]
            return 0, size, False
        oldest, newest = data
        if key[size-1] == newest:
            assert mask_of(key[:size]) == g.cover[u]
            return 0, size if self.text else 0, True
        level = (lambda i: i) if self.text else (lambda i: g.ts[i][0])
        floor = level(oldest)
        stack = list(g.events[u].parents)
        seen = set()
        pops = 0
        while stack:
            p = stack.pop()
            if self.text and p < floor:
                continue
            pops += 1
            if level(p) >= floor and p not in seen:
                seen.add(p)
                if self.text or level(p) > floor:
                    stack.extend(g.events[p].parents)
        end = bisect_left(key, self.order[newest], key=self.order.__getitem__) + 1
        start = self.position[oldest] if self.text else 0
        recovered = mask_of(t for t in key[start:end] if t in seen)
        assert recovered == g.cover[u] and recovered.bit_count() == size
        return pops, end-start + (size+1 if self.text else 0), False

    def settle(self):
        """Reverse listers then prefix-end sweep. Check numerical counts too."""
        active = set()
        listers = defaultdict(list)
        ends = {}
        counts = Counter()
        g = self.g
        for i in sorted(g.lists, key=g.ts.__getitem__, reverse=True):
            e = g.events[i]
            if any(t in active for t in listers[i]):
                continue
            active.add(i)
            if e.kind == "R":
                for t in e.targets:
                    listers[t].append(i)
            else:
                pops, scans, complete = self.recovery[i]
                self.cost.update(visits=pops, scans=scans)
                if complete:
                    if e.key not in ends:
                        ends[e.key] = [0]*len(self.moves[e.key])
                    ends[e.key][self.forms[i][0]-1] += 1
                else:
                    counts.update(bits(g.cover[i]))
        for key, delta in ends.items():
            n = 0
            for i, d in reversed(list(enumerate(delta))):
                n += d
                counts[self.moves[key][i]] += n
            self.cost["sweep"] += len(delta)
        assert mask_of(active) == g.state(prefix(g.n))[0]
        assert counts == Counter({i: n for i, n in g.counts(prefix(g.n)).items() if i not in g.lists})


def cascade(g, version, root, once):
    """Literal heap algorithm, checked separately from the XOR cost shortcut."""
    on = not (version >> root & 1)
    counts = g.counts(version)
    assert counts[root] == 0
    before, work = {}, []
    changed = peak = pushes = 0

    def contribute(i, add):
        nonlocal peak, pushes, changed
        assert not (changed >> i & 1)
        changed |= 1 << i
        for t in bits(g.lists[i]):
            old = counts[t]
            counts[t] += 1 if add else -1
            assert counts[t] >= 0
            if i not in g.cover:
                if not once or t not in before:
                    heappush(work, -t)
                    pushes += 1
                    peak = max(peak, len(work))
                before.setdefault(t, old == 0)

    contribute(root, on)
    while work:
        t = -heappop(work)
        while work and work[0] == -t:
            heappop(work)
        now = counts[t] == 0
        if now != before[t]:
            contribute(t, now)
    new = version ^ (1 << root)
    assert counts == g.counts(new)
    assert changed == g.state(version)[0] ^ g.state(new)[0]
    return changed, pushes, peak


class Text:
    """Replay the critical stack, retained walker, exact diffs and cascades.

    Cache cost vectors for repeated identical subcomputations of this checker.
    Add them with full multiplicity, including all reads in rebuilds.
    """
    def __init__(self, covers, audit=False):
        self.covers = covers
        self.g = g = covers.g
        self.cost = cost = covers.cost
        self.diff_cache, self.change_cache = {}, {}
        self.audit = audit
        self.audited = set()
        stack = [0]
        walker = retained = None  # (base, prepare frontier)
        heads = set()
        for i, e in enumerate(g.events):
            k = g.critical[i]
            while stack[-1] > k:
                stack.pop()
            assert stack[-1] == k
            control = i in g.lists
            if not control and k == i:
                cost["fast"] += 1
            else:
                low = g.low[i] if control else i
                if walker is None or walker[0] > min(k, low):
                    if control and retained and retained[0] <= min(k, low):
                        walker = retained
                    else:
                        # Largest surviving prefix safe for every later control.
                        floor = low
                        j = i
                        for base in reversed(stack):
                            while j > base:
                                j -= 1
                                if j in g.lists:
                                    floor = min(floor, g.low[j])
                            if base <= floor:
                                break
                        walker = (base, ())
                        cost.update(rebuilds=1, replayed=i-base)
                        for j in range(base, i):
                            walker = self.apply(walker, j, False)
                walker = self.apply(walker, i, True)
            heads.difference_update(e.parents)
            heads.add(i)
            stack.append(i+1)
            retained = None
            if len(heads) == 1 and walker is not None:
                cost["clears"] += 1
                if control:
                    retained = walker
                walker = None
        cost["frontier"] = g.frontier_work

    def apply(self, walker, i, fresh):
        base, old = walker
        parents = self.g.events[i].parents
        key = base, old, parents
        if key not in self.diff_cache:
            self.diff_cache[key] = self.move(base, old, parents)
        self.cost.update(self.diff_cache[key])
        if i in self.g.lists:
            if fresh:
                self.turn(prefix(i), i, True, self.cost, effect=True)
            self.turn(self.g.past[i], i, fresh, self.cost)
        return base, (i,)

    def move(self, base, old, parents):
        g = self.g
        cost = Counter(moves=1)
        heap = []
        pending = 0

        def push(i, side):
            nonlocal pending
            if i >= base:
                heappush(heap, (-i, -side))
                pending += side != 3

        def version(tips):
            v = prefix(base)
            for p in tips:
                v |= g.past[p] | (1 << p)
            return v

        for i in old:
            push(i, 1)
        for i in parents:
            push(i, 2)
        retreat, advance = [], []
        while pending:
            i = -heap[0][0]
            flags = 0
            while heap and heap[0][0] == -i:
                side = -heappop(heap)[1]
                cost["diff_pops"] += 1
                pending -= side != 3
                flags |= side
            if flags == 1:
                retreat.append(i)
            elif flags == 2:
                advance.append(i)
            for p in g.events[i].parents:
                push(p, flags)
        v, target = version(old), version(parents)
        assert mask_of(retreat) == v & ~target and mask_of(advance) == target & ~v
        cost.update(retreats=len(retreat), advances=len(advance))
        for i in retreat + advance[::-1]:
            if i in g.lists:
                self.turn(v, i, False, cost)
            v ^= 1 << i
        assert v == target
        return cost

    def turn(self, version, root, fresh, cost, effect=False):
        g = self.g
        a, old = g.state(version)
        b, new = g.state(version ^ (1 << root))
        changed = a ^ b
        assert changed >> root & 1
        if self.audit and (version, root) not in self.audited:
            self.audited.add((version, root))
            either = [cascade(g, version, root, once) for once in (False, True)]
            assert either[0][0] == either[1][0] == changed
            assert either[1][1] <= either[0][1] and either[1][2] <= either[0][2]
        # A max-heap settles lower indices after all their listers. Exactly
        # the controls whose effectiveness differs contribute their lists.
        if changed not in self.change_cache:
            total = Counter()
            for t in bits(changed):
                total["entries"] += g.lists[t].bit_count()
                if t in g.cover:
                    pops, scanned, _ = self.covers.recovery[t]
                    total.update(reads=1, visits=pops, scans=scanned)
            self.change_cache[changed] = total
        cost.update(self.change_cache[changed])
        if fresh and root in g.cover:
            pops, scanned, _ = self.covers.recovery[root]
            cost.subtract(dict(reads=1, visits=pops, scans=scanned))
        cost["effect_flips" if effect else "prep_flips"] += (old ^ new).bit_count()
        cost["propagations"] += 1


def disjoint(g, us, primary, active, cost):
    """Try a shared union expression per key. Masks audit the circuit only.

    On overlapping spans with different pointers the caller has the general
    chain sweep. Leave no partial answer. A node is either a primary leaf or
    a sum of two children with disjoint ID sets, certified by delivery rank.
    """
    nodes, slots, masks = [], [], []

    def put(lo, hi, children, mask):
        nodes.append((lo, hi, children))
        masks.append(mask)
        return len(nodes)-1

    chosen = set(primary)
    for i, e in enumerate(g.events):
        cost["tested"] += 1 + len(e.parents)
        root = None
        for p in e.parents:
            t = slots[p]
            if t is None or t == root:
                continue
            if root is None:
                root = t
                continue
            a, b, _ = nodes[root]
            x, y, _ = nodes[t]
            if not (b < x or y < a):
                cost["fallback"] += 1
                return
            root = put(min(a, x), max(b, y), (root, t), masks[root] | masks[t])
        if i in chosen:
            t = put(i, i, (), 1 << i)
            if root is None:
                root = t
            else:
                root = put(nodes[root][0], i, (root, t), masks[root] | masks[t])
        slots.append(root)
    weights = [0]*len(nodes)
    for u in us:
        assert masks[slots[u]] == g.cover[u]
        weights[slots[u]] += (active >> u) & 1
    want = g.counts(prefix(g.n))
    for t in reversed(range(len(nodes))):
        i, _, children = nodes[t]
        if children:
            for child in children:
                weights[child] += weights[t]
        else:
            assert weights[t] == want[i]
    cost["nodes"] += len(nodes)
    cost["certified"] += len(us)


def alternatives(g):
    """Full set sweep, largest single parent plus differences, chain columns.

    Costs include every vertex and edge of each sweep. The checker expands
    columns and patches for comparison. A summary consumer need not do so.
    """
    cost = Counter()
    active, _ = g.state(prefix(g.n))
    by_key = defaultdict(list)
    for u in g.cover:
        by_key[g.events[u].key].append(u)
    for key, us in by_key.items():
        primary = g.keys[key]
        disjoint(g, us, primary, active, cost)
        # Dense local coordinates, with one bit per primary of this key.
        pos = {op: k for k, op in enumerate(primary)}
        words = (len(primary)+63)//64
        cost["word_ops"] += words * (g.n + g.edges)
        cost["word_peak"] = max(cost["word_peak"], words * g.n)
        sweep, patches = [], []
        for i, e in enumerate(g.events):
            mask = (1 << pos[i]) if i in pos else 0
            for p in e.parents:
                mask |= sweep[p]
            sweep.append(mask)
            best = max(e.parents, key=lambda p: sweep[p].bit_count(), default=None)
            extra = mask & ~(sweep[best] if best is not None else 0)
            patches.append((best, extra))
            cost["additions"] += extra.bit_count()
        for u in us:
            i, patch = u, 0
            while i is not None:
                i, add = patches[i]
                patch |= add
                cost["patch_steps"] += 1 + add.bit_count()
            single = g.cover[u]
            assert mask_of(primary[x] for x in bits(sweep[u])) == single
            assert mask_of(primary[x] for x in bits(patch)) == single

        # Greedy disjoint paths over same-key direct edges. Any certified
        # chains would do. Stream just one rank column over the entire graph.
        paths, tails = [], {}
        for i in primary:
            p = next((p for p in g.events[i].parents if p in tails), None)
            if p is None:
                path = []
                paths.append(path)
            else:
                path = tails.pop(p)
            path.append(i)
            tails[i] = path
        cost["chains"] += len(paths)
        answers = dict.fromkeys(us, 0)
        counts = Counter()
        for path in paths:
            column = [0]*g.n
            prefixes = [0]
            for r, v in enumerate(path, start=1):
                column[v] = r
                prefixes.append(prefixes[-1] | (1 << v))
            for i, e in enumerate(g.events):
                for p in e.parents:
                    column[i] = max(column[i], column[p])
            ends = [0]*(len(path)+1)
            for u in us:
                cut = column[u]
                answers[u] |= prefixes[cut]
                if active >> u & 1:
                    ends[cut] += 1
            count = 0
            for j in range(len(path), 0, -1):
                count += ends[j]
                counts[path[j-1]] = count
        assert all(answers[u] == g.cover[u] for u in us)
        want = g.counts(prefix(g.n))
        assert all(counts[v] == want[v] for v in primary)
    cost["column_ops"] = cost["chains"] * (g.n + g.edges)
    return cost
