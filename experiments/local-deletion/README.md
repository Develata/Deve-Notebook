# Search over local deletion of old history

It checks the rules of [`docs/work/5b-cut.md`](../../docs/work/5b-cut.md), §§2 to 4. The result is in the [note](../../docs/research/2026-12-28-epoch-model/local-deletion.md). Python, standard library only.

```bash
python3 -I experiments/local-deletion/search.py all 55 50000000
```

The first argument is `all`, or the rule to leave out: `wait`, `safe`, `compare` or `grants`. Then seconds, and the first seed. It prints what it played, and each kind of failure with a seed. It ends with 0 if nothing failed.
