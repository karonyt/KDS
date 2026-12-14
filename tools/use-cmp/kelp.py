#!/usr/bin/env python3
"""昆布の伸び方を BDS と KDS で比べる（fix-kelp-revert 12/14）。kelp.py bds|kds > cmds"""
import sys
kind = sys.argv[1]
na, nw = (100, 30) if kind == "bds" else (50, 6)
c = ["gamemode creative"] + ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule randomtickspeed 0",
     "tp @s 10 106 21"] + ["say w"] * nw
# 深い水槽（昆布 4 本）
c += ["fill -1 99 19 5 111 25 glass", "fill 0 100 20 4 110 24 water", "fill 0 99 20 4 99 24 dirt"]
# 浅い池（骨粉・切る）
c += ["fill 8 99 20 10 105 22 glass", "fill 9 100 21 9 104 21 water", "setblock 9 99 21 dirt"]
c += ["say w"] * 10
c += ["say CASE_plant"] + [f"setblock {x} 100 {z} kelp" for x, z in [(1, 21), (3, 21), (1, 23), (3, 23)]] + ["setblock 9 100 21 kelp"] + ["say w"] * 10 + ["say END"]
c += ["say CASE_grow", "gamerule randomtickspeed 300"] + ["say w"] * 60 + ["gamerule randomtickspeed 0"] + ["say w"] * 5 + ["say END"]
c += ["!at 10.5 106.62 21.5", "replaceitem entity @s slot.hotbar 0 bone_meal 64", "say w", "say w"]
c += ["say CASE_bonemeal", "!use 0 9 100 21 1"] + ["say w"] * 6 + ["!use 0 9 100 21 1"] + ["say w"] * 6 + ["say END"]
c += ["say CASE_cut", "setblock 9 101 21 air destroy"] + ["say w"] * 10 + ["say END"]
c += ["say CASE_cutdeep", "setblock 1 102 21 air destroy", "setblock 3 101 23 air"] + ["say w"] * 10 + ["say END"]
# 隣の水が変わる
c += ["say CASE_neigh", "setblock 2 103 21 stone", "say w", "setblock 2 103 21 water"] + ["say w"] * 10 + ["say END"]
c += ["say CASE_tank"] + [f"testforblock {x} {y} {z} kelp" for x, z in [(1, 21), (3, 21), (1, 23), (3, 23)] for y in range(100, 111)] + ["say w"] * 3 + ["say END"]
print("|".join(c))
