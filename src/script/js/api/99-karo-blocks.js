// ScriptAPI の JS 側の一部（99-karo-blocks.js）。karo だけの API: ブロックをまとめて置く（karo.blocks）。99-karo-view.js の後ろ。
// Rust: src/script/host/block.rs（N.bfills）。型は docs/karo-blocks.d.ts。
    {
        const bkDim = (d) => {
            const i = typeof d === "number" ? d : d instanceof Dimension ? d._i : dimIndex(typeof d === "string" ? d : d?.id ?? "");
            if (!(i >= 0)) throw new KaroError(`karo.blocks: Dimension '${d?.id ?? d}' is invalid.`);
            return i;
        };
        const blocks = Object.freeze({
            // fillBatch(dimension, [{ from, to, block }]): 箱を順に重ねた結果を 1 回で書き、見ている人へも 1 回で送る。変わった数を返す
            fillBatch(dimension, fills) {
                const dim = bkDim(dimension), a = [];
                for (const f of fills) {
                    const p = f?.from, q = f?.to;
                    if (!p || !q || ![p.x, p.y, p.z, q.x, q.y, q.z].every(Number.isFinite)) throw new TypeError("karo.blocks.fillBatch: from・to は {x, y, z}");
                    a.push(Math.floor(Math.min(p.x, q.x)), Math.floor(Math.min(p.y, q.y)), Math.floor(Math.min(p.z, q.z)),
                        Math.floor(Math.max(p.x, q.x)), Math.floor(Math.max(p.y, q.y)), Math.floor(Math.max(p.z, q.z)), permArg(f.block)._r);
                }
                if (!a.length) return 0;
                bump();
                return N.bfills(dim, a);
            },
        });
        g.karo = Object.freeze({ ...g.karo, blocks });
    }
