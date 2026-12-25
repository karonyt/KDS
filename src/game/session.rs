//! 1 つの接続の手順（ネットワーク設定 → ログイン → リソースパック → StartGame → チャンク → スポーン）。

use super::chunk::Column;
use super::login::{self, ClientData, Identity};
use crate::data::Blocks;
use crate::proto::batch::{self, BatchCodec, COMPRESSION_FLATE};
use crate::proto::io::{Reader, Writer};
use crate::proto::packets::{self as pk, id, play_status};
use crate::config::{Config, Permission};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

/// 対応する版（data/vanilla/<版>/version.json から。差し替えはデータのフォルダで）。
pub fn game_protocol() -> i32 {
    crate::data::vanilla().protocol
}
pub fn game_version() -> &'static str {
    &crate::data::vanilla().game_version
}

/// セッションからゲーム全体へ渡す出来事。
pub enum Event {
    /// 本と羽ペンに書く（karo.beforeEvents.bookEdit を購読しているときだけ。src/script/kevents_text.rs）
    BookEdit(Box<crate::script::kevents_text::BookReq>),
    /// 畑に落ちた（畑の位置・落ちた高さ）。踏み荒らすかは players.rs で決める（スクリプトの karo.beforeEvents.farmlandTrample で止められる）
    Trample([i32; 3], f32),
    /// カメの卵に乗っている（卵の位置・この tick に落ちて着いたか）。割れるかは players.rs（crops.rs と同じ見込み）
    Egg([i32; 3], bool),
    Joined,
    Moved,
    Chat(String),
    /// ブロックを変えたい（位置, 新しいブロック）
    SetBlock([i32; 3], u32),
    /// ブロックに触る・置く・入れ物・看板（src/game/blocks）
    Block(super::blocks::BlockEv),
    /// コマンドブロックの設定（CommandBlockUpdate、src/game/command_block.rs）
    CommandBlock(super::command_block::Update),
    /// ストラクチャーブロックの設定・書き出し（src/game/structure_block.rs）
    StructureBlock(Box<super::structure_block::Update>),
    StructureTemplate(Box<super::structure_block::TemplateRequest>),
    /// 壊す（ドロップあり）
    Break([i32; 3]),
    /// 持ち物から落とした物
    Drop(Vec<super::items::Stack>),
    /// 手に持つ物が変わった（ほかの人に見せる）
    Equipment,
    /// 手の枠を替えた（前の枠・新しい枠。select_hand）。1 tick に「殴る → 持ち替える」のように続けて届いた時に、
    /// 出来事を届いた時の手で扱うための印（players.rs の hand）
    Hand(u8, u8),
    /// 痛がる（全員に見せる）
    Hurt,
    /// 死んだ（死因・殺した人・落とす物・経験値）
    Died(super::survival::Death),
    /// ほかのプレイヤーを殴る（相手の runtime id）
    /// 殴った相手と当たった所（ClickedPosition。エンダードラゴンの部位）
    Attack(u64, Option<[f32; 3]>),
    /// 弓で撃つ（引いた力 0.1〜1）
    Shoot(f32),
    /// 行動パックの飛び道具を撃つ・投げる（モブの種類・飛び道具の強さに掛ける数。mobs/custom_ai.rs）
    BpShoot(String, f32),
    /// クロスボウで撃つ（込めた物）
    CrossbowShoot,
    /// トライデントを投げる
    ThrowTrident,
    /// 槍の突き（Java 版の人だけ。当たる相手はサーバーが見ている線の上で探す。spear.rs の stab）
    Stab,
    /// 花火を打ち上げる（ブロックの当たった所。None ならエリトラで付ける）・アイテムの tag
    Firework(Option<[f32; 3]>, Option<crate::proto::nbt::Compound>),
    /// ping を測り終えた（知らせる人・ms）
    PingResult(crate::nethernet::server::ConnId, f32),
    /// ブロックのひび（位置・出す/消す）
    Crack([i32; 3], bool),
    /// ブロック選択（中クリック）: 位置・NBT も入れるか（Ctrl。src/game/pick.rs）
    PickBlock([i32; 3], bool),
    /// エンティティを選ぶ（中クリック）: runtime id・NBT も入れるか（src/game/pick.rs）
    PickEntity(u64, bool),
    /// 投げる（雪玉・卵・パール・ポーション・瓶）
    Throw(super::mobs::thrown::Kind),
    /// 釣り竿を使う（投げる・巻く。mobs/fishing.rs）
    Fish,
    /// 額縁を叩いた（中の物を落とす）
    FramePunch([i32; 3]),
    /// エンティティに触る（モブ: ハサミで毛を刈るなど）
    /// 触る（相手, 当たった所）
    Interact(u64, Option<[f32; 3]>),
    /// 相手にカーソルを合わせた（Interact の MouseOverEntity。0 = 外れた）
    Hover(u64),
    /// 向き・位置が変わった: サーバーが視線の先のエンティティを調べて触るボタンの文字を決める（players.rs・mobs::pick_entity）
    Pick,
    /// NPC の編集画面・会話の画面（NpcRequest: NPC・要求・文字・番号・場面。mobs/npc.rs）
    NpcRequest(Box<(u64, u8, String, u8, String)>),
    /// 村人との取引が通った（村人・(取引の番号, 回数)）
    Traded(u64, Vec<(usize, u8)>),
    /// 乗り物から降りる（しゃがむ・Interact の 3）
    Dismount,
    /// 乗り物から降りて、そのあと決めた位置（目の高さ）へ移す（コーラスフルーツ）
    DismountTp([f32; 3]),
    /// 開いているモブ・乗り物の持ち物（チェスト付きボート・ロバのチェスト・馬の鞍）を変えた。閉じたら true（ride.rs）
    EntityInv(bool),
    /// 乗っている動物・乗り物の持ち物を開く（Java の持ち物キー。ride.rs の open_ridden_inventory）
    /// true = 統合版（開けなければ自分の持ち物を開く）
    MountInv(bool),
    /// クライアントが乗り物を動かした（MoveActorAbsolute: 番号・位置・向き）
    VehicleMove(u64, [f32; 3], f32),
    /// 生き返った（ほかの人に出し直す）
    Respawned,
    /// 入っている全員へ送る
    Broadcast(Vec<u8>),
    /// 本人のほかへ送る（本人へは先に queue で送った物）
    BroadcastOthers(Vec<u8>),
    /// ビーコンに払った（位置・主・副の効果。src/game/beacon.rs）
    BeaconPay([i32; 3], i32, i32),
    /// コマンド（ほかの人も触るので、全体の処理で動かす）。送り主は返事の CommandOutput に入れる
    Command(String, crate::proto::packets_cmd::CommandOrigin),
    SetTime(i32),
    /// 次元を変えた（前の次元）。前の次元の人・物を消し、新しい次元の人・物と見せ合う（players.rs）
    DimChanged(i32),
    /// 何もない所へ使う（スクリプトが itemUse を見ているときだけ。players.rs で before を通してから survival::click_air）
    UseAir,
    /// legacy の取引（LegacyRequestID, 変えたと言ってきた枠）を処理し終えた印。この取引が積んだ出来事（UseAir など）の
    /// あとに積み、players.rs が順番どおりに来たところで、枠の今の番号を覚える（inventory.rs の note_legacy）
    LegacySlots(i32, Vec<(u8, u8)>),
    /// 乗っている間に何もない所へ使った（スクリプトが itemUse を見ていないとき。釣り竿のブースト: mobs/ride.rs）
    RideBoost,
    /// エンダーアイを投げる（mobs/eye.rs）。使った手の枠（投げるのは次の tick なので、そのときには持ち替えていることがある）
    EnderEye(u8),
}

/// 使う取引（ブロックへのクリックなど）の届き方
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum UseVia {
    /// InventoryTransaction（Java の人の分も）
    Packet,
    /// PlayerAuthInput の中（PerformItemInteraction）
    Input,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    NetworkSettings,
    Login,
    Packs,
    Spawning,
    InGame,
    Closed,
}

pub struct Shared {
    /// Some なら Xbox の認証を確かめ、認証の無い人は入れない。
    pub verifier: Option<super::auth::Verifier>,
    pub blocks: Blocks,
    pub item_registry: Vec<u8>,
    pub creative_content: Vec<u8>,
    /// StartGame で送るデータ定義のブロック（バニラの 1.26 の分 + プラグイン）
    pub block_entries: Vec<(String, crate::proto::nbt::Compound)>,
    pub air: u32,
    pub flat: Vec<(i32, u32)>,
    /// KWF のワールド（地上・ネザー・エンドの見方。中身は共通）。空なら平らな地面だけ（ネザー・エンドなし）。
    /// ふつうは `world()`（今の次元。src/game/dim.rs）か `world_in(次元)` で使う。
    pub worlds: Vec<crate::world::source::KwfWorld>,
    pub fallback_block: u32,
    pub spawn: [f32; 3],
    /// ワールドの名前（level.dat の LevelName。BDS は StartGame にこれを入れる。無ければ server-name）
    pub level_name: String,
    /// level.dat の SpawnX/Y/Z（StartGame の worldspawn にそのまま入れる。BDS は SpawnY=-1 のまま [0 -1 0]）
    pub level_spawn: Option<[i32; 3]>,
    /// server.properties・permissions.json・allowlist.json
    pub config: Config,
    /// 入っている人数（ログインを通った人）
    pub online: AtomicUsize,
    /// ワールドの時刻（0〜24000 を越えて増え続ける。BDS の Time と同じ）
    pub time: std::sync::atomic::AtomicI64,
    /// アイテム・ブロックの性質・レシピ・クリエイティブ
    pub tables: super::items::Tables,
    /// プレイヤーのデータの置き場（<ワールド>/players/<xuid>.dat）
    pub players_dir: std::path::PathBuf,
    /// エンティティの番号（プレイヤーも物も同じ数え方）
    next_eid: std::sync::atomic::AtomicU64,
    /// アイテム・ブロックの一覧のハッシュ（本体を入れ替えたとき、変わったら入り直し）
    pub catalog: u64,
    /// 配るリソースパック
    pub packs: super::packs::Packs,
    /// ブロックまわり（開いている入れ物・燃えているかまど・戻るボタンの予約）
    /// 次元ごと（`bw()` が今の次元のものを返す）
    pub bws: [std::sync::Mutex<super::blocks::BlockWorld>; super::dim::SLOTS],
    /// ゲームルール・天気・スコアボードなど（world_state.rs）
    pub ws: super::world_state::WorldState,
    /// 体まわり（食べ物の表・触れると何か起きるブロック・ゲームルール・今の難しさ）
    pub body: super::survival::BodyShared,
}

impl Shared {
    pub fn new(verifier: Option<super::auth::Verifier>, config: Config) -> Self {
        let mut blocks = Blocks::load();
        let addons = super::addon::get();
        if let Some(a) = addons {
            a.add_states(&mut blocks);
        }
        let h = |n: &str| blocks.default_of(n).unwrap_or_else(|| panic!("{n} が無い")).network_hash;
        let air = h("minecraft:air");
        let flat = vec![(-64, h("minecraft:bedrock")), (-63, h("minecraft:dirt")), (-62, h("minecraft:dirt")), (-61, h("minecraft:grass_block"))];
        let items = addons.map(|a| a.take_items()).unwrap_or_else(crate::data::vanilla_items);
        let item_registry = pk::item_registry(&items);
        let mut tables = match addons {
            Some(a) => super::items::Tables::load_with(&items, &a.creative, &a.remap),
            None => super::items::Tables::load(&items),
        };
        if let Some(a) = addons {
            a.apply(&mut tables, &blocks);
        }
        super::selector::set_items(items.iter().map(|i| i.name.as_str()));
        drop(items);
        // 読み込みに使った JSON の一時的なメモリを OS へ返す（glibc は返さずに持ち続ける。244MB → 60MB）
        crate::os::malloc_trim();
        eprintln!(
            "karo-server: アイテム {}・ブロックの性質 {}・レシピ {}・クリエイティブ {}",
            tables.items.len(),
            tables.blocks.len(),
            tables.recipes.len(),
            tables.creative.len()
        );
        let (creative_content, n_creative) = match addons {
            Some(a) => (pk::packet(145, |w| {
                w.bytes(&a.creative);
            }), a.creative.len()),
            None => crate::data::creative_content(&[]),
        };
        eprintln!("karo-server: クリエイティブの一覧 {n_creative} バイト（BDS のもの）");
        let fallback_block = h("minecraft:stone");
        let mut block_entries = crate::data::vanilla_data_driven_blocks();
        if let Some(a) = addons {
            block_entries.extend(a.take_block_entries());
        }
        let ws = super::world_state::WorldState::new(config.max_players);
        let body = super::survival::BodyShared::new(&blocks, &tables, config.difficulty);
        let catalog = Self::catalog_of(&item_registry, &blocks, block_entries.len());
        eprintln!("karo-server: アイテム・ブロックの一覧のハッシュ {catalog:016x}（入口につないだ本体どうしで同じなら、ロード画面なしで移れる）");
        Self { verifier, blocks, item_registry, creative_content, block_entries, air, flat, worlds: vec![], fallback_block, spawn: [0.5, -60.0 + 1.62, 0.5], level_name: config.server_name.clone(), level_spawn: None, config, online: AtomicUsize::new(0), time: std::sync::atomic::AtomicI64::new(6000), tables, players_dir: std::path::PathBuf::from("players"), next_eid: std::sync::atomic::AtomicU64::new(1), body, bws: Default::default(), ws, catalog, packs: Default::default() }
    }

    /// KWF のワールドを使う。出現地点は level.dat の Spawn と、その列のいちばん上。
    pub fn use_world(&mut self, root: &std::path::Path) -> std::io::Result<()> {
        let w = crate::world::source::KwfWorld::open(root, &self.blocks)?;
        let (mut sx, mut sz) = (0, 0);
        let mut has_spawn = false;
        let mut spawn_y: Option<i32> = None;
        if let Ok(ld) = std::fs::read(root.join("level.dat")) {
            if ld.len() > 8 {
                if let Ok(c) = crate::proto::nbt::read_compound(&mut Reader::new(&ld[8..]), crate::proto::nbt::Enc::LittleEndian) {
                    has_spawn = c.int("SpawnX").is_some() && c.int("SpawnZ").is_some();
                    sx = c.int("SpawnX").unwrap_or(0) as i32;
                    sz = c.int("SpawnZ").unwrap_or(0) as i32;
                    // SpawnY が 32767 でなければ BDS はその高さ＋1 に足を置く（12/8 ロビー: SpawnY=-1 で足 0。BDS 1.26.66.1）
                    spawn_y = c.int("SpawnY").map(|y| y as i32).filter(|&y| y != 32767);
                    if let Some(crate::proto::nbt::Value::String(n)) = c.get("LevelName") {
                        if !n.is_empty() {
                            self.level_name = n.clone();
                        }
                    }
                    self.body.gamerules.load_level_dat(&c);
                }
            }
        }
        // 地形生成（src/worldgen）: 出現地点のチャンクが無ければ、ここで作っておく
        crate::worldgen::server::start(root, &self.blocks, self.fallback_block);
        // level.dat に出現地点が無ければ、BDS と同じく気候で選ぶ
        if !has_spawn {
            if let Some((x, z)) = crate::worldgen::server::noise_spawn() {
                (sx, sz) = (x, z);
            }
        }
        if !w.has_chunk(crate::world::bedrock::ChunkPos { x: sx >> 4, z: sz >> 4, dim: 0 }, &self.blocks, self.fallback_block) {
            if crate::worldgen::server::generate_now(&w, &self.blocks, self.fallback_block, sx >> 4, sz >> 4) {
                crate::worldgen::server::bonus_chest_once(root, &w, &self.blocks, self.fallback_block, sx, sz);
            }
        }
        // KARO_PREGEN=<半径（チャンク。64 まで）>: 出現地点のまわりを先に作る（資源ワールドの作り直しのあと）
        if let Some(r) = std::env::var("KARO_PREGEN").ok().and_then(|v| v.trim().parse::<i32>().ok()).filter(|r| *r > 0) {
            crate::worldgen::server::pregen(&w, &self.blocks, self.fallback_block, sx >> 4, sz >> 4, r.min(64));
        }
        let top = match spawn_y.filter(|_| has_spawn) {
            Some(y) => y,
            // 当たり判定のある最初のブロック（草・花は通り抜ける。BDS 1.26.70.3 と同じ高さ。前は草の上＝1 マス宙だった）
            None => super::respawn::ground_in(&w, self, sx, sz, None).map(|g| g.0 - 1).unwrap_or(64),
        };
        self.spawn = [sx as f32 + 0.5, top as f32 + 1.0 + 1.62, sz as f32 + 0.5];
        eprintln!("ワールド: {} 出現地点 {:?}", root.display(), self.spawn);
        self.players_dir = root.join("players");
        // 時刻: karo-state.json（前の本体が書いた）→ level.dat の Time の順
        let saved = self.ws.load(root, &self.body);
        // 物の番号は前の起動の続きから（保存したモブを前と同じ番号で読み戻すため。落ちて記録が古いときのために 100 万あける。
        // 記録の無い前のワールドは、前の起動の番号（1 から数えていた）より上の 2^24 から）
        {
            let start = (super::world_state::EID_LOADED.load(Ordering::Relaxed) + 1_000_000).max(1 << 24);
            self.next_eid.fetch_max(start, Ordering::Relaxed);
            super::world_state::EID_HIGH.fetch_max(start, Ordering::Relaxed);
        }
        // level.dat の SpawnX/Y/Z をそのまま世界の出現地点に（BDS は SpawnY=-1 のまま [0 -1 0] を送る）
        if let (true, Some(y)) = (has_spawn, spawn_y) {
            self.level_spawn = Some([sx, y, sz]);
        }
        let level_time = std::fs::read(root.join("level.dat")).ok().filter(|b| b.len() > 8).and_then(|b| {
            let c = crate::proto::nbt::read_compound(&mut Reader::new(&b[8..]), crate::proto::nbt::Enc::LittleEndian).ok()?;
            match c.get("Time") {
                Some(crate::proto::nbt::Value::Long(t)) => Some(*t),
                _ => None,
            }
        });
        if let Some(t) = saved.or(level_time) {
            self.time.store(t, Ordering::Relaxed);
            eprintln!("時刻: {t}");
        }
        // 独自の次元の見方も先に作っておく（登録は後の startup。番号は slot から計算で決まる、src/game/dim.rs）
        self.worlds = (0..super::dim::SLOTS).map(|s| w.in_dim(super::dim::of_slot(s))).collect();
        Ok(())
    }

    /// 今の次元（src/game/dim.rs）のワールド。
    pub fn world(&self) -> Option<&crate::world::source::KwfWorld> {
        self.worlds.get(super::dim::idx(super::dim::current()))
    }

    /// その次元のワールド。
    pub fn world_in(&self, dim: i32) -> Option<&crate::world::source::KwfWorld> {
        self.worlds.get(super::dim::idx(dim))
    }

    /// 今の次元のブロックまわり（開いている入れ物など）。
    pub fn bw(&self) -> &std::sync::Mutex<super::blocks::BlockWorld> {
        &self.bws[super::dim::idx(super::dim::current())]
    }

    /// アイテム・ブロックの一覧（StartGame と ItemRegistry で送るもの）のハッシュ
    fn catalog_of(item_registry: &[u8], blocks: &Blocks, entries: usize) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in item_registry.iter().copied().chain((blocks.states.len() as u64).to_le_bytes()).chain((entries as u64).to_le_bytes()) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// 引き継いだ番号より大きい番号から数え直す（ぶつからないように）。
    pub fn bump_entity_id(&self, used: u64) {
        self.next_eid.fetch_max(used + 1, Ordering::Relaxed);
        super::world_state::EID_HIGH.fetch_max(used + 1, Ordering::Relaxed);
    }

    pub fn next_entity_id(&self) -> u64 {
        let v = self.next_eid.fetch_add(1, Ordering::Relaxed);
        super::world_state::EID_HIGH.fetch_max(v + 1, Ordering::Relaxed);
        v
    }

    pub fn flat_column(&self) -> Column {
        let mut c = Column::new(self.air);
        for &(y, rid) in &self.flat {
            for x in 0..16 {
                for z in 0..16 {
                    c.set(x, y, z, rid);
                }
            }
        }
        c
    }
}

/// pending_slots の左手
pub const PENDING_OFFHAND: usize = 1000;
/// pending_slots の防具（+0〜3）
pub const PENDING_ARMOR: usize = 1001;

/// 開いた扱いの画面が残っていても、これだけたってから触ってきたら開き直す（tick）
const SCREEN_STALE: u64 = 40;
/// こちらから閉じたあと、返事を待つ長さ（tick。返事が来ないクライアントのため）
const CLOSE_WAIT: u64 = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScreenGate {
    /// 開いてよい
    Free,
    /// 何もしない（別の画面を開いている・閉じる返事を待っている）
    Wait,
    /// 開いた扱いだけが残っている: 片付けてから開く
    Stale,
}

fn screen_gate(open: bool, tick: u64, at: u64, closing: u64) -> ScreenGate {
    if closing > tick {
        ScreenGate::Wait
    } else if !open {
        ScreenGate::Free
    } else if tick.saturating_sub(at) < SCREEN_STALE {
        ScreenGate::Wait
    } else {
        ScreenGate::Stale
    }
}

#[cfg(test)]
mod screen_gate_tests {
    use super::*;

    #[test]
    fn one_screen_at_a_time() {
        assert_eq!(screen_gate(false, 100, 0, 0), ScreenGate::Free);
        // 開いた直後にもう一度・別の物に触っても、何もしない
        assert_eq!(screen_gate(true, 100, 100, 0), ScreenGate::Wait);
        assert_eq!(screen_gate(true, 139, 100, 0), ScreenGate::Wait);
        assert_eq!(screen_gate(true, 140, 100, 0), ScreenGate::Stale);
        // こちらから閉じた: 返事か期限まで待つ
        assert_eq!(screen_gate(false, 100, 0, 101), ScreenGate::Wait);
        assert_eq!(screen_gate(false, 101, 0, 101), ScreenGate::Free);
    }
}

