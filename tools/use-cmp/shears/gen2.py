# すぐ壊れる掘り方（1 つの入力で始め・予測・やめ）と、落とし物（拾った数を clear の数え方で読む）
CASES=[ # 名前, 持ち物, 効率, ブロック(setblock), 拾う物
 ("i_hand_oak","",0,'oak_leaves ["persistent_bit"=true]',"oak_leaves"),
 ("i_sh_oak","shears",0,'oak_leaves ["persistent_bit"=true]',"oak_leaves"),
 ("i_sh_spruce","shears",0,'spruce_leaves ["persistent_bit"=true]',"spruce_leaves"),
 ("i_sh_birch","shears",0,'birch_leaves ["persistent_bit"=true]',"birch_leaves"),
 ("i_sh_azalea","shears",0,'azalea_leaves ["persistent_bit"=true]',"azalea_leaves"),
 ("i_sh_azalea_fl","shears",0,'azalea_leaves_flowered ["persistent_bit"=true]',"azalea_leaves_flowered"),
 ("i_sh_mangrove","shears",0,'mangrove_leaves ["persistent_bit"=true]',"mangrove_leaves"),
 ("i_sh_cherry","shears",0,'cherry_leaves ["persistent_bit"=true]',"cherry_leaves"),
 ("i_sh_pale","shears",0,'pale_oak_leaves ["persistent_bit"=true]',"pale_oak_leaves"),
 ("i_sh_oak_nat","shears",0,'oak_leaves',"oak_leaves"),
 ("i_sh_web","shears",0,"web","web"),
 ("i_sh5_web","shears",5,"web","web"),
 ("i_sh_wool","shears",0,"white_wool","white_wool"),
 ("i_sh5_wool","shears",5,"white_wool","white_wool"),
 ("i_sh_vine","shears",0,"vine","vine"),
 ("i_sh_lichen","shears",0,"glow_lichen","glow_lichen"),
 ("i_sw_leaves","diamond_sword",0,'oak_leaves ["persistent_bit"=true]',"oak_leaves"),
 ("i_sw_web","diamond_sword",0,"web","string"),
]
out=["gamemode survival","weather clear","time set 6000","gamerule domobspawning false","gamerule dotiledrops true","clear @s",
 "fill -3 119 -3 3 119 5 stone","fill -3 120 -3 3 125 5 air","tp @s 0.5 120 0.5","!at 0.5 121.62 0.5",
 "effect @s resistance 900 5 true","say w","say w"]
for name,item,eff,blk,pick in CASES:
  out+=["clear @s","kill @e[type=item]","say w"]
  if item: out+=[f"replaceitem entity @s slot.hotbar 0 {item}","say w"]
  if eff: out+=[f"enchant @s efficiency {eff}"]
  out+=["say w",f"setblock 0 120 2 {blk}","say w","!idig 0 120 2","say w","say w","say w","say w",
        f"say R {name} 0","testforblock 0 120 2 air",f"say D {name}",f"clear @s {pick} -1 0","say w"]
out+=["say END"]
print("|".join(out))
