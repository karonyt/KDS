# 要求方式のチャンク（SubChunk）を BDS と突き合わせる（12/8）

- `t-chunk.sh`: 1 人入って 40 秒、受け取ったチャンクを時刻つきで書き出す（lobby-karo の runkaro.sh / runbds.sh の試験として流す）。
  gt-join に `GT_CHUNKLOG=<file>`・`GT_SUBREQ=1`（中身を頼む）・`GT_CHUNKDUMP=1|all`（中身と高さの地図も）。
- `cmp-sub.py <BDS の記録> <karo の記録>`: サブチャンクごとの結果・中身・高さの地図の違いを数える。
- `cmp-cells.py`: 高さの地図の違うマスを（BDS, karo）の組で数える。
- `learn-hm.py <BDS の記録> <空気のハッシュ>`: BDS の高さの地図から、ブロックごとに数えるかを割り出す（`karo-world names` で名前に直す）。
  src/game/subchunk.rs の class はこの答えから作った。
