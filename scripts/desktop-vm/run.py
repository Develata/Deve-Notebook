"""Transport only to the dedicated clone. No GUI code runs here."""
import argparse
import hashlib
import io
import ipaddress
import json
from pathlib import Path
import re
import shlex
import subprocess as sp
import tarfile
import tempfile
import threading

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BIN = ROOT / "target/desktop-vm"
PINYIN = "com.apple.inputmethod.SCIM.ITABC"
ABC = "com.apple.keylayout.ABC"
CASES = "space digit return cancel edit selection emoji before after inside click switch pause quit".split()
FIXTURE = "中a😀be\u0301文".encode()


def cases(mode):
    if mode == "check":
        return [("none", "check")]
    names = ["accent"] if mode == "accent" else CASES
    if mode == "hand":
        names = names + ["candidate", "picker"]
    return [(target, name) for target in ("field", "document") for name in names]


def validate(mode, target, name, source):
    if mode not in ("check", "all", "hand", "accent") or (target, name) not in cases(mode):
        raise ValueError("Unknown case.")
    if source != (ABC if mode == "accent" else PINYIN):
        raise ValueError("Wrong input source.")


def pack():
    files = {n: (BIN / n).read_bytes() for n in ("deve", "deve-desktop", "driver", "commit")}
    files.update({"guest.sh": (HERE / "guest.sh").read_bytes(), "initial.md": FIXTURE})
    files["inputs.sha256"] = "".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in files.items()
    ).encode()
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as archive:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o700 if name in ("deve", "deve-desktop", "driver") else 0o600
            archive.addfile(entry, io.BytesIO(data))
    return out.getvalue()


def selftest():
    with tarfile.open(fileobj=io.BytesIO(pack())) as archive:
        assert sorted(archive.getnames()) == sorted(
            "driver deve deve-desktop guest.sh initial.md commit inputs.sha256".split())
        for name in archive.getnames():
            assert archive.getmember(name).size
        assert archive.extractfile("initial.md").read() == FIXTURE
        assert re.fullmatch(rb"[a-f0-9]{40}\n", archive.extractfile("commit").read())
    for mode in ("check", "all", "hand", "accent"):
        for target, name in cases(mode):
            validate(mode, target, name, ABC if mode == "accent" else PINYIN)
    for args in [("all", "field", "bad", PINYIN), ("accent", "field", "accent", PINYIN),
                 ("all", "document", "space", ABC), ("all", "field", "picker", PINYIN)]:
        try:
            validate(*args)
        except ValueError:
            continue
        raise AssertionError(args)
    print("Package complete. Case and source controls passed.")


def watched(command, log, limit):
    """Shows and keeps what the guest says. Its exit status."""
    with log.open("w") as kept, sp.Popen(command, stdout=sp.PIPE, stderr=sp.STDOUT, text=True) as run:
        timer = threading.Timer(limit, run.kill)
        timer.start()
        for line in run.stdout:
            print(line, end="", flush=True)
            kept.write(line)
        timer.cancel()
    return run.returncode


def recorded(mode, name, source, folder):
    rows = [json.loads(line) for line in (folder/"trace.jsonl").read_text().splitlines()]
    if not rows or rows[0]["origin"] != "recorded" or rows[0]["source"] != source:
        raise ValueError("Incomplete trace.")
    marks = [r for r in rows if isinstance(r.get("call"), dict) and "Mark" in r["call"]]
    if mode == "all" and not marks:
        raise ValueError("Posted keys did not reach Pinyin. Run hand.")
    if len(rows) < 2:
        raise ValueError("Incomplete trace.")
    if name == "space" and not any("你好" in str(row.get("state")) for row in rows):
        raise ValueError("Review the first candidate in the guest trace.")
    if name in {"candidate", "picker"} and not any(row.get("act") == "click" for row in rows):
        raise ValueError("Scripted click missing.")
    if name in {"before", "after", "inside", "switch", "click", "pause", "quit"}:
        if not any(row.get("act") == name for row in rows):
            raise ValueError("Scripted action missing.")


def guest(mode, only, out):
    source = ABC if mode == "accent" else PINYIN
    payload = pack()
    ip = str(ipaddress.IPv4Address(sp.check_output(
        ["tart", "ip", "deve-probe"], text=True, timeout=15).strip()))
    keys = [p for p in (Path.home()/".ssh").glob("*-mac-test") if p.is_file()]
    if len(keys) != 1:
        raise ValueError("Expected one existing guest SSH identity.")
    ssh = ["ssh", "-oBatchMode=yes", "-oConnectTimeout=7", "-oIdentitiesOnly=yes",
           "-oStrictHostKeyChecking=accept-new", f"-oUserKnownHostsFile={BIN}/known_hosts",
           "-i", str(keys[0]), f"admin@{ip}"]
    prepare = ('test "$(sysctl -n kern.hv_vmm_present)" = 1 && '
               'd=$(mktemp -d /tmp/deve-probe.XXXXXXXX) && cd "$d" && '
               'mkdir receipt && tar xf - && printf "%s" "$d"')
    remote = sp.check_output(ssh + [prepare], input=payload, timeout=120).decode()
    if not re.fullmatch(r"/tmp/deve-probe\.[A-Za-z0-9]+", remote):
        raise ValueError("No fresh guest directory.")
    (out/"transport.log").write_text(remote + "\n")
    missed = {}
    for target, name in cases(mode):
        path = f"{target}-{name}"
        if only and path not in only:
            continue
        validate(mode, target, name, source)
        print(target, name, flush=True)
        cmd = shlex.join(["sh", "guest.sh", mode, target, name, source])
        status = watched(ssh + [f"cd {remote} && {cmd}"], out/f"{path}.log", 600 if mode == "hand" else 180)
        if mode == "check":
            if status:
                raise ValueError("The guest is not ready.")
            continue
        data = sp.check_output(ssh + [
            f"cd {remote}/receipt && if test -d {path}; then tar cf - {path}; fi"
        ], timeout=45)
        if data:
            with tarfile.open(fileobj=io.BytesIO(data)) as archive:
                archive.extractall(out, filter="data")
        # One case that fails says nothing about the others.
        try:
            if status:
                raise ValueError(f"Guest status {status}.")
            recorded(mode, name, source, out/path)
        except (OSError, ValueError, KeyError) as error:
            missed[path] = str(error)
            print("NOT RECORDED", path, error, flush=True)
    if missed:
        raise ValueError(f"Not recorded. Run again: run.py {mode} {' '.join(missed)}")
    (out/"completed").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["check", "all", "hand", "accent", "selftest"])
    parser.add_argument("case", nargs="*", help="only these, such as field-emoji")
    args = parser.parse_args()
    mode = args.mode
    if mode != "selftest" and not {f"{t}-{n}" for t, n in cases(mode)}.issuperset(args.case):
        parser.error("Unknown case.")
    if mode == "selftest":
        selftest()
    else:
        common = sp.check_output(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                                 cwd=ROOT, text=True).strip()
        raw = Path(common)/"deve/evidence/desktop-vm"
        raw.mkdir(parents=True, exist_ok=True)
        out = Path(tempfile.mkdtemp(prefix=mode+"-", dir=raw))
        print(out, flush=True)
        try:
            guest(mode, args.case, out)
        except (OSError, sp.SubprocessError, ValueError, KeyError) as error:
            (out/"failed").write_text(str(error))
            raise SystemExit(str(error) if isinstance(error, ValueError) else "Guest run stopped. See the attempt directory.")
