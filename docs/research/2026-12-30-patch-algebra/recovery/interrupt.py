"""Independent checker. Commands use two synthetic stores in an offline container."""
from collections import Counter
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess
import sys
from time import monotonic

DB = Path("receiver.redb")
BASE = Path("base.redb")
STABLE = Path("synced.redb")
PAGES = 64
PENDING = "branch-b/delete0+undo-K"
TITLE = {1: "ab乙", 2: "ab乙", 3: "a甲"}
# Restore h in A. Each j_i saw both u and v iff i was even.
# The separate Rust adoption-model test checks every such dependency vector.
APPROVAL = "".join("P" if any(i % 2 == 0 and mask & (1 << i) for i in range(5))
                   else "R" for mask in range(32))
RECEIPTS = {2: ("cut-from-1", "cut-2"), 3: ("return-from-2", "recovered-3")}


def cmd(*args):
    return ["./probe", *map(str, args)]


def call(*args):
    return subprocess.check_output(cmd(*args), text=True, timeout=30).strip()


def facts(head, append=False, pending=False):
    ids = {"甲": (1, 1), "a": (2, 2), "b": (3, 3), "乙": (5, 4)}
    title = "".join(f"{c}/{ids[c][0]}/0/{ids[c][1]};" for c in TITLE[head])
    m = dict(head=str(head), draft="未发送的草稿", prior="Q9-accepted-at-1",
             pending=PENDING if pending else "none", unrelated="waiting",
             append=str(int(append)), review=APPROVAL, title=title)
    if append:
        m["local8"] = "!/8/0/1"
    for g in range(2, head + 1):
        m[f"request{g}"], m[f"reply{g}"] = RECEIPTS[g]
    return m


def inspect():
    rows = {}
    for line in call("inspect").splitlines():
        key, value = line.split(" ", 1)
        assert key not in rows
        rows[key] = value
    counts = tuple(map(int, rows.pop("counts").split("-")))
    return rows, counts


def check(head, counts=None, **kwargs):
    got, n = inspect()
    assert got == facts(head, **kwargs), (head, got)
    if counts is not None:
        assert n == counts, (head, counts, n)


def verify_body():
    """Byte-for-byte comparison, including each original run descriptor."""
    with subprocess.Popen(cmd("dump"), stdout=subprocess.PIPE) as child:
        offset = size = 0
        for i in range(PAGES):
            body = (f"{i:08}" + "a甲🦀" * (32767 - int(i == PAGES - 1))
                    + ("甲ok" if i == PAGES - 1 else ""))
            expect = b"\x0a\x1f\x08" + offset.to_bytes(4, "little") + body.encode()
            assert child.stdout.read(len(expect)) == expect, i
            offset += len(body)
            size += len(body.encode())
        assert child.stdout.read() == b"" and child.wait(timeout=10) == 0
        assert size + len("甲".encode()) == 16 * 1024 * 1024
        return offset


