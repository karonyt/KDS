#!/usr/bin/env python3
# /setblock・/fill で宙に置いた水・溶岩が流れるか。置いて 6 秒後に下と横を読み、隣に石を置いてまた 4 秒。
# 使い方: KARO_PROBE="$(python3 water.py gen)" gtjoin <URL> Cat 170 probe > x.log ; python3 water.py sum x.log
# 読んだ結果（WL x y z 名前 水入り）はサーバーのログに出る（試験パック ohtest の /scriptevent oh:wl）
import sys, re
if len(sys.argv) > 1 and sys.argv[1] == "sum":
    cur = None; cnt = {}
    for l in open(sys.argv[2], encoding='utf-8', errors='replace'):
        m = re.match(r'PR\s+[\d.]+ ==== (.*)', l)
        if m:
            cur = m.group(1).strip(); cnt[cur] = 0; continue
        if cur and re.match(r'PR\s+[\d.]+ \[.*?\] ブロック', l):
            cnt[cur] += 1
    for k, v in cnt.items():
        print(f"{k:34s} ブロックの変化 {v}")
    sys.exit()
Y = 130; Z = 700
c = ["/gamemode creative @s", "/tp @s 400 140 690", "!pos 400.5 140 690.5", "/gamerule dofiretick false"]
S = [("W1 setblock water", "/setblock {x} {Y} {Z} water"),
     ("W2 setblock flowing_water", "/setblock {x} {Y} {Z} flowing_water"),
     ("W3 setblock lava", "/setblock {x} {Y} {Z} lava"),
     ("W4 fill 2x1x1 water", "/fill {x} {Y} {Z} {x1} {Y} {Z} water"),
     ("W5 setblock water [depth=3]", '/setblock {x} {Y} {Z} water ["liquid_depth"=3]'),
     ("W6 fill 1x2x1 water(縦)", "/fill {x} {Y} {Z} {x} {Y1} {Z} water")]
for i, (n, cmd) in enumerate(S):
    x = 400 + i * 10
    c += [f"!say {n}", cmd.format(x=x, x1=x + 1, Y=Y, Y1=Y + 1, Z=Z), "!wait 6000",
          f"/scriptevent oh:wl {x} {Y-1} {Z}", f"/scriptevent oh:wl {x} {Y} {Z+1}", f"/scriptevent oh:wl {x} {Y} {Z}",
          f"!say {n} 隣に石", f"/setblock {x} {Y} {Z-1} stone", "!wait 4000",
          f"/scriptevent oh:wl {x} {Y-1} {Z}", f"/scriptevent oh:wl {x} {Y} {Z+1}"]
c.append("!say 終わり")
print("|".join(c))