pub struct Session {
    pub state: State,
    pub codec: BatchCodec,
    /// 送るパケットを長さ付きで並べた 1 本（batch::append。まとめるときはそのまま圧縮する）
    pub out: Vec<u8>,
    pub identity: Identity,
    pub client: ClientData,
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub chunk_radius: i32,
    sent_chunks: HashSet<(i32, i32)>,
    /// sent_chunks の写し（ビットの表）。ほかの人の動きを配るたびに全員分引くので、ハッシュより軽く
    sent_bits: ChunkBits,
    /// client-side-chunk-generation-enabled=true のとき、送ったのにまだ SavedChunks で知らせていないチャンク
    csg_saved: Vec<(i32, i32)>,
    pub center: (i32, i32),
    /// 読み出しのスレッドへ頼むチャンク
    pub chunk_requests: Vec<(i32, i32)>,
    /// 送ったと記録した（sent_chunks に入れた）が、まだ届けていないチャンクと、頼んだ tick。
    /// 12/14 Earth: 届かなかったチャンクが sent_chunks に残り、範囲の外へ出るまで送り直されず、入り直すまで表示されなかった。
    /// 届けたら消す（chunk_delivered）。長く残ったもの・取りやめたものは頼み直す（retry_lost_chunks・chunk_lost）
    chunk_pending: HashMap<(i32, i32), u64>,
    /// クライアントの SubChunkRequest（次元・中心・ずれ）。読み出しのスレッドで返す（subchunk.rs）
    pub sub_requests: Vec<(i32, [i32; 3], Vec<[i8; 3]>)>,
    /// クライアントのキャッシュ（blob）が有効（ClientCacheStatus。blobcache.rs）と、届いた ClientCacheBlobStatus（miss・hit）
    pub blob_cache: bool,
    pub blob_status: Vec<(Vec<u64>, Vec<u64>)>,
    unhandled: HashSet<u32>,
    pub close_reason: Option<String>,
    /// NetherNet の offer にあった本人の鍵（あれば Login の cpk と同じでなければならない）。
    pub transport_key: Option<String>,
    pub events: Vec<Event>,
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub skin: crate::proto::packets::Skin,
    /// Java の「スキンのパーツ」（ClientInformation の displayed skin parts。1 マント・2 上着・4 左袖・8 右袖・0x10 左ズボン・0x20 右ズボン・0x40 帽子）。
    /// Java の画面に人を出すとき、player_mode_customisation に入れる（0 だと外側の層が出ず下着のように見える）。統合版の人は 0x7f（全部）のまま
    pub skin_parts: u8,
    /// この人の PlayerList（追加）のパケット（スキンを含み大きい。入った人へ全員分を送るので、作るのは 1 回）。スキンを変えたら作り直す
    pub list_pk: std::sync::OnceLock<Vec<u8>>,
    pub uuid: [u8; 16],
    /// 0 サバイバル・1 クリエイティブ・2 アドベンチャー・6 スペクテイター
    pub game_mode: i32,
    pub permission: Permission,
    /// アドオンが外した能力の印（pk::ability の BUILD・MINE・扉・入れ物・攻撃。karo.abilities.set）。
    /// send_abilities がゲームモード・権限の値から外す（ゲームモードを変えても残る。入り直すと 0）
    pub ability_deny: u32,
    /// この人だけの候補（karo.commands.setEnum。列挙の名前 → 値）。入り直すと空
    pub cmd_enums: std::collections::BTreeMap<String, Vec<String>>,
    /// この人の一覧に出さない独自コマンド（karo.commands.setHidden。見た目だけ）。入り直すと空
    pub cmd_hidden: std::collections::BTreeSet<String>,
    /// online を数えたか（抜けたときに引く）
    pub counted: bool,
    /// 入るまで（ログイン・パック・読み込み）の守り（src/game/net_guard.rs）
    pub pre: super::net_guard::PreGame,
    pub(crate) inv_opened: bool,
    spawn_sent: bool,
    /// 入る流れの時刻（login・パックが済んだ・StartGame・チャンク半径・スポーン）。入ったときに 1 行で出す（12/13 ロード画面の長さを測る）
    join_times: [Option<std::time::Instant>; 5],
    /// 解放したレシピ（recipe_unlock.rs。保存は recipe_unlocking.unlocked_recipes）
    pub recipes_done: std::collections::HashSet<String>,
    /// 解放を確かめ済みのアイテム（番号）
    pub recipe_items_seen: std::collections::HashSet<i16>,
    pub inv: super::inventory::PlayerInventory,
    pub health: f32,
    pub dead: bool,
    /// 落ちた高さ（地面に着いたら 3 を超えた分がダメージ）
    pub(crate) fall_distance: f32,
    /// メイスで殴ったときの落ちた高さと時刻（tick）。殴るのは後の tick にまとめて処理するので、同じ送りの中で着地すると
    /// 落ちた高さが 0 に戻って落下攻撃にならず、落下の傷も受けていた。受け取った時点の高さを覚えておく
    pub smash_fall: (f32, u64),
    last_y: f32,
    /// 前の入力の x・z（update_fall。落ちた高さを数えるのに使う）
    last_xz: [f32; 2],
    /// 送り直す持ち物の場所
    /// tick の境目に送り直す持ち物の場所（0〜35 は持ち物・PENDING_OFFHAND は左手・PENDING_ARMOR+n は防具）
    pub pending_slots: Vec<usize>,
    /// 保存してあった位置で入る
    pub loaded: bool,
    /// BDS のプレイヤーの UniqueID（BDS から取り込んだ人。飼っている動物の OwnerNew はこの数。tame.rs の owner_key）
    pub bds_uid: Option<i64>,
    /// BDS のプレイヤーの記録の動的プロパティ（パック → キー → 値）。スクリプトで初めて見た人なら store へ取り込む（12/13 Earth で消えた）
    pub bds_dynprops: Option<crate::proto::nbt::Compound>,
    /// players/ の .dat があるのに読めなかった。空から始めると次の保存で上書きして中身が消える（12/13 Earth #1537）ので、
    /// 入れずに切り、このセッションでは書かない
    pub data_unreadable: bool,
    /// 最後に送った触るボタンの文字（Interact の MouseOverEntity。同じなら送り直さない）
    pub interact_text: Option<String>,
    /// 入力の InteractionModel（0 タッチ・1 照準・2 クラシック）と InteractPitch・InteractYaw（PlayerAuthInput）
    pub interact_rot: (i32, f32, f32),
    /// サーバーが視線で選んだ相手（0 = 無し）と、最後に調べた向き・位置・tick（mobs::pick_entity）
    pub pick_target: u64,
    pub pick_last: ([f32; 3], f32, f32, u64),
    /// クライアントが Interact 4 で名指しした相手（0 = 無し。名指しがあればサーバーの視線より優先）
    pub hover_client: u64,
    /// ブロックに乗っている（ScriptAPI startPassengerOfBlock。src/game/block_seat.rs）
    pub block_seat: Option<super::block_seat::Seat>,
    /// 降りた（テレポートなど、ここでは配れない所で降ろした）。次の tick で SetPassengerOfBlock を配る
    pub block_seat_left: bool,
    /// ブロックの座席から降りる合図（LeaveVehicle）を受けた。この tick まではしゃがみ扱い
    pub seat_sneak_until: u64,
    pub tick: u64,
    /// クライアントの tick（PlayerAuthInput）。MobEffect・SetActorData はこれで送る（先の tick だとクライアントはその時まで当てない）
    pub client_tick: u64,
    /// ピストンに押した（軸・向き・押した先の座標・tick）。クライアントが押されずに来たら、その軸だけ押した先へ直す
    pub shoved: Option<(usize, f32, f32, u64)>,
    /// 押した先への直しを最後に送った tick
    pub shove_fix: u64,
    /// ピストンの通知と直しに載せる、横の位置の見積もり
    pub push_line: super::anticheat::pushline::PushLine,
    /// ping を測っている（送った値・時刻・知らせる人）と、最後に測った ms
    pub ping_wait: Vec<(i64, std::time::Instant, crate::nethernet::server::ConnId)>,
    pub ping_ms: Option<f32>,
    /// 開いている入れ物・作業台
    pub container: Option<super::blocks::OpenRef>,
    /// いまの画面を開いた tick（screen_gate）
    screen_at: u64,
    /// こちらから画面を閉じた: クライアントの返事（ContainerClose）を待つ期限の tick。0 = 待っていない
    pub(crate) closing: u64,
    /// こちらから閉じて、まだ「閉じた」が来ていない画面の番号（本体が入れ替わるときは次の本体へ引き継ぐ）
    pub closed: Vec<u8>,
    /// 本体が入れ替わる直前: 「閉じた」だけを読み、ほかは読まない（次の本体が扱う）
    pub leaving: bool,
    /// 次のまとめは、本体が入れ替わっている間に届いたもの（true = 中の「閉じた」には前の本体がもう返事をした）
    pub next_gap: Option<bool>,
    /// いま読んでいるまとめは、入れ替わっている間に届いたものか
    gap: bool,
    /// 前の本体が届けておいたチャンク（中心・半径）
    had: Option<((i32, i32), i32)>,
    /// 同じ人の新しい接続へデータを渡し終えた（保存はもう新しい接続がする）
    pub handed_over: bool,
    /// 引き継いだ直後に、ContainerClose についてクライアントが警告してきた数
    close_warns: u32,
    /// 同じクリックを 2 度扱わない（tick, 位置, 面, 客の予測, 当てた所, 届き方）
    last_use: ((u64, [i32; 3], u8, bool, [u32; 3]), (UseVia, [u32; 3])),
    /// 経験値・タグ・出現地点・霧（world_state.rs）
    pub extra: super::world_state::PlayerExtra,
    /// 空腹・効果・経験値・燃える・空気など（survival.rs）
    pub body: super::survival::Body,
    /// Login の connection_request（本体を入れ替えるとき、入口に預けて新しい本体が読み直す）
    pub login_raw: Vec<u8>,
    /// 前の本体から引き継いだ（入ったメッセージを出さない）
    pub resumed: bool,
    /// InventoryMismatch への送り直しを次にしてよい tick（続けて来ても 1 秒に 1 回まで）
    pub mismatch_sync_at: u64,
    /// 入れ替えで引き継いだ人の、スクリプトへの「入った」をまだ渡していない（起動直後はアドオンのデータの読み込み中。players.rs）
    pub late_join: bool,
    /// 別の本体（別のワールド）から移ってきた（入口のロードなし移動: moving.rs）
    pub moved_in: bool,
    /// 入った・移ってきたときから傷を受けない期限（アドオンがハンター HP を付け直すまで。survival.rs の hurt。12/19 #1587）
    pub join_guard_until: Option<std::time::Instant>,
    /// 「入った」をほかの人へ配った（Joined を処理した）
    pub announced: bool,
    /// /inputpermission で止めた入力（UpdateClientInputLocks のビット）
    pub input_locks: u32,
    /// /camera set で付けたカメラ（PRESETS の番号。None は付けていない）と /controlscheme の操作方法（cmd_more.rs）
    pub camera_preset: Option<u32>,
    pub control_scheme: u8,
    /// /camera を一度でも受けた（受けていない人には BDS の /controlscheme が clear も含めて通らない）
    pub camera_seen: bool,
    /// 今いる次元（0 地上・1 ネザー・2 エンド。src/game/dim.rs）
    pub dim: i32,
    /// 次元を変えている途中（この tick まで）。クライアントが DimensionChangeDone を送るまで、来た位置を使わない
    pub dim_changing: Option<u64>,
    /// ChangeDimension の読み込み画面の番号
    loading_id: u32,
    /// 入った直後の読み込み画面がまだ開いている（この tick まで。None = 閉じた）。BDS 1.26.66 と同じく、
    /// ServerBoundLoadingScreen の「終わり」が来るまで体は傷を受けず、殴っても効かない（12/8 gt-join で確かめた）。
    /// 送ってこないクライアントで閉じ込めないよう、30 秒で閉じたことにする（ここは BDS と違う）
    pub join_loading: Option<u64>,
    /// 読み込み画面の「終わり」を一度でも受け取った
    loading_closed: bool,
    /// ネザーゲートの中にいる tick 数（src/game/dimension.rs）
    pub portal_ticks: u32,
    /// ゲートで着いたばかり（一度ゲートから出るまで、また飛ばない）
    pub portal_wait_exit: bool,
    /// 開いているエンチャントテーブルのまわりの本棚の数
    /// 遠くの人へ最後に配った位置（1 秒に 1 回だけ配る）
    pub far_sent: [f32; 3],
    /// 今この人の見える範囲（持っているチャンク）にいるプレイヤー（runtime id）。None はまだ数えていない（入った直後）。
    /// 範囲の外から入ってきた人は出し直す（統合版は読み込んでいない所の人を消すので、遠くから戻った・tp した人が見えなかった。12/7 実機）
    pub near_players: Option<Vec<u64>>,
    pub bookshelves: i32,
    /// エンチャントテーブルで見せている候補（番号・必要レベル・エンチャント）
    pub enchant_offer: Vec<(u32, i32, Vec<(i32, i32)>)>,
    /// 動く入力（PlayerAuthInput の MoveVector。乗り物を動かす）・入力の印
    pub move_vec: [f32; 2],
    pub input_flags: u128,
    /// 最後に playerSwingStart を出した時刻と経路（true = Animate・false = PlayerAuthInput の MissedSwing）。同じ空振りで両方来ても 1 回だけ出す
    pub last_swing: Option<(std::time::Instant, bool)>,
    /// 最後の入力方式（PlayerAuthInput の InputMode: 1 キーボード 2 タッチ 3 ゲームパッド 4 VR。Java は 1）
    pub input_mode: u32,
    /// クライアントが送ってきた位置（サーバーが乗り物に合わせて position を変えても、こちらは変えない）
    pub client_pos: [f32; 3],
    /// 最後の入力が「乗り物をクライアントが予測している」（ClientPredictedVehicle）だった: client_pos は乗り物の位置（mobs/ride.rs）
    pub vehicle_predicted: bool,
    /// 開いている村人との取引（mobs/trade.rs）
    pub trading: Option<super::mobs::trade::OpenTrade>,
    /// 開いているモブ・乗り物の持ち物（runtime id・窓。mobs/ride.rs）
    pub entity_inv: Option<(u64, u8)>,
    /// 開いているモブの持ち物の、前に画面へ合わせたときの中身（ride.rs sync_viewers。変わった枠だけ画面へ写す）
    pub entity_seen: Vec<Option<super::items::Stack>>,
    /// チート対策の状態（src/game/anticheat）
    pub ac: super::anticheat::AcState,
}

impl Session {
    /// 触る相手を選ぶ向き（縦, 横。度）。タッチ（InteractionModel 0）で画面を触った向き（InteractPitch・InteractYaw）が
    /// 入っていればそれ、ほか（照準・クラシック・タッチで 0, 0）は頭の向き
    pub fn pick_angles(&self) -> (f32, f32) {
        if self.interact_rot.0 == 0 && (self.interact_rot.1 != 0.0 || self.interact_rot.2 != 0.0) {
            (self.interact_rot.1, self.interact_rot.2)
        } else {
            (self.pitch, self.yaw)
        }
    }
    /// 空振り 1 回につき playerSwingStart を 1 回だけ: もう一方の経路が 100ms 以内に出していれば false（同じ経路の連打は毎回 true）
    pub fn swing_once(&mut self, via_animate: bool) -> bool {
        let now = std::time::Instant::now();
        if let Some((t, v)) = self.last_swing {
            if v != via_animate && now.duration_since(t) < std::time::Duration::from_millis(100) {
                self.last_swing = None;
                return false;
            }
        }
        self.last_swing = Some((now, via_animate));
        true
    }

    pub fn new(runtime_id: u64, spawn: [f32; 3]) -> Self {
        Self {
            state: State::NetworkSettings,
            codec: BatchCodec::new(),
            out: vec![],
            identity: Identity::default(),
            client: ClientData::default(),
            runtime_id,
            position: spawn,
            chunk_radius: 8,
            sent_chunks: HashSet::new(),
            sent_bits: ChunkBits::default(),
            csg_saved: vec![],
            center: (i32::MIN, i32::MIN),
            chunk_requests: vec![],
            chunk_pending: HashMap::new(),
            sub_requests: vec![],
            blob_cache: false,
            blob_status: vec![],
            unhandled: HashSet::new(),
            close_reason: None,
            transport_key: None,
            events: vec![],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            skin: crate::proto::packets::Skin::blank(),
            skin_parts: 0x7f,
            list_pk: std::sync::OnceLock::new(),
            uuid: [0; 16],
            game_mode: 0,
            permission: Permission::Member,
            ability_deny: 0,
            cmd_enums: Default::default(),
            cmd_hidden: Default::default(),
            counted: false,
            pre: Default::default(),
            inv_opened: false,
            recipes_done: Default::default(),
            recipe_items_seen: Default::default(),
            spawn_sent: false,
            join_times: [None; 5],
            inv: Default::default(),
            health: 20.0,
            dead: false,
            fall_distance: 0.0,
            smash_fall: (0.0, 0),
            last_y: f32::NAN,
            last_xz: [f32::NAN; 2],
            pending_slots: vec![],
            loaded: false,
            bds_uid: None,
            bds_dynprops: None,
            data_unreadable: false,
            interact_text: None,
            interact_rot: (1, 0.0, 0.0),
            pick_target: 0,
            pick_last: ([f32::NAN; 3], 0.0, 0.0, 0),
            hover_client: 0,
            block_seat: None,
            block_seat_left: false,
            seat_sneak_until: 0,
            tick: 0,
            client_tick: 0,
            shoved: None,
            shove_fix: 0,
            push_line: Default::default(),
            ping_wait: vec![],
            ping_ms: None,
            container: None,
            far_sent: [f32::NAN; 3],
            near_players: None,
            bookshelves: 0,
            enchant_offer: vec![],
            last_use: ((u64::MAX, [0; 3], 0, false, [0; 3]), (UseVia::Packet, [0; 3])),
            screen_at: 0,
            closing: 0,
            closed: vec![],
            leaving: false,
            next_gap: None,
            gap: false,
            had: None,
            handed_over: false,
            close_warns: 0,
            extra: Default::default(),
            body: Default::default(),
            login_raw: vec![],
            resumed: false,
            mismatch_sync_at: 0,
            late_join: false,
            moved_in: false,
            join_guard_until: None,
            announced: false,
            input_locks: 0,
            camera_preset: None,
            control_scheme: 0,
            camera_seen: false,
            dim: 0,
            dim_changing: None,
            loading_id: 0,
            join_loading: None,
            loading_closed: false,
            portal_ticks: 0,
            portal_wait_exit: false,
            move_vec: [0.0; 2],
            input_flags: 0,
            last_swing: None,
            input_mode: 0,
            client_pos: spawn,
            vehicle_predicted: false,
            trading: None,
            entity_inv: None,
            entity_seen: vec![],
            ac: Default::default(),
        }
    }

    pub fn queue(&mut self, p: Vec<u8>) {
        super::moving::sent_rid(self.runtime_id, &p);
        crate::proto::batch::append(&mut self.out, &p);
    }

    /// 溜めたパケットを 1 つのまとめにする。
    pub fn take_batch(&mut self) -> Option<Vec<u8>> {
        if self.out.is_empty() {
            return None;
        }
        // プラグインが送る粒の名前を書き換える（src/plugins。動いていなければすぐ戻る）
        if crate::plugins::active() {
            if let Some(b) = crate::plugins::rewrite_out(self, &self.out) {
                self.out = b;
            }
        }
        // 見る人ごとの見え方（karo.view。上書きが無ければすぐ戻る）
        if self.state == State::InGame {
            super::view::filter(self);
        }
        if self.state == State::InGame {
            super::stall::sent_batch(self.runtime_id, &self.out);
        }
        let b = self.codec.encode_body(&self.out);
        self.out.clear();
        Some(b)
    }

    /// サーバーから出す（メッセージを送ってから閉じる）。
    /// 切断のパケットは呼んだ側が、ほかのパケットのあとに送る。
    pub fn kick(&mut self, msg: &str) -> Vec<u8> {
        self.close_reason = Some(msg.to_string());
        self.state = State::Closed;
        pk::disconnect(0, msg)
    }

    /// 切る（msg は翻訳キー（disconnectionScreen.*）か、そのまま出す文）
    fn fail(&mut self, msg: &str) {
        if self.state != State::InGame {
            eprintln!("入る前に切った: {}（{:?}）: {msg}", self.identity.display_name, self.state);
        }
        self.queue(pk::disconnect(0, msg));
        self.close_reason = Some(msg.to_string());
        self.state = State::Closed;
    }

    /// 受け取ったまとめを処理する。送るべきまとめ（順番どおり）を返す。
    pub fn handle_batch(&mut self, shared: &Shared, data: &[u8]) -> Vec<Vec<u8>> {
        let mut sends = vec![];
        let gap = self.next_gap.take();
        let skip_close = gap == Some(true);
        self.gap = gap.is_some();
        // 閉じたあとに届いたものは読まない（切るまでの 0.5 秒に送り続ける相手でログ・CPU を使わない）
        if self.state == State::Closed {
            return sends;
        }
        // 入るまでは、まとめの大きさ・数を小さく抑える（ログイン前の圧縮爆弾・洪水）
        if self.state != State::InGame {
            if let Some(why) = self.pre.on_batch(self.state == State::Login || self.state == State::NetworkSettings, data.len()) {
                eprintln!("入る前に切った: {why}");
                self.close_reason = Some(why.to_string());
                self.state = State::Closed;
                return sends;
            }
        }
        let limit = if self.state == State::InGame { batch::MAX_DECOMPRESSED } else { super::net_guard::PRE_MAX_DECOMPRESSED };
        let packets = match self.codec.decode_limit(data, limit) {
            Ok(p) => p,
            Err(e) => {
                if self.state == State::InGame {
                    super::anticheat::flag(self, "パケットの上限", format_args!("まとめを読めない: {e}"));
                } else {
                    eprintln!("入る前に切った: まとめを読めない（{:?}）: {e}", self.state);
                }
                self.close_reason = Some(e.to_string());
                self.state = State::Closed;
                return sends;
            }
        };
        // パケットの数と大きさの上限（src/game/anticheat/packets.rs）
        if self.state == State::InGame {
            let bytes: usize = packets.iter().map(|p| p.len()).sum();
            if let Some(why) = super::anticheat::packets::on_batch(self, packets.len(), bytes) {
                let k = self.kick(why);
                self.queue(k);
                if let Some(b) = self.take_batch() {
                    sends.push(b);
                }
                return sends;
            }
        }
        for p in packets {
            let mut r = Reader::new(&p);
            let Ok(pid) = batch::read_header(&mut r) else { continue };
            if self.leaving && pid != pk::id5::CONTAINER_CLOSE || skip_close && pid == pk::id5::CONTAINER_CLOSE {
                continue;
            }
            if self.state == State::InGame && !super::anticheat::packets::allow(self, pid) {
                continue;
            }
            // server-net の packetReceive が cancel したら捨てる
            if self.state == State::InGame && crate::script::events::packet_received(self, pid, p.len()) {
                continue;
            }
            if let Err(e) = self.handle_packet(shared, pid, &mut r, &mut sends) {
                eprintln!("session: パケット {pid} を読めない: {e}");
                // ログインまでに読めないものを送ってくる相手は切る（ログを埋めさせない）
                if matches!(self.state, State::NetworkSettings | State::Login) {
                    self.close_reason = Some(format!("入る前に読めないパケット {pid}"));
                    self.state = State::Closed;
                }
            }
            if self.state == State::Closed {
                break;
            }
        }
        // 入ってからの返事は溜めておき、tick の境目に全員分まとめて圧縮して送る（main.rs の Encoder。圧縮は別スレッド）。
        // 入るまで（ログイン・読み込み）はすぐ送る
        // ただし StartGame のあとのまとめ（約 13MB）は、本線で縮めると全員の tick が約 70ms 止まるので、
        // ここでは縮めず tick の境目に Encoder（別スレッド）で縮めて送る（12/13 faster-join）
        if self.state != State::InGame && !(self.state == State::Spawning && self.out.len() > BIG_JOIN_BATCH) {
            if let Some(b) = self.take_batch() {
                sends.push(b);
            }
        }
        sends
    }

