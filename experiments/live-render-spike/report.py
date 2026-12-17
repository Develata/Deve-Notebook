"""Validate raw event/frame receipts before calculating nearest-rank statistics."""
from collections import defaultdict, namedtuple
from pathlib import Path
from math import ceil
import csv
import sys

Event = namedtuple('Event','seq os receive apply doc proj ime scroll y')
Frame = namedtuple('Frame','seq event layout draw submit present doc proj ime scroll ok full parse index project shape math height page built reflow')


def check(ok, message):
    if not ok:
        raise ValueError(message)


def qualify(e, f):
    return (f.ok and f.event >= e.seq and f.draw >= e.apply
            and all(x >= y for x,y in zip(f[6:10], e[4:8])))


def validate(events, frames, count):
    check([e.seq for e in events]==list(range(1,count+1)), 'missing, duplicate or reordered events')
    check([f.seq for f in frames]==list(range(1,len(frames)+1)), 'frame sequence')
    check(all(a.present <= b.draw for a,b in zip(frames,frames[1:])), 'out-of-order frames')
    check(all(a.receive <= b.receive for a,b in zip(events,events[1:])), 'out-of-order events')
    check(all(0 < f.event <= count and f.layout<=f.draw<=f.submit<=f.present for f in frames),'frame times')
    result=[]
    for e in events:
        check(e.os<=e.receive<=e.apply,'disordered event')
        hits=[f for f in frames if qualify(e,f)]
        full=next((f for f in hits if f.full),None)
        check(full is not None,'unmatched event')
        first=hits[0]
        row=dict(first=first.present-e.receive,complete=full.present-e.receive,
                 apply=e.apply-e.receive,layout=first.layout-e.apply,
                 wait=first.draw-first.layout,draw=first.submit-first.draw,
                 present=first.present-first.submit)
        if e.os:
            row.update(queue=e.receive-e.os,os_total=first.present-e.os)
        for key in 'parse index project shape math height page'.split():
            row[key]=getattr(first,key)
        result.append(row)
    return result


def stats(series):
    data=sorted(x/1e6 for x in series)
    return [round(data[ceil(p*len(data))-1],6) for p in (.5,.95,.99,1)]


def read(root, matrix_only=False, math_only=False):
    drawn={}
    travel={}
    events=defaultdict(list)
    frames=defaultdict(list)
    counts={}
    for path in sorted(root.glob('*.log')):
        for line in path.read_text().splitlines():
            if line.startswith('TRAVEL '):
                _,name,count,low,high=line.split()
                check(name not in travel,'duplicate travel')
                travel[name]=(int(count),float(low),float(high))
            if line.startswith('CHECK ') and ' drawn=' in line:
                drawn[line.split()[1]]=int(line.split(' drawn=')[1].split()[0])
            if line[:2] not in ('E,','F,','Q,'):
                continue
            kind,name,*fields=line.split(',')
            if kind=='E':
                events[name].append(Event(*map(int,fields[:-1]),float(fields[-1])))
            elif kind=='F':
                frames[name].append(Frame(*map(int,fields)))
            else:
                check(name not in counts,'duplicate scenario')
                counts[name]=list(map(int,fields))
    native=any(k.startswith('native-') for k in counts)
    expected={f'{r}-{mode}-{view}-{case}' for r in [1,2,3] for mode in ['continuous','paged']
              for view in ['source','live'] for case in ['T1','S1']}
    if math_only:
        expected={f'{r}-{mode}-math-{case}' for r in [1,2,3] for mode in ['continuous','paged']
                  for case in ['T1','S1']}
        check(drawn==dict.fromkeys(expected,120),'missing formula draws')
    elif native:
        expected={'native-'+k for k in expected}
    elif not matrix_only:
        expected.update(['T2','C1','C2','D1','F1','P1','P2','forced-fallback','memory-typing',
                         'I2-synthetic','I3-synthetic','I4-synthetic'])
        expected.update(f'S2-{data}-{state}' for data in ['repeat','unique'] for state in ['cold','return','warm'])
    check(events.keys()==frames.keys()==counts.keys()==expected,'incomplete scenario set: '+str(expected^counts.keys()))
    rows=[]
    for name,(n,nf,unpaired,disorder) in counts.items():
        es,fs=events[name],frames[name]
        check((n,nf,unpaired,disorder)==(5 if name=='F1' else 120,len(fs),0,0),name+' count')
        check(all(bool(e.os)==native for e in es),name+' clock')
        if name.endswith('T1'):
            check(all(e.doc==e.seq for e in es),name+' revision')
        if name.endswith('S1') or name.startswith('S2-'):
            if math_only or name in drawn:
                step=36 if name.endswith('S1') else -220 if name.endswith('return') else 220
                count,low,high=travel.get(name,(0,0,0))
                check(count==n and abs(low-step)<=.01 and abs(high-step)<=.01,name+' row travel')
            elif name.endswith('S1'):
                check(all(a.y<b.y for a,b in zip(es,es[1:])),name+' ineffective scroll')
        if name=='P2':
            check(all(f.reflow==0 for f in fs),'arrangement caused reflow')
        if name=='forced-fallback':
            check(sum(not f.full for f in fs)==n,'failed to exercise fallback')
        data=validate(es,fs,n)
        for key in data[0]:
            series=[d[key] for d in data]
            rows.append([name,key,n,*stats(series),sum(v>16700000 for v in series),
                        sum(not f.ok for f in fs),sum(not f.full for f in fs),
                        max(f.built for f in fs),max(f.reflow for f in fs)])
    with (root/'stats.csv').open('w') as log:
        writer=csv.writer(log)
        writer.writerow('case stage n p50_ms p95_ms p99_ms max_ms over_16_7 failed_frames incomplete_frames max_built max_reflow'.split())
        writer.writerows(rows)
    print(len(counts),'scenarios',sum(len(e) for e in events.values()),'events')


def negatives():
    e=Event(1,0,2,3,1,2,3,4,0)
    f=Frame(1,1,3,4,5,6,1,2,3,4,1,1,*([0]*9))
    cases=[([], [f]),([e,e],[f]),([e],[])]
    cases += [([e],[f._replace(**{k:0})]) for k in ['ok','full','doc','proj','ime','scroll','draw']]
    for es,fs in cases:
        try:
            validate(es,fs,1)
        except ValueError:
            continue
        raise AssertionError('false pass')
    check(stats(range(1,121))[2]==0.000119,'nearest rank')
    check(validate([e],[f],1)[0]['first']==4,'control')


if __name__=='__main__':
    negatives()
    if len(sys.argv)>1:
        read(Path(sys.argv[1]), '--matrix-only' in sys.argv[2:], '--math-only' in sys.argv[2:])

