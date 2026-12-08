#!/bin/bash
# karo-run.sh <list名> : 自分の karo-server を新しいワールドで起こし、lists/<名>.txt を cmdcap で流す → karo-<名>.raw
D=/srv/bulk/work/agent-cmds
BIN=${BIN:-$D/karo-server}
L=$1; T=${2:-600}
rm -rf $D/tw && cp -r /srv/bulk/work/kwf-test $D/tw
mkdir -p $D/root; cd $D/root
env KARO_PORT=39321 KARO_ALLOW_ANON=1 KARO_WORLD=$D/tw timeout $((T+40)) $BIN > $D/karo-$L.log 2>&1 &
KP=$!
timeout 120 sh -c "until grep -q 待ち受け中 $D/karo-$L.log; do sleep 1; done"; sleep 2
KARO_CMDFILE=$D/lists/$L.txt timeout $((T+30)) $D/gt-join2 http://127.0.0.1:39321 Cmd $T cmdcap > $D/karo-$L.raw 2>&1
kill $KP 2>/dev/null; wait $KP 2>/dev/null
grep -c "^###" $D/karo-$L.raw
