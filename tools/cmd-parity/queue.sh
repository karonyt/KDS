#!/bin/bash
# queue.sh 名… : BDS の試験を 1 本ずつ。作業場全体の BDS 枠（bdsslot.sh・同時 4 つまで）に並ぶ
cd /srv/bulk/work/agent-cmds
for l in "$@"; do sh /tmp/claude-1001/s/692101488319/scratchpad/bdsslot.sh ./bds-run.sh $l; done
