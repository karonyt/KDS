#!/usr/bin/env python3
# gamerule spawnradius とリスポーンの位置の点検: python3 spawnradius.py <say a の数> > cmds.txt
# 普通の地形（level-type=DEFAULT・種 1234）で、KARO_CMDS_FILE=cmds.txt KARO_CMD_GAP=300 で gt-join の cmd に流す（!respawn が要る: ench-test/gtj）。
# そのあと別の名前で数人入れて「ログイン完了 位置=」を見る（初めて入る位置）。道具一式は /srv/bulk/work/spawnr（runb.sh・runk.sh）。
# 12/13 BDS 1.26.70.3: 既定 10・128 で中心から ±96・0 なら中心（x・z は .0）・/setworldspawn Y150 は 0 なら空中・20 なら地面・
#   初めて入るときは散らばらず、/setworldspawn の高さから下の地面へ（水なら底）。リスポーンは state 0（y 32767 で探す）→ state 1（目の高さ）
import sys
na=int(sys.argv[1]) if len(sys.argv)>1 else 25
c=['say a']*na+['gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','gamemode survival','gamerule spawnradius','gamerule doimmediaterespawn false']
def kr(tag,n):
    out=[]
    for i in range(n):
        out+=[f'say CASE_{tag}_{i}','kill @s','say w','say w','say w','!respawn','say w','say w','say w','say w']
    return out
c+=kr('def',6)
c+=['gamerule spawnradius 128']+kr('r128',10)
c+=['gamerule spawnradius 0']+kr('r0',3)
c+=['setworldspawn ~ 150 ~','say SETAIR']+kr('air_r0',2)
c+=['gamerule spawnradius 20']+kr('air_r20',4)
c+=['gamerule spawnradius 0']+kr('back',1)
c+=['setworldspawn ~ ~ ~','say SETGROUND','fill ~-14 ~-1 ~-14 ~14 ~-1 ~14 water','fill ~-14 ~ ~-14 ~14 ~3 ~14 air','gamerule spawnradius 10']+kr('water_r10',6)
c+=['gamerule spawnradius 128','say END']
print('|'.join(c))
