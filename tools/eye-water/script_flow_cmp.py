# script-flow.sh の結果 2 つ（BDS・KDS）を比べる。液体の残り方（流れの速さ）が違う場面は別に書く
import sys,collections
def load(f):
    d=collections.OrderedDict()
    for l in open(f):
        l=l.rstrip('\n')
        if l.startswith(('types','set ')): continue
        tag,rest=l.split(' ',1)
        # 項目名は値の前まで（値は最後の語。JSON は空白なし）
        k,v=rest.rsplit(' ',1)
        d.setdefault(tag,collections.OrderedDict())[k]=v
    return d
a,b=load(sys.argv[1]),load(sys.argv[2])
for t in a:
    x,y=a[t],b.get(t,{})
    if (x.get('typeId')=='minecraft:air')!=(y.get('typeId')=='minecraft:air'):
        print(f"{t}: 液体の残り方が違う（BDS {x.get('typeId')} {x.get('states')} / KDS {y.get('typeId')} {y.get('states')}）"); continue
    diff=[(k,x[k],y.get(k)) for k in x if x[k]!=y.get(k) and k!='states' and 'ERR' not in x[k]]
    if x.get('states')!=y.get('states'): diff.append(('states(深さは流れの速さで変わる)',x.get('states'),y.get('states')))
    print(f"{t}: {'一致' if not diff else diff}")