def kill_at(action, index=None, power=False, snapshots=None):
    """Stop a blocked writer. One separate image tracks sync_data completions."""
    if power:
        shutil.copyfile(BASE, STABLE)
    log, replies = [], []
    with subprocess.Popen(cmd(*action), env={**os.environ, "INTERRUPT": "1"},
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as child:
        try:
            while True:
                if not select.select([child.stdout], [], [], 30)[0]:
                    raise TimeoutError(action)
                raw = child.stdout.readline()
                if not raw:
                    assert index is None and child.wait(timeout=10) == 0, (index, log)
                    break
                line = raw.decode().strip()
                if not line.startswith("at "):
                    replies.append(line)
                    continue
                label = line[3:]
                log.append(label)
                if snapshots and label in snapshots:
                    shutil.copyfile(DB, snapshots[label])
                if power and label == "after-sync":
                    # Test assumption only: all and only writes through the
                    # last data barrier persist. No partial-sector simulation.
                    shutil.copyfile(DB, STABLE)
                if index == len(log)-1:
                    child.kill()
                    assert child.wait(timeout=15) == -signal.SIGKILL
                    break
                child.stdin.write(b"\n")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    return log, replies


def transfer(g):
    return call("stage", g, "normal")


def publish(g, append=0, mode="ok"):
    return call("publish", g, append, mode)


def complete(g):
    assert publish(g) == "reply " + RECEIPTS[g][1]


def start_return():
    assert transfer(2).startswith("transferred 65 ")
    complete(2)
    assert call("collect", 1, 65) == "collected 65"
    call("offer")
    check(2, (0, 65, 0), pending=True)


def pages():
    call("seed")
    check(1, (65, 0, 0))
    total = verify_body()
    assert transfer(2).startswith("transferred 65 ")
    complete(2)
    check(2, (65, 65, 0))
    assert verify_body() == total
    # Every intermediate cleanup prefix must keep the new root readable.
    for i in range(9):
        log, replies = kill_at(("collect", 1, 8), None)
        assert replies == [f"collected {min(8, 65 - i * 8)}"] and log[-1] == "committed"
        check(2, (max(0, 65-8*(i+1)), 65, 0))
    call("offer")
    received, start = set(), monotonic()
    for i in range(PAGES+1):
        # Same receiver across all interruptions. No already committed
        # page should be fetched again, even after a lost response.
        log, replies = kill_at(("stage", 3, "normal"), 1)
        page = int(log[-1].split("-")[1])
        assert log == [f"before-{page}", f"page-{page}"] and not replies
        assert page not in received
        received.add(page)
        check(2, (0, 65, i+1), pending=True, append=i >= 31)
        if i == 30:
            call("append")
        if i < PAGES:
            assert publish(3, int(i >= 30)) in ("wait-page", "wait-proof")
    assert received == set(range(65))
    assert transfer(3) == "transferred 0 0"
    assert call("stage", 3, "repeat") == "transferred 0 0"
    assert publish(3) == "stale"
    check(2, (0, 65, 65), pending=True, append=True)
    assert publish(3, 1) == "reply recovered-3"
    check(3, (0, 65, 65), append=True)
    assert verify_body() == total
    assert call("collect", 1, 65) == "collected 0"
    assert call("collect", 2, 65) == "collected 65"
    assert call("collect", 3, 65) == "protected"
    check(3, (0, 0, 65), append=True)
    assert publish(2) == "reply cut-2"
    assert publish(3, 1, "conflict") == "conflict"
    assert transfer(2) == transfer(3) == "already"
    check(3, (0, 0, 65), append=True)
    print("pages", "body_scalars", total, "resumes", len(received),
          "incomplete", len(received)-1, "elapsed_s", round(monotonic()-start, 3))


def reset():
    shutil.copyfile(BASE, DB)


def controls():
    call("seed")
    start_return()
    assert call("local") == "need-history"
    Path("source.redb").rename("offline.redb")
    assert call("local") == "HistoryDeletedHere"
    check(2, (0, 65, 0), pending=True)
    Path("offline.redb").rename("source.redb")
    assert publish(3) == "wait-page"
    assert call("stage", 3, "hole").startswith("transferred 64 ")
    assert publish(3) == "wait-page"
    check(2, (0, 65, 64), pending=True)
    assert transfer(3).startswith("transferred 1 ")
    assert call("packet", 3, "same") == "duplicate"
    assert call("packet", 3, "altered") == "page-conflict"
    assert call("packet", 1, "same") == "stale-generation"
    assert call("collect", 2, 65) == "protected"
    check(2, (0, 65, 65), pending=True)
    shutil.copyfile(DB, BASE)
    for flaw, result in [
        ("author", "bad-page"), ("offset", "bad-page"), ("content", "bad-page"),
        ("swap", "bad-page"), ("key", "bad-proof"), ("proof", "bad-proof"),
        ("missing", "wait-proof")
    ]:
        reset()
        call("mutate", 3, flaw)
        assert publish(3) == result, flaw
        check(2, pending=True)
    reset()
    call("mutate", 3, "split")
    partial, _ = inspect()
    assert partial not in (facts(2, pending=True), facts(3))
    assert partial["title"] == facts(3)["title"] and partial["pending"] == PENDING
    reset()
    log, replies = kill_at(("publish", 3, 0, "early"), 1)
    assert log == ["validated", "early"] and replies == ["reply recovered-3"]
    check(2, pending=True)
    reset()
    complete(3)
    check(3)
    assert call("packet", 3, "altered") == "stale-generation"
    assert call("packet", 1, "same") == "stale-generation"
    check(3, (0, 65, 65))
    assert call("local") == "supported"
    # An erroneous cleanup under the old logical base would find
    # generation 3 here. Remove a row and require an actual read failure.
    call("mutate", 3, "aba")
    fail = subprocess.run(cmd("inspect"), capture_output=True, text=True, timeout=30)
    assert fail.returncode != 0 and "hole in published body" in fail.stderr
    print("controls", "corruptions 6", "missing 2", "offline", "split", "early", "aba", "late writes fenced")


def matrix(action, old, new, retry, label):
    """Exercise one transaction at every observed gate, including I/O."""
    shutil.copyfile(DB, BASE)
    trace, answers = kill_at(action)
    assert inspect() == new and answers
    assert trace.count("after-write") > 0 and trace.count("after-sync") == 1, trace
    assert trace.count("before-sync") == trace.count("after-sync")
    print(label, "trace", *trace)
    results = Counter()
    for index, step in enumerate(trace):
        reset()
        log, replies = kill_at(action, index, power=True)
        assert log == trace[:index+1], (log, trace)
        assert replies == (answers if step == "ack" else [])
        for kind in ("kill", "barrier"):
            if kind == "barrier":
                shutil.copyfile(STABLE, DB)
            got = inspect()
            assert got in (old, new), (kind, index, got)
            if kind == "barrier":
                assert got == (new if "after-sync" in log else old)
            if replies or "committed" in log:
                assert got == new
            if "committing" not in log:
                assert got == old
            results[kind, "old" if got == old else "new"] += 1
            retry(got)
            assert inspect() == new
    print(label, "outcomes", dict(results))


def switch():
    call("seed")
    assert transfer(2).startswith("transferred 65 ")
    old = (facts(1), (65, 65, 0))
    second = (facts(2), (65, 65, 0))
    matrix(("publish", 2, 0, "ok"), old, second, lambda _: complete(2), "advance")
    # Whole-generation slice here, smaller slices in pages().
    cleaned = (facts(2), (0, 65, 0))
    def finish_gc(got):
        assert call("collect", 1, 65) == ("collected 0" if got == cleaned else "collected 65")
    matrix(("collect", 1, 65), second, cleaned, finish_gc, "reclaim")
    call("offer")
    assert call("stage", 3, "hole").startswith("transferred 64 ")
    missing = (facts(2, pending=True), (0, 65, 64))
    staged = (facts(2, pending=True), (0, 65, 65))
    def last_page(got):
        assert transfer(3) == ("transferred 0 0" if got == staged else "transferred 1 262151")
    matrix(("stage", 3, "trace"), missing, staged, last_page, "page23")
    final = (facts(3), (0, 65, 65))
    def retry(_):
        complete(3)
        assert publish(3, mode="conflict") == "conflict"
    matrix(("publish", 3, 0, "ok"), staged, final, retry, "retreat")
    assert publish(2) == "reply cut-2"
    check(3, (0, 65, 65))


if __name__ == "__main__":
    if not __debug__ or Path.cwd() != Path("/work") or DB.exists() or Path("source.redb").exists():
        raise RuntimeError("isolated run with assertions required")
    {"controls": controls, "pages": pages, "switch": switch}[sys.argv[1]]()
