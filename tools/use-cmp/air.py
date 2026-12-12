#!/usr/bin/env python3
"""何もない所へ使う点検: ブロックでないアイテムを 1 つずつ持って空中で使い（!air）、起きたこと（音・出た物・持ち物・出来事）を比べる。

    python3 tools/use-cmp/air.py gen bds items.txt [始め 件数] > cmds-bds-air.txt
    python3 tools/use-cmp/air.py gen kds items.txt [始め 件数] > cmds-kds-air.txt
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 KARO_SND_DATA=1 で流す（1 件 1.3 秒ほど）
    python3 tools/use-cmp/norm.py bds.log > b.txt; python3 tools/use-cmp/norm.py kds.log > k.txt; python3 tools/use-cmp/cmp.py b.txt k.txt

- items.txt は `karo-worldgen items` の出力（番号 名前）。番号が 256 以上（ブロックでない物）だけを使う。
- サバイバル・満腹で 1 回だけ使う。食べ物は食べ始めない（いつでも食べられる物だけ始まる）。食べ終わり・弓を放つなどは `hold` の件で見る。
- 件ごとに持つ場所を 2 と 3 で入れ替える（!air は同じ場所を続けて使うとき持ち替えを送らないため）。エンダーパールで飛ぶので毎回 tp で戻す。
"""
import os, sys

X = 6100


def names(path, start, count):
    out = []
    for l in open(path):
        p = l.split()
        if len(p) < 2:
            continue
        try:
            n = int(p[0])
        except ValueError:
            continue
        s = p[1].replace("minecraft:", "")
        # AIR_ADDON=n: アドオンのアイテム（名前空間つき）だけを n 個おきに
        if os.environ.get("AIR_ADDON"):
            if n >= 256 and ":" in s:
                out.append(s)
            continue
        if n < 256 or ":" in s or s.endswith("command_block_minecart"):
            continue
        out.append(s)
    out = sorted(set(out))
    if os.environ.get("AIR_ADDON"):
        out = out[::int(os.environ["AIR_ADDON"])]
    return out[start:start + count]


