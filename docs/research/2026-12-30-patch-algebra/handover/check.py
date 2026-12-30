"""Run in the isolated probe container."""
from collections import Counter
from pathlib import Path
import shutil
import subprocess
import sys

from interrupt import DB, BASE, STABLE, kill_at, call, cmd

REQUEST = "D35/undo35/restore-at-12"
ANSWER = "v2/restored/review-needs-ADOPT"
SLOTS = {"A": 64, "B": 64, "C": 66}
SAMPLES = []


def memory():
    # Synchronous samples at file-copy and database-reopen boundaries,
    # not peaks of the individual categories.
    root = Path("/sys/fs/cgroup")
    current = int((root / "memory.current").read_text())
    stats = dict(line.split() for line in (root / "memory.stat").read_text().splitlines())
    SAMPLES.append((current, int(stats["anon"]), int(stats["file"])))


def status():
    lines = call("inspect").splitlines()
    result = dict(line.split(" ", 1) for line in lines)
    assert len(result) == len(lines)
    return result


def wanted(plan, first=34, next_count=0, done=False, append="none"):
    v = {"active": plan if done else "D35", "attempt": plan,
         "draft": "草稿", "append": append, "old-request": "v0",
         "pending": "none" if done else REQUEST, "rows": f"62-{first}-{next_count}"}
    if done:
        v.update(request=REQUEST, result=ANSWER, review="12/requires-ADOPT")
    return v


def body(done, append=False):
    # Direct reconstruction at D35 or Undo(D35) from the uncut source.
    # The final two middle chunks always belong to 34, never to 5.
    with subprocess.Popen(cmd("dump"), stdout=subprocess.PIPE) as p:
        for i in range(64):
            if not done and i in (8, 9):
                continue
            insertion, half = divmod(i, 2)
            op = 34 if insertion == 4 else insertion + 1
            offset = half * 98304
            payload = (chr(33+i) + "甲🦀" + "a甲🦀"*32767).encode()
            expected = bytes([23, 17, 1, op, 13, 22]) + offset.to_bytes(4, "little") + payload
            assert p.stdout.read(len(expected)) == expected, i
        assert p.stdout.read() == (b"!" if append else b"")
        assert p.wait(timeout=20) == 0


def transfer(plan, lo=0, hi=None, mode="normal"):
    line = call("stage", plan, lo, hi or SLOTS[plan], mode)
    tag, *numbers = line.split()
    assert tag == "transfer", line
    return tuple(map(int, numbers))


def prepare(plan, n=32):
    call("seed", plan)
    assert transfer("A", hi=n)[:3] == (0, n, 0)
    assert call("facts", "A", "all") == "recorded"
    assert status() == wanted("A", first=n+2)
    assert call("publish", "none", "normal") == ("missing-data" if n<64 else "different-window")
    Path("A").rename("offline")
    body(False)


def reopen_old_connection():
    # Reconnecting A must not revive the retired session, even for a
    # packet with bytes that the new source happens to share.
    Path("offline").rename("A")
    assert call("stage", "A", 0, 1, "normal") == "stale"
    assert call("stage", "A", 55, 56, "normal") == "stale"
    assert call("facts", "A", "all") == "stale"
    Path("A").rename("offline")


def reuse():
    for plan, n, expected in [("B", 32, 32), ("C", 32, 30), ("C", 64, 62)]:
        prepare(plan, n)
        assert call("switch", plan) == "pinned"
        assert call("switch", "B" if plan == "C" else "C") == "conflict"
        reopen_old_connection()
        saved, reads, durable, groups = transfer(plan)
        assert (saved, reads, durable) == (expected, SLOTS[plan]-expected, 0)
        assert groups == 22
        assert transfer(plan) == (0, 0, SLOTS[plan], 0)
        assert call("publish", "none", "normal") == "missing-proof"
        assert call("facts", plan, "no-seen") == "recorded"
        assert call("publish", "none", "normal") == "missing-window"
        assert call("facts", plan, "all") == "recorded"
        call("edit", "append")
        assert call("publish", "none", "normal") == "stale-root"
        assert status() == wanted(plan, n+2, SLOTS[plan]+2, append="!")
        call("edit", "purge")
        assert call("publish", "!", "normal") == "reply "+ANSWER
        assert call("publish", "none", "normal") == "reply "+ANSWER
        assert call("publish", "!", "conflict") == "conflict"
        assert status() == wanted(plan, 0, SLOTS[plan]+2, True, "!")
        body(True, True)
        print("reuse", plan, "cached", n, "accepted", saved, "read", reads, "groups", groups)
        for path in (DB, Path("offline"), Path(plan)):
            path.unlink()


