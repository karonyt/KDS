#!/usr/bin/env python3
"""gt-join の pick モードの出力（pick.log の "PICK B <ブロック> → <返った持ち物>" の行）から、data/vanilla/1.26.66/pick.tsv を作る。

    python3 -I tools/build-all/pick-table.py <pick.log> <出力 pick.tsv>

- 返った持ち物の 0 番（slot0=名前:meta×数）が、そのブロックを選んだときのアイテム。名前と同じなら表に書かない。
- 何も返らない（air・液体・火など）は "-"。
- BDS では支えが無いと /setblock 直後に落ちるもの（壁のサンゴの扇・壁の旗）は何も返らないので、同じ仲間（X_wall_fan → X_fan、wall_banner → banner）にそろえる。
- 先頭の説明の行は固定（src/game/pick.rs が # の行を読み飛ばす）。
"""
import re, sys

log, out = sys.argv[1:3]
res = {}
for l in open(log, errors="replace"):
    m = re.match(r"PICK B (\S+) → (.*)$", l.rstrip("\n"))
    if not m:
        continue
    blk, got = m.group(1), m.group(2)
    s0 = re.search(r"\bslot0=(\S+?):\d+×\d+", got)
    if not s0:
        # 直前のブロックが何も返さなかったとき、前の物が 0 番に残り、今回の物は hotbarN の N 番に入る
        hb = re.search(r"\bhotbar(\d+)", got)
        n = hb.group(1) if hb else "0"
        c = re.search(r"content\[[^\]]*?\b" + n + r"=(\S+?):\d+×\d+", got)
        item = c.group(1) if c else None
    else:
        item = s0.group(1)
    if item == "air":
        item = None
    res[blk] = item
# 置くと流れ出して足場ごと流れる物は走査しない（BDS では何も渡さない）
for blk in ("water", "flowing_water", "lava", "flowing_lava", "bubble_column"):
    res[blk] = None
# 何も返らなかったもの: 本当に何も渡さない物（空気・液体・火・ポータルなど。前に BDS で確かめた名前だけ "-"）と、
# そもそも置けなかった物（BDS の古い/実験のブロックで /setblock が通らない。同じ名前のアイテムとして扱う）に分ける
NO_ITEM = {"air", "bubble_column", "end_gateway", "end_portal", "fire", "flowing_lava", "flowing_water", "frosted_ice", "lava",
           "moving_block", "portal", "soul_fire", "water"}
silent = []
for blk in list(res):
    if res[blk] is None:
        if blk.endswith("_wall_fan"):
            res[blk] = blk[: -len("_wall_fan")] + "_fan"
        elif blk == "wall_banner":
            res[blk] = "banner"
        elif blk not in NO_ITEM:
            silent.append(blk)
            res[blk] = blk
rows = []
for blk in sorted(res):
    item = res[blk] if res[blk] else "-"
    if item != blk:
        rows.append(f"{blk}\t{item}")
with open(out, "w") as f:
    f.write("# 選ぶ（ピック）: ブロック → アイテム（BDS 1.26.66.1 で確かめた。名前が違うものと、何も渡さないもの \"-\" だけ。src/game/pick.rs）\n")
    f.write("# 作り方: tools/build-all.sh が gt-join の pick モードで、全部のブロックを /setblock して BlockPickRequest を送り、返った持ち物を見た。\n")
    f.write("# 表に無いブロックは同じ名前のアイテム。ベッドの色・旗の地の色は pick.rs がブロックエンティティから付ける。\n")
    f.write("# 壁のサンゴの扇・壁の旗は、BDS では支えが無くて /setblock 直後に落ちるため、同じ仲間（*_wall_fan → *_fan、wall_banner → banner）にそろえた。\n")
    for r in rows:
        f.write(r + "\n")
if silent:
    print("答えが無かった（置けない？ 同じ名前として扱う）:", len(silent), "個", " ".join(silent[:12]))
print("ブロック", len(res), "・表", len(rows), "行")
