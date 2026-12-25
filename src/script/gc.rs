//! スクリプトのメモリの掃除（QuickJS の GC）を短くする。
//!
//! 参照の数が 0 になった物は QuickJS がその場で消す。掃除が要るのは、輪になって互いを指しているごみだけ。元の QuickJS は
//! そのために毎回全部の物をたどるので、アドオンが大きいほど止まる時間が長い（Earth は読み込んだだけで約 138 万個。
//! 12/24 の本番で、10〜30 分に 1 回、0.43〜0.48 秒 全員が止まっていた）。
//! そこで、前の掃除から後に作られた物だけを見る「小さい掃除」を間に入れる（しくみは vendor/rquickjs-sys/KDS.md）。
//! 全部を見る掃除は、小さい掃除で片づかない分がたまって、前の全部の掃除の後の 1.5 倍まで増えた時だけになる。
//! 小さい掃除の長さは、見る物の数で決まる。メモリが増えなくても（古い物を新しい物に入れ替え続ける・大きく減ったあと）新しい物が
//! 約 8 千個たまれば掃除する（12/25 の本番: 前はメモリの量だけで決めていて、大きく減ったあと 17 分たまった分を 1 回で見て、603 ms 止まった）。

use rquickjs::{Ctx, qjs};

/// これだけ新しく使うたびに小さい掃除をする（バイト）。新しい物がこの 1/512 個たまった時も（quickjs.c の GC_YOUNG_OBJECT_SIZE）
const YOUNG: usize = 4 << 20;

/// 起動時に一度。server.properties の script-gc-young（MB）で変えられる。0 なら元の QuickJS と同じ
pub(super) fn start(c: &Ctx) {
    let mb = std::env::var("KARO_SCRIPT_GC_YOUNG").ok().and_then(|v| v.trim().parse::<f64>().ok());
    set(c, mb.map_or(YOUNG, |mb| (mb * 1024.0 * 1024.0) as usize));
}

fn set(c: &Ctx, size: usize) {
    // SAFETY: c が生きている間はその Runtime も生きている。数を 1 つ書くだけ
    unsafe { qjs::JS_SetGCYoungSize(qjs::JS_GetRuntime(c.as_raw().as_ptr()), size) };
}

/// 前に読んだ時から後の、掃除の数と長さ
fn take(c: &Ctx) -> qjs::JSGCStats {
    let mut s = qjs::JSGCStats::default();
    // SAFETY: 同上。渡した s に書くだけ
    unsafe { qjs::JS_TakeGCStats(qjs::JS_GetRuntime(c.as_raw().as_ptr()), &mut s) };
    s
}

/// 小さい掃除の記録（1200 tick ごとに 1 行にする）
#[derive(Default)]
pub(super) struct Log {
    count: u64,
    ns: u64,
    max_ns: u64,
    size: u64,
}

