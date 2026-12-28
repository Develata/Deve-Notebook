# Search over the cut of a document's history

It checks the rules of [`docs/work/5b-cut.md`](../../docs/work/5b-cut.md), draft 4. The result is in the [note](../../docs/research/2026-12-28-epoch-model/cut-in-the-ledger.md). Python, standard library only.

```bash
python3 -I experiments/cut-search/by_hand.py
python3 -I experiments/cut-search/search.py all 50 10000000
```

`by_hand.py` ends with 0 if each history holds with all rules and fails without the one. `search.py` prints what it played, and each kind of failure with a seed.
