#!/usr/bin/env python3
"""Let Vim write a modified buffer after an external save. Use a fresh output directory."""
import argparse
import itertools
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

OLD = b"# Demo\nAAA\n"
LOCAL = b"# Demo\nlocal pending\n"
SECOND = 10**9
EDITOR = Path(__file__).with_suffix(".vim").resolve()


def cases():
    # Each group starts with a save with no external writer.
    configured = itertools.product(("keep", "discard"), ("yes", "no", "auto"))
    for policy, copy in [("stock", None), *configured]:
        if policy == "stock":
            offsets = [-SECOND, -999999, -1, 0, 1, 999999, SECOND]
        else:
            offsets = [-4 * SECOND, -SECOND, 0, SECOND // 2, SECOND, 4 * SECOND]
        yield policy, copy, "none", 0, OLD
        for method, ns, line in itertools.product(("write", "exchange"), offsets, (b"BBB", b"peer version")):
            yield policy, copy, method, ns, b"# Demo\n" + line + b"\n"


def put(path, data, mtime, *, replace=False):
    with path.open("wb" if replace else "xb") as f:
        f.write(data)
        f.flush()
        os.utime(f.fileno(), ns=(mtime, mtime))
        os.fsync(f.fileno())


def snapshot(path):
    stat = path.stat()
    return dict(ino=stat.st_ino, mtime=stat.st_mtime_ns, text=path.read_bytes().decode("ascii"))


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def read_json(path):
    return json.loads(path.read_bytes())


def save_json(path, value):
    with path.open("x") as f:
        json.dump(value, f, indent=2)
        f.write("\n")


def publish(program, d, plan, data, old):
    p = d / "a.md"
    check(snapshot(p) == old, "unexpected write before publication")
    mtime = plan["initial_mtime"] + plan["offset"]
    if plan["method"] == "exchange":
        slot = d / "slot"
        put(slot, data, mtime)
        subprocess.run([program, "exchange", slot, p], check=True, timeout=5)
        check(snapshot(slot) == old, "exchange did not keep the original")
    elif plan["method"] == "write":
        put(p, data, mtime, replace=True)
    peer = snapshot(p)
    check(peer["mtime"] == mtime, "file system changed the requested timestamp")
    check(peer["text"].encode() == data, "external content differs")
    check((peer["ino"] != old["ino"]) == (plan["method"] == "exchange"), "unexpected file identity")
    save_json(d / "published", peer)


def stop(proc):
    if proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()


def trial(program, vim, d, plan, data):
    d.mkdir()
    home = d / "home"
    home.mkdir()
    p = d / "a.md"
    save_json(d / "plan.json", plan)
    put(p, OLD, plan["initial_mtime"])
    old = snapshot(p)
    check(old["mtime"] == plan["initial_mtime"] and p.read_bytes() == OLD, "wrong initial state")
    save_json(d / "original.json", old)
    command = [vim, "-N", "-u", "NONE", "-i", "NONE", "-n", "-es", "-V1verbose",
               "--cmd", "set nomodeline", "-S", EDITOR, "a.md"]
    env = dict(HOME=str(home), TMPDIR=str(home), PATH=os.defpath, LC_ALL="C", TERM="dumb")
    with (d / "log").open("xb") as log, subprocess.Popen(
        command, env=env, cwd=d, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT
    ) as proc:
        try:
            limit = time.monotonic() + 8
            while not (d / "ready").is_file():
                check(proc.poll() is None and time.monotonic() < limit, "no ready signal")
                time.sleep(0.01)
            opened = read_json(d / "ready")
            if plan["policy"] != "stock":
                check(opened["copy"] == plan["copy"], "backupcopy differs")
                check(bool(opened["backup"]) == (plan["policy"] == "keep"), "backup differs")
                check(opened["writebackup"] and not opened["skip"], "unexpected backup policy")
            check(opened["disk"] == OLD.decode().splitlines(), "wrong loaded text")
            check(opened["modified"] and opened["buffer"] == LOCAL.decode().splitlines(), "no local edit")
            publish(program, d, plan, data, old)
            # EOF alone can end Vim at the prompt with exit 0 and no completed save attempt.
            proc.communicate(input=b"n\n", timeout=12)
            check(proc.returncode == 0, "Vim failed")
        finally:
            stop(proc)

    saved = read_json(d / "result.json")
    before, after = saved["before"], saved["after"]
    check(before["disk"] == data.decode().splitlines(), "Vim did not see the external file on disk")
    check(before["modified"] and before["buffer"] == opened["buffer"], "lost the pending buffer")
    final = snapshot(p)
    check(final["text"].splitlines() == after["disk"], "file changed after :write")
    check(after["buffer"] == before["buffer"], "buffer changed during :write")
    wrote = final["text"].encode() == LOCAL
    check(wrote or final["text"].encode() == data, "unexpected final text")
    check(bool(after["modified"]) != wrote, "modified flag disagrees with the file")
    # In Ex mode a still-modified buffer alone is consistent with skipping :write.
    feedback = saved["feedback"]
    warned = "changed since reading" in feedback
    if wrote:
        check("written" in feedback and not warned, "no unambiguous write confirmation")
    else:
        check(warned and "(y/n)?n" in feedback, "save did not issue a confirmed refusal")
    backup = d / "a.md~"
    if plan["policy"] != "stock":
        check(backup.exists() == (wrote and plan["policy"] == "keep"), "unexpected backup retention")
    if backup.exists():
        check(backup.read_bytes() == data, "wrong backup contents")
    if plan["method"] == "exchange":
        check(snapshot(d / "slot") == old, "old file changed after exchange")
    save_json(d / "closed.json", dict(file=final, backup=snapshot(backup) if backup.exists() else None))
    settings = {k: opened[k] for k in ("copy", "backup", "writebackup", "skip", "autoread")}
    return dict(plan, settings=settings, wrote=wrote, backup=backup.exists(),
                same_inode=final["ino"] == read_json(d / "published")["ino"],
                warned=warned)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path, help="projection-trials executable")
    parser.add_argument("out", type=Path, help="new directory on the file system under test")
    parser.add_argument("--reverse", action="store_true")
    args = parser.parse_args()
    program = args.program.resolve(strict=True)
    vim = shutil.which("vim")
    check(vim is not None, "Vim is required")
    args.out.mkdir(parents=True, exist_ok=False)
    out = args.out.resolve(strict=True)
    version = subprocess.check_output([vim, "--version"])
    (out / "version").write_bytes(version)
    rows = []
    mtime = (int(time.time()) - 360) * SECOND
    inputs = list(cases())
    if args.reverse:
        inputs.reverse()
    for i, (policy, copy, method, ns, text) in enumerate(inputs):
        plan = dict(policy=policy, copy=copy, method=method, offset=ns, initial_mtime=mtime, peer=text.decode())
        rows.append(trial(program, vim, out / f"{i:03}", plan, text))
    save_json(out / "observed.json", rows)
    print(len(rows), "attempts,", sum(r["wrote"] for r in rows), "local writes,",
          sum(r["warned"] for r in rows), "change warnings")


if __name__ == "__main__":
    main()
