# Checking the catch-up proposal

This experiment exercises the [unsigned Phase 5 draft](../../docs/work/5-sync.md).
Run from this directory with the Python standard library. The recorded
run used Python 3.13. No workspace crate, service or trace is needed.

~~~sh
python3 -B -m unittest -v
~~~

## Model boundary

- [replica.py](replica.py) models a fixed repository, durable arrivals
  and the B5 fixpoint for missing dependencies, recorded rejections
  and version regression. The tests name bodies with distinct symbols
  for distinct content, including any payload not represented here.
  A v1 per-DAG `seq` records a local admission position. The model
  omits it and does not infer order between replicas from it. It also
  abstracts over DAG and branch partitions. Competing siblings can share
  the same author and dependencies. Positive signature labels mean verified
  copies of a particular body. Zero denotes an invalid copy.
- [exchange.py](exchange.py) freezes the sender's admitted cut. Only
  advertisement, gap answers, page offers, requests and replies pass
  between the sides. They are Python values. An attempt is identified
  by object identity. This assumes authenticated binding and detects
  stale replies in the model only. Memory holds the whole cut for
  enumeration. A request for a direct page stands for the sender's own
  choice to put IDs and bodies in one message.
- Each successful delivery of a new original commits separately.
  A simulated reopen replays the retained originals, possibly from an
  earlier prefix, replacing the local epoch. This checks cursor loss
  only. The product must restore the recorded state, including holds,
  without recomputing it. Numeric rules 2 and 3
  stand for hypothetical decoders. These examples assume all other
  static and contextual checks pass and there is room for every op.
  Abstract edge patterns include graphs with no corresponding v1
  payload. No claim about a wire encoding, signatures, disk, real
  limits, hold policy, or elapsed time follows.

## Checks on 2026-12-26

[Traces](test_traces.py) and [enumerations](test_finite.py) ran 29
tests. The small graph checks compute the expected sets directly
from the topologically ordered input edge matrix.

- With four operations in a chosen topological order, each of six
  possible edges is absent, a parent or an auth dependency. Cross
  all 729 graphs with 16 initial record sets, including parked
  records, and 16 Bloom answer vectors, using rules 1 and page
  limits of two items and four weight units. For these 186,624 cases
  compare the final admitted set and exact L heads. When the hints
  cover all known records, also require exactly the missing bodies.
- With three operations and rules 1, 2 and 3, assign labels monotone
  along dependencies. Grouped by edge count, the numbers of labelled
  graphs are 27, 108, 152 and 80. Cross with all eight version
  subsets for 2,936 cases. Check the offered subset, order, fixpoint
  and heads. Upgrade on the same receiver, then check full admission.
- For all 362 other labelled three-vertex graphs, cross every subset
  of records with all its arrival orders (1 + 3 + 6 + 6). In 5,792
  cases compare each state with a transitive-closure oracle. A
  regression in a complete past rejects its recorded descendants
  along recorded edges. Check that the exchange offers just admitted
  originals to a fresh peer supporting all three rules.
- Check every cut in one three-original response. Simulate a longer
  chain of 16,385 frames, charging each 1,024 bytes. With 173 items
  and 127 KiB per page, disconnect after 90 pages and 11 more
  records. The remaining transfer contains exactly the suffix. With
  101 items and the same byte limit, expect 162 full pages and a
  final 23 frames. These numbers are fixture parameters. No payload
  bytes cross a network.
- Check direct links and a relay, in-flight appends, stale replies,
  two senders, sender and receiver recovery, incompatible versions
  and a relay that cannot admit a dependency.
- In isolated copies, 20 intentional changes each turned the relevant
  test red. They suppressed closure under a newer head, confused
  parked with admitted, dropped repository heads or auth edges,
  accepted a short head stream, trusted Bloom positives, ignored
  promised gaps, resumed across receiver recovery, accepted an old
  attempt, advanced on a lost final reply, broke the page or single
  item bound, replaced the first signature, stored an unsupported
  version, skipped parked wake-up, accepted reordered requests, kept
  an invalid attempt live, dropped the item cap, allowed a version
  regression or ignored a rejected dependency. The original files
  passed before and after.

The actual host, network, fault and adoption tests remain due in Phase 5.
