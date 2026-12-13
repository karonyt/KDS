//! 動的プロパティ（world/entity の getDynamicProperty・setDynamicProperty）とプレイヤーの id の保存。
//! BDS と同じく、パック（uuid）ごとに分ける。持ち主は "" がワールド、ほかは Entity.id。
//! `<ワールド>/script/dynamic_properties.json` に、変わっていれば 30 秒ごと・止めるときに書く（書くのは別スレッド、tmp → rename）。
//! BDS のワールドの DynamicProperties は、起きたときに world/bds_players.rs が取り込む（無いときだけ）。エンティティの分は取り込まない（モブの記録の bds_extra で BDS へは戻る）。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Dv {
    B(bool),
    N(f64),
    S(String),
    V([f64; 3]),
}

impl Dv {
    fn bytes(&self) -> usize {
        match self {
            Dv::B(_) => 1,
            Dv::N(_) => 8,
            Dv::S(s) => s.len(),
            Dv::V(_) => 24,
        }
    }
    fn to_json(&self) -> serde_json::Value {
        match self {
            Dv::B(b) => (*b).into(),
            Dv::N(n) => serde_json::Number::from_f64(*n).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
            Dv::S(s) => s.clone().into(),
            Dv::V(v) => serde_json::json!({ "v": v }),
        }
    }
    fn from_json(j: &serde_json::Value) -> Option<Dv> {
        Some(match j {
            serde_json::Value::Bool(b) => Dv::B(*b),
            serde_json::Value::Number(n) => Dv::N(n.as_f64()?),
            serde_json::Value::String(s) => Dv::S(s.clone()),
            serde_json::Value::Object(o) => {
                let a = o.get("v")?.as_array()?;
                Dv::V([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
            }
            _ => return None,
        })
    }
}

pub struct Store {
    path: PathBuf,
    /// パックの uuid → 持ち主 → キー → 値
    packs: HashMap<String, HashMap<String, BTreeMap<String, Dv>>>,
    /// xuid（無ければ "name:名前"）→ Entity.id
    player_ids: BTreeMap<String, String>,
    /// BDS の記録の動的プロパティをもう取り込んだ人（xuid）。12/13: 取り込む前に KDS へ来た人（資源4）にも、無いキーだけ 1 回足す
    bds_merged: std::collections::BTreeSet<String>,
    next_pid: i64,
    dirty: bool,
    saving: Option<std::thread::JoinHandle<()>>,
}

impl Store {
    pub fn load(world: &Path) -> Store {
        let path = world.join("script").join("dynamic_properties.json");
        let mut s = Store { path, packs: HashMap::new(), player_ids: BTreeMap::new(), bds_merged: Default::default(), next_pid: 1, dirty: false, saving: None };
        let Ok(b) = std::fs::read(&s.path) else { return s };
        let j: serde_json::Value = match serde_json::from_slice(&b) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("script: {} を読めない（空で始める・元は .bad へ）: {e}", s.path.display());
                let _ = std::fs::rename(&s.path, s.path.with_extension("json.bad"));
                return s;
            }
        };
        if let Some(a) = j["bds_merged"].as_array() {
            s.bds_merged = a.iter().filter_map(|v| v.as_str().map(String::from)).collect();
        }
        if let Some(o) = j["player_ids"].as_object() {
            for (k, v) in o {
                if let Some(v) = v.as_str() {
                    s.player_ids.insert(k.clone(), v.to_string());
                }
            }
        }
        s.next_pid = j["next_pid"].as_i64().unwrap_or(1).max(1);
        let mut n = 0usize;
        if let Some(packs) = j["packs"].as_object() {
            for (uuid, owners) in packs {
                let pm = s.packs.entry(uuid.clone()).or_default();
                for (owner, kv) in owners.as_object().into_iter().flatten() {
                    let m = pm.entry(owner.clone()).or_default();
                    for (k, v) in kv.as_object().into_iter().flatten() {
                        if let Some(d) = Dv::from_json(v) {
                            m.insert(k.clone(), d);
                            n += 1;
                        }
                    }
                }
            }
        }
        eprintln!("script: 動的プロパティ {n} 件・プレイヤーの id {} 人を読んだ（{}）", s.player_ids.len(), s.path.display());
        s
    }

