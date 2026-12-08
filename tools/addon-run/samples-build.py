# Mojang の見本を esbuild でまとめ、packs/<名前>/ に BP として置く（エディター用は除く）
# 置き場: /srv/bulk/work/sapi2-samples（minecraft-samples・minecraft-scripting-samples を depth 1 で clone、tools/ に esbuild・@minecraft/math・@minecraft/vanilla-data）。
import json, os, re, shutil, subprocess, glob, sys
ROOT = "/srv/bulk/work/sapi2-samples"
OUT = ROOT + "/packs"
ESB = ROOT + "/tools/node_modules/.bin/esbuild"
shutil.rmtree(OUT, ignore_errors=True); os.makedirs(OUT)
res = []
for cfg in sorted(glob.glob(ROOT + "/minecraft-*/**/just.config.ts", recursive=True)):
    if "node_modules" in cfg: continue
    proj = os.path.dirname(cfg)
    src = open(cfg).read()
    ents = re.findall(r'entryPoint:\s*path\.join\(__dirname,\s*"([^"]+)"\)', src)
    outs = re.findall(r'outfile:\s*path\.resolve\(__dirname,\s*"([^"]+)"\)', src)
    bps = [os.path.dirname(m) for m in glob.glob(proj + "/behavior_packs/*/manifest.json")]
    sbps = [b for b in bps if any(x.get("type") == "script" for x in json.load(open(b + "/manifest.json")).get("modules", []))]
    name = os.path.relpath(proj, ROOT).replace("/", "__")
    if not sbps:
        continue
    for e, o in zip(ents, outs):
        if "editor" in e or any("server-editor" in d.get("module_name", "") for b in sbps for d in json.load(open(b + "/manifest.json")).get("dependencies", [])) and len(sbps) == 1:
            res.append((name, "エディター用なので除く")); continue
        # 入口に合う BP（debug_tools は ingame/editor）
        bp = sbps[0]
        if len(sbps) > 1:
            key = o.split("/")[-3]
            bp = next((b for b in sbps if key in os.path.basename(b)), sbps[0])
        dst = OUT + "/" + name + ("__" + os.path.basename(bp) if len(sbps) > 1 else "")
        shutil.copytree(bp, dst, ignore=shutil.ignore_patterns("scripts"))
        r = subprocess.run([ESB, os.path.join(proj, e), "--bundle", "--format=esm", "--platform=neutral", "--target=es2020",
                            "--external:@minecraft/server", "--external:@minecraft/server-ui", "--external:@minecraft/server-gametest",
                            "--external:@minecraft/server-net", "--external:@minecraft/server-admin", "--external:@minecraft/server-editor",
                            "--external:@minecraft/debug-utilities", "--external:@minecraft/server-graphics",
                            "--outfile=" + dst + "/scripts/main.js", "--log-level=error",
                            "--main-fields=module,main", "--resolve-extensions=.ts,.js,.mjs"],
                           capture_output=True, text=True, env={**os.environ, "NODE_PATH": ROOT + "/tools/node_modules"})
        res.append((os.path.basename(dst), "OK" if r.returncode == 0 else "NG " + r.stderr.strip()[:300]))
for n, s in res: print(n, s)