def faults():
    prepare("C")
    call("edit", "cache")
    assert call("switch", "C") == "pinned"
    assert transfer("C") == (29, 37, 0, 22)
    assert call("facts", "C", "all") == "recorded"
    shutil.copyfile(DB, BASE)
    cases = {name: "wrong-data" for name in
             ("origin", "repo", "doc", "rules", "author", "offset", "grant", "value", "role")}
    cases.update(suffix="wrong-proof", window="different-window", bit="wrong-window",
                 short="different-window", local="mismatch-D35")
    for change, reason in cases.items():
        shutil.copyfile(BASE, DB)
        call("edit", change)
        assert call("publish", "none", "normal") == reason, change
        if change != "local":
            assert status() == wanted("C", next_count=68)
        else:
            bad = subprocess.run(cmd("inspect"), capture_output=True, timeout=20)
            assert bad.returncode and b"mixed version" in bad.stderr
    shutil.copyfile(BASE, DB)
    assert call("publish", "none", "normal") == "reply "+ANSWER
    body(True)
    print("controls", len(cases), "cache accepted 29, read 37")


def matrix(action, old, new, answer):
    assert status() == old
    shutil.copyfile(DB, BASE)
    trace, replies = kill_at(action)
    assert replies == [answer] and status() == new
    assert trace.count("before-write") and trace.count("after-sync") == 1
    print("trace", action[0], *trace)
    outcomes = Counter()
    for index, name in enumerate(trace):
        shutil.copyfile(BASE, DB)
        labels, replies = kill_at(action, index, power=True)
        memory()
        assert labels == trace[:index+1]
        assert replies == ([answer] if name == "ack" else [])
        for mode in ("kill", "synced"):
            if mode == "synced":
                shutil.copyfile(STABLE, DB)
            got = status()
            memory()
            assert got in (old, new), (index, got)
            if mode == "synced":
                assert got == (new if "after-sync" in labels else old)
            if "committed" in labels or replies:
                assert got == new
            if "committing" not in labels:
                assert got == old
            outcomes[mode, "new" if got == new else "old"] += 1
            assert call(*action) == answer and status() == new
    print("matrix", action[0], dict(outcomes))


def interrupt():
    prepare("C")
    matrix(("switch", "C"), wanted("A"), wanted("C"), "pinned")
    reopen_old_connection()
    for n in range(0, 66, 3):
        labels, replies = kill_at(("stage", "C", 0, 66, "normal"), 0)
        assert labels == [f"group-{n}"] and not replies
        assert status() == wanted("C", next_count=n+3)
        assert call("publish", "none", "normal") == ("missing-data" if n < 63 else "missing-proof")
    assert transfer("C") == (0, 0, 66, 0)
    assert call("facts", "C", "all") == "recorded"
    call("edit", "append")
    assert call("publish", "none", "normal") == "stale-root"
    matrix(("publish", "!", "normal"), wanted("C", next_count=68, append="!"),
           wanted("C", next_count=68, done=True, append="!"), "reply "+ANSWER)
    reopen_old_connection()
    call("edit", "purge")
    assert status() == wanted("C", 0, 68, True, "!")
    body(True, True)
    print("resumed groups", 22)
    print("samples", len(SAMPLES), "highest-current/anon/file", max(SAMPLES),
          "highest-anon", max(row[1] for row in SAMPLES))


if __name__ == "__main__":
    if not __debug__ or Path.cwd() != Path("/work") or any(Path(p).exists() for p in
            (DB, BASE, STABLE, "A", "B", "C", "offline")):
        raise RuntimeError("requires a fresh isolated container and assertions")
    {"reuse": reuse, "faults": faults, "interrupt": interrupt}[sys.argv[1]]()
