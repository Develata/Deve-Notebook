# Search over the cut of a document's history

> **Superseded by D167.** Deleting is local now, see [`local-deletion`](../local-deletion/README.md). Kept as the record of draft 4, in which all devices agreed first.

It checks the rules of draft 4 of `docs/work/5b-cut.md` (in the git history, at `6ef4051f8`). The result is in the [note](../../docs/research/2026-12-28-epoch-model/cut-in-the-ledger.md). Python, standard library only.

```bash
python3 -I experiments/cut-search/by_hand.py
python3 -I experiments/cut-search/search.py all 50 10000000
```

`by_hand.py` ends with 0 if each history holds with all rules and fails without the one. `search.py` prints what it played, and each kind of failure with a seed.
