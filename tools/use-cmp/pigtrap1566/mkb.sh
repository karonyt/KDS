#!/bin/bash
# mkb.sh <書き出し済みの db> <名前>: BDS の試験ワールド bds/worlds/<名前> を作る（毎回新しい名前で）
P=/srv/bulk/work/pigtrap-layer; W=$P/bds/worlds/$2
mkdir -p $W && cp -r $P/$1 $W/db && cp /srv/bulk/work/wallzp-bds/worlds/wz-zp1/level.dat $W/ && echo $2 > $W/levelname.txt
