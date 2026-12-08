#!/bin/sh
D=/srv/bulk/work/agent-cmds-bds
sudo systemd-run --scope -q -p MemoryMax=3G --uid=claudeops --gid=claudeops env HOME=/home/claudeops python3 $D/bdsrun.py $D > /dev/null 2>&1 &
