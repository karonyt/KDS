SUBREQ=1; DUMP=all
# 1 人入って 40 秒、受け取ったチャンクを時刻つきで書き出す
cd $OUT
GT_SUBREQ=${SUBREQ-} GT_CHUNKDUMP=${DUMP:-$SUBREQ} GT_CHUNKLOG=$OUT/chunks.txt KARO_RAKNET=${RAK-1} timeout 90 /srv/bulk/work/lobby-karo/bin/gt-chunk $ADDR Chunker 40 surv > gt.log 2>&1
echo "チャンク $(grep -c ' LC ' chunks.txt) 個"
