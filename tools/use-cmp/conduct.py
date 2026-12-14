#!/usr/bin/env python3
"""伝導体（信号を通すブロック）の点検: ブロック B に横から線（弱い信号）・下からたいまつ（強い信号）を入れ、B に付けたたいまつが消えるかを BDS と KDS で比べる。

    conduct.py gen <名前の表> bds|kds <何件めから> <何件> > cmds.txt   （KARO_CMDS_FILE に渡す。gt-join-2670 の cmd）
    conduct.py res <名前の表> <何件めから> <何件> <ログ> > 結果          （BDS と KDS で diff）
    conduct.py target bds|kds > cmds.txt / conduct.py tres <ログ>        （的ブロック: 線・矢・付けたたいまつ・ランプ）

1 件の並び（z = 列 × 4、x = X か X+8）:
  y=119・120 石の床。B (x,121,z)。B の東にたいまつ T（西のブロックに付く）。B の西に線 (x-1,121)、その西 (x-2,121) に後からレッドストーンブロック。
  0: そのまま → 1: レッドストーンブロックを置く（線→B は弱い信号）→ 2: 外す → 3: B の下 (x,120) にたいまつ（B へ強い信号）
各段で T (x+1,121,z) の名前を testforblock の返事で読む。結果は 1 ブロック 1 行: 名前  段0 段1 段2 段3
"""
import re, sys
X = 7400
Y = 121
SKIP = ("water", "lava", "fire", "portal", "end_gateway", "moving_block", "piston_arm_collision", "bubble_column", "air", "structure_void", "light_block", "allow", "deny",
        "border_block", "command_block", "structure_block", "jigsaw", "tnt", "redstone_wire", "redstone_torch", "unlit_redstone_torch", "redstone_block")
PER = 20

def names(path, start, count):
    out = []
    for l in open(path):
        if l.startswith("#") or not l.strip():
            continue
        s = l.split()[0].replace("minecraft:", "")
        if any(s == k or s.startswith(k + "_") or s.endswith("_" + k) or s == "flowing_" + k for k in SKIP) or s.startswith("element_") or s.startswith("hard_") or s.startswith("colored_torch"):
            continue
        out.append(s)
    return out[start:start + count]

