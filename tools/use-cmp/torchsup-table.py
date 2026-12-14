#!/usr/bin/env python3
"""torchsup.py res の結果（名前 横4 上4）から data/vanilla/1.26.66/torch_support.tsv を作る。
たいまつ・銅・レッドストーンの 3 種がそろったときだけ yes/no（ソウルのたいまつは BDS で見直しても落ちないことがあり、数えない）。
横は 4 面がそろったときだけ。向きで形が変わるものは「-」。"""
import sys
VAR = ("slab", "stairs", "trapdoor", "door", "fence_gate", "snow_layer", "piston", "scaffolding", "candle", "sea_pickle", "turtle_egg", "lectern", "bed", "shelf")
print("# たいまつの支え: 名前・横・上（yes 付く・no 落ちる・- 表で決めない）。BDS 1.26.70.3 で測った（tools/use-cmp/torchsup.py・torchsup-table.py）")
for l in open(sys.argv[1]):
    n, sd, tp = l.rstrip("\n").split("\t")
    if any(k in n for k in VAR):
        continue
    side = "yes" if sd[0] + sd[2] + sd[3] == "111" else "no" if sd[0] + sd[2] + sd[3] == "000" else "-"
    top = "yes" if tp[0] + tp[2] + tp[3] == "111" else "no" if tp[0] + tp[2] + tp[3] == "000" else "-"
    if side == "-" and top == "-":
        continue
    print(f"{n}\t{side}\t{top}")
