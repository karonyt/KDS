#!/usr/bin/env python3
"""BDS が知っていて block_states.nbt（dragonfly）に無いブロックの状態を、BDS のログの PERM 行から足す。

    python3 -I tools/build-all/add-bds-blocks.py <bds.log> <block_states.nbt>

dragonfly が新しい版に追いつくまでの間、新しいブロック（26.70 の方解石・雪レンガ・氷塊レンガなど）を出せるようにする。
足すのは末尾（番号はハッシュなので並びは関係ない）。version は表のほかの行と同じ値。値の型は BDS のとおり（真偽 = byte・数 = int・文字 = string）。
BDS に無くて表にあるブロックは消さずに、名前を知らせる。
"""
import json, re, sys

log, path = sys.argv[1:3]
b = open(path, "rb").read()


def names_and_version(b):
    i = 0
    names = set()
    ver = None

    def vu():
        nonlocal i
        r = s = 0
        while True:
            x = b[i]; i += 1; r |= (x & 0x7F) << s; s += 7
            if x < 0x80:
                return r

    def st():
        nonlocal i
        n = vu(); v = b[i:i + n].decode(); i += n
        return v

    def tag(t):
        nonlocal i
        if t == 1:
            v = b[i]; i += 1; return v
        if t == 3:
            u = vu(); return (u >> 1) ^ -(u & 1)
        if t == 8:
            return st()
        if t == 10:
            d = {}
            while True:
                tt = b[i]; i += 1
                if tt == 0:
                    return d
                k = st(); d[k] = tag(tt)
        raise ValueError(t)

    while i < len(b):
        t = b[i]; i += 1; st(); c = tag(t)
        names.add(c["name"]); ver = c["version"]
    return names, ver


def vu(n):
    out = bytearray()
    while True:
        x = n & 0x7F; n >>= 7
        if n:
            out.append(x | 0x80)
        else:
            out.append(x); return bytes(out)


def s(v):
    e = v.encode(); return vu(len(e)) + e


def zz(n):
    return vu((n << 1) ^ (n >> 31) if n >= 0 else ((-n) << 1) - 1)


have, ver = names_and_version(b)
perms = {}
for l in open(log, errors="replace"):
    m = re.search(r"PERM (minecraft:\S+) (\{.*\})\s*$", l)
    if m:
        perms.setdefault(m.group(1), []).append(json.loads(m.group(2)))
assert perms, "PERM の行が無い"
add = bytearray()
n_blocks = n_states = 0
for name in sorted(set(perms) - have):
    n_blocks += 1
    for st in perms[name]:
        n_states += 1
        add += b"\x0a\x00" + b"\x08" + s("name") + s(name) + b"\x0a" + s("states")
        for k in sorted(st):
            v = st[k]
            if isinstance(v, bool):
                add += b"\x01" + s(k) + bytes([int(v)])
            elif isinstance(v, int):
                add += b"\x03" + s(k) + zz(v)
            else:
                add += b"\x08" + s(k) + s(str(v))
        add += b"\x00" + b"\x03" + s("version") + zz(ver) + b"\x00"
open(path, "wb").write(b + bytes(add))
gone = sorted(have - set(perms))
print(f"block_states.nbt: 足したブロック {n_blocks} 個（状態 {n_states}）・BDS に無いブロック {len(gone)} 個 {gone[:12]}")