def head(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false", "clear @s", "gamemode survival",
                          "effect @s clear", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 12 glass", f"fill {X - 6} 119 -6 {X + 6} 119 12 stone", f"fill {X - 6} 120 -6 {X + 6} 126 12 air", f"tp @s {X}.5 120 1.5 0 0"]
    return c + floor + ["say w"] * 6 + floor + [f"!at {X}.5 121.62 1.5", "say w"]


def gen(kind, path, start, count):
    c = head(kind)
    for i, n in enumerate(names(path, start, count)):
        slot = 2 + i % 2
        c += ["clear @s", f"replaceitem entity @s slot.hotbar {slot} {n} 1", f"say CASE_{n}", f"!air {slot}", "say w", "!inv", "say END", f"tp @s {X}.5 120 1.5 0 0"]
        if i % 20 == 19:
            c += ["kill @e[type=!player]", f"fill {X - 6} 120 -6 {X + 6} 126 12 air", "effect @s clear", f"!at {X}.5 121.62 1.5"]
    print("|".join(c + ["kill @e[type=!player]", "gamerule domobspawning true", "gamerule mobgriefing true", "gamerule dodaylightcycle true", "say w", "say END"]))


# 押し続ける使い方: (名前, 持つ物, 準備のコマンド, 手順)。手順は !air・!release・say w の並び（{s} は持つ場所）
FOODS = ["apple", "bread", "cooked_beef", "dried_kelp", "golden_apple", "enchanted_golden_apple", "chorus_fruit", "honey_bottle", "milk_bucket", "potion", "suspicious_stew",
         "rotten_flesh", "spider_eye", "pufferfish", "poisonous_potato", "mushroom_stew", "rabbit_stew", "beetroot_soup", "sweet_berries", "glow_berries", "cookie", "melon_slice",
         "golden_carrot", "chicken", "ominous_bottle"]
HOLD = (
    [(f"eat1_{f}", f, [], ["!air {s} 40", "say w"]) for f in FOODS]                                       # 押し続けるだけ（2 秒）
    + [(f"eat2_{f}", f, [], ["!air {s} 33", "!air {s} 6", "say w"]) for f in FOODS]                      # 1.65 秒のあと、もう一度使う
    + [(f"short_{f}", f, [], ["!air {s} 10", "!release {s}", "say w"]) for f in ["apple", "potion"]]       # 途中でやめる
    + [
        ("bow_full", "bow", ["replaceitem entity @s slot.hotbar 6 arrow 8"], ["!air {s} 25", "!release {s}", "say w", "say w"]),
        ("bow_short", "bow", ["replaceitem entity @s slot.hotbar 6 arrow 8"], ["!air {s} 5", "!release {s}", "say w", "say w"]),
        ("bow_noarrow", "bow", [], ["!air {s} 25", "!release {s}", "say w"]),
        ("bow_tipped", "bow", ["replaceitem entity @s slot.hotbar 6 arrow 8 6"], ["!air {s} 25", "!release {s}", "say w", "say w"]),
        ("crossbow_load", "crossbow", ["replaceitem entity @s slot.hotbar 6 arrow 8"], ["!air {s} 30", "!release {s}", "say w", "!inv", "!air {s} 6", "say w", "say w"]),
        ("crossbow_short", "crossbow", ["replaceitem entity @s slot.hotbar 6 arrow 8"], ["!air {s} 8", "!release {s}", "say w", "!inv"]),
        ("crossbow_rocket", "crossbow", ["replaceitem entity @s slot.weapon.offhand 0 firework_rocket 4"], ["!air {s} 30", "!release {s}", "say w", "!inv", "!air {s} 6", "say w", "say w"]),
        ("trident_throw", "trident", [], ["!air {s} 15", "!release {s}", "say w", "say w"]),
        ("trident_short", "trident", [], ["!air {s} 3", "!release {s}", "say w"]),
        ("shield", "shield", [], ["!air {s} 20", "!release {s}", "say w"]),
        ("spyglass", "spyglass", [], ["!air {s} 20", "!release {s}", "say w"]),
        ("brush_air", "brush", [], ["!air {s} 20", "!release {s}", "say w"]),
        ("goat_horn_twice", "goat_horn", [], ["!air {s} 6", "!air {s} 6", "say w"]),
        ("ender_pearl_twice", "ender_pearl", [], ["!air {s} 4", "!air {s} 4", "say w", "say w"]),
    ]
)


def gen2(kind):
    """押し続ける使い方（食べる・飲む・弓・クロスボウ・トライデント）。食べる前に空腹の効果でお腹を減らす。"""
    c = head(kind)
    for i, (name, item, prep, steps) in enumerate(HOLD):
        slot = 2 + i % 2
        c += ["clear @s", "kill @e[type=!player]", "effect @s clear", f"tp @s {X}.5 120 1.5 0 0"]
        if name.startswith(("eat", "short")):
            # 空腹 255 を 1 秒（お腹が 6 ほど減る）→ 消す
            c += ["effect @s hunger 1 255 true", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "effect @s clear"]
        c += [f"replaceitem entity @s slot.hotbar {slot} {item} 2"] + prep + [f"say CASE_{name}"] + [x.replace("{s}", str(slot)) for x in steps] + ["!inv", "say END"]
        if i % 10 == 9:
            c += [f"!at {X}.5 121.62 1.5"]
    print("|".join(c + ["kill @e[type=!player]", "effect @s clear", "gamerule domobspawning true", "gamerule mobgriefing true", "gamerule dodaylightcycle true", "say w", "say END"]))


if __name__ == "__main__":
    if sys.argv[1] == "gen2":
        gen2(sys.argv[2])
    if sys.argv[1] == "gen":
        a = sys.argv
        gen(a[2], a[3], int(a[4]) if len(a) > 4 else 0, int(a[5]) if len(a) > 5 else 100000)
