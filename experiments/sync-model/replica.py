"""Small B5 abstraction for the sync experiment only.

Each distinct integer denotes one immutable body by its OpId. A signature
is a symbolic result of verification, never a key. The tests model only
well-formed, repository-bound bodies with no stage 9–12 failures. The
one exception to admission after dependencies is version regression.
"""

from collections import defaultdict, deque
from dataclasses import dataclass
from enum import Enum, auto


@dataclass(frozen=True, slots=True)
class Op:
    id: int
    parents: tuple[int, ...] = ()
    auth: tuple[int, ...] = ()
    rules: int = 1
    author: str = "Ada"
    target: str = "text"
    weight: int = 1  # Declared frame bytes for page arithmetic only.
    branch: str = "main"

    def __post_init__(self):
        if (
            self.rules < 1
            or self.weight < 1
            or len(set(self.deps)) != len(self.deps)
            or self.id in self.deps
        ):
            raise ValueError("outside the model domain")

    @property
    def deps(self):
        return self.parents + self.auth


@dataclass(frozen=True, slots=True)
class Copy:
    op: Op
    signature: int = 1  # Positive names distinguish verified signatures, 0 is bad.


class Outcome(Enum):
    REFUSED = auto()  # Copy only.
    DUPLICATE = auto()  # Same body, old state and signature kept.
    PARKED = auto()
    REJECTED = auto()
    ADMITTED = auto()


class Replica:
    """A model of committed records. One put is one durable delivery."""

    def __init__(self, versions=(1,), repo="r"):
        self.repo = repo
        self.versions = frozenset(versions)
        self.incarnation = object()
        self.kept: dict[int, Copy] = {}
        self.state: dict[int, Outcome] = {}
        self.heights: dict[int, int] = {}
        self._dependents = defaultdict(set)
        self.tips = defaultdict(set)
        self.pending = set()  # All non-admitted records, including rejections.

    def _admit(self, body):
        self.heights[body.id] = 1 + max((self.heights[d] for d in body.deps), default=-1)
        self.pending.remove(body.id)
        # Raw S1 heads over all branches. The repository has no such table.
        # There use a cover by same-target direct edges of either kind.
        tips = self.tips[body.target]
        tips.add(body.id)
        if body.target == "repo":
            tips.difference_update(body.deps)
        else:
            for d in body.parents:
                if self.kept[d].op.branch == body.branch:
                    tips.discard(d)

    def _copy_result(self, frame):
        """A copy refusal, a duplicate, or a new body to judge."""
        op = frame.op
        if op.rules not in self.versions or frame.signature <= 0:
            return Outcome.REFUSED
        if op.id in self.kept:
            if self.kept[op.id].op != op:
                raise ValueError("two symbolic bodies share a name")
            return Outcome.DUPLICATE
        return None

    def _judge(self, body):
        if any(self.state.get(d) == Outcome.REJECTED for d in body.deps):
            return Outcome.REJECTED
        if any(d not in self.heights for d in body.deps):
            return Outcome.PARKED
        if any(self.kept[d].op.rules > body.rules for d in body.deps):
            return Outcome.REJECTED
        return Outcome.ADMITTED

    def put(self, frame: Copy, *, quota=None) -> Outcome | None:
        """None reports no room to the slice, without a delivery."""
        if (result := self._copy_result(frame)) is not None:
            return result
        op = frame.op
        first = self._judge(op)
        if first != Outcome.ADMITTED and quota is not None and not quota.fits(self, frame):
            return None
        self.kept[op.id] = frame
        self.pending.add(op.id)
        for dep in op.deps:
            self._dependents[dep].add(op.id)
        queue = deque([op.id])
        while queue:
            key = queue.popleft()
            if self.state.get(key) in (Outcome.ADMITTED, Outcome.REJECTED):
                continue
            body = self.kept[key].op
            state = first if key == op.id else self._judge(body)
            if state == Outcome.ADMITTED:
                self._admit(body)
            self.state[key] = state
            if state != Outcome.PARKED:
                queue.extend(self._dependents[key])
        return self.state[op.id]

    def heads(self) -> set[int]:
        """Maximal admitted ops in L, including all DAGs and both edge kinds."""
        result = set(self.heights)
        for key in self.heights:
            result.difference_update(self.kept[key].op.deps)
        return result

    def missing(self) -> set[int]:
        return {
            dep
            for key, state in self.state.items()
            if state == Outcome.PARKED
            for dep in self.kept[key].op.deps
            if dep not in self.kept
        }

    def upgrade(self, versions):
        versions = frozenset(versions)
        if not self.versions.issubset(versions):
            raise ValueError("only adding support is modelled")
        self.versions = versions

    def reopen(self, committed=None):
        """Recover from durable originals alone, possibly an older prefix."""
        frames = list(self.kept.values()) if committed is None else list(committed)
        new = Replica(self.versions, self.repo)
        for frame in frames:
            if new.put(frame) in (Outcome.DUPLICATE, Outcome.REFUSED):
                raise ValueError("not a committed original")
        self.incarnation = new.incarnation
        self.kept, self.state = new.kept, new.state
        self.heights, self._dependents = new.heights, new._dependents
        self.tips, self.pending = new.tips, new.pending
