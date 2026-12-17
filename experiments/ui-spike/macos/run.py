"""One fresh VM case per invocation. No host GUI, no host override."""
import argparse
import hashlib
import io
import ipaddress
from pathlib import Path
import re
import shlex
import subprocess
import tarfile
import time

from load import LOG, gate

ROOT = Path(__file__).resolve().parents[1]
RAW = ROOT / "results/raw"
LATENCY = ("typing", "wheel", "idle")
IME = ("commit", "cancel", "selection", "undo", "edit", "unicode")
CORPUS = ROOT / "corpus/doc-100k.md"
FIXTURES = {"unicode": "中a😀be\u0301文\na😀be\u0301中", "selection": "P\nold"}


def pack(kind, case):
    files = {"driver": ROOT / "target/driver", "guest.sh": ROOT / "macos/guest.sh"}
    if kind in ("IME", "S"):
        bundle = ROOT / f"target/apps/{kind}/StickyMD.app"
        for path in bundle.rglob("*"):
            if path.is_file():
                files[str(path.relative_to(bundle.parent))] = path
    elif kind == "client":
        files["client"] = ROOT / "target/client"
    elif kind == "winit":
        files["manual_probe"] = ROOT / "target/manual/release/manual_probe"
    files["initial.md"] = CORPUS if kind == "S" else FIXTURES.get(case, "P|").encode()
    payload = io.BytesIO()
    sums = ""
    with tarfile.open(fileobj=payload, mode="w") as tar:
        for name, path in files.items():
            data = path if isinstance(path, bytes) else path.read_bytes()
            sums += f"{hashlib.sha256(data).hexdigest()}  {name}\n"
            entry = tarfile.TarInfo(name)
            entry.mode = 0o755 if isinstance(path, Path) and path.stat().st_mode & 0o111 else 0o644
            entry.size = len(data)
            tar.addfile(entry, io.BytesIO(data))
        entry = tarfile.TarInfo("inputs.sha256")
        entry.size = len(sums.encode())
        tar.addfile(entry, io.BytesIO(sums.encode()))
    return payload.getvalue(), sums


def run(args):
    case, kind = args.case, args.kind
    permitted = {"S": LATENCY, "IME": IME, "client": IME + ("bad", "accent"),
                 "winit": ("accent",), "check": ("preflight",)}
    if case not in permitted[kind] or not re.fullmatch(r"[a-zA-Z0-9._-]+", args.source):
        raise SystemExit("invalid case or input source")
    if kind == "S" or case == "accent":
        if args.source not in ("com.apple.keylayout.ABC", "com.apple.keylayout.US"):
            raise SystemExit("select ABC or US in the clone")
    elif kind != "check" and args.source != "com.apple.inputmethod.SCIM.ITABC":
        raise SystemExit("verify the system Simplified Pinyin ID first")
    ip = subprocess.check_output(["tart", "ip", "deve-probe"], text=True).strip()
    ip = str(ipaddress.IPv4Address(ip))
    ssh = ["ssh", "-oBatchMode=yes", "-oConnectTimeout=7", "-oIdentitiesOnly=yes",
           "-oStrictHostKeyChecking=accept-new", f"-oUserKnownHostsFile={ROOT}/target/known_hosts",
           "-i", str(Path.home() / ".ssh/stickymd-mac-test"), f"admin@{ip}"]
    payload, sums = pack(kind, case)
    mode = "record" if kind == "S" and args.record else "trial" if kind == "S" else "probe"
    out = RAW / f"{mode}-{kind}-{case}-{time.time_ns()}"
    out.mkdir()
    print(out, flush=True)
    (out / "expected.sha256").write_text(sums)
    with (out / "transport.log").open("w") as err:
        cmd = ('test "$(sysctl -n kern.hv_vmm_present)" = 1 && '
               'd=$(mktemp -d /tmp/deve-probe.XXXXXXXX) && cd "$d" && tar xf - && echo "$d"')
        remote = subprocess.check_output(ssh + [cmd], input=payload, stderr=err, timeout=60).decode().strip()
        if not re.fullmatch(r"/tmp/deve-probe\.[A-Za-z0-9]+", remote):
            raise ValueError(remote)
        print(remote, file=err, flush=True)
        if mode == "record":
            lines = LOG.read_text().splitlines()
            start = time.time()
            if not gate(start, lines):
                raise SystemExit("BLOCKED host load")
            (out / "gate.tsv").write_text("\n".join(lines[-70:]) + "\n")
            (out / "start").write_text(str(start))
        command = shlex.join(["sh", "guest.sh", kind, case, args.source])
        status = subprocess.run(ssh + [f"cd {remote} && {command}"], stderr=err, timeout=110)
        data = subprocess.check_output(ssh + [f"cd {remote}/receipt && tar cf - ."], stderr=err, timeout=30)
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            tar.extractall(out, filter="data")
        status.check_returncode()
        if kind != "check" and (out / "inputs.sha256").read_text() != sums:
            raise ValueError("inputs changed")
        (out / "completed").write_text(str(time.time()))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("kind", choices=["check", "S", "client", "IME", "winit"])
    p.add_argument("case")
    p.add_argument("source", nargs="?", default="com.apple.keylayout.ABC")
    p.add_argument("--record", action="store_true")
    run(p.parse_args())
