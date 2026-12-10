#!/usr/bin/env python3
"""殴る点検: 武器を 1 つずつ持ってモブを 1 回殴り（!hit）、相手の体力・吹き飛び・音・出来事・武器の傷みを BDS と比べる。

    python3 tools/use-cmp/hit.py gen bds > cmds-bds-hit.txt
    python3 tools/use-cmp/hit.py gen kds > cmds-kds-hit.txt
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 KARO_SND_DATA=1 KARO_SHOW_DATA=1 KARO_SHOW_META=1 KARO_ENT_FINE=1 で流す（1 件 2.5 秒ほど）
    python3 tools/use-cmp/hit.py res bds.log > b.txt; python3 tools/use-cmp/hit.py res kds.log > k.txt
    python3 tools/use-cmp/hit.py cmp b.txt k.txt

- 相手はラクダ（体力 32・おとなしい）。アンデッド特効はハスク、虫特効はクモ。件ごとに出し直す。
- 武器はホットバー 0 に置く（enchant コマンドは手に持つ物に掛かる）。サバイバル。
- 体力は「体力(種類) 値」の行（gt-join-2670 がほかのエンティティの体力を種類つきで出す）。
- 吹き飛びは殴ってから 3 回ぶんの位置の差（相手が歩くと乱れる）。
"""
import re
import sys

X = 6100
MATS = ["wooden", "stone", "copper", "iron", "golden", "diamond", "netherite"]


def cases():
    out = []  # (名前, アイテム, エンチャント, 効果, 相手)
    out.append(("hand", None, [], [], "camel"))
    out.append(("stick", "stick", [], [], "camel"))
    for kind in ("sword", "axe", "pickaxe", "shovel", "hoe", "spear"):
        for m in MATS:
            out.append((f"{m}_{kind}", f"{m}_{kind}", [], [], "camel"))
    out.append(("trident", "trident", [], [], "camel"))
    out.append(("mace", "mace", [], [], "camel"))
    for lv in (1, 3, 5):
        out.append((f"sharp{lv}", "diamond_sword", [("sharpness", lv)], [], "camel"))
    out.append(("axe_sharp5", "iron_axe", [("sharpness", 5)], [], "camel"))
    out.append(("smite5_camel", "diamond_sword", [("smite", 5)], [], "camel"))
    # アンデッド・虫は、襲ってこない相手で（ゾンビ馬 15・ハチ 10）。ハスクは防具 2 の減り方を見る
    out.append(("plain_zombie_horse", "iron_sword", [], [], "zombie_horse"))
    out.append(("smite2_zombie_horse", "iron_sword", [("smite", 2)], [], "zombie_horse"))
    out.append(("plain_bee", "wooden_sword", [], [], "bee"))
    out.append(("bane1_bee", "wooden_sword", [("bane_of_arthropods", 1)], [], "bee"))
    out.append(("plain_husk", "iron_sword", [], [], "husk"))
    out.append(("smite2_husk", "iron_sword", [("smite", 2)], [], "husk"))
    out.append(("plain_spider", "wooden_sword", [], [], "spider"))
    for lv in (1, 2):
        out.append((f"fire{lv}", "diamond_sword", [("fire_aspect", lv)], [], "camel"))
        out.append((f"knock{lv}", "diamond_sword", [("knockback", lv)], [], "camel"))
    out.append(("impaling5", "trident", [("impaling", 5)], [], "camel"))
    out.append(("mace_density5", "mace", [("density", 5)], [], "camel"))
    out.append(("mace_breach4", "mace", [("breach", 4)], [], "camel"))
    for nm, eff in (("strength1", "strength 30 0"), ("strength2", "strength 30 1"), ("weakness1", "weakness 30 0")):
        out.append((f"{nm}_sword", "diamond_sword", [], [eff], "camel"))
        out.append((f"{nm}_hand", None, [], [eff], "camel"))
    for t in ("iron_golem", "cow", "villager", "armor_stand", "boat", "minecart", "item_frame"):
        out.append((f"on_{t}", "iron_sword", [], [], t))
    for t in ("boat", "minecart", "armor_stand"):
        out.append((f"hand_on_{t}", None, [], [], t))
    # 乗り物の丈夫さ（素手 6 回・弱い道具 2 回）
    out.append(("cart_hand6", None, [], [], "minecart", 6))
    out.append(("boat_hand6", None, [], [], "boat", 6))
    out.append(("cart_wood_shovel", "wooden_shovel", [], [], "minecart", 2))
    out.append(("cart_wood_pick", "wooden_pickaxe", [], [], "minecart", 2))
    out.append(("boat_wood_pick", "wooden_pickaxe", [], [], "boat", 2))
    # 続けて 2 回（!hit は 1 回 0.55 秒ほど。無敵の 10 tick は過ぎている）
    out.append(("twice_sword", "diamond_sword", [], [], "camel", 2))
    out.append(("twice_hand_boat", None, [], [], "boat", 2))
    return out


