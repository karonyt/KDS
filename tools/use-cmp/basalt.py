#!/usr/bin/env python3
"""水と溶岩の固まり（丸石・石・黒曜石・玄武岩）を BDS と KDS で突き合わせる（fix-basalt 12/14）。
使い方: basalt.py gen <dim: ow|nether|end> [bds|kds] > cmds   （KARO_CMDS_FILE に。gt-join-2670 の cmd で流す・KARO_CMD_GAP=400）
        basalt.py res <記録> [<記録2>]   記録 1 つ = 段階ごとの場面の中身、2 つ = 違う場面だけ
場面は 5x5x5 の石の箱（原点 cx,Y,cz・床 dy=-1）。段階（P1,P2,P3）は全場面同時に進める。
置く物: FW/FL = flowing_water/flowing_lava（深さ 0＝流れる源）, W/L = water/lava（静かな源）, I = blue_ice, SS = soul_soil。"""
import sys, re, collections, os
NORM = bool(os.environ.get("BASALT_NORM"))
N = {"FW": "flowing_water", "FL": "flowing_lava", "W": "water", "L": "lava", "I": "blue_ice", "SS": "soul_soil", "SA": "soul_sand",
     "PI": "packed_ice", "ICE": "ice", "S": "stone", "A": "air", "FLd3": 'flowing_lava ["liquid_depth"=3]'}
# 場面: (名前, 床, [P1 の置く物 [(種類, dx, dy, dz)...], P2..., P3...])
P = lambda *l: list(l)
cases = []
def add(name, floor="S", p1=(), p2=(), p3=(), extra=()):
    cases.append((name, floor, [list(p1), list(p2), list(p3)], list(extra)))
# --- 水と溶岩（横）: 先に置く物 → あとから置く物
for a in ("FL", "L"):
    for b in ("FW", "W"):
        add(f"h_{a}_then_{b}", p1=[(a, 1, 0, 2)], p2=[(b, 2, 0, 2)])
        add(f"h_{b}_then_{a}", p1=[(b, 1, 0, 2)], p2=[(a, 2, 0, 2)])
# --- 縦: 上が溶岩・下が水 / 上が水・下が溶岩
for a in ("FL", "L"):
    for b in ("FW", "W"):
        add(f"v_{a}_over_{b}_wfirst", p1=[(b, 2, 0, 2)], p2=[(a, 2, 1, 2)])
        add(f"v_{a}_over_{b}_lfirst", p1=[(a, 2, 1, 2)], p2=[(b, 2, 0, 2)])
        add(f"v_{b}_over_{a}_lfirst", p1=[(a, 2, 0, 2)], p2=[(b, 2, 1, 2)])
        add(f"v_{b}_over_{a}_wfirst", p1=[(b, 2, 1, 2)], p2=[(a, 2, 0, 2)])
