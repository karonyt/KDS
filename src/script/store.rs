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
    /// 組み立てた JSON の全部。書くスレッドだけが触り、本体のスレッドは前の保存から変わった分だけを渡す。
    /// 12/21 までは 30 秒ごとに全部を組み立てて 50〜90 ms（Earth 14.6 MB）、そのあとも全部のキーの Arc を写していて、
    /// ダンジョンの 139 万件で 50〜110 ms 止まっていた（12/23）
    written: std::sync::Arc<std::sync::Mutex<Written>>,
    /// 前の保存から変わったキー（パック・持ち主・キー）
    stale: std::collections::HashSet<(String, String, String)>,
    /// 前の保存から、持ち主ごと消した分（パック・持ち主）。stale より先に当てる
    cleared: std::collections::HashSet<(String, String)>,
    /// 消えたエンティティ（番号, 消えた tick）。GONE_GRACE のあと take_gone で受け取って捨てる
    gone: std::collections::VecDeque<(u64, u64)>,
    now: u64,
}

/// パック → 持ち主 → キー → "キー":値
type Written = BTreeMap<String, HashMap<String, BTreeMap<String, String>>>;

/// 書くスレッドへ渡す変わった分（上から順に当てる）
enum Change {
    Owner(String, String),
    Key(String, String, String, Option<Dv>),
}

/// 消えたエンティティの値を持っておく tick（2 分）。
/// - BDS 1.26.70.3 の測定（12/23・par/dp-bds.log。kill()・/kill・applyDamage・remove()・行商人の消滅・防具立て・ボート・矢・落とし物・雷の豚・ゾンビ化）:
///   entityDie の after・その中の system.run・entityRemove の before まで値を読める（ボートと落とし物の entityDie の after は、もう消えていて読めない）。
///   entityRemove の after からは InvalidEntityError。変身した先の体に値は移らない。
///   KDS の after の出来事・system.run は体が消えたあとに動くことがあるので、BDS で読める所で読めるように置いておく
/// - 落ちたときの備え: モブの記録（1 分ごとの save_all → 30 秒ごとのチャンクの保存）より先に値だけ消すと、起こし直したときに
///   値の無い敵・ペットが戻る。記録から消えたのが確かになってから捨てる
pub const GONE_GRACE: u64 = 2400;

impl Store {
    pub fn load(world: &Path) -> Store {
        let path = world.join("script").join("dynamic_properties.json");
        let mut s = Store { path, packs: HashMap::new(), player_ids: BTreeMap::new(), bds_merged: Default::default(), next_pid: 1, dirty: false, saving: None, written: Default::default(), stale: Default::default(), cleared: Default::default(), gone: Default::default(), now: 0 };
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
        {
            let mut w = s.written.lock().unwrap();
            for (u, owners) in &s.packs {
                let p = w.entry(u.clone()).or_default();
                for (o, kv) in owners.iter().filter(|x| !x.1.is_empty()) {
                    p.insert(o.clone(), kv.iter().map(|(k, v)| (k.clone(), pair(k, v))).collect());
                }
            }
        }
        s
    }

