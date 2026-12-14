# 効率 V のハサミで葉を素早く続けて壊す（本番パック・=false）。終わりに各位置の testforblock
Z=20002; XS=[19998,19999,20000,20001,20002]
def L(x,y=120): return f"{x}:{y}:{Z}"
out=["tag @s remove checking","gamemode survival","weather clear","time set 6000","gamerule domobspawning false","clear @s",
 "tp @s 20000.5 140 20000.5","say w","say w","say w","fill 19995 119 19995 20005 119 20006 stone","fill 19995 120 19995 20005 125 20006 air",
 "tp @s 20000.5 120 20000.5","!at 20000.5 121.62 20000.5","effect @s resistance 900 5 true","say w",
 "replaceitem entity @s slot.hotbar 0 shears","enchant @s efficiency 5","say w"]
import os
if os.environ.get("SLOW"): out[-3:]=["replaceitem entity @s slot.hotbar 0 shears","say w"]
def row(): return [f"fill 19998 120 {Z} 20002 121 {Z} oak_leaves [\"persistent_bit\"=true]","say w"]
def check(name):
  r=[]
  for y in (120,121):
    for x in XS: r+=[f"say R {name}_{x}_{y} 0",f"testforblock {x} {y} {Z} air"]
  return r+["say w"]
# A: 1 tick に 始め+予測+やめ
out+=row()+["!seq "+",".join(f"s:{L(x)}+p:{L(x)}+e" for x in XS)]+check("A")
# B: 予測だけ
out+=row()+["!seq "+",".join(f"p:{L(x)}" for x in XS)]+check("B")
# C: 始めと予測を別の tick
seq=[f"s:{L(XS[0])}"]
for i,x in enumerate(XS):
  nxt=f"+s:{L(XS[i+1])}" if i+1<len(XS) else "+e"
  seq.append(f"p:{L(x)}{nxt}")
out+=row()+["!seq "+",".join(seq)]+check("C")
# D: 長押しで次へ（27）
seq=[f"s:{L(XS[0])}"]
for i,x in enumerate(XS):
  nxt=f"+c:{L(XS[i+1])}" if i+1<len(XS) else "+e"
  seq.append(f"p:{L(x)}{nxt}")
out+=row()+["!seq "+",".join(seq)]+check("D")
# E: 同じ位置: 壊す→置き直す→予測だけ／始め+予測
for k,how in (("E1","p:{}"),("E2","s:{}+p:{}+e"),("E3","s:{}")):
  out+=[f"setblock 20000 121 {Z} oak_leaves [\"persistent_bit\"=true]",f"!seq s:{L(20000,121)},p:{L(20000,121)}+e",
        f"setblock 20000 121 {Z} oak_leaves [\"persistent_bit\"=true]","!seq "+how.format(L(20000,121),L(20000,121)),"say w","say w",
        f"say R {k} 0",f"testforblock 20000 121 {Z} air","say w"]
out+=["say END"]
print("|".join(out))
