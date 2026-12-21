# シュルカーのテレポート先の試験: 石の箱の中に 1 マスの穴（開く場所が無い）と 2 マスの縦穴（開ける）を作る
import random, sys
random.seed(7)
A=(8,10,8)
cmds=["tickingarea add 0 0 0 16 20 16 shk","gamerule domobspawning false","gamerule doweathercycle false",
      "fill 0 2 0 16 18 16 stone","fill 7 9 7 9 11 9 glass","setblock 8 10 8 air"]
used=set()
def near(p,s,d=1):
    return any(abs(p[0]-q[0])<=d and abs(p[1]-q[1])<=d and abs(p[2]-q[2])<=d for q in s)
pockets=[]
while len(pockets)<4:
    p=(random.randint(1,15),random.randint(3,16),random.randint(1,15))
    q=(p[0],p[1]+1,p[2])
    if near(p,[A],2) or near(q,[A],2) or near(p,used,2) or near(q,used,2): continue
    pockets.append(p); used.add(p); used.add(q)
holes=[]
while len(holes)<40:
    p=(random.randint(1,15),random.randint(3,17),random.randint(1,15))
    if near(p,[A],2) or near(p,used,1): continue
    holes.append(p); used.add(p)
for p in pockets:
    cmds.append("fill %d %d %d %d %d %d air"%(p[0],p[1],p[2],p[0],p[1]+1,p[2]))
for p in holes:
    cmds.append("setblock %d %d %d air"%p)
open("build.txt","w").write("\n".join(cmds)+"\n")
open("cells.txt","w").write("\n".join(["P %d %d %d"%p for p in pockets]+["Q %d %d %d"%(p[0],p[1]+1,p[2]) for p in pockets]+["H %d %d %d"%p for p in holes])+"\n")