# --- 流れどうし・落ちる
add("flow_meet", p1=[("FL", 0, 0, 2), ("FW", 4, 0, 2)])
add("flow_meet_lava_late", p1=[("FW", 0, 0, 2)], p2=[("FL", 4, 0, 2)])
add("lava_fall_on_wsrc", p1=[("FW", 2, 0, 2)], p2=[("FL", 2, 3, 2)])
add("water_fall_on_lsrc", p1=[("FL", 2, 0, 2)], p2=[("FW", 2, 3, 2)])
add("lava_fall_on_wflow", p1=[("FW", 0, 0, 2)], p2=[("FL", 2, 3, 2)])
add("water_fall_on_lflow", p1=[("FL", 0, 0, 2)], p2=[("FW", 2, 3, 2)])
add("lava_side_of_wfall", p1=[("FW", 4, 3, 2)], p2=[("FL", 0, 0, 2)])
add("lava_flow_down_step", p1=[("FW", 0, 0, 0), ("FL", 4, 1, 4)], extra=[("S", 3, 0, 4), ("S", 4, 0, 4)])
# --- 水の中に溶岩・溶岩の中に水（置いた瞬間）
add("place_lava_in_wflow", p1=[("FW", 0, 0, 2)], p2=[("L", 2, 0, 2)])
add("place_water_in_lflow", p1=[("FL", 0, 0, 2)], p2=[("W", 2, 0, 2)])
add("place_wflow_in_lflow", p1=[("FL", 0, 0, 2)], p2=[("FW", 2, 0, 2)])
# --- 玄武岩（床がソウルソイル）
SO = "SS"
add("b_lava_then_ice", SO, p1=[("FL", 2, 0, 2)], p2=[("I", 3, 0, 2)])
add("b_ice_then_lava", SO, p1=[("I", 3, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_ice_then_slava", SO, p1=[("I", 3, 0, 2)], p2=[("L", 2, 0, 2)])
add("b_slava_then_ice", SO, p1=[("L", 2, 0, 2)], p2=[("I", 3, 0, 2)])
add("b_flow_reach_ice", SO, p1=[("I", 4, 0, 2)], p2=[("FL", 0, 0, 2)])
add("b_ice_reach_flow", SO, p1=[("FL", 0, 0, 2)], p2=[("I", 4, 0, 2)])
add("b_ice_north_z", SO, p1=[("I", 2, 0, 1)], p2=[("FL", 2, 0, 2)])
add("b_ice_above", SO, p1=[("I", 2, 1, 2)], p2=[("FL", 2, 0, 2)])
add("b_ice_diag", SO, p1=[("I", 3, 0, 3)], p2=[("FL", 2, 0, 2)])
add("b_ice_below_lava", SO, p1=[("I", 2, 0, 2)], p2=[("FL", 2, 1, 2)], extra=[("SS", 2, -1, 2)])
add("b_lava_fall_on_soil", SO, p1=[("I", 3, 0, 2)], p2=[("FL", 2, 3, 2)])
add("b_lava_flow_down_to_soil", SO, p1=[("I", 4, 0, 2)], p2=[("FL", 2, 1, 2)], extra=[("S", 2, 0, 2), ("S", 3, 0, 2)])
add("b_soul_sand", "SA", p1=[("I", 3, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_stone_floor", "S", p1=[("I", 3, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_packed_ice", SO, p1=[("PI", 3, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_ice", SO, p1=[("ICE", 3, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_soil_only_under_ice", "S", p1=[("I", 3, 0, 2)], p2=[("FL", 2, 0, 2)], extra=[("SS", 3, -1, 2)])
add("b_soil_only_under_lava", "S", p1=[("I", 3, 0, 2)], p2=[("FL", 2, 0, 2)], extra=[("SS", 2, -1, 2)])
add("b_water_and_ice", SO, p1=[("I", 3, 0, 2), ("FW", 1, 0, 2)], p2=[("FL", 2, 0, 2)])
add("b_water_then_lava_ice", SO, p1=[("FW", 1, 0, 2)], p2=[("I", 3, 0, 2)], p3=[("FL", 2, 0, 2)])
add("b_ice_then_water_lava", SO, p1=[("I", 3, 0, 2), ("FL", 2, 0, 2)], p2=[("FW", 1, 0, 2)])
add("b_ice_placed_after_flow_far", SO, p1=[("FL", 0, 0, 2)], p2=[("I", 4, 1, 2)])
add("b_wflow_toward_ice_lava", SO, p1=[("I", 4, 0, 2), ("FL", 3, 0, 2)], p2=[("FW", 0, 0, 2)])
add("b_ice_over_lava_flow_down", SO, p1=[("I", 3, 0, 2)], p2=[("FL", 3, 2, 2)], extra=[("S", 2, 1, 2), ("S", 4, 1, 2)])
# --- 床がソウルソイルのときの水と溶岩の丸石・黒曜石（玄武岩に邪魔されないか）
add("s_soil_lava_water", SO, p1=[("FL", 2, 0, 2)], p2=[("FW", 3, 0, 2)])
add("s_soil_water_lava", SO, p1=[("FW", 2, 0, 2)], p2=[("FL", 3, 0, 2)])

def gen(dim, srv):
    X0, Z0 = 3000, 3000
    Y = {"ow": 200, "nether": 70, "end": 70}[dim]
    cols = 8
    n = len(cases)
    rows = (n + cols - 1) // cols
    cx = lambda i: X0 + 8 * (i % cols)
    cz = lambda i: Z0 + 8 * (i // cols)
    na, nw = (60, 30) if srv == "bds" else (10, 6)
    mx, mz = X0 + 4 * cols, Z0 + 4 * rows
    c = ["say a"] * 5 + ["gamemode creative", "gamerule dodaylightcycle false", "gamerule domobspawning false", "weather clear"]
    if dim != "ow":
        c += [f"execute in {'nether' if dim == 'nether' else 'the_end'} run tp @s {mx} {Y+10} {mz}"]
    else:
        c += [f"tp @s {mx} {Y+10} {mz}"]
    c += [f"!at {mx}.5 {Y+11.62} {mz}.5"] if False else [f"!at {mx} {Y+11.62} {mz}"]
    c += ["say a"] * na + [f"tickingarea add {X0-8} {Y-8} {Z0-8} {X0+8*cols+8} {Y+10} {Z0+8*rows+8} bsk"] + ["say w"] * nw
    # P0: 箱
    for i, (name, floor, ph, ex) in enumerate(cases):
        x, z = cx(i), cz(i)
        c += [f"fill {x-1} {Y-2} {z-1} {x+5} {Y+5} {z+5} stone", f"fill {x} {Y} {z} {x+4} {Y+4} {z+4} air"]
        if floor != "S":
            c.append(f"fill {x} {Y-1} {z} {x+4} {Y-1} {z+4} {N[floor]}")
        for (k, dx, dy, dz) in ex:
            c.append(f"setblock {x+dx} {Y+dy} {z+dz} {N[k]}")
    c += ["say w"] * 6 + ["say T0"]
    waits = (12, 12, 30)
    for p in range(3):
        for i, (name, floor, ph, ex) in enumerate(cases):
            x, z = cx(i), cz(i)
            for (k, dx, dy, dz) in ph[p]:
                c.append(f"setblock {x+dx} {Y+dy} {z+dz} {N[k]}")
        c += ["say w"] * waits[p] + [f"say T{p+1}"]
    c += ["say END"]
    return "|".join(c), X0, Z0, Y, cols

def res(path):
    X0, Z0, Y, cols = 3000, 3000, None, 8
    lines = [re.sub(r"^\[\w+\] ", "", re.sub(r" @[0-9:.]+$", "", l.rstrip("\n"))) for l in open(path, errors="replace")]
    cur = None; known = {}; snaps = collections.OrderedDict()
    for l in lines:
        m = re.match(r"> say (T\d|END)", l)
        if m:
            if m.group(1) != "END":
                snaps[m.group(1)] = dict(known)
            continue
        m = re.match(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m:
            known[tuple(int(m.group(i)) for i in (1, 2, 3))] = m.group(4)
    return snaps

def names(rids):
    import subprocess, os
    exe = "/srv/bulk/work/kds-target-1/debug/karo-worldgen"
    out = {}
    rl = sorted(set(rids))
    if not rl: return out
    r = subprocess.run([exe, "rid"] + rl, capture_output=True, text=True)
    for ln in r.stdout.splitlines():
        t = ln.split(None, 1)
        if len(t) == 2: out[t[0].rstrip(":")] = t[1]
    return out

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        s, *_ = gen(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "kds")
        print(s)
    elif sys.argv[1] == "res":
        Ya = int(sys.argv[2]); files = sys.argv[3:]
        sn = [res(f) for f in files]
        allr = set()
        for s in sn:
            for m in s.values():
                allr |= set(m.values())
        nm = names(allr)
        def short(r):
            t = re.sub(r"^minecraft:", "", nm.get(r, r)).replace(" ", "")
            t = re.sub(r'\[\("liquid_depth",Int\((\d+)\)\)\]', r"\1", t)
            t = re.sub(r"\[\]$", "", t)
            if NORM:  # 液体は種類だけ（深さ・flowing_ の名前の違いは見ない）
                t = re.sub(r"^(flowing_)?(water|lava)\d*$", lambda m: m.group(2), t)
            return t
        for i, (name, floor, ph, ex) in enumerate(cases):
            x, z = 3000 + 8 * (i % 8), 3000 + 8 * (i // 8)
            rows = []
            for f, s in zip(files, sn):
                row = []
                for T in ("T1", "T2", "T3"):
                    m = s.get(T, {})
                    cell = {(a, b, c): short(v) for (a, b, c), v in m.items() if x <= a <= x + 4 and Ya <= b <= Ya + 4 and z <= c <= z + 4}
                    row.append(cell)
                rows.append(row)
            for ti, T in enumerate(("T1", "T2", "T3")):
                cs = [r[ti] for r in rows]
                keys = set().union(*[set(c) for c in cs])
                def show(c):
                    d = {k: v for k, v in c.items() if not v.startswith("air")}
                    return sorted((k[0] - x, k[1] - Ya, k[2] - z, v) for k, v in d.items())
                outs = [show(c) for c in cs]
                same = all(o == outs[0] for o in outs)
                if len(files) == 2 and not same:
                    a, b = set(map(tuple, outs[0])), set(map(tuple, outs[1]))
                    print(f"{name} {T} 違い {len(a ^ b)} マス  BDS だけ: {sorted(a - b)[:8]}  KDS だけ: {sorted(b - a)[:8]}")
                    continue
                if len(files) == 1:
                    print(f"{name} {T} {'' if len(files)==1 else ('一致' if same else '違い')}")
                    for f, o in zip(files, outs):
                        print("   ", f.split("/")[-1], [f"{a}{b:+d}{c}:{v}" if False else f"[{a},{b},{c}]{v}" for a, b, c, v in o if True][:40])
