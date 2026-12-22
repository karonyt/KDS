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
            Dv::S(s) => s.len() + 1,
            Dv::V(_) => 12,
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
    /// キーごとに組み立てた JSON（"キー":値）。変わったキーだけ保存のときに作り直す（12/21: Earth は 14.6 MB で、
    /// 30 秒ごとに本体のスレッドで全部を組み立てて 50〜90 ms 止まっていた。変わるのはワールドの持ち主（13 MB・5 万キー）など少し）
    frag: HashMap<(String, String), HashMap<String, std::sync::Arc<String>>>,
    stale: std::collections::HashSet<(String, String, String)>,
}

impl Store {
    pub fn load(world: &Path) -> Store {
        let path = world.join("script").join("dynamic_properties.json");
        let mut s = Store { path, packs: HashMap::new(), player_ids: BTreeMap::new(), bds_merged: Default::default(), next_pid: 1, dirty: false, saving: None, frag: HashMap::new(), stale: Default::default() };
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
        // 保存の組み立てを先に済ませる（最初の保存で全部を組み立てて止まらないように。起きるときに済ませる）
        for (u, owners) in &s.packs {
            for (o, kv) in owners {
                if !kv.is_empty() {
                    let f = kv.iter().map(|(k, v)| (k.clone(), std::sync::Arc::new(pair(k, v)))).collect();
                    s.frag.insert((u.clone(), o.clone()), f);
                }
            }
        }
        s
    }

    /// 変わったキーの JSON を組み立て直す
    fn build_frags(&mut self) {
        for (pack, owner, key) in std::mem::take(&mut self.stale) {
            let v = self.packs.get(&pack).and_then(|p| p.get(&owner)).and_then(|kv| kv.get(&key));
            let ok = (pack, owner);
            match v {
                Some(v) => {
                    let f = self.frag.entry(ok).or_default();
                    f.insert(key.clone(), std::sync::Arc::new(pair(&key, v)));
                }
                None => {
                    if let Some(f) = self.frag.get_mut(&ok) {
                        f.remove(&key);
                        if f.is_empty() {
                            self.frag.remove(&ok);
                        }
                    }
                }
            }
        }
    }

    pub fn get(&self, pack: &str, owner: &str, key: &str) -> Option<&Dv> {
        self.packs.get(pack)?.get(owner)?.get(key)
    }

