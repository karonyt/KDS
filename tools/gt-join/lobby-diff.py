#!/usr/bin/env python3
"""lobby-diff: gt-join（KARO_LOBBYCAP=1）の CAP 行を BDS と karo で比べる。
使い方: lobby-diff.py <BDS の gt.log> <karo の gt.log> [--kinds actor,text,...] [--all]
種類ごとに「両方」「BDS だけ」「karo だけ」の数を出し、片方だけの行を並べる（同じ行の数の違いも数える）。
"""
import collections
import re
import sys


def load(path, kinds):
    c = collections.Counter()
    for line in open(path, encoding="utf-8", errors="replace"):
        if not line.startswith("CAP "):
            continue
        kind, _, body = line[4:].rstrip("\n").partition("|")
        if kinds and kind not in kinds:
            continue
        # 時刻・回数のように毎回変わるものを外す
        body = re.sub(r"time=\d+", "time=*", body)
        body = re.sub(r"\"ts\":\d+", '"ts":*', body)
        c[(kind, body)] += 1
    return c


def main():
    a, b = sys.argv[1], sys.argv[2]
    kinds = set()
    show_all = "--all" in sys.argv
    if "--kinds" in sys.argv:
        kinds = set(sys.argv[sys.argv.index("--kinds") + 1].split(","))
    ca, cb = load(a, kinds), load(b, kinds)
    per = collections.defaultdict(lambda: [0, 0, 0])
    only_a, only_b = [], []
    for k in sorted(set(ca) | set(cb)):
        na, nb = ca.get(k, 0), cb.get(k, 0)
        both = min(na, nb)
        per[k[0]][0] += both
        per[k[0]][1] += na - both
        per[k[0]][2] += nb - both
        if na > nb:
            only_a.append((k, na - nb))
        if nb > na:
            only_b.append((k, nb - na))
    print(f"{'種類':16} {'両方':>6} {'BDSだけ':>8} {'karoだけ':>8}")
    for kind in sorted(per):
        x = per[kind]
        print(f"{kind:16} {x[0]:6} {x[1]:8} {x[2]:8}")
    lim = None if show_all else 40
    for title, lst in (("== BDS だけ", only_a), ("== karo だけ", only_b)):
        print(title, len(lst))
        for (kind, body), n in lst[:lim]:
            print(f"  {kind}{' x' + str(n) if n > 1 else ''}| {body[:400]}")


main()
