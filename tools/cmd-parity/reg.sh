#!/bin/bash
# reg.sh <mode> <secs> [env...] : 調整役（メイン）の回帰。本体は scratchpad/karo-mine、ポート 39321、新しい kwf-test の写し。
# ※ 担当は書き換えない（自分用に写して使う）。止めるのは自分で起こした karo だけ（12/8: 前は同じ本体の他人のプロセスも止めていた）
S=/tmp/claude-1001/s/692101488319/scratchpad; R=/srv/bulk/work/agent-cmds/reg
BIN=/srv/bulk/work/agent-cmds/karo-server
M=$1; T=$2; shift 2
rm -rf $R/tw && cp -r /srv/bulk/work/kwf-test $R/tw
mkdir -p $R/root; cd $R/root
env KARO_PORT=39321 KARO_ALLOW_ANON=1 KARO_WORLD=$R/tw "$@" timeout $((T+40)) $BIN > $R/reg-$M.log 2>&1 &
KP=$!
timeout 120 sh -c "until grep -q 待ち受け中 $R/reg-$M.log; do sleep 1; done"; sleep 2
timeout $((T+30)) /srv/bulk/work/agent-cmds/gt-join2 http://127.0.0.1:39321 Bob $T $M > $R/reg-$M.out 2>&1
kill $KP 2>/dev/null; wait $KP 2>/dev/null
echo "$M: OK$(grep -c '^OK' $R/reg-$M.out) ok$(grep -c '確認OK' $R/reg-$M.out)/ng$(grep -c '確認NG' $R/reg-$M.out)"
