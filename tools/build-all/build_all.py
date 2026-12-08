#!/usr/bin/env python3
"""data/（ビルドに埋め込むバニラのデータ）を作る。tools/build-all.sh と同じ手順を、Windows でも動くように Python で書いたもの。

使い方:
  python -X utf8 tools/build-all/build_all.py --bds <BDS 1.26.66.1 のフォルダ> [--out data] [--cache .kds-cache] [--port 39400]

- BDS は Windows 版（bedrock_server.exe）でも Linux 版（bedrock_server）でもよい。取ってくるのは呼ぶ側（tools/windows/kds.ps1・build-all.sh）。
- Go と JDK 25 は、無ければキャッシュへ取ってくる（公式の配布。版と sha256 を固定）。
- 外から取るもの（dragonfly・pmmp・GeyserMC・minecraft-data・gophertunnel・Mojang の bedrock-samples と Java 版 server.jar）は commit・版を固定。
- BDS を一時的に 1 回起こしてパケットなどを撮る。止めるのは stop（強制終了しない）。
"""
import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.request
import zipfile

BDS_VERSION = "1.26.66.1"
DRAGONFLY_COMMIT = "0f9a3a5736267db60bf46e92d408f81be1de9a64"
SCHEMA_COMMIT = "1077ee640ed39f60266f7a7c8ab331ef76d7931e"
GEYSER_MAPPINGS_COMMIT = "6e7d6c55736f8363535434d02b0391f202e9b399"
GEYSER_VANILLA_ENTITIES_COMMIT = "07e7ecc42945e660d9654b01ad93b8656f490ef2"
GEYSER_BEDROCK_DEFS_COMMIT = "8f6a9d20b05c302282f9496314b7c18cf6d4cc53"
MCDATA_BEDROCK_COMMIT = "b43925ca90babfd63745de4bbcd84feb35c1b40c"
MCDATA_PC_COMMIT = "312f3cada17a7d9e2e1a1834fe26f17296163096"
BEDROCK_SAMPLES_TAG = "v1.26.60.5"
GOPHERTUNNEL_TAG = "v1.63.0"
JAVA_SERVER_26_3_SHA1 = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c"
JAVA_SERVER_1_21_11_SHA1 = "64bb6d763bed0a9f1d632ec347938594144943ed"
WIN = os.name == "nt"
if WIN:
    GO = ("https://go.dev/dl/go1.27.4.windows-amd64.zip", "178ab98950ac69ab25069307dc6ade79f3816e414cce95b4da166a115cde1e7e")
    JDK = ("https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2/OpenJDK25U-jdk_x64_windows_hotspot_25.0.5.1_2.zip",
           "849d380ab0a64d9098e7d3a2de28beb73841c3b255c8284f019ccd8748c5eb5b")
else:
    GO = ("https://go.dev/dl/go1.27.4.linux-amd64.tar.gz", "7226736c2339719cda28fbf3a54d71aa63bcefe376e98cef00034268dab24840")
    JDK = ("https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2/OpenJDK25U-jdk_x64_linux_hotspot_25.0.5.1_2.tar.gz",
           "760f91b22c3efc9bd1b64ff950598231be82928cc807e30691a0e7a2995a62c0")
EXE = ".exe" if WIN else ""
VANILLA = "vanilla/1.26.66"
TOOLS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))   # tools/
B = os.path.join(TOOLS, "build-all")
T0 = time.time()


def say(s):
    print(f"\n[{int(time.time() - T0):4d}s] == {s}", flush=True)


def die(s):
    print(f"NG: {s}", file=sys.stderr, flush=True)
    sys.exit(1)


def run(cmd, cwd=None, env=None, out=None, check=True):
    """コマンドを動かす。out にファイル名を渡せば標準出力をそこへ"""
    e = dict(os.environ, **(env or {}))
    if out:
        with open(out, "wb") as f:
            r = subprocess.run(cmd, cwd=cwd, env=e, stdout=f)
    else:
        r = subprocess.run(cmd, cwd=cwd, env=e)
    if check and r.returncode != 0:
        die(f"失敗（{r.returncode}）: {' '.join(map(str, cmd))}")
    return r.returncode


