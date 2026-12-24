#!/usr/bin/env python3
"""Lets editors save one file, headless, and records what happens to it.

Each case has a fresh directory with a.md in it. Beside the editor run three
watchers (notify's own, its polling, its polling with hashes); one of them also looks
at a.md every 50 microseconds. On Linux the editor runs under strace, which also holds
back every write by 30 ms, so that a half-written file is seen each time.

usage: editors.py BINARY OUT_DIR [case ...]
"""
import os, pty, re, select, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor

BIN, OUT = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
LINUX = sys.platform.startswith("linux")
LINES = 700 if LINUX else 60000
CALLS = ("openat,open,creat,rename,renameat,renameat2,unlink,unlinkat,ftruncate,truncate,write,pwrite64,"
         "fsync,fdatasync,sync_file_range,link,linkat,copy_file_range,fchmod,chmod,fchown,setxattr,fsetxattr")


def vim(*settings):
    out = ["vim", "-N", "-u", "NONE", "-i", "NONE", "-es"]
    for setting in settings:
        out += ["-c", f"set {setting}"]
    return out + ["-c", "1s/^/X/", "-c", "wq", "a.md"]


EMACS = '(progn (find-file "a.md") (insert "X") (save-buffer) (insert "Y") (save-buffer))'
SWIFT_ATOMIC = '''import Foundation
let url = URL(fileURLWithPath: "a.md")
try (try Data(contentsOf: url) + Data("X".utf8)).write(to: url, options: .atomic)
'''
SWIFT_REPLACE = '''import Foundation
let url = URL(fileURLWithPath: "a.md"), fm = FileManager.default
let dir = try fm.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: url, create: true)
let new = dir.appendingPathComponent("a.md")
try (try Data(contentsOf: url) + Data("X".utf8)).write(to: new)
_ = try fm.replaceItemAt(url, withItemAt: new)
try? fm.removeItem(at: dir)
'''
# name: (command, keys to type into a pseudo terminal, what runs before the watchers start)
CASES = {
    "vim, backupcopy=yes": (vim("backupcopy=yes"), None, None),
    "vim, backupcopy=no": (vim("backupcopy=no"), None, None),
    "vim, backupcopy=auto": (vim("backupcopy=auto"), None, None),
    "ed": (["sh", "-c", "printf '1s/^/X/\\nw\\nq\\n' | ed -s a.md"], None, None),
    "python, open(w)": ([sys.executable, "-c", "t=open('a.md').read(); open('a.md','w').write('X'+t)"], None, None),
    "git checkout": (["git", "checkout", "-q", "HEAD~1", "--", "a.md"], None,
                     "git init -q . && git add a.md && git -c user.name=t -c user.email=t@example.invalid commit -qm 1 "
                     "&& echo X >> a.md && git -c user.name=t -c user.email=t@example.invalid commit -qam 2"),
    "the host: an exchange": ([BIN, "exchange", "../staged", "a.md"], None, "echo new > ../staged"),
    "mv a.md b.md": (["mv", "a.md", "b.md"], None, None),
    "a directory is moved": (["mv", "d", "e"], None, "mkdir d && cp a.md d/one.md && cp a.md d/two.md"),
    "a directory is deleted": (["rm", "-r", "d"], None, "mkdir d && cp a.md d/one.md && cp a.md d/two.md"),
    "same size, old mtime": (["sh", "-c", "sed s/line/LINE/ a.md > ../x && touch -r a.md ../x && cat ../x > a.md && touch -r ../x a.md"], None, None),
}
if LINUX:
    CASES |= {
        "neovim, default": (["nvim", "--headless", "-u", "NONE", "-i", "NONE", "-c", "1s/^/X/", "-c", "wq", "a.md"], None, None),
        "nano": (["nano", "a.md"], ["X", "\x0f", "\r", "\x18"], None),
        "micro": (["micro", "a.md"], ["X", "\x13", "\x11"], None),
        "emacs, default, two saves": (["emacs", "-Q", "--batch", "--eval", EMACS], None, None),
        "sed -i": (["sed", "-i", "1s/^/X/", "a.md"], None, None),
    }
else:
    CASES |= {
        "pico, as macOS has it for nano": (["/usr/bin/pico", "a.md"], ["X", "\x0f", "\r", "\x18"], None),
        "sed -i": (["/usr/bin/sed", "-i", "", "1s/^/X/", "a.md"], None, None),
        "Foundation, write atomically": (["../tool"], None, ("swift", SWIFT_ATOMIC)),
        "Foundation, replaceItemAt": (["../tool"], None, ("swift", SWIFT_REPLACE)),
    }


