"""Run one mode; a fault that aborts the whole process is counted, skipped and the run repeated."""
import os, re, subprocess, sys
S = "<scratch>"
mode, only, flips = sys.argv[1:4]
env = dict(os.environ, TMPDIR="<a RAM disk>", DMG_MODE=mode, DMG_ONLY=only, DMG_FLIPS=flips, DMG_TRACE="1", DMG_SHOW="1")
aborted = set()
def run(**more):
    r = subprocess.run([f"{S}/dmg-run", "damage::damage", "--exact", "--nocapture"], cwd=f"{S}/dmg/crates/deve-core",
        env={**env, **more}, capture_output=True, text=True, errors="replace", timeout=600)
    return r.returncode, r.stdout + r.stderr
while True:
    code, out = run(DMG_SKIP=",".join(aborted))
    if code >= 0 and "test result: ok" in out:
        break
    if code == 101:
        print(out[-1500:]); sys.exit("failed")
    open_ = set()
    for m in re.finditer(r"^(start|end) (.*)$", out, re.M):
        (open_.add if m[1] == "start" else open_.discard)(m[2])
    before = len(aborted)
    for label in sorted(open_ - aborted):
        if run(DMG_JUST=label)[0] < 0:
            aborted.add(label)
    if len(aborted) == before:
        sys.exit(f"no single fault aborts among {open_}")
open(f"{S}/dmg-out-{mode}-{only}.txt", "w").write(out)
lines = [l for l in out.splitlines() if re.search("^mode|Tally|row loss", l)]
print(f"== {mode} {only}\n" + "\n".join(lines))
groups = {}
for a in aborted:
    g, kind = a.rsplit("/", 1); k = (g, kind.split()[0] + (" pair" if len(kind.split()) > 2 else ""))
    groups[k] = groups.get(k, 0) + 1
print("aborts of the whole process:", groups)
