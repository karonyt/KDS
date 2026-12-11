#!/usr/bin/env python3
"""BDS で測った全ブロックの部品（BlockCompProbe の CPR 行を集めた json）から src/script/js/api/62-blockcomp-data.js を作る。
使い方: python3 gen.py <comp-bds.json> <62-blockcomp-data.js>
測り方: BlockCompProbe を入れた BDS に入る（落ちる種類は START を進めて飛ばす。s4pd の comp-loop.sh）。"""
import json, sys
B = json.load(open(sys.argv[1]))
V = {t: r for t, r in B.items() if isinstance(r, dict) and t.startswith('minecraft:')}
tup, idx, rows = [], {}, []
for t in sorted(V):
    r = V[t]
    k = [r['c'], r['m'], r['v'], r['p'], r['mv']]
    s = json.dumps(k, separators=(',', ':'))
    if s not in idx:
        idx[s] = len(tup); tup.append(k)
    rows.append(t[10:] + ' ' + str(idx[s]))
inst = {t: r['i'][1] for t, r in V.items() if r['i'][1] != 'note.none'}
js = '''// ScriptAPI の JS 側の一部（62-blockcomp-data.js）。tools/use-cmp/blockcomp で BDS 1.26.70.3 の全バニラブロックを測った表（いつもの形の値。12/11）。
// BCOMP_T[i] = [climbable [canClimb, canHoldPositionWhileSneaking], map_color [color, tintedColor, tintMethod], vibration [dampen, occlude],
//              precipitation [accumulatesSnow, isSnowLoggable, obstructsRain], movable [movementType, stickyType]]
// 生成: tools/use-cmp/blockcomp/gen.py（直さずに作り直す）
    const BCOMP_T = %s;
    const BCOMP_S = "%s";
    const BCOMP_INSTR = %s;
    let BCOMP_M = null;
    const bcompOf = (id) => {
        if (!BCOMP_M) { BCOMP_M = new Map(); for (const e of BCOMP_S.split(";")) { const i = e.indexOf(" "); BCOMP_M.set("minecraft:" + e.slice(0, i), BCOMP_T[+e.slice(i + 1)]); } }
        return BCOMP_M.get(id);
    };
''' % (json.dumps(tup, separators=(',', ':')), ';'.join(rows), json.dumps(inst, separators=(',', ':')))
open(sys.argv[2], 'w').write(js)
