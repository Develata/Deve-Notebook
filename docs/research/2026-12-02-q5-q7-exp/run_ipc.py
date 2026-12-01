"""Idle memory per connection and round-trip latency: WebSocket vs length-prefixed, over a Unix socket."""
import os
import subprocess
import time

B = os.path.join(os.path.dirname(os.path.abspath(__file__)), "target", "release")
SOCK_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "s")
os.makedirs(SOCK_DIR, exist_ok=True)


def rss_kb(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)]).strip())


def start(mode, rbuf=None):
    sock = f"s/{mode}{rbuf or 0}.sock"
    args = [os.path.join(B, "server"), sock, mode] + ([str(rbuf)] if rbuf else [])
    p = subprocess.Popen(args, stderr=subprocess.PIPE)
    p.stderr.readline()  # "ready"
    return p, sock


def idle(mode, n, rbuf=None):
    p, sock = start(mode, rbuf)
    time.sleep(0.3)
    before = rss_kb(p.pid)
    c = subprocess.Popen([os.path.join(B, "client"), sock, mode, "idle", str(n), "6"], stderr=subprocess.PIPE)
    c.stderr.readline()  # "holding"
    time.sleep(1.0)
    after = rss_kb(p.pid)
    c.wait()
    p.kill()
    p.wait()
    per = (after - before) * 1024 / n
    print(f"idle {mode} rbuf={rbuf or 'default'} n={n}: server RSS {before} KB -> {after} KB, {per:,.0f} bytes/conn")


def rtt(mode, count, size):
    p, sock = start(mode)
    out = subprocess.check_output([os.path.join(B, "client"), sock, mode, "rtt", str(count), str(size)]).decode().strip()
    p.kill()
    p.wait()
    print("rtt", out)


for mode, rbuf in [("lp", None), ("ws", None), ("ws", 4096)]:
    idle(mode, 500, rbuf)
for mode in ["lp", "ws"]:
    rtt(mode, 20000, 200)
    rtt(mode, 200, 1_398_300)
