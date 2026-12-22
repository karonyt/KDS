# 取り消したドア等を通り抜ける場面（x<100+20000 で取り消す。KaroCancel は x<100 なので座標は 0 付近を使う）
X=10; Y=140
c=["tag @s remove checking","gamemode survival","weather clear","time set 6000","gamerule domobspawning false","clear @s",
   f"tp @s 20.5 {Y} 20.5","say w","say w","say w",
   "effect @s resistance 900 5 true","say w","say w"]
def walk2(name,bx,by,bz,use=True,dig=False,feet=None):
    feet=Y if feet is None else feet
    out=[f"fill {bx-3} {Y-1} {bz-3} {bx+3} {Y-1} {bz+3} stone","say w"]
    for ax,(sx,sz,dx,dz) in (("z",(bx+0.5,bz+2.5,0,-0.25)),("x",(bx+2.5,bz+0.5,-0.25,0))):
        out+= [f"tp @s {sx} {feet} {sz}","say w","say w",f"!at {sx} {feet+1.62} {sz}","!hold 10",f"say R {name}_{ax}_start"]
        if use: out.append(f"!use 0 {bx} {by} {bz} 1")
        if dig: out.append(f"!break 0 30 {bx} {by} {bz}")
        out+= [f"!walk {dx} 0 {dz} 20","!hold 10",f"say R {name}_{ax}_end"]
    return out
# 取り消されるドア（上下）
c+= [f"setblock {X} {Y} {X} wooden_door",f"setblock {X} {Y+1} {X} wooden_door [\"upper_block_bit\"=true]","say w"] + walk2("door_cancel",X,Y,X)
# 取り消されるフェンスゲート（閉）
c+= [f"setblock 20 {Y} 10 fence_gate","say w"] + walk2("gate_cancel",20,Y,10)
# 開いたトラップドア（立っている板）を閉じるのを取り消し → 横から抜ける
c+= [f"setblock 30 {Y} 10 trapdoor [\"open_bit\"=true]","say w"] + walk2("tdopen_cancel",30,Y,10)
# 羊毛 2 段の壁を壊すのを取り消し
c+= [f"fill 40 {Y} 10 40 {Y+1} 10 white_wool","say w"] + walk2("wool_cancel",40,Y,10,use=False,dig=True)
# 上付きの閉じたトラップドアの上に立ち、開けて（取り消し）下へ落ちる
c+= [f"fill 49 {Y-1} 9 51 {Y-1} 11 stone",f"setblock 50 {Y+3} 10 trapdoor [\"upside_down_bit\"=true]","say w",f"tp @s 50.5 {Y+4} 10.5","say w","say w",f"!at 50.5 {Y+4+1.62} 10.5","!hold 10","say R tdfall_start",
     f"!use 0 50 {Y+3} 10 1","!walk 0 -0.3 0 12","!hold 10","say R tdfall_end"]
# 誤検知: 取り消した下付きトラップドアの上を歩いて渡る・取り消したドアの横に沿って歩く
c+= [f"fill 54 {Y-1} 8 56 {Y-1} 13 stone",f"setblock 55 {Y} 10 trapdoor","say w",f"tp @s 55.5 {Y+0.1875} 12.5","say w","say w",f"!at 55.5 {Y+0.1875+1.62} 12.5","!hold 10","say R tdover_start",
     f"!use 0 55 {Y} 10 1",f"!walk 0 0 -0.25 16","!hold 10","say R tdover_end"]
# 誤検知: 取り消されないドア・ゲート（x>=100）と、ふつうの歩行・ハーフの段差
c+= [f"setblock 110 {Y} 10 wooden_door",f"setblock 110 {Y+1} 10 wooden_door [\"upper_block_bit\"=true]","say w"] + walk2("door_free",110,Y,10)
c+= [f"setblock 120 {Y} 10 fence_gate","say w"] + walk2("gate_free",120,Y,10)
c+= [f"fill 124 {Y-1} 18 126 {Y-1} 24 stone",f"setblock 125 {Y} 20 stone_block_slab","say w",f"tp @s 125.5 {Y} 23.5","say w","say w",f"!at 125.5 {Y+1.62} 23.5","!hold 10","say R slab_start",
     f"!walk 0 0 -0.25 4",f"!walk 0 0.5 -0.25 1",f"!walk 0 0 -0.25 8","!hold 10","say R slab_end","say END"]
import os
if os.environ.get("ONLY")=="wool":
    c=c[:16]+[f"fill 40 {Y} 10 40 {Y+1} 10 white_wool","say w"]+walk2("wool_cancel",40,Y,10,use=False,dig=True)+["say END"]
if os.environ.get("ONLY")=="spam":
    # 連打しながら通る（12/22 Earth の動画）。板は x=10.0〜10.19 なので x 方向だけ。サーバーから見た位置を near/far の testfor で見る
    # ignore: 戻しを無視して進み続ける・obey: 少し進んでから戻しに従う（本物のクライアントの遅れ）を繰り返す・leave: 戻ったあと離れて歩く（誤検知）
    near=f"testfor @a[x=10.2,dx=5,y={Y-2},dy=5,z=8,dz=5,tag=!near]"; far=f"testfor @a[x=4,dx=5.7,y={Y-2},dy=5,z=8,dz=5,tag=!far]"
    st=[f"tp @s 12.5 {Y} 10.5","say w","say w",f"!at 12.5 {Y+1.62} 10.5","!hold 10"]
    use=f"!use 0 {X} {Y} {X} 1"
    c=c[:16]+[f"fill 3 {Y-1} 7 17 {Y-1} 13 stone",f"setblock {X} {Y} {X} wooden_door",f"setblock {X} {Y+1} {X} wooden_door [\"upper_block_bit\"=true]","say w"]
    c+=st+["say R ignore"]
    for i in range(10): c+=[use,"!walk -0.25 0 0 2"]
    c+=["say N",near,"say F",far]+st+["say R obey"]
    for i in range(4): c+=[f"!at 11 {Y+1.62} 10.5","!hold 4",use,"!walk -0.25 0 0 6",f"!at 10.5 {Y+1.62} 10.5","!hold 6","say N",near,"say F",far]
    c+=["say R leave","!walk 0.25 0 0 12","!hold 5",f"testfor @a[x=13,dx=1,y={Y-2},dy=5,z=8,dz=5]","say END"]
print("|".join(c))
