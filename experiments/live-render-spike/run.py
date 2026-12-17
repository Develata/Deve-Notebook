"""Run hidden diagnostics, or explicitly request the later attended Mac protocol."""
import argparse
import hashlib
import itertools
import os
from pathlib import Path
import subprocess
import time

ROOT = Path(__file__).resolve().parent
os.chdir(ROOT)
APP = "target/release/live-render-spike"


def fingerprint(out):
    files = [*sorted(Path('src').rglob('*.rs')), *sorted(Path('tests').glob('*.rs')),
             Path('Cargo.toml'), Path('Cargo.lock'), Path('../ui-spike/corpus/doc-100k.md'),
             Path('../../rust-toolchain.toml'), Path(APP)]
    with (out / 'harness.sha256').open('x') as receipt:
        for p in [*files[:-1], Path('inject.swift'), Path('run.py'), Path('report.py'),
                  Path('LICENSE-StickyMD'), Path('LICENSE-RaTeX')]:
            print(hashlib.sha256(p.read_bytes()).hexdigest(), p, sep='  ', file=receipt)
    with (out / 'identity.txt').open('x') as log:
        for cmd in ['git rev-parse HEAD', 'rustc -Vv', 'cargo -V', 'sw_vers',
                    'sysctl -n machdep.cpu.brand_string', 'date -u']:
            subprocess.run(cmd.split(), stdout=log, check=True)
        for p in files:
            print(hashlib.sha256(p.read_bytes()).hexdigest(), p, file=log)
        report = subprocess.check_output(['system_profiler','SPDisplaysDataType'],text=True)
        for line in report.splitlines():
            if any(k in line for k in ('Resolution','Refresh Rate','Main Display','Display Type')):
                print(line.strip(),file=log)


def load(out):
    value = os.getloadavg()[0]
    with (out / 'load.csv').open('a') as log:
        print(time.time(), value, sep=',',file=log)
    return value


def idle(out):
    start = time.monotonic()
    while load(out) < 4:
        if time.monotonic()-start >= 120:
            return True
        time.sleep(2)
    return False


def diagnostic(out, names=("matrix", "stress")):
    print('in-process, not M2',flush=True)
    for name in names:
        status = 'idle' if idle(out) else 'diagnostic'
        print(name, status, flush=True)
        with (out / 'conditions.txt').open('a') as receipt:
            print(name, status, time.time(), sep=',', file=receipt)
        with (out / (name+'.log')).open('x') as log:
            p = subprocess.Popen([APP,name],stdout=log,stderr=subprocess.STDOUT)
            while p.poll() is None:
                load(out)
                try:
                    p.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    pass
            if p.returncode:
                raise SystemExit(f'BLOCKED {name} exit {p.returncode}')


def native(out):
    driver = 'target/cgevent'
    subprocess.run(['swiftc','inject.swift','-o',driver],check=True)
    cells = list(itertools.product(['continuous','paged'],['source','live'],['T1','S1']))
    for r in range(1,4):
        for cell in (reversed(cells) if r==2 else cells):
            name='native-'+str(r)+'-'+'-'.join(cell)
            if not idle(out):
                raise SystemExit('BLOCKED load >= 4. No input sent for '+name)
            path=out/(name+'.log')
            with path.open('x') as log:
                p=subprocess.Popen([APP,name],stdout=log,stderr=subprocess.STDOUT)
                try:
                    end=time.monotonic()+20
                    while 'READY' not in path.read_text():
                        if p.poll() is not None or time.monotonic()>end:
                            raise SystemExit('BLOCKED app readiness')
                        time.sleep(.1)
                    time.sleep(1)
                    subprocess.run([driver,str(p.pid),cell[-1]],check=True,timeout=12)
                    if p.wait(timeout=10)!=0:
                        raise SystemExit('BLOCKED event coverage')
                finally:
                    if p.poll() is None:
                        p.terminate()
                        p.wait()
            if load(out)>=4:
                raise SystemExit('BLOCKED load exceeded, keep diagnostic trace')


if __name__=='__main__':
    cli=argparse.ArgumentParser()
    cli.add_argument('mode',choices=['diagnostic','math','native','manual'])
    cli.add_argument('--out',default='results/run-'+str(int(time.time())))
    args=cli.parse_args()
    out=Path(args.out)
    out.mkdir(exist_ok=False)
    subprocess.run(['cargo','build','--locked','--release'],check=True)
    fingerprint(out)
    if args.mode=='math':
        diagnostic(out, ['math'])
        subprocess.run(['python3','report.py',str(out),'--math-only'],check=True)
    elif args.mode=='manual':
        for name in ['manual-continuous-live','manual-paged-live','manual-paged-live-break']:
            with (out/(name+'.log')).open('x') as log:
                subprocess.run([APP,name],stdout=log,check=True)
    else:
        (native if args.mode=='native' else diagnostic)(out)
        subprocess.run(['python3','report.py',str(out)],check=True)

