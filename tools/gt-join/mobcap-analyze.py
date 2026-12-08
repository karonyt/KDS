#!/usr/bin/env python3
"""mobcap の記録（gt-join mobcap）から、モブごとの軌跡をまとめる。BDS と karo-server を並べて比べる用。
使い方: mobcap-analyze.py <記録> [--tracks 出力.tsv] [--base "x y z"]
出すもの（モブごと）:
  送る間隔（ms の分布）・ticks・位置の更新の数
  歩いた区間（止まっている→動く→止まる）: 回数・間隔（止まっていた秒）・まっすぐさ（直線距離/道のり）・距離・速さ
  向きの分布（進む向きが 0/90/180/270 度±5 度に沿う割合 = 格子に沿った歩き方）
  体の向き(ry)と頭の向き(rh)が違う割合
"""
import sys, math, re, collections

path = sys.argv[1]
tracks_out = None
base = (0.0, 0.0, 0.0)
args = sys.argv[2:]
while args:
    a = args.pop(0)
    if a == "--tracks":
        tracks_out = args.pop(0)
    elif a == "--base":
        base = tuple(float(v) for v in args.pop(0).split())

kind = {}
state = {}  # rid -> [x,y,z,rx,ry,rh]
tr = collections.defaultdict(list)  # rid -> [(ms, x, y, z, ry, rh, g)]
phase = "?"
phase_of = {}
for line in open(path, encoding="utf-8", errors="replace"):
    parts = line.split()
    if len(parts) < 2:
        continue
    ms = int(parts[0])
    t = parts[1]
    if t == "#":
        phase = parts[3]
        continue
    if t == "AddActor":
        rid = int(parts[2]); kind[rid] = parts[3]
        pos = [float(v) for v in parts[4][4:].split(",")]
        state[rid] = pos + [0.0, 0.0, 0.0]
        phase_of[rid] = phase
        tr[rid].append((ms, *pos, 0.0, 0.0, None))
    elif t in ("Delta", "Abs"):
        rid = int(parts[2])
        if rid not in state:
            continue
        s = state[rid]
        if t == "Delta":
            kv = dict(p.split("=", 1) for p in parts[4:])
            for i, k in enumerate(["x", "y", "z", "rx", "ry", "rh"]):
                if kv[k] != "-":
                    s[i] = float(kv[k])
            g = kv["g"] == "true"
        else:
            kv = dict(p.split("=", 1) for p in parts[4:])
            s[0:3] = [float(v) for v in kv["pos"].split(",")]
            s[3:6] = [float(v) for v in kv["rot"].split(",")]
            g = int(kv["flags"]) & 1 == 1
        tr[rid].append((ms, s[0], s[1], s[2], s[4], s[5], g))

def angdiff(a, b):
    d = (a - b) % 360
    return min(d, 360 - d)

out = []
if tracks_out:
    tf = open(tracks_out, "w")
    tf.write("rid\tkind\tphase\tms\tx\ty\tz\try\trh\tg\n")
for rid, pts in sorted(tr.items()):
    k = kind.get(rid, "?").replace("minecraft:", "")
    if tracks_out:
        for p in pts:
            tf.write(f"{rid}\t{k}\t{phase_of.get(rid)}\t{p[0]}\t{p[1]-base[0]:.3f}\t{p[2]-base[1]:.3f}\t{p[3]-base[2]:.3f}\t{p[4]:.1f}\t{p[5]:.1f}\t{p[6]}\n")
    if len(pts) < 5:
        continue
    iv = [b[0] - a[0] for a, b in zip(pts, pts[1:])]
    ivc = collections.Counter(min(round(i / 50), 20) for i in iv)
    # 区間: 0.5 秒以上止まっていたら区切る
    segs = []
    cur = [pts[0]]
    for a, b in zip(pts, pts[1:]):
        if b[0] - a[0] > 500 or math.hypot(b[1] - a[1], b[3] - a[3]) < 1e-3:
            if len(cur) > 2:
                segs.append(cur)
            cur = [b]
        else:
            cur.append(b)
    if len(cur) > 2:
        segs.append(cur)
    lens, straight, speeds, gaps = [], [], [], []
    axis = tot = 0
    headdiff = 0
    for i, sgm in enumerate(segs):
        L = sum(math.hypot(b[1] - a[1], b[3] - a[3]) for a, b in zip(sgm, sgm[1:]))
        D = math.hypot(sgm[-1][1] - sgm[0][1], sgm[-1][3] - sgm[0][3])
        if L < 0.5:
            continue
        lens.append(L); straight.append(D / L)
        dt = (sgm[-1][0] - sgm[0][0]) / 1000
        if dt > 0:
            speeds.append(L / dt)
        if i > 0:
            gaps.append((sgm[0][0] - segs[i - 1][-1][0]) / 1000)
        for a, b in zip(sgm, sgm[1:]):
            dx, dz = b[1] - a[1], b[3] - a[3]
            if math.hypot(dx, dz) < 0.05:
                continue
            ang = math.degrees(math.atan2(dz, dx)) % 90
            tot += 1
            if ang < 5 or ang > 85:
                axis += 1
    hd = sum(1 for p in pts if angdiff(p[4], p[5]) > 3)
    def avg(v):
        return f"{sum(v)/len(v):.2f}" if v else "-"
    print(f"{rid:>4} {k:<12} {phase_of.get(rid,'?'):<8} 点{len(pts):>4} 間隔(50ms単位){dict(sorted(ivc.items()))}")
    print(f"     区間{len(lens):>3} 長さ平均{avg(lens)} 最大{max(lens) if lens else 0:.1f} まっすぐさ{avg(straight)} 速さ{avg(speeds)}m/s 止まる間{avg(gaps)}s 格子沿い{axis}/{tot} 頭≠体{hd}/{len(pts)}")
