#!/usr/bin/env python3
# BDS を起こし、cmd.txt に足した行を標準入力へ送る。BDS が終われば終わる。
import subprocess, sys, time, os
d = sys.argv[1]
cmd = os.path.join(d, "cmd.txt")
open(cmd, "w").close()
log = open(os.path.join(d, "bds.log"), "ab", buffering=0)
p = subprocess.Popen(["nice", "-n", "15", "./bedrock_server"], cwd=d, stdin=subprocess.PIPE, stdout=log, stderr=log,
                     env={**os.environ, "LD_LIBRARY_PATH": "."})
pos = 0
while p.poll() is None:
    with open(cmd, "rb") as f:
        f.seek(pos)
        data = f.read()
        pos += len(data)
    if data:
        try:
            p.stdin.write(data)
            p.stdin.flush()
        except BrokenPipeError:
            break
    time.sleep(0.3)
p.wait()
log.write(f"== bdsrun: 終了 {p.returncode}\n".encode())
