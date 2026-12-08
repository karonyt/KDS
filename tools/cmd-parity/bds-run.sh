#!/bin/bash
# bds-run.sh <list名> : BDS を新しいワールド（写し）で起こし、lists/<名>.txt を流し、止める → bds-<名>.raw
D=/srv/bulk/work/agent-cmds; B=/srv/bulk/work/agent-cmds-bds
L=$1; T=${2:-2000}
N=r$(date +%s)
cp -r $D/bds-pristine $B/worlds/$N
sed -i "s/^level-name=.*/level-name=$N/" $B/server.properties
k=$(grep -c "Server started" $B/bds.log)
sh $D/bds-up.sh
timeout 900 sh -c "until [ \$(grep -c 'Server started' $B/bds.log) -gt $k ]; do sleep 3; done"
KARO_CMD_WAIT=6000 KARO_RAKNET=1 KARO_CMDFILE=$D/lists/$L.txt timeout $((T+30)) $D/gt-join2 127.0.0.1:29441 Cmd $T cmdcap > $D/bds-$L.raw 2>&1
q=$(grep -c "Quit correctly" $B/bds.log)
echo stop >> $B/cmd.txt
timeout 120 sh -c "until [ \$(grep -c 'Quit correctly' $B/bds.log) -gt $q ]; do sleep 2; done"
sleep 3
grep -c "^###" $D/bds-$L.raw
