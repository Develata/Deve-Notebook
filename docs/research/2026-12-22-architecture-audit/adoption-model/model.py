# Small definitional model: 1a-semantics §2 (FugueMax), 1b-undo §2-§3, plus the candidate:
#  Cancel(targets)  = exact-op decline of primary ops
#  Receipt(src, F)  = adopts closure(F) restricted to branch src
import itertools
END=('~',)
class L:
    def __init__(s): s.e={}; s.rank={}
    def add(s,id,author,intent,branch,parents,kind,auth=(),**k):
        s.rank[id]=k.pop('rank',len(s.e)); s.e[id]=dict(id=id,author=author,intent=intent,branch=branch,parents=set(parents),auth=set(auth),kind=kind,**k)
        # validity of positions / cover
        if kind in('ins','del'):
            vis=s.text(s.rp(id)-{id},ids=True)
            if kind=='ins': assert k['pos']<=len(vis),(id,'OutOfRange')
            else:
                assert k['pos']+k['len']<=len(vis),(id,'OutOfRange')
                s.e[id]['targets']=set(vis[k['pos']:k['pos']+k['len']])
        if kind=='undo': assert s.reach(id),(id,'EmptyUndo')
        if kind=='revert':
            assert k['targets'] and all(t in s.rp(id) and s.e[t]['kind'] in('undo','cancel','revert') for t in k['targets']),(id,'InvalidRevert')
        if kind=='cancel':
            assert k['targets'] and all(t in s.rp(id) and s.e[t]['kind'] in('ins','del') for t in k['targets']),(id,'InvalidCancel')
        # branch rule 2 with receipts, judged on own ledger past
        if kind!='receipt':
            V=s.lp(id)-{id}
            for p in parents: assert s.vis(p,branch,V),(id,'BranchViolation',p)
    def clo(s,F,auth):
        out=set();st=list(F)
        while st:
            x=st.pop()
            if x in out: continue
            out.add(x); st+=s.e[x]['parents']; 
            if auth: st+=s.e[x]['auth']
        return out
    def rp(s,i): return s.clo([i],False)
    def lp(s,i): return s.clo([i],True)
    def vis(s,p,b,V):
        o=s.e[p]
        if o['kind']=='receipt': return False
        if o['branch'] in('MAIN',b): return True
        if any(s.e[r]['kind']=='receipt' and s.e[r]['src']==o['branch'] and p in s.clo(s.e[r]['F'],True) for r in V): return True
        return False
    def view(s,V,b): return {p for p in V if s.vis(p,b,V)}
    def reach(s,u):
        e=s.e[u]; P=s.rp(u)
        if e['kind']=='undo': return {o for o in P if s.e[o]['kind'] in('ins','del') and (s.e[o]['author'],s.e[o]['intent'])==e['key']}
        if e['kind']=='cancel': return set(e['targets'])
    def undone(s,S):
        ctl=sorted([c for c in S if s.e[c]['kind'] in('undo','cancel','revert')],key=lambda c:-len(s.rp(c)))
        eff={}
        for c in ctl: eff[c]=not any(eff.get(r) and s.e[r]['kind']=='revert' and c in s.e[r]['targets'] for r in ctl)
        out={}
        for c in ctl:
            if eff[c] and s.e[c]['kind']!='revert':
                for o in s.reach(c): out.setdefault(o,set()).add(c)
        return out
    def order(s,S):
        ins=sorted([i for i in S if s.e[i]['kind']=='ins'],key=lambda i:(len(s.rp(i)),s.rank[i]))
        node={};order=[]
        def key(c): return (s.rank[c[0]],c[1])
        def trav():
            idx={c:n for n,c in enumerate(order)}
            L_={};R_={}
            for c,(p,side,ro) in node.items(): (L_ if side=='L' else R_).setdefault(p,[]).append((c,ro))
            out=[]
            def go(n):
                for c,_ in sorted(L_.get(n,[]),key=lambda t:key(t[0])): go(c)
                if n!='root': out.append(n)
                for c,_ in sorted(R_.get(n,[]),key=lambda t:(-(idx[t[1]] if t[1]!=END else 10**9),key(t[0]))): go(c)
            go('root'); return out
        for i in ins:
            e=s.e[i]; P=s.rp(i)-{i}
            full=[c for c in order if c[0] in P]
            v=s.visset(P,full); vl=[c for c in full if c in v]
            lo=vl[e['pos']-1] if e['pos'] else 'root'
            k=full.index(lo)+1 if lo!='root' else 0
            ro=full[k] if k<len(full) else END
            hasR=any(p==lo and side=='R' and c[0] in P for c,(p,side,_) in node.items())
            c0=(i,0)
            node[c0]=(lo,'R',ro) if not hasR else (ro,'L',None)
            for j in range(1,len(e['text'])): node[(i,j)]=((i,j-1),'R',ro)
            order=trav()
        return order
    def visset(s,S,full):
        un=s.undone(S); dead=set()
        for d in S:
            if s.e[d]['kind']=='del' and d not in un: dead|=s.e[d]['targets']
        return {c for c in full if c[0] not in un and c not in dead}
    def text(s,S,ids=False):
        full=s.order(S); v=s.visset(S,full); r=[c for c in full if c in v]
        return r if ids else ''.join(s.e[c[0]]['text'][c[1]] for c in r)
    def main(s,V): return s.text(s.view(set(V),'MAIN'))
    def who(s,V): return [(s.e[c[0]]['text'][c[1]],s.e[c[0]]['author'],c[0]) for c in s.text(s.view(set(V),'MAIN'),ids=True)]
