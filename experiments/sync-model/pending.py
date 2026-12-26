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

    def prefix(self, peer, frames):
        """Number to dispatch now. Zero defers only the first frame.

        The caller owns the writer through the dispatch decision and
        transaction. Recounting models committed deltas and recovery.
        """
        count = self.records - len(peer.pending)
        space = self.octets - sum(peer.kept[k].op.weight for k in peer.pending)
        for i, frame in enumerate(frames):
            if i >= count or frame.op.weight > space:
                if i:
                    return i
                # The next frame has a place outside the persistent cap.
                # Even an ancestor with no direct waiter can be essential.
                # A refusal must still reach the normal copy checks.
                outcome = peer.preview(frame)
                return int(outcome in (Outcome.ADMITTED, Outcome.DUPLICATE, Outcome.REFUSED))
            space -= frame.op.weight
        return len(frames)

    def receive(self, log, frames, slice_frames):
        """One writer visit per yield. Advance on deferral to reach repairs."""
        if slice_frames < 1:
            raise ValueError("empty slice")
        start = 0
        for _ in range(len(frames)):
            part = frames[start:start + slice_frames]
            n = self.prefix(log.peer, part)
            if n:
                batch = part[:n]
                if Outcome.REFUSED in log.commit(*batch):
                    raise Stop("copy refused")
                yield "transaction", tuple(f.op.id for f in batch)
                start += n
            else:
                yield "withheld", part[0].op.id
                start += 1
            if start == len(frames):
                break
