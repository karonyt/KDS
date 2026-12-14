# 掘る時間の突き合わせ: 場面ごとに tick 数を変えて !dig し、壊れたかを testforblock で読む
import sys
CASES=[
 ("warm","",0,"dirt",[30]), # 名前, 持ち物, 効率, ブロック, tick の候補
 ("hand_oak_leaves","", 0,"oak_leaves",[1,3,5,6,8]),
 ("sh_oak_leaves","shears",0,"oak_leaves",[1,2,3,5]),
 ("sh_spruce_leaves","shears",0,"spruce_leaves",[1,2,3]),
 ("sh_azalea_leaves","shears",0,"azalea_leaves",[1,2,3]),
 ("sh_mangrove_leaves","shears",0,"mangrove_leaves",[1,2,3]),
 ("sh_cherry_leaves","shears",0,"cherry_leaves",[1,2,3]),
 ("sh_web","shears",0,"web",[3,6,8,10,12]),
 ("sh5_web","shears",5,"web",[1,2,3,4,6]),
 ("sh_wool","shears",0,"white_wool",[1,3,4,5,6,8]),
 ("sh5_wool","shears",5,"white_wool",[1,2,3]),
 ("sh_vine","shears",0,"vine",[1,2,3,4,6]),
 ("hand_vine","",0,"vine",[3,5,6,8]),
 ("sh_glow_lichen","shears",0,"glow_lichen",[1,2,3,4,6]),
 ("sh_dirt","shears",0,"dirt",[5,10,13,15,20]),
 ("sh5_dirt","shears",5,"dirt",[5,10,13,15,20]),
 ("sw_web","diamond_sword",0,"web",[3,6,8,10]),
 ("sw_leaves","diamond_sword",0,"oak_leaves",[1,2,3,4,6]),
 ("sw_dirt","diamond_sword",0,"dirt",[5,8,10,13,15]),
 ("sw_stone","diamond_sword",0,"stone",[40,60,67,80,100]),
 ("sw5_leaves","diamond_sword",5,"oak_leaves",[1,2,3,4,6]),
 ("hand_oak_leaves2","", 0,"oak_leaves",[1,2,3,4,5,6,8]),
 ("hand_vine2","",0,"vine",[1,2,3,4,6]),
 ("hoe_leaves","diamond_hoe",0,"oak_leaves",[1,2,3]),
]
out=["gamemode survival","weather clear","time set 6000","gamerule domobspawning false","clear @s",
 "fill -3 119 -3 3 119 5 stone","fill -3 120 -3 3 125 5 air","tp @s 0.5 120 0.5","!at 0.5 121.62 0.5",
 "effect @s resistance 900 5 true","say w","say w"]
for name,item,eff,blk,ticks in CASES:
  out+=["clear @s"]
  if item: out+=[f"replaceitem entity @s slot.hotbar 0 {item}","say w"]
  if eff: out+=[f"enchant @s efficiency {eff}"]
  out+=["say w"]
  for n in ticks:
    st = "persistent_bit=true" if "leaves" in blk else ""
    out+=[f"setblock 0 120 2 {blk}"+(f" [\"{st.split('=')[0]}\"=true]" if st else ""),"say w",f"!dig 0 120 2 {n}","say w","say w",f"say R {name} {n}","testforblock 0 120 2 air","say w"]
out+=["say END"]
print("|".join(out))