def gen(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false", "clear @s", "gamemode survival",
                          "effect @s clear", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 12 stone", f"fill {X - 6} 120 -6 {X + 6} 126 12 air", f"tp @s {X}.5 120 1.5 0 0"]
    c += floor + ["say w"] * 6 + floor + [f"!at {X}.5 121.62 1.5", "say w"]
    for case in cases():
        nm, item, ench, eff, target = case[:5]
        times = case[5] if len(case) > 5 else 1
        # 襲ってくる相手は出してすぐ殴る（殴られて浮くと、落ちながらの殴り = クリティカルになる）
        wait = 1 if target in ("husk", "spider") else 3
        c += ["effect @s clear", "kill @e[type=!player]", "clear @s"]
        if item:
            c += [f"replaceitem entity @s slot.hotbar 0 {item}"]
        c += [f"enchant @s {e} {lv}" for e, lv in ench]
        if ench:
            # BDS は enchant のあと持ち物を知らせない。古い覚えのまま殴ると捨てられるので、空振りで知らせを引き出す
            c += ["!air 0", "say w"]
        c += [f"effect @s {e} true" for e in eff]
        c += [f"summon {target} {X}.5 120 3.5"] + ["say w"] * wait + [f"say CASE_{nm}"] + [f"!hit 0 {target}"] * times + ["say w", "say w", "say w", "say w", "say END"]
    c += ["kill @e[type=!player]", "gamerule domobspawning true", "say END"]
    print("|".join(c))


def res(path):
    cur = None
    for l in open(path, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur, moves, first, seen = m.group(1), 0, None, set()
            print("##", cur)
            continue
        if cur is None:
            continue
        if l.startswith("> say END"):
            cur = None
            continue
        l = re.sub(r" @[\d:.]+$", "", l)
        l = re.sub(r"rid=\d+", "rid=N", l)
        if "細かく動いた" in l:
            # 殴られた相手の最初の 3 回の動き（最初の位置からの差）
            p = [float(x) for x in re.search(r"位置=\[([^\]]+)\]", l).group(1).split()]
            ty = l.split()[1]
            # 種類の無い物（落ちたアイテム）・経験値は見ない
            if ty.startswith("位置=") or "item" in ty or "xp_orb" in ty:
                continue
            if first is None:
                first = p
            # 動いていない知らせ（向きだけ変わった）は数えない
            if max(abs(p[0] - X - 0.5), abs(p[1] - 120), abs(p[2] - 3.5)) < 0.005:
                continue
            moves += 1
            if moves <= 4:
                print("  動いた %s %d [%.2f %.2f %.2f]" % (ty, moves, p[0] - X - 0.5, p[1] - 120, p[2] - 3.5))
            continue
        m = re.match(r"データ minecraft:(\S*(?:boat|minecart)) rid=N : (1=.*|11=.*)$", l)
        if m:
            print("  丈夫さ %s %s" % (m.group(1), m.group(2)))
            continue
        if re.match(r"音 (ambient|step|mob\.camel\.(stand|sit))|消えた|旗 minecraft:(item|xp_orb)|エンティティ minecraft:(item|xp_orb)|出た minecraft:(item|xp_orb)", l) or "xp_orb" in l:
            continue
        if re.match(r"体力\(|音 |出来事|旗 minecraft|ホットバー 0|持ち物 0/0|エンティティ|出た |物が出た|ノックバック", l):
            l = re.sub(r" 番号=\d+", "", l)
            # 手の物の知らせ: BDS は持ち物まるごと（InventoryContent）、KDS は 1 か所（InventorySlot）で送る。中身だけ比べる
            m = re.match(r"(?:ホットバー 0:|持ち物 0/0:) id=(-?\d+) meta=(\d+) 数=(\d+)\s+(?:nbt=)?map\[(.*)\]$", l)
            if m:
                if not m.group(4):
                    continue
                l = "手の物 id=%s 数=%s %s" % (m.group(1), m.group(3), m.group(4))
            if l.startswith("出来事(場所) 1051"):
                continue
            if l.startswith("物が出た"):
                # 落ちたアイテムの速さは横がでたらめ（位置と上向きだけ比べる）
                l = re.sub(r"速さ=\[\S+ (\S+) \S+\]", r"速さ上=\1", l)
        if re.match(r"体力\(|音 |出来事|旗 minecraft|手の物|エンティティ|出た |物が出た|ノックバック", l) and l not in seen:
            seen.add(l)
            print("  " + re.sub(r"-?\d+\.\d+", lambda m: "%.2f" % float(m.group(0)), l)[:170])


def cmp(a, b):
    def load(f):
        d, cur = {}, None
        for l in open(f):
            l = l.rstrip("\n")
            if l.startswith("## "):
                cur = l[3:]
                d[cur] = []
            elif cur:
                d[cur].append(l.strip())
        return d
    x, y = load(a), load(b)
    same = 0
    for c in x:
        sx, sy = set(x[c]), set(y.get(c, []))
        if sx == sy:
            same += 1
            continue
        print("##", c)
        for l in sorted(sx - sy):
            print("  B:", l)
        for l in sorted(sy - sx):
            print("  K:", l)
    print("同じ", same, "/", len(x))


if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2])
    elif sys.argv[1] == "res":
        res(sys.argv[2])
    else:
        cmp(sys.argv[2], sys.argv[3])
