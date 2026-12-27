"""Quota on committed pending_frames, including terminal rejections."""

from dataclasses import dataclass

from exchange import Stop
from replica import Outcome


@dataclass(frozen=True, slots=True)
class Pending:
    records: int = 1024
    octets: int = 32 << 20

    def __post_init__(self):
        if min(self.records, self.octets) < 0:
            raise ValueError("negative quota")

    def fits(self, peer, frame):
        # Recount inside the slice so earlier wake-ups immediately free space.
        return (len(peer.pending) < self.records and
                sum(peer.kept[k].op.weight for k in peer.pending) + frame.op.weight <= self.octets)

    def receive(self, log, frames, slice_frames):
        """One transaction per slice. Report its holes after the visit."""
        if slice_frames < 1:
            raise ValueError("empty slice")
        for start in range(0, len(frames), slice_frames):
            batch = frames[start:start + slice_frames]
            outcomes = log.commit(*batch, quota=self)
            if Outcome.REFUSED in outcomes:
                raise Stop("copy refused")
            stored, holes = [], []
            for frame, result in zip(batch, outcomes, strict=True):
                (holes if result is None else stored).append(frame.op.id)
            yield "transaction", tuple(stored)
            for key in holes:
                yield "withheld", key
