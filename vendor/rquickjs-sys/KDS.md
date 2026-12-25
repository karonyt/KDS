# KDS で手を入れた所

元: [rquickjs-sys 0.15.0](https://crates.io/crates/rquickjs-sys/0.15.0)（中の QuickJS は quickjs-ng）。
使わない物（QuickJS の試験・道具、wasm 用の部品、作らない環境の bindings）は写していない。

## 小さい掃除（世代別の GC）

QuickJS は参照の数が 0 になった物をその場で消し、輪になって互いを指しているごみだけを掃除（`JS_RunGC`）で片づける。
掃除は毎回全部の物をたどるので、アドオンが大きいほど止まる時間が長い（KaroEarth の Earth は約 138 万個で 1 回 0.45 秒）。

`JS_SetGCYoungSize(rt, n)` で、メモリを n バイト使うたびに「前の掃除から後に作られた物」だけを見る掃除をする。

- 掃除で残った物は `gc_old_list` へ移り、全部の掃除（メモリが前の全部の掃除の後の 1.5 倍になった時・`JS_RunGC`）まで見ない。
- 古い物が新しい物を指していても、書き込みを見張る必要はない。QuickJS の掃除は「見ている物どうしの参照を引いてみて、
  数が残った物は外から使われている」と数える方式なので、見ていない古い物からの参照は、C のコードからの参照と同じく残る。
- 片づけるごみだけが指していた古い物は、輪を消したあとに消す（`gc_late_list`）。
- 前からある物を通る輪は、次の全部の掃除まで残る。
- 小さい掃除をする時は、次のどちらか早い方。長さは見る物の数で決まるので、数でも切る（`js_trigger_gc`）。
  - メモリが、前の掃除から後のいちばん少ない所より n バイト増えた時（減ったあとは、境も下げる）。
  - 前の掃除から後に作られて、いまも残っている物（`gc_young_count`）が n / 512 個を超えた時。古い物を新しい物に入れ替え続けると、
    メモリは増えないのに新しい物だけがたまる。
- n = 0（始めの値）なら、元と同じ動き。

足した関数: `JS_SetGCYoungSize`・`JS_TakeGCStats`（`src/lib.rs` にも宣言）。使う所は KDS の `src/script/gc.rs`。
`build.rs` には、C を変えた時に作り直す 1 行（`rerun-if-changed=quickjs`）だけ足した。

確かめ方: `tools/gc-young/run.sh`（`-DGC_YOUNG_CHECK` で `gc_young_count` が一覧の数と同じかも見る）。長さは `shrink.js`・`big.js`。QuickJS に付いている試験（`run-test262 -c tests.conf`・`api-test`）も、
`-DGC_YOUNG_SIZE_DEFAULT=2000` と `-DFORCE_GC_AT_MALLOC -DGC_YOUNG_SIZE_DEFAULT=1` で、ふつうの版と ASan の版の両方を通した（2026-12-25）。

## 版を上げる時

元のフォルダと見比べて（`diff -u`）、上の所を写す。QuickJS の側で掃除の作り（`gc_decref`・`gc_scan`・`gc_free_cycles`・
`gc_obj_list` を使う所）が変わっていないかを先に見る。
