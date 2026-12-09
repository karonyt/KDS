#!/usr/bin/env python3
"""ブロック表の点検: KDS の表の全ブロックを BDS に setblock させ、返ってきた番号（状態のハッシュ）が KDS の表にあるかを見る。

    target/release/karo-worldgen defaults > defaults.txt
    python3 tools/use-cmp/defaults.py gen defaults.txt 1500 > cmds.txt        # KARO_CMDS に入れて gt-join-2670 の cmd モードで BDS に流す（KARO_CMD_GAP=260）
    python3 tools/use-cmp/defaults.py check defaults.txt 1500 bds.log          # 表に無い番号（＝状態の持ち方が変わったブロック）を出す

BDS は読み込まれていない所への setblock を断る（outOfWorld）。プレイヤーの近く（±24）に並べ、着いてから 30 回ほど待ってから置く。
コマンドで置けない名前（教育版・double_slab など）は「返事なし」になる。番号が表にあって状態だけ違うもの（向き・乱数の age）は問題ない。
12/10 に 26.70.3 で流して、表に無かったのは unpowered_repeater・powered_repeater（locked が増えた）と scaffolding（bottom が増えた）。
足し方は tools/build-all/patch-states-2670.py。
"""
import re, subprocess, sys

mode, path, x0 = sys.argv[1], sys.argv[2], int(sys.argv[3])
names = [l.split()[0] for l in open(path)]
kd = {l.split()[0]: int(l.split()[1]) for l in open(path)}
COLS = 24


def cell(i):
    return x0 - 24 + 2 * (i % COLS), 200 + 3 * (i // (COLS * COLS)), -24 + 2 * ((i // COLS) % COLS)


if mode == "gen":
    c = ["say a"] * 30 + ["weather clear", "gamemode creative", f"tp @s {x0}.5 181 0.5"] + ["say w"] * 30
    c += [f"fill {x0 - 4} 180 -4 {x0 + 4} 180 4 glass", f"tp @s {x0}.5 181 0.5"] + ["say w"] * 10
    for i, n in enumerate(names):
        x, y, z = cell(i)
        c.append(f"setblock {x} {y} {z} {n.replace('minecraft:', '')}")
    print("|".join(c + ["say w", "say w", "say END"]))
else:
    pos = {cell(i): n for i, n in enumerate(names)}
    first = {}
    for l in open(sys.argv[4], errors="replace"):
        m = re.search(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m:
            k = (int(m.group(1)), int(m.group(2)), int(m.group(3)))
            if k in pos and k not in first:
                first[k] = int(m.group(4))
    diff = [(n, first[k]) for k, n in pos.items() if k in first and first[k] != kd[n]]
    out = subprocess.run(["target/release/karo-worldgen", "rid"] + [str(h) for _, h in diff], capture_output=True, text=True).stdout.strip().split("\n") if diff else []
    unknown = [(n, h) for (n, h), l in zip(diff, out) if l.endswith("?")]
    print(f"一致 {sum(1 for k, n in pos.items() if first.get(k) == kd[n])}・状態だけ違う {len(diff) - len(unknown)}・返事なし {len(pos) - len(first)}・表に無い番号 {len(unknown)}")
    for n, h in unknown:
        print("  表に無い:", n, h)
