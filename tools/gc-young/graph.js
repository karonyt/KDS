// でたらめな物のつながり。同じ種なら、世代あり・なしで同じ結果になるはず
"use strict";
const [seed = 1, N = 300, STEPS = 20000, CHECK = 5000] = args;
let s0 = (seed * 2654435761) >>> 0 || 1;
const rnd = (n) => { s0 ^= s0 << 13; s0 >>>= 0; s0 ^= s0 >>> 17; s0 ^= s0 << 5; s0 >>>= 0; return s0 % n; };
let ids = 0, regs = 0, fins = 0;
const FR = new FinalizationRegistry(() => { fins++; });
const WM = new WeakMap(), WS = new WeakSet();
const pool = [];
const sym = Symbol("s");
class Node { #p; constructor(id) { this.id = id; this.l = [null, null, null]; } get priv() { return this.#p; } set priv(v) { this.#p = v; } self() { return () => this; } static make(id) { return new Node(id); } }
class Sub extends Node { constructor(id) { super(id); this.up = super.self(); } }
function* gen(o, a) { let k = a; try { while (true) { const x = yield k; if (x) k = x; o.l[1] = o.l[1]; } } finally { o.closed = true; } }
async function waiter(o, p, a) { const mine = { a, o }; const v = await p; mine.v = v; o.l[2] = v ?? null; return mine; }
async function* agen(o) { let i = 0; while (true) { yield { i: i++, o }; } }
const pick = () => pool[rnd(pool.length)];
function make() {
    const id = ids++, a = pick(), b = pick(), k = rnd(20);
    let o;
    switch (k) {
        case 0: o = { id, l: [a, b, null] }; break;
        case 1: o = new Node(id); o.l[0] = a; o.priv = b; break;
        case 2: o = new Sub(id); o.l[1] = a; break;
        case 3: { o = { id, l: [a, null, null] }; let v = b; o.get = () => v; o.set = (x) => { v = x; o.last = x; }; break; } // 閉じ込めた変数で輪
        case 4: { const m = new Map([[a, b]]); o = { id, l: [null, null, null], m }; m.set(o, m); m.set("k", o); o.it = m.entries(); o.it.next(); break; }
        case 5: { o = { id, l: [null, a, null] }; WM.set(o, { o, a, deep: [o] }); if (a) WM.set(a, o); WS.add(o); break; }
        case 6: { o = { id, l: [a, null, null] }; o.g = gen(o, b); o.g.next(); if (rnd(2)) o.g.next(o); break; }
        case 7: { o = { id, l: [null, null, null] }; const p = new Promise((res) => { o.res = res; }); o.w = waiter(o, p, a); if (rnd(3) == 0) o.res(b); break; }
        case 8: { o = { id, l: [b, null, null] }; o.p = Promise.resolve(o).then((x) => { x.l[2] = a; return x; }); break; }
        case 9: { o = { id, l: [null, null, null] }; o.f = function (x) { return [this, x]; }.bind(o, a); break; }
        case 10: { const t = { id, l: [a, null, null] }; const h = { get: (q, n) => q[n], set: (q, n, v) => { q[n] = v; return true; } }; o = new Proxy(t, h); h.back = o; break; }
        case 11: { o = { id, l: [null, b, null], get me() { return o; }, set me(v) { o.l[0] = v; } }; break; }
        case 12: { o = { id, l: [null, null, null], u8: new Uint8Array(rnd(3000)) }; o.u8.owner = o; break; }
        case 13: { const r = /(\w+)-(\d+)/dg.exec("abc-" + id + " x"); o = { id, l: [a, null, null], r, s: "p".repeat(rnd(50)) + id }; r.o = o; break; }
        case 14: { o = { id, l: [null, null, a] }; for (let i = 0; i < 5 + rnd(40); i++) o["k" + rnd(200)] = i & 1 ? o : i; break; }
        case 15: { o = { id, l: [null, null, null], [sym]: b }; o.wr = new WeakRef(o); if (a) o.wa = new WeakRef(a); break; }
        case 16: { o = new Function("a", "o", "return {id:o, l:[a,null,null], f(){return this.l;}, g: () => a}")(a, id); break; }
        case 17: { o = { id, l: [null, null, null] }; o.ag = agen(o); o.ag.next().then((x) => { o.x = x; }); break; }
        case 18: { o = Object.create(rnd(2) && a ? a : Object.prototype); Object.defineProperty(o, "id", { value: id, writable: true, configurable: true, enumerable: true }); o.l = [null, b, null]; break; }
        default: { const fn = function () { return fn; }; fn.id = id; fn.l = [a, null, null]; fn.prototype.x = fn; o = fn; }
    }
    if (rnd(4) == 0) { regs++; FR.register(o, id); }
    // 前からある物からも、新しい物へつなぐ
    if (a && rnd(2)) a.l[rnd(3)] = o;
    if (b && rnd(3) == 0) b.l[rnd(3)] = o;
    return o;
}
function mutate() {
    const o = pick(); if (!o) return;
    switch (rnd(8)) {
        case 0: o.l[rnd(3)] = pick(); break;
        case 1: o.l[rnd(3)] = null; break;
        case 2: if (Object.isExtensible(o)) for (let i = 0; i < 12; i++) o["d" + rnd(60)] = pick(); break;
        case 3: if (Object.isExtensible(o)) for (let i = 0; i < 60; i++) delete o["d" + i]; break;
        case 4: if (o.res) o.res(pick()); break;
        case 5: if (o.g) { try { o.g.next(pick()); } catch (e) { } } if (o.ag) o.ag.return(o); break;
        case 6: WM.delete(o); break;
        case 7: if (o.set) o.set(pick()); if (o.m) { o.m.clear(); o.m.set(pick(), o); } break;
    }
}
// 届く物の番号を足し合わせる（壊れていれば変わる）
function walk() {
    const seen = new Set(), q = pool.filter((x) => x); let h = 0;
    while (q.length) {
        const o = q.pop(); if (seen.has(o)) continue; seen.add(o);
        h = (Math.imul(h, 31) + o.id) | 0;
        for (const x of o.l) if (x) q.push(x);
        if (o.set && o.last) q.push(o.last);
    }
    return seen.size + ":" + h;
}
for (let i = 0; i < N; i++) pool.push(null);
for (let i = 1; i <= STEPS; i++) {
    if (rnd(3)) pool[rnd(N)] = rnd(8) ? make() : null; else mutate();
    if (i % 40 == 0) jobs();
    if (i % CHECK == 0) {
        const w = walk();
        gc(); jobs(); gc(); jobs();
        const m = stats();
        print(i, "届く", w, "物", m[0], "形", m[1], "関数", m[2]);
    }
}
pool.length = 0;
for (let i = 0; i < 6; i++) { gc(); jobs(); }
const m = stats();
print("片づけ後 物", m[0], "形", m[1], "関数", m[2], "登録", regs, "知らせ", fins);
print("#", gcstat());
