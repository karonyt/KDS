#!/usr/bin/env python3
# survey.py <作業場> <世界の頭 s1|s2|s5> <level.dat> <秒> <同時に動かす BDS の数> [回の名前...]
#
# plan.py の計画どおり、回ごとに BDS 1.26.70.3 を 1 本起こし、要塞ごとに偽クライアント（gt-join fortcap）を立たせて、
# 要塞のモブがブロックの北西の角（x・z が整数）に湧いた所を数える（12/19 wither）。
# - 作業場/w-<頭>/<回>/db … karo-world subset-multi で写した LevelDB（ここに level.dat を足して BDS のワールドにする）
# - 作業場/bds-slot<k>/ … BDS の置き場（bds-1.26.70.3 の写し。worlds/<回> はワールドへのリンク）
# - 作業場/out-<頭>/<回>.spots … 結果（「S x z 下y 上y」と「D cx cz」）。<回>.done があれば飛ばす（やり直しが効く）
# BDS の設定: difficulty=hard・tick-distance=10（湧く範囲 24〜128。Mob_spawning の Bedrock）
# モブは 3 秒おきに kill し、上限に当たらないようにする。人は要塞の高さに立つ（耐性・火炎耐性をかける）。BDS は systemd-run -p MemoryMax=3G で 1 本ずつ。止めるのは stop（SIGKILL は使わない）。
import json, os, re, subprocess, sys, time, threading

work, head, leveldat, secs, slots = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
only = set(sys.argv[6:])
BDS_SRC = "/srv/bulk/work/bds-1.26.70.3"
GTJ = "/srv/bulk/work/gt-join-2670/gt-join-2670"
forts = json.load(open(f"{work}/plan-{head}/fortresses.json"))
batches = {}
for f in forts:
    batches.setdefault(f["batch"], []).append(f)
outdir = f"{work}/out-{head}"
os.makedirs(outdir, exist_ok=True)
MOBS = ("minecraft:blaze", "minecraft:wither_skeleton", "minecraft:skeleton", "minecraft:magma_cube", "minecraft:zombie_pigman")
pat = re.compile(r"^\s*([\d.]+) AddActor rid=\d+ (\S+) pos=\[(\S+) (\S+) (\S+)\]")
lock = threading.Lock()


def log(msg):
    with lock:
        line = time.strftime("%H:%M:%S ") + msg
        print(line, flush=True)
        with open(f"{work}/survey-{head}.log", "a") as f:
            f.write(line + "\n")


def sh(cmd, **kw):
    return subprocess.run(cmd, shell=True, **kw)


def slot_dir(k):
    d = f"{work}/bds-slot{k}"
    if not os.path.exists(f"{d}/bedrock_server"):
        sh(f"mkdir -p {d} && rsync -a --exclude bds.zip --exclude worlds {BDS_SRC}/ {d}/ && mkdir -p {d}/worlds && cp /srv/bulk/work/phantom-bds/bdsrun.py {d}/")
    return d


def props(d, k, level):
    port = 40500 + k * 10
    p = {
        "server-name": "fs", "gamemode": "survival", "difficulty": "hard", "allow-cheats": "true", "max-players": "30",
        "online-mode": "false", "allow-list": "false", "server-port": str(port), "server-portv6": str(port + 1),
        "server-udp-ports": str(port + 2), "transport": "raknet", "enable-lan-visibility": "false", "view-distance": "12",
        "tick-distance": "10", "player-idle-timeout": "0", "max-threads": "4", "level-name": level, "level-seed": "",
        "default-player-permission-level": "member", "texturepack-required": "false", "content-log-file-enabled": "false",
        "content-log-console-output-enabled": "false", "level-type": "DEFAULT", "compression-threshold": "1",
        "compression-algorithm": "zlib", "server-authoritative-movement-strict": "false", "player-position-acceptance-threshold": "0.5",
    }
    with open(f"{d}/server.properties", "w") as f:
        for a, b in p.items():
            f.write(f"{a}={b}\n")
    return port