    fn handle_packet(&mut self, shared: &Shared, pid: u32, r: &mut Reader, sends: &mut Vec<Vec<u8>>) -> crate::proto::io::Result<()> {
        match (self.state, pid) {
            (State::NetworkSettings, id::REQUEST_NETWORK_SETTINGS) => {
                let proto = pk::read_request_network_settings(r)?;
                if !crate::proto::v2670::accepts(proto) {
                    let st = if proto > game_protocol() { play_status::LOGIN_FAILED_SERVER } else { play_status::LOGIN_FAILED_CLIENT };
                    self.queue(pk::play_status(st));
                    eprintln!("入る前に切った: protocol {proto} には対応していない");
                    self.close_reason = Some(format!("protocol {proto} には対応していない"));
                    self.state = State::Closed;
                    return Ok(());
                }
                self.codec.proto = proto;
                if crate::proto::v2670::is_new(proto) {
                    eprintln!("接続: protocol {proto}（26.70 の形で話す）");
                }
                self.queue(pk::network_settings(256, COMPRESSION_FLATE));
                // NetworkSettings は圧縮なしで送り、そのあと圧縮を有効にする。
                if let Some(b) = self.take_batch() {
                    sends.push(b);
                }
                self.codec.compression_enabled = true;
                self.state = State::Login;
            }
            (State::Login, id::LOGIN) => {
                let l = pk::read_login(r)?;
                self.login_raw = l.connection_request.clone();
                match login::parse(&l.connection_request, shared.verifier.as_ref()) {
                    Ok((ident, _)) if shared.verifier.is_some() && !ident.authenticated => {
                        self.fail("disconnectionScreen.notAuthenticated");
                    }
                    Ok((ident, _)) if self.transport_key.as_ref().is_some_and(|k| *k != ident.public_key) => {
                        self.fail("disconnectionScreen.notAuthenticated");
                    }
                    Ok((ident, _)) if shared.config.allow_list && shared.config.allowed(&ident.display_name, &ident.xuid).is_none() => {
                        eprintln!("login: {} は allowlist に無いので断った", ident.display_name);
                        self.fail("disconnectionScreen.notAllowed");
                    }
                    Ok((ident, _))
                        if shared.online.load(Ordering::SeqCst) >= shared.ws.max_players.load(Ordering::Relaxed)
                            && !shared.config.allowed(&ident.display_name, &ident.xuid).is_some_and(|e| e.ignores_player_limit) =>
                    {
                        self.queue(pk::play_status(play_status::SERVER_FULL));
                        self.close_reason = Some("満員".into());
                        self.state = State::Closed;
                    }
                    Ok((ident, client)) => {
                        eprintln!("login: {} xuid={} os={} ver={}", ident.display_name, ident.xuid, client.device_os, client.game_version);
                        self.join_times[0] = Some(std::time::Instant::now());
                        shared.online.fetch_add(1, Ordering::SeqCst);
                        self.counted = true;
                        if shared.config.allow_list {
                            shared.config.allowlist_fill_xuid(&ident.display_name, &ident.xuid);
                        }
                        self.permission = shared.config.permission_of(&ident.xuid);
                        self.game_mode = shared.config.gamemode;
                        self.identity = ident.clone();
                        // load_data が SelfSignedId（BDS のオフラインの人の鍵）を見るので先に
                        self.client = client.clone();
                        self.load_data(shared);
                        self.skin = login::skin_from_client_data(&client.raw);
                        self.list_pk = std::sync::OnceLock::new();
                        self.uuid = login::parse_uuid(&ident.uuid);
                        if self.uuid == [0; 16] {
                            getrandom::fill(&mut self.uuid).ok();
                        }
                        self.identity = ident;
                        self.client = client;
                        if self.data_unreadable {
                            let m = lang_text(&self.client.language_code, "プレイヤーのデータを読めませんでした。データを守るため入れません。運営に連絡してください", "Your player data could not be read. To protect it you cannot join. Please contact the staff");
                            self.fail(m);
                            return Ok(());
                        }
                        self.queue(pk::play_status(play_status::LOGIN_SUCCESS));
                        let infos: Vec<pk::PackInfo> = shared.packs.list.iter().map(|p| pk::PackInfo { uuid: p.uuid, version: p.version.clone(), size: p.size, url: p.url.clone() }).collect();
                        self.queue(pk::resource_packs_info(shared.packs.required, &infos));
                        self.state = State::Packs;
                    }
                    Err(e) => {
                        eprintln!("login: 断った: {e}");
                        self.fail("disconnectionScreen.notAuthenticated");
                    }
                }
            }
            (State::Packs, 84) => {
                let (pid, i) = pk::read_resource_pack_chunk_request(r)?;
                // 同じ部分を何度も求めて送らせる（読み出しと送る量を何倍にもする）のを止める
                if !self.pre.allow_pack_chunk(&pid, i, shared.packs.total_chunks()) {
                    self.fail("disconnectionScreen.badPacket");
                    return Ok(());
                }
                match shared.packs.chunk(&pid, i) {
                    Some((off, data)) => {
                        // パックは zip（もう縮んでいる）なので、まとめを圧縮しないで送る（0xff）。
                        // 128KB ずつの deflate を本線（tick と同じスレッド）でしていたので、何人も一度に取ると全員が重くなった
                        if let Some(b) = self.take_batch() {
                            sends.push(b);
                        }
                        let p = pk::resource_pack_chunk_data(&pid, i, off, &data);
                        let mut body = Vec::with_capacity(p.len() + 8);
                        body.push(0xff);
                        batch::append(&mut body, &p);
                        sends.push(body);
                    }
                    None => eprintln!("リソースパック: {} が無い部分を求めた（{pid} の {i}）", self.identity.display_name),
                }
            }
            (State::Packs, id::RESOURCE_PACK_CLIENT_RESPONSE) => match pk::read_resource_pack_client_response_full(r)? {
                (0, _) => {
                    let m = lang_text(&self.client.language_code, "リソースパックを受け取らないと入れません", "You need to accept the resource packs to join");
                    self.fail(m)
                }
                (1, want) => {
                    for w in &want {
                        match shared.packs.find(w) {
                            Some(p) => self.queue(pk::resource_pack_data_info(&format!("{}_{}", p.uuid_str, p.version), super::packs::CHUNK, p.size, &p.sha256)),
                            None => eprintln!("リソースパック: 知らないパックを求められた {w}"),
                        }
                    }
                    if !want.is_empty() {
                        eprintln!("リソースパック: {} が {} 個を取りに来た", self.identity.display_name, want.len());
                    }
                }
                (2, _) => {
                    let stack: Vec<(String, String)> = shared.packs.list.iter().map(|p| (p.uuid_str.clone(), p.version.clone())).collect();
                    self.queue(pk::resource_pack_stack(shared.packs.required, &stack, game_version()))
                }
                (3, _) => {
                    self.join_times[1] = Some(std::time::Instant::now());
                    // スクリプトの beforeEvents.asyncPlayerJoin が決めるまで待つ（決まったら main の tick で join_gate）
                    let pfid = self.client.raw["PlayFabId"].as_str().unwrap_or("").to_ascii_lowercase();
                    if !crate::script::host::admin::join::begin(self.runtime_id, &self.identity.display_name, &pfid) {
                        self.start_game(shared);
                        self.state = State::Spawning;
                    }
                }
                (_, _) => {}
            },
            (_, id::CLIENT_CACHE_STATUS) => {
                let on = r.bool()?;
                self.blob_cache = on && super::blobcache::enabled();
                eprintln!("キャッシュ: {} は blob キャッシュ{}", self.identity.display_name, if self.blob_cache { "を使う" } else if on { "を使えるが切ってある（KARO_BLOBCACHE=0）" } else { "なし" });
            }
            (State::Spawning | State::InGame, super::blobcache::ID_BLOB_STATUS) => {
                let st = super::blobcache::read_status(r)?;
                if self.blob_status.len() < 4096 {
                    self.blob_status.push(st);
                }
            }
            (State::Spawning | State::InGame, id::SUB_CHUNK_REQUEST) => {
                let (dim, center, offs) = pk::read_sub_chunk_request(r)?;
                // 上限を超えた頼みは捨てると、クライアントは頼み直さないのでそのチャンクは中身が来ないまま残る。
                // 1 tick に 1 チャンク 1 つずつ頼まれても足りるよう大きめに（前は 256 で、半径 10 の 317 個に足りなかった）
                if dim == self.dim && !offs.is_empty() && self.sub_requests.len() < 4096 {
                    self.sub_requests.push((dim, center, offs));
                }
            }
            (State::Spawning | State::InGame, id::REQUEST_CHUNK_RADIUS) => {
                let want = pk::read_request_chunk_radius(r)?;
                // BDS と同じく、頼まれた半径と server.properties の view-distance の小さいほう（前は 16 で頭打ちにしていた）
                self.chunk_radius = want.clamp(2, shared.config.view_distance.max(2));
                self.queue(pk::chunk_radius_updated(self.chunk_radius));
                self.send_chunks(shared);
                if self.state == State::Spawning && !self.spawn_sent {
                    self.spawn_sent = true;
                    self.join_times[3] = Some(std::time::Instant::now());
                    self.queue(pk::set_actor_data_player(self.runtime_id, self.client_tick));
                    self.queue(pk::set_health(20));
                    // UnlockedRecipes 型 1: いつも出す分＋その人が解放した分（recipe_unlock.rs）
                    let init = super::recipe_unlock::initial(&shared.tables, &self.recipes_done);
                    self.recipes_done.extend(init.iter().cloned());
                    self.queue(crate::proto::packets_cmd::unlocked_recipes(1, &init));
                    self.queue(pk::play_status(play_status::PLAYER_SPAWN));
                    // BDS は入ったあと、自分の名札（名前）を SetActorData で 1 回送り、位置 [0 0 0] で LevelSoundEvent spawn も鳴らす（12/8 ロビーの比べ）
                    {
                        self.queue(pk::set_actor_data_player_named(self.runtime_id, self.client_tick, &self.identity.display_name.clone()));
                        self.queue(super::mobs::mob_sound("spawn", [0.0; 3], ":"));
                    }
                }
            }
            (State::Spawning, id::SET_LOCAL_PLAYER_AS_INITIALISED) => {
                eprintln!("spawn: {} がワールドに入った", self.identity.display_name);
                self.join_times[4] = Some(std::time::Instant::now());
                if let [Some(a), Some(b), Some(c), Some(d), Some(e)] = self.join_times {
                    let s = |x: std::time::Instant, y: std::time::Instant| y.duration_since(x).as_secs_f64();
                    eprintln!(
                        "入るまで: {} 計 {:.2}s（パック {:.2}s・スクリプト待ち {:.2}s・StartGame→チャンク半径 {:.2}s・チャンク→スポーン {:.2}s）",
                        self.identity.display_name, s(a, e), s(a, b), s(b, c), s(c, d), s(d, e)
                    );
                } else if let (Some(a), Some(e)) = (self.join_times[0], self.join_times[4]) {
                    // 12/15 本番で「入るまで」の行が出ない入り方があった（段階が抜ける）。抜けた段階は ? にして合計だけは必ず出す
                    let f = |x: Option<std::time::Instant>, y: Option<std::time::Instant>| match (x, y) {
                        (Some(x), Some(y)) => format!("{:.2}s", y.duration_since(x).as_secs_f64()),
                        _ => "?".to_string(),
                    };
                    let j = &self.join_times;
                    eprintln!(
                        "入るまで: {} 計 {:.2}s（段階が抜けた入り方・パック {}・スクリプト待ち {}・StartGame→チャンク半径 {}・チャンク→スポーン {}）",
                        self.identity.display_name, e.duration_since(a).as_secs_f64(), f(j[0], j[1]), f(j[1], j[2]), f(j[2], j[3]), f(j[3], j[4])
                    );
                }
                self.state = State::InGame;
                if !recipes_early() {
                    self.queue(super::addon::crafting_packet());
                }
                // BDS の「Player Spawned: …」（bds_enhancer が system:on_spawn を打つ。src/console.rs）
                crate::console::player_spawned(self);
                self.join_guard_until = Some(std::time::Instant::now() + std::time::Duration::from_secs_f32(super::players::JOIN_GUARD_SECS));
                if !self.loading_closed {
                    self.join_loading = Some(self.tick + 600);
                }
                self.events.push(Event::Joined);
            }
            // エモート（スクリプトの playerEmote。ほかの人へ見せるのはまだ）
            (State::InGame, 138) if crate::script::events::wants(crate::script::events::k::EMOTE) => {
                let _rid = r.varu64()?;
                let piece = r.string()?;
                crate::script::events::emote(self, &piece);
            }
            // ゲーム中の着せ替え（src/game/skins_bridge.rs）
            (State::InGame, 93) => crate::game::skins_bridge::on_player_skin(self, r)?,
            (State::InGame, id::PLAYER_AUTH_INPUT) => {
                let h = pk::read_auth_input_head(r)?;
                let before = self.position;
                // 次元を変えている途中は、クライアントの位置（前の次元のまま来ることがある）を使わない
                if let Some(until) = self.dim_changing {
                    if self.tick > until {
                        self.dim_changing = None;
                    }
                }
                let h = if self.dim_changing.is_some() { pk::AuthInputHead { position: self.position, ..h } } else { h };
                let mut legacy = pk::Legacy::default();
                let mut irot = self.interact_rot;
                let rest = pk::read_auth_input_block_actions(r, &mut legacy, &mut irot);
                self.interact_rot = irot;
                let client_sent = h.position;
                // チート対策: 送られた位置を確かめる（戻したらサーバーの位置。src/game/anticheat/movement.rs）
                let (flags0, ctick0) = rest.as_ref().map(|x| (x.2, x.3)).unwrap_or((0, self.client_tick));
                let mut h = h;
                super::anticheat::movement::line_input(self, shared, client_sent, h.yaw, h.move_vec, flags0);
                h.position = super::anticheat::movement::shoved_input(self, shared, client_sent, ctick0);
                let accepted = super::anticheat::movement::on_input(self, shared, h.position, flags0, ctick0);
                let h = pk::AuthInputHead { position: accepted, ..h };
                // ブロックに乗っている間は座席に留める（クライアントの位置は使わない）
                let h = match &self.block_seat {
                    Some(st) => pk::AuthInputHead { position: st.eye(), ..h },
                    None => h,
                };
                // 乗り物をクライアントが予測している間（入力の印 ClientPredictedVehicle）、PlayerAuthInput の位置は人ではなく乗り物の位置。
                // BDS 1.26.70.3 で測った（12/18 #1574）: ボートに乗って位置を「ボートの位置」で送ると BDS は直さず、「ボート + 席(1.02)」で送ると
                // 0.3 秒ごとに CorrectPlayerMovePrediction（乗り物・type 1）でボートの位置へ直してくる。前は人の目の位置として受け、
                // 乗り物を「位置 − 席」へ置いていたので、送られるたびにボートが 1.02 ずつ沈んだ（水の底で傷・床を抜ける）。
                // 人の位置は ride.rs の tick が 乗り物 + 席 にする
                self.vehicle_predicted = self.body.riding.is_some() && self.block_seat.is_none() && flags0 & (1u128 << pk::input::CLIENT_PREDICTED_VEHICLE) != 0;
                let h = if self.vehicle_predicted { pk::AuthInputHead { position: self.position, ..h } } else { h };
                let moved = h.position != self.position || h.yaw != self.yaw || h.pitch != self.pitch || h.head_yaw != self.head_yaw;
                self.position = h.position;
                self.pitch = h.pitch;
                self.yaw = h.yaw;
                self.head_yaw = h.head_yaw;
                let mv0 = self.move_vec;
                self.move_vec = h.move_vec;
                crate::script::kevents::move_vector(self, mv0);
                self.client_pos = client_sent;
                super::anticheat::combat::note_look(self);
                // Q で捨てる・ブロックを壊して道具が減るなどは、PlayerAuthInput の中の ItemStackRequest で来る
                let has_req = matches!(rest, Ok((_, _, _, _, true, _)));
                if let Ok(x) = &rest {
                    crate::script::events::input_mode(self, x.5);
                    self.input_mode = x.5;
                }
                let mut rest = rest.map(|(a, u, f, t, _, _)| (a, u, f, t));
                if has_req {
                    match super::inventory::read_requests_n(r, 1) {
                        Ok(reqs) => {
                            self.run_requests(&reqs, shared);
                            // 続くブロックの操作も読む（捨てると壊したと予測 26 が届かず、ブロックが残る）
                            let extra = pk::read_trailing_block_actions(r);
                            if let Ok(x) = rest.as_mut() {
                                x.0 = extra;
                            }
                        }
                        Err(e) => eprintln!("持ち物: {} の PlayerAuthInput の ItemStackRequest が読めない: {e:?}", self.identity.display_name),
                    }
                }
                if let Ok((actions, use_item, flags, ctick)) = rest {
                    self.client_tick = ctick;
                    // 視線の先の相手を調べ直す（向き・位置が変わったときだけ・2 tick に 1 回まで。players.rs の Event::Pick）
                    let (lp, lpi, lya, lt) = self.pick_last;
                    let (pi, ya) = self.pick_angles();
                    if self.tick >= lt + 2 && (lp != self.position || (lpi - pi).abs() > 0.5 || (lya - ya).abs() > 0.5) {
                        self.pick_last = (self.position, pi, ya, self.tick);
                        self.events.push(Event::Pick);
                    }
                    crate::script::kevents::input(self, self.input_flags, flags);
                    crate::script::events::buttons(self, self.input_flags, flags);
                    // 空振り（MissedSwing・その時だけ立つ印）: Animate が直前（100ms 以内）に来ていなければ playerSwingStart を出す
                    // 空振りの音（BDS 1.26.70.3: MissedSwing を受けると attack.nodamage を本人にも周りにも送る。位置は目 +0.28。
                    // 人が送ってくる LevelSoundEvent は使わない。前は鳴らしていなかった）
                    if flags & (1u128 << pk::input::MISSED_SWING) != 0 && !self.dead && self.game_mode != 6 {
                        let at = [self.position[0], self.position[1] + 0.28, self.position[2]];
                        self.events.push(Event::Broadcast(super::mobs::mob_sound("attack.nodamage", at, "minecraft:player")));
                    }
                    if flags & (1u128 << pk::input::MISSED_SWING) != 0 && self.swing_once(false) {
                        super::anticheat::combat::note_swing(self);
                        let src = if self.body.breaking.is_some() { "Mine" } else { "None" };
                        crate::script::events::swing(self, shared, src);
                    }
                    let swap = 1u128 << pk::input::SWAP_OFFHAND;
                    if flags & swap != 0 && self.input_flags & swap == 0 && self.codec.proto != 0 && crate::proto::v2670::is_new(self.codec.proto) {
                        self.swap_offhand(shared);
                    }
                    self.input_flags = flags;
                    if self.block_seat.is_some() {
                        // ブロックに乗っている間は落ちない。しゃがんでも降りない（BDS と同じ）
                        self.reset_fall();
                        self.last_y = self.position[1];
                    } else if self.body.riding.is_some() {
                        // 乗っている間は落ちない。しゃがむと降りる
                        self.reset_fall();
                        self.last_y = self.position[1];
                        if flags & (1u128 << pk::input::START_SNEAKING) != 0 {
                            self.events.push(Event::Dismount);
                        }
                    } else if !self.dead {
                        self.update_fall(shared);
                    }
                    super::survival::on_input(self, shared, flags, before);
                    if std::env::var_os("KARO_DEBUG").is_some() {
                        for a in &actions {
                            eprintln!("操作: {} action={} {:?} face={} mode={}", self.identity.display_name, a.action, a.pos, a.face, self.game_mode);
                        }
                        if let Some(u) = &use_item {
                            eprintln!("使う(入力): {} action={} {:?}", self.identity.display_name, u.action, u.pos);
                        }
                    }
                    // 14 = 次元の変更が終わった
                    if actions.iter().any(|a| a.action == 14) {
                        self.dim_changing = None;
                    }
                    // 6 = ベッドから起きる
                    if actions.iter().any(|a| a.action == 6) {
                        self.body.sleeping = None;
                    }
                    for a in actions.iter().filter(|a| a.action == 29) {
                        // 29 = 使うのをやめた（StopItemUseOn）
                        let _ = a;
                        super::survival::release(self, shared, 0);
                    }
                    let punched = actions.iter().any(|b| b.action == 0);
                    // スクリプト: 壊し始め（0）・やめた（1。そのときの進み）・しゃがむ（入力フラグ）
                    for a in actions.iter().filter(|a| a.action == 0 || a.action == 1) {
                        crate::script::events::breaking(self, shared, a.pos, a.face, a.action == 1, self.ac.bk.progress);
                    }
                    for (bit, start) in [(pk::input::START_SNEAKING, true), (pk::input::STOP_SNEAKING, false)] {
                        if flags & (1u128 << bit) != 0 {
                            crate::script::events::sneaking(self, start);
                        }
                    }
                    // 壊す進み（その tick の水中・空中で。src/game/anticheat/blocks.rs）
                    super::anticheat::blocks::advance(self, shared);
                    if crate::script::kevents::wants(crate::script::kevents::K::DIG) {
                        for a in actions.iter().filter(|a| matches!(a.action, 0 | 1 | 2 | 18)) {
                            crate::script::kevents::dig(self, shared, a.pos, a.face, a.action);
                        }
                    }
                    // 壊す操作の位置を覚える（あとで実際のブロックを送り直す）
                    {
                        let t = self.tick;
                        for a in actions.iter().filter(|a| matches!(a.action, 0 | 13 | 26 | 27)) {
                            if let Some(e) = self.body.touched.iter_mut().find(|e| e.0 == a.pos) {
                                e.1 = t;
                            } else if self.body.touched.len() < 64 {
                                self.body.touched.push((a.pos, t));
                            }
                        }
                    }
                    for a in actions {
                        super::anticheat::blocks::blog(self, "操作", a.pos, format_args!("action={} face={}", a.action, a.face));
                        // 0 = 叩いた: 額縁なら中の物を落とす（src/game/blocks の frame_punch）
                        if a.action == 0 && (super::blocks::is_frame_at(shared, a.pos) || super::blocks::lectern::has_book_at(shared, a.pos)) {
                            self.events.push(Event::FramePunch(a.pos));
                        }
                        // 0 = 叩いた（クリエイティブは 13 だけのことがある）: スクリプトの entityHitBlock
                        if a.action == 0 || (a.action == 13 && self.game_mode == 1 && !punched) {
                            crate::script::events::hit_block(self, shared, a.pos, a.face);
                        }
                        // 13 = クリエイティブで壊す、26 = 壊したと予測（チート対策: 届く距離・壊す時間）
                        if a.action == 26 && super::anticheat::blocks::late_predict(self, a.pos) {
                            // サーバーが時間で先に壊した。BDS と同じく 1 回だけ扱う。
                            // スクリプト・土地の権限で止められてブロックが残っているときは、もう一度送り直す。止めたときの送り直しは
                            // この 26 より前に届くので、そのあとクライアントが自分で壊した表示が残っていた
                            // （12/14「ハサミで葉を壊すと表示だけ消える」: 効率つきのハサミなどの即壊しは、叩き始めた tick にサーバーが時間で壊しに行き、
                            // 他国の土地などで取り消し→送り直し→クライアントが壊したと予測→ここで捨てて、送り直さなかった）
                            let b = shared.world().and_then(|w| w.block_at(a.pos, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
                            // 残っていれば壊し直す（速く掘ると、時間で壊したあとの「壊した」で、ブロックが残ったままクライアントだけ消えていた）
                            if b != shared.air && !self.creative_weapon(shared) && super::anticheat::blocks::may_break(self, shared, a.pos, a.action) {
                                self.events.push(Event::Break(a.pos));
                            } else if b != shared.air {
                                self.queue(pk::update_block(a.pos, b));
                            }
                        } else if a.action == 13 || a.action == 26 {
                            if a.action == 26 {
                                let t = self.tick;
                                self.body.last26.retain(|e| t <= e.1 + 40 && e.0 != a.pos);
                                if self.body.last26.len() < 16 {
                                    self.body.last26.push((a.pos, t));
                                }
                            }
                            // クリエイティブで剣などを持っていると壊せない（BDS と同じ。12/12 実機で剣で壊せていた）
                            if !self.creative_weapon(shared) && super::anticheat::blocks::may_break(self, shared, a.pos, a.action) {
                                self.events.push(Event::Break(a.pos));
                            } else {
                                self.refuse_break(shared, a.pos);
                            }
                            if a.action == 26 {
                                super::anticheat::blocks::stop_at(self, a.pos);
                            }
                        }
                        if (a.action == 0 || a.action == 27) && matches!(self.game_mode, 0 | 2) {
                            super::anticheat::blocks::start(self, a.pos, a.action == 0);
                            super::anticheat::live::dig_start(self, shared, a.pos);
                        }
                        // 火を叩いて消す: クライアントは火の下（横）のブロックを面つきで叩き始めたと送る。面の先が火なら消す
                        // （12/12 資源4: 画面では消えたのにサーバーに火が残り、燃え広がっていた）
                        if a.action == 0 || a.action == 13 {
                            self.put_out_fire(shared, a.pos, a.face);
                        }
                        if a.action == 1 {
                            super::anticheat::blocks::stop(self);
                        }
                        // 0 = 壊し始め・27 = 長押しで次のブロックへ（ひびを出し、時間を数え始める）、1 = やめた、26 = 壊した
                        if (a.action == 0 || a.action == 27) && matches!(self.game_mode, 0 | 2) {
                            if let Some((old, _, _)) = self.body.breaking {
                                if old != a.pos {
                                    self.events.push(Event::Crack(old, false));
                                }
                            }
                            if self.body.breaking.map(|b| b.0) != Some(a.pos) {
                                let b = shared.world().and_then(|w| w.block_at(a.pos, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
                                let t = super::anticheat::blocks::need_ticks(self, shared, b); // 水中・空中の ×5 込み（12/12 資源4）
                                // 壊れないブロック（硬さ −1 で t が無限）は数えない
                                self.body.breaking = (b != shared.air && t > 0.0 && t.is_finite()).then_some((a.pos, self.tick, t.ceil() as u64));
                                self.ac.bk.base = t;
                                self.events.push(Event::Crack(a.pos, true));
                            }
                        }
                        if a.action == 1 {
                            if let Some((old, _, _)) = self.body.breaking.take() {
                                self.events.push(Event::Crack(old, false));
                            }
                            self.events.push(Event::Crack(a.pos, false));
                        }
                        if a.action == 26 && self.body.breaking.is_some_and(|b| b.0 == a.pos) {
                            self.body.breaking = None;
                        }
                    }
                    // 左手の盾が「持っていないのに見える」「外れない」と食い違ったまま残る（12/16 運営）。
                    // 5 秒ごとに、サーバーが持っている左手を周りの人の見た目へ送り直す（同じなら何も変わらない）。
                    // 本人の画面へは送らない: 前は InventorySlot(119) を送っていたが、クライアントは左手の InventorySlot を無視するので
                    // 効いていなかった（12/16 Earth のログ: 送り続けても同じ番号で断り続けた）。食い違いの元（スクリプトが左手を書いたときに
                    // InventorySlot で送っていた・同じ物の入れ直しで番号だけ変えていた）は 12/17 に直した。本人の画面は、要求を断ったときに
                    // blank_slots → send_inventory でそろえる。周期で InventoryContent を送ると、動かしている最中の先読みを巻き戻す
                    if self.tick % 100 == 37 {
                        self.events.push(Event::Equipment);
                    }
                    // 速く壊したとき、クライアントの表示とサーバーのブロックが食い違ったまま残る（ゴーストブロック。12/16 運営）。
                    // 最後に触ってから 8 tick たった所は、サーバーの実際のブロックを送り直して揃える（同じなら何も変わらない）
                    if !self.body.touched.is_empty() {
                        let t = self.tick;
                        // 今壊している最中の所は送り直さない（ひびが戻らないように）。壊し終わってから 8 tick 後に
                        let active = [self.body.breaking.map(|b| b.0), self.ac.bk.pos];
                        for e in self.body.touched.iter_mut().filter(|e| active.contains(&Some(e.0))) {
                            e.1 = t;
                        }
                        let due: Vec<[i32; 3]> = self.body.touched.iter().filter(|e| t >= e.1 + 8).map(|e| e.0).collect();
                        if !due.is_empty() {
                            self.body.touched.retain(|e| t < e.1 + 8);
                            for p in due {
                                if let Some(b) = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)) {
                                    // 壊したと言ってきたのに、サーバーにはブロックが残っている（ゴーストブロックの調べ。12/16）
                                    if b != shared.air && self.body.last26.iter().any(|e| e.0 == p && t <= e.1 + 40) {
                                        eprintln!("[壊す] ゴースト候補 {} {:?} {} 進み={:.2} 入力={} 追跡={:?} breaking={:?} tick={}", self.identity.display_name, p, shared.blocks.by_hash(b).map(|x| x.name.as_str()).unwrap_or("?"), self.ac.bk.progress, self.ac.bk.inputs, self.ac.bk.pos, self.body.breaking, t);
                                        // 同じ内容の更新はクライアントが変化なしとして無視し、壊した予測の表示が残ることがある。いったん空気を送ってから本物を送る
                                        self.queue(pk::update_block(p, shared.air));
                                    }
                                    self.queue(pk::update_block(p, b));
                                }
                            }
                        }
                    }
                    // 時間が来たらサーバーが壊す（BDS と同じ入力で。早く壊すと、続けて掘る速さが急に上がる。anticheat::blocks::early）
                    if let Some((p, start, need)) = self.body.breaking {
                        let ac = super::anticheat::cfg();
                        // 入力の数えの進みが足りなくても、叩き始めて必要な時間がたてば壊す。速く掘ると入力の数えが頭打ちになり、
                        // いつまでも壊れず（壊している最中なので送り直しもされず）クライアントだけ消えて見えるゴーストブロックになっていた（12/16 運営）
                        let early = super::anticheat::blocks::early(self.ac.bk.pos != Some(p) || self.ac.bk.fresh);
                        let mine = self.ac.bk.pos == Some(p);
                        let due = super::anticheat::blocks::due(
                            mine && self.ac.bk.changed,
                            super::anticheat::blocks::time_up(self.tick, start, need, early),
                            mine && super::anticheat::blocks::server_done(self, shared, early as f32),
                            ac.block.on() && ac.break_time,
                        );
                        if due {
                            // サーバーが壊すときも届く距離などを確かめる（叩き始めて待つだけで遠くを壊させない）
                            if !self.creative_weapon(shared) && super::anticheat::blocks::may_break(self, shared, p, 26) {
                                self.body.breaking = None;
                                super::anticheat::blocks::stop(self);
                                let t = self.tick;
                                self.ac.bk.done.retain(|&(q, u)| q != p && t <= u + 10);
                                self.ac.bk.done.push((p, t));
                                super::anticheat::blocks::blog(self, "サーバーが時間で壊す", p, format_args!(""));
                                self.events.push(Event::Break(p));
                            } else {
                                self.refuse_break(shared, p);
                            }
                        }
                    }
                    if let Some(u) = use_item {
                        self.hand_of_use(&u, shared);
                        if u.action == 1 {
                            self.click_air_or_defer(shared);
                        }
                        self.use_item(u, UseVia::Input, shared);
                    }
                }
                // 使う（ItemInteractionData）に付いていた legacy の番号: 上の処理が積んだ出来事のあとで枠の番号を覚える
                self.push_legacy(legacy);
                if moved {
                    self.push_moved();
                }
                // チャンクの中心はいつも見る（テレポートのあと、その場で止まっていても送る）
                let c = ((self.position[0].floor() as i32) >> 4, (self.position[2].floor() as i32) >> 4);
                if c != self.center {
                    self.send_chunks(shared);
                }
                super::anticheat::movement::after_input(self);
            }
            (State::InGame, pk::id3::INVENTORY_TRANSACTION) => {
                let (t, legacy) = pk::read_transaction(r)?;
                match {
                    if std::env::var_os("KARO_DEBUG").is_some() {
                        eprintln!("取引: {} {}", self.identity.display_name, match &t {
                            pk::Transaction::UseItem(u) => format!("UseItem action={} {:?}", u.action, u.pos),
                            pk::Transaction::Release { action, .. } => format!("Release action={action}"),
                            pk::Transaction::Mismatch => "Mismatch".into(),
                            pk::Transaction::OnEntity { target, action, .. } => format!("OnEntity {target} action={action}"),
                            _ => "その他".into(),
                        });
                    }
                    t
                } {
                    pk::Transaction::UseItem(u) => {
                        self.hand_of_use(&u, shared);
                        // 1 = 何もない所へ使う（食べる・飲む）
                        if u.action == 1 {
                            self.click_air_or_defer(shared);
                        }
                        self.use_item(u, UseVia::Packet, shared);
                    }
                    // 1 = 攻撃
                    pk::Transaction::OnEntity { target, action: 1, click, hotbar, held } => {
                        self.count_other_hand(hotbar, &held);
                        self.note_smash(shared);
                        self.events.push(Event::Attack(target, click))
                    }
                    // 0 = 触る
                    pk::Transaction::OnEntity { target, action: 0, click, .. } => {
                        if interact_log() {
                            eprintln!("触る記録: {} が {target} に触った（UseItemOnEntity）", self.identity.display_name);
                        }
                        self.events.push(Event::Interact(target, click))
                    }
                    pk::Transaction::Release { action, .. } => super::survival::release(self, shared, action),
                    // クライアントが「持ち物がサーバーとずれた」と言ってきた: 全部の窓を「空 → 本物」で送り直す（PocketMine-MP も
                    // ここで全部を同期し直す）。前は読み捨てていた。続けて来ても 1 秒に 1 回まで
                    pk::Transaction::Mismatch => {
                        if self.tick >= self.mismatch_sync_at {
                            self.mismatch_sync_at = self.tick + 20;
                            eprintln!("持ち物: {} のクライアントが持ち物のずれを知らせてきた（InventoryMismatch）。全部の窓を送り直す", self.identity.display_name);
                            self.resync_inventory(shared);
                        }
                    }
                    pk::Transaction::Drop { slot, count } => {
                        // 数と物はサーバーの持ち物から決める（クライアントの言う物は使わない）
                        let slot = slot as usize;
                        if !self.dead && slot < 36 {
                            if let Some(mut h) = self.inv.get(super::inventory::Inv::Main, slot).cloned() {
                                let n = (count as u8).min(h.count).max(1);
                                let mut d = h.clone();
                                d.count = n;
                                // karo.beforeEvents.playerItemDrop（止めたら持ち物を送り直して戻す）
                                if crate::script::kevents_work::drop_before(self, shared, &d, Some(slot)) {
                                    self.send_inventory(shared);
                                } else {
                                    h.count -= n;
                                    self.inv.set(super::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
                                    self.send_inventory(shared);
                                    self.events.push(Event::Drop(vec![d]));
                                    self.events.push(Event::Equipment);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                // legacy の番号: この取引が積んだ出来事のあとで枠の番号を覚える（防具を手で着たあと、クライアントはその枠をこの番号で指す）
                self.push_legacy(legacy);
            }
            (_, 156) => {
                // PacketViolationWarning: クライアントが「このパケットはおかしい」と言ってきた
                let (t, sev, pid) = (r.vari32()?, r.vari32()?, r.vari32()?);
                let ctx = r.string().unwrap_or_default();
                // 引き継いだ直後の 60 秒は answer_closed の返事に 1 つずつ言ってくるかもしれない: 1・10・100 件目だけ書く
                let mut nth = String::new();
                if self.resumed && ctx.contains("ContainerClosePacket") && super::players::uptime_secs() < 60.0 {
                    self.close_warns += 1;
                    if !matches!(self.close_warns, 1 | 10 | 100) {
                        return Ok(());
                    }
                    nth = format!("（引き継いでから {} 件目）", self.close_warns);
                }
                eprintln!("警告(クライアント): {} type={t} severity={sev} packet={pid} {ctx}{nth}", self.identity.display_name);
            }
            (State::Spawning | State::InGame, 312) => {
                // ServerBoundLoadingScreen: type（1 始まり・2 終わり）・番号。終わったら次元の変更も終わり・入った直後の無敵も終わり
                if r.vari32()? == 2 {
                    if !self.loading_closed {
                        if let (Some(a), Some(e)) = (self.join_times[0], self.join_times[4]) {
                            eprintln!("入るまで: {} の読み込み画面が閉じた（ログインから {:.2}s・入ったあと {:.2}s）", self.identity.display_name, a.elapsed().as_secs_f64(), e.elapsed().as_secs_f64());
                        }
                    }
                    self.dim_changing = None;
                    self.join_loading = None;
                    self.loading_closed = true;
                }
            }
            (State::InGame, pk::id5::INTERACT) => {
                // 6 = 持ち物を開く。2 回送ると落ちるので 1 回だけ。3 = 乗り物から降りる
                let (action, target) = pk::read_interact(r)?;
                if interact_log() && action != 6 {
                    eprintln!("触る記録: {} の Interact action={action} 相手={target}", self.identity.display_name);
                }
                // 4 = 相手にカーソルを合わせた: 触るボタンの文字を決めて送る（players.rs → mobs::interact_text）
                if action == 4 {
                    self.hover_client = target;
                    self.events.push(Event::Hover(target));
                }
                if action == 3 && self.body.riding.is_some() && self.block_seat.is_none() {
                    self.events.push(Event::Dismount);
                }
                if action == 3 && self.block_seat.is_some() {
                    // クライアントは 1 回目のしゃがみで座席（見えない乗り物）から降りる。アドオンが見るしゃがみを同じ 1 回で立てる
                    self.seat_sneak_until = self.tick + 8;
                    self.body.sneaking = true;
                }
                // 乗っている間は乗り物・動物の持ち物（チェスト付きボート・馬など）を開く。開けない乗り物なら自分の持ち物（players.rs）。
                // BDS 1.26.70.3: チェスト付きボートに乗って Interact 6 を送ると、相手が自分でもボートでもボートのチェスト（種類 0）が開く（12/18 #1574）
                // 自分の持ち物も players.rs で開く（同じ tick に届いた「閉じた」を先に済ませてから）
                if action == 6 {
                    self.events.push(Event::MountInv(true));
                }
            }
            (State::InGame, pk::id5::CONTAINER_CLOSE) => {
                let (mut window, _) = pk::read_container_close(r)?;
                self.closing = 0;
                let closed = std::mem::take(&mut self.closed);
                // どの番号でも、いま開いている画面を閉じて、その番号・種類 247（無し）で返す（BDS 1.26.70.3: 今の番号・ひとつ前の番号・0・255 で測った。
                // 12/23）。前は番号が合わないと開いた扱いが残り、次の入れ物を「閉じる＋開く」の続けて送る形にしていた
                if let Some(c) = self.container {
                    window = c.window;
                    // 作業台・金床・砥石などを閉じた: 置いたままの物とカーソルの物を持ち物へ戻す（下の持ち物の画面と同じ）
                    self.return_grid(shared);
                    self.events.push(Event::Block(super::blocks::BlockEv::ContainerClosed));
                } else if let Some((_, w)) = self.entity_inv {
                    window = w;
                    // モブの持ち物を閉じた: 手の中の物を持ち物へ、中身をモブへ戻す（ride.rs）
                    self.return_grid(shared);
                    self.events.push(Event::EntityInv(true));
                } else if let Some(t) = self.trading.take() {
                    window = t.window;
                    // 取引の画面を閉じた: 材料の場所（UI の 4・5）と手の中に残った物を持ち物へ戻す
                    self.return_trade_inputs(shared);
                    self.return_grid(shared);
                } else {
                    self.inv_opened = false;
                    // 持ち物の画面（2×2 の格子）を閉じた
                    self.return_grid(shared);
                }
                // こちらから閉じた画面の分は、その番号でも返す（取引の画面を閉じたクライアントは、番号をいつも 255 と言う）
                for w in closed.into_iter().filter(|&w| w != window) {
                    self.queue(pk::container_close(w, 247, false));
                }
                self.queue(pk::container_close(window, 247, false));
            }
            (State::Spawning | State::InGame, super::maps::ID_INFO_REQUEST) => {
                // MapInfoRequest: 手に持った地図・額縁の地図の中身を求めてきた（maps.rs）。
                // 入り直したときは、持ち物と額縁（チャンク）が届いた直後の読み込み画面の間（Spawning）に頼んでくる。
                // ここで答えないとクライアントは頼み直さず、透明な「不明な地図」のままになる（12/8 実験サーバーで統合版だけ。Java はサーバーから送る）
                let id = r.vari64()?;
                for p in super::maps::on_request(self, shared, id).unwrap_or_default() {
                    self.queue(p);
                }
            }
            (State::Spawning | State::InGame, super::lodestone::ID_REQUEST) => {
                // PositionTrackingDBClientRequest: ロードストーンコンパスの指す先を聞いてきた（lodestone.rs）
                let _action = r.u8()?;
                let id = r.vari32()?;
                self.queue(super::lodestone::reply(shared, id));
            }
            (State::InGame, 97) => {
                // BookEdit: 本と羽ペンに書く・署名する（books.rs）
                let (slot, e) = super::books::read(r)?;
                // 長すぎる文字（BDS は読めない）は捨てる
                let Some(e) = e else { return Ok(()) };
                // スクリプトが karo の bookEdit を見ているときは players.rs で（before で止める・書き換える）
                if crate::script::kevents_text::wants_book() {
                    self.events.push(Event::BookEdit(Box::new(crate::script::kevents_text::BookReq::Edit(slot, e))));
                } else {
                    super::books::apply(self, shared, slot, e);
                }
            }
            (State::InGame, 125) => {
                // LecternUpdate: 書見台のページ（ページ・ページ数・位置）
                let page = r.u8()?;
                let _count = r.u8()?;
                let p = r.block_pos()?;
                self.events.push(Event::Block(super::blocks::BlockEv::LecternPage(p, page)));
            }
            (State::InGame, 306) => {
                // PlayerToggleCrafterSlotRequest: クラフターの場所を止める・戻す
                let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
                let slot = r.u8()?;
                let on = r.bool()?;
                self.events.push(Event::Block(super::blocks::BlockEv::CrafterToggle([x, y, z], slot, on)));
            }
            (State::InGame, 56) => {
                // BlockActorData: 看板の文字
                let (p, data) = super::blocks::read_block_actor_data(r)?;
                self.events.push(Event::Block(super::blocks::BlockEv::SignEdit(p, data)));
            }
            (State::InGame, super::structure_block::ID_UPDATE) => {
                let u = super::structure_block::read_update(r)?;
                self.events.push(Event::StructureBlock(Box::new(u)));
            }
            (State::InGame, super::structure_block::ID_TEMPLATE_REQUEST) => {
                let q = super::structure_block::read_template_request(r)?;
                self.events.push(Event::StructureTemplate(Box::new(q)));
            }
            (State::InGame, super::command_block::ID_UPDATE) => {
                let u = super::command_block::read_update(r)?;
                self.events.push(Event::CommandBlock(u));
            }
            (State::InGame, pk::id5::ITEM_STACK_REQUEST) => {
                let reqs = super::inventory::read_requests(r)?;
                self.run_requests(&reqs, shared);
            }
            (State::InGame, 45) => {
                // Respawn: 2 = 生き返るボタンを押した
                let st = pk::read_respawn_state(r)?;
                eprintln!("リスポーン: {} state={st} dead={} hp={}", self.identity.display_name, self.dead, self.health);
                // 死んでいない（体力 0 で取り残された・二重の押し）ときも、待たせずに今の場所で「生き返った」を返す
                if st == 2 && !self.dead {
                    if self.health <= 0.0 {
                        self.health = self.body.max_health();
                        self.queue(super::survival::all_attributes(self));
                    }
                    let p = self.position;
                    self.queue(pk::respawn([p[0], p[1] - 1.62, p[2]], 1, self.runtime_id));
                }
                if st != 1 && self.dead {
                    self.dead = false;
                    self.health = 20.0;
                    self.body.reset();
                    self.clear_ride_state();
                    // ベッド・アンカー → /spawnpoint → 世界の出現地点（src/game/sleep.rs）。次元が違えば ChangeDimension の respawn
                    let (d, spawn) = super::sleep::respawn_target(self, shared);
                    if self.dim != d {
                        self.change_dimension(shared, d, spawn, true);
                    }
                    self.queue(pk::respawn(spawn, 1, self.runtime_id));
                    self.queue(super::survival::all_attributes(self));
                    self.teleport(spawn);
                    self.events.push(Event::Respawned);
                }
            }
            // LevelSoundEvent（人から）: 読み捨てる（空振りの音は MissedSwing から出す。BDS も人の送る音は配らない）
            (State::InGame, 123) => {}
            (State::InGame, 44) => {
                // Animate（1 = 腕を振る）: チート対策（キルオーラ）とスクリプトの playerSwingStart
                // 26.x の形: action u8・runtime id・data f32・Optional<string> 振った理由・hand u8（gophertunnel animate.go）。
                // 前は action を vari32 で読んでいて、1（0x01）が −1 になり空振りの playerSwingStart が一度も出ていなかった
                if r.u8()? == 1 {
                    let _ = r.varu64();
                    let _ = r.f32();
                    let reason = if r.remaining() > 0 && r.bool().unwrap_or(false) { r.string().ok() } else { None };
                    let first = self.swing_once(true);
                    if first {
                        super::anticheat::combat::note_swing(self);
                    }
                    if first && crate::script::events::wants(crate::script::events::k::SWING) {
                        let src = match reason.as_deref() {
                            Some("attack") => "Attack",
                            Some("mine") => "Mine",
                            Some("build") => "Build",
                            Some("interact") => "Interact",
                            Some("useitem") => "UseItem",
                            Some("throwitem") => "ThrowItem",
                            Some("dropitem") => "DropItem",
                            Some("event") => "Event",
                            Some("none") => "None",
                            _ if self.body.breaking.is_some() => "Mine",
                            _ => "None",
                        };
                        crate::script::events::swing(self, shared, src);
                    }
                }
            }
            (State::InGame, 31) => {
                // MobEquipment: 手に持つ場所を変えた
                let (_, slot, win) = super::inventory::read_mob_equipment(r)?;
                if win == 0 && slot < 9 {
                    self.select_hand(slot, shared);
                }
            }
            (State::InGame, 98) => {
                // NpcRequest: NPC・要求の種類・コマンド・ボタンの番号・場面（cmd_dialogue.rs）
                let npc = r.varu64()?;
                let req = r.u8()?;
                let cmd = r.string()?;
                let action = r.u8()?;
                let scene = r.string()?;
                self.events.push(Event::NpcRequest(Box::new((npc, req, cmd, action, scene))));
            }
            (State::InGame, 102) => {
                // ServerSettingsRequest（中身なし）: 設定画面のサーバーのタブ。スクリプトが決めたフォームを返す（src/script/kdisplay.rs）
                crate::script::kdisplay::settings_request(self);
            }
            (State::InGame, 101) => {
                // ModalFormResponse: フォームの番号・返事（Optional の文字）・閉じた理由（Optional の u8）。スクリプトのフォーム（src/script）
                let form = r.varu32()?;
                let data = if r.bool()? { Some(String::from_utf8_lossy(r.byte_slice()?).into_owned()) } else { None };
                let cancel = if r.remaining() > 0 && r.bool()? { Some(r.u8()?) } else { None };
                crate::script::on_form_response(self.runtime_id, form, data, cancel);
            }
            (State::InGame, 177) => {
                // ScriptMessage: クライアントからの id と文字（ScriptAPI の messageReceive。src/script/host/world1.rs）
                let id = r.string()?;
                let data = String::from_utf8_lossy(r.byte_slice()?).into_owned();
                crate::script::host::world1::script_message(self, id, data);
            }
            (State::InGame, 329) => {
                // ServerBoundPackSettingChange: パックの設定（uuid・名前・型 0 数 1 真偽 2 文字）→ getPackSettings・packSettingChange
                let pack = r.uuid()?;
                let name = r.string()?;
                let v = match r.varu32()? {
                    0 => serde_json::json!(r.f32()?),
                    1 => serde_json::json!(r.bool()?),
                    2 => serde_json::json!(r.string()?),
                    _ => serde_json::Value::Null,
                };
                if !v.is_null() {
                    crate::script::host::world1::pack_setting(pack, name, v);
                }
            }
            (State::InGame, pk::id5::COMMAND_REQUEST) => {
                let (line, origin) = crate::proto::packets_cmd::read_command_request(r)?;
                self.events.push(Event::Command(line, origin));
            }
            (State::InGame, id::TEXT) => {
                if let Some(msg) = pk::read_text_chat(r)? {
                    let msg: String = msg.chars().take(256).collect();
                    if !msg.trim().is_empty() {
                        self.events.push(Event::Chat(msg));
                    }
                }
            }
            (State::InGame, 18) => {
                // MoveActorAbsolute: 乗っている乗り物をクライアントが動かした（馬・ボートなど）
                let rid = r.varu64()?;
                let _flags = r.u8()?;
                let pos = r.vec3()?;
                let _pitch = r.u8()?;
                let yaw = r.u8()? as f32 * 360.0 / 256.0;
                if self.body.riding.is_some_and(|x| x.0 == rid) {
                    self.events.push(Event::VehicleMove(rid, pos, yaw));
                }
            }
            (State::InGame, 115) => {
                // NetworkStackLatency の返事（/ping）
                let got = r.i64()?;
                if let Some(i) = self.ping_wait.iter().position(|w| super::perf::matches(w.0, got)) {
                    let (_, at, to) = self.ping_wait.remove(i);
                    let ms = at.elapsed().as_secs_f32() * 1000.0;
                    self.ping_ms = Some(ms);
                    self.events.push(Event::PingResult(to, ms));
                } else if !self.ping_wait.is_empty() {
                    eprintln!("ping: {} の返事 {got} が送った値 {:?} と合わない", self.identity.display_name, self.ping_wait.iter().map(|w| w.0).collect::<Vec<_>>());
                }
            }
            (State::InGame, 34) => {
                // BlockPickRequest: 位置・NBT も入れるか・ホットバーの場所
                let pos = r.block_pos()?;
                let nbt = r.bool()?;
                let _slot = r.u8()?;
                self.events.push(Event::PickBlock(pos, nbt));
            }
            (State::InGame, 35) => {
                // ActorPickRequest: unique id（int64 LE）・ホットバーの場所・NBT も入れるか
                let uid = r.i64()?;
                let _slot = r.u8()?;
                let nbt = r.bool().unwrap_or(false);
                self.events.push(Event::PickEntity(uid as u64, nbt));
            }
            (State::InGame, 27) => {
                // ActorEvent: 食べている・飲んでいる（57 = EatingItem、data = アイテムの番号 << 16 | meta）。BDS 26.70.3 は
                // クライアントから来たものを、本人を含む周りの全員へそのまま流す（12/12 gt-join ohe で撮った。BDS は自分では
                // 食べている間に音も出来事も送らない）。クライアントは届いた 57 で食べる音と粒を出す
                let rid = r.varu64()?;
                let ev = r.u8()?;
                let data = r.vari32()?;
                if ev == 57 && rid == self.runtime_id && !self.dead {
                    self.events.push(Event::Broadcast(pk::actor_event(self.runtime_id, 57, data)));
                } else if std::env::var_os("KARO_DEBUG").is_some() {
                    eprintln!("ActorEvent: {} rid={rid} ev={ev} data={data}", self.identity.display_name);
                }
            }
            (State::InGame, 36) => {
                // PlayerAction（ブロックの操作が auth input ではなくこちらで来ることがある）
                let _rid = r.varu64()?;
                let action = r.vari32()?;
                let pos = r.block_pos()?;
                let _result = r.block_pos()?;
                let face = r.vari32()?;
                if std::env::var_os("KARO_DEBUG").is_some() {
                    eprintln!("PlayerAction: {} action={action} {:?} face={face} mode={}", self.identity.display_name, pos, self.game_mode);
                }
                // 火を叩いて消す（auth input ではなくこちらで来る場合。0 = 叩き始め・13 = クリエイティブ）
                if action == 0 || action == 13 {
                    self.put_out_fire(shared, pos, face);
                }
                match action {
                    // 14 = 次元の変更が終わった（DimensionChangeDone）
                    14 => self.dim_changing = None,
                    // 7 = 生き返る（すぐ生き返る設定のときは Respawn を待たない）
                    7 if self.dead && shared.body.gamerules.bool("doimmediaterespawn") => {
                        eprintln!("リスポーン: {} PlayerAction 7（すぐ生き返る）", self.identity.display_name);
                    }
                    13 | 26 => {
                        if !self.creative_weapon(shared) && super::anticheat::blocks::may_break(self, shared, pos, action) {
                            self.events.push(Event::Break(pos));
                        } else {
                            self.refuse_break(shared, pos);
                        }
                    }
                    0 if super::blocks::is_frame_at(shared, pos) => self.events.push(Event::FramePunch(pos)),
                    29 => super::survival::release(self, shared, 0),
                    // 6 = ベッドから起きる（後始末は sleep.rs の tick）
                    6 => self.body.sleeping = None,
                    _ => {}
                }
            }
            _ => {
                if std::env::var_os("KARO_DEBUG").is_some() && pid != 144 {
                    eprintln!("届いた（未対応）: {} id={pid}", self.identity.display_name);
                } else if self.unhandled.insert(pid) {
                    eprintln!("未対応のパケット: {} id={pid} state={:?}", self.identity.display_name, self.state);
                }
            }
        }
        Ok(())
    }

    /// 取引の材料の場所（UI の窓の 4・5）に残った物を持ち物へ戻す（入らなければ落とす）。
    /// スクリプトの asyncPlayerJoin で待っている人（main の tick ごと）。決まれば入れるか切る。送るまとめを返す
    pub fn join_gate(&mut self, shared: &Shared) -> Option<Vec<u8>> {
        if self.state != State::Packs {
            return None;
        }
        match crate::script::host::admin::join::take(self.runtime_id)? {
            Ok(()) => {
                self.start_game(shared);
                self.state = State::Spawning;
                // 縮めるのは呼んだ側（main.rs）の tick の境目の Encoder（別スレッド）に任せる
                return None;
            }
            Err(m) => {
                eprintln!("login: {} はスクリプト（asyncPlayerJoin）が断った: {m}", self.identity.display_name);
                self.fail(&m);
            }
        }
        self.take_batch()
    }

    /// 作業台・持ち物の画面を閉じたとき、クラフトの格子（UI 28〜40）とカーソル（UI 0）に残った物を持ち物へ戻す（入らない分は足もと）。
    /// クライアントは閉じるときに自分では戻さず、サーバーが戻す（dragonfly の MoveItemsToInventory・PocketMine の doCloseInventory も
    /// 閉じるたびに戻す）。前は抜ける・入れ替えのときしか戻さず（return_ui_items）、閉じたあとの格子の物はサーバーの UI に隠れたまま、
    /// クライアントの持ち物にも出なかった（12/20 #1605 の候補）。
    /// 金床・鍛冶台・エンチャント台・砥石・石切台・製図台・機織り機の材料の場所（UI 1〜17・51〜53）も同じ（前は作業台の格子だけ戻し、
    /// 金床に残した材料が見えなくなって、次に金床を開いても別の物を置けなかった）。出来上がりの見本（50）は本物ではないので触らない
    /// 新しい画面を開いてよいか（統合版）。
    /// BDS 1.26.70.3 は、何かの画面を開いている間はほかの画面を開かず、何も送らない（12/23 に入れ物・作業台・持ち物・取引・トロッコで測った）。
    /// こちらから閉じたあとは、クライアントの返事が来るまで開かない: 返事の前に ContainerOpen を送ると、クライアントは画面を出さないことがある
    /// （PocketMine-MP の InventoryManager も同じ理由で返事を待つ）。
    /// 画面を出している人はブロックを触れないので、開いて SCREEN_STALE tick たっても触ってくるなら、画面はもう無いと見て開き直す（BDS には無い救済）
    pub(crate) fn screen_gate(&mut self) -> ScreenGate {
        let open = self.container.is_some() || self.entity_inv.is_some() || self.trading.is_some() || self.inv_opened;
        let g = screen_gate(open, self.tick, self.screen_at, self.closing);
        if g != ScreenGate::Wait {
            self.screen_at = self.tick;
            self.closing = 0;
        }
        g
    }

    /// こちらから画面を閉じる合図を送った: 返事が来るまで次の画面を開かない
    pub(crate) fn closing_sent(&mut self, window: u8) {
        self.closing = self.tick + CLOSE_WAIT;
        if !self.closed.contains(&window) {
            self.closed.push(window);
        }
    }

    /// 前の本体が閉じた画面に、代わりに返事をする（引き継いだ直後。次の画面を開く前）。
    /// こちらから閉じられたクライアントは、自分で閉じたときと同じに「閉じた」と言って返事を待ち、返事が来るまで次の画面を出さない
    /// （PocketMine-MP の InventoryManager の注記）。前の本体が保存している間に届いた「閉じた」には、だれも返事をしていなかった。
    /// 番号を引き継がない版の本体からの 1 回だけは、入れ物の番号（BlockWorld::window の 1〜99）・持ち物の 0・
    /// 「開けなかった」の 255 の全部で返す。前の本体の「閉じる」は必ず先に届いているので、この時点で出ている画面は無い
    /// （出ている画面に返事をすると、クライアントは PacketViolationWarning の severity 0 を返す。12/20〜23 の本番の記録）
    fn answer_closed(&mut self, closed: Option<Vec<u8>>, moved: bool) {
        match closed {
            // サーバー移動: 「閉じた」は入口が切り替わったあとに届くので、そのときに返事をする
            None if moved => {}
            Some(l) => {
                for &w in &l {
                    self.queue(pk::container_close(w, 247, false));
                }
                // 入口が取っておいた「閉じた」がこのあと届く。番号が違っても（取引の画面はいつも 255）正しい番号で返せるように残す
                self.closed = l;
            }
            None => {
                eprintln!("引き継ぎ: {} へ、閉じた画面の返事を全部の番号で送る（前の本体が番号を引き継がない版）", self.identity.display_name);
                for w in (0..=99).chain([255]) {
                    self.queue(pk::container_close(w, 247, false));
                }
            }
        }
    }

    pub fn return_grid(&mut self, shared: &Shared) {
        let mut dropped = vec![];
        let mut moved = false;
        for i in (0..self.inv.ui.len()).filter(|&i| i != super::inventory::CRAFT_RESULT) {
            let Some(st) = self.inv.ui.get_mut(i).and_then(|x| x.take()) else { continue };
            if st.is_empty() {
                continue;
            }
            moved = true;
            eprintln!("{}: 閉じた画面の格子の物を持ち物へ戻す（UI {i}: {} ×{}）", self.identity.display_name, shared.tables.name(st.id), st.count);
            let mut st = st;
            st.stack_id = 0;
            let (rest, _) = self.inv.add(st, &shared.tables);
            dropped.extend(rest);
        }
        if !moved {
            return;
        }
        self.send_inventory(shared);
        if !dropped.is_empty() {
            self.events.push(Event::Drop(dropped));
        }
    }

    pub fn return_trade_inputs(&mut self, shared: &Shared) {
        let mut dropped = vec![];
        for i in [4usize, 5] {
            if let Some(st) = self.inv.ui[i].take() {
                let (rest, _) = self.inv.add(st, &shared.tables);
                if let Some(r) = rest {
                    dropped.push(r);
                }
            }
        }
        self.send_inventory(shared);
        if !dropped.is_empty() {
            self.events.push(Event::Drop(dropped));
        }
    }

    /// 画面の手の中の物（カーソル・作業台や金床などの作業の枠・取引の材料。UI の窓 124 の物）を持ち物へ戻す。入らない分を返す（呼んだ側が足もとへ落とす）。
    /// UI の窓はプレイヤーのデータに書かないので、本体の入れ替え・止める・抜けるときに戻さないと消えていた
    /// （12/19 #1589: 樽へ移す途中でカーソルに 64 枚を持ったまま入れ替わり、持ち物からも樽からも消えた）。
    /// BDS 1.26.70.3 は、持ち物の画面でカーソルに 64 枚を持ったまま抜けて入り直すと、持ち物に 85 枚（元のまま）ある（12/19 gt-join g2swapbe で撮った）。
    /// 出来上がりの見本（CRAFT_RESULT）は本物ではないので捨てる。
    pub fn return_ui_items(&mut self, shared: &Shared) -> Vec<super::items::Stack> {
        let mut rest = vec![];
        for i in 0..self.inv.ui.len() {
            let Some(st) = self.inv.ui[i].take() else { continue };
            if i == super::inventory::CRAFT_RESULT || st.is_empty() {
                continue;
            }
            eprintln!("{}: 画面の手の中の物を持ち物へ戻す（UI {i}: {} ×{}）", self.identity.display_name, shared.tables.name(st.id), st.count);
            let (r, _) = self.inv.add(st, &shared.tables);
            rest.extend(r);
        }
        rest
    }

    /// そのチャンクをまだ持っているはずか（範囲の外へ出たら false）。
    /// 今の次元（src/game/dim.rs）で見る。
    pub fn wants_chunk(&self, x: i32, z: i32) -> bool {
        self.wants_chunk_in(super::dim::current(), x, z)
    }

    /// その次元のそのチャンクを持っているはずか。
    /// 読み出しのスレッドから届いたチャンクを送った（client-side-chunk-generation-enabled=true なら SavedChunks に足す）
    pub fn chunk_delivered(&mut self, shared: &Shared, dim: i32, x: i32, z: i32) {
        if dim == self.dim {
            self.chunk_pending.remove(&(x, z));
        }
        if shared.config.client_side_chunk_generation && dim == self.dim {
            self.csg_saved.push((x, z));
        }
    }

    /// そのチャンクをまだクライアントへ届けていない（送る範囲に入ったが、読み出し・地形生成の待ち）。
    /// クライアントは自分のいるチャンクが届くまで動けない（宙で止まる）ので、動きの検査はその間見ない。
    /// 本体が入れ替わっている間の動きは、前の本体が届けておいたチャンクの上なので、この本体が送り直す前でも見る
    pub fn chunk_waiting(&self, x: i32, z: i32) -> bool {
        if self.gap && self.had.is_some_and(|((cx, cz), r)| (x - cx).pow(2) + (z - cz).pow(2) <= r * r) {
            return false;
        }
        self.chunk_pending.contains_key(&(x, z)) || !self.sent_chunks.contains(&(x, z))
    }

    /// 読み出しのスレッドがチャンクを届けられなかった（地形生成の取りやめなど）。まだ範囲にあれば頼み直す
    pub fn chunk_lost(&mut self, dim: i32, x: i32, z: i32) {
        if dim == self.dim && self.chunk_pending.contains_key(&(x, z)) && self.sent_chunks.contains(&(x, z)) && !self.chunk_requests.contains(&(x, z)) {
            self.chunk_requests.push((x, z));
            self.chunk_pending.insert((x, z), self.tick);
        }
    }

    /// 頼んでから CHUNK_RETRY_TICKS たっても届いていないチャンクを頼み直す（送り待ちで止めている間は頼みの列に残るので数えない）。
    /// 範囲の外になったものは忘れる（戻ったら send_chunks が送り直す）
    pub fn retry_lost_chunks(&mut self) {
        const CHUNK_RETRY_TICKS: u64 = 200;
        if self.chunk_pending.is_empty() || self.dim_changing.is_some() {
            return;
        }
        let now = self.tick;
        let waiting: HashSet<(i32, i32)> = self.chunk_requests.iter().copied().collect();
        let sent = &self.sent_chunks;
        self.chunk_pending.retain(|c, _| sent.contains(c));
        let mut again = vec![];
        for (c, at) in self.chunk_pending.iter_mut() {
            if waiting.contains(c) {
                *at = now;
            } else if now.saturating_sub(*at) >= CHUNK_RETRY_TICKS {
                *at = now;
                again.push(*c);
            }
        }
        if !again.is_empty() {
            let (cx, cz) = self.center;
            again.sort_by_key(|(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
            self.chunk_requests.extend(again);
        }
    }

    /// 送ったチャンクを並べた NetworkChunkPublisherUpdate（BDS 1.26.66 と同じ: true のときだけ・1 回ずつ・チャンクのあと）
    pub fn take_saved_publisher(&mut self, shared: &Shared) -> Option<Vec<u8>> {
        if !shared.config.client_side_chunk_generation || self.csg_saved.is_empty() {
            return None;
        }
        let saved = std::mem::take(&mut self.csg_saved);
        let pos = [self.position[0] as i32, self.position[1] as i32, self.position[2] as i32];
        let r = (self.chunk_radius * 16) as u32;
        let mut out = vec![];
        for part in saved.chunks(9216) {
            out.extend(pk::network_chunk_publisher_update_saved(pos, r, part));
        }
        Some(out)
    }

    pub fn wants_chunk_in(&self, dim: i32, x: i32, z: i32) -> bool {
        self.dim == dim && self.sent_bits.has(x, z)
    }

    /// 持っているチャンクの四角（次元・中心 x・中心 z・半分の幅・四角の外にもあるか）。
    /// この四角の外のチャンクは、四角の外の印が無ければ wants_chunk_in が必ず false（位置を配る相手を先に絞る。players.rs）
    pub fn view_box(&self) -> (i32, i32, i32, i32, bool) {
        let b = &self.sent_bits;
        (self.dim, b.origin.0, b.origin.1, b.half, b.outside.is_some())
    }

    /// Java の人が持っているチャンクを、統合版の「送ったチャンク」と同じ所に写す（wants_chunk を使う所 — 矢・雷・花火・
    /// レッドストーン・コマンドブロック・isChunkLoaded など — が Java の人も数えるように）
    pub fn mirror_java_chunks<'a>(&mut self, loaded: impl Iterator<Item = &'a (i32, i32)>, center: (i32, i32), view: i32) {
        self.sent_chunks.clear();
        self.sent_chunks.extend(loaded.copied());
        self.sent_bits.rebuild(&self.sent_chunks, center, view + 2);
    }

    /// 次元を変える（ChangeDimension → 出る合図 → DimensionChangeDone → まわりのチャンク。dragonfly の changeDimension と同じ順）。
    /// pos は目の高さ。ほかの人・物との見せ合いは DimChanged（players.rs）で。
    pub fn change_dimension(&mut self, shared: &Shared, dim: i32, pos: [f32; 3], respawn: bool) {
        let old = self.dim;
        self.loading_id = self.loading_id.wrapping_add(1);
        // 位置は足（BDS 1.26.66 で撮った: tp で y 66 → ChangeDimension の y は 66.0。self.position は目の高さ）
        self.queue(pk::change_dimension(dim, [pos[0], pos[1] - 1.62, pos[2]], respawn, self.loading_id));
        self.queue(pk::play_status(play_status::PLAYER_SPAWN));
        self.queue(pk::player_action(self.runtime_id, 14));
        self.dim = dim;
        self.position = pos;
        self.fall_distance = 0.0;
        self.last_y = pos[1];
        self.body.breaking = None;
        self.dim_changing = Some(self.tick + 200);
        self.sent_chunks.clear();
        self.sent_bits.rebuild(&self.sent_chunks, (0, 0), 0);
        self.chunk_requests.clear();
        self.chunk_pending.clear();
        self.sub_requests.clear();
        self.center = (i32::MIN, i32::MIN);
        self.send_chunks(shared);
        if old != dim {
            self.events.push(Event::DimChanged(old));
        }
        eprintln!("次元: {} {} → {} {:?}", self.identity.display_name, super::dim::name(old), super::dim::name(dim), pos);
    }

    /// エンチャントテーブルの候補を作って送る（PlayerEnchantOptions 146。gophertunnel protocol/enchant.go）
    pub fn send_enchant_options(&mut self, shared: &Shared) {
        self.enchant_offer.clear();
        let Some(item) = self.inv.get(super::inventory::Inv::Ui, super::inventory::ui_slot::ENCHANTING_INPUT).cloned() else { return };
        if self.body.enchant_seed == 0 {
            self.body.enchant_seed = super::items::Rng::new().range(1, i32::MAX - 1) as u32;
        }
        let Some(opts) = super::enchant::table_options(&shared.tables, &item, self.body.enchant_seed, self.bookshelves) else { return };
        for (i, (cost, ench)) in opts.iter().enumerate() {
            if !ench.is_empty() {
                self.enchant_offer.push((i as u32, *cost, ench.clone()));
            }
        }
        if self.enchant_offer.is_empty() {
            return;
        }
        const NAMES: [&str; 8] = ["the elder scrolls", "free inscription", "rune of the deep", "light of the end", "grim whisper", "shadow seal", "sun word", "mist chant"];
        let offer = self.enchant_offer.clone();
        let seed = self.body.enchant_seed as usize;
        self.queue(crate::proto::packets::packet(146, |w| {
            w.varu32(offer.len() as u32);
            for (i, cost, ench) in &offer {
                w.u8(*cost as u8);
                w.i32(*i as i32);
                // 3 つの欄のうち 2 番目（dragonfly と同じ）
                w.varu32(0);
                w.varu32(ench.len() as u32);
                for (id, lvl) in ench {
                    w.u8(*id as u8).u8(*lvl as u8);
                }
                w.varu32(0);
                w.string(NAMES[(seed + *i as usize) % NAMES.len()]);
                w.varu32(*i);
            }
        }));
    }

    /// legacy の取引を読み終えた: 番号と枠があれば、出来事の列の最後に印を積む（players.rs が note_legacy を呼ぶ）。
    /// すぐ覚えないのは、着る処理（click_air）がスクリプトの itemUse のために players.rs へ回っていることがあるから
    /// （回す前に覚えると、着る前の番号を覚えてしまう）。
    fn push_legacy(&mut self, legacy: pk::Legacy) {
        if legacy.any() {
            // 防具・左手の枠が入っている取引（手で着る）は多くないので、いつも 1 行残す（本物のクライアントが何を一覧に入れるかを
            // 本番のログで確かめられるように）。ほか（ブロックを置く・食べるなど手の枠だけ）は KARO_DEBUG のときだけ
            let worn = legacy.slots.iter().any(|&(c, _)| c == super::inventory::cid::ARMOR || c == super::inventory::cid::OFFHAND);
            if worn || std::env::var_os("KARO_DEBUG").is_some() {
                eprintln!("取引: {} legacy {} 枠 {:?}", self.identity.display_name, legacy.id, legacy.slots);
            }
            self.events.push(Event::LegacySlots(legacy.id, legacy.slots));
        }
    }

    /// 番号が合わなかった枠を、いったん空で送る（このあと本物を送る: send_inventory）。
    /// クライアントは「同じ物」の更新では防具・左手・UI の枠の番号を書き換えない（PocketMine-MP の InventoryManager も同じ回避を
    /// している）。空を挟むと中身が変わるので、次の本物で番号ごと入れ直す。
    /// 左手は InventorySlot をクライアントが無視するので InventoryContent で送る（BDS 1.26.70.3 も左手は必ず InventoryContent(119)。
    /// 12/16 Earth: 前は InventorySlot(119, 0, 空) を送っていて効かず、9 秒で 8 回同じ番号で断り続けた）
    pub fn blank_slots(&mut self, slots: &[(super::inventory::Inv, usize)], shared: &Shared) {
        use super::inventory::{inventory_content, inventory_slot, window, Inv};
        let t = &shared.tables;
        let mut done: Vec<(Inv, usize)> = vec![];
        for &(inv, slot) in slots {
            let slot = if inv == Inv::Offhand { 0 } else { slot };
            if done.contains(&(inv, slot)) {
                continue;
            }
            done.push((inv, slot));
            match inv {
                Inv::Main if slot < self.inv.main.len() => self.queue(inventory_slot(window::INVENTORY, slot as u32, &None, t)),
                Inv::Armor if slot < self.inv.armor.len() => {
                    // 防具は 1 枠ずつ: 空 → 本物（このあとの InventoryContent(120) でも同じ中身が届く）
                    self.queue(inventory_slot(window::ARMOUR, slot as u32, &None, t));
                    let real = inventory_slot(window::ARMOUR, slot as u32, &self.inv.armor[slot], t);
                    self.queue(real);
                }
                Inv::Offhand => self.queue(inventory_content(window::OFFHAND, &[None], t)),
                Inv::Ui if slot < self.inv.ui.len() => self.queue(inventory_slot(window::UI, slot as u32, &None, t)),
                _ => {}
            }
        }
    }

    /// 何もない所へ使う。スクリプトが itemUse を見ているときは players.rs へ回す（beforeEvents.itemUse で止められるように。src/script/events.rs）
    pub fn click_air_or_defer(&mut self, shared: &Shared) {
        if crate::script::events::defer_use() {
            self.events.push(Event::UseAir);
        } else {
            super::survival::click_air(self, shared);
            // 豚・ストライダーの釣り竿のブーストは乗り物の側（players.rs）で
            if self.body.riding.is_some() {
                self.events.push(Event::RideBoost);
            }
        }
    }

    /// 壊すのを断った: 本当のブロックを送り直す
    fn refuse_break(&mut self, shared: &Shared, pos: [i32; 3]) {
        super::anticheat::blocks::blog(self, "送り直し(refuse_break)", pos, format_args!(""));
        if let Some(w) = shared.world() {
            let b = w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            // 壊したと予測した表示が同じ内容の更新で直らないことがあるので、ブロックが残っているときはいったん空気を送ってから本物を送る
            if b != shared.air {
                self.queue(pk::update_block(pos, shared.air));
            }
            self.queue(pk::update_block(pos, b));
        }
        // 別のブロックを壊している最中なら、その追跡は止めない（素早く次々壊すとき、前の所の送り直しで今の所が止まっていた）
        if self.body.breaking.is_some_and(|b| b.0 == pos) {
            if let Some((old, _, _)) = self.body.breaking.take() {
                self.events.push(Event::Crack(old, false));
            }
        }
        super::anticheat::blocks::stop_at(self, pos);
    }

    /// 置く・触るのを断った: 2 か所のブロックと手の物を送り直す
    fn refuse_use(&mut self, shared: &Shared, pos: [i32; 3], face: u8) {
        if let Some(w) = shared.world() {
            for p in super::blocks::revert_use_cells(pos, face) {
                let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                self.queue(pk::update_block(p, b));
            }
        }
        let slot = self.inv.held_slot as usize;
        self.resend_slot(slot);
    }

    /// 手に持つ枠を替える（MobEquipment が届いた・その枠で使う取引が先に届いた）
    pub(crate) fn select_hand(&mut self, slot: u8, shared: &Shared) {
        let prev = std::mem::replace(&mut self.inv.held_slot, slot);
        crate::script::events::slot_changed(self, shared, prev, slot);
        if prev != slot {
            self.events.push(Event::Hand(prev, slot));
        }
        self.events.push(Event::Equipment);
    }

    /// 殴る取引の物が、いま持っている物と違った数を記録に出す（2・4・8… 件目と 50 件ごと）。
    /// BDS 1.26.70.3 は、物が違えばその殴りを通さない（12/24・bp/KaroSlotS）。こちらはサーバーの手の物で当てている。
    /// 本番でどれくらいあるかを見てから、合わせるかを決める
    fn count_other_hand(&self, slot: i32, held: &pk::HeldItem) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let mine = self.inv.held().map_or(0, |x| x.id);
        if held.network_id != mine {
            let n = N.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_power_of_two() || n % 50 == 0 {
                eprintln!("殴る: 手の物が違う {n} 件目（{}: クライアント 枠{slot} {} / サーバー 枠{} {mine}）", self.identity.display_name, held.network_id, self.inv.held_slot);
            }
        }
    }

    /// 使う取引（ブロックへ・何もない所へ）は、持ち替えの知らせ（MobEquipment）より先に届くことがある。取引に書かれた枠（HotBarSlot）の物が
    /// 客の言う物と同じなら、その枠の物で使う（BDS 1.26.70.3 の実測 12/24・bp/KaroSlotS: 知らせる前でも、その枠の土が置かれ、雪玉が飛ぶ。
    /// 枠と物が合わなければ断る）。前はいまの枠の物と比べて「持っていない物」と断っていて、素早く持ち替えて置くと 1 回目が消えた。
    /// 知らせはすぐあとに来るので、ここで先に替えておく
    fn hand_of_use(&mut self, u: &pk::UseItem, shared: &Shared) {
        if matches!(u.action, 0 | 1) && (0..9).contains(&u.hotbar) && u.hotbar as u8 != self.inv.held_slot {
            let there = self.inv.main.get(u.hotbar as usize).and_then(|x| x.as_ref()).map_or(0, |x| x.id);
            if there == u.held.network_id {
                self.select_hand(u.hotbar as u8, shared);
            }
        }
    }

    pub(crate) fn use_item(&mut self, u: pk::UseItem, via: UseVia, shared: &Shared) {
        match u.action {
            // 0 = ブロックをクリック（触る・置く。src/game/blocks で処理）
            0 => {
                if u.face > 5 {
                    return;
                }
                let quiet = u.quiet();
                // 同じクリックが 2 回届いても 1 度だけ: InventoryTransaction と PlayerAuthInput の両方で来た物と、体の位置まで同じ物
                // （客が 1 回のクリックを 2 回送ることがある。PocketMine-MP の handleUseItemTransaction も同じ物を捨てている）。
                // 当てた所が違えば別のクリック。前はマスと面だけで数えていて、草や雪の層を置き換えた土の上へ次の tick に続けて置いた分
                // （クリックするマスと面が同じ・高さが違う）が、通信のゆらぎで同じ tick に届くと黙って捨てられ、客の画面にだけ残っていた
                // （12/24 Earth の記録: 直後にその上へ置こうとして「空気への設置」で断られる）。
                // 押しっぱなしの、客も失敗と見た使用（quiet）と、すぐあとの成功は別（通信が詰まって同じ tick に届くと、成功のほうを捨てていた）
                let key = (self.tick, u.pos, u.face, quiet, u.click.map(f32::to_bits));
                let from = (via, u.player_pos.map(f32::to_bits));
                if self.last_use.0 == key && (self.last_use.1 .0 != via || self.last_use.1 .1 == from.1) {
                    return;
                }
                self.last_use = (key, from);
                // チート対策: 届く距離・空気への設置・壁越し（src/game/anticheat/blocks.rs）
                if !super::anticheat::blocks::may_use_on(self, shared, u.pos, u.face, u.click) {
                    self.refuse_use(shared, u.pos, u.face);
                    return;
                }
                let slot = self.inv.held_slot;
                let server = self.inv.held().cloned();
                // 白紙の地図・花火は blocks/mod.rs の use_on で扱う（触れるブロックなら先に触る。BDS 1.26.70.3）
                let (held, slot) = match server {
                    Some(h) if h.id == u.held.network_id => (Some(h), (self.game_mode != 1).then_some(slot)),
                    None if u.held.network_id == 0 => (None, None),
                    // クリエイティブはクライアントの持つ物で置ける
                    _ if self.game_mode == 1 => {
                        let h = (u.held.network_id != 0).then(|| super::items::Stack { id: u.held.network_id, meta: u.held.meta, count: 1, block_rid: u.held.block_rid, nbt: None, stack_id: 0 });
                        (h, None)
                    }
                    _ => {
                        eprintln!("置く: {} の手の物が合わない（クライアント 枠{} {} / サーバー 枠{} {:?}）", self.identity.display_name, u.hotbar, u.held.network_id, self.inv.held_slot, self.inv.held().map(|h| h.id));
                        let sv = self.inv.held().map(|h| h.id);
                        // 空の手と言ってきただけ（サーバーが手の物を変えた直後のずれ）は得をしないので記録しない
                        if u.held.network_id != 0 {
                            super::anticheat::items::report_not_held(self, u.held.network_id, sv);
                        }
                        self.resend_slot(slot as usize);
                        (None, None)
                    }
                };
                self.events.push(Event::Block(super::blocks::BlockEv::UseOn { pos: u.pos, face: u.face, click: u.click, held, slot, first: u.trigger != 2, quiet, at: u.player_pos.iter().all(|v| v.is_finite()).then_some(u.player_pos) }));
            }
            // 3 = 突く（UseAsAttack。槍で突くとクライアントが送る。ランジは spear.rs）
            3 => super::spear::use_as_attack(self, shared),
            // 2 = 壊す
            2 => {
                if !self.creative_weapon(shared) && super::anticheat::blocks::may_break(self, shared, u.pos, 2) {
                    self.events.push(Event::Break(u.pos));
                } else {
                    self.refuse_break(shared, u.pos);
                }
            }
            _ => {}
        }
    }

    /// ItemStackRequest を通す（統合版の要求・Java の窓の操作から作った要求。java/station.rs）。
    /// 作業ブロックの文脈・使ったレベル・経験値・金床の傷み・取引・出来事まで、統合版と同じに処理する。
    pub fn run_requests(&mut self, reqs: &[super::inventory::Request], shared: &Shared) {
            // チート対策: クリエイティブでない人のクリエイティブの取り出し・消す（断るのは inventory.rs）
            if self.game_mode != 1 {
                for a in reqs.iter().flat_map(|q| q.actions.iter()) {
                    match a {
                        super::inventory::Action::CraftCreative { creative, .. } => super::anticheat::items::report_creative(self, &format!("クリエイティブの {creative} を取り出す")),
                        super::inventory::Action::Destroy { .. } => super::anticheat::items::report_creative(self, "物を消す"),
                        _ => {}
                    }
                }
            }
        // karo の containerItemMove（担当 B。src/script/kevents_cont.rs）: 止めた要求は除いて処理し、あとで失敗を返す
        let kmv = crate::script::kevents_cont::moves_before(self, shared, reqs);
        let kept = kmv.as_ref().and_then(|m| m.kept(reqs));
        let reqs = kept.as_deref().unwrap_or(reqs);
        let held_before = self.inv.held().cloned();
        let worn_before = self.worn();
        let opened_before = self.inv.opened.clone();
        // 作業ブロック（金床・エンチャントテーブル・砥石・鍛冶台・機織り機）の文脈
        let mut kind = self.container.map(|c| c.ty).unwrap_or(0);
        // ビーコン: 選べない効果（段が足りない）の支払いは断る（kind を外すと要求が通らない）
        if kind == super::inventory::station::BEACON {
            let pos = self.container.map(|c| c.pos).unwrap_or([0, -1000, 0]);
            let bad = reqs.iter().flat_map(|q| q.actions.iter()).any(|a| matches!(a, super::inventory::Action::BeaconPayment { primary, .. } if !super::beacon::can_pay(shared, pos, *primary)));
            if bad {
                kind = 0;
            }
        }
        let ench_before = self.inv.get(super::inventory::Inv::Ui, super::inventory::ui_slot::ENCHANTING_INPUT).cloned();
        let mut st = super::inventory::StationCtx { kind, level: self.body.level().0, enchant: self.enchant_offer.clone(), ..Default::default() };
        // karo だけのイベント（E: 取引・エンチャント・金床・砥石・作業台・かまど・落とす）。購読が無ければ None
        st.kev = crate::script::kevents_work::req_ctx(self, shared);
        // ==== F: 地図（jfx） ここから ====
        st.map_who = crate::script::kevents_maps::who(self, shared);
        // ==== F ここまで ====
        let (resp, dropped, traded) = self.inv.handle_at(&reqs, &shared.tables, self.game_mode == 1, &mut st, self.trading.as_ref());
        self.queue(resp);
        if let Some(m) = kmv {
            crate::script::kevents_cont::moves_after(self, m);
        }
        // before で出来上がりを書き換えた: ItemStackResponse は種類を運ばないので丸ごと送り直す
        let resync = std::mem::take(&mut self.inv.resync);
        if std::mem::take(&mut self.inv.rejected) || resync || st.kev.as_ref().is_some_and(|k| k.resync) {
            // 番号が合わなかった場所は、いったん空を送る（同じ物のままだとクライアントが番号を直さない）
            let stale = std::mem::take(&mut *self.inv.stale.borrow_mut());
            self.blank_slots(&stale, shared);
            self.send_inventory(shared);
        }
        self.inv.stale.borrow_mut().clear();
        if !st.cursor.is_empty() {
            crate::script::events::cursor(self, shared, &st.cursor);
        }
        if !st.crafted.is_empty() {
            crate::script::events::crafted(self, shared, &st.crafted, self.container.map(|c| c.pos));
        }
        if st.levels_used > 0 {
            self.add_levels(-st.levels_used);
        }
        if st.xp_out > 0 {
            self.add_experience(st.xp_out);
        }
        if st.enchanted {
            self.body.enchant_seed = super::items::Rng::new().range(1, i32::MAX - 1) as u32;
        }
        if let (Some((p1, p2)), Some(c)) = (st.beacon, self.container) {
            self.events.push(Event::BeaconPay(c.pos, p1, p2));
        }
        if st.anvil_used {
            self.events.push(Event::Block(super::blocks::BlockEv::AnvilUsed));
        }
        if kind == super::inventory::station::ENCHANTMENT && (st.enchanted || self.inv.get(super::inventory::Inv::Ui, super::inventory::ui_slot::ENCHANTING_INPUT) != ench_before.as_ref()) {
            self.send_enchant_options(shared);
        }
        // 取引の要求（netId は NET_ID_BASE から）を断ったときも、画面を送り直す（traded が空）
        let trade_req = reqs.iter().flat_map(|q| q.actions.iter()).any(|a| matches!(a, super::inventory::Action::CraftRecipe { recipe, .. } | super::inventory::Action::AutoCraft { recipe, .. } if *recipe >= super::mobs::trade::NET_ID_BASE));
        if !traded.is_empty() || trade_req {
            if let Some(t) = &mut self.trading {
                if traded.is_empty() {
                    eprintln!("取引: {} の取引の要求が通らなかった。画面を送り直す", self.identity.display_name);
                }
                // 画面の回数はここで進める（村人の回数は Event::Traded で進む。それまでに来た次の要求も、今の回数で確かめる）
                for &(i, n) in &traded {
                    if let Some((_, o)) = t.offers.iter_mut().find(|(k, _)| *k == i) {
                        o.uses += n as i32;
                    }
                }
                // 続けて通った取引（Java のシフトクリック）は 1 回にまとめる。声と画面の送り直しも 1 回（統合版でまとめて買ったときと同じ）
                match self.events.last_mut() {
                    Some(Event::Traded(v, done)) if *v == t.villager && !done.is_empty() && !traded.is_empty() => done.extend(traded),
                    _ => self.events.push(Event::Traded(t.villager, traded)),
                }
            }
        }
        if self.entity_inv.is_some() && self.inv.opened != opened_before {
            self.events.push(Event::EntityInv(false));
        }
        if self.container.is_some() && self.inv.opened != opened_before {
            self.events.push(Event::Block(super::blocks::BlockEv::ContainerChanged));
        }
        if !dropped.is_empty() {
            self.events.push(Event::Drop(dropped));
        }
        if self.inv.held().cloned() != held_before || self.worn() != worn_before {
            self.events.push(Event::Equipment);
        }
        // 画面で着た音（シフトクリック・ホットバーとの入れ替え・カーソルから置く、の全部が要求で来る）
        self.equip_sounds(&worn_before, &shared.tables);
    }

    /// StartGame のあと、BDS と同じ順で送るもの（bds/spawn-sequence.txt）。
    fn send_after_start_game(&mut self, shared: &Shared) {
        use crate::data::bds_packet;
        let c = &shared.config;
        // SyncActorProperty（property を持つモブの種類ごと。BDS は StartGame と ItemRegistry の間に送る）
        for p in super::addon::sync_property_packets() {
            crate::proto::batch::append(&mut self.out, &p);
        }
        crate::proto::batch::append(&mut self.out, &shared.item_registry);
        let sp = [self.position[0] as i32, (self.position[1] - 1.62) as i32, self.position[2] as i32];
        self.queue(pk::set_spawn_position(1, sp, 0, sp));
        self.queue(pk::set_difficulty(shared.body.difficulty() as u32));
        // 時刻（StartGame の Time ではクライアントの空が合わず、次の時刻合わせ（10 秒ごと）まで朝に見えていた。12/7 実機）
        self.queue(pk::set_time(shared.time.load(Ordering::Relaxed) as i32));
        self.queue(pk::set_commands_enabled(true));
        self.queue(pk::update_adventure_settings(false, false, c.disable_player_interaction, true, true));
        self.send_abilities();
        self.queue(shared.body.gamerules.packet()); // GameRulesChanged（BDS と同じく入るときに 1 回、今の値で）
        for p in shared.ws.weather.lock().unwrap().packets() {
            self.queue(p);
        }
        self.queue(super::bp::biome::packet()); // BiomeDefinitionList（独自バイオームを足したもの）
        self.send_abilities(); // BDS は PlayerList のあとにもう 1 回送る（12/8 ロビーの比べ）
        self.queue(super::addon::actor_identifiers_packet()); // AvailableActorIdentifiers（独自モブを足したもの）
        self.queue(bds_packet(160)); // PlayerFog
        self.queue(super::bp::camera::packet()); // CameraPresets（行動パックの cameras/presets を足したもの）
        self.queue(bds_packet(320)); // CameraAimAssistPresets
        self.queue(bds_packet(338)); // CameraSpline
        self.queue(super::survival::all_attributes(self));
        crate::proto::batch::append(&mut self.out, &shared.creative_content);
        self.queue(bds_packet(302)); // TrimData
        self.send_inventory(shared);
        self.queue(pk::player_hot_bar(self.inv.held_slot as u32, 0, true));
        // CraftingData（行動パックがあれば番号を付け替えたもの）。12/13 運営の指定で、入り終わってから送る（読み込み画面を短くする。
        // 入った直後の少しの間はレシピ本が空）。KARO_RECIPES_EARLY=1 なら前と同じく BDS の順でここで送る
        if recipes_early() {
            self.queue(super::addon::crafting_packet());
        }
        self.send_commands(super::cmd_extra::cheats(c));
    }

    /// 入口に預ける引き継ぎ（入っている人だけ）。
    pub fn stash(&self, shared: &Shared) -> Option<crate::gate::Stash> {
        (self.state == State::InGame && !self.login_raw.is_empty()).then(|| crate::gate::Stash {
            compression: self.codec.compression_enabled,
            threshold: self.codec.threshold as u32,
            runtime_id: self.runtime_id,
            uuid: self.uuid,
            chunk_radius: self.chunk_radius,
            login: self.login_raw.clone(),
            transport_key: self.transport_key.clone(),
            catalog: shared.catalog,
            proto: self.codec.proto,
            moved: false,
            dim: self.dim,
            blob_cache: self.blob_cache,
            closed: Some(self.closed.clone()),
            going: self.going(),
        })
    }

    /// 本体が入れ替わる間も自分で動き続けている人（Stash::going）
    fn going(&self) -> Option<crate::gate::Going> {
        if self.dead || self.body.riding.is_some() || self.body.sleeping.is_some() || self.block_seat.is_some() || self.dim_changing.is_some() {
            return None;
        }
        let step = super::anticheat::movement::going(self)?;
        let (cx, cz) = ((self.position[0].floor() as i32) >> 4, (self.position[2].floor() as i32) >> 4);
        let r = self.chunk_radius.clamp(0, 255);
        // いちばん近い、まだ届けていないチャンクの手前まで（足もとも届いていなければ None）
        let lack = (-r..=r).flat_map(|x| (-r..=r).map(move |z| (x, z))).filter(|&(x, z)| self.chunk_waiting(cx + x, cz + z)).map(|(x, z)| x * x + z * z).min().unwrap_or(i32::MAX);
        (0..=r).rev().find(|n| n * n < lack).map(|n| crate::gate::Going {
            step,
            had: n as u8,
            pose: self.body.gliding as u8 | (self.body.swimming as u8) << 1 | (self.body.crawling as u8) << 2 | (self.body.sprinting as u8) << 3,
        })
    }

    /// 前の本体から引き継ぐ。クライアントは StartGame を済ませているので、それ以外を送り直す。
    pub fn resume(st: crate::gate::Stash, shared: &Shared) -> Option<Self> {
        // 本人の確認は前の本体で済んでいる（引き継ぎは本体が自分で預けたもの）
        let (ident, client) = match login::parse(&st.login, None) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("引き継ぎ: ログインを読み直せない: {e}");
                return None;
            }
        };
        let mut s = Session::new(st.runtime_id, shared.spawn);
        s.codec.compression_enabled = st.compression;
        s.codec.threshold = st.threshold as usize;
        s.codec.proto = st.proto;
        // アイテム・ブロックの一覧が変わった（StartGame でしか送れない）→ 入り直してもらう
        if st.catalog != 0 && st.catalog != shared.catalog {
            eprintln!("引き継ぎ: {} はアイテム・ブロックの一覧が変わったので入り直してもらう", ident.display_name);
            s.state = State::InGame;
            match std::env::var("KARO_TRANSFER").ok().and_then(|a| a.rsplit_once(':').map(|(h, p)| (h.to_string(), p.parse::<u16>().unwrap_or(19132)))) {
                Some((host, port)) => s.queue(pk::transfer(&host, port)),
                None => s.queue(pk::disconnect(0, lang_text(&client.language_code, "サーバーを更新しました。もう一度入ってください", "The server was updated. Please join again"))),
            }
            s.close_reason = Some("一覧が変わった".into());
            s.state = State::Closed;
            return Some(s);
        }
        s.transport_key = st.transport_key.clone();
        s.chunk_radius = st.chunk_radius;
        s.blob_cache = st.blob_cache && super::blobcache::enabled();
        s.login_raw = st.login;
        s.uuid = st.uuid;
        s.permission = shared.config.permission_of(&ident.xuid);
        s.game_mode = shared.config.gamemode;
        s.identity = ident;
        s.load_data(shared);
        if s.data_unreadable {
            s.queue(pk::disconnect(0, lang_text(&client.language_code, "プレイヤーのデータを読めませんでした。データを守るため入れません。運営に連絡してください", "Your player data could not be read. To protect it you cannot join. Please contact the staff")));
            s.close_reason = Some("プレイヤーのデータを読めない".into());
            s.state = State::Closed;
            return Some(s);
        }
        s.skin = login::skin_from_client_data(&client.raw);
        s.list_pk = std::sync::OnceLock::new();
        s.client = client;
        s.state = State::InGame;
        s.spawn_sent = true;
        s.resumed = true;
        s.counted = true;
        shared.online.fetch_add(1, Ordering::SeqCst);
        // 入口を通して入った人の番号（moving::PLAYER_BASE 以上）は、エンティティの番号と別の範囲
        if st.runtime_id < super::moving::PLAYER_BASE {
            shared.bump_entity_id(st.runtime_id);
        }
        s.answer_closed(st.closed.clone(), st.moved);
        // 送り直す: ゲームモード・権限・難しさ・時刻・天気・体の値・持ち物・コマンド・位置・チャンク
        s.queue(pk::set_player_game_type(s.game_mode));
        s.send_abilities();
        s.queue(pk::set_difficulty(shared.body.difficulty() as u32));
        s.queue(pk::set_time(shared.time.load(Ordering::Relaxed) as i32));
        for p in shared.ws.weather.lock().unwrap().packets() {
            s.queue(p);
        }
        s.queue(super::survival::all_attributes(&s));
        // 前の本体が付けた番号を覚えたままのクライアントに、この本体の番号を取り直させる: 全部の窓を「空 → 本物」で送る。
        // クライアントは「同じ物」の InventoryContent では枠の番号を書き換えない（持ち物本体も同じ。12/16 22:01 Earth の入れ替えの直後:
        // 「番号が合わない Main/3: クライアント 87 サーバー 5」が続いた = クライアントは前の本体の番号のまま）。手で着た防具は legacy の
        // 番号で覚えていて、その表もこの本体には無い。PocketMine-MP（InventoryManager）も持ち物の同期は「空 → 本物」で送っている
        s.resync_inventory(shared);
        s.queue(pk::player_hot_bar(s.inv.held_slot as u32, 0, true));
        s.send_commands(super::cmd_extra::cheats(&shared.config));
        let pos = s.position;
        if st.moved {
            // 別のワールドから移ってきた: ワールドごとに違う物も送り直す（前のワールドの物は元の本体が消してある: moving.rs）
            s.moved_in = true;
            let sp = shared.spawn;
            let sp = [sp[0].floor() as i32, (sp[1] - 1.62).floor() as i32, sp[2].floor() as i32];
            s.queue(pk::set_spawn_position(1, sp, 0, sp));
            s.queue(shared.body.gamerules.packet());
            s.queue(pk::update_adventure_settings(false, false, shared.config.disable_player_interaction, true, true));
            s.queue(pk::set_actor_data_player_meta(s.runtime_id, 0, &s.body.meta()));
            // 効果は体の最初の tick（survival::tick_all の started）が送る
            // 暗転をのばす: 元の本体が暗くしてある。ここからチャンクが届くまで（1 tick 24 個で 1 秒ほど）暗いままにして、戻す
            s.queue(super::cmd_more::camera_fade_pk([0.0, 0.9, 0.6]));
        }
        let going = st.going.filter(|_| !st.moved);
        if st.moved && st.dim != s.dim {
            // 出る先の次元が違う: クライアントは前の次元にいるつもりなので ChangeDimension で変える（ここだけ読み込み画面が出る）
            let to = s.dim;
            s.dim = st.dim;
            s.change_dimension(shared, to, pos, false);
            s.events.clear();
        } else {
            // 入れ替えの間もクライアントは動き続けていて、その動きは順に届く（gate::Left と入口の取り置き）ので、位置は送らない。
            // 前は送っていて、歩いている人は入れ替えのたびに保存した所まで戻された
            if let Some(g) = going {
                s.place_quiet(pos);
                s.had = Some((((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4), g.had as i32));
                let on = |bit: u8| g.pose & bit != 0;
                (s.body.gliding, s.body.swimming, s.body.crawling, s.body.sprinting) = (on(1), on(2), on(4), on(8));
            } else {
                s.teleport(pos);
            }
            s.events.clear();
            s.send_chunks(shared);
        }
        // クライアントがこの位置へ来たと分かるまで、送られてくる位置（前の本体・前のワールドの位置のことがある）を受け入れない（12/19 #1601）
        super::anticheat::movement::await_resume(&mut s, going.map(|g| g.step));
        s.events.push(Event::Joined);
        // 別のサーバーから移ってきた・入れ替えで続きから: 入った人と同じく JOIN_GUARD_SECS 秒は傷を受けない（12/19 #1587）
        s.join_guard_until = Some(std::time::Instant::now() + std::time::Duration::from_secs_f32(super::players::JOIN_GUARD_SECS));
        eprintln!("引き継ぎ: {} を{}（位置 {:?}）", s.identity.display_name, if st.moved { "別のサーバーから受け取った" } else { "続きから" }, s.position);
        Some(s)
    }

/// 26.70 の左手と持ち替えるキー（BDS 26.70.3 で撮った 12/9）: 手の物が空か左手に置ける物（allow_off_hand）のときだけ
    /// 入れ替える。剣・土など左手に置けない物を持っていれば、左手が盾・空でも何もしない
    pub fn swap_offhand(&mut self, shared: &Shared) {
        use super::inventory::Inv;
        if self.dead || self.game_mode == 6 {
            return;
        }
        let t = &shared.tables;
        // バニラの左手に置ける物（ScriptAPI の setEquipment と同じ表。BDS 1.26.66 で撮った）か、allow_off_hand のアドオンの物
        // （12/12 資源4: 盾を手に持って F を押しても左手へ行かなかった。前はアドオンの表しか見ていなかった）
        let ok = |s: Option<&super::items::Stack>| s.is_none_or(|s| off_hand_ok(t.name(s.id)));
        let main = self.inv.held().cloned();
        let off = self.inv.get(Inv::Offhand, 0).cloned();
        // その枠に固定された物（minecraft:item_lock = 1、ScriptAPI の ItemLockMode.slot）は動かさない（12/12 資源4: F でロックを無視して動いた）
        let slot_locked = |s: Option<&super::items::Stack>| {
            s.and_then(|s| s.nbt.as_ref()).and_then(|n| n.get("minecraft:item_lock")).is_some_and(|v| matches!(v, crate::proto::nbt::Value::Byte(1) | crate::proto::nbt::Value::Int(1)))
        };
        if (main.is_none() && off.is_none()) || !ok(main.as_ref()) || slot_locked(main.as_ref()) || slot_locked(off.as_ref()) {
            return;
        }
        // 番号は付け直さない（BDS 26.70.3 は入れ替えた物の番号をそのまま使う。クライアントも同じ番号のまま入れ替えて
        // 次の要求でその番号を指すので、付け直すと左手・手の物を画面から動かせなくなる。12/12 資源4 の左手の盾）
        let h = self.inv.held_slot as usize;
        self.inv.main[h] = off;
        self.inv.offhand[0] = main;
        self.send_inventory(shared);
        self.events.push(Event::Equipment);
    }

    /// クリエイティブで剣・槍・トライデント・メイスなど壊せない物を持っているか（BDS と同じく壊さない。12/12 実機で剣で壊せていた。
    /// 壊す道は PlayerAuthInput のブロック操作・時間で壊す分・PlayerAction・InventoryTransaction の 4 つあるので全部で見る）
    pub fn creative_weapon(&self, shared: &Shared) -> bool {
        self.game_mode == 1 && self.inv.held().is_some_and(|h| super::addon_items::no_creative_break(shared.tables.name(h.id)))
    }

    /// pos の face の先が火（魂の火も）なら Break として消す（may_edit・届く距離は Break の側で見る）
    fn put_out_fire(&mut self, shared: &Shared, pos: [i32; 3], face: i32) {
        let d = match face {
            0 => [0, -1, 0],
            1 => [0, 1, 0],
            2 => [0, 0, -1],
            3 => [0, 0, 1],
            4 => [-1, 0, 0],
            5 => [1, 0, 0],
            _ => return,
        };
        let Some(w) = shared.world() else { return };
        // 面の先と、叩いた所そのもの（12/12 資源4: 何度叩いても消えない火があった）
        for q in [[pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]], pos] {
            let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            if matches!(shared.blocks.by_hash(r).map(|b| b.name.as_str()), Some("minecraft:fire" | "minecraft:soul_fire")) {
                self.events.push(Event::Break(q));
                return;
            }
        }
    }

    /// 持ち物に新しく入った物で解放するレシピを送る（UnlockedRecipes 型 2。BDS と同じ）
    pub fn check_recipe_unlocks(&mut self, shared: &Shared) {
        let t = &shared.tables;
        let mut new_items = vec![];
        // 持ち物（ホットバーと中）だけ。BDS は左手に盾を入れたときは解放せず、ホットバーへ移したときに解放した（12/12 gt-join ohe）
        for st in self.inv.main.iter().flatten() {
            if !st.is_empty() && self.recipe_items_seen.insert(st.id) {
                new_items.push(t.name(st.id).to_string());
            }
        }
        if new_items.is_empty() {
            return;
        }
        let got = super::recipe_unlock::unlock_for(t, new_items.into_iter(), &mut self.recipes_done);
        if !got.is_empty() {
            self.queue(crate::proto::packets_cmd::unlocked_recipes(2, &got));
        }
    }

    /// 全部の窓を「空 → 本物」で送り直す（クライアントに枠の番号ごと入れ直させる。クライアントは同じ物の更新では番号を書き換えない）。
    /// 窓ごとに、空のすぐあとへ本物を続ける（PocketMine-MP の同期と同じ並び）。全部の空を先に送ると、空と本物が別のまとまりに
    /// 分かれたとき、その間だけ装備が無いことになる（エリトラで飛んでいる最中の入れ替えなど）
    pub fn resync_inventory(&mut self, shared: &Shared) {
        use super::inventory::{inventory_content, window};
        let t = &shared.tables;
        let ps = [
            (window::INVENTORY, self.inv.main.len(), inventory_content(window::INVENTORY, &self.inv.main, t)),
            (window::OFFHAND, self.inv.offhand.len(), inventory_content(window::OFFHAND, &self.inv.offhand, t)),
            (window::ARMOUR, self.inv.armor.len(), inventory_content(window::ARMOUR, &self.inv.armor, t)),
            (window::UI, self.inv.ui.len(), inventory_content(window::UI, &self.inv.ui, t)),
        ];
        for (w, n, real) in ps {
            self.queue(inventory_content(w, &vec![None; n], t));
            self.queue(real);
        }
        // バンドルの中身も次の tick に送り直す
        self.inv.bundle_resend_all = true;
    }

    pub fn send_inventory(&mut self, shared: &Shared) {
        use super::inventory::{inventory_content, window};
        let t = &shared.tables;
        let ps = [
            inventory_content(window::INVENTORY, &self.inv.main, t),
            inventory_content(window::OFFHAND, &self.inv.offhand, t),
            inventory_content(window::ARMOUR, &self.inv.armor, t),
            inventory_content(window::UI, &self.inv.ui, t),
        ];
        for p in ps {
            self.queue(p);
        }
        // バンドルの中身も次の tick に送り直す
        self.inv.bundle_resend_all = true;
    }

    /// 持ち物の 1 か所をクライアントへ送り直す。
    pub fn resend_slot(&mut self, slot: usize) {
        self.pending_slots.push(slot);
    }

    /// プレイヤーのデータを読む（<ワールド>/players/<xuid>.dat、BDS の player_server_* と同じ形の LittleEndian NBT）。
    pub fn load_data(&mut self, shared: &Shared) {
        let Some(path) = self.data_path(shared) else { return };
        // まだ書いていない保存（抜けてすぐ入り直した人）があれば、その中身を使う（書き終わりは待たない）
        let got = match player_io::pending_data(&path) {
            Some(d) => Ok(d.as_ref().clone()),
            None => std::fs::read(&path),
        };
        let b = match got {
            Ok(b) => b,
            Err(_) => {
                // karo で初めて: BDS から取り込んだワールドなら BDS の記録（bds-players/）から始める
                let Some(world) = shared.players_dir.parent() else { return };
                let ss = self.client.raw["SelfSignedId"].as_str().unwrap_or("").to_string();
                let Some(b) = crate::world::bds_players::find(world, &[&self.identity.uuid, &ss]) else { return };
                eprintln!("{}: BDS のプレイヤーの記録から読む", self.identity.display_name);
                b
            }
        };
        let Ok(c) = crate::proto::nbt::read_compound(&mut Reader::new(&b), crate::proto::nbt::Enc::LittleEndian) else {
            // 空から始めない: 次の保存で読めない .dat を空の記録で上書きし、持ち物・エンダーチェスト・位置が消える
            // （12/13 Earth #1537: 18:31 の再起動で初参加あつかい・ロビーから・エンダーチェストが空）。写しを残して入れない
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let keep = path.with_extension(format!("dat.unreadable-{secs}"));
            let _ = std::fs::write(&keep, &b);
            eprintln!("プレイヤーのデータを読めない: {}（写し {}）。入れずに切る", path.display(), keep.display());
            self.data_unreadable = true;
            return;
        };
        self.bds_uid = c.int("UniqueID");
        self.bds_dynprops = c.compound("DynamicProperties").cloned();
        // KDS の .dat には無い → BDS の記録（bds-players/）から（取り込む前に KDS へ来ていた人の分。script の bds_merged で 1 回だけ使う）
        if self.bds_dynprops.is_none() {
            if let Some(world) = shared.players_dir.parent() {
                let ss = self.client.raw["SelfSignedId"].as_str().unwrap_or("").to_string();
                if let Some(b) = crate::world::bds_players::find(world, &[&self.identity.uuid, &ss]) {
                    if let Ok(bc) = crate::proto::nbt::read_compound(&mut Reader::new(&b), crate::proto::nbt::Enc::LittleEndian) {
                        self.bds_dynprops = bc.compound("DynamicProperties").cloned();
                    }
                }
            }
        }
        // いつも空から読む（同じ接続で 2 回読むことがある）
        self.inv = Default::default();
        self.extra = Default::default();
        self.inv.from_nbt(&c, &shared.tables);
        self.extra.from_nbt(&c);
        self.recipes_done = super::recipe_unlock::from_nbt(&c);
        if let Some(crate::proto::nbt::Value::List(_, p)) = c.get("Pos") {
            if let [crate::proto::nbt::Value::Float(x), crate::proto::nbt::Value::Float(y), crate::proto::nbt::Value::Float(z)] = p.as_slice() {
                // 壊れた位置（(-2147483648, …)・NaN など）で保存されていたら使わず、出現地点から（クライアントが読み込み中に落ちる。12/13 Earth）
                if super::world_state::sane_pos([*x, *y, *z]) {
                    self.position = [*x, *y, *z];
                    self.loaded = true;
                } else {
                    eprintln!("{}: 保存された位置 {:?} は使えないので出現地点から", self.identity.display_name, [*x, *y, *z]);
                }
            }
        }
        // 次元（ワールドがあるときだけ。平らな地面にはネザー・エンドが無い）
        let d = c.int("DimensionId").unwrap_or(0) as i32;
        self.dim = if self.loaded && !shared.worlds.is_empty() && super::dim::known(d) { d } else { 0 };
        // 独自の次元にいたが、その次元が今は登録されていない → 地上の出現地点から（位置は使わない）
        if d >= super::dim::CUSTOM_BASE && self.dim == 0 {
            self.position = super::world_state::spawn_point(shared.spawn, &shared.ws, None);
        }
        if let Some(crate::proto::nbt::Value::List(_, p)) = c.get("Rotation") {
            if let [crate::proto::nbt::Value::Float(yaw), crate::proto::nbt::Value::Float(pitch)] = p.as_slice() {
                self.yaw = *yaw;
                self.pitch = *pitch;
            }
        }
        super::survival::from_nbt(self, &c);
        if let Some(crate::proto::nbt::Value::List(_, l)) = c.get("Attributes") {
            for a in l {
                if let crate::proto::nbt::Value::Compound(a) = a {
                    if matches!(a.get("Name"), Some(crate::proto::nbt::Value::String(n)) if n == "minecraft:health") {
                        if let Some(crate::proto::nbt::Value::Float(v)) = a.get("Current") {
                            // 0 で保存されたもの（生きたまま体力 0 になっていた人）は満タンで戻す。体力増強の効果は survival::from_nbt で先に読んである
                            self.health = if *v <= 0.0 { self.body.max_health() } else { v.clamp(1.0, self.body.max_health()) };
                        }
                    }
                }
            }
        }
        if let Some(crate::proto::nbt::Value::Compound(a)) = c.get("abilities") {
            self.body.flying = a.int("flying").unwrap_or(0) != 0;
        }
        if !shared.config.force_gamemode {
            if let Some(g) = c.int("PlayerGameMode") {
                if matches!(g, 0 | 1 | 2 | 6) {
                    self.game_mode = g as i32;
                }
            }
        }
    }

    fn data_path(&self, shared: &Shared) -> Option<std::path::PathBuf> {
        let key = if !self.identity.xuid.is_empty() { self.identity.xuid.clone() } else { format!("name-{}", self.identity.display_name) };
        if key.contains(['/', '.', '\\']) || key.is_empty() {
            return None;
        }
        Some(shared.players_dir.join(format!("{key}.dat")))
    }

    /// プレイヤーのデータを書く。
    pub fn save_data(&self, shared: &Shared) {
        if self.state != State::InGame && self.state != State::Closed {
            return;
        }
        if self.data_unreadable || self.handed_over {
            return;
        }
        let Some(path) = self.data_path(shared) else { return };
        use crate::proto::nbt::{Compound, Value};
        let mut c = Compound::new();
        self.inv.to_nbt(&mut c, &shared.tables, &shared.blocks);
        // 壊れた位置は書かない。前に保存した位置を残す（無ければ書かない＝次は出現地点から）。
        // 12/13 Earth: (-2147483648, …) で保存され、入ろうとするとクライアントが読み込み中に落ちた
        let pos = if super::world_state::sane_pos(self.position) {
            Some(self.position)
        } else {
            let prev = std::fs::read(&path).ok().and_then(|b| crate::proto::nbt::read_compound(&mut Reader::new(&b), crate::proto::nbt::Enc::LittleEndian).ok()).and_then(|old| match old.get("Pos") {
                Some(Value::List(_, p)) => match p.as_slice() {
                    [Value::Float(x), Value::Float(y), Value::Float(z)] => Some([*x, *y, *z]).filter(|p| super::world_state::sane_pos(*p)),
                    _ => None,
                },
                _ => None,
            });
            eprintln!("{}: 位置 {:?} が壊れているので書かない（前の位置 {prev:?} を残す）", self.identity.display_name, self.position);
            prev
        };
        if let Some(pos) = pos {
            c.insert("Pos", Value::List(5, vec![Value::Float(pos[0]), Value::Float(pos[1]), Value::Float(pos[2])]));
        }
        c.insert("Rotation", Value::List(5, vec![Value::Float(self.yaw), Value::Float(self.pitch)]));
        c.insert("PlayerGameMode", Value::Int(self.game_mode));
        // 飛んでいるか（BDS と同じ abilities.flying。本体の入れ替えのあとも飛んだまま）
        c.insert("abilities", Value::Compound(Compound(vec![("flying".into(), Value::Byte(self.body.flying as i8))])));
        self.extra.to_nbt(&mut c);
        super::recipe_unlock::to_nbt(&self.recipes_done, &mut c);
        super::survival::to_nbt(self, &mut c);
        c.insert("DimensionId", Value::Int(self.dim));
        c.insert("identifier", Value::String("minecraft:player".into()));
        if let Some(u) = self.bds_uid {
            c.insert("UniqueID", Value::Long(u));
        }
        // ログインの identity（BDS の player_<MsaId|SelfSignedId>。karo-world export が BDS のプレイヤーへつなぐ）
        if !self.identity.uuid.is_empty() {
            c.insert("KaroIdentity", Value::String(self.identity.uuid.clone()));
        }
        // Xbox でない（オフラインの）BDS は player_<client data の SelfSignedId> で探す
        if let Some(ss) = self.client.raw["SelfSignedId"].as_str().filter(|v| !v.is_empty()) {
            c.insert("KaroSelfSignedId", Value::String(ss.to_string()));
        }
        let data = crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &c);
        // 書くのは別のスレッド（1 分ごとの全員の保存で本体が止まらないように）。順番は頼んだ順
        player_io::write(shared.players_dir.clone(), path, data);
    }

    /// 動かされた位置を受け取った（チート対策の戻し・テレポートのあとの最初の入力）: ここからの高さの差を落ちた分に数えない。
    /// 前は戻した位置（高い所）からクライアントの位置まで 1 tick で「落ちた」ことになり、戻されるたびに落下の高さが増えた
    pub(crate) fn fall_rebase(&mut self, eye_y: f32) {
        self.last_y = eye_y;
    }

    /// 落下の高さを数え、着地したらダメージ（dragonfly の updateFallState と同じ考え）。
    pub(crate) fn update_fall(&mut self, shared: &Shared) {
        let y = self.position[1];
        let dy = if self.last_y.is_nan() { 0.0 } else { y - self.last_y };
        self.last_y = y;
        let prev_xz = std::mem::replace(&mut self.last_xz, [self.position[0], self.position[2]]);
        if self.dim_changing.is_some() {
            self.fall_distance = 0.0;
            return;
        }
        if matches!(self.game_mode, 1 | 6) {
            self.fall_distance = 0.0;
            return;
        }
        let Some(w) = shared.world() else { return };
        // この中で読んだブロックは覚えておく（同じ位置を何度もワールドのロックを取って読まない。ブロックを変えるのは本体スレッドだけなので、この間に変わらない）
        let mut seen: [([i32; 3], u32); 10] = [([0; 3], 0); 10];
        let mut n_seen = 0usize;
        let mut block = |p: [i32; 3]| -> u32 {
            if let Some(x) = seen[..n_seen].iter().find(|x| x.0 == p) {
                return x.1;
            }
            let h = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            if n_seen < seen.len() {
                seen[n_seen] = (p, h);
                n_seen += 1;
            }
            h
        };
        let name = |h: u32| shared.blocks.by_hash(h).map(|b| b.name.as_str()).unwrap_or("");
        let feet = y - 1.62;
        let (fx, fz) = (self.position[0].floor() as i32, self.position[2].floor() as i32);
        // 水・溶岩・はしご・つた・クモの巣などに入ったら数え直し（名前で決まるので、当たる状態の表を 1 回だけ作って引く）
        for by in [feet.floor() as i32, (feet + 1.0).floor() as i32] {
            let at = [fx, by, fz];
            if fall_reset_blocks(shared).contains(&block(at)) {
                self.fall_distance = 0.0;
                return;
            }
            // 水を含んだブロック（下付きハーフ・階段・チェスト等）は 2 層目が水。そのマスに足が入れば水の中（前は 1 層目しか見ず、
            // 水を含めた下付きハーフに落ちると落下の傷を受けた）
            let l1 = w.layers_at(at, &shared.blocks, shared.air, shared.fallback_block).map_or(shared.air, |l| l.1);
            if l1 != shared.air && fall_reset_blocks(shared).contains(&l1) {
                self.fall_distance = 0.0;
                return;
            }
        }
        // クモの巣は体の箱（幅 0.6・高さ 1.8）が少しでもかかれば数え直す（Java の WebBlock.entityInside → makeStuckInBlock と同じ。
        // 前は体の真ん中の列だけ見ていて、巣の端に引っかかってから着地すると落下の傷を受けた 12/14 運営の報告。BDS は bot の落下を
        // 受け付けないので測れていない）
        {
            let (px, pz) = (self.position[0], self.position[2]);
            let (x0, x1) = ((px - 0.3).floor() as i32, (px + 0.3 - 1e-4).floor() as i32);
            let (z0, z1) = ((pz - 0.3).floor() as i32, (pz + 0.3 - 1e-4).floor() as i32);
            let (y0, y1) = (feet.floor() as i32, (feet + 1.8 - 1e-4).floor() as i32);
            for bx in x0..=x1 {
                for bz in z0..=z1 {
                    if bx == fx && bz == fz {
                        continue;
                    }
                    for by in y0..=y1 {
                        if name(block([bx, by, bz])) == "minecraft:web" {
                            self.fall_distance = 0.0;
                            return;
                        }
                    }
                }
            }
        }
        // はちみつブロックの横をすべり落ちている（体の横 1/16 以内に、はちみつブロックの側面）: 落ちた距離は数え直し
        // （Java の HoneyBlock.doSlideMovement。12/12 資源4: すべって減速してから着地しても落下ダメージを受けた）
        if dy < 0.0 {
            let fy = feet.floor() as i32;
            let (px, pz) = (self.position[0], self.position[2]);
            let near = |bx: i32, bz: i32| {
                let dx = if px < bx as f32 { bx as f32 - px } else if px > (bx + 1) as f32 { px - (bx + 1) as f32 } else { 0.0 };
                let dz = if pz < bz as f32 { bz as f32 - pz } else if pz > (bz + 1) as f32 { pz - (bz + 1) as f32 } else { 0.0 };
                dx.max(dz) <= 0.3 + 1.0 / 16.0
            };
            for (ox, oz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                for by in [fy, (feet + 1.0).floor() as i32] {
                    let (bx, bz) = (fx + ox, fz + oz);
                    if near(bx, bz) && name(block([bx, by, bz])) == "minecraft:honey_block" {
                        self.fall_distance = 0.0;
                        return;
                    }
                }
            }
        }
        // 足元に立てる面があるか（体の幅 0.6 の下にある箱の上面）
        // 前の入力の足の高さ。この tick の間に面を通り抜けた（降りながら面の少し下で受け取った）ときも着地とみなす
        // （階段を勢いよく降りると 1 tick で 0.4〜0.5 落ちる。着地の tick の足が面から 0.06 を超えてずれると、段ごとに数え直されず
        // 落ちた高さが積み上がって、降りきったところで大きな傷を受けた）
        let prev_feet = feet - dy;
        let by_lo = (feet - 0.05).floor() as i32;
        let by_hi = (if dy < 0.0 { ((prev_feet + 0.06).floor() as i32).min(feet.floor() as i32 + 1) } else { feet.floor() as i32 }).max(feet.floor() as i32);
        let mut stand = |px: f32, pz: f32| {
            for x in [(px - 0.3).floor() as i32, (px + 0.3).floor() as i32] {
                for z in [(pz - 0.3).floor() as i32, (pz + 0.3).floor() as i32] {
                    for by in by_lo..=by_hi {
                        let h = block([x, by, z]);
                        for b in crate::game::mobs::physics::shape_with(shared, &mut block, [x, by, z], h) {
                            let top = by as f32 + b[4];
                            let overlap = px + 0.3 > x as f32 + b[0] && px - 0.3 < x as f32 + b[3] && pz + 0.3 > z as f32 + b[2] && pz - 0.3 < z as f32 + b[5];
                            let crossed = dy < 0.0 && top > feet && top - feet <= 0.6 && top <= prev_feet + 0.06;
                            if overlap && ((feet - top).abs() < 0.06 || crossed) {
                                return Some((h, [x, by, z]));
                            }
                        }
                    }
                }
            }
            None
        };
        let mut ground = stand(self.position[0], self.position[2]);
        // クライアントは 1 tick の中で先に縦・あとで横へ動く（Java の Entity.collide も縦が先）。段の端に下りた tick は、面に足が着いてから
        // 横へ進むので、送られてくる位置は「足の高さは面と同じ・x と z はもう面の外」になる。前は今の x・z の下しか見ず、この着地を
        // 見落として次の段まで落ちた高さが積み上がった（走って階段を下りるだけで 6 の傷。12/22 運営の報告）。落ちた tick は前の x・z の下も見る
        if ground.is_none() && dy < 0.0 && (self.position[0] - prev_xz[0]).abs() < 4.0 && (self.position[2] - prev_xz[1]).abs() < 4.0 {
            ground = stand(prev_xz[0], prev_xz[1]);
        }
        // 傷を軽くするブロックは、着いた面そのものではなく足の 0.2 下（体の真ん中の列。空気なら触れている列）。カーペット・薄い雪・トラップドアを
        // 敷いた干し草・スライム・ハチミツでも効き、体の真ん中が石なら端が干し草でも効かない（BDS 1.26.70.3・つないだ人 12/23: gt-ops/OpFl・OpFm2）。
        // 前は着いた面のブロックだけを見ていて、カーペットを敷くと効かなくなった（#1610）
        let mut soft = shared.air;
        let mut on_scaffold = false;
        if let (Some((h, at)), true) = (ground, self.fall_distance > 3.0) {
            let top = shared.tables.boxes(h, shared.air).iter().map(|b| at[1] as f32 + b[4]).filter(|t| *t <= feet + 0.6).fold(feet, f32::max);
            // 雪の層の箱は 1 段高い（落ちた物に合わせてある）ので、面の少し下で受け取ったときだけ面へ寄せる
            let foot = feet.max(top - 0.125);
            let under = (foot - 0.2).floor() as i32;
            soft = block([fx, under, fz]);
            if soft == shared.air {
                soft = block([at[0], under, at[2]]);
            }
            if soft == shared.air {
                soft = h;
            }
            let (px, pz) = (self.position[0], self.position[2]);
            let by = (foot - SCAFFOLD_REACH).floor() as i32;
            on_scaffold = [px - 0.3, px + 0.3].iter().any(|x| [pz - 0.3, pz + 0.3].iter().any(|z| name(block([x.floor() as i32, by, z.floor() as i32])) == "minecraft:scaffolding"));
        }
        match ground {
            Some((h, at)) => {
                // スクリプトの karo.afterEvents.playerLand（落ちていた時だけ）
                if self.fall_distance > 0.0 {
                    crate::script::kevents::land(self, shared, self.fall_distance, h, at);
                }
                // 畑に落ちた（踏み荒らすかは players.rs。落ちた高さ − 0.5 の確率）。エリトラで滑空したままの着地では踏み荒らさない
                // （BDS 1.26.70.3 の模擬プレイヤー: 角度 0〜45 度・下向き 0.15〜0.54 で 168 回とも耕地のまま。ただ落ちたときは 1.0 で 2 割・1.4 で 6 割・2.0 で全部。#1610）
                if self.fall_distance > 0.5 && !self.body.gliding && name(h) == "minecraft:farmland" {
                    self.events.push(Event::Trample(at, self.fall_distance));
                }
                // カメの卵: 落ちて着いたとき 1/3・乗っている間は 1 tick に 1/100 で 1 つ割れる。しゃがんでいれば割れない
                // （BDS 1.26.70.3 の模擬プレイヤー 12/24 bp/KaroMb2: 高さ 1・3 から 80 回落として着いたとき 37 回・そのあと 60 tick で 15 回、
                // しゃがんで乗ると 2400 tick に 1 回）
                if !self.body.sneaking && name(h) == "minecraft:turtle_egg" {
                    self.events.push(Event::Egg(at, self.fall_distance > 0.5));
                }
                // とがった鍾乳石・つららの先に落ちた: 落ちた高さ + 2.5 の 2 倍（Java の SpeleothemBlock.fallOn）
                if self.fall_distance > 0.5 && super::blocks::speleothem::is_spike(&shared.blocks, h) {
                    let boost = self.body.effects.level(super::effects::JUMP_BOOST) as f32;
                    let dmg = ((self.fall_distance + 2.5 - 3.0 - boost) * 2.0).ceil();
                    if dmg >= 1.0 {
                        super::survival::hurt(self, shared, dmg, super::survival::Source::new("death.attack.stalagmite", false, true, false));
                    }
                    self.fall_distance = 0.0;
                }
                // メイスの落下攻撃を受け取った直後の着地は落下の傷を受けない（BDS・Java: 落下攻撃で落ちた距離が 0 になる）
                let smashed = self.smash_fall.0 > 0.0 && self.tick <= self.smash_fall.1 + 2;
                if self.fall_distance > 3.0 && !smashed && !on_scaffold {
                    let n = name(soft);
                    // 割合は高さに掛けてから 3 を引く（BDS 1.26.70.3 の模擬プレイヤーと牛で測った 12/22: ハチミツ・ベッド 0.5、干し草 0.2）
                    let mul = if n == "minecraft:slime" && self.body.sneaking { 1.0 } else { super::mobs::land_block(shared, soft).0 };
                    // 跳躍の効果の分だけ減る（dragonfly の fall）
                    let boost = self.body.effects.level(super::effects::JUMP_BOOST) as f32;
                    let dmg = (self.fall_distance * mul - 3.0 - boost).ceil();
                    if dmg >= 1.0 {
                        super::survival::hurt(self, shared, dmg, super::survival::Source::fall());
                    }
                }
                self.fall_distance = 0.0;
                // 着地したらエリトラの飛行は終わり
                if self.body.gliding {
                    self.body.gliding = false;
                }
            }
            // 落下低速・浮遊の間は数えない（Java も落ちた距離を 0 にする）
            None if self.body.effects.has(super::effects::SLOW_FALLING) || self.body.effects.has(super::effects::LEVITATION) => self.fall_distance = 0.0,
            // エリトラで飛んでいる間は、速く落ちていない（1 tick に 0.5 未満）なら 1 に戻す（dragonfly・Java の fallDistance = 1）
            None if self.body.gliding && dy >= -0.5 => self.fall_distance = 1.0,
            None if dy < 0.0 => self.fall_distance -= dy,
            None => self.fall_distance = 0.0,
        }
    }

    /// ダメージを受ける（死因は翻訳キー。防具では減らない）。
    pub fn hurt(&mut self, shared: &Shared, dmg: f32, cause: &'static str) {
        super::survival::hurt(self, shared, dmg, super::survival::Source::new(cause, false, true, false));
    }

    /// 落ちている途中か（クリティカルの判定）。
    /// 入った直後の読み込み画面が開いている（傷を受けない・殴れない）
    pub fn join_loading(&self) -> bool {
        self.join_loading.is_some_and(|t| self.tick < t)
    }

    pub fn falling(&self) -> bool {
        self.fall_distance > 0.0
    }

    /// 落ちた高さ（肩のオウムが降りる。mobs/tame.rs）
    pub fn fall_distance(&self) -> f32 {
        self.fall_distance
    }

    pub fn reset_fall(&mut self) {
        self.fall_distance = 0.0;
        self.smash_fall = (0.0, 0);
    }

    /// 殴るのを受け取った: メイスを持って 1.5 以上落ちていれば、その高さを覚える（smash_fall）
    pub fn note_smash(&mut self, shared: &Shared) {
        if self.fall_distance >= 1.5 && !self.body.flying && self.inv.held().is_some_and(|h| shared.tables.name(h.id) == "minecraft:mace") {
            self.smash_fall = (self.fall_distance, self.tick);
        }
    }

    /// メイスの落下攻撃に使う落ちた高さ（殴るのを受け取った時の高さ。2 tick 以内なら）
    pub fn smash_fd(&self) -> f32 {
        if self.smash_fall.0 > 0.0 && self.tick <= self.smash_fall.1 + 2 {
            self.fall_distance.max(self.smash_fall.0)
        } else {
            self.fall_distance
        }
    }

    pub(crate) fn send_abilities(&mut self) {
        use pk::ability::*;
        let play = DOORS_AND_SWITCHES | OPEN_CONTAINERS | ATTACK_PLAYERS | ATTACK_MOBS;
        let mut values = match self.game_mode {
            1 => BUILD | MINE | play | MAY_FLY | INSTANT_BUILD | INVULNERABLE,
            // アドベンチャー: 建てる・壊すの印は立てる。掘れる・置けるかは実機がゲームモードと手の物の CanDestroy・CanPlaceOn で決める
            // （PocketMine-MP NetworkSession::syncAbilities は BUILD・MINE を spectator 以外すべて true）。外すと can_destroy の
            // ツルハシでも実機が掘り始めない（#1604 12/20 ダンジョンのマナ鉱石。サーバー側は may_edit と adventure_may_break で見る）
            2 => BUILD | MINE | play,
            // スペクテイター: 基本の層はサバイバルと同じで、上にスペクテイターの層（いつも飛んでいて、すり抜ける・飛べる は false）
            // を重ねる（BDS 1.26.70.3。前は基本の層に MAY_FLY を入れていて、ジャンプ 2 回で飛ぶのをやめ、少しずつ浮いた）
            _ => BUILD | MINE | play,
        };
        // 飛んでいたら飛んだまま（クリエイティブ ⇔ スペクテイターの切り替えで落とさない）
        match self.game_mode {
            1 if self.body.flying => values |= FLYING,
            1 => {}
            0 | 2 => self.body.flying = false,
            _ => self.body.flying = true,
        }
        self.body.spectator = self.game_mode == 6;
        match self.permission {
            // ビジター: 見るだけ（BDS と同じく建てる・壊す・扉・入れ物・攻撃ができない）
            Permission::Visitor => values &= !(BUILD | MINE | DOORS_AND_SWITCHES | OPEN_CONTAINERS | ATTACK_PLAYERS | ATTACK_MOBS),
            Permission::Member => {}
            Permission::Operator => values |= OPERATOR_COMMANDS | TELEPORT,
        }
        // アドオンが外した印（karo.abilities.set）。ゲームモードの値から外すだけなので、外すのをやめれば元に戻る
        values &= !(self.ability_deny & pk::ability::KARO_DENIABLE);
        let command_perm = if self.permission == Permission::Operator { crate::config::op_level() } else { 0 };
        let spec = (self.game_mode == 6).then_some(pk::SPECTATOR_LAYER_VALUES);
        self.queue(pk::update_abilities_spectator(self.runtime_id as i64, values, spec, self.permission as u8, command_perm));
    }

    /// アドオンが外した能力か（サーバー側の判定。pk::ability の印 1 つ）
    pub fn ability_denied(&self, bit: u32) -> bool {
        self.ability_deny & bit != 0
    }

    /// karo.abilities.set: 外す印を入れ替える。変わったときだけ UpdateAbilities を送る（true）
    pub fn set_ability_deny(&mut self, deny: u32) -> bool {
        let deny = deny & pk::ability::KARO_DENIABLE;
        if deny == self.ability_deny {
            return false;
        }
        self.ability_deny = deny;
        self.send_abilities();
        true
    }

    pub fn set_permission(&mut self, p: Permission, allow_cheats: bool) {
        self.permission = p;
        self.send_abilities();
        self.send_commands(allow_cheats);
    }

    /// コマンドの一覧（AvailableCommands）を送る。一覧には全員分の候補が入っているので、この人だけの候補を後から重ねる
    pub fn send_commands(&mut self, allow_cheats: bool) {
        self.queue(super::commands::packet_hiding(self.permission, allow_cheats, &self.cmd_hidden));
        for (n, v) in self.cmd_enums.clone() {
            self.queue(crate::proto::packets_cmd::update_soft_enum(&n, &v, 2));
        }
    }

    /// karo.commands.setEnum / resetEnum: この人だけの候補を入れ替える（None で全員と同じに戻す）。変えて送ったら true
    pub fn set_cmd_enum(&mut self, name: &str, values: Option<Vec<String>>) -> bool {
        if self.cmd_enums.get(name) == values.as_ref() {
            return false;
        }
        let show = match values {
            Some(v) => {
                self.cmd_enums.insert(name.to_string(), v.clone());
                v
            }
            None => {
                self.cmd_enums.remove(name);
                super::command_tree::custom_enum(name).unwrap_or_default()
            }
        };
        self.queue(crate::proto::packets_cmd::update_soft_enum(name, &show, 2));
        true
    }

    /// 死なずに生き返る（クリエイティブへの /kill）: 出現地点へ・体力を満たす・効果を消す
    pub fn respawn_now(&mut self, shared: &Shared) {
        self.dead = false;
        self.health = 20.0;
        self.body.reset();
        self.clear_ride_state();
        let (d, spawn) = super::sleep::respawn_target(self, shared);
        if self.dim != d {
            self.change_dimension(shared, d, spawn, true);
        }
        self.queue(super::survival::all_attributes(self));
        self.teleport(spawn);
    }

    /// 生き返るとき、死ぬ前の「乗っている・座っている・ピストンに押された」状態を残さない。
    /// ブロックの座席（見えない雲）に乗ったまま死ぬと body.riding・block_seat が残り、生き返ったあとも「乗っている」扱いで
    /// 入力の位置が座席に固定される・動きの検査が外れる・押し戻しが続く、の元になる（12/15 ベッドの復活で動けない報告）。
    /// 座席のパケット（SetActorLink 解除・RemoveActor）は block_seat_left で次の tick に配る
    pub(crate) fn clear_ride_state(&mut self) {
        if let Some(seat) = self.block_seat.take() {
            self.block_seat_left = true;
            if self.body.riding.is_some_and(|r| r.0 == seat.ent) {
                self.body.riding = None;
                self.body.riding_rot = None;
            }
        }
        self.seat_sneak_until = 0;
        self.shoved = None;
        self.push_line.clear();
    }

    pub fn set_game_mode(&mut self, mode: i32) {
        let Some(mode) = crate::script::events::gamemode_before(self, self.game_mode, mode) else { return };
        // 体力 0 のまま生きている（前の不具合の名残）ならクリエイティブにしたときに戻す
        if matches!(mode, 1 | 6) && self.health <= 0.0 && !self.dead {
            self.health = 20.0;
        }
        let from = self.game_mode;
        self.game_mode = mode;
        crate::script::events::gamemode_changed(self, from, mode);
        self.queue(pk::set_player_game_type(mode));
        self.send_abilities();
    }

    /// 自分を動かす（MovePlayer の mode 1 = reset）。
    pub fn teleport(&mut self, pos: [f32; 3]) {
        // 有限でない・世界の外は動かさない（12/13 Earth: (-2147483648, …) へ移してクライアントが落ちた）
        if !super::world_state::sane_pos(pos) {
            eprintln!("{}: 使えない位置 {pos:?} への移動を止めた", self.identity.display_name);
            return;
        }
        self.position = pos;
        // 移る前の所でピストンに押された記録は残さない（残すと、移った先でも押した先の高さ・横の位置に置かれる）
        self.shoved = None;
        self.push_line.clear();
        self.ac.mv.tp_sent = true;
        self.fall_distance = 0.0;
        self.last_y = pos[1];
        // ブロックに乗っていたら降りる（BDS 1.26.70.3 もテレポートで降りた。配るのは block_seat::tick）
        if self.block_seat.take().is_some() {
            self.block_seat_left = true;
        }
        self.queue(pk::move_player_mode(self.runtime_id, pos, self.pitch, self.yaw, self.yaw, 1, self.tick));
        self.push_moved();
    }

    /// サーバーの位置だけ変える（クライアントへは送らない。ボートから降りたとき: BDS は降りた人を動かさない）
    pub fn place_quiet(&mut self, pos: [f32; 3]) {
        if !super::world_state::sane_pos(pos) {
            return;
        }
        self.position = pos;
        self.fall_distance = 0.0;
        self.last_y = pos[1];
        self.push_moved();
    }

    /// 「動いた」を積む（1 tick に 1 つだけ。配るのは最後の位置でよい）
    pub fn push_moved(&mut self) {
        if !self.events.iter().any(|e| matches!(e, Event::Moved)) {
            self.events.push(Event::Moved);
        }
    }

    fn start_game(&mut self, _shared: &Shared) {
        self.join_times[2] = Some(std::time::Instant::now());
        let c = &_shared.config;
        // 独自の次元があれば、その表を StartGame より前に（BDS と同じ順）
        let customs = super::dim::customs();
        // 地上の高さを変えているとき（world-min-y・world-max-y）は、その高さも同じ表で知らせる
        // パックの UUID は、送っているリソースパックの最初のもの（Geyser は自分の同梱パックを入れている）
        let ow = Some(crate::world::terrain_gen::overworld_range())
            .filter(|r| *r != crate::world::terrain_gen::VANILLA_OVERWORLD)
            .map(|(lo, hi)| (lo, hi, _shared.packs.list.first().map(|p| p.uuid).unwrap_or([0; 16])));
        if !customs.is_empty() || ow.is_some() {
            let list: Vec<(i32, &str, [u8; 16])> = customs.iter().map(|(d, n, pack)| (*d, *n, super::packs::parse_uuid(pack).unwrap_or([0; 16]))).collect();
            self.queue(pk::dimension_data(&list, ow));
        }
        self.queue(crate::data::bds_packet(344)); // SyncWorldClocks
        self.queue(crate::data::bds_packet(313)); // JigsawStructureData
        self.queue(crate::data::bds_packet(337)); // VoxelShapes
        let rules = _shared.body.gamerules.start_rules();
        let sp = _shared.ws.world_spawn.lock().unwrap().or(_shared.level_spawn).unwrap_or([self.position[0] as i32, (self.position[1] - 1.62) as i32, self.position[2] as i32]);
        // プレイヤーのゲームモードがワールドの既定のままなら 5（既定に従う）。BDS 1.26.66.1
        let pmode = if self.game_mode == c.gamemode { 5 } else { self.game_mode };
        self.queue(pk::start_game(&pk::StartGame {
            entity_unique_id: self.runtime_id as i64,
            entity_runtime_id: self.runtime_id,
            player_game_mode: pmode,
            position: self.position,
            pitch: 0.0,
            yaw: 0.0,
            seed: c.level_seed,
            dimension: self.dim,
            generator: 1,
            world_game_mode: c.gamemode,
            difficulty: _shared.body.difficulty(),
            world_spawn: sp,
            game_rules: &rules,
            permission_level: self.permission as u8,
            world_name: &_shared.level_name,
            level_id: "karo",
            time: _shared.time.load(Ordering::Relaxed),
            game_version: game_version(),
            blocks: &_shared.block_entries,
            server_authoritative_inventory: true,
            correlation_id: "karo-server",
            use_block_network_id_hashes: true,
        }));
        self.send_after_start_game(_shared);
    }

    fn send_chunks(&mut self, shared: &Shared) {
        let cx = (self.position[0].floor() as i32) >> 4;
        let cz = (self.position[2].floor() as i32) >> 4;
        self.center = (cx, cz);
        crate::worldgen::pool::set_focus(self.runtime_id, self.dim, cx, cz, self.chunk_radius);
        let r = self.chunk_radius;
        let flat = shared.worlds.is_empty().then(|| shared.flat_column().encode_network(shared.air));
        let mut ring: Vec<(i32, i32)> = vec![];
        for dx in -r..=r {
            for dz in -r..=r {
                if dx * dx + dz * dz <= r * r {
                    ring.push((cx + dx, cz + dz));
                }
            }
        }
        ring.sort_by_key(|(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
        // 範囲の外に出たものは、クライアントが自分で捨てる。こちらも忘れて、戻ってきたら送り直す。
        // 12/14: 前は 2 チャンクの余裕（r+2）を持って覚えていた。クライアントは Publisher の半径の外をすぐ捨てるので、
        // 半径のすぐ外へ出て戻ると「送ったつもり」のまま送られず、近くのチャンクが入り直すまで穴になっていた（Earth）。
        // 送る範囲（下の ring）と同じ r で忘れる
        let keep = r * r;
        self.sent_chunks.retain(|(x, z)| (x - cx).pow(2) + (z - cz).pow(2) <= keep);
        let sent = &self.sent_chunks;
        self.chunk_pending.retain(|c, _| sent.contains(c));
        self.queue(pk::network_chunk_publisher_update(
            [self.position[0] as i32, self.position[1] as i32, self.position[2] as i32],
            (r * 16) as u32,
        ));
        // 入ったとき・次元を変えたときは、近くをその場で送る（読み込み画面を早く抜ける）
        let first = self.state == State::Spawning || self.dim_changing.is_some();
        // client-side-chunk-generation-enabled=true: 新しく送るチャンクを Publisher の SavedChunks で知らせる（BDS と同じ。下）
        let csg = shared.config.client_side_chunk_generation;
        let queued_before = self.chunk_requests.len();
        let mut fresh: Vec<(i32, i32)> = vec![];
        for (n, (x, z)) in ring.into_iter().enumerate() {
            if !self.sent_chunks.insert((x, z)) {
                continue;
            }
            if csg {
                fresh.push((x, z));
            }
            // 出てすぐの近く（約 40 個）はその場で送り、残りは読み出しのスレッドに頼む
            if !shared.worlds.is_empty() && !(first && n < 40) {
                self.chunk_requests.push((x, z));
                self.chunk_pending.insert((x, z), self.tick);
                continue;
            }
            if let Some((payload, count)) = &flat {
                self.queue(pk::level_chunk(x, z, 0, *count, payload));
                continue;
            }
            let d = self.dim;
            // 要求方式（BDS と同じ。中身はクライアントが SubChunkRequest で頼む。subchunk.rs）
            if super::subchunk::enabled() {
                match super::subchunk::level_chunk(shared, d, x, z, None) {
                    Ok(Some(p)) => {
                        self.queue(p);
                        continue;
                    }
                    // まだ作っていないチャンクは、読み出しのスレッドに頼む（作ってから送る）。地上だけでなくネザー・エンドも
                    // （12/13 資源4: `execute in the_end run tp` で着いた所のまわり 40 個を空のチャンクで送っていて、
                    // その所は地形が作られないまま、クライアントには 7×7 チャンクほどの穴に見えていた）
                    Ok(None) if crate::worldgen::server::get_dim(d).is_some() => {
                        self.chunk_requests.push((x, z));
                        self.chunk_pending.insert((x, z), self.tick);
                        continue;
                    }
                    _ => {}
                }
            }
            let w = shared.world_in(d).unwrap();
            let pos = crate::world::bedrock::ChunkPos { x, z, dim: d };
            match w.network_chunk(pos, &shared.blocks, shared.air, shared.fallback_block) {
                Ok(Some(c)) => self.queue(pk::level_chunk(x, z, d, c.sub_count, &c.payload)),
                Ok(None) if crate::worldgen::server::get_dim(d).is_some() => {
                    self.chunk_requests.push((x, z));
                    self.chunk_pending.insert((x, z), self.tick);
                }
                Ok(None) => self.queue(pk::level_chunk(x, z, d, 0, &empty_chunk_in(d))),
                Err(e) => {
                    eprintln!("チャンク {x},{z} を読めない: {e}");
                    self.queue(pk::level_chunk(x, z, d, 0, &empty_chunk_in(d)));
                }
            }
        }
        // BDS 1.26.66（true のとき）は、送ったチャンクを 1 回ずつ SavedChunks に並べた Publisher を、チャンクのあとに送る。
        // 中身（LevelChunk）は false と同じだけ送る（gophertunnel で CompatibleWithClientSideChunkGen=true・
        // server-build-radius-ratio=0.5 でも同じ数だった）。StartGame の印も false のまま（バイト列が同じ）。
        // 読み出しのスレッドへ回したもの（chunk_requests）は、届けたときに main.rs が chunk_delivered で足す。
        if csg {
            let later: HashSet<(i32, i32)> = self.chunk_requests[queued_before.min(self.chunk_requests.len())..].iter().copied().collect();
            self.csg_saved.extend(fresh.into_iter().filter(|c| !later.contains(c)));
            if let Some(p) = self.take_saved_publisher(shared) {
                self.queue(p);
            }
        }
        self.sent_bits.rebuild(&self.sent_chunks, (cx, cz), r + 2);
    }
}

/// 送ったチャンクの集まりを、中心のまわり (2h+1)² のビットで持つ（HashSet と同じ答え。外にあるものは HashSet を引く）
#[derive(Default)]
struct ChunkBits {
    origin: (i32, i32),
    half: i32,
    bits: Vec<u64>,
    /// 四角の外にも入っている（念のため。ふつうは無い）
    outside: Option<HashSet<(i32, i32)>>,
}

impl ChunkBits {
    fn rebuild(&mut self, set: &HashSet<(i32, i32)>, origin: (i32, i32), half: i32) {
        self.origin = origin;
        self.half = half.max(0);
        let side = (2 * self.half + 1) as usize;
        self.bits.clear();
        self.bits.resize((side * side).div_ceil(64), 0);
        self.outside = None;
        for &(x, z) in set {
            match self.index(x, z) {
                Some(i) => self.bits[i >> 6] |= 1 << (i & 63),
                None => {
                    self.outside.get_or_insert_with(HashSet::new).insert((x, z));
                }
            }
        }
    }
    fn index(&self, x: i32, z: i32) -> Option<usize> {
        let (dx, dz) = (x.wrapping_sub(self.origin.0), z.wrapping_sub(self.origin.1));
        if dx < -self.half || dx > self.half || dz < -self.half || dz > self.half {
            return None;
        }
        let side = 2 * self.half + 1;
        Some(((dx + self.half) * side + (dz + self.half)) as usize)
    }
    fn has(&self, x: i32, z: i32) -> bool {
        match self.index(x, z) {
            Some(i) => self.bits.get(i >> 6).is_some_and(|w| w & (1 << (i & 63)) != 0),
            None => self.outside.as_ref().is_some_and(|o| o.contains(&(x, z))),
        }
    }
}

#[cfg(test)]
mod chunk_bits_tests {
    use super::*;
    #[test]
    fn same_as_set() {
        let mut set = HashSet::new();
        for (x, z) in [(0, 0), (3, -2), (-5, 5), (5, 5), (100, 100), (-7, 0)] {
            set.insert((x, z));
        }
        let mut b = ChunkBits::default();
        b.rebuild(&set, (0, 0), 5);
        for x in -12..=12 {
            for z in -12..=12 {
                assert_eq!(b.has(x, z), set.contains(&(x, z)), "{x},{z}");
            }
        }
        assert!(b.has(100, 100));
        b.rebuild(&HashSet::new(), (0, 0), 0);
        assert!(!b.has(0, 0));
    }
}

/// これより大きい入る途中のまとめ（StartGame のあと）は、本線で縮めず Encoder（別スレッド）へ回す
const BIG_JOIN_BATCH: usize = 1 << 20;

/// 中身の無いチャンク（バイオームと border だけ）。
pub fn empty_chunk() -> Vec<u8> {
    empty_chunk_in(0)
}

/// その次元の、中身の無いチャンク（バイオームは次元の高さの分）。
pub fn empty_chunk_in(dim: i32) -> Vec<u8> {
    let (lo, hi) = crate::world::terrain_gen::y_range(dim);
    let mut w = Writer::new();
    for _ in 0..((hi - lo) >> 4) {
        w.u8(1).vari32(crate::world::terrain_gen::default_biome(dim) as i32);
    }
    w.u8(0);
    w.into_inner()
}

/// サーバーが自分で出す文を、相手の言語（ClientData の LanguageCode）で選ぶ。日本語以外は英語。
/// バニラにある文は翻訳キーで送る（クライアントが訳す）ので、これはバニラに無い文だけに使う。
pub fn lang_text(lang: &str, ja: &'static str, en: &'static str) -> &'static str {
    if lang.is_empty() || lang.starts_with("ja") {
        ja
    } else {
        en
    }
}

impl Event {
    /// 名前（重さを測るとき用）
    pub fn name(&self) -> &'static str {
        #[allow(unreachable_patterns)]
        match self {
            Event::Trample { .. } => "Trample",
            Event::Egg { .. } => "Egg",
            Event::Joined { .. } => "Joined",
            Event::Moved { .. } => "Moved",
            Event::Chat { .. } => "Chat",
            Event::SetBlock { .. } => "SetBlock",
            Event::Block { .. } => "Block",
            Event::CommandBlock { .. } => "CommandBlock",
            Event::StructureBlock(_) => "StructureBlock",
            Event::StructureTemplate(_) => "StructureTemplate",
            Event::Break { .. } => "Break",
            Event::Drop { .. } => "Drop",
            Event::Equipment { .. } => "Equipment",
            Event::Hand { .. } => "Hand",
            Event::Hurt { .. } => "Hurt",
            Event::Died { .. } => "Died",
            Event::Attack { .. } => "Attack",
            Event::Shoot { .. } => "Shoot",
            Event::BpShoot { .. } => "BpShoot",
            Event::CrossbowShoot { .. } => "CrossbowShoot",
            Event::ThrowTrident { .. } => "ThrowTrident",
            Event::Stab => "Stab",
            Event::Firework { .. } => "Firework",
            Event::PingResult { .. } => "PingResult",
            Event::Crack { .. } => "Crack",
            Event::PickBlock { .. } => "PickBlock",
            Event::PickEntity { .. } => "PickEntity",
            Event::Throw { .. } => "Throw",
            Event::EnderEye(_) => "EnderEye",
            Event::Fish => "Fish",
            Event::FramePunch { .. } => "FramePunch",
            Event::Interact { .. } => "Interact",
            Event::Hover { .. } => "Hover",
            Event::Pick => "Pick",
            Event::NpcRequest { .. } => "NpcRequest",
            Event::Traded { .. } => "Traded",
            Event::Dismount { .. } => "Dismount",
            Event::DismountTp(_) => "DismountTp",
            Event::EntityInv { .. } => "EntityInv",
            Event::MountInv(_) => "MountInv",
            Event::VehicleMove { .. } => "VehicleMove",
            Event::Respawned { .. } => "Respawned",
            Event::Broadcast { .. } => "Broadcast",
            Event::BroadcastOthers { .. } => "BroadcastOthers",
            Event::BeaconPay { .. } => "BeaconPay",
            Event::Command { .. } => "Command",
            Event::SetTime { .. } => "SetTime",
            Event::DimChanged { .. } => "DimChanged",
            Event::UseAir => "UseAir",
            Event::LegacySlots { .. } => "LegacySlots",
            Event::RideBoost => "RideBoost",
            Event::BookEdit { .. } => "BookEdit",
        }
    }
}

/// プレイヤーのデータを書くスレッド（save_data が頼み、頼んだ順に書く）。
pub mod player_io {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};

    struct Pending {
        /// まだ書いていない数
        n: usize,
        /// まだ書いていない保存の、いちばん新しい中身（ファイルごと。数, 中身）。読むときはこれを使い、書き終わりを待たない
        latest: HashMap<PathBuf, (usize, Arc<Vec<u8>>)>,
    }

    struct Io {
        tx: Mutex<mpsc::Sender<(PathBuf, PathBuf, Arc<Vec<u8>>)>>,
        pending: Mutex<Pending>,
        done: Condvar,
    }

    fn io() -> &'static Io {
        static IO: OnceLock<Io> = OnceLock::new();
        IO.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(PathBuf, PathBuf, Arc<Vec<u8>>)>();
            std::thread::spawn(move || {
                for (dir, path, data) in rx {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(e) = crate::config::write_atomic(&path, &data) {
                        eprintln!("プレイヤーのデータを書けない {}: {e}", path.display());
                    }
                    let io = io();
                    let mut p = io.pending.lock().unwrap();
                    p.n -= 1;
                    if let Some(e) = p.latest.get_mut(&path) {
                        e.0 -= 1;
                        if e.0 == 0 {
                            p.latest.remove(&path);
                        }
                    }
                    if p.n == 0 {
                        io.done.notify_all();
                    }
                }
            });
            Io { tx: Mutex::new(tx), pending: Mutex::new(Pending { n: 0, latest: HashMap::new() }), done: Condvar::new() }
        })
    }

    /// 書くのを頼む
    pub fn write(dir: PathBuf, path: PathBuf, data: Vec<u8>) {
        let io = io();
        let data = Arc::new(data);
        {
            let mut p = io.pending.lock().unwrap();
            p.n += 1;
            let e = p.latest.entry(path.clone()).or_insert((0, data.clone()));
            e.0 += 1;
            e.1 = data.clone();
        }
        if io.tx.lock().unwrap().send((dir, path.clone(), data)).is_err() {
            let mut p = io.pending.lock().unwrap();
            p.n -= 1;
            p.latest.remove(&path);
            eprintln!("プレイヤーのデータを書けない {}: 書くスレッドが無い", path.display());
        }
    }

    /// そのファイルの、まだ書いていない保存のうち最後に頼んだ中身（無ければ None。ファイルを読めばよい）。
    /// 12/12: 前は読む前に全員分の書き終わりを待っていて、200 人の 1 分ごとの保存（1 人ずつ fsync）の最中に入った人がいると、
    /// 本体のスレッドが数秒〜数十秒止まった（HDD・混んだ機械。散らばった 200 人の試験で 10 秒間 1 tick も回らなかった）
    pub fn pending_data(path: &Path) -> Option<Arc<Vec<u8>>> {
        io().pending.lock().unwrap().latest.get(path).map(|e| e.1.clone())
    }

    /// 頼んだものを全部書き終わるまで待つ（止める前・入れ替えの前）
    pub fn wait() {
        let io = io();
        let mut p = io.pending.lock().unwrap();
        while p.n > 0 {
            p = io.done.wait(p).unwrap();
        }
    }
}

/// 足場の上に落ちた人は落下の傷を受けない: 足のこの下までに足場があれば効く。しゃがまなくても・体の端だけでも・
/// カーペットや薄い雪（0.375 まで。0.5 は効かない）を敷いていても効く。モブは普通に受ける（BDS 1.26.70.3 の模擬プレイヤーとつないだ人で測った
/// 12/23: gt-ops/OpFl・OpFm2。minecraft.wiki「Scaffolding」はしゃがんだときだけと書くが、統合版の実測は立ったままでも 0）。
/// 前はしゃがんだときだけ・足場に直に着いたときだけだった（#1610）
const SCAFFOLD_REACH: f32 = 0.4;

/// 入ると落ちた距離を数え直すブロック（名前に水・溶岩・はしご・つた・クモの巣などを含むもの）の状態のハッシュ。
/// ブロックの一覧は起動時に決まる（アドオンの独自ブロックも起動時に足す）ので、最初に 1 回だけ作る。
/// 名前は by_hash で引いたもの（前の判定と同じ引き方）。
fn fall_reset_blocks(shared: &Shared) -> &'static crate::game::redstone::kind::Set<u32> {
    static S: std::sync::OnceLock<crate::game::redstone::kind::Set<u32>> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        const KEYS: [&str; 11] = ["water", "lava", "ladder", "vine", "scaffolding", "web", "bubble_column", "powder_snow", "twisting_vines", "weeping_vines", "cave_vines"];
        shared
            .blocks
            .states
            .iter()
            .map(|b| b.network_hash)
            .filter(|&h| shared.blocks.by_hash(h).is_some_and(|b| KEYS.iter().any(|k| b.name.contains(k))))
            .collect()
    })
}