def py(script, *args, out=None, env=None):
    run([sys.executable, "-X", "utf8", "-I", script, *map(str, args)], out=out, env=env)


def dl(url, out, sha256=None, sha1=None):
    if not os.path.exists(out):
        os.makedirs(os.path.dirname(out), exist_ok=True)
        print(f"取る: {url}", flush=True)
        req = urllib.request.Request(url, headers={"User-Agent": "kds-build-all"})
        for i in range(3):
            try:
                with urllib.request.urlopen(req, timeout=120) as r, open(out + ".part", "wb") as f:
                    shutil.copyfileobj(r, f, 1 << 20)
                break
            except Exception as ex:
                if i == 2:
                    die(f"取れない: {url}（{ex}）")
                time.sleep(3)
        os.replace(out + ".part", out)
    for algo, want in (("sha256", sha256), ("sha1", sha1)):
        if want:
            h = hashlib.new(algo)
            with open(out, "rb") as f:
                for b in iter(lambda: f.read(1 << 20), b""):
                    h.update(b)
            if h.hexdigest() != want:
                os.remove(out)
                die(f"{algo} が合わない: {url}")
    return out


def extract(archive, dest, strip=0, only=None):
    """tar.gz か zip を dest へ。strip は先頭のフォルダをいくつ外すか。only は名前の頭で絞る"""
    tmp = dest + ".tmp"
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    if archive.endswith(".zip") or archive.endswith(".jar"):
        with zipfile.ZipFile(archive) as z:
            for m in z.infolist():
                parts = m.filename.split("/")[strip:]
                if not parts or not parts[0] or (only and not any(m.filename.startswith(o) for o in only)):
                    continue
                p = os.path.join(tmp, *parts)
                if m.is_dir():
                    os.makedirs(p, exist_ok=True)
                    continue
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with z.open(m) as a, open(p, "wb") as b:
                    shutil.copyfileobj(a, b)
    else:
        with tarfile.open(archive) as t:
            for m in t.getmembers():
                parts = m.name.split("/")[strip:]
                if not parts or not parts[0] or not (m.isfile() or m.isdir()):
                    continue   # リンクなどは要らない（Windows で作れないこともある）
                p = os.path.join(tmp, *parts)
                if m.isdir():
                    os.makedirs(p, exist_ok=True)
                    continue
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with t.extractfile(m) as a, open(p, "wb") as b:
                    shutil.copyfileobj(a, b)
                if m.mode & 0o111 and not WIN:
                    os.chmod(p, 0o755)
    shutil.rmtree(dest, ignore_errors=True)
    os.replace(tmp, dest)


def gh_archive(cache, repo, commit, name):
    dest = os.path.join(cache, "src", name)
    if not os.path.isdir(dest):
        a = dl(f"https://github.com/{repo}/archive/{commit}.tar.gz", os.path.join(cache, "dl", f"{name}-{commit}.tar.gz"))
        extract(a, dest, strip=1)
    return dest


def raw(cache, repo, ref, path, name):
    return dl(f"https://raw.githubusercontent.com/{repo}/{ref}/{path}", os.path.join(cache, name))


def set_props(path, kv):
    lines = open(path, encoding="utf-8").read().splitlines() if os.path.exists(path) else []
    keys = set()
    out = []
    for l in lines:
        k = l.split("=", 1)[0].strip()
        if k == "server-udp-ports":
            continue
        if k in kv:
            out.append(f"{k}={kv[k]}")
            keys.add(k)
        else:
            out.append(l)
    out += [f"{k}={v}" for k, v in kv.items() if k not in keys]
    open(path, "w", encoding="utf-8").write("\n".join(out) + "\n")


