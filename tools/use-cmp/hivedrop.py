#!/usr/bin/env python3
"""落とし物の押し出し・ホッパーが泥越しに吸うか（12/14 fix-hive-drop）。hivedrop.py bds|kds > cmds（ONLY=件名,… で絞る）。
KARO_ENT_FINE=1 KARO_TS=1 KARO_CMD_GAP=300 で gt-join-2670 の cmd に。BDS 1.26.70.3 の結果は src/game/entities.rs・hopper.rs・items.rs の注釈。"""
import sys
import sys
kind=sys.argv[1]
X=7400
na,nw=(100,60) if kind=="bds" else (50,6)
c=["say a"]*na+["kill @e[type=!player]","weather clear","gamerule dodaylightcycle false","time set 6000","gamerule domobspawning false","gamerule randomtickspeed 0","gamemode creative",f"tp @s {X}.5 124 -6.5 0 30"]+["say w"]*nw
floor=[f"fill {X-6} 119 -6 {X+6} 119 10 stone",f"fill {X-6} 120 -6 {X+6} 126 10 air"]
c+=floor+["say w"]*8
F=f"{X} 120 0"
def disp(item,extra=[]):
    return [f"setblock {X} 120 -1 dispenser [\"facing_direction\"=3]",f"replaceitem block {X} 120 -1 slot.container 0 {item}"]+extra
full=[f"replaceitem block {X} 120 -1 slot.container {i} stone 64" for i in range(1,9)]
cases=[
 ("shears_hive",[f"setblock {F} beehive [\"honey_level\"=5]"]+disp("shears 1"),[f"setblock {X} 120 -2 redstone_block"]),
 ("shears_nest",[f"setblock {F} bee_nest [\"honey_level\"=5]"]+disp("shears 1"),[f"setblock {X} 120 -2 redstone_block"]),
 ("bottle_hive_full",[f"setblock {F} beehive [\"honey_level\"=5]"]+disp("glass_bottle 2",full),[f"setblock {X} 120 -2 redstone_block"]),
 ("hopper_top",[f"setblock {X} 120 0 hopper",f"setblock {X} 123 0 dirt"],[f"setblock {X} 123 0 air destroy"]),
 ("under_slab",[f"setblock {X} 121 0 stone_block_slab [\"top_slot_bit\"=true]",f"setblock {X} 120 0 dirt"],[f"setblock {X} 120 0 air destroy"]),
 ("glass_lane",[f"fill {X-1} 120 -3 {X-1} 121 3 glass",f"fill {X+1} 120 -3 {X+1} 121 3 glass",f"setblock {X} 121 0 dirt"],[f"setblock {X} 121 0 air destroy"]),
 ("soul_elev",[f"fill {X-1} 120 -1 {X+1} 125 1 glass",f"setblock {X} 120 0 soul_sand",f"fill {X} 121 0 {X} 124 0 water",f"setblock {X} 125 0 air"]+["say w"]*3+[f"setblock {X} 121 1 dirt"],[f"setblock {X} 121 1 air destroy"]),
 ("hopper_mud",[f"fill {X-1} 120 -1 {X+1} 124 1 glass",f"fill {X} 122 0 {X} 124 0 air",f"setblock {X} 120 0 hopper",f"setblock {X} 121 0 mud",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("hopper_soul",[f"fill {X-1} 120 -1 {X+1} 124 1 glass",f"fill {X} 122 0 {X} 124 0 air",f"setblock {X} 120 0 hopper",f"setblock {X} 121 0 soul_sand",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("hopper_stone",[f"fill {X-1} 120 -1 {X+1} 124 1 glass",f"fill {X} 122 0 {X} 124 0 air",f"setblock {X} 120 0 hopper",f"setblock {X} 121 0 stone",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("hopper_slab",[f"fill {X-1} 120 -1 {X+1} 124 1 glass",f"fill {X} 122 0 {X} 124 0 air",f"setblock {X} 120 0 hopper",f"setblock {X} 121 0 stone_block_slab",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("fence_post",[f"setblock {X} 120 0 oak_fence",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("fence_line",[f"fill {X-2} 120 0 {X+2} 120 0 oak_fence",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("fence_between",[f"setblock {X-1} 120 0 oak_fence",f"setblock {X+1} 120 0 oak_fence",f"setblock {X} 121 0 dirt"],[f"setblock {X} 121 0 air destroy"]),
 ("fence_cross",[f"fill {X-1} 120 0 {X+1} 120 0 oak_fence",f"fill {X} 120 -1 {X} 120 1 oak_fence",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("fence_corner",[f"fill {X} 120 0 {X+1} 120 0 oak_fence",f"setblock {X} 120 1 oak_fence",f"setblock {X+1} 122 1 dirt"],[f"setblock {X+1} 122 1 air destroy"]),
 ("gate",[f"setblock {X} 120 0 oak_fence_gate",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("gate_open",[f"setblock {X} 120 0 oak_fence_gate [\"open_bit\"=true]",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("wall",[f"setblock {X} 120 0 cobblestone_wall",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("wall_line",[f"fill {X-2} 120 0 {X+2} 120 0 cobblestone_wall",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]),
 ("rest_break",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 stone",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 0 air"]),
 ("rest_slab",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 smooth_stone_slab",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 0 air"]),
 ("rest_carpet",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 white_carpet",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 0 air"]),
 ("rest_snow",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 snow_layer [\"height\"=3]",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 0 air"]),
 ("rest_trapdoor",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 oak_trapdoor",f"setblock {X} 122 0 dirt"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 0 oak_trapdoor [\"open_bit\"=true]"]),
 ("rest_piston",[f"fill {X-1} 120 -1 {X+1} 123 1 glass",f"fill {X} 121 0 {X} 123 0 air",f"setblock {X} 121 0 stone",f"setblock {X} 121 -1 sticky_piston [\"facing_direction\"=2]",f"setblock {X} 122 0 dirt",f"setblock {X} 121 1 air"],[f"setblock {X} 122 0 air destroy"]+["say w"]*6+[f"setblock {X} 121 -2 redstone_block","say w","say w",f"setblock {X} 121 -2 air"]),
 ("bury",[f"setblock {X} 120 0 dirt"],[f"setblock {X} 120 0 air destroy"]+["say w"]*6+[f"setblock {X} 120 0 stone"]),
 ("bury_corner",[f"fill {X-1} 120 -1 {X+1} 121 1 stone",f"setblock {X} 120 0 dirt",f"setblock {X} 121 0 air"],[f"setblock {X} 120 0 air destroy"]+["say w"]*6+[f"setblock {X} 120 0 stone"]),
]
import os
only=os.environ.get("ONLY")
for n,setup,act in cases:
    if only and not any(n.startswith(o) for o in only.split(",")): continue
    c+=["kill @e[type=!player]"]+floor+["say w"]+setup+["say w","say w",f"say CASE_{n}"]+act+["say w"]*14+[f"testforblock {X} 120 0 hopper","say END"]
c+=["kill @e[type=!player]"]+floor+["say END"]
print("|".join(c))