def run_batch(k, bname):
    fs = batches[bname]
    d = slot_dir(k)
    unit = f"fs-bds-{k}"
    wdir = f"{work}/w-{head}/{bname}"
    if not os.path.exists(f"{wdir}/db"):
        log(f"{bname}: ワールドが無い（{wdir}）")
        return
    sh(f"cp {leveldat} {wdir}/level.dat")
    link = f"{d}/worlds/{bname}"
    if not os.path.islink(link):
        os.symlink(wdir, link)
    port = props(d, k, bname)
    for i in range(60):
        if sh(f"systemctl is-active -q {unit}").returncode != 0:
            break
        time.sleep(1)
    sh(f"sudo systemctl reset-failed {unit} 2>/dev/null")
    open(f"{d}/bds.log", "w").close()
    t0 = time.time()
    sh(f"sudo systemd-run -q --unit={unit} -p MemoryMax=3G -p RuntimeMaxSec={secs + 900} --uid=claudeops --gid=claudeops --working-directory={d} python3 bdsrun.py {d}")
    for i in range(300):
        if "Server started" in open(f"{d}/bds.log", errors="replace").read():
            break
        time.sleep(1)
    else:
        log(f"{bname}: BDS が起きない")
        sh(f"echo stop >> {d}/cmd.txt")
        return
    # TCP の受付口は "Server started" より遅れて開くことがある（12/19。先に入ると connection refused）
    for i in range(120):
        if f":{port} " in sh("ss -ltn", capture_output=True, text=True).stdout:
            break
        time.sleep(1)
    time.sleep(3)
    ldir = f"{outdir}/{bname}"
    os.makedirs(ldir, exist_ok=True)
    players = []
    for f in fs:
        for j, (px, pz) in enumerate(f["players"]):
            name = f"F{k}{len(players):02d}"
            players.append((name, f["id"], px, pz, f.get("y", 64)))
    procs = []
    for name, fid, px, pz, py in players:
        env = dict(os.environ, KARO_NO_PACKS="1", KARO_CMDS="!sleep 1000")
        procs.append(subprocess.Popen([GTJ, f"http://127.0.0.1:{port}", name, str(secs + 60), "fortcap"], stdout=open(f"{ldir}/{name}.out", "w"), stderr=subprocess.STDOUT, env=env))
        time.sleep(0.5)
    time.sleep(20)
    # 入れなかった人は 1 回だけ入り直す
    for i, (name, fid, px, pz, py) in enumerate(players):
        if procs[i].poll() is not None:
            log(f"{bname}: {name} が入れなかったので入り直す")
            env = dict(os.environ, KARO_NO_PACKS="1", KARO_CMDS="!sleep 1000")
            procs[i] = subprocess.Popen([GTJ, f"http://127.0.0.1:{port}", name, str(secs + 60), "fortcap"], stdout=open(f"{ldir}/{name}.out", "w"), stderr=subprocess.STDOUT, env=env)
    time.sleep(15)
    cmd = open(f"{d}/cmd.txt", "a")

    def say(line):
        cmd.write(line + "\n")
        cmd.flush()

    say("gamerule domobloot false")
    for name, fid, px, pz, py in players:
        say(f"execute in nether run tp {name} {px + 0.5} {py} {pz + 0.5}")
        say(f"effect {name} resistance 99999 255 true")
        say(f"effect {name} fire_resistance 99999 255 true")
    tstart = time.time()
    while time.time() - tstart < secs:
        time.sleep(3)
        say("kill @e[type=!player]")
    say("stop")
    peak = ""
    for i in range(120):
        if sh(f"systemctl is-active -q {unit}").returncode != 0:
            break
        if i == 0:
            peak = sh(f"systemctl show {unit} -p MemoryPeak --value", capture_output=True, text=True).stdout.strip()
        time.sleep(1)
    for p in procs:
        p.terminate()
    os.unlink(link)
    # 数える
    cols = {}
    for name, fid, px, pz, py in players:
        for l in open(f"{ldir}/{name}.out", errors="replace"):
            m = pat.match(l)
            if not m or m.group(2) not in MOBS:
                continue
            x, y, z = float(m.group(3)), float(m.group(4)), float(m.group(5))
            if x != int(x) or z != int(z):
                continue
            key = (int(x), int(z))
            lo, hi, n = cols.get(key, (999, -999, 0))
            cols[key] = (min(lo, int(y)), max(hi, int(y)), n + 1)
    lines, nsp = [], 0
    for f in fs:
        D = set(map(tuple, f["D"]))
        for (x, z), (lo, hi, n) in sorted(cols.items()):
            if (x >> 4, z >> 4) in D:
                lines.append(f"S {x} {z} {lo - 5} {hi + 4}")
                nsp += 1
        lines += [f"D {cx} {cz}" for cx, cz in sorted(D)]
    with open(f"{outdir}/{bname}.spots", "w") as o:
        o.write("\n".join(lines) + "\n")
    open(f"{outdir}/{bname}.done", "w").write(json.dumps({"forts": [f["id"] for f in fs], "players": len(players), "spots": nsp, "secs": round(time.time() - t0), "peak": peak}))
    log(f"{bname}: 要塞 {len(fs)}・人 {len(players)}・湧き場所 {nsp}・{round(time.time() - t0)} 秒・メモリの山 {peak}")


todo = [b for b in sorted(batches) if (not only or b in only) and not os.path.exists(f"{outdir}/{b}.done")]
log(f"{head}: 残りの回 {len(todo)}")
q = list(todo)


def worker(k):
    while True:
        with lock:
            if not q:
                return
            b = q.pop(0)
        try:
            run_batch(k, b)
        except Exception as e:
            log(f"{b}: 失敗 {e!r}")


ths = [threading.Thread(target=worker, args=(k,)) for k in range(slots)]
for t in ths:
    t.start()
for t in ths:
    t.join()
log(f"{head}: おわり")