/// 左手に置けるか（バニラは盾・矢・不死のトーテム・ロケット花火・地図・オウムガイの殻。アドオンは allow_off_hand）
pub fn off_hand_ok(name: &str) -> bool {
    matches!(name, "minecraft:shield" | "minecraft:arrow" | "minecraft:totem_of_undying" | "minecraft:firework_rocket" | "minecraft:filled_map" | "minecraft:nautilus_shell")
        || crate::game::bp::item::get(name).is_some_and(|x| x.off_hand)
}

/// レシピの表（CraftingData）を BDS と同じく入る途中で送るか（KARO_RECIPES_EARLY=1）。既定は入り終わってから
fn recipes_early() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_RECIPES_EARLY").is_ok_and(|v| v == "1"))
}

/// KARO_INTERACT_LOG=1: 触る操作（Interact の 4 = カーソルを合わせた・UseItemOnEntity の触る）が届いたかをログに出す。
/// 12/14 Earth でハンターのゲートに入れない件: gt-join では本番と同じパックで最後（スクリプトの返事）まで通るのに、
/// 実機では出来事が来ていない。実機が何を送っているかを本番で見るため
fn interact_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_INTERACT_LOG").as_deref() == Ok("1"))
}

#[cfg(test)]
mod ability_deny_tests {
    use super::*;
    use crate::proto::packets::ability::*;

