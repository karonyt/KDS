# tick.json の試験: 印の付いていない t:chick を見つけたら 1 度だけ言う
execute as @e[type=t:chick,tag=!seen] run say tickfn-chick
tag @e[type=t:chick] add seen
