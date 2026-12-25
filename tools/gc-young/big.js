// 大きい世界（読み込みのあとのアドオンと同じくらい）で、掃除 1 回の長さ。args: 物の数(万), 輪のごみを作る回数
"use strict";
const [MAN = 138, ROUNDS = 60] = args;
const keep = [];
for (let i = 0; i < MAN * 10000 / 5; i++) { const o = { id: i, name: "item_" + (i % 5000), pos: { x: i, y: 1, z: 2 }, tags: ["a", "b"] }; o.f = () => o.id; keep.push(o); }
gc(); print("作り終わり 物", stats()[0], (stats()[5] / 1e6).toFixed(0) + " MB", gcstat());
let live = [];
for (let r = 0; r < ROUNDS; r++) {
    // 1 回に 2 万の輪（すぐごみになる）・百に 1 つはしばらく残る
    for (let i = 0; i < 20000; i++) { const a = { i }, b = { a, s: "x".repeat(i % 60) }; a.b = b; if (i % 100 == 0) { live.push(a); if (live.length > 2000) live.shift(); } keep[(i * 7919 + r) % keep.length].last = b.s; }
}
print("終わり 物", stats()[0], (stats()[5] / 1e6).toFixed(0) + " MB", gcstat());