def spot(i):
    return (X + 8 * (i // 10), (i % 10) * 4)

def head(kind):
    na, nw = (100, 80) if kind == "bds" else (50, 10)
    return ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
                            "gamerule randomtickspeed 0", "gamerule dotiledrops false", "gamemode creative", f"tp @s {X + 4}.5 {Y + 6} 18.5"] + ["say w"] * nw + area() + ["say w"] * 10

def area():
    return [f"fill {X - 4} 119 -3 {X + 12} 120 40 stone", f"fill {X - 4} 121 -3 {X + 12} 125 40 air"]

def reads(n):
    c = []
    for i in range(n):
        x, z = spot(i)
        c.append(f"testforblock {x + 1} {Y} {z} air")
    return c

def gen(path, kind, start, count):
    ns = names(path, start, count)
    c = head(kind)
    w = 6 if kind == "bds" else 4
    for b in range(0, len(ns), PER):
        row = ns[b:b + PER]
        c += area() + ["kill @e[type=!player]", "say w"]
        for i, n in enumerate(row):
            x, z = spot(i)
            c += [f"setblock {x} {Y} {z} {n}", f"setblock {x + 1} {Y} {z} redstone_torch [\"torch_facing_direction\"=\"west\"]", f"setblock {x - 1} {Y} {z} redstone_wire"]
        c += ["say w"] * w + [f"say CASE_{start + b}", "say PH0"] + reads(len(row))
        c += [f"setblock {spot(i)[0] - 2} {Y} {spot(i)[1]} redstone_block" for i in range(len(row))] + ["say w"] * w + ["say PH1"] + reads(len(row))
        c += [f"setblock {spot(i)[0] - 2} {Y} {spot(i)[1]} air" for i in range(len(row))] + ["say w"] * w + ["say PH2"] + reads(len(row))
        c += [f"setblock {spot(i)[0]} {Y - 1} {spot(i)[1]} redstone_torch [\"torch_facing_direction\"=\"top\"]" for i in range(len(row))] + ["say w"] * w + ["say PH3"] + reads(len(row))
        c += ["say END"]
    c += area() + ["gamerule domobspawning true", "gamerule randomtickspeed 1", "gamerule dotiledrops true", "say END"]
    print("|".join(c))

def tile(l):
    m = re.match(r"返事 ok=false commands.testforblock.failed.tile \[(-?\d+) (-?\d+) (-?\d+) %tile\.(\S+)\.name", l)
    if m:
        return int(m.group(1)), int(m.group(3)), m.group(4)
    m = re.match(r"返事 ok=false (\S+) \[(-?\d+) (-?\d+) (-?\d+) (\S+)", l)
    if m and "testforblock" in m.group(1):
        return int(m.group(2)), int(m.group(4)), m.group(5)
    if re.match(r"返事 ok=true .*testforblock", l):
        return "air"
    return None

def short(t):
    return {"redstone_torch": "on", "unlit_redstone_torch": "off", "air": "-"}.get(t.replace("minecraft:", ""), t)

def res(path, start, count, log):
    ns = names(path, start, count)
    cur = None
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur = int(m.group(1))
            st = {}
            ph = 0
            continue
        if cur is None:
            continue
        m = re.match(r"> say PH(\d)", l)
        if m:
            ph = int(m.group(1))
            continue
        m = re.match(r"> testforblock (-?\d+) \d+ (-?\d+) air", l)
        if m:
            last = (int(m.group(1)) - 1, int(m.group(2)))
            continue
        t = tile(l)
        if t is not None:
            if t == "air":
                st[(ph, last)] = "-"
            else:
                st[(ph, (t[0] - 1, t[1]))] = short(t[2])
            continue
        if l.startswith("> say END"):
            row = ns[cur - start:cur - start + PER]
            for i, n in enumerate(row):
                print(n + "\t" + " ".join(st.get((p, spot(i)), "?") for p in range(4)))
            cur = None

# 的ブロック（target）: 上に矢・トライデント・雪玉を落とし、西へ伸ばした線 15 本のうち信号のある本数（=的の強さ）と、東に付けたたいまつを読む
TCASES = [("arrow", 0.5 + o) for o in (0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.49)] + [("snowball", 0.5), ("snowball", 0.85), ("arrow", 0.3)]

# BDS 1.26.70.3 で測った強さ（上の面の中心からの離れ → 強さ）
TPOW = {0.0: 15, 0.05: 14, 0.1: 13, 0.15: 12, 0.2: 11, 0.25: 10, 0.3: 9, 0.35: 8, 0.4: 6, 0.45: 5, 0.49: 4}

def tgen(kind):
    # 間を 25 ms で流す（1 回読むのに 0.4 秒）。BDS は op まで 12 秒ほどかかるので、はじめの say を増やす
    c = ["say a"] * (400 if kind == "bds" else 100) + head(kind) + ["say w"] * (400 if kind == "bds" else 40)
    w = 6 if kind == "bds" else 4
    c += [f"fill {X - 20} 119 -3 {X + 4} 120 60 stone", f"fill {X - 20} 121 -3 {X + 4} 126 60 air"]
    for i, (ent, dx) in enumerate(TCASES):
        z = i * 4
        c += [f"setblock {X} {Y} {z} target", f"setblock {X + 1} {Y} {z} redstone_torch [\"torch_facing_direction\"=\"west\"]", f"fill {X - 15} {Y} {z} {X - 1} {Y} {z} redstone_wire"]
    c += ["say w"] * w
    for i, (ent, dx) in enumerate(TCASES):
        z = i * 4
        c += [f"say CASE_{i}", f"summon {ent} {X + dx:.3f} {Y + 1.3} {z + 0.5}"]
        # TGT_FAST=1（KDS は速く流すと命令を落とす）: BDS で測った強さ e の線 d=e と d=e+1 だけ読む（e のとき 1 本）
        ds = range(1, 16)
        if __import__("os").environ.get("TGT_FAST"):
            e = TPOW.get(round(abs(dx - 0.5), 2), 15)
            ds = [e] if e >= 15 else [e, e + 1]
        for k in range(5 if not __import__("os").environ.get("TGT_FAST") else 8):
            c += [f"say T{k}"] + [f"testforblock {X - d} {Y} {z} redstone_wire [\"redstone_signal\"=0]" for d in ds] + [f"testforblock {X + 1} {Y} {z} air"]
        c += ["say END"]
    c += ["kill @e[type=!player]", "gamerule domobspawning true", "gamerule randomtickspeed 1", "gamerule dotiledrops true", "say END"]
    print("|".join(c))

def tres(log):
    # 返事は遅れて届くので、testforblock の命令と返事を順に組にする
    cmds, reps = [], []
    cur, k = None, None
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur = int(m.group(1))
            continue
        m = re.match(r"> say T(\d)", l)
        if m:
            k = int(m.group(1))
            continue
        if l.startswith("> testforblock"):
            cmds.append((cur, k, "wire" if "redstone_wire" in l else "torch"))
            continue
        if l.startswith("返事") and "testforblock" in l:
            reps.append(l)
    res = {}
    for (c, k, what), r in zip(cmds, reps):
        if c is None or k is None:
            continue
        e = res.setdefault(c, {}).setdefault(k, [0, "?"])
        if what == "wire":
            if "ok=false" in r:
                e[0] += 1
        else:
            t = tile(r)
            e[1] = "-" if t == "air" else short(t[2]) if t else "?"
    for c in sorted(res):
        e, dx = TCASES[c]
        print(f"{e} {dx}\t" + " ".join(f"{v[0]}/{v[1]}" for _, v in sorted(res[c].items())))

if __name__ == "__main__":
    if sys.argv[1] == "target":
        tgen(sys.argv[2])
    elif sys.argv[1] == "tres":
        tres(sys.argv[2])
    elif sys.argv[1] == "gen":
        gen(sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]))
    else:
        res(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5])
