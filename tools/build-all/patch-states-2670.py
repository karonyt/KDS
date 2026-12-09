#!/usr/bin/env python3
"""block_states.nbt（dragonfly の表）に、統合版 26.70 で増えたブロックの状態を足す。

    python3 -I tools/build-all/patch-states-2670.py <block_states.nbt>

dragonfly が 26.70 に追いつくまでの間の埋め合わせ。BDS 1.26.70.3 に全ブロックを setblock させ、返ってきた番号（状態のハッシュ）が
表に無かったものを調べた（12/10。tools/use-cmp/README.md の「表の点検」）:
  - unpowered_repeater・powered_repeater: locked（byte）が増えた
  - scaffolding: bottom（byte）が増えた
足りないままだと、26.70 のクライアントはそのブロックを知らない番号として受け取り、正しく表示しない。
もとの状態 1 つを、新しい状態の値の数だけに増やす（もとの並びの位置に、値の順で置く。先頭 = 既定）。もう足してあれば何もしない。
最後に、BDS が返した番号と合うかを確かめる。
"""
import sys

ADD = {
    "minecraft:unpowered_repeater": ("locked", [0, 1]),
    "minecraft:powered_repeater": ("locked", [0, 1]),
    "minecraft:scaffolding": ("bottom", [0, 1]),
}
# BDS 1.26.70.3 の setblock が返した番号（名前, 状態, 番号）
CHECK = [
    ("minecraft:unpowered_repeater", {"minecraft:cardinal_direction": "south", "repeater_delay": 0, "locked": ("B", 0)}, 3866289516),
    ("minecraft:powered_repeater", {"minecraft:cardinal_direction": "south", "repeater_delay": 0, "locked": ("B", 0)}, 3183996689),
    ("minecraft:scaffolding", {"stability": 0, "stability_check": ("B", 0), "bottom": ("B", 1)}, 2951130836),
]

path = sys.argv[1]
b = open(path, "rb").read()
i = 0


def vu():
    global i
    r = s = 0
    while True:
        x = b[i]; i += 1; r |= (x & 0x7F) << s; s += 7
        if x < 0x80:
            return r


def rs():
    global i
    n = vu(); v = b[i:i + n].decode(); i += n
    return v


def tag(t):
    global i
    if t == 1:
        v = b[i]; i += 1; return ("B", v)
    if t == 3:
        u = vu(); return (u >> 1) ^ -(u & 1)
    if t == 8:
        return rs()
    if t == 10:
        d = {}
        while True:
            tt = b[i]; i += 1
            if tt == 0:
                return d
            k = rs(); d[k] = tag(tt)
    raise ValueError(t)


def wv(n):
    out = bytearray()
    while True:
        x = n & 0x7F; n >>= 7
        if n:
            out.append(x | 0x80)
        else:
            out.append(x); return bytes(out)


def ws(v):
    e = v.encode(); return wv(len(e)) + e


def zz(n):
    return wv((n << 1) if n >= 0 else ((-n) << 1) - 1)


def entry(name, states, version):
    o = bytearray(b"\x0a\x00" + b"\x08" + ws("name") + ws(name) + b"\x0a" + ws("states"))
    for k, v in states.items():
        if isinstance(v, tuple):
            o += b"\x01" + ws(k) + bytes([v[1]])
        elif isinstance(v, int):
            o += b"\x03" + ws(k) + zz(v)
        else:
            o += b"\x08" + ws(k) + ws(v)
    o += b"\x00" + b"\x03" + ws("version") + zz(version) + b"\x00"
    return bytes(o)


def block_hash(name, states):
    def s16(v):
        e = v.encode(); return len(e).to_bytes(2, "little") + e
    d = bytearray([10, 0, 0, 8]) + s16("name") + s16(name) + bytes([10]) + s16("states")
    for k in sorted(states):
        v = states[k]
        if isinstance(v, tuple):
            d += bytes([1]) + s16(k) + bytes([v[1]])
        elif isinstance(v, int):
            d += bytes([3]) + s16(k) + v.to_bytes(4, "little", signed=True)
        else:
            d += bytes([8]) + s16(k) + s16(v)
    d += bytes([0, 0])
    h = 0x811C9DC5
    for x in d:
        h = ((h ^ x) * 0x01000193) & 0xFFFFFFFF
    return h


out = bytearray()
done = {}
hashes = set()
while i < len(b):
    start = i
    t = b[i]; i += 1; rs(); c = tag(t)
    name, states = c["name"], c["states"]
    key, vals = ADD.get(name, (None, []))
    if key is None or key in states:
        out += b[start:i]
        hashes.add(block_hash(name, states))
        continue
    for v in vals:
        st = dict(states); st[key] = ("B", v)
        st = {k: st[k] for k in sorted(st)}
        out += entry(name, st, c["version"])
        hashes.add(block_hash(name, st))
        done[name] = done.get(name, 0) + 1
for name, st, h in CHECK:
    assert block_hash(name, st) == h, f"計算が合わない: {name}"
    assert h in hashes, f"表に入っていない: {name} {st}"
if done:
    open(path, "wb").write(bytes(out))
print("block_states.nbt: 26.70 の状態を足した", done if done else "（もう足してある）")