    /// 前の保存から変わった分（書くスレッドへ渡す）
    fn take_changes(&mut self) -> Vec<Change> {
        let mut v: Vec<Change> = std::mem::take(&mut self.cleared).into_iter().map(|(p, o)| Change::Owner(p, o)).collect();
        for (p, o, k) in std::mem::take(&mut self.stale) {
            let x = self.get(&p, &o, &k).cloned();
            v.push(Change::Key(p, o, k, x));
        }
        v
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
            // 空の持ち主も外す。値を消してから保存する前だと書いた側にまだ残っているので、空でも伝える
            if p.remove(owner).is_some() {
                self.dirty = true;
                self.cleared.insert((uuid.clone(), owner.to_string()));
            }
        }
    }

    /// エンティティが本当に消えた（死んだ・remove()・自然消滅など。チャンクの手放しでは呼ばない）。少し置いてから take_gone が返す
    pub fn owner_gone(&mut self, rid: u64) {
        self.gone.push_back((rid, self.now));
    }

    /// 消えてから GONE_GRACE たった番号（all なら全部）を受け取る。捨てるのは呼ぶ側（同じ番号がまた出ていないかを見てから remove_owner）
    pub fn take_gone(&mut self, now: u64, all: bool) -> Vec<u64> {
        let mut v = vec![];
        while let Some(&(rid, t)) = self.gone.front() {
            if !all && now < t.saturating_add(GONE_GRACE) {
                break;
            }
            self.gone.pop_front();
            if self.has_owner(&rid.to_string()) {
                v.push(rid);
            }
        }
        v
    }

    /// 今の tick（owner_gone の時刻に使う）
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    /// 値が 1 つでもあるか（空になった持ち主は無いと数える）
    pub fn has_values(&self, owner: &str) -> bool {
        self.packs.values().any(|p| p.get(owner).is_some_and(|m| !m.is_empty()))
    }

    pub fn clear(&mut self, pack: &str, owner: &str) {
        if let Some(m) = self.packs.get_mut(pack).and_then(|p| p.get_mut(owner)) {
            if !m.is_empty() {
                m.clear();
                self.dirty = true;
                self.cleared.insert((pack.to_string(), owner.to_string()));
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

    /// xuid の付け替え（Java の人の前の ID → 今の XUID）。新しい方がまだ無く、古い方があるときだけ移す
    pub fn rename_player_key(&mut self, old: &str, new: &str) -> bool {
        if self.player_ids.contains_key(new) {
            return false;
        }
        let Some(id) = self.player_ids.remove(old) else { return false };
        self.player_ids.insert(new.to_string(), id);
        if self.bds_merged.remove(old) {
            self.bds_merged.insert(new.to_string());
        }
        self.dirty = true;
        true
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
        let changes = self.take_changes();
        let head = format!(
            "{{\"version\":1,\"next_pid\":{},\"player_ids\":{},\"bds_merged\":{},\"packs\":",
            self.next_pid,
            serde_json::to_string(&self.player_ids).unwrap_or_else(|_| "{}".into()),
            serde_json::to_string(&self.bds_merged).unwrap_or_else(|_| "[]".into())
        );
        let ms = t.elapsed();
        let path = self.path.clone();
        let written = self.written.clone();
        *WRITING.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        let done = Wrote;
        let h = std::thread::spawn(move || {
            let _done = done;
            // 前の保存は終わっている（上で見た）ので待たない
            let mut w = written.lock().unwrap_or_else(|e| e.into_inner());
            apply(&mut w, changes);
            let body = join_parts(head, &w);
            drop(w);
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

/// 書いている途中の保存の数。/save hold の写しは、これが 0 になるのを待ってから「写してよい」にする
static WRITING: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static WROTE: std::sync::Condvar = std::sync::Condvar::new();

/// 書き終えたら（失敗・panic でも）数を戻す
struct Wrote;
impl Drop for Wrote {
    fn drop(&mut self) {
        *WRITING.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        WROTE.notify_all();
    }
}

/// 書いている途中の保存が終わるまで待つ（保存のスレッドから。本体のスレッドでは呼ばない）
pub fn wait_written() {
    let mut n = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    while *n > 0 {
        n = WROTE.wait(n).unwrap_or_else(|e| e.into_inner());
    }
}

/// 変わった分を組み立て済みの全部に当てる（書くスレッドで）
fn apply(w: &mut Written, changes: Vec<Change>) {
    for c in changes {
        match c {
            Change::Owner(p, o) => {
                if let Some(p) = w.get_mut(&p) {
                    p.remove(&o);
                }
            }
            Change::Key(p, o, k, Some(v)) => {
                let x = pair(&k, &v);
                w.entry(p).or_default().entry(o).or_default().insert(k, x);
            }
            Change::Key(p, o, k, None) => {
                let Some(p) = w.get_mut(&p) else { continue };
                if let Some(m) = p.get_mut(&o) {
                    m.remove(&k);
                    if m.is_empty() {
                        p.remove(&o);
                    }
                }
            }
        }
    }
}

/// "キー":値
fn pair(k: &str, v: &Dv) -> String {
    let mut s = serde_json::to_string(k).unwrap_or_default();
    s.push(':');
    s.push_str(&v.to_json().to_string());
    s
}

/// 保存する JSON をつなぐ（書くスレッドで）
fn join_parts(head: String, packs: &Written) -> String {
    let owner = |m: &BTreeMap<String, String>| m.values().map(|x| x.len() + 1).sum::<usize>();
    let total: usize = head.len() + packs.iter().map(|(u, p)| u.len() + 8 + p.iter().map(|(n, m)| n.len() + 8 + owner(m)).sum::<usize>()).sum::<usize>() + 8;
    let mut b = String::with_capacity(total);
    b.push_str(&head);
    b.push('{');
    for (i, (uuid, owners)) in packs.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        b.push_str(&serde_json::to_string(uuid).unwrap_or_default());
        b.push_str(":{");
        for (j, (owner, m)) in owners.iter().enumerate() {
            if j > 0 {
                b.push(',');
            }
            b.push_str(&serde_json::to_string(owner).unwrap_or_default());
            b.push_str(":{");
            for (n, x) in m.values().enumerate() {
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
    /// 本番の写しで保存の重さを測る（ふだんは流さない）。DP_FILE=<dynamic_properties.json> … --ignored big_save --nocapture
    /// 出すのは件数と ms だけ（写しは人の id を含むので中身は出さない）
    #[test]
    #[ignore]
    fn big_save() {
        let Some(src) = std::env::var_os("DP_FILE") else { return };
        let dir = std::env::temp_dir().join(format!("karo-store-big-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("script")).unwrap();
        std::fs::copy(&src, dir.join("script/dynamic_properties.json")).unwrap();
        let t = std::time::Instant::now();
        let mut s = Store::load(&dir);
        println!("読み込み {:?}", t.elapsed());
        let pack = s.packs.iter().max_by_key(|p| p.1.len()).unwrap().0.clone();
        let owners: Vec<String> = s.packs[&pack].keys().take(50).cloned().collect();
        for round in 0..6 {
            for o in &owners {
                for k in 0..6 {
                    s.set(&pack, o, &format!("t:{k}"), Some(Dv::N((round * 10 + k) as f64)));
                }
            }
            s.remove_owner(&owners[round]);
            let t = std::time::Instant::now();
            s.save_if_dirty(false);
            let main = t.elapsed();
            let t = std::time::Instant::now();
            s.dirty = false;
            s.save_if_dirty(true);
            println!("保存 {round}: 本体のスレッド {main:?}・書くスレッド {:?}", t.elapsed());
        }
        let r = Store::load(&dir);
        let full = |s: &Store| -> BTreeMap<String, BTreeMap<String, BTreeMap<String, Dv>>> {
            s.packs.iter().map(|(u, p)| (u.clone(), p.iter().filter(|x| !x.1.is_empty()).map(|(o, m)| (o.clone(), m.clone())).collect())).collect()
        };
        let (a, b) = (full(&s), full(&r));
        assert!(a == b, "書いた中身が違う");
        assert!(s.player_ids == r.player_ids && s.bds_merged == r.bds_merged && s.next_pid == r.next_pid);
        let n: usize = b.values().flat_map(|p| p.values().map(|m| m.len())).sum();
        println!("読み直して同じ: {} 件・持ち主 {}", n, b.values().map(|p| p.len()).sum::<usize>());
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// 消えた持ち主は GONE_GRACE のあとで受け取れ、捨てると保存からも消える。捨てる前は読める・消したと言っていない物は残る
    #[test]
    fn gone_owner() {
        let dir = std::env::temp_dir().join(format!("karo-store-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::load(&dir);
        for o in ["", "10", "11", "12", "-4294967295", "block:0:1:2:3"] {
            s.set("p", o, "rank", Some(Dv::S("E".into())));
            s.set("q", o, "x", Some(Dv::N(1.0)));
        }
        s.save_if_dirty(true);
        s.set_now(100);
        s.owner_gone(10);
        s.owner_gone(99); // 値の無いモブは返らない
        assert!(s.take_gone(100 + GONE_GRACE - 1, false).is_empty());
        assert_eq!(s.get("p", "10", "rank"), Some(&Dv::S("E".into())), "倒れたあとの出来事の中で読める");
        assert_eq!(s.take_gone(100 + GONE_GRACE, false), vec![10]);
        s.remove_owner("10");
        s.save_if_dirty(true);
        let t = Store::load(&dir);
        assert_eq!(t.owners(), ["", "-4294967295", "11", "12", "block:0:1:2:3"]);
        // 止めるときは待たずに全部
        s.owner_gone(11);
        assert_eq!(s.take_gone(0, true), vec![11]);
        // 値を全部消してから持ち主ごと消しても、消してからまた入れても、書いた中身は今と同じ
        s.set("p", "12", "rank", None);
        s.remove_owner("12");
        s.clear("q", "11");
        s.set("q", "11", "y", Some(Dv::B(true)));
        s.save_if_dirty(true);
        let t = Store::load(&dir);
        assert!(!t.has_owner("12"));
        assert_eq!(t.keys("q", "11"), ["y"]);
        assert_eq!(t.get("p", "11", "rank"), Some(&Dv::S("E".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wait_written_waits_for_the_file() {
        let dir = std::env::temp_dir().join(format!("karo-store-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::load(&dir);
        for i in 0..2000 {
            s.set("p", "", &format!("k{i}"), Some(Dv::S("x".repeat(500))));
        }
        s.save_if_dirty(false);
        wait_written();
        assert_eq!(Store::load(&dir).keys("p", "").len(), 2000);
        let _ = std::fs::remove_dir_all(&dir);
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

    #[test]
    fn rename_player_key_moves_id_once() {
        let dir = std::env::temp_dir().join(format!("karo-store-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::load(&dir);
        let id = s.player_id("java-00ff");
        s.mark_bds_merged("java-00ff");
        assert!(s.rename_player_key("java-00ff", "8000000000000000001"));
        assert_eq!(s.player_id("8000000000000000001"), id);
        assert!(s.bds_merged("8000000000000000001"));
        assert!(!s.has_player("java-00ff"));
        // 新しい方がもうあれば移さない
        let _ = s.player_id("java-11aa");
        assert!(!s.rename_player_key("java-11aa", "8000000000000000001"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
