# Guest input checks

Build from the checkout with `sh scripts/desktop-vm/build.sh`. This compiles the binaries and tests the archive and case validation. It launches no window. Use only the dedicated clone with an unlocked console. Select Simplified Pinyin in that guest. Keep the following command running in its own Terminal.app window.

```sh
tart run --no-clipboard --no-audio deve-probe
```

In another Terminal.app window run `python3 -I scripts/desktop-vm/run.py check`. Resolve any missing guest permissions there. Run `python3 -I scripts/desktop-vm/run.py all` and leave the guest alone. Only if posted keys do not reach Pinyin, use `python3 -I scripts/desktop-vm/run.py hand`. Follow each prompt in the guest and acknowledge it in Terminal. For the picker case have the guest Character Viewer ready beforehand.

Select ABC in the guest and run `python3 -I scripts/desktop-vm/run.py accent`. Check the screenshot and the actual replacement, since a held key alone proves nothing. Stop with `tart stop deve-probe`. Keep failed receipts too. A run creates an isolated disposable repository, with a fresh root passphrase and a local recovery card that never leaves the clone. Never use the guest account for real notes.

Each run prints its directory under the common Git directory's `deve/evidence/desktop-vm`. Inspect the call order, marked range and selection over existing text, requests for surrounding text and UTF-16 replacements, changes before, after and inside, and callbacks after cancel, pause, focus switch or quit. Compare both clients and the final checkout. In particular check whether the input method notices the context switch and whether the first input at a new target can be a stale commit. Click and switch cases act on the third nonempty mark. Pause simulates loss of write access. The guest driver checks the configured source before posting.

Replay one downloaded file with `DEVE_REPLAY=/path/to/trace.jsonl cargo test --locked -p deve --test desktop_app made_input_traces`. This also checks the synthetic cases in `apps/deve/tests/desktop_app/made`. Do not count them as evidence of an input method. A person still needs to try the ordinary build with their own input method.