impl Log {
    /// 毎 tick。全部の掃除は止まる時間が長いので、あった時にすぐ書く
    pub(super) fn tick(&mut self, c: &Ctx, tick: u64) {
        let s = take(c);
        let ms = |ns: u64| ns as f64 / 1e6;
        let mb = |b: u64| b as f64 / 1e6;
        if s.full_count > 0 {
            eprintln!("script-gc: 全部の掃除 {} 回・{:.0} ms（残り {} 個・{:.0} MB）", s.full_count, ms(s.full_ns), s.last_kept, mb(s.last_size));
        }
        if s.young_count > 0 {
            self.count += s.young_count;
            self.ns += s.young_ns;
            self.max_ns = self.max_ns.max(s.young_max_ns);
            self.size = s.last_size;
        }
        if tick % 1200 == 0 && self.count > 0 {
            eprintln!(
                "script-gc: 小さい掃除 {} 回・平均 {:.1} ms・最大 {:.1} ms（いま {:.0} MB）",
                self.count,
                ms(self.ns) / self.count as f64,
                ms(self.max_ns),
                mb(self.size)
            );
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    /// 輪のごみをたくさん作る。残した物（keep）は、前からある物が新しい物を指す形にもする
    const JS: &str = "
        const keep = [];
        let bad = 0;
        for (let i = 0; i < 60000; i++) {
            const a = { i }, b = { a };
            a.b = b;
            if (i % 300 === 0) keep.push(a);
            keep[i % keep.length].last = b;
        }
        for (const a of keep) if (a.b.a !== a || (a.last && a.last.a.b !== a.last)) bad++;
        keep.length * 1000 + bad";

    fn run(young: usize) -> (i32, qjs::JSGCStats, i64) {
        let rt = Runtime::new().unwrap();
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|c| set(&c, young));
        rt.set_gc_threshold(0);
        let n = ctx.with(|c| c.eval::<i32, _>(format!("(() => {{ {} }})()", JS.replace("keep.length * 1000", "return keep.length * 1000"))).unwrap());
        let s = ctx.with(|c| take(&c));
        rt.run_gc();
        let left = rt.memory_usage().obj_count;
        assert_eq!(ctx.with(|c| take(&c)).full_count, 1, "頼んだ掃除は全部を見る");
        (n, s, left)
    }

    #[test]
    fn young_collections_keep_the_same_objects() {
        let (n0, s0, left0) = run(0);
        let (n1, s1, left1) = run(64 << 10);
        assert_eq!((n0, n1), (200_000, 200_000));
        assert_eq!(s0.young_count, 0, "0 なら元の QuickJS と同じ");
        assert!(s1.young_count > 10, "小さい掃除が動く: {s1:?}");
        assert!(s1.full_count < s0.full_count + 2, "全部の掃除は増えない: {s0:?} {s1:?}");
        assert_eq!(left0, left1, "片づけた後に残る物の数は同じ");
    }

    /// 前からある物を通る輪は、小さい掃除では残り、全部の掃除で消える
    #[test]
    fn old_cycles_wait_for_a_full_collection() {
        let rt = Runtime::new().unwrap();
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|c| set(&c, 32 << 10));
        rt.set_gc_threshold(0);
        let eval = |js: &str| {
            let n = ctx.with(|c| c.eval::<i32, _>(js).unwrap());
            let _ = ctx.with(|c| c.drain_jobs().is_ok());
            n
        };
        eval(
            "globalThis.fins = 0; globalThis.fr = new FinalizationRegistry(() => { fins++; });
             globalThis.o = {}; o.me = o; fr.register(o, 1);
             globalThis.churn = () => { for (let i = 0; i < 5000; i++) { const a = {}; a.a = a; } return 1; };
             churn()",
        );
        rt.run_gc(); // o は「前からある物」になる
        ctx.with(|c| take(&c));
        eval("o = null; churn()");
        let s = ctx.with(|c| take(&c));
        assert!(s.young_count > 0 && s.full_count == 0, "{s:?}");
        assert_eq!(eval("fins"), 0);
        rt.run_gc();
        let _ = ctx.with(|c| c.drain_jobs().is_ok());
        assert_eq!(eval("fins"), 1);
    }

    /// メモリが大きく減ったあと、古い物を新しい物に入れ替え続けても（メモリは増えない）、新しい物をためすぎない
    #[test]
    fn replaced_objects_do_not_pile_up() {
        let rt = Runtime::new().unwrap();
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|c| set(&c, 256 << 10));
        rt.set_gc_threshold(0);
        let eval = |js: &str| ctx.with(|c| c.eval::<i32, _>(js).unwrap());
        eval(
            "globalThis.make = i => ({ i, p: { i } });
             globalThis.keep = []; for (let i = 0; i < 20000; i++) keep.push(make(i));
             globalThis.peak = []; for (let i = 0; i < 40000; i++) peak.push(make(i));
             0",
        );
        rt.run_gc();
        ctx.with(|c| take(&c));
        eval("peak = null; for (let i = 0; i < 40000; i++) keep[i % 20000] = make(i); 0");
        let s = ctx.with(|c| take(&c));
        // 8 万個を 512 個ずつ
        assert!(s.full_count == 0 && s.young_count >= 150 && s.last_kept <= 600, "{s:?}");
    }
}
