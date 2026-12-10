#!/usr/bin/env python3
"""wind.py res の結果を、破裂の式（距離・向き・見える割合）の予想と比べる。
使い方: wind_sim.py <res の結果> <flat|pillar|plat> [<結果> <置き方> ...]
1 行 = 場面・見える点の数・予想の速さ・実測の速さ・差。地面にいて、割れる前に動いていなかった場面だけ。"""
import math,sys
H={'spider':(1.4,0.9),'camel':(1.7,2.375),'cow':(0.9,1.3),'husk':(0.6,1.9),'pig':(0.9,0.9),'chicken':(0.6,0.8)}
X=6100
def solid(mode,x,y,z):
    bx,by,bz=math.floor(x),math.floor(y),math.floor(z)
    if by>=120: return False
    if mode=='flat': return True
    z0 = 4 if mode=='pillar' else 2
    if X-2<=bx<=X+2 and z0<=bz<=8 and by>=114:
        return bx==X and (bz==6 or (mode=='plat' and bz==4))
    return True
def blocked(mode,a,c):
    if mode=='flat':
        return min(a[1],c[1])<120-1e-9
    bs=[([X,114,6],[X+1,120,7])]
    if mode=='plat': bs.append(([X,114,4],[X+1,120,5]))
    for lo,hi in bs:
        t0,t1=0.0,1.0; miss=False
        for i in range(3):
            d=c[i]-a[i]
            if abs(d)<1e-12:
                if a[i]<=lo[i] or a[i]>=hi[i]: miss=True; break
            else:
                u,v=(lo[i]-a[i])/d,(hi[i]-a[i])/d
                if u>v: u,v=v,u
                t0=max(t0,u); t1=min(t1,v)
        if not miss and t1-t0>1e-9: return True
    return False
def seen(mode,c,p,w,h):
    sx=1/(w*2+1); sy=1/(h*2+1); off=(1-math.floor(1/sx)*sx)/2
    hit=tot=0
    fx=0.0
    while fx<=1.0:
        fy=0.0
        while fy<=1.0:
            fz=0.0
            while fz<=1.0:
                a=[p[0]-w/2+w*fx+off, p[1]+h*fy+0.1, p[2]-w/2+w*fz+off]
                hit+=not blocked(mode,a,c); tot+=1
                fz+=sx
            fy+=sy
        fx+=sx
    return hit,tot
for f,mode in zip(sys.argv[1::2],sys.argv[2::2]):
    print(f)
    for l in open(f):
        t=l.split()
        if '相手' not in t: continue
        name=t[0]; mob=name.rsplit('_',1)[0]; w,h=H[mob]
        c=[float(x) for x in t[2:5]]; p=[float(x) for x in t[6:9]]; pre=[float(x) for x in t[10:12]]; v=[float(x) for x in t[13:16]]
        if abs(p[1]-120)>1e-3 or abs(pre[0])+abs(pre[1])>0.003: continue
        direct = c[1]>p[1]+0.1 and abs(c[2]-(p[2]-w/2))<0.02
        base=[0,0.4,0.4] if direct else [0,-0.0784,0]
        e=[p[0]-c[0],p[1]+0.9*h-c[1],p[2]-c[2]]; el=math.sqrt(sum(x*x for x in e))
        d=max(math.dist(c,p)-w/2,0)
        hi,to=seen(mode,c,p,w,h)
        K=1.22*(1-d/2.4)*hi/to
        pv=[base[i]+e[i]/el*K for i in range(3)]
        print('  %-11s %s 見える %d/%d 予想 (%.4f %.4f %.4f) 実測 (%.4f %.4f %.4f) 差 %.3f'%(name,'じか' if direct else '    ',hi,to,pv[0],pv[1],pv[2],v[0],v[1],v[2],max(abs(pv[i]-v[i]) for i in range(3))))