def in_terminal(command, keys, cwd):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.environ.update(TERM="xterm", HOME=os.path.dirname(cwd))
        os.execvp(command[0], command)
    def drain(seconds):
        end = time.time() + seconds
        while time.time() < end:
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    os.read(fd, 65536)
                except OSError:
                    return
    drain(2.5)
    for key in keys:
        os.write(fd, key.encode())
        drain(1.2)
    drain(0.5)
    try:
        os.kill(pid, 15)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)


def calls(trace, work):
    """strace's lines about this directory, shortened, with runs of writes joined."""
    out, writes = [], {}
    for line in open(trace, errors="replace"):
        line = re.sub(r"^\d+\s+", "", line.strip()).replace(" (DELAYED)", "").replace(" (INJECTED)", "")
        m = re.match(r"p?write(?:64)?\((\d+)<([^>]*)>", line)
        if m:
            if m[2].startswith(work):
                name = os.path.relpath(m[2], work)
                size = line.rsplit("= ", 1)[-1]
                if out and out[-1][0] == ("write", name):
                    out[-1][1].append(size)
                else:
                    out.append((("write", name), [size]))
            continue
        if work not in line and '"a.md' not in line and '".a.md' not in line and '"4913' not in line:
            continue
        if line.startswith("open") and not re.search(r"O_WRONLY|O_RDWR|O_CREAT|O_TRUNC", line):
            continue
        if "ENOENT" in line and not line.startswith(("rename", "link")):
            continue
        line = line.replace(work + "/", "").replace("AT_FDCWD<" + work + ">, ", "").replace(work, ".")
        out.append((("call", line), []))
    return [f"write {n[1]}: {' + '.join(s)} bytes" if n[0] == "write" else n[1] for n, s in out]


def run(name):
    # Not in /tmp: Vim, Neovim and Emacs make no backup there, and save another way.
    base = os.path.realpath(tempfile.mkdtemp(prefix="deve-proj-ed.", dir=os.environ.get("TRIAL_DIR")))
    work = os.path.join(base, "w")
    os.mkdir(work)
    with open(os.path.join(work, "a.md"), "w") as f:
        f.writelines(f"line {i} of the text that is saved\n" for i in range(LINES))
    command, keys, before = CASES[name]
    if isinstance(before, tuple):
        open(base + "/tool.swift", "w").write(before[1])
        subprocess.run(["swiftc", "-o", base + "/tool", base + "/tool.swift"], check=True, capture_output=True)
    elif before:
        subprocess.run(["sh", "-c", before], cwd=work, check=True, capture_output=True)
    time.sleep(2.1)  # past what a coarse mtime could confuse
    size = os.stat(work + "/a.md").st_size
    watchers = []
    for how in ("native", "poll", "poll-hash"):
        file = ["a.md"] if how == "native" else []
        w = subprocess.Popen([BIN, "watch", work, how, *file], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        assert w.stdout.readline() == "ready\n"
        watchers.append((how, w))
    trace = base + "/trace"
    if LINUX:
        command = ["strace", "-f", "-y", "-s", "0", "-o", trace, "-e", "trace=" + CALLS,
                   "-e", "inject=write,pwrite64:delay_enter=30000", *command]
    if keys:
        in_terminal(command, keys, work)
    else:
        r = subprocess.run(command, cwd=work, capture_output=True, text=True, stdin=subprocess.DEVNULL,
                           env={**os.environ, "HOME": base})
        if r.returncode:
            print(name, "exit", r.returncode, r.stderr[-300:], file=sys.stderr)
    time.sleep(0.9)
    text = [f"### {name}\n", f"a.md had {size} bytes.\n"]
    if LINUX:
        text += ["```text", *calls(trace, work), "```\n"]
    for how, w in watchers:
        out, _ = w.communicate()
        looks = [l for l in out.splitlines() if " look " in l]
        events = [l for l in out.splitlines() if " look " not in l and " Access(" not in l]
        opened = sum(" Access(" in l for l in out.splitlines())
        if looks:
            shown = looks if len(looks) < 14 else looks[:6] + [f"        … {len(looks) - 10} more sizes"] + looks[-4:]
            text += ["What a reader finds at a.md:", "```text", *shown, "```"]
        text += [f"`{how}`:", "```text", *(events if len(events) < 30 else events[:24] + [f"… {len(events) - 24} more"]),
                 *([f"and {opened} times: opened or closed, mostly by the other two watchers"] if opened else []), "```"]
    text += ["Left in the directory: " + ", ".join(sorted(x for x in os.listdir(work) if x != ".git")) + "\n"]
    shutil.rmtree(base)
    open(os.path.join(OUT, re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-") + ".md"), "w").write("\n".join(text))
    return name


os.makedirs(OUT, exist_ok=True)
wanted = sys.argv[3:] or list(CASES)
with ThreadPoolExecutor(4) as pool:
    for done in pool.map(run, wanted):
        print("done:", done)
