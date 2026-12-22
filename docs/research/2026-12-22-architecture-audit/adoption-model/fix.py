import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import L
# E2
l=L(); l.add('o1','A','a1','MAIN',[],'ins',pos=0,text='hello'); l.add('o2','B','b','MAIN',['o1'],'ins',pos=2,text='X')
l.add('u','H','h','MAIN',['o2'],'undo',key=('A','a1')); assert l.main(l.e)=='X'
l.add('r','H','h2','MAIN',['u'],'revert',targets=['u']); assert l.main(l.e)=='heXllo'
# E3
l=L(); l.add('o1','A','a1','MAIN',[],'ins',pos=0,text='x'); l.add('u0','H','h','MAIN',['o1'],'undo',key=('A','a1')); l.add('r','A','z','MAIN',['u0'],'revert',targets=['u0'])
assert l.main(l.e)=='x'; l.add('u','H','h3','MAIN',['o1'],'undo',key=('A','a1')); assert l.main(l.e)==''
# E10/E13
l=L(); l.add('i','A','a','MAIN',[],'ins',pos=0,text='x')
for u in('U1','U2'): l.add(u,'H',u,'MAIN',['i'],'undo',key=('A','a'))
l.add('R','H','r','MAIN',['U1'],'revert',targets=['U1']); assert l.main(l.e)=='' and l.main({'i','U1','R'})=='x'
l.add('y','B','y','MAIN',['R'],'ins',pos=1,text='y'); assert l.main(l.e)=='y'
# E8
l=L(); l.add('i','A','a1','MAIN',[],'ins',pos=0,text='abc'); l.add('d','A','a1','MAIN',['i'],'del',pos=1,len=1); l.add('u','H','h','MAIN',['d'],'undo',key=('A','a1')); assert l.main(l.e)==''
l.add('r','H','h','MAIN',['u'],'revert',targets=['u']); assert l.main(l.e)=='ac'
# E14, E18
l=L(); l.add('i','A','a','MAIN',[],'ins',pos=0,text='x'); s=[l.main(l.e)]; l.add('u','H','h','MAIN',['i'],'undo',key=('A','a')); s.append(l.main(l.e))
l.add('r','H','h','MAIN',['u'],'revert',targets=['u']); s.append(l.main(l.e)); l2=__import__('copy').deepcopy(l)
l.add('s','H','h','MAIN',['r'],'revert',targets=['r']); s.append(l.main(l.e)); assert s==['x','','x','']
l2.add('s','H','h','MAIN',['r'],'revert',targets=['u','r']); assert l2.main(l2.e)=='x'
print('E2 E3 E8 E10 E13 E14 E18 ok')
