#!/usr/bin/env python3
"""レールのつながり（曲がり角・坂・T 字・十字・既存の線への足し・レッドストーン）を BDS と KDS で比べる。

    rail.py gen bds|kds > cmds.txt      （KARO_CMDS_FILE に渡す。gt-join-2670 の cmd モード）
    rail.py res <ログ> > 結果           （BDS と KDS の結果を diff する）

場面ごとに x を 8 おきにずらし、石の床（y=119）の上の面をクリックしてレールを置く。
置く人の向きは !look の yaw（0=南・90=西・180=北・-90=東）。結果は場面ごとに、最後に見えたブロックの番号（UpdateBlock・UpdateSubChunkBlocks）。
"""
import os, re, sys, subprocess

X0 = 9000
STEP = 8
R, G, D, A = 0, 1, 2, 3   # ホットバー: 普通・パワード・ディテクター・アクティベーター

def p(slot, dx, dz, yaw=0, dy=0):
    return ("p", slot, dx, dy, dz, yaw)

def at_e():
    """立つ所を東（x+3.5, z+0.5）に（南側に石を置く場面で、石の陰の面を KDS が断らないように）"""
    return ("e",)

def c(s):
    return ("c", s)

S, W, N, E = 0, 90, 180, -90
SC = {
    # 1 本（置く人の向き）
    "one_s": [p(R, 0, 0, S)], "one_w": [p(R, 0, 0, W)], "one_n": [p(R, 0, 0, N)], "one_e": [p(R, 0, 0, E)],
    "one_44": [p(R, 0, 0, 44)], "one_46": [p(R, 0, 0, 46)], "one_134": [p(R, 0, 0, 134)], "one_136": [p(R, 0, 0, 136)],
    "one_-44": [p(R, 0, 0, -44)], "one_-46": [p(R, 0, 0, -46)], "one_-134": [p(R, 0, 0, -134)], "one_-136": [p(R, 0, 0, -136)],
    "gold_s": [p(G, 0, 0, S)], "gold_e": [p(G, 0, 0, E)],
    # 2 本の線（向きと逆に置いても線になる）
    "line_ns_facee": [p(R, 0, 0, E), p(R, 0, 1, E)],
    "line_ew_faces": [p(R, 0, 0, S), p(R, 1, 0, S)],
    "line3_ns": [p(R, 0, 0, E), p(R, 0, 1, E), p(R, 0, 2, E)],
    # L 字（角を先に・後に）
    "L_se_first": [p(R, 0, 0), p(R, 1, 0), p(R, 0, 1)],
    "L_se_last": [p(R, 1, 0), p(R, 0, 1), p(R, 0, 0)],
    "L_sw_last": [p(R, -1, 0), p(R, 0, 1), p(R, 0, 0)],
    "L_ne_last": [p(R, 1, 0), p(R, 0, -1), p(R, 0, 0)],
    "L_nw_last": [p(R, -1, 0), p(R, 0, -1), p(R, 0, 0)],
    "L_nw_last_e": [p(R, -1, 0, E), p(R, 0, -1, E), p(R, 0, 0, E)],
    # T 字（真ん中を最後に・向きを変えて）
    "T_nse_s": [p(R, 0, -1), p(R, 0, 1), p(R, 1, 0), p(R, 0, 0, S)],
    "T_nse_e": [p(R, 0, -1), p(R, 0, 1), p(R, 1, 0), p(R, 0, 0, E)],
    "T_nsw_s": [p(R, 0, -1), p(R, 0, 1), p(R, -1, 0), p(R, 0, 0, S)],
    "T_nsw_e": [p(R, 0, -1), p(R, 0, 1), p(R, -1, 0), p(R, 0, 0, E)],
    "T_wen_s": [p(R, -1, 0), p(R, 1, 0), p(R, 0, -1), p(R, 0, 0, S)],
    "T_wen_e": [p(R, -1, 0), p(R, 1, 0), p(R, 0, -1), p(R, 0, 0, E)],
    "T_wes_s": [p(R, -1, 0), p(R, 1, 0), p(R, 0, 1), p(R, 0, 0, S)],
    "T_wes_e": [p(R, -1, 0), p(R, 1, 0), p(R, 0, 1), p(R, 0, 0, E)],
    # 十字
    "X_s": [p(R, 0, -1), p(R, 0, 1), p(R, -1, 0), p(R, 1, 0), p(R, 0, 0, S)],
    "X_e": [p(R, 0, -1), p(R, 0, 1), p(R, -1, 0), p(R, 1, 0), p(R, 0, 0, E)],
    # 既存の線に足す（真ん中は 2 本つながっているので変わらない・端は曲がる）
    "add_mid": [p(R, 0, -1), p(R, 0, 0), p(R, 0, 1), p(R, 1, 0, S)],
    "add_end": [p(R, 0, -1), p(R, 0, 0), p(R, 1, 0, S)],
    "add_end_w": [p(R, 0, -1), p(R, 0, 0), p(R, -1, 0, S)],
    # 角の外へ足す
    "corner_then": [p(R, 1, 0), p(R, 0, 1), p(R, 0, 0), p(R, -1, 0), p(R, 0, -1)],
    # 坂（上の段のレールへ）
    "slope_s_last": [c("setblock {x} 120 2 stone"), p(R, 0, 0), p(R, 0, 1), p(R, 0, 2, S, 1)],
    "slope_s_first": [c("setblock {x} 120 2 stone"), p(R, 0, 2, S, 1), p(R, 0, 1), p(R, 0, 0)],
    "slope_n_last": [at_e(), c("setblock {x} 120 -1 stone"), p(R, 0, 1), p(R, 0, 0), p(R, 0, -1, S, 1)],
    "slope_e_last": [c("setblock {x+1} 120 0 stone"), p(R, -1, 0, E), p(R, 0, 0, E), p(R, 1, 0, E, 1)],
    "slope_w_first": [c("setblock {x-1} 120 0 stone"), p(R, -1, 0, E, 1), p(R, 0, 0, S)],
    "slope_single": [c("setblock {x} 120 1 stone"), p(R, 0, 1, S, 1), p(R, 0, 0, E)],
    "slope_both": [at_e(), c("setblock {x} 120 1 stone"), c("setblock {x} 120 -1 stone"), p(R, 0, 1, S, 1), p(R, 0, -1, S, 1), p(R, 0, 0, E)],
    "slope_corner": [c("setblock {x} 120 1 stone"), p(R, 0, 1, S, 1), p(R, 1, 0, S), p(R, 0, 0, S)],
    "slope_gold": [c("setblock {x} 120 1 stone"), p(G, 0, 1, S, 1), p(G, 0, 0, E)],
    # 下の段へ（下のレールの方が坂になる）
    "down_s": [at_e(), c("setblock {x} 120 0 stone"), p(R, 0, 0, E, 1), p(R, 0, 1, E)],
    # パワード・ディテクター・アクティベーターは曲がらない
    "gold_L": [p(G, 1, 0), p(G, 0, 1), p(G, 0, 0, S)],
    "gold_L_e": [p(G, 1, 0), p(G, 0, 1), p(G, 0, 0, E)],
    "gold_T": [p(G, -1, 0), p(G, 1, 0), p(G, 0, 1), p(G, 0, 0, S)],
    "det_L": [p(D, 1, 0), p(D, 0, 1), p(D, 0, 0, S)],
    "act_L": [p(A, 1, 0), p(A, 0, 1), p(A, 0, 0, E)],
    "mix_L": [p(G, 1, 0), p(D, 0, 1), p(R, 0, 0, S)],
    "mix_L2": [p(R, 0, 0, S), p(G, 1, 0, E), p(A, 0, 1, S)],
    "gold_line": [p(G, 0, 0, E), p(G, 0, 1, E)],
    # レッドストーン（T 字の向きが変わる）: 下の床をレッドストーンブロックに・戻す
    "rs_T_wes": [p(R, -1, 0), p(R, 1, 0), p(R, 0, 1), p(R, 0, 0, S), c("setblock {x} 119 0 redstone_block"), c("say w"), c("say w"), c("say RS_OFF"), c("setblock {x} 119 0 stone")],
    "rs_T_nse": [p(R, 0, -1), p(R, 0, 1), p(R, 1, 0), p(R, 0, 0, S), c("setblock {x} 119 0 redstone_block"), c("say w"), c("say w"), c("say RS_OFF"), c("setblock {x} 119 0 stone")],
    "rs_T_wen": [p(R, -1, 0), p(R, 1, 0), p(R, 0, -1), p(R, 0, 0, S), c("setblock {x} 119 0 redstone_block"), c("say w"), c("say w"), c("say RS_OFF"), c("setblock {x} 119 0 stone")],
    "rs_X": [p(R, 0, -1), p(R, 0, 1), p(R, -1, 0), p(R, 1, 0), p(R, 0, 0, S), c("setblock {x} 119 0 redstone_block"), c("say w"), c("say w"), c("say RS_OFF"), c("setblock {x} 119 0 stone")],
    # 先に信号のある所へ置く
    "rs_pre_T": [c("setblock {x} 119 0 redstone_block"), p(R, -1, 0), p(R, 1, 0), p(R, 0, 1), p(R, 0, 0, S)],
    # 隣を壊しても形は変わらない
    "break_nb": [p(R, 1, 0), p(R, 0, 1), p(R, 0, 0), c("setblock {x+1} 120 0 air")],
    # 壊したあとに新しく足す（1 本になった角の端）
    # 向きの確かめ（!look が置く人の向きとして効いているか: 階段は向きで変わる）
    "stair_e": [p(4, 0, 0, E)], "stair_s": [p(4, 0, 0, S)],
    # 坂の上下に T・両側が上の段
    "slope_T": [c("setblock {x} 120 1 stone"), p(R, 0, 1, S, 1), p(R, -1, 0), p(R, 1, 0), p(R, 0, 0, S)],
    "slope_ew_both": [c("setblock {x+1} 120 0 stone"), c("setblock {x-1} 120 0 stone"), p(R, 1, 0, S, 1), p(R, -1, 0, S, 1), p(R, 0, 0, S)],
    "rebuild": [p(R, 1, 0), p(R, 0, 1), p(R, 0, 0), c("setblock {x+1} 120 0 air"), p(R, -1, 0, S)],
}

