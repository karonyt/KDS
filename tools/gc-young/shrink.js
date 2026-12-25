// メモリが減ったあとと、古い物を新しい物に入れ替え続ける時の、小さい掃除 1 回の長さ（12/25 の本番: 落ちた砂 9 万個が片づいたあと、
// 境が前の高さのまま残り、17 分ぶんの新しい物を 1 回でたどって 603 ms 止まった）。args: 前からある物の数(万)・山の物の数(万)・入れ替える回数
"use strict";
const [MAN = 60, PEAK = 60, ROUNDS = 60] = args;
const one = i => ({ id: i, name: "n" + (i % 5000), pos: { x: i, y: 1, z: 2 }, tags: ["a", "b"] });
const keep = [];
for (let i = 0; i < MAN * 10000 / 3; i++) keep.push(one(i));
let peak = [];
for (let i = 0; i < PEAK * 10000 / 3; i++) peak.push(one(i));
gc(); print("作り終わり 物", stats()[0], (stats()[5] / 1e6).toFixed(0) + " MB", gcstat());
peak = null;
print("山が消えた  物", stats()[0], (stats()[5] / 1e6).toFixed(0) + " MB");
const turn = n => { for (let r = 0; r < n; r++) for (let i = 0; i < 10000; i++) keep[(i * 7919 + r * 104729) % keep.length] = one(i); };
turn(ROUNDS);
print("入れ替え    物", stats()[0], (stats()[5] / 1e6).toFixed(0) + " MB", gcstat());
