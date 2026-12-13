#!/usr/bin/env python3
"""目のマスに「水を含んだブロック」を置いて、息が減るか・傷を受けるかを BDS と KDS で比べる（12/13）。

使い方:
  eyewater.py list                       対象のブロック（KDS の表で当たり判定が 1×1×1 でない状態を持つ物）を並べる
  eyewater.py gen <bot番号> <bot数> [名前...]  probe の台本（| 区切り）を出す。名前を渡せばその物だけ
  eyewater.py sum <bot のログ...> [--server <サーバーのログ>]   ブロックごとに 息が減ったか・傷・置けたか/水を含んだか を TSV で出す
  eyewater.py cmp <BDS の TSV> <KDS の TSV>   食い違いだけを出す

bot は gt-join の probe（/srv/bulk/work/fix-farmoff-run/gtj。KARO_PROBE に台本）。置けたか/水を含んだかは、
試験パック ohtest の `/scriptevent oh:wl x y z`（block.isWaterlogged をコンソールへ出す）で見る。
1 体ごとに専用の柱（まわり・足のマス・目の上はガラス・目のマス=Y+1）と休む柱を使う。
"""
import json, os, re, sys, collections

HERE = os.path.dirname(os.path.abspath(__file__))
DF = os.path.join(HERE, "../../data/vanilla/1.26.66/dragonfly.json")
SKIP = {"air", "water", "flowing_water", "lava", "flowing_lava", "bubble_column", "moving_block", "piston_arm_collision",
        "sticky_piston_arm_collision", "fire", "soul_fire", "portal", "end_portal", "end_gateway", "structure_void",
        "barrier", "light_block", "invisible_bedrock", "border_block", "allow", "deny", "unknown", "info_update", "info_update2",
        "reserved6", "client_request_placeholder_block", "frosted_ice"}
Y, Z = 100, 600


def blocks():
    d = json.load(open(DF))["blocks"]
    by = collections.OrderedDict()
    for e in d:
        by.setdefault(e["name"], []).append(e)
    out = []
    for n, v in by.items():
        short = n.split(":", 1)[1]
        if short in SKIP or short.startswith("light_block") or short.startswith("element_"):
            continue
        if any(e.get("boxes") != [[0, 0, 0, 1, 1, 1]] for e in v):
            out.append((short, v[0].get("boxes") or []))
    return out


def gen(bot, nbots, names):
    X = 1000 + 10 * bot
    s = ["/gamemode survival @s", "/gamerule drowningdamage true", "/time set noon", "/weather clear", "/gamerule doweathercycle false",
         "/gamerule falldamage false", "/difficulty normal",
         f"/tp @s {X+3} {Y+30} {Z}", f"!pos {X+3.5} {Y+30} {Z+0.5}", "!wait 1500",
         f"/fill {X-1} {Y-1} {Z-1} {X+4} {Y+3} {Z+1} glass", f"/fill {X} {Y} {Z} {X} {Y+2} {Z} air", f"/fill {X+3} {Y} {Z} {X+3} {Y+2} {Z} air",
         f"/tp @s {X+3} {Y} {Z}", f"!pos {X+3.5} {Y} {Z+0.5}", "!wait 1500"]
    for i, n in enumerate(names):
        if i % nbots != bot:
            continue
        # 足のマスと目の上はガラス（ろうそく・海草・つり下げる物などの支え。息は目のマスだけで決まる＝BDS で足のマスの石・ガラスは関係なかった）
        # KARO_EW_FEET=air なら足のマスは空気（BDS は這う姿勢になり、目が足もと +0.4 に下がる場面を見る。支えの要る物は壊れる）
        feet = os.environ.get("KARO_EW_FEET", "glass")
        s += [f"/fill {X} {Y} {Z} {X} {Y+2} {Z} air", f"/setblock {X} {Y} {Z} {feet}", f"/setblock {X} {Y+2} {Z} glass",
              f"/setblock {X} {Y+1} {Z} water", f"/setblock {X} {Y+1} {Z} {n}", "!wait 250",
              f"/scriptevent oh:wl {X} {Y+1} {Z}", f"!say B {n}", f"/tp @s {X} {Y} {Z}", f"!pos {X+0.5} {Y} {Z+0.5}", "!wait 1500",
              f"/scriptevent oh:wl {X} {Y+1} {Z}", "!say 休み", f"/tp @s {X+3} {Y} {Z}", f"!pos {X+3.5} {Y} {Z+0.5}",
              "/effect @s instant_health 1 5", "!wait 1500"]
    s.append("!say 終わり")
    return "|".join(s)