def wait_log(log, marks, secs, proc=None):
    end = time.time() + secs
    for m in marks:
        while True:
            txt = open(log, encoding="utf-8", errors="replace").read() if os.path.exists(log) else ""
            if m in txt:
                break
            if proc is not None and proc.poll() is not None:
                die(f"BDS が途中で終わった（{log} を見る）")
            if time.time() > end:
                die(f"BDS のログに '{m}' が出ない（{log} を見る）")
            time.sleep(1)


def free_port(start):
    """UDP で port と port+1 の両方を受けられる番号を探す（Windows は Hyper-V などが番号の範囲を予約していることがある）"""
    import socket
    for p in [start] + list(range(19140, 19190, 2)) + list(range(39400, 39450, 2)) + list(range(40100, 40150, 2)):
        ok = True
        for q, fam, host in ((p, socket.AF_INET, "0.0.0.0"), (p + 1, socket.AF_INET6, "::")):
            try:
                with socket.socket(fam, socket.SOCK_DGRAM) as so:
                    so.bind((host, q))
            except OSError:
                if fam == socket.AF_INET:
                    ok = False
        if ok:
            return p
    die("BDS に使える UDP の番号が見つからない")


def bds_session(bds, work, cap, out, port):
    """BDS を写して撮影用のパックを入れ、起こし、capture-bds で入って、撮れたら stop で止める（bds-session.sh と同じ）"""
    port = free_port(port)
    shutil.rmtree(work, ignore_errors=True)
    skip = {"worlds", "development_behavior_packs", "development_resource_packs", "bds.lock", "allowlist.json", "bds.log"}
    shutil.copytree(bds, work, ignore=lambda d, names: [n for n in names if d == bds and n in skip])
    os.makedirs(os.path.join(work, "development_behavior_packs"))
    wd = os.path.join(work, "worlds", "kdsbuild")
    os.makedirs(wd)
    set_props(os.path.join(work, "server.properties"), {
        "server-port": port, "server-portv6": port + 1, "transport": "raknet", "online-mode": "false", "allow-list": "false", "level-name": "kdsbuild",
        "level-seed": "1", "gamemode": "creative", "difficulty": "normal", "allow-cheats": "true", "default-player-permission-level": "operator",
        "content-log-console-output-enabled": "true", "content-log-file-enabled": "false", "max-players": "4", "view-distance": "8",
        "tick-distance": "4", "max-threads": "4"})
    packs = [(os.path.join(TOOLS, "bds-block-tags", "pack"), "bds-block-tags"), (os.path.join(TOOLS, "addon-run", "alias-dump"), "alias-dump"),
             (os.path.join(TOOLS, "addon-run", "lk-probe"), "lk-probe"), (os.path.join(B, "probe"), "probe")]
    want = []
    for src, n in packs:
        shutil.copytree(src, os.path.join(work, "development_behavior_packs", n))
        u = json.load(open(os.path.join(src, "manifest.json"), encoding="utf-8"))["header"]["uuid"]
        want.append({"pack_id": u, "version": [1, 0, 0]})
    json.dump(want, open(os.path.join(wd, "world_behavior_packs.json"), "w"))
    os.makedirs(out, exist_ok=True)
    log = os.path.join(out, "bds.log")
    exe = os.path.join(work, "bedrock_server" + EXE)
    if not WIN:
        os.chmod(exe, 0o755)
    env = dict(os.environ, LD_LIBRARY_PATH=".") if not WIN else None
    with open(log, "wb") as lf:
        p = subprocess.Popen([exe], cwd=work, stdin=subprocess.PIPE, stdout=lf, stderr=subprocess.STDOUT, env=env)
        try:
            wait_log(log, ["Server started"], 300, p)
            print(f"BDS 起動（ポート {port}）", flush=True)
            for l in open(log, encoding="utf-8", errors="replace").read().splitlines():
                if "port" in l.lower() or "ipv4" in l.lower():
                    print("  BDS: " + l.strip(), flush=True)
            clog = os.path.join(out, "capture.log")
            for i in range(3):
                # 「Server started」のあと、受け付けられるまで少しかかることがある（Windows）。3 回まで試し直す
                time.sleep(5)
                with open(clog, "wb") as cf:
                    r = subprocess.run([cap, f"127.0.0.1:{port}", os.path.join(out, "capture"), "12"], env=dict(os.environ, CAPTURE_ALL="165"),
                                       stdout=cf, stderr=subprocess.STDOUT).returncode
                if r == 0:
                    break
                print(f"capture-bds が入れなかった（{i + 1} 回目）", flush=True)
            if r != 0:
                tail = open(clog, encoding="utf-8", errors="replace").read().splitlines()[-15:]
                print("---- capture.log の最後 ----\n" + "\n".join(tail) + "\n----", flush=True)
                tail = open(log, encoding="utf-8", errors="replace").read().splitlines()[-10:]
                print("---- BDS のログの最後 ----\n" + "\n".join(tail) + "\n----", flush=True)
                die(f"capture-bds が BDS に入れなかった（{clog}）")
            wait_log(log, ["TAGS-END", "AD END", "LK DONE", "BSV END", "ARCH END"], 600, p)
            print("撮影おわり。stop で止める", flush=True)
        finally:
            if p.poll() is None:
                try:
                    p.stdin.write(b"stop\n")
                    p.stdin.flush()
                except OSError:
                    pass
                try:
                    p.wait(180)
                except subprocess.TimeoutExpired:
                    die(f"BDS が stop のあと 180 秒たっても終わらない（強制終了はしない。{work} を確かめる）")
    print("BDS 停止", flush=True)