def gen(kind):
    na, nw = (100, 14) if kind == "bds" else (50, 4)
    out = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule randomtickspeed 0",
                           "kill @e[type=!player]", "clear @s", "gamemode survival", f"tp @s {X0}.5 120 -2.5"] + ["say w"] * nw
    for i, (name, steps) in enumerate(SC.items()):
        x = X0 + STEP * i
        fx = lambda s: s.replace("{x+1}", str(x + 1)).replace("{x-1}", str(x - 1)).replace("{x}", str(x))
        out += [f"tp @s {x}.5 120 -2.5"] + ["say w"] * (3 if kind == "bds" else 1)
        out += [f"fill {x - 3} 119 -3 {x + 3} 119 3 stone", f"fill {x - 3} 120 -3 {x + 3} 123 3 air"]
        for slot, it in enumerate(["rail", "golden_rail", "detector_rail", "activator_rail", "oak_stairs"]):
            out.append(f"replaceitem entity @s slot.hotbar {slot} {it} 64")
        if steps and steps[0][0] == "e":
            out += [f"tp @s {x + 3}.5 120 0.5", "say w", f"!at {x + 3}.5 121.62 0.5", "say w", f"say CASE_{name}"]
            steps = steps[1:]
        else:
            out += [f"!at {x}.5 121.62 -2.5", "say w", f"say CASE_{name}"]
        for st in steps:
            if st[0] == "c":
                out.append(fx(st[1]))
                continue
            _, slot, dx, dy, dz, yaw = st
            out += [f"!look {yaw} 60", f"!use {slot} {x + dx} {119 + dy} {dz} 1"]
        out += ["say w", "say w", "say w", "say END"]
    out += ["gamerule domobspawning true", "gamerule randomtickspeed 1", "say END"]
    print("|".join(out))