def summ(logs, server):
    res = collections.OrderedDict()
    for f in logs:
        cur = None
        last_air = None
        for l in open(f, encoding="utf-8", errors="replace"):
            m = re.match(r"PR\s+([\d.]+) ==== (.*)", l)
            if m:
                lab = m.group(2).strip()
                cur = lab[2:] if lab.startswith("B ") else None
                if cur:
                    res[cur] = {"start": last_air, "min": last_air, "drop": 0, "hurt": 0, "died": 0, "log": f}
                continue
            m = re.match(r"PR\s+[\d.]+ \[(.*?)\] 息 (-?\d+)", l)
            if m:
                a = int(m.group(2))
                if cur and m.group(1) == "B " + cur:
                    r = res[cur]
                    if last_air is not None and a < last_air:
                        r["drop"] += 1
                    r["min"] = a if r["min"] is None else min(r["min"], a)
                last_air = a
                continue
            if cur and re.match(r"PR\s+[\d.]+ \[B .*?\] 出来事 2 ", l):
                res[cur]["hurt"] += 1
            if cur and re.search(r"\[B .*?\] 死", l):
                res[cur]["died"] += 1
    wl = collections.defaultdict(list)
    if server:
        for l in open(server, encoding="utf-8", errors="replace"):
            m = re.search(r"WL (-?\d+) (-?\d+) (-?\d+) (\S+) (\S+)", l)
            if m:
                wl[int(m.group(1))].append((m.group(4).replace("minecraft:", ""), m.group(5)))
    # oh:wl はブロックごとに 2 回（置いた直後・測り終わり）。ログは bot 番号の順に渡す（bot n の柱は x=1000+10n）
    for bot, f in enumerate(logs):
        mine = [n for n in res if res[n].get("log") == f]
        got = wl.get(1000 + 10 * bot, [])
        for i, n in enumerate(mine):
            pair = got[2 * i: 2 * i + 2]
            res[n]["wl"] = [x for p in pair for x in p] + ["?"] * (4 - 2 * len(pair))
    print("block\tair_drop\thurt\tdied\tbefore\tbefore_wl\tafter\tafter_wl")
    for n, r in res.items():
        print("\t".join([n, "yes" if r["drop"] >= 3 else "no", str(r["hurt"]), str(r["died"])] + r.get("wl", ["?"] * 4)))


def cmp(fa, fb):
    def rd(f):
        return {l.split("\t")[0]: l.rstrip("\n").split("\t") for l in open(f) if not l.startswith("block\t")}
    a, b = rd(fa), rd(fb)
    print("block\tBDS(息/傷/置いた/水)\tKDS(息/傷)")
    for n in a:
        if n not in b:
            print(f"{n}\t{'/'.join(a[n][1:3])}\tKDS に無し"); continue
        x, y = a[n], b[n]
        if x[1] != y[1] or (x[2] != "0") != (y[2] != "0"):
            print(f"{n}\t{x[1]}/{x[2]}/{x[6]}/{x[7]}\t{y[1]}/{y[2]}")


if __name__ == "__main__":
    a = sys.argv[1:]
    if not a:
        print(__doc__); sys.exit(1)
    if a[0] == "list":
        for n, b in blocks():
            print(n, json.dumps(b))
    elif a[0] == "gen":
        names = a[3:] or [n for n, _ in blocks()]
        print(gen(int(a[1]), int(a[2]), names))
    elif a[0] == "sum":
        server = None
        if "--server" in a:
            i = a.index("--server"); server = a[i + 1]; a = a[:i] + a[i + 2:]
        summ(a[1:], server)
    elif a[0] == "cmp":
        cmp(a[1], a[2])
