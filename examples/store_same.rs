//! 読んで書き直した動的プロパティが元と同じ中身か（12/21）。 store_same <ワールド> <書く先のワールド>
use karo_server::script::store::Store;
fn main() {
    let a = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let b = std::path::PathBuf::from(std::env::args().nth(2).unwrap());
    let _ = std::fs::create_dir_all(b.join("script"));
    std::fs::copy(a.join("script/dynamic_properties.json"), b.join("script/dynamic_properties.json")).unwrap();
    let mut s = Store::load(&b);
    s.set_player_id("__bench_touch__", "1".into());
    s.save_if_dirty(true);
    let x: serde_json::Value = serde_json::from_slice(&std::fs::read(a.join("script/dynamic_properties.json")).unwrap()).unwrap();
    let mut y: serde_json::Value = serde_json::from_slice(&std::fs::read(b.join("script/dynamic_properties.json")).unwrap()).unwrap();
    y["player_ids"].as_object_mut().unwrap().remove("__bench_touch__");
    println!("同じ: {}", x == y);
}
