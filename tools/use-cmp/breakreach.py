import sys
srv=sys.argv[1]
na,nw=(60,20) if srv=="bds" else (10,6)
X,Y,Z=3000,100,3000
c=["say a"]*na+["gamemode survival","clear @s","tp @s 3004.5 100 3000.5"]+["say w"]*nw
c+=[f"fill {X-8} {Y-1} {Z-8} {X+16} {Y-1} {Z+20} stone",f"fill {X-8} {Y} {Z-8} {X+16} {Y+3} {Z+20} air","tp @s 3004.5 100 3000.5","!at 3004.5 101.62 3000.5",
    "replaceitem entity @s slot.hotbar 0 netherite_pickaxe","say w","effect @s haste 99999 1 true","say w","say w"]
for d in (3,5,7,9,12):
    c+=[f"setblock 3004 100 {3000+d} basalt","say w",f"say CASE_reach{d}",f"!fr2 0 0 1 0 1 3004 100 {3000+d} 0 1","!hold 6","say w","say w",f"say END_reach{d}"]
print("|".join(c))
