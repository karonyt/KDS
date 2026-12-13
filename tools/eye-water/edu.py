#!/usr/bin/env python3
# KDS のブロックの表にあって、BDS のコマンドの Block の列挙に無い名前を全部 /setblock する（対照に列挙にある 10 個）。
# 使い方: KARO_PROBE="$(python3 edu.py gen)" KARO_GAP=60 gtjoin <URL> Cat 170 probe > x.log ; python3 edu.py sum x.log
import sys, re, json, os
R = os.path.join(os.path.dirname(os.path.abspath(__file__)), '../../data/vanilla/1.26.66/')
d = json.load(open(R + 'commands.json'))
vals = set(v.replace('minecraft:', '') for v in d['enums']['Block'])
names = set(x['name'].replace('minecraft:', '') for x in json.load(open(R + 'dragonfly.json'))['blocks'])
diff = sorted(names - vals)
ctl = ['stone', 'wall_banner', 'allow', 'deny', 'border_block', 'structure_void', 'barrier', 'light_block_0', 'bedrock', 'water']
if len(sys.argv) > 1 and sys.argv[1] == "sum":
    # 印は返事より先に進むことがあるので、名前は誤りの引数（指した語）から取る
    f = {}
    for l in open(sys.argv[2], encoding='utf-8', errors='replace'):
        m = re.search(r'コマンド失敗 (\S+) \[(.*)\]', l)
        if m and l.startswith('PR'):
            w = m.group(2).split()
            if w:
                f[w[-1]] = m.group(1)
    print(f"列挙に無い {len(diff)} 個のうち断った {sum(n in f for n in diff)}（{sorted(set(f[n] for n in diff if n in f))}）")
    print(f"列挙にある対照 {len(ctl)} 個のうち断った {[n for n in ctl if n in f]}")
    print("置けた列挙に無い名前:", [n for n in diff if n not in f])
    sys.exit()
c = ["/gamemode creative @s", "/tp @s 200 120 600", "!pos 200.5 120 600.5"]
for i, n in enumerate(ctl + diff):
    x = 200 + (i % 40) * 2; z = 610 + (i // 40) * 2
    c += [f"!say S {n}", f"/setblock {x} 110 {z} {n}"]
c.append("!say 終わり")
print("|".join(c))
