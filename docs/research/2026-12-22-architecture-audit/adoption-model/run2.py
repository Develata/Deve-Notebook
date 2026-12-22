import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import L
l=L(); l.add('t0','P','t','MAIN',[],'ins',pos=0,text='LbcR')
l.add('x1','A','a','B',['t0'],'del',pos=1,len=2); l.add('x2','A','a','B',['t0'],'ins',pos=2,text='X')
l.add('d','P','p','B',['x1','x2'],'cancel',targets=['x1'])
print('S2 replace bc->X: proposal',l.text(l.view(l.clo(['x1','x2'],True),'B')),'; keep X, decline the delete:',l.text(l.view(l.lp('d'),'B')))
l=L(); l.add('t0','P','t','MAIN',[],'ins',pos=0,text='cat')
l.add('x1','A','a','B',['t0'],'del',pos=0,len=3); l.add('x2','A','a','B',['t0'],'ins',pos=1,text='dog')
l.add('h','P','h','MAIN',['t0'],'ins',pos=2,text='r')
F=['x1','x2']; print('reviewed',l.text(l.view(l.clo(F,True),'B')),'MAIN',l.main(l.e))
l.add('R','P','p','MAIN',[],'receipt',auth=F,src='B',F=F); print('MAIN after receipt',l.main(l.e))
# r2 item 5: peer Q has x1,x2,d, not R
l=L(); l.add('t0','P','t','MAIN',[],'ins',pos=0,text='ab')
l.add('x1','A','a','B',['t0'],'ins',pos=2,text='11'); l.add('x2','A','a','B',['x1'],'ins',pos=4,text='22')
l.add('d','P','p','B',['x2'],'cancel',targets=['x1']); l.add('RQ','Q','q','MAIN',[],'receipt',auth=['d'],src='B',F=['d'])
a=l.main(l.e); l.add('R','P','p','MAIN',[],'receipt',auth=['d'],src='B',F=['d']); b=l.main(l.e)
l.add('rv','Q','q2','MAIN',['d'],'revert',auth=['RQ'],targets=['d']); print('item5',a,b,l.main(l.e))
# agent withdraws on B concurrently with the receipt
l.add('w','A','w','B',['x2'],'undo',key=('A','a')); print('agent retracts on B, MAIN still:',l.main(l.e))
# undo agent then revert decline
l=L(); l.add('t0','P','t','MAIN',[],'ins',pos=0,text='ab')
l.add('x1','A','a','B',['t0'],'ins',pos=2,text='11'); l.add('x2','A','a','B',['x1'],'ins',pos=4,text='22')
l.add('d','P','p','B',['x2'],'cancel',targets=['x1']); l.add('R','P','p','MAIN',[],'receipt',auth=['d'],src='B',F=['d'])
l.add('u','P','u','MAIN',['d'],'undo',auth=['R'],key=('A','a')); s=[l.main(l.e)]
l.add('rv','P','q2','MAIN',['u'],'revert',targets=['d']); s.append(l.main(l.e)); l.add('ru','P','q3','MAIN',['rv'],'revert',targets=['u']); s.append(l.main(l.e)); print('undo agent, revert decline, redo agent:',s)
# tree: sorted replay by (lamport,id)
def tree(ev,off=()):
    lam={}
    for i,(par,_,_,_) in ev.items(): lam[i]=1+max([lam[p] for p in par],default=0)
    t={}
    for i in sorted(ev,key=lambda i:(lam[i],i)):
        _,c,p,_=ev[i]
        if i in off or c is None: continue
        q=p;bad=c==p
        while q in t:
            q=t[q]; bad|=q==c
        if not bad: t[c]=p
    return t
base={'c1':([],'P','ROOT',0),'c2':(['c1'],'Q','ROOT',0),'c3':(['c2'],'R','ROOT',0),'n':(['c3'],'n','P',0)}
ev=dict(base); ev['h']=(['n'],'n','R',0); ev['m0']=(['n'],'Q','ROOT',0); ev['m1']=(['m0'],'n','Q',0); ev['m2']=(['m1'],'k','Q',0); ev['d']=(['m2'],None,None,0)
print('r2 item 9: declined',tree(ev,{'m1'})['n'],' after late Revert',tree(ev)['n'],'(person moved it to R)')
ev=dict(base); ev['K']=(['n'],'K','ROOT',0); ev['D']=(['K'],'D','K',0)
print('decline dir K, keep doc D:',{k:v for k,v in tree(ev,{'K'}).items() if k in 'KD'})
ev['fix']=(['D'],'D','ROOT',0); print('reviewer moves D to ROOT, agent undone:',{k:v for k,v in tree(ev,{'K','D'}).items() if k in 'KD'})