    pub fn get(&self, pack: &str, owner: &str, key: &str) -> Option<&Dv> {
        self.packs.get(pack)?.get(owner)?.get(key)
    }

    pub fn set(&mut self, pack: &str, owner: &str, key: &str, v: Option<Dv>) {
        let m = self.packs.entry(pack.to_string()).or_default().entry(owner.to_string()).or_default();
        match v {
            Some(v) => {
                if m.get(key) != Some(&v) {
                    m.insert(key.to_string(), v);
                    self.dirty = true;
                }
            }
            None => {
                if m.remove(key).is_some() {
                    self.dirty = true;
                }
            }
        }
    }

    /// 全部のパックの持ち主の名前（重なりなし）
    pub fn owners(&self) -> Vec<String> {
        let mut v: Vec<String> = self.packs.values().flat_map(|p| p.iter().filter(|(_, m)| !m.is_empty()).map(|(o, _)| o.clone())).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn keys(&self, pack: &str, owner: &str) -> Vec<String> {
        self.packs.get(pack).and_then(|p| p.get(owner)).map(|m| m.keys().cloned().collect()).unwrap_or_default()
    }

    pub fn bytes(&self, pack: &str, owner: &str) -> usize {
        self.packs.get(pack).and_then(|p| p.get(owner)).map(|m| m.iter().map(|(k, v)| k.len() + v.bytes()).sum()).unwrap_or(0)
    }

    /// 持ち主の分を全部のパックから捨てる（消えたエンティティ）
    pub fn remove_owner(&mut self, owner: &str) {
        for p in self.packs.values_mut() {
            if p.remove(owner).is_some_and(|m| !m.is_empty()) {
                self.dirty = true;
            }
        }
    }

    pub fn clear(&mut self, pack: &str, owner: &str) {
        if let Some(m) = self.packs.get_mut(pack).and_then(|p| p.get_mut(owner)) {
            if !m.is_empty() {
                m.clear();
                self.dirty = true;
            }
        }
    }

    /// この持ち主の値が 1 つでもあるか
    pub fn has_owner(&self, owner: &str) -> bool {
        self.packs.values().any(|m| m.contains_key(owner))
    }

    /// この人の id をもう決めてあるか（KDS で初めてか）
    pub fn has_player(&self, key: &str) -> bool {
        self.player_ids.contains_key(key)
    }

    /// BDS の UniqueID をそのまま id にする（BDS から来た人。アドオンが player.id で覚えた値とつながる）
    pub fn set_player_id(&mut self, key: &str, id: String) -> String {
        self.player_ids.insert(key.to_string(), id.clone());
        self.dirty = true;
        id
    }

    /// BDS の記録の動的プロパティをもう取り込んだか・取り込んだ印を付ける
    pub fn bds_merged(&self, key: &str) -> bool {
        self.bds_merged.contains(key)
    }
    pub fn mark_bds_merged(&mut self, key: &str) {
        if self.bds_merged.insert(key.to_string()) {
            self.dirty = true;
        }
    }

    /// owner にまだ無いキーだけ BDS の値を足す。足した数
    pub fn import_bds_missing(&mut self, owner: &str, c: &crate::proto::nbt::Compound) -> usize {
        let mut n = 0;
        for (pack, pv) in &c.0 {
            let crate::proto::nbt::Value::Compound(kv) = pv else { continue };
            for (k, x) in &kv.0 {
                if self.get(pack, owner, k).is_some() {
                    continue;
                }
                if let Some(v) = crate::world::bds_players::dp_json(x).as_ref().and_then(Dv::from_json) {
                    self.set(pack, owner, k, Some(v));
                    n += 1;
                }
            }
        }
        n
    }

    /// BDS の DynamicProperties（パック → キー → 値の NBT）を持ち主 owner に入れる。入れた数
    pub fn import_bds(&mut self, owner: &str, c: &crate::proto::nbt::Compound) -> usize {
        let mut n = 0;
        for (pack, pv) in &c.0 {
            let crate::proto::nbt::Value::Compound(kv) = pv else { continue };
            for (k, x) in &kv.0 {
                if let Some(v) = crate::world::bds_players::dp_json(x).as_ref().and_then(Dv::from_json) {
                    self.set(pack, owner, k, Some(v));
                    n += 1;
                }
            }
        }
        n
    }

    /// プレイヤーの Entity.id（BDS と同じ形: -(n << 32) + 1 の数字の文字）。初めての人には新しく作って保存する。
    pub fn player_id(&mut self, key: &str) -> String {
        if let Some(id) = self.player_ids.get(key) {
            return id.clone();
        }
        // BDS から来た人は BDS の UniqueID（同じ -(n << 32) + 1 の形）を使うので、新しい人の番号はそれとぶつからない大きさから（12/13）
        self.next_pid = self.next_pid.max(1 << 30);
        let id = (-(self.next_pid << 32) + 1).to_string();
        self.next_pid += 1;
        self.player_ids.insert(key.to_string(), id.clone());
        self.dirty = true;
        id
    }

    /// 変わっていれば書く（wait なら書き終わるまで待つ）
    pub fn save_if_dirty(&mut self, wait: bool) {
        if let Some(h) = self.saving.take() {
            if wait || h.is_finished() {
                let _ = h.join();
            } else {
                self.saving = Some(h);
                return;
            }
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let t = std::time::Instant::now();
        let mut packs = serde_json::Map::new();
        for (uuid, owners) in &self.packs {
            let mut om = serde_json::Map::new();
            for (owner, kv) in owners {
                if kv.is_empty() {
                    continue;
                }
                let m: serde_json::Map<String, serde_json::Value> = kv.iter().map(|(k, v)| (k.clone(), v.to_json())).collect();
                om.insert(owner.clone(), serde_json::Value::Object(m));
            }
            packs.insert(uuid.clone(), serde_json::Value::Object(om));
        }
        let j = serde_json::json!({ "version": 1, "next_pid": self.next_pid, "player_ids": self.player_ids, "bds_merged": self.bds_merged, "packs": packs });
        let body = j.to_string();
        let ms = t.elapsed();
        let path = self.path.clone();
        let h = std::thread::spawn(move || {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let tmp = path.with_extension("json.tmp");
            match std::fs::write(&tmp, body.as_bytes()).and_then(|_| std::fs::rename(&tmp, &path)) {
                Ok(()) => {
                    if std::env::var_os("KARO_SCRIPT_STATS").is_some() {
                        eprintln!("script: 動的プロパティを保存 {} KB（組み立て {ms:?}）", body.len() / 1024);
                    }
                }
                Err(e) => eprintln!("script: 動的プロパティを保存できない {}: {e}", path.display()),
            }
        });
        if wait {
            let _ = h.join();
        } else {
            self.saving = Some(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("karo-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::load(&dir);
        s.set("p", "", "a", Some(Dv::S("x".into())));
        s.set("p", "-4294967295", "b", Some(Dv::V([1.0, 2.0, 3.0])));
        s.set("p", "", "c", Some(Dv::N(1.5)));
        s.set("q", "", "a", Some(Dv::B(true)));
        let id = s.player_id("123");
        assert_eq!(id, "-4294967295");
        assert_eq!(s.player_id("123"), id);
        s.save_if_dirty(true);
        let t = Store::load(&dir);
        assert_eq!(t.get("p", "", "a"), Some(&Dv::S("x".into())));
        assert_eq!(t.get("p", "-4294967295", "b"), Some(&Dv::V([1.0, 2.0, 3.0])));
        assert_eq!(t.get("q", "", "a"), Some(&Dv::B(true)));
        assert_eq!(t.get("p", "", "c"), Some(&Dv::N(1.5)));
        assert_eq!(t.player_ids.get("123").map(String::as_str), Some("-4294967295"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
