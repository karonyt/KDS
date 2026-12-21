//! 動的プロパティの保存にかかる本体のスレッドの時間（12/21）。
//!   cargo run --release --example store_bench -- <ワールドのフォルダ（script/dynamic_properties.json がある所）>
use karo_server::script::store::{Dv, Store};
use std::time::Instant;

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("ワールドのフォルダ"));
    let mut s = Store::load(&dir);
    let owners = s.owners();
    for round in 0..4 {
        // 持ち主 30 人の値を変える（30 秒のうちに変わる分のつもり）
        for (i, o) in owners.iter().take(30).enumerate() {
            s.set("bench", o, "k", Some(Dv::N((round * 100 + i) as f64)));
        }
        // ワールドの持ち主（""）の大きなパックにも 500 キー（本番は 30 秒で 5 持ち主・ワールドの 13 MB が変わる）
        for i in 0..500 {
            s.set("bench-world", "", &format!("w{i}"), Some(Dv::N((round * 1000 + i) as f64)));
        }
        let t = Instant::now();
        s.save_if_dirty(false);
        let main = t.elapsed();
        s.save_if_dirty(true);
        println!("{round}: 本体のスレッド {main:?}（持ち主 {} 人）", owners.len());
    }
}