    pub fn set(&mut self, pack: &str, owner: &str, key: &str, v: Option<Dv>) {
        let m = self.packs.entry(pack.to_string()).or_default().entry(owner.to_string()).or_default();
        let changed = match v {
            Some(v) => {
                if m.get(key) != Some(&v) {
                    m.insert(key.to_string(), v);
                    true
                } else {
                    false
                }
            }
            None => m.remove(key).is_some(),
        };
        if changed {
            self.dirty = true;
            self.stale.insert((pack.to_string(), owner.to_string(), key.to_string()));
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

    /// 大きさの数え方（BDS 1.26.70.3）: 名前の長さ + 1、値は 数 8・真偽 1・文字は長さ + 1・位置 12
    pub fn bytes(&self, pack: &str, owner: &str) -> usize {
        self.packs.get(pack).and_then(|p| p.get(owner)).map(|m| m.iter().map(|(k, v)| k.len() + 1 + v.bytes()).sum()).unwrap_or(0)
    }

    /// 持ち主の分を全部のパックから捨てる（消えたエンティティ）
    pub fn remove_owner(&mut self, owner: &str) {
        for (uuid, p) in self.packs.iter_mut() {
            if p.remove(owner).is_some_and(|m| !m.is_empty()) {
                self.dirty = true;
            }
            self.frag.remove(&(uuid.clone(), owner.to_string()));
        }
    }

    pub fn clear(&mut self, pack: &str, owner: &str) {
        if let Some(m) = self.packs.get_mut(pack).and_then(|p| p.get_mut(owner)) {
            if !m.is_empty() {
                m.clear();
                self.dirty = true;
                self.frag.remove(&(pack.to_string(), owner.to_string()));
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
        // 変わった持ち主だけ組み立て直す（読んだときに全部済ませてある）
        self.build_frags();
        // パックごとに（持ち主の名前, 組み立てたキーの並び）。文字列は Arc で渡すだけ（つなぐのは書くスレッド）
        let mut parts: Vec<Part> = self.packs.keys().map(|u| (u.clone(), vec![])).collect();
        parts.sort_by(|a, b| a.0.cmp(&b.0));
        for ((uuid, owner), f) in &self.frag {
            if let Ok(i) = parts.binary_search_by(|p| p.0.as_str().cmp(uuid)) {
                parts[i].1.push((owner.clone(), f.values().cloned().collect()));
            }
        }
        let head = format!(
            "{{\"version\":1,\"next_pid\":{},\"player_ids\":{},\"bds_merged\":{},\"packs\":",
            self.next_pid,
            serde_json::to_string(&self.player_ids).unwrap_or_else(|_| "{}".into()),
            serde_json::to_string(&self.bds_merged).unwrap_or_else(|_| "[]".into())
        );
        let ms = t.elapsed();
        let path = self.path.clone();
        let h = std::thread::spawn(move || {
            let body = join_parts(head, parts);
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

/// パック（uuid）・その持ち主ごとの組み立てたキー（"キー":値）
type Part = (String, Vec<(String, Vec<std::sync::Arc<String>>)>);

/// "キー":値
fn pair(k: &str, v: &Dv) -> String {
    let mut s = serde_json::to_string(k).unwrap_or_default();
    s.push(':');
    s.push_str(&v.to_json().to_string());
    s
}

/// 保存する JSON をつなぐ（書くスレッドで）
fn join_parts(head: String, parts: Vec<Part>) -> String {
    let total: usize = head.len() + parts.iter().map(|(u, o)| u.len() + 8 + o.iter().map(|(n, f)| n.len() + 8 + f.iter().map(|x| x.len() + 1).sum::<usize>()).sum::<usize>()).sum::<usize>() + 8;
    let mut b = String::with_capacity(total);
    b.push_str(&head);
    b.push('{');
    for (i, (uuid, owners)) in parts.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str(&serde_json::to_string(uuid).unwrap_or_default());
        b.push_str(":{");
        for (j, (owner, f)) in owners.iter().enumerate() {
            if j > 0 {
                b.push(',');
            }
            b.push_str(&serde_json::to_string(owner).unwrap_or_default());
            b.push_str(":{");
            for (n, x) in f.iter().enumerate() {
                if n > 0 {
                    b.push(',');
                }
                b.push_str(x);
            }
            b.push('}');
        }
        b.push('}');
    }
    b.push_str("}}");
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Store {
        /// 今の中身を書いて、書いた JSON を返す
        fn to_body(&mut self) -> String {
            self.dirty = true;
            self.save_if_dirty(true);
            std::fs::read_to_string(&self.path).unwrap()
        }
    }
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
        assert_eq!(s.player_id("123"), id);
        s.save_if_dirty(true);
        let t = Store::load(&dir);
        assert_eq!(t.get("p", "", "a"), Some(&Dv::S("x".into())));
        assert_eq!(t.get("p", "-4294967295", "b"), Some(&Dv::V([1.0, 2.0, 3.0])));
        assert_eq!(t.get("q", "", "a"), Some(&Dv::B(true)));
        assert_eq!(t.get("p", "", "c"), Some(&Dv::N(1.5)));
        assert_eq!(t.player_ids.get("123"), Some(&id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 変わった持ち主だけ組み立て直しても、全部を読み直すと今の中身と同じ（値の変更・消す・持ち主ごと消す・空にする）
    #[test]
    fn incremental_save() {
        let dir = std::env::temp_dir().join(format!("karo-store-inc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::load(&dir);
        for o in 0..20 {
            for k in 0..5 {
                s.set("p", &format!("o{o}"), &format!("k{k}"), Some(Dv::N((o * 10 + k) as f64)));
                s.set("q\"x", &format!("o{o}"), "a\"b", Some(Dv::S(format!("v{o}\n"))));
            }
        }
        s.save_if_dirty(true);
        s.set("p", "o3", "k1", Some(Dv::S("changed".into())));
        s.set("p", "o4", "k2", None);
        s.remove_owner("o5");
        s.clear("q\"x", "o6");
        s.set("p", "new", "z", Some(Dv::B(true)));
        s.save_if_dirty(true);
        let t = Store::load(&dir);
        assert_eq!(t.get("p", "o3", "k1"), Some(&Dv::S("changed".into())));
        assert_eq!(t.get("p", "o3", "k0"), Some(&Dv::N(30.0)));
        assert_eq!(t.get("p", "o4", "k2"), None);
        assert_eq!(t.get("p", "o4", "k3"), Some(&Dv::N(43.0)));
        assert!(!t.has_owner("o5"));
        assert_eq!(t.get("q\"x", "o6", "a\"b"), None);
        assert_eq!(t.get("q\"x", "o7", "a\"b"), Some(&Dv::S("v7\n".into())));
        assert_eq!(t.get("p", "new", "z"), Some(&Dv::B(true)));
        // 全部を一度に組み立てた物と同じ中身
        let mut fresh = Store::load(&dir);
        let a: serde_json::Value = serde_json::from_str(&s.to_body()).unwrap();
        let b: serde_json::Value = serde_json::from_str(&fresh.to_body()).unwrap();
        assert_eq!(a, b);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
