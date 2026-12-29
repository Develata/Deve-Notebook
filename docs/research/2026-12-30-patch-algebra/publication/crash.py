"""Independent row oracle. Only run inside the probe container, never on a real store."""
from collections import Counter
from itertools import permutations
from pathlib import Path
import shutil
import signal
import subprocess

DB = Path("state.redb")
BASE = Path("baseline.redb")
REQUEST = "P/42@v0:g[undo-a,undo-b,undo-move]"
REPLY = "reply P/42:v1:accepted"
BEFORE = dict(a="定理仍成立", b="证明见附录", tree="A-in-B", review="open", head="v0", h0="a,b,move")
AFTER = dict(a="定理成立", b="", tree="roots", review="resolved:g", head="v1", h0="a,b,move",
             h1=REQUEST, input=REQUEST, answer=REPLY.removeprefix("reply "))
LATER = dict(AFTER, a="后来的编辑", head="v2", h2="later")
PARTS = dict(zip(("manifest", "0", "1", "2"), (REQUEST, "undo-a", "undo-b", "undo-move")))


def call(*args):
    return subprocess.check_output(["./probe", *map(str, args)], text=True, timeout=15).strip()


def rows():
    live, stage = {}, {}
    for line in call("inspect").splitlines():
        where, pair = line.split(" ", 1)
        key, value = pair.split("=", 1)
        target = {"live": live, "stage": stage}[where]
        assert key not in target
        target[key] = value
    assert stage.items() <= PARTS.items()
    return live, stage


def reset():
    shutil.copyfile(BASE, DB)


def drive(action, stop=None):
    """Number barriers by occurrence. Child cannot continue without our byte."""
    reset()
    log, replies = [], []
    with subprocess.Popen(["./probe", action], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, bufsize=1) as child:
        try:
            for line in child.stdout:
                if not line.startswith("at "):
                    replies.append(line.strip())
                    continue
                name = line.split()[1]
                log.append(name)
                if stop == (name, log.count(name)):
                    child.kill()
                    assert child.wait(timeout=10) == -signal.SIGKILL
                    break
                child.stdin.write("\n")
                child.stdin.flush()
            else:
                assert child.wait(timeout=10) == 0 and stop is None, (stop, log)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    return log, replies


def verify():
    if not __debug__ or Path.cwd() != Path("/work"):
        raise RuntimeError("the crash probe requires assertions and the isolated container directory")
    assert not BASE.exists() and not DB.exists()
    call("seed")
    assert rows() == (BEFORE, {})
    shutil.copyfile(DB, BASE)
    trace, answers = drive("watch")
    assert answers == [REPLY] and rows() == (AFTER, {})
    assert trace.count("before-sync") == trace.count("after-sync") > 0
    assert trace.count("before-write") == trace.count("after-write") > 0
    print("trace", " ".join(trace))
    seen, results = Counter(), Counter()
    left, right = trace.index("before-commit"), trace.index("committed")
    for i, name in enumerate(trace):
        seen[name] += 1
        log, replies = drive("watch", (name, seen[name]))
        assert log == trace[:i+1], (log, trace)
        current, incoming = rows()
        assert current in (BEFORE, AFTER), (i, current)
        if i <= left:
            assert current == BEFORE
            expected = {}
            for mark, key in zip(("manifest", "first-part", "middle-part", "last-part"),
                                 ("manifest", "2", "0", "1")):
                if mark in log:
                    expected[key] = PARTS[key]
            assert incoming == expected
        if i >= right:
            assert current == AFTER
        if left < i < right and current == AFTER:
            print("already visible on reopen", name, seen[name])
        assert replies == ([REPLY] if name == "ack" else [])
        assert incoming == (PARTS if current == BEFORE else {}) or i < left
        results[current["head"]] += 1
        # Restart with byte-identical intent, not with a recomputed plan.
        assert call("retry") == REPLY and rows() == (AFTER, {})
        assert call("part", 2) == "finished" and rows() == (AFTER, {})
        assert call("clash") == "conflict" and rows() == (AFTER, {})
        call("later")
        assert call("retry") == REPLY and rows() == (LATER, {})
    print("sigkill", len(trace), dict(results), "ack", seen["ack"])
    for point in ("before-write", "before-sync", "after-sync"):
        reset()
        failed = subprocess.run(["./probe", "fault", point], capture_output=True, text=True, timeout=15)
        assert failed.returncode == 86 and not failed.stdout, failed
        assert "unknown:" in failed.stderr
        state = rows()
        assert state in ((BEFORE, PARTS), (AFTER, {}))
        print("unknown", point, state[0]["head"])
        assert call("retry") == REPLY and rows() == (AFTER, {})
    for order in permutations(range(4)):
        reset()
        for i, part in enumerate(order):
            assert call("part", part, "invalid") == "mismatch"
            assert call("part", part) == "staged"
            assert call("part", part) == "duplicate"
            if i < 3:
                assert call("submit") == "incomplete"
                assert rows()[0] == BEFORE
        assert call("clash") == "conflict" and rows() == (BEFORE, PARTS)
        assert call("submit") == REPLY.removeprefix("reply ")
        assert rows() == (AFTER, {})
    print("permutations 24")
    reset()
    for i in range(4):
        call("part", i)
    call("later")
    stale = rows()
    assert call("submit") == "stale" and rows() == stale
    drive("split", ("first-document", 1))
    assert rows() == (dict(BEFORE, a=AFTER["a"]), PARTS)
    _, ACK = drive("early", ("ack", 1))
    assert ACK == [REPLY] and rows() == (BEFORE, PARTS)
    # Two correct reads on either side of publication can still make a torn pair.
    reset()
    a = rows()[0]["a"]
    assert call("retry") == REPLY
    pair = (a, rows()[0]["b"])
    assert pair not in {(r["a"], r["b"]) for r in (BEFORE, AFTER)}
    print("stale refused, detected split, premature answer and unpinned read")


if __name__ == "__main__":
    verify()