def main():
    repo = os.path.dirname(TOOLS)
    ap = argparse.ArgumentParser()
    ap.add_argument("--bds", required=True)
    ap.add_argument("--out", default=os.path.join(repo, "data"))
    ap.add_argument("--cache", default=os.path.join(repo, ".kds-cache"))
    # BDS の既定と同じ 19132（使われていれば空いている番号を探す）。Linux の build-all.sh は本番とぶつからない 39400
    ap.add_argument("--port", type=int, default=19132)
    ap.add_argument("--static", default=os.path.join(B, "static"))
    a = ap.parse_args()
    cache = os.path.abspath(a.cache)
    bds = os.path.abspath(a.bds)
    for d in ("dl", "src", "work", "run", "bin", "stage", "tools"):
        os.makedirs(os.path.join(cache, d), exist_ok=True)
    stage = os.path.join(cache, "stage", "data")
    shutil.rmtree(stage, ignore_errors=True)
    V = os.path.join(stage, *VANILLA.split("/"))
    for d in (V, os.path.join(stage, "java", "26.3"), os.path.join(stage, "block_upgrade")):
        os.makedirs(d)

    say(f"1. BDS {BDS_VERSION}: {bds}")
    for f in ("bedrock_server" + EXE, "behavior_packs/vanilla", "resource_packs/vanilla/texts/en_US.lang"):
        if not os.path.exists(os.path.join(bds, f)):
            die(f"BDS のフォルダに {f} が無い: {bds}")

    say("2. 外から取る入力（commit 固定）")
    dfsrc = gh_archive(cache, "df-mc/dragonfly", DRAGONFLY_COMMIT, "dragonfly")
    schema = gh_archive(cache, "pmmp/BedrockBlockUpgradeSchema", SCHEMA_COMMIT, "block-upgrade-schema")
    gmap = gh_archive(cache, "GeyserMC/mappings", GEYSER_MAPPINGS_COMMIT, "geyser-mappings")
    gsrc = os.path.join(cache, "src", "gsrc")
    raw(cache, "GeyserMC/Geyser", GEYSER_VANILLA_ENTITIES_COMMIT, "core/src/main/java/org/geysermc/geyser/entity/VanillaEntities.java", "src/gsrc/VanillaEntities.java")
    raw(cache, "GeyserMC/Geyser", GEYSER_BEDROCK_DEFS_COMMIT, "core/src/main/java/org/geysermc/geyser/entity/BedrockEntityDefinitions.java", "src/gsrc/BedrockEntityDefinitions.java")
    mcd_be = os.path.join(cache, "src", "mcdata-bedrock", "data", "bedrock", "1.26.60")
    mcd_pc = os.path.join(cache, "src", "mcdata-pc", "data", "pc", "26.3")
    for f in ("blocks.json", "blockStates.json", "blockCollisionShapes.json", "items.json"):
        raw(cache, "PrismarineJS/minecraft-data", MCDATA_BEDROCK_COMMIT, f"data/bedrock/1.26.60/{f}", f"src/mcdata-bedrock/data/bedrock/1.26.60/{f}")
    for f in ("blocks.json", "items.json", "entities.json", "blockCollisionShapes.json"):
        raw(cache, "PrismarineJS/minecraft-data", MCDATA_PC_COMMIT, f"data/pc/26.3/{f}", f"src/mcdata-pc/data/pc/26.3/{f}")
    samples = os.path.join(cache, "src", "bedrock-samples", "resource_pack")
    for f in ("sounds.json", "blocks.json", "sounds/sound_definitions.json"):
        raw(cache, "Mojang/bedrock-samples", BEDROCK_SAMPLES_TAG, f"resource_pack/{f}", f"src/bedrock-samples/resource_pack/{f}")
    skin = raw(cache, "Sandertv/gophertunnel", GOPHERTUNNEL_TAG, "minecraft/skin_geometry.json", f"dl/skin_geometry-{GOPHERTUNNEL_TAG}.json")
    jar26 = dl(f"https://piston-data.mojang.com/v1/objects/{JAVA_SERVER_26_3_SHA1}/server.jar", os.path.join(cache, "dl", "server-26.3.jar"), sha1=JAVA_SERVER_26_3_SHA1)
    jar121 = dl(f"https://piston-data.mojang.com/v1/objects/{JAVA_SERVER_1_21_11_SHA1}/server.jar", os.path.join(cache, "dl", "server-1.21.11.jar"), sha1=JAVA_SERVER_1_21_11_SHA1)

    say("3. Go と JDK 25")
    godir = os.path.join(cache, "tools", "go")
    go = os.path.join(godir, "bin", "go" + EXE)
    if not os.path.exists(go):
        extract(dl(GO[0], os.path.join(cache, "dl", os.path.basename(GO[0])), sha256=GO[1]), godir, strip=1)
    jdk = os.path.join(cache, "tools", "jdk25")
    if not os.path.exists(os.path.join(jdk, "bin", "javap" + EXE)):
        extract(dl(JDK[0], os.path.join(cache, "dl", os.path.basename(JDK[0]).replace("%2B", "+")), sha256=JDK[1]), jdk, strip=1)
    jbin = os.path.join(jdk, "bin")
    gopath = os.path.join(cache, "gopath")
    goenv = {"GOPATH": gopath, "GOFLAGS": "-mod=mod -modcacherw", "GOTOOLCHAIN": "local", "GOTELEMETRY": "off", "CGO_ENABLED": "0",
             "GOCACHE": os.path.join(cache, "gocache")}
    run([go, "version"], env=goenv)

    say("4. behavior_packs → bp と、そこから切り出す表")
    py(os.path.join(TOOLS, "vanilla-pack.py"), bds, os.path.join(V, "bp"))
    say(f"5. dragonfly（{DRAGONFLY_COMMIT[:7]}）→ dragonfly.json・block_states.nbt・data_driven_blocks.nbt")
    dfx = os.path.join(cache, "work", "df-export")
    shutil.rmtree(dfx, ignore_errors=True)
    shutil.copytree(os.path.join(TOOLS, "df-export"), dfx)
    gm = os.path.join(dfx, "go.mod")
    lines = [f"replace github.com/df-mc/dragonfly => {dfsrc.replace(os.sep, '/')}" if l.startswith("replace github.com/df-mc/dragonfly =>") else l
             for l in open(gm, encoding="utf-8").read().splitlines()]
    open(gm, "w", encoding="utf-8").write("\n".join(lines) + "\n")
    run([go, "run", ".", os.path.join(V, "dragonfly.json")], cwd=dfx, env=goenv)
    py(os.path.join(TOOLS, "fix-block-props.py"), os.path.join(V, "dragonfly.json"), mcd_be)
    for f in ("block_states.nbt", "data_driven_blocks.nbt"):
        shutil.copy(os.path.join(dfsrc, "server", "world", f), V)
    shutil.copy(os.path.join(dfsrc, "LICENSE"), os.path.join(V, "LICENSE"))
    py(os.path.join(TOOLS, "biomes-from-bp.py"), os.path.join(V, "bp", "biomes"), os.path.join(V, "biomes.json"))
    for s in ("foods-from-bp.py", "furnace-recipes.py", "mobs-from-bp.py", "spawn-groups-from-bp.py"):
        py(os.path.join(TOOLS, s), V)
    py(os.path.join(B, "ambient-sounds.py"), os.path.join(V, "bp"), os.path.join(V, "ambient_sounds.json"))
    py(os.path.join(B, "pack-misc.py"), "features", os.path.join(V, "bp"), os.path.join(V, "features.json.gz"))
    py(os.path.join(B, "pack-misc.py"), "lang", os.path.join(bds, "resource_packs", "vanilla", "texts", "en_US.lang"), os.path.join(V, "en_US.lang.gz"))

    say(f"6. BDS をポート {a.port} で一時的に起こして撮る（Windows ではファイアウォールの許可を聞かれたら許可する）")
    capx = os.path.join(cache, "work", "capture-bds")
    shutil.rmtree(capx, ignore_errors=True)
    shutil.copytree(os.path.join(TOOLS, "capture-bds"), capx)
    cap = os.path.join(cache, "bin", "capture-bds" + EXE)
    run([go, "build", "-o", cap, "."], cwd=capx, env=goenv)
    rb = os.path.join(cache, "run", "bds")
    shutil.rmtree(rb, ignore_errors=True)
    bds_session(bds, os.path.join(cache, "work", "bds"), cap, rb, a.port)
    if f"Version: {BDS_VERSION}" not in open(os.path.join(rb, "bds.log"), encoding="utf-8", errors="replace").read():
        die(f"この BDS は {BDS_VERSION} ではない。データは {BDS_VERSION} 用")
    cw = os.path.join(cache, "run", "capture-work")
    shutil.rmtree(cw, ignore_errors=True)
    shutil.copytree(os.path.join(rb, "capture"), cw)
    run([cap, "decode", cw])
    run([cap, "commands", cw])
    for f in ("recipes.json", "commands.json"):
        shutil.copy(os.path.join(cw, f), V)
    py(os.path.join(B, "probe-convert.py"), os.path.join(rb, "bds.log"), cw, V, stage)
    py(os.path.join(TOOLS, "block-alias", "make.py"), os.path.join(stage, "ad-lines.txt"), os.path.join(V, "block_states.nbt"), out=os.path.join(stage, "block_alias.json"))
    os.remove(os.path.join(stage, "ad-lines.txt"))

    say("7. block_upgrade・skin_geometry・静的な表")
    py(os.path.join(B, "block-upgrade.py"), schema, os.path.join(stage, "block_upgrade"))
    json.dump(json.load(open(skin, encoding="utf-8")), open(os.path.join(stage, "skin_geometry.json"), "w", encoding="utf-8"), separators=(",", ":"))
    for f in os.listdir(os.path.join(a.static, "java")):
        shutil.copy(os.path.join(a.static, "java", f), os.path.join(stage, "java", f))
    shutil.copy(os.path.join(a.static, "pick.tsv"), os.path.join(V, "pick.tsv"))

    say("8. Java 版 server.jar 26.3 / 1.21.11（データとして読む）→ java/26.3・worldgen.json.gz・structures.json.gz")
    jw = os.path.join(cache, "work", "java")
    shutil.rmtree(jw, ignore_errors=True)
    inner = {}
    for v, jar in (("26.3", jar26), ("1.21.11", jar121)):
        b = os.path.join(jw, v, "b")
        extract(jar, b, only=("META-INF/versions/", "META-INF/libraries/", "version.json"))
        inner[v] = os.path.join(jw, v, "inner.jar")
        shutil.copy(os.path.join(b, "META-INF", "versions", v, f"server-{v}.jar"), inner[v])
        extract(inner[v], os.path.join(jw, v, "x"), only=("data/",))
    gen = os.path.join(jw, "gen")
    os.makedirs(gen)
    run([os.path.join(jbin, "java" + EXE), "-Xmx1g", "-DbundlerMainClass=net.minecraft.data.Main", "-jar", jar26, "--reports", "--output", "out"], cwd=gen,
        out=os.path.join(jw, "reports.log"))
    py(os.path.join(TOOLS, "structure-data.py"), inner["1.21.11"], inner["26.3"], os.path.join(V, "structures.json.gz"))
    wg = lambda v, *p: os.path.join(jw, v, "x", "data", "minecraft", *p)
    py(os.path.join(TOOLS, "worldgen-data.py"), wg("1.21.11", "worldgen"), wg("26.3", "worldgen"), os.path.join(gen, "out", "reports", "biome_parameters", "minecraft"),
       os.path.join(V, "worldgen.json.gz"), wg("1.21.11", "tags", "block"), wg("26.3", "tags", "block"))
    jenv = {"PATH": jbin + os.pathsep + os.environ.get("PATH", "")}
    run([sys.executable, "-X", "utf8", "-I", os.path.join(TOOLS, "java-data.py"), jar26, gmap, gsrc, mcd_pc, os.path.join(stage, "java", "26.3")], cwd=jw, env=jenv)
    # 登録の表（java-check/registries.sh と同じ: Registries.java をコンパイルして動かす）
    libs = os.path.join(jw, "26.3", "b", "META-INF", "libraries")
    cp = os.pathsep.join([inner["26.3"]] + [os.path.join(r, f) for r, _, fs in os.walk(libs) for f in fs if f.endswith(".jar")])
    chk, reg = os.path.join(jw, "chk"), os.path.join(jw, "reg")
    os.makedirs(chk)
    os.makedirs(reg)
    run([os.path.join(jbin, "javac" + EXE), "-nowarn", "-cp", cp, "-d", chk, os.path.join(TOOLS, "java-check", "Registries.java")])
    run([os.path.join(jbin, "java" + EXE), "-Xmx768m", "-cp", chk + os.pathsep + cp, "Registries", reg], cwd=jw, out=os.path.join(jw, "registries.log"))
    run([sys.executable, "-X", "utf8", "-I", os.path.join(TOOLS, "java-fx-data.py"), samples, gmap, reg, os.path.join(stage, "java", "26.3")], cwd=jw)
    py(os.path.join(TOOLS, "java-lang.py"), os.path.join(bds, "resource_packs", "vanilla", "texts"), os.path.join(stage, "java", "26.3", "bedrock_lang.tsv.gz"))
    shutil.rmtree(jw, ignore_errors=True)

    say("9. version.json・SOURCE")
    gtdir = os.path.join(gopath, "pkg", "mod", "github.com", "sandertv", f"gophertunnel@{GOPHERTUNNEL_TAG}")
    py(os.path.join(B, "write-meta.py"), stage, VANILLA, BDS_VERSION, DRAGONFLY_COMMIT, SCHEMA_COMMIT, GEYSER_MAPPINGS_COMMIT, MCDATA_BEDROCK_COMMIT,
       MCDATA_PC_COMMIT, BEDROCK_SAMPLES_TAG, GOPHERTUNNEL_TAG, gtdir)

    say(f"10. {a.out} へ置く")
    out = os.path.abspath(a.out)
    shutil.rmtree(out, ignore_errors=True)
    shutil.copytree(stage, out)
    n = sum(len(fs) for _, _, fs in os.walk(out))
    say(f"おわり: data に {n} ファイル（{int(time.time() - T0)} 秒）")


if __name__ == "__main__":
    main()
