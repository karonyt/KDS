#!/usr/bin/env python3
"""BDS の ScriptAPI が見せる「消えた状態」の表 data/block_alias.json を作る。

入力: tools/addon-run/alias-dump を BDS に入れて撮った行（"AD D ..." / "AD W ..."）と、karo の block_states.nbt。
  python3 tools/block-alias/make.py <撮った行のファイル> data/vanilla/1.26.66/block_states.nbt > data/block_alias.json

BDS 1.26.66 は、平らにされた（名前に入った）状態を今も見せる: red_wool は {"color":"red"}、brick_slab は
{"minecraft:vertical_half":"bottom","top_slot_bit":false,"stone_slab_type":"brick"}。withState・resolve でこれを変えると別の名前になる。
出力:
  "f": [ {値: 名前} ... ]           … 固定の消えた状態を変えたときの行き先（同じ表は 1 つにまとめる）
  "b": { 名前: { 状態: [0, 値, f の番号] | [1, 今の状態, {今の値: 見せる値}] } }
    0 = 名前で決まる値（変えると f の行き先へ）、1 = 今の状態を写した値（top_slot_bit ← minecraft:vertical_half など）
  "o": { 名前: [状態の名前 ...] }   … getAllStates の並び（BDS の登録順）。名前順と同じものは載せない
"""
import json, re, struct, sys

def real_states(path):
    b = open(path, 'rb').read(); i = 0
    def vu():
        nonlocal i; r = 0; s = 0
        while True:
            x = b[i]; i += 1; r |= (x & 0x7f) << s; s += 7
            if x < 0x80: return r
    def st():
        nonlocal i; n = vu(); v = b[i:i+n].decode(); i += n; return v
    def tag(t):
        nonlocal i
        if t == 1: v = b[i]; i += 1; return v
        if t == 2: v = struct.unpack('<h', b[i:i+2])[0]; i += 2; return v
        if t == 3: u = vu(); return (u >> 1) ^ -(u & 1)
        if t == 8: return st()
        if t == 10:
            d = {}
            while True:
                tt = b[i]; i += 1
                if tt == 0: return d
                k = st(); d[k] = tag(tt)
        if t == 9:
            et = b[i]; i += 1; u = vu(); n = (u >> 1) ^ -(u & 1); return [tag(et) for _ in range(n)]
        raise ValueError(t)
    real = {}
    while i < len(b):
        t = b[i]; i += 1; st(); c = tag(t)
        real.setdefault(c['name'], set()).update(c.get('states', {}).keys())
    return real

def main():
    real = real_states(sys.argv[2])
    D, W = {}, []
    for l in open(sys.argv[1]):
        l = l.rstrip('\n')
        m = re.match(r'AD D (\S+) (\{.*\})$', l)
        if m:
            D[m[1]] = json.loads(m[2]); continue
        m = re.match(r'AD W (\S+) (\S+) (\S+) (\S+) (\{.*\})$', l)
        if m:
            W.append((m[1], m[2], json.loads(m[3]), m[4], json.loads(m[5])))
    fams, fam_ix, out = [], {}, {}
    for n, s0 in D.items():
        alias = [k for k in s0 if k not in real.get(n, set())]
        if not alias:
            continue
        e = {}
        for a in alias:
            # 今の状態を変えると一緒に変わるなら写し
            mir = {}
            src = None
            for (wn, k, v, tn, s1) in W:
                if wn == n and tn == n and k in real.get(n, set()) and s1.get(a) != s0[a]:
                    src = k; mir[json.dumps(v)] = s1[a]
            if src:
                mir[json.dumps(s0[src])] = s0[a]
                e[a] = [1, src, mir]
                continue
            dest = {json.dumps(s0[a]): n}
            for (wn, k, v, tn, s1) in W:
                if wn == n and k == a:
                    dest[json.dumps(v)] = tn
            key = json.dumps(dest, sort_keys=True)
            if key not in fam_ix:
                fam_ix[key] = len(fams); fams.append(dest)
            e[a] = [0, s0[a], fam_ix[key]]
        out[n] = e
    # getAllStates の並び（BDS の登録順。名前順と違う名前だけ）
    order = {n: list(s0) for n, s0 in D.items() if list(s0) != sorted(s0)}
    # 値は JSON の文字列のまま持つ（"\"red\"" / "true" / "3"）。Rust は serde_json で読み直す
    json.dump({"f": fams, "b": out, "o": order}, sys.stdout, separators=(',', ':'), sort_keys=True)

main()
