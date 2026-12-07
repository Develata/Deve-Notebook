import re, statistics, sys
from collections import defaultdict
src = sys.argv[1]
load = defaultdict(list)
undo = defaultdict(list)
for line in open(src):
    m = re.match(r'P2c-(load|undo) (.*)', line.strip())
    if not m:
        continue
    kv = dict(p.split('=', 1) for p in m.group(2).split() if '=' in p)
    target = 'tree' if kv['target'] == 'Tree' else 'text'
    key = (kv['history'], target, int(kv['rows']), kv['trusted'])
    (load if m.group(1) == 'load' else undo)[key].append(kv)
def med(xs, f):
    return statistics.median(int(x[f]) for x in xs) / 1e6
print('| history | target | rows | path | samples | total ms | decode ms | materialization ms | index ms | questions | index reads |')
print('|---|---|---|---|---|---|---|---|---|---|---|')
for k in sorted(load, key=lambda k: (k[0], k[1], k[2], k[3] != 'true')):
    xs = load[k]
    qs = sorted({(x['questions'], x['index_reads']) for x in xs})
    print(f"| {k[0]} | {k[1]} | {k[2]:,} | {'entry' if k[3]=='true' else 'apply'} | {len(xs)} | {med(xs,'total_ns'):.1f} | {med(xs,'decode_ns'):.1f} | {med(xs,'materialization_ns'):.1f} | {med(xs,'index_ns'):.3f} | {'/'.join(q for q,_ in qs)} | {'/'.join(r for _,r in qs)} |")
print()
print('| history | target | rows | path | per-Undo questions | per-Undo index reads | materialization with index, median µs |')
print('|---|---|---|---|---|---|---|')
for k in sorted(undo, key=lambda k: (k[0], k[1], k[2], k[3] != 'true')):
    xs = undo[k]
    qs = sorted({(x['questions'], x['index_reads']) for x in xs})
    print(f"| {k[0]} | {k[1]} | {k[2]:,} | {'entry' if k[3]=='true' else 'apply'} | {'/'.join(q for q,_ in qs)} | {'/'.join(r for _,r in qs)} | {statistics.median(int(x['materialization_with_index_ns']) for x in xs)/1e3:.1f} |")
