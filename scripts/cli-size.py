#!/usr/bin/env python3
"""The evidence of the row `cli_size_and_memory` (P7): the size of the product binary with
and without `owner`, and the CLI's peak memory when it sends an edit of 16 MiB.

It is run once on each system, on the final build of the phase (D68), from a clean commit:

  cargo build --locked --release -p deve --target-dir "$OUT/with"
  cargo build --locked --release -p deve --no-default-features --target-dir "$OUT/without"
  python3 -I scripts/cli-size.py "$OUT/with/release/deve" "$OUT/without/release/deve"

It prints one JSON object, which goes to the row's artifact. Everything else is made in a
temporary directory, which is removed at the end with the host and the root key in it.
"""

import hashlib
import json
import os
import resource
import shutil
import signal
import subprocess
import sys
import tempfile
import time

# The canonical request is at most 16 MiB, and holds more than the text.
REQUEST, REST = 16 << 20, 4 << 10
PASSPHRASE = b"public-size-test\n"


def fail(why):
    sys.exit(f"FAIL: {why}")


def peak(usage):
    """The largest resident set in bytes. Linux counts it in KiB, and macOS in bytes."""
    return usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()


def digest(path):
    with open(path, "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def hosts(runtime):
    """The CLI leaves its device process in this private runtime directory."""
    lines = output("ps", "-A", "-ww", "-o", "pid=,args=").splitlines()
    return [int(line.split()[0]) for line in lines if " host --spawned " in line and runtime in line]


def end_hosts(runtime):
    for pid in hosts(runtime):
        os.kill(pid, signal.SIGTERM)
    for _ in range(600):
        if not hosts(runtime):
            return
        time.sleep(0.1)
    fail("the host does not end")


def measure(deve, base):
    """The peak of the one process that sends the edit. Its host runs already, so no child
    of the CLI is counted."""
    store = os.path.join(base, "store")
    runtime = os.path.join(base, "run")
    places = ["--store", store, "--state-dir", f"{base}/state", "--runtime-dir", runtime]
    for private in ("run", "keys"):
        os.mkdir(f"{base}/{private}", 0o700)
    read, write = os.pipe()
    os.write(write, PASSPHRASE)
    os.close(write)
    try:
        with open(f"{base}/card", "wb") as card:
            fds = ["--passphrase-fd", str(read), "--card-fd", str(card.fileno())]
            init = [deve, "init", *places, "--root", f"{base}/keys/root.age", *fds]
            quiet = {"check": True, "stdout": subprocess.DEVNULL}
            subprocess.run(init, pass_fds=(read, card.fileno()), **quiet)
        subprocess.run([deve, "doc", "create", *places, "--path", "/large"], **quiet)
        text = f"{base}/text"
        with open(text, "wb") as file:
            left = REQUEST - REST
            for number in range(left):
                line = b"line %07d of a text that is as long as one edit can be\n" % number
                file.write(line[:left])
                left -= min(left, len(line))
                if left == 0:
                    break
        if len(hosts(runtime)) != 1:
            fail("no host, or more than one, serves the store")
        edit = ["doc", "edit", *places, "--path", "/large", "--base", "tip", "--file", text]
        with open(f"{base}/said", "wb") as said:
            child = subprocess.Popen([deve, *edit, "--json"], stdout=said)
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        with open(f"{base}/said", "rb") as said:
            settled = json.loads(said.readline()).get("settled", {})
        if child.returncode != 0 or settled.get("receipt", {}).get("state") != "committed":
            fail(f"the edit did not commit: exit {child.returncode}")
        # On Linux a process begins with the peak of the one that started it.
        if peak(usage) <= peak(resource.getrusage(resource.RUSAGE_SELF)):
            fail("the peak could be this script's own")
        return peak(usage)
    finally:
        end_hosts(runtime)


def main():
    if len(sys.argv) != 3:
        fail("two programs are wanted: the build with `owner`, and the one without")
    owner, plain = (os.path.realpath(path) for path in sys.argv[1:])
    if "init" not in output(owner, "--help") or "init" in output(plain, "--help"):
        fail("the first program must have `init`, and the second must not")
    if output("git", "status", "--porcelain"):
        fail("the checkout is not clean, so the commit does not say what was measured")
    # Short, since a socket's path is limited, and real, since the CLI refuses some links.
    base = os.path.realpath(tempfile.mkdtemp(prefix="deve-size.", dir="/tmp"))
    try:
        cli_peak = measure(owner, base)
    finally:
        shutil.rmtree(base)
    evidence = {
        "source_sha": output("git", "rev-parse", "HEAD"),
        "toolchain": output("rustc", "--version"),
        "os": "macos" if sys.platform == "darwin" else sys.platform,
        "binary_identity": {"with_owner": digest(owner), "without_owner": digest(plain)},
        "command": "python3 -I scripts/cli-size.py WITH_OWNER WITHOUT_OWNER",
        "size_with_owner": os.path.getsize(owner),
        "size_without_owner": os.path.getsize(plain),
        "cli_peak": cli_peak,
    }
    print(json.dumps(evidence, indent=2))


main()