def res(log):
    xs = {name: X0 + STEP * i for i, name in enumerate(SC)}
    known = {}
    cur = None
    snap = {}
    rids = set()
    def take(tag):
        x = xs[cur]
        d = {}
        for (px, py, pz), r in known.items():
            if abs(px - x) <= 3 and abs(pz) <= 3 and 120 <= py <= 122:
                d[(px - x, py, pz)] = r
        snap[tag] = d
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        l = re.sub(r" @[0-9:.]+$", "", l)
        m = re.match(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m:
            known[(int(m.group(1)), int(m.group(2)), int(m.group(3)))] = int(m.group(4))
            continue
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur = m.group(1)
            continue
        if cur and l.startswith("> say RS_OFF"):
            take(cur + "/on")
        if cur and l.startswith("> say END"):
            take(cur)
            cur = None
    for d in snap.values():
        rids.update(d.values())
    names = decode(sorted(rids))
    for tag in sorted(snap, key=lambda t: (xs[t.split("/")[0]], t)):
        print("== " + tag)
        for k in sorted(snap[tag]):
            n = names.get(snap[tag][k], str(snap[tag][k]))
            if "rail" in n or "stairs" in n:
                print(f"  {k[0]:+d} {k[1]} {k[2]:+d} {n}")

def decode(rids):
    if not rids:
        return {}
    exe = os.environ.get("KARO_WORLDGEN", "/srv/bulk/work/kds-target-l/release/karo-worldgen")
    try:
        o = subprocess.run([exe, "rid"] + [str(r) for r in rids], capture_output=True, text=True, timeout=60).stdout
    except Exception:
        return {}
    out = {}
    for l in o.splitlines():
        m = re.match(r"(\d+)\s+(.*)", l.strip())
        if m:
            s = m.group(2)
            s = re.sub(r"minecraft:", "", s)
            out[int(m.group(1))] = s
    return out

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2])
    else:
        res(sys.argv[2])
