#!/usr/bin/env python3
"""ディスペンサーの点検: 全アイテムを 1 つずつディスペンサーに入れて動かし、起きたこと（出た物・出たモブ・置かれたブロック・音）を比べる。

    python3 tools/use-cmp/disp.py gen items.txt 6500 bds 0 2000 > cmds-bds.txt   # BDS 用（kds なら待ちが短い）
      → KARO_ENT_FINE=1 KARO_SND_DATA=1 KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で流す（10 件まとめて 5 秒ほど）
    python3 tools/use-cmp/disp.py res items.txt 6500 0 2000 <ログ> > b.txt       # 同じ並びで読む → diff

- items.txt は `karo-worldgen items` の出力（番号 名前）。
- 1 回に 10 台（x を 8 ずつ空けて並べる。南向き・前は石の床の上の空気）。後ろに赤石ブロックを 1 列 fill して同時に動かし、起きたことを x で件に分ける。
- 人はクリエイティブで離れて立つ（出たモブに狙われない・落ちた物を拾わない）。夜にしておく（日に焼けない）。
"""
import re, sys

N, STEP = 10, 8
SKIP = {"ender_dragon_spawn_egg", "wither_spawn_egg"}

def names(path, start, count):
    out = []
    for l in open(path):
        s = l.split()[1].replace("minecraft:", "") if len(l.split()) > 1 else ""
        if not s or ":" in s or s in SKIP or s.startswith("element_"):
            continue
        out.append(s)
    return sorted(set(out))[start:start + count]

def gen(path, X, kind, start, count):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    x1 = X + STEP * (N - 1)
    px = X + STEP * N // 2
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 18000", "gamerule tntexplodes true", "gamerule domobspawning false", "gamerule randomtickspeed 0",
         "difficulty normal", "gamemode creative", f"tp @s {px}.5 122 14.5 180 0"] + ["say w"] * nw
    def floor():
        return [f"fill {X - 8} 119 -4 {x1 + 8} 119 10 stone", f"fill {X - 8} 120 -4 {x1 + 8} 125 10 air"]
    c += [f"fill {X - 8} 119 -4 {x1 + 8} 119 10 glass"] + floor() + [f"fill {px} 120 14 {px} 121 14 stone", f"tp @s {px}.5 122 14.5 180 0"] + ["say w"] * 8
    # 立ち位置を入力で知らせる（KDS は入力が来るまで tp 先のチャンクを送らないので、ブロックの変化・矢が見えない）
    c += [f"!at {px}.5 123.62 14.5", "!hold 3", "say w", "say w"]
    ns = names(path, start, count)
    for b in range(0, len(ns), N):
        part = ns[b:b + N]
        c += floor()
        for k, n in enumerate(part):
            x = X + STEP * k
            c += [f"setblock {x} 120 -1 dispenser [\"facing_direction\"=3]", f"replaceitem block {x} 120 -1 slot.container 0 {n} 1"]
        c += ["say w", f"say CASE_{b}", f"fill {X} 120 -2 {x1} 120 -2 redstone_block"] + ["say w"] * 9 + ["say END", "kill @e[type=!player]", "say w", "kill @e[type=!player]"]
    c += floor() + ["gamerule domobspawning true", "gamerule randomtickspeed 1", "gamemode survival", "say END"]
    print("|".join(c))

def num(s):
    return [float(v) for v in s.split()]

def res(path, X, start, count, log):
    ns = names(path, start, count)
    cur, cells, pend = None, None, None
    def cell(x):
        k = int((x - X + STEP / 2) // STEP)
        return k if 0 <= k < N else None
    def rel(p, k, nd=2):
        return "[" + " ".join(f"{v:.{nd}f}" for v in (p[0] - X - STEP * k, p[1], p[2])) + "]"
    def flush():
        for k in range(N):
            if cur + k < len(ns):
                print("##", ns[cur + k])
                for e in sorted(cells[k]):
                    print("  " + e)
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        l = re.sub(r" @\d+:[\d.]+$", "", l)
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur, cells, pend = int(m.group(1)), [[] for _ in range(N)], None
            continue
        if cur is None:
            continue
        if l.startswith("> say END"):
            flush()
            cur = None
            continue
        m = re.match(r"物が出た: id=(-?\d+) 数=(\d+) \[([^\]]+)\]", l)
        if m:
            p = num(m.group(3))
            k = cell(p[0])
            if k is not None:
                # 出た所は比べない（BDS は 1〜2 tick 動いてから知らせることがある）
                cells[k].append(f"物 id={m.group(1)} 数={m.group(2)}")
            continue
        m = re.match(r"出来事\(場所\) (\d+) data=(-?\d+) \[([^\]]+)\]", l)
        if m:
            p = num(m.group(3))
            k = cell(p[0])
            if k is not None:
                cells[k].append(f"出来事 {m.group(1)} data={m.group(2)} {rel(p, k)}")
            continue
        m = re.match(r"音 (\S+) \[([^\]]+)\] data=(-?\d+) ent=\"([^\"]*)\"", l)
        if m:
            p = num(m.group(2))
            k = cell(p[0])
            if k is not None:
                e = m.group(4)
                cells[k].append(f"音 {m.group(1)} {rel(p, k)} data={m.group(3)} ent={'' if e == ':' else e}")
            continue
        m = re.match(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m:
            x, y, z = int(m.group(1)), int(m.group(2)), int(m.group(3))
            k = cell(x)
            # ディスペンサー自身（triggered_bit）と赤石ブロックは比べない（KDS はまとめて送るので UpdateBlock に出ない）
            if k is not None and z >= 0:
                cells[k].append(f"ブロック [{x - X - STEP * k} {y} {z}] -> {m.group(4)}")
            continue
        m = re.match(r"ブロックエンティティ \[(-?\d+) (-?\d+) (-?\d+)\] (.*)", l)
        if m:
            x = int(m.group(1))
            k = cell(x)
            if k is not None:
                body = re.sub(r"\bx:-?\d+", "x:N", m.group(4))
                cells[k].append(f"ブロックエンティティ [{x - X - STEP * k} {m.group(2)} {m.group(3)}] {body[:200]}")
            continue
        m = re.match(r"出た (\S+) rid=", l)
        if m:
            pend = m.group(1)
            continue
        m = re.match(r"細かく (\S+) 位置=\[([^\]]+)\] 速さ=\[([^\]]+)\]", l)
        if m and pend == m.group(1):
            p, v = num(m.group(2)), num(m.group(3))
            k = cell(p[0])
            if k is not None:
                cells[k].append(f"出た {pend} {rel(p, k)} 速さ=[{v[0]:.1f} {v[1]:.1f} {v[2]:.1f}]")
            pend = None
            continue

if __name__ == "__main__":
    a = sys.argv
    if a[1] == "gen":
        gen(a[2], int(a[3]), a[4], int(a[5]), int(a[6]))
    else:
        res(a[2], int(a[3]), int(a[4]), int(a[5]), a[6])