    fn sent(s: &mut Session) -> Vec<u8> {
        std::mem::take(&mut s.out)
    }

    /// アドベンチャーの印はサバイバルと同じ（BDS 1.26.70.3 実測: アドベンチャーでも values=0xff。12/20 abil-bds-1220・#1604）。
    /// サバイバルで建てる・壊すを外すと、play だけの値。外すのをやめると元のサバイバル
    #[test]
    fn deny_matches_adventure_and_restores() {
        let mut a = Session::new(7, [0.0; 3]);
        a.game_mode = 2;
        a.send_abilities();
        let adv_full = sent(&mut a);
        let mut adv = vec![];
        crate::proto::batch::append(&mut adv, &crate::proto::packets::update_abilities_spectator(7, DOORS_AND_SWITCHES | OPEN_CONTAINERS | ATTACK_PLAYERS | ATTACK_MOBS, None, a.permission as u8, 0));

        let mut s = Session::new(7, [0.0; 3]);
        s.send_abilities();
        let surv = sent(&mut s);
        assert_eq!(adv_full, surv);
        assert!(s.set_ability_deny(BUILD | MINE));
        assert_eq!(sent(&mut s), adv);
        // 同じ印なら送らない
        assert!(!s.set_ability_deny(BUILD | MINE));
        assert!(s.out.is_empty());
        // ゲームモードを変えても残る（クリエイティブでも建てる・壊すが外れたまま、飛べる・すぐ建てるは残る）
        s.set_game_mode(1);
        let _ = sent(&mut s);
        s.send_abilities();
        let mut c = Session::new(7, [0.0; 3]);
        c.game_mode = 1;
        c.send_abilities();
        assert_ne!(sent(&mut s), sent(&mut c));
        s.set_game_mode(0);
        let _ = sent(&mut s);
        assert!(s.set_ability_deny(0));
        assert_eq!(sent(&mut s), surv);
        // 外せない印（飛ぶ・op）は無視
        assert!(!s.set_ability_deny(MAY_FLY | OPERATOR_COMMANDS));
    }

    /// 基本の層の値（UpdateAbilities の中身を直に）
    #[test]
    fn deny_values_in_packet() {
        let full = crate::proto::packets::update_abilities(7, BUILD | MINE | DOORS_AND_SWITCHES | OPEN_CONTAINERS | ATTACK_PLAYERS | ATTACK_MOBS, 1, 0);
        let none = crate::proto::packets::update_abilities(7, ATTACK_PLAYERS | ATTACK_MOBS, 1, 0);
        assert_eq!(full.len(), none.len());
        let mut s = Session::new(7, [0.0; 3]);
        s.set_ability_deny(BUILD | MINE | DOORS_AND_SWITCHES | OPEN_CONTAINERS);
        let mut want = vec![];
        crate::proto::batch::append(&mut want, &none);
        assert_eq!(sent(&mut s), want);
    }
}
