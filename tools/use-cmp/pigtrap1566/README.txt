#1566 ピグリントラップの処理層（トラップドア＋トライデント）を BDS 1.26.70.3 と KDS で比べた道具（12/19）。
本番の区域ファイル（資源1 r.16.-14・資源2 r.4.-7）を KWF の試験ワールド base-s1/base-s2 に入れ、
karo-world export で BDS 形式にして同じ形で動かす。runb.sh（BDS）・runk.sh（KDS）・mkb.sh（BDS のワールドを毎回新しい名前で）。
c-s2pos.txt: 資源2 の処理層のレバー（2504 72 -3218）を 30 秒後に入れ、ゾンビピグリンの数を 1 秒ごとに数える。
c-s1.txt: 資源1 の 2 本のレバー（8255 65 -7023・8264 65 -7022）。c-s2btn.txt: 水路（y 66〜67）のモブが泡の柱へ入るまで。
mkreach*.py: 1 体だけ置いて当たる位置を測る。reach.py・lastpos.py: gt-join（KARO_ENT_FINE=1・出たP に位置）の出力を読む。
karo-world boxdump <ワールド> x0 y0 z0 x1 y1 z1 で装置の形を書き出せる。
