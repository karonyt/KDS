//! パケットの ID と、サーバーから送るパケットの組み立て、クライアントから来るパケットの読み取り。
//! 形は gophertunnel の protocol/packet/*.go（1.26.60, protocol 2225）に合わせる。

use super::io::{DecodeError, Reader, Result, Writer};
use super::nbt::{self, Compound, Enc};

pub mod id {
    pub const LOGIN: u32 = 1;
    pub const PLAY_STATUS: u32 = 2;
    pub const CLIENT_TO_SERVER_HANDSHAKE: u32 = 4;
    pub const DISCONNECT: u32 = 5;
    pub const RESOURCE_PACKS_INFO: u32 = 6;
    pub const RESOURCE_PACK_STACK: u32 = 7;
    pub const RESOURCE_PACK_CLIENT_RESPONSE: u32 = 8;
    pub const TEXT: u32 = 9;
    pub const SET_TIME: u32 = 10;
    pub const START_GAME: u32 = 11;
    pub const MOVE_PLAYER: u32 = 19;
    pub const LEVEL_CHUNK: u32 = 58;
    pub const REQUEST_CHUNK_RADIUS: u32 = 69;
    pub const CHUNK_RADIUS_UPDATED: u32 = 70;
    pub const SET_LOCAL_PLAYER_AS_INITIALISED: u32 = 113;
    pub const NETWORK_CHUNK_PUBLISHER_UPDATE: u32 = 121;
    pub const BIOME_DEFINITION_LIST: u32 = 122;
    pub const CLIENT_CACHE_STATUS: u32 = 129;
    pub const SUB_CHUNK: u32 = 174;
    pub const SUB_CHUNK_REQUEST: u32 = 175;
    pub const NETWORK_SETTINGS: u32 = 143;
    pub const PLAYER_AUTH_INPUT: u32 = 144;
    pub const CREATIVE_CONTENT: u32 = 145;
    pub const ITEM_REGISTRY: u32 = 162;
    pub const REQUEST_NETWORK_SETTINGS: u32 = 193;
    pub const JIGSAW_STRUCTURE_DATA: u32 = 313;
    pub const VOXEL_SHAPES: u32 = 337;
}

pub mod play_status {
    pub const LOGIN_SUCCESS: i32 = 0;
    pub const LOGIN_FAILED_CLIENT: i32 = 1;
    pub const LOGIN_FAILED_SERVER: i32 = 2;
    pub const PLAYER_SPAWN: i32 = 3;
    pub const SERVER_FULL: i32 = 7;
}

/// 見出しつきで 1 パケットを組み立てる。
pub fn packet(id: u32, f: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::new();
    super::batch::write_header(&mut w, id);
    f(&mut w);
    w.into_inner()
}

pub fn network_settings(threshold: u16, algorithm: u16) -> Vec<u8> {
    packet(id::NETWORK_SETTINGS, |w| {
        w.u16(threshold).u16(algorithm).bool(false).u8(0).f32(0.0);
    })
}

pub fn play_status(status: i32) -> Vec<u8> {
    packet(id::PLAY_STATUS, |w| {
        w.be_i32(status);
    })
}

pub fn disconnect(reason: i32, message: &str) -> Vec<u8> {
    packet(id::DISCONNECT, |w| {
        w.vari32(reason).varu32(0).string(message).string(message);
    })
}

pub struct PackInfo {
    pub uuid: [u8; 16],
    pub version: String,
    pub size: u64,
    pub url: String,
}

pub fn resource_packs_info(required: bool, packs: &[PackInfo]) -> Vec<u8> {
    packet(id::RESOURCE_PACKS_INFO, |w| {
        w.bool(required).bool(false).bool(false).bool(false);
        w.uuid([0; 16]).string("");
        w.varu32(packs.len() as u32);
        for p in packs {
            w.uuid(p.uuid).string(&p.version).u64(p.size);
            w.string("").string("").string("");
            w.bool(false).bool(false).bool(false).string(&p.url);
        }
    })
}

/// ResourcePackDataInfo（82）: これから送るパックの大きさと分け方
pub fn resource_pack_data_info(id: &str, chunk: u32, size: u64, sha256: &[u8; 32]) -> Vec<u8> {
    packet(82, |w| {
        w.string(id).u32(chunk).u32(size.div_ceil(chunk as u64) as u32).u64(size);
        w.varu32(32).bytes(sha256);
        w.bool(false).u8(6); // 有料でない・リソースパック
    })
}

/// ResourcePackChunkData（83）
pub fn resource_pack_chunk_data(id: &str, index: u32, offset: u64, data: &[u8]) -> Vec<u8> {
    packet(83, |w| {
        w.string(id).u32(index).u64(offset).varu32(data.len() as u32).bytes(data);
    })
}

/// ResourcePackChunkRequest（84）: (パック, 何番目)
pub fn read_resource_pack_chunk_request(r: &mut Reader) -> Result<(String, u32)> {
    let id = r.string()?;
    let i = r.i32()?;
    Ok((id, i.max(0) as u32))
}

/// ResourcePackClientResponse: (返事, 欲しいパック)
pub fn read_resource_pack_client_response_full(r: &mut Reader) -> Result<(u32, Vec<String>)> {
    let resp = r.varu32()?;
    let _name = r.string()?;
    let mut want = vec![];
    if resp == 1 {
        let n = r.varu32()?;
        for _ in 0..n.min(256) {
            want.push(r.string()?);
        }
    }
    Ok((resp, want))
}

pub fn resource_pack_stack(required: bool, packs: &[(String, String)], base_game_version: &str) -> Vec<u8> {
    packet(id::RESOURCE_PACK_STACK, |w| {
        w.bool(required).varu32(packs.len() as u32);
        for (uuid, ver) in packs {
            w.string(uuid).string(ver).string("");
        }
        w.string(base_game_version);
        w.u32(0); // experiments (uint32 の数)
        w.bool(false).bool(false);
    })
}

pub struct GameRule {
    pub name: &'static str,
    pub editable: bool,
    pub value: GameRuleValue,
}
pub enum GameRuleValue {
    Bool(bool),
    Int(u32),
    Float(f32),
}

pub struct StartGame<'a> {
    pub entity_unique_id: i64,
    pub entity_runtime_id: u64,
    pub player_game_mode: i32,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub seed: i64,
    pub dimension: i32,
    pub generator: i32,
    pub world_game_mode: i32,
    pub difficulty: i32,
    pub world_spawn: [i32; 3],
    pub game_rules: &'a [GameRule],
    pub permission_level: u8,
    pub world_name: &'a str,
    pub level_id: &'a str,
    pub time: i64,
    pub game_version: &'a str,
    pub server_authoritative_inventory: bool,
    pub correlation_id: &'a str,
    pub use_block_network_id_hashes: bool,
    /// データで定義するブロック（名前, components の NBT）
    pub blocks: &'a [(String, Compound)],
}

pub fn start_game(s: &StartGame) -> Vec<u8> {
    packet(id::START_GAME, |w| {
        w.vari64(s.entity_unique_id).varu64(s.entity_runtime_id);
        w.vari32(s.player_game_mode).vec3(s.position).f32(s.pitch).f32(s.yaw);
        w.i64(s.seed);
        w.i16(0).string(""); // spawn biome type, user defined biome name
        w.vari32(s.dimension).vari32(s.generator).vari32(s.world_game_mode);
        w.bool(false); // hardcore
        w.vari32(s.difficulty).block_pos(s.world_spawn);
        w.bool(true); // achievements disabled
        w.vari32(0).bool(false).bool(false).i8(0); // editor world type, created/exported in editor, editor migration
        w.vari32(0); // day cycle lock time
        w.varu32(0).bool(false).string(""); // education offer, features, product id
        w.f32(0.0).f32(0.0); // rain, lightning
        w.bool(false); // confirmed platform locked content
        w.bool(true).bool(true); // multiplayer, LAN broadcast
        w.vari32(4).vari32(4); // XBL / platform broadcast: public
        w.bool(true).bool(false); // commands enabled, texture pack required
        w.varu32(s.game_rules.len() as u32);
        for r in s.game_rules {
            w.string(r.name).bool(r.editable);
            match r.value {
                GameRuleValue::Bool(b) => {
                    w.varu32(1).bool(b);
                }
                GameRuleValue::Int(i) => {
                    w.varu32(2).u32(i);
                }
                GameRuleValue::Float(f) => {
                    w.varu32(3).f32(f);
                }
            }
        }
        w.u32(0).bool(false); // experiments, previously toggled
        w.bool(false).bool(false); // bonus chest, start with map
        w.u8(s.permission_level);
        w.i32(4); // server chunk tick radius
        w.bool(false).bool(false).bool(false).bool(false); // locked BP, locked RP, from locked template, MSA gamertags only
        w.bool(false).bool(false).bool(false); // from template, template settings locked, only V1 villagers
        w.bool(false).bool(false).bool(false); // persona disabled, custom skins disabled, emote chat muted
        w.string(s.game_version); // base game version
        w.i32(0).i32(0); // limited world width/depth
        w.bool(true); // new nether
        w.string("").string(""); // education shared resource URI
        w.bool(false); // force experimental gameplay (optional 無し)
        w.u8(0).bool(false); // chat restriction, disable player interactions
        w.vari32(0).bool(false); // editor connection policy, anonymous block drops
        w.string(s.level_id).string(s.world_name).string(""); // level id, world name, template content identity
        w.bool(false); // trial
        w.vari32(0).bool(true); // movement: rewind history, server authoritative block breaking
        w.i64(s.time);
        w.vari32(0); // enchantment seed
        w.varu32(s.blocks.len() as u32);
        for (name, props) in s.blocks {
            w.string(name);
            nbt::write_root(w, Enc::Network, "", &nbt::Value::Compound(props.clone()));
        }
        w.string(s.correlation_id);
        w.bool(s.server_authoritative_inventory);
        w.string(s.game_version);
        nbt::write_root(w, Enc::Network, "", &nbt::Value::Compound(Compound::new())); // property data
        w.u64(0); // block state checksum
        w.uuid([0; 16]); // world template id
        w.bool(false); // client side generation
        w.bool(s.use_block_network_id_hashes);
        w.bool(false); // server authoritative sound
        w.bool(false); // server join information（無し）
        w.string("").string("").string("").string(""); // server id, scenario id, world id, owner id
    })
}

pub struct ItemEntry {
    pub name: String,
    pub runtime_id: i16,
    pub component_based: bool,
    pub version: i32,
    pub data: Compound,
}

pub fn item_registry(items: &[ItemEntry]) -> Vec<u8> {
    packet(id::ITEM_REGISTRY, |w| {
        w.varu32(items.len() as u32);
        for it in items {
            w.string(&it.name).i16(it.runtime_id).bool(it.component_based).vari32(it.version);
            nbt::write_root(w, Enc::Network, "", &nbt::Value::Compound(it.data.clone()));
        }
    })
}

pub fn chunk_radius_updated(r: i32) -> Vec<u8> {
    packet(id::CHUNK_RADIUS_UPDATED, |w| {
        w.vari32(r);
    })
}

pub fn creative_content_empty() -> Vec<u8> {
    packet(id::CREATIVE_CONTENT, |w| {
        w.varu32(0).varu32(0);
    })
}

pub fn voxel_shapes_empty() -> Vec<u8> {
    packet(id::VOXEL_SHAPES, |w| {
        w.varu32(0).varu32(0).u16(0);
    })
}

pub fn jigsaw_structure_data_empty() -> Vec<u8> {
    packet(id::JIGSAW_STRUCTURE_DATA, |w| {
        let empty = || nbt::Value::List(10, vec![]);
        let c = Compound::new()
            .with("processors", empty())
            .with("template_pools", empty())
            .with("jigsaws", empty())
            .with("structure_sets", empty());
        nbt::write_root(w, Enc::Network, "", &nbt::Value::Compound(c));
    })
}

pub fn level_chunk(x: i32, z: i32, dimension: i32, sub_chunk_count: u32, payload: &[u8]) -> Vec<u8> {
    packet(id::LEVEL_CHUNK, |w| {
        w.vari32(x).vari32(z).vari32(dimension).varu32(sub_chunk_count);
        w.bool(false); // sub chunk limit（無し）
        w.bool(false); // cache enabled
        w.varu32(0); // blob hashes（キャッシュなし）
        w.byte_slice(payload);
        w.bool(false); // client biome update
    })
}

/// 要求方式の LevelChunk（中身はバイオームと縁だけ。サブチャンクはクライアントが SubChunkRequest で頼む）。
/// BDS 1.26.66 と同じ: 数 0・上限 limit（中身のあるいちばん上のサブチャンクの次）
pub fn level_chunk_request(x: i32, z: i32, dimension: i32, limit: i32, payload: &[u8]) -> Vec<u8> {
    level_chunk_request_blobs(x, z, dimension, limit, &[], payload)
}

/// キャッシュつき（blobcache.rs）。blobs が空でなければキャッシュ有効の印を立てる
pub fn level_chunk_request_blobs(x: i32, z: i32, dimension: i32, limit: i32, blobs: &[u64], payload: &[u8]) -> Vec<u8> {
    packet(id::LEVEL_CHUNK, |w| {
        w.vari32(x).vari32(z).vari32(dimension).varu32(0);
        w.bool(true).vari32(limit); // sub chunk limit
        w.bool(!blobs.is_empty()); // cache enabled
        w.varu32(blobs.len() as u32); // blob hashes
        for &h in blobs {
            w.u64(h);
        }
        w.byte_slice(payload);
        w.bool(false); // client biome update
    })
}

/// SubChunk の 1 つ分（SubChunkResult: 1 成功・2 チャンクが無い・5 範囲の外・6 成功だが空気だけ）。
/// 高さの地図の種類: 1 データあり・2 全部上・3 全部下・4 描画用は光用と同じ
pub struct SubEntry {
    pub offset: [i8; 3],
    pub result: u8,
    pub payload: Option<Vec<u8>>,
    pub hm: (u8, Option<[[i8; 16]; 16]>),
    pub rhm: (u8, Option<[[i8; 16]; 16]>),
    /// キャッシュで送るときの地形の番号（中身はブロックエンティティだけになる）
    pub blob: Option<u64>,
}

pub fn sub_chunk(dimension: i32, pos: [i32; 3], entries: &[SubEntry]) -> Vec<u8> {
    sub_chunk_c(false, dimension, pos, entries)
}

pub fn sub_chunk_c(cache: bool, dimension: i32, pos: [i32; 3], entries: &[SubEntry]) -> Vec<u8> {
    packet(id::SUB_CHUNK, |w| {
        w.bool(cache); // cache enabled
        w.vari32(dimension).i32(pos[0]).i32(pos[1]).i32(pos[2]); // SubChunkPos は固定 4 バイト
        w.varu32(entries.len() as u32);
        for e in entries {
            w.i8(e.offset[0]).i8(e.offset[1]).i8(e.offset[2]);
            w.u8(e.result);
            match &e.payload {
                Some(p) => {
                    w.bool(true).byte_slice(p);
                }
                None => {
                    w.bool(false);
                }
            }
            for (t, d) in [&e.hm, &e.rhm] {
                w.u8(*t);
                match d {
                    Some(m) => {
                        w.bool(true);
                        for row in m {
                            w.varu32(16);
                            for &v in row {
                                w.i8(v);
                            }
                        }
                    }
                    None => {
                        w.bool(false);
                    }
                }
            }
            match e.blob {
                Some(h) => {
                    w.bool(true).u64(h);
                }
                None => {
                    w.bool(false);
                }
            }
        }
    })
}

/// SubChunkRequest: 次元・中心（チャンク x・サブチャンクの番号 y・チャンク z）・中心からのずれ
pub fn read_sub_chunk_request(r: &mut Reader) -> Result<(i32, [i32; 3], Vec<[i8; 3]>)> {
    let dim = r.vari32()?;
    let n = r.varu32()? as usize;
    let mut offs = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        offs.push([r.u8()? as i8, r.u8()? as i8, r.u8()? as i8]);
    }
    let pos = [r.i32()?, r.i32()?, r.i32()?]; // SubChunkPos は固定 4 バイト
    Ok((dim, pos, offs))
}

pub fn network_chunk_publisher_update(pos: [i32; 3], radius_blocks: u32) -> Vec<u8> {
    network_chunk_publisher_update_saved(pos, radius_blocks, &[])
}

/// SavedChunks つき。BDS 1.26.66 は client-side-chunk-generation-enabled=true のとき、
/// 送ったチャンクの位置（チャンク座標そのまま）をここに 1 回ずつ並べる。false のときは常に 0 個（12/12 撮って確かめた）。
pub fn network_chunk_publisher_update_saved(pos: [i32; 3], radius_blocks: u32, saved: &[(i32, i32)]) -> Vec<u8> {
    packet(id::NETWORK_CHUNK_PUBLISHER_UPDATE, |w| {
        w.block_pos(pos).varu32(radius_blocks).u32(saved.len() as u32);
        for (x, z) in saved {
            w.vari32(*x).vari32(*z);
        }
    })
}

pub fn set_time(t: i32) -> Vec<u8> {
    packet(id::SET_TIME, |w| {
        w.vari32(t);
    })
}

// ---- クライアントから ----

pub fn read_request_network_settings(r: &mut Reader) -> Result<i32> {
    r.be_i32()
}

pub struct Login {
    pub protocol: i32,
    pub connection_request: Vec<u8>,
}
pub fn read_login(r: &mut Reader) -> Result<Login> {
    Ok(Login { protocol: r.be_i32()?, connection_request: r.byte_slice()?.to_vec() })
}

pub fn read_resource_pack_client_response(r: &mut Reader) -> Result<u32> {
    let resp = r.varu32()?;
    let _name = r.string()?;
    Ok(resp)
}

pub fn read_request_chunk_radius(r: &mut Reader) -> Result<i32> {
    r.vari32()
}

// ---- プレイヤー同士 ----

pub mod id2 {
    pub const ADD_PLAYER: u32 = 12;
    pub const REMOVE_ACTOR: u32 = 14;
    pub const PLAYER_LIST: u32 = 63;
}

pub struct SkinAnim {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub kind: u32,
    pub frames: f32,
    pub expression: u32,
}

#[derive(Default)]
pub struct Skin {
    pub skin_id: String,
    pub resource_patch: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub animations: Vec<SkinAnim>,
    pub cape_width: u32,
    pub cape_height: u32,
    pub cape_data: Vec<u8>,
    pub geometry: Vec<u8>,
    pub geometry_engine_version: Vec<u8>,
    pub animation_data: Vec<u8>,
    pub cape_id: String,
    pub full_id: String,
    /// 0 = slim, 1 = wide
    pub arm_size: u8,
    pub persona: bool,
    pub premium: bool,
    /// 肌の色（ARGB。persona のとき）。0 = 送らない（今までどおり 0）
    pub skin_colour: u32,
    /// persona の部品（gametest の SimulatedPlayer.setSkin・ログインの client data・PlayerSkin。BDS と同じくそのまま配る）
    pub persona_pieces: Vec<PersonaPiece>,
    /// persona の部品の色（種類は送るときの名前 "hair" など・色 4 つは ARGB）
    pub piece_tints: Vec<PieceTint>,
    /// override appearance を false で送る（着せ替えでクライアントが false を送ってきたとき。BDS は届いた値をそのまま配る）
    pub override_off: bool,
}

/// protocol/skin.go PersonaPieceTintColour
#[derive(Default, Clone)]
pub struct PieceTint {
    pub kind: String,
    pub colours: [u32; 4],
}

/// persona の部品の種類（protocol/skin.go PieceType の順。1 = skeleton）
pub const PIECE_TYPES: [&str; 27] = [
    "skeleton", "body", "skin", "bottom", "feet", "dress", "top", "highpants", "hands", "outerwear", "facialhair", "mouth", "eyes", "hair", "hood", "back", "faceaccessory", "head", "legs",
    "leftleg", "rightleg", "arms", "leftarm", "rightarm", "capes", "classicskin", "emote",
];

/// ログインの名前（"persona_hair"・"persona_facial_hair"・"persona_hand"）を送るときの名前（"hair"・"facialhair"・"hands"）に
pub fn piece_wire_name(login: &str) -> String {
    let n: String = login.strip_prefix("persona_").unwrap_or(login).chars().filter(|c| *c != '_').collect::<String>().to_lowercase();
    if n == "hand" { "hands".into() } else { n }
}

/// "persona_hair" などを番号に（分からなければ 0）
pub fn piece_kind(login: &str) -> u32 {
    let n = piece_wire_name(login);
    PIECE_TYPES.iter().position(|t| *t == n).map(|i| i as u32 + 1).unwrap_or(0)
}

/// protocol/skin.go PersonaPiece（id・種類の番号・パックの uuid・既定か・商品の id）
#[derive(Default, Clone)]
pub struct PersonaPiece {
    pub id: String,
    pub kind: u32,
    pub pack: [u8; 16],
    pub default: bool,
    pub product: String,
}

impl Skin {
    pub fn valid(&self) -> bool {
        self.width as usize * self.height as usize * 4 == self.data.len()
            && self.cape_width as usize * self.cape_height as usize * 4 == self.cape_data.len()
            && self.animations.iter().all(|a| a.width as usize * a.height as usize * 4 == a.data.len())
    }
    /// サーバーが作る普通の肌（Java の人の肌など）。本物の統合版は肌の形（geometry.humanoid.custom / customSlim）の中身が
    /// geometry に無いと、その肌を捨ててスティーブにする（"{}" では出ない）。中身は本物のクライアント（クラシックの肌）が送るものと同じ
    /// data/skin_geometry.json（gophertunnel の skin_geometry.json・MIT。custom・customSlim・cape を持つ）、版は "0.0.0"。
    pub fn classic(slim: bool, data: Vec<u8>) -> Self {
        Skin {
            skin_id: String::new(),
            resource_patch: format!(r#"{{"geometry":{{"default":"geometry.humanoid.custom{}"}}}}"#, if slim { "Slim" } else { "" }).into_bytes(),
            width: 64,
            height: 64,
            data,
            geometry: include_bytes!("../../data/skin_geometry.json").to_vec(),
            geometry_engine_version: b"0.0.0".to_vec(),
            arm_size: if slim { 0 } else { 1 },
            ..Default::default()
        }
    }
    /// 中身が無いときの代わり（64x64 の透明）。
    pub fn blank() -> Self {
        Skin {
            skin_id: "karo-default".into(),
            resource_patch: br#"{"geometry":{"default":"geometry.humanoid.custom"}}"#.to_vec(),
            width: 64,
            height: 64,
            data: vec![0; 64 * 64 * 4],
            geometry: b"{}".to_vec(),
            geometry_engine_version: b"1.26.60".to_vec(),
            full_id: "karo-default".into(),
            arm_size: 1,
            ..Default::default()
        }
    }
}

/// protocol/skin.go の Skin.Marshal と同じ順。
fn write_skin(w: &mut Writer, s: &Skin) {
    w.string(&s.skin_id).byte_slice(&s.resource_patch);
    w.u32(s.width).u32(s.height).byte_slice(&s.data);
    w.varu32(s.animations.len() as u32);
    for a in &s.animations {
        w.u32(a.width).u32(a.height).byte_slice(&a.data).varu32(a.kind).f32(a.frames).varu32(a.expression);
    }
    w.u32(s.cape_width).u32(s.cape_height).byte_slice(&s.cape_data);
    w.byte_slice(&s.geometry).byte_slice(&s.geometry_engine_version).byte_slice(&s.animation_data);
    w.string(&s.cape_id).string(&s.full_id);
    w.u8(s.arm_size);
    w.be_i32(s.skin_colour as i32); // skin colour (BEARGB)
    w.varu32(s.persona_pieces.len() as u32); // persona pieces
    for p in &s.persona_pieces {
        w.string(&p.id).u32(p.kind).uuid(p.pack).bool(p.default).string(&p.product);
    }
    w.varu32(s.piece_tints.len() as u32); // piece tint colours
    for t in &s.piece_tints {
        w.string(&t.kind);
        for c in t.colours {
            w.be_i32(c as i32);
        }
    }
    w.bool(s.premium).bool(s.persona).bool(false).bool(false).bool(!s.override_off); // premium, persona, persona cape on classic, primary user, override appearance
    w.string("true"); // trusted（gophertunnel・BDS と同じ小文字）
    w.string(""); // profile hash
}

/// PlayerSkin（93）。protocol/packet/player_skin.go。肌を着替えた人を、ほかの人の画面で変える（src/game/skins_bridge.rs・src/java/skins.rs）
pub fn player_skin(uuid: [u8; 16], s: &Skin) -> Vec<u8> {
    player_skin_named(uuid, s, "", "")
}

/// PlayerSkin（93）を新しい名前・前の名前つきで（BDS は着替えた本人へ、届いた名前のまま送り返す）
pub fn player_skin_named(uuid: [u8; 16], s: &Skin, new_name: &str, old_name: &str) -> Vec<u8> {
    packet(93, |w| {
        w.uuid(uuid);
        write_skin(w, s);
        w.string(new_name).string(old_name);
    })
}

pub struct ListEntry<'a> {
    pub uuid: [u8; 16],
    pub entity_unique_id: i64,
    pub username: &'a str,
    pub xuid: &'a str,
    pub build_platform: i32,
    pub skin: &'a Skin,
}

/// PlayerList（追加）。protocol/player.go PlayerListEntry.Marshal。
pub fn player_list_add(entries: &[ListEntry]) -> Vec<u8> {
    packet(id2::PLAYER_LIST, |w| {
        w.varu32(entries.len() as u32);
        for e in entries {
            w.varu32(1).u8(0); // variant=add, legacy action=add
            w.uuid(e.uuid);
            // XUID は数字だけ（Java の人の "java-…" は本物の統合版へは出さない。BDS もオフラインの人は空で送る）
            // Java の人の数字の XUID（8000…・19 桁。java/xuid.rs）も本物の Xbox のものではないので出さない
            let xuid = if !e.xuid.is_empty() && e.xuid.bytes().all(|b| b.is_ascii_digit()) && !crate::java::xuid::is_java(e.xuid) { e.xuid } else { "" };
            w.vari64(e.entity_unique_id).string(e.username).string(xuid).string("").string("");
            w.i32(e.build_platform);
            write_skin(w, e.skin);
            w.bool(false).bool(false).bool(false); // teacher, host, sub client
            w.be_i32(0); // player colour
        }
    })
}

pub fn player_list_remove(uuids: &[[u8; 16]]) -> Vec<u8> {
    packet(id2::PLAYER_LIST, |w| {
        w.varu32(uuids.len() as u32);
        for u in uuids {
            w.varu32(0).u8(1).uuid(*u);
        }
    })
}

/// 空の ItemInstance（protocol/writer.go ItemInstance）。
fn write_empty_item_instance(w: &mut Writer) {
    w.i16(0).u16(0).varu32(0).bool(false).varu32(0).varu32(0);
}

pub struct AddPlayer<'a> {
    pub uuid: [u8; 16],
    pub username: &'a str,
    pub runtime_id: u64,
    pub unique_id: i64,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub game_type: i32,
    pub build_platform: i32,
    /// 今の状態（しゃがみ・泳ぎ・滑空・寝る・乗る など）。BDS は AddPlayer のメタデータに今の状態を入れる
    pub meta: PlayerMeta,
}

pub fn add_player(a: &AddPlayer) -> Vec<u8> {
    packet(id2::ADD_PLAYER, |w| {
        w.uuid(a.uuid).string(a.username).varu64(a.runtime_id).string("");
        w.vec3(a.position).vec3([0.0; 3]).f32(a.pitch).f32(a.yaw).f32(a.yaw);
        write_empty_item_instance(w);
        w.vari32(a.game_type);
        let tag = crate::script::host::entity::custom_nametag(a.runtime_id);
        write_player_metadata_with(w, Some(tag.as_deref().unwrap_or(a.username)), &a.meta);
        // entity properties: 行動パックが minecraft:player にプロパティを足していれば、同期するものを全部（BDS 1.26.66。12/8 pp-probe）
        match crate::script::host::entity_more::player_props_wire(a.runtime_id) {
            Some((ints, floats)) => {
                w.varu32(ints.len() as u32);
                for (i, v) in ints {
                    w.varu32(i).vari32(v);
                }
                w.varu32(floats.len() as u32);
                for (i, v) in floats {
                    w.varu32(i).f32(v);
                }
            }
            None => {
                w.varu32(0).varu32(0);
            }
        }
        // ability data: unique id(int64), player perms, command perms, layers
        w.i64(a.unique_id).u8(1).u8(0).varu32(0);
        w.varu32(0); // entity links
        w.bool(false); // passenger of block
        w.string("").i32(a.build_platform);
    })
}

pub fn remove_actor(unique_id: i64) -> Vec<u8> {
    packet(id2::REMOVE_ACTOR, |w| {
        w.vari64(unique_id);
    })
}

/// MovePlayer（mode 0 = normal）。protocol/packet/move_player.go
pub fn move_player(runtime_id: u64, pos: [f32; 3], pitch: f32, yaw: f32, head_yaw: f32, on_ground: bool, tick: u64) -> Vec<u8> {
    move_player_with(runtime_id, pos, pitch, yaw, head_yaw, 0, on_ground, tick)
}

/// mode 1 = reset（自分を動かすとき）
pub fn move_player_mode(runtime_id: u64, pos: [f32; 3], pitch: f32, yaw: f32, head_yaw: f32, mode: u8, tick: u64) -> Vec<u8> {
    move_player_with(runtime_id, pos, pitch, yaw, head_yaw, mode, false, tick)
}

fn move_player_with(runtime_id: u64, pos: [f32; 3], pitch: f32, yaw: f32, head_yaw: f32, mode: u8, on_ground: bool, tick: u64) -> Vec<u8> {
    packet(id::MOVE_PLAYER, |w| {
        w.varu64(runtime_id).vec3(pos).f32(pitch).f32(yaw).f32(head_yaw);
        w.u8(mode).bool(on_ground).varu64(0);
        w.bool(false); // teleport data なし
        w.varu64(tick);
    })
}

/// Text: チャット（type 1, category 1=authored）。
pub fn text_chat(source: &str, message: &str, xuid: &str) -> Vec<u8> {
    // Java の人の XUID は本物の統合版へ出さない（java/xuid.rs）
    let xuid = if crate::java::xuid::is_java(xuid) { "" } else { xuid };
    packet(id::TEXT, |w| {
        w.bool(false).u8(1).u8(1).string(source).string(message);
        w.string(xuid).string("").bool(false);
    })
}

/// Text: 名前なしのお知らせ（type 0 raw, category 0）。
pub fn text_raw(message: &str) -> Vec<u8> {
    packet(id::TEXT, |w| {
        w.bool(false).u8(0).u8(0).string(message);
        w.string("").string("").bool(false);
    })
}

/// クライアントのチャット（type 1）なら本文を返す。
pub fn read_text_chat(r: &mut Reader) -> Result<Option<String>> {
    let _needs_translation = r.bool()?;
    let _category = r.u8()?;
    let t = r.u8()?;
    if t != 1 {
        return Ok(None);
    }
    let _source = r.string()?;
    Ok(Some(r.string()?))
}

pub struct AuthInputHead {
    pub pitch: f32,
    pub yaw: f32,
    pub position: [f32; 3],
    pub head_yaw: f32,
    /// 動く入力（x = 横、y = 前。-1〜1。乗り物を動かすのに使う）
    pub move_vec: [f32; 2],
}

/// PlayerAuthInput の頭の部分だけ読む。
pub fn read_auth_input_head(r: &mut Reader) -> Result<AuthInputHead> {
    let pitch = r.f32()?;
    let yaw = r.f32()?;
    let position = r.vec3()?;
    let move_vec = [r.f32()?, r.f32()?];
    let head_yaw = r.f32()?;
    Ok(AuthInputHead { pitch, yaw, position, head_yaw, move_vec })
}

// ---- ブロックの設置・破壊 ----

pub mod id3 {
    pub const UPDATE_BLOCK: u32 = 21;
    pub const INVENTORY_TRANSACTION: u32 = 30;
}

/// UpdateBlock（flags 3 = 隣へ知らせる + ネットワーク、layer 0）。
/// UpdateSubChunkBlocks（172）: サブチャンクごとにまとめたブロックの変化（BDS が爆発で使う。flags 3・同期なし）。
/// 位置はサブチャンクの角のブロック座標、中身は絶対座標。
pub fn update_sub_chunk_blocks(changes: &[([i32; 3], u32)]) -> Vec<Vec<u8>> {
    let mut groups: Vec<([i32; 3], Vec<([i32; 3], u32)>)> = vec![];
    for &(p, rid) in changes {
        let key = [p[0] & !15, p[1] & !15, p[2] & !15];
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push((p, rid)),
            None => groups.push((key, vec![(p, rid)])),
        }
    }
    groups
        .into_iter()
        .map(|(key, list)| {
            packet(id5::UPDATE_SUB_CHUNK_BLOCKS, |w| {
                w.block_pos(key).varu32(list.len() as u32);
                for (p, rid) in list {
                    w.block_pos(p).varu32(rid).varu32(3).varu64(u64::MAX).varu32(0);
                }
                w.varu32(0);
            })
        })
        .collect()
}

pub fn update_block(pos: [i32; 3], rid: u32) -> Vec<u8> {
    packet(id3::UPDATE_BLOCK, |w| {
        w.block_pos(pos).varu32(rid).varu32(3).varu32(0);
    })
}

pub struct HeldItem {
    pub network_id: i16,
    pub meta: u32,
    pub block_rid: u32,
}

fn read_item_instance(r: &mut Reader) -> Result<HeldItem> {
    Ok(read_item_instance_n(r)?.0)
}

/// 数つき
fn read_item_instance_n(r: &mut Reader) -> Result<(HeldItem, u16)> {
    let network_id = r.i16()?;
    let count = r.u16()?;
    let meta = r.varu32()?;
    if r.bool()? {
        r.vari32()?;
    }
    let block_rid = r.varu32()?;
    r.byte_slice()?;
    Ok((HeldItem { network_id, meta, block_rid }, count))
}

fn skip_inventory_actions(r: &mut Reader) -> Result<()> {
    let n = r.varu32()?;
    if n > 64 {
        return Err(DecodeError("actions が多すぎる".into()));
    }
    for _ in 0..n {
        r.varu32()?;
        if r.bool()? {
            r.u8()?;
        }
        if r.bool()? {
            r.varu32()?;
        }
        r.varu32()?;
        read_item_instance(r)?;
        read_item_instance(r)?;
    }
    Ok(())
}

fn skip_legacy_slots(r: &mut Reader) -> Result<()> {
    read_legacy_slots(r).map(|_| ())
}

/// 取引（InventoryTransaction・PlayerAuthInput の中の使う）に付いてくる LegacyRequestID と LegacySetItemSlots。
/// クライアントは、手で使う・着る・捨てるなどで自分の持ち物を先に変えたとき、変えた枠（入れ物, 枠）をここで知らせ、
/// そのあとの ItemStackRequest でその枠を「この番号（負の偶数）」で指してくる（サーバーの番号でも、前の要求の番号でもない）。
/// BDS 1.26.70.3 で撮った（12/17）: 胸当てを手で使って着たあと、防具の枠を legacy の番号で指した Take は通る。
/// 枠の一覧に無い枠・一覧の無い取引の番号は通らない（49）。同じ物を入れ直しても番号は有効のまま。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Legacy {
    pub id: i32,
    /// (入れ物 = ItemStackRequest と同じ番号, 枠)
    pub slots: Vec<(u8, u8)>,
}

impl Legacy {
    /// legacy の番号は負の偶数（-2, -4, …。gophertunnel の hasLegacy と同じ）
    pub fn is_legacy_id(id: i32) -> bool {
        id < -1 && id & 1 == 0
    }
    /// 覚える中身があるか
    pub fn any(&self) -> bool {
        Self::is_legacy_id(self.id) && !self.slots.is_empty()
    }
}

fn read_legacy_slots(r: &mut Reader) -> Result<Vec<(u8, u8)>> {
    let n = r.varu32()?;
    if n > 64 {
        return Err(DecodeError("legacy slots が多すぎる".into()));
    }
    let mut out = vec![];
    for _ in 0..n {
        let c = r.u8()?;
        for &sl in r.byte_slice()? {
            // 持ち物 36 + 防具 4 + 左手 1 を越える数は覚えない（読むのは最後まで読む）
            if out.len() < 64 {
                out.push((c, sl));
            }
        }
    }
    Ok(out)
}

/// LegacyRequestID と（あれば）LegacySetItemSlots を読む
fn read_legacy(r: &mut Reader) -> Result<Legacy> {
    let id = r.vari32()?;
    let slots = if r.bool()? { read_legacy_slots(r)? } else { vec![] };
    Ok(Legacy { id, slots })
}

pub struct UseItem {
    pub action: i32,
    pub pos: [i32; 3],
    pub face: u8,
    pub hotbar: i32,
    pub held: HeldItem,
    pub block_rid: u32,
    /// プレイヤーの位置（目の高さ）
    pub player_pos: [f32; 3],
    /// 当てた所（ブロックの中の 0〜1）
    pub click: [f32; 3],
    /// 起こり（1 = 押した・2 = 押し続けの繰り返し。gophertunnel の TriggerType）
    pub trigger: u8,
    /// 客の予測（ClientPrediction）: false = 客は「何も起きない」と見ていて、手元のブロックを変えていない
    pub predicted: bool,
}

impl UseItem {
    /// 客も「何も起きない」と見ている使用。その通りなら返事をしない（blocks/mod.rs の QUIET）
    pub fn quiet(&self) -> bool {
        !self.predicted
    }
}

fn read_use_item(r: &mut Reader) -> Result<UseItem> {
    let action = r.vari32()?;
    let trigger = r.u8()?;
    let pos = r.block_pos()?;
    let face = r.u8()?;
    let hotbar = r.vari32()?;
    let _hand = r.u8()?;
    let held = read_item_instance(r)?;
    let player_pos = r.vec3()?;
    let click = r.vec3()?;
    let block_rid = r.varu32()?;
    let predicted = r.u8().unwrap_or(1) != 0;
    Ok(UseItem { action, pos, face, hotbar, held, block_rid, player_pos, click, trigger, predicted })
}

/// InventoryTransaction の UseItem（type 2）だけ読む。
pub fn read_inventory_transaction(r: &mut Reader) -> Result<Option<UseItem>> {
    let _legacy = r.vari32()?;
    if r.bool()? {
        skip_legacy_slots(r)?;
    }
    let t = r.varu32()?;
    skip_inventory_actions(r)?;
    if t != 2 {
        return Ok(None);
    }
    Ok(Some(read_use_item(r)?))
}

/// InventoryTransaction の中身（UseItem・相手に使う・使うのをやめる）。
pub enum Transaction {
    UseItem(UseItem),
    /// UseItemOnEntity（action 0 = 触る、1 = 攻撃）
    /// click: 当たった所（ClickedPosition。読めなければ None）
    OnEntity { target: u64, action: i32, hotbar: i32, held: HeldItem, click: Option<[f32; 3]> },
    /// NormalTransaction の「捨てる」（Q）: 持ち物（窓 0）の slot から count 個を地面へ
    Drop { slot: u32, count: u16 },
    /// ReleaseItem（action 0 = やめる、1 = 食べ終わる・飲み終わる）
    Release { action: i32, hotbar: i32 },
    /// InventoryMismatch: クライアントが「持ち物がサーバーとずれた」と言ってきた（中身なし）。持ち物を送り直す
    Mismatch,
    Other,
}

/// InventoryTransaction を読む（packet/inventory_transaction.go・protocol/inventory.go）。
/// 2 つ目は LegacyRequestID とその枠（Legacy。持ち物の番号合わせに使う: game/inventory.rs の note_legacy）
pub fn read_transaction(r: &mut Reader) -> Result<(Transaction, Legacy)> {
    let legacy = read_legacy(r)?;
    Ok((read_transaction_body(r)?, legacy))
}

fn read_transaction_body(r: &mut Reader) -> Result<Transaction> {
    let t = r.varu32()?;
    if t == 0 {
        // NormalTransaction（統合版の Q で捨てる。持ち物を開かずに捨てるとこれで来る。12/7 実機で出なかった）
        // 動き: 出どころ（0 入れ物・2 世界）・窓・印（世界 0 = 捨てる）・slot・前の物・後の物
        let n = r.varu32()?;
        if n > 64 {
            return Err(DecodeError("actions が多すぎる".into()));
        }
        let (mut slot, mut count) = (None, None);
        for _ in 0..n {
            let src = r.varu32()?;
            let window = if r.bool()? { Some(r.u8()?) } else { None };
            let flags = if r.bool()? { Some(r.varu32()?) } else { None };
            let sl = r.varu32()?;
            let (_old, _) = read_item_instance_n(r)?;
            let (_new, nc) = read_item_instance_n(r)?;
            match (src, window, flags) {
                (2, _, Some(0) | None) => count = Some(nc),
                (0, Some(0) | None, _) => slot = Some(sl),
                _ => {}
            }
        }
        return Ok(match (slot, count) {
            (Some(slot), Some(count)) if count > 0 => Transaction::Drop { slot, count },
            _ => Transaction::Other,
        });
    }
    skip_inventory_actions(r)?;
    Ok(match t {
        2 => Transaction::UseItem(read_use_item(r)?),
        3 => {
            let target = r.varu64()?;
            let action = r.vari32()?;
            let hotbar = r.vari32()?;
            let _hand = r.u8()?;
            let held = read_item_instance(r)?;
            let _pos = r.vec3();
            let click = r.vec3().ok();
            Transaction::OnEntity { target, action, hotbar, held, click }
        }
        4 => {
            let action = r.vari32()?;
            let hotbar = r.vari32()?;
            Transaction::Release { action, hotbar }
        }
        1 => Transaction::Mismatch,
        _ => Transaction::Other,
    })
}

pub struct BlockAction {
    pub action: i32,
    pub pos: [i32; 3],
    pub face: i32,
}

/// PlayerAuthInput の残り（頭のあと）から、ブロックの操作を読む。
/// 返す: (ブロックの操作, 使う, 入力フラグ, クライアントの tick)
/// 4 つ目の真偽: ItemStackRequest が続く（r はその頭で止めてある。inventory::read_requests_n(r, 1) で読む）
/// legacy: 使う（ItemInteractionData）に付いていた LegacyRequestID とその枠を入れて返す（無ければ触らない）
/// interact: (InteractionModel 0 = タッチ・1 = 照準・2 = クラシック, InteractPitch, InteractYaw) を入れて返す
pub fn read_auth_input_block_actions(r: &mut Reader, legacy: &mut Legacy, interact: &mut (i32, f32, f32)) -> Result<(Vec<BlockAction>, Option<UseItem>, u128, u64, bool, u32)> {
    let n = r.varu32()?;
    if n > 256 {
        return Err(DecodeError("input flags が多すぎる".into()));
    }
    let mut flags = 0u128;
    for _ in 0..n {
        let f = r.vari32()?;
        if (0..128).contains(&f) {
            flags |= 1 << f;
        }
    }
    let input_mode = r.varu32()?;
    r.varu32()?; // play mode
    let model = r.vari32()?; // interaction model
    let ip = r.f32()?;
    let iy = r.f32()?;
    *interact = (model, ip, iy);
    let tick = r.varu64()?;
    r.vec3()?; // delta
    let mut use_item = None;
    if r.bool()? {
        let l = read_legacy(r)?;
        skip_inventory_actions(r)?;
        use_item = Some(read_use_item(r)?);
        r.u8()?; // ClientCooldownState
        *legacy = l;
    }
    if r.bool()? {
        // ItemStackRequest が入っているとき（Q で捨てる・道具が減るなど）は、ここで止めて呼び手が読む。
        // 前は読み捨てていたので、Q で捨てた物が出なかった（12/7 実機）
        return Ok((vec![], use_item, flags, tick, true, input_mode));
    }
    let mut out = vec![];
    if r.bool()? {
        let n = r.varu32()?;
        if n > 64 {
            return Err(DecodeError("block actions が多すぎる".into()));
        }
        for _ in 0..n {
            let action = r.vari32()?;
            let pos = r.block_pos()?;
            let face = r.vari32()?;
            out.push(BlockAction { action, pos, face });
        }
    }
    Ok((out, use_item, flags, tick, false, input_mode))
}

/// PlayerAuthInput の ItemStackRequest（持ち物の操作）を読んだあとに続く、ブロックの操作（壊し始め・壊したと予測 26 など）。
/// 前は持ち物の操作を読んだところで止めて、続くブロックの操作を捨てていた。掘って道具が減る入力には持ち物の操作が入るので、
/// 速く掘ると「壊したと予測」を捨てて、クライアントだけ壊れた表示でサーバーにブロックが残った（12/16 Earth ゴーストブロック）
pub fn read_trailing_block_actions(r: &mut Reader) -> Vec<BlockAction> {
    let mut out = vec![];
    let Ok(true) = r.bool() else { return out };
    let Ok(n) = r.varu32() else { return out };
    if n > 64 {
        return out;
    }
    for _ in 0..n {
        let (Ok(action), Ok(pos), Ok(face)) = (r.vari32(), r.block_pos(), r.vari32()) else { break };
        out.push(BlockAction { action, pos, face });
    }
    out
}

// ---- 入室時の状態（能力・値・持ち物） ----

pub mod id4 {
    pub const UPDATE_ATTRIBUTES: u32 = 29;
    pub const INVENTORY_CONTENT: u32 = 49;
    pub const UPDATE_ABILITIES: u32 = 187;
}

pub mod ability {
    pub const BUILD: u32 = 1 << 0;
    pub const MINE: u32 = 1 << 1;
    pub const DOORS_AND_SWITCHES: u32 = 1 << 2;
    pub const OPEN_CONTAINERS: u32 = 1 << 3;
    pub const ATTACK_PLAYERS: u32 = 1 << 4;
    pub const ATTACK_MOBS: u32 = 1 << 5;
    pub const OPERATOR_COMMANDS: u32 = 1 << 6;
    pub const TELEPORT: u32 = 1 << 7;
    pub const INVULNERABLE: u32 = 1 << 8;
    pub const FLYING: u32 = 1 << 9;
    pub const MAY_FLY: u32 = 1 << 10;
    pub const INSTANT_BUILD: u32 = 1 << 11;
    /// 壁・床をすり抜ける（スペクテイター）
    pub const NO_CLIP: u32 = 1 << 17;
    /// アドオンが外せる印（karo.abilities.set）: 建てる・壊す・扉とスイッチ・入れ物・人を殴る・モブを殴る
    pub const KARO_DENIABLE: u32 = BUILD | MINE | DOORS_AND_SWITCHES | OPEN_CONTAINERS | ATTACK_PLAYERS | ATTACK_MOBS;
    /// AbilityCount - 1（全部の能力を「この層で決める」）
    pub const ALL: u32 = (1 << 20) - 1;
}

/// UpdateAbilities（基本の層 1 つ）。protocol/ability.go
pub fn update_abilities(unique_id: i64, values: u32, player_perm: u8, command_perm: u8) -> Vec<u8> {
    update_abilities_spectator(unique_id, values, None, player_perm, command_perm)
}

/// スペクテイターの層（type 2）。BDS 1.26.70.3: 決める能力 0x20f3f（建てる〜殴る・無敵・飛ぶ・飛べる・すぐ建てる・すり抜け）、
/// 値は 無敵・飛んでいる・すり抜け だけ（飛べる MAY_FLY は false なので、ジャンプ 2 回で飛ぶのをやめられない）
pub const SPECTATOR_LAYER_ABILITIES: u32 = 0x20f3f;
pub const SPECTATOR_LAYER_VALUES: u32 = ability::INVULNERABLE | ability::FLYING | ability::NO_CLIP;

/// UpdateAbilities。spectator があればスペクテイターの層を基本の層の前に（BDS と同じ並び）
pub fn update_abilities_spectator(unique_id: i64, values: u32, spectator: Option<u32>, player_perm: u8, command_perm: u8) -> Vec<u8> {
    packet(id4::UPDATE_ABILITIES, |w| {
        w.i64(unique_id).u8(player_perm).u8(command_perm);
        w.varu32(1 + spectator.is_some() as u32); // layers
        if let Some(v) = spectator {
            w.u16(2).u32(SPECTATOR_LAYER_ABILITIES).u32(v).f32(0.0).f32(0.0).f32(0.0);
        }
        w.u16(1).u32(ability::ALL).u32(values).f32(0.05).f32(1.0).f32(0.1); // base: fly 0.05, vertical 1.0, walk 0.1
    })
}

pub struct Attr<'a> {
    pub name: &'a str,
    pub min: f32,
    pub max: f32,
    pub value: f32,
    pub default: f32,
}

/// 属性の修正（AttributeModifier）。id・名前・量・演算（2 = 掛ける）・相手（2）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttrMod {
    pub id: &'static str,
    pub name: &'static str,
    pub amount: f32,
}

/// UpdateAttributes。protocol/attribute.go
pub fn update_attributes(runtime_id: u64, attrs: &[Attr], tick: u64) -> Vec<u8> {
    update_attributes_mods(runtime_id, attrs, &[], tick)
}

/// UpdateAttributes。minecraft:movement には mods（速さの効果の修正）を付ける。
/// BDS 1.26.70.3 は移動速度上昇・低下の修正を値と一緒に送る。付けないと、クライアントは走るときに
/// 修正の無い元の値から走りの速さを計算し直すので、効果があっても走る速さが遅いままになる（12/14 ビーコン）
pub fn update_attributes_mods(runtime_id: u64, attrs: &[Attr], mods: &[AttrMod], tick: u64) -> Vec<u8> {
    packet(id4::UPDATE_ATTRIBUTES, |w| {
        w.varu64(runtime_id).varu32(attrs.len() as u32);
        for a in attrs {
            w.f32(a.min).f32(a.max).f32(a.value).f32(a.min).f32(a.max).f32(a.default).string(a.name);
            if a.name == "minecraft:movement" {
                w.varu32(mods.len() as u32);
                for m in mods {
                    w.string(m.id).string(m.name).f32(m.amount).i32(2).i32(2).bool(false);
                }
            } else {
                w.varu32(0);
            }
        }
        w.varu64(tick);
    })
}

/// 中身の無い InventoryContent。
pub fn inventory_empty(window: u32, size: usize) -> Vec<u8> {
    packet(id4::INVENTORY_CONTENT, |w| {
        w.varu32(window).varu32(size as u32);
        for _ in 0..size {
            write_empty_item_instance(w);
        }
        w.u8(0).bool(false); // container: id 0, dynamic id 無し
        write_empty_item_instance(w); // storage item
    })
}

// ---- プレイヤーの状態（重力など）・入れ物・コマンド ----

pub mod id5 {
    pub const SET_TIME: u32 = 10;
    pub const INTERACT: u32 = 33;
    pub const SET_ACTOR_DATA: u32 = 39;
    pub const LEVEL_EVENT_GENERIC: u32 = 124;
    pub const UPDATE_SUB_CHUNK_BLOCKS: u32 = 172;
    pub const CONTAINER_OPEN: u32 = 46;
    pub const CONTAINER_CLOSE: u32 = 47;
    pub const SET_PLAYER_GAME_TYPE: u32 = 62;
    pub const AVAILABLE_COMMANDS: u32 = 76;
    pub const COMMAND_REQUEST: u32 = 77;
    pub const ITEM_STACK_REQUEST: u32 = 147;
    pub const ITEM_STACK_RESPONSE: u32 = 148;
}

/// プレイヤーの entity metadata（dragonfly の parseEntityMetadata と同じ項目）。
/// 重力（HasGravity）が無いと、クライアントは落ちずに浮いたままになる。
pub fn write_player_metadata(w: &mut Writer, name: Option<&str>) {
    write_player_metadata_with(w, name, &PlayerMeta::default());
}

/// 変わるプレイヤーの状態（燃える・しゃがむ・走る・食べる・透明・息・効果の色）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerMeta {
    /// 基本のフラグに足すもの（0 燃える・1 しゃがむ・3 走る・4 使っている・5 透明・57 泳ぐ）
    pub extra_flags: i64,
    /// 息をしている（水の中では false）
    pub breathing: bool,
    pub air: i16,
    pub air_max: i16,
    /// 見える効果の並び（131 = VisibleMobEffects。effects::Effects::visible）
    pub effect_bits: i64,
    /// 粒の色と「ビーコンの効果だけか」（Java 版のクライアント用。統合版には送らない）
    pub effect_colour: i32,
    pub effect_ambient: bool,
    /// 64 番以降のフラグ（71 盾で守る = 1 << 7）
    pub flags2: i64,
    /// 重力と当たり判定を外す（スペクテイター）
    pub ghost: bool,
    /// 乗っている（席の位置・向きを固定する角度）。フラグ 2 = 乗っている、56 = 席の位置、57/58 = 向きの固定
    pub seat: Option<([f32; 3], Option<f32>)>,
    /// 席の rotate_rider_by（59/60）
    pub seat_rot: Option<f32>,
    /// 眠っているベッド（頭の側の位置）。PlayerFlags（26）の眠る（1 << 1）と BedPosition（28）
    pub bed: Option<[i32; 3]>,
    /// 凍え（0〜140。FreezingEffectStrength（120）= 凍え ÷ 140。画面の霜と震え）
    pub freeze: u8,
    /// 体の高さ（BoundingBoxHeight 54）。立つ 1.8・しゃがむ 1.49・泳ぐ/這う 0.6（12/13 BDS 1.26.70.3 で撮った）
    pub height: f32,
}

/// 立っているときの体の高さ
pub const PLAYER_HEIGHT: f32 = 1.8;

impl Default for PlayerMeta {
    fn default() -> Self {
        Self { extra_flags: 0, breathing: true, air: 300, air_max: 300, effect_bits: 0, effect_colour: 0, effect_ambient: false, flags2: 0, ghost: false, seat: None, seat_rot: None, bed: None, freeze: 0, height: PLAYER_HEIGHT }
    }
}

/// 全部の形（AddPlayer・入った直後）。BDS 1.26.70.3 は体の大きさを CollisionBox（130）= [0.6, 1.8, 0] で送り、
/// 幅・高さ（53・54）は送らない（高さが既定と違うときだけ 54）。
pub fn write_player_metadata_with(w: &mut Writer, name: Option<&str>, m: &PlayerMeta) {
    write_player_metadata_inner(w, name, m, true, m.height != PLAYER_HEIGHT);
}

/// 変わったときの形。BDS は幅（53）も CollisionBox も送らず、高さ（54）は変わったときだけ送る。
/// 送るたびに高さを入れると、クライアントは体を立った大きさに戻す（12/13 資源4: しゃがんで 1.5 マスに入れない・
/// 這って 1 マスを通れない・扉に重なれず弾かれる）
pub fn write_player_metadata_update(w: &mut Writer, m: &PlayerMeta, send_height: bool) {
    write_player_metadata_inner(w, None, m, false, send_height);
}

fn write_player_metadata_inner(w: &mut Writer, name: Option<&str>, m: &PlayerMeta, full: bool, send_height: bool) {
    // フラグ: 名札 14・常に名札 15・登れる 19・息をしている 35・当たり 48・重力 49
    // スペクテイターは当たり（48）だけ外す。重力（49）は BDS 1.26.70.3 も残す
    let body: i64 = if m.ghost { 1 << 49 } else { (1 << 48) | (1 << 49) };
    let riding: i64 = if m.seat.is_some() { 1 << 2 } else { 0 };
    let flags: i64 = (1 << 14) | (1 << 15) | (1 << 19) | (if m.breathing { 1 << 35 } else { 0 }) | body | m.extra_flags | riding;
    let lock = m.seat.and_then(|s| s.1);
    let n = 10 + name.is_some() as u32 + 5 * m.seat.is_some() as u32 + full as u32 + send_height as u32;
    // 型は varu32 のあとに同じ値の u8（legacy）。キーは小さい順。
    let ty = |w: &mut Writer, key: u32, t: u32| {
        w.varu32(key).varu32(t).u8(t as u8);
    };
    w.varu32(n);
    ty(w, 0, 7);
    w.vari64(flags); // flags (int64)
    ty(w, 3, 0);
    w.u8(0); // color index
    if let Some(name) = name {
        ty(w, 4, 4);
        w.string(name); // name tag
    }
    ty(w, 7, 1);
    w.i16(m.air); // air supply (int16)
    ty(w, 26, 0);
    w.u8(if m.bed.is_some() { 1 << 1 } else { 0 }); // PlayerFlags（眠る）
    ty(w, 28, 6);
    w.block_pos(m.bed.unwrap_or([0, 0, 0])); // BedPosition
    ty(w, 42, 1);
    w.i16(m.air_max); // air supply max
    if send_height {
        ty(w, 54, 3);
        w.f32(m.height); // BoundingBoxHeight
    }
    // 席（BDS 1.26.70.3 で撮った 12/13）: 56 席の位置（seats.position + 目の高さ 1.22）・57 向きを固定するか・
    // 58 固定の角度（lock_rider_rotation。無ければ 181）・59 向きを回すか・60 回す角度（rotate_rider_by。無ければ 0）
    if let Some((seat, _)) = m.seat {
        ty(w, 56, 8);
        w.vec3(seat);
        ty(w, 57, 0);
        w.u8(lock.is_some() as u8);
        ty(w, 58, 3);
        w.f32(lock.unwrap_or(181.0));
        ty(w, 59, 0);
        w.u8(m.seat_rot.is_some() as u8);
        ty(w, 60, 3);
        w.f32(m.seat_rot.unwrap_or(0.0));
    }
    ty(w, 81, 0);
    w.u8(1); // 名札を常に出す（BDS のプレイヤーと同じ）
    // flags（64 番以降）。BDS 26.70.3 はいつも送る（89 HiddenWhenInvisible・109 PushTowardsClosestSpace が立っている）。
    // 前は 0 のとき送らず、盾を下ろした（72 が消えた）ことがクライアントへ届かなかった
    ty(w, 92, 7);
    w.vari64(m.flags2 | (1 << 25) | (1 << 45));
    ty(w, 120, 3);
    w.f32(m.freeze as f32 / 140.0); // FreezingEffectStrength（BDS 1.26.70 で 1 tick に 1/140 ずつ増えるのを見た）
    if full {
        ty(w, 130, 8);
        w.vec3([0.6, PLAYER_HEIGHT, 0.0]); // CollisionBox（幅・高さ・0）
    }
    ty(w, 131, 7);
    w.vari64(m.effect_bits); // VisibleMobEffects（効果の粒。BDS 1.26.70.3 は 8・9 番を送らない）
}

/// SetActorData（状態つき・全部の形。見えるようになった人・眠っている人）
pub fn set_actor_data_player_meta(runtime_id: u64, tick: u64, m: &PlayerMeta) -> Vec<u8> {
    packet(id5::SET_ACTOR_DATA, |w| {
        w.varu64(runtime_id);
        write_player_metadata_with(w, None, m);
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

/// SetActorData（状態が変わった。高さ 54 は send_height のときだけ）
pub fn set_actor_data_player_update(runtime_id: u64, tick: u64, m: &PlayerMeta, send_height: bool) -> Vec<u8> {
    packet(id5::SET_ACTOR_DATA, |w| {
        w.varu64(runtime_id);
        write_player_metadata_update(w, m, send_height);
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

/// SetActorLink（type 0 = 外す・1 = 操る人・2 = 乗っているだけ）。protocol/entity_link.go
pub fn set_actor_link(ridden: i64, rider: i64, ty: u8, immediate: bool, rider_initiated: bool) -> Vec<u8> {
    packet(41, |w| {
        w.vari64(ridden).vari64(rider).u8(ty).bool(immediate).bool(rider_initiated).f32(0.0);
    })
}

/// SetActorMotion（ノックバック）。packet/set_actor_motion.go
pub fn set_actor_motion(runtime_id: u64, v: [f32; 3], tick: u64) -> Vec<u8> {
    // チート対策: サーバーが動かした分は、動きの検査で許す（ノックバック・爆発など）
    crate::game::anticheat::movement::note_motion(runtime_id, v);
    packet(40, |w| {
        w.varu64(runtime_id).vec3(v).varu64(tick);
    })
}

/// Animate（1 = 腕を振る、4 = クリティカルの粒、5 = エンチャントの粒）。packet/animate.go
pub fn animate(action: u8, runtime_id: u64, data: f32) -> Vec<u8> {
    packet(44, |w| {
        w.u8(action).varu64(runtime_id).f32(data).bool(false).u8(0);
    })
}

pub fn set_actor_data_player(runtime_id: u64, tick: u64) -> Vec<u8> {
    packet(id5::SET_ACTOR_DATA, |w| {
        w.varu64(runtime_id);
        write_player_metadata(w, None);
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

/// 名札つきの SetActorData（BDS は入ったあと、自分の名前を 1 回送る）
pub fn set_actor_data_player_named(runtime_id: u64, tick: u64, name: &str) -> Vec<u8> {
    packet(id5::SET_ACTOR_DATA, |w| {
        w.varu64(runtime_id);
        write_player_metadata(w, Some(name));
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

pub fn set_player_game_type(mode: i32) -> Vec<u8> {
    packet(id5::SET_PLAYER_GAME_TYPE, |w| {
        w.vari32(mode);
    })
}

/// Interact の action（6 = 持ち物を開く）
/// Interact（action と相手の runtime id。4 = カーソルを合わせた（MouseOverEntity）は相手の番号を見る）
pub fn read_interact(r: &mut Reader) -> Result<(u8, u64)> {
    let a = r.u8()?;
    let t = r.varu64().unwrap_or(0);
    Ok((a, t))
}

/// 自分の SetActorData: 触るボタンの文字（100 InteractText）と 141（BDS 1.26.70.3: 触れる相手に合わせると 0、外れると 2。u8）。
/// クライアントはこの文字が空だと相手に「触る」（InventoryTransaction の ItemUseOnEntity Interact）を送らない
pub fn set_interact_text(runtime_id: u64, tick: u64, text: &str) -> Vec<u8> {
    packet(id5::SET_ACTOR_DATA, |w| {
        w.varu64(runtime_id);
        w.varu32(2);
        w.varu32(100).varu32(4).u8(4);
        w.string(text);
        w.varu32(141).varu32(0).u8(0);
        w.u8(if text.is_empty() { 2 } else { 0 });
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

pub fn container_open(window: u8, ty: u8, pos: [i32; 3], unique_id: i64) -> Vec<u8> {
    packet(id5::CONTAINER_OPEN, |w| {
        w.u8(window).u8(ty).block_pos(pos).vari64(unique_id);
    })
}

pub fn read_container_close(r: &mut Reader) -> Result<(u8, u8)> {
    Ok((r.u8()?, r.u8()?))
}

pub fn container_close(window: u8, ty: u8, server_side: bool) -> Vec<u8> {
    packet(id5::CONTAINER_CLOSE, |w| {
        w.u8(window).u8(ty).bool(server_side);
    })
}

/// ItemStackRequest の最初の要求の番号と、要求の数。
pub fn read_item_stack_request_ids(r: &mut Reader) -> Result<(u32, i32)> {
    let n = r.varu32()?;
    let id = if n > 0 { r.vari32()? } else { 0 };
    Ok((n, id))
}

/// ItemStackResponse（成功・入れ物の情報なし＝クライアントの予測をそのまま認める）。
pub fn item_stack_ok(request_id: i32) -> Vec<u8> {
    packet(id5::ITEM_STACK_RESPONSE, |w| {
        w.varu32(1).u8(0).vari32(request_id).bool(false);
    })
}

/// CommandRequest のコマンド行。
pub fn read_command_request(r: &mut Reader) -> Result<String> {
    r.string()
}

pub mod arg {
    pub const VALID: u32 = 0x100000;
    pub const ENUM: u32 = 0x200000;
    pub const INT: u32 = 1;
    pub const FLOAT: u32 = 3;
    pub const TARGET: u32 = 8;
    pub const STRING: u32 = 56;
    pub const POSITION: u32 = 65;
    pub const MESSAGE: u32 = 67;
    pub const RAW_TEXT: u32 = 70;
}

pub enum ParamType {
    Basic(u32),
    /// 選択肢（列挙の名前, 値）
    Enum(&'static str, &'static [&'static str]),
}

pub struct Param {
    pub name: &'static str,
    pub ty: ParamType,
    pub optional: bool,
}

pub struct CommandDef {
    /// "any" か "gamedirectors"（オペレーター）など
    pub permission: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub overloads: Vec<Vec<Param>>,
}

/// AvailableCommands。protocol/command.go
pub fn available_commands(cmds: &[CommandDef]) -> Vec<u8> {
    // 列挙の値と列挙をまとめる
    let mut values: Vec<&str> = vec![];
    let mut enums: Vec<(&str, Vec<u32>)> = vec![];
    let mut enum_index = |name: &'static str, vals: &[&'static str], values: &mut Vec<&'static str>| -> u32 {
        if let Some(i) = enums.iter().position(|(n, _)| *n == name) {
            return i as u32;
        }
        let idx = vals
            .iter()
            .map(|v| match values.iter().position(|x| x == v) {
                Some(i) => i as u32,
                None => {
                    values.push(v);
                    (values.len() - 1) as u32
                }
            })
            .collect();
        enums.push((name, idx));
        (enums.len() - 1) as u32
    };
    let mut types: Vec<Vec<Vec<u32>>> = vec![];
    let mut vals: Vec<&'static str> = vec![];
    for c in cmds {
        types.push(
            c.overloads
                .iter()
                .map(|o| {
                    o.iter()
                        .map(|p| match &p.ty {
                            ParamType::Basic(t) => arg::VALID | t,
                            ParamType::Enum(n, v) => arg::VALID | arg::ENUM | enum_index(n, v, &mut vals),
                        })
                        .collect()
                })
                .collect(),
        );
    }
    values.extend(vals);
    packet(id5::AVAILABLE_COMMANDS, |w| {
        w.varu32(values.len() as u32);
        for v in &values {
            w.string(v);
        }
        w.varu32(0).varu32(0); // chained subcommand values, suffixes
        w.varu32(enums.len() as u32);
        for (n, idx) in &enums {
            w.string(n).varu32(idx.len() as u32);
            for i in idx {
                w.u32(*i);
            }
        }
        w.varu32(0); // chained subcommands
        w.varu32(cmds.len() as u32);
        for (c, ts) in cmds.iter().zip(&types) {
            w.string(c.name).string(c.description).u16(0).string(c.permission).u32(u32::MAX).varu32(0);
            w.varu32(c.overloads.len() as u32);
            for (o, t) in c.overloads.iter().zip(ts) {
                w.bool(false).varu32(o.len() as u32);
                for (p, ty) in o.iter().zip(t) {
                    w.string(p.name).u32(*ty).bool(p.optional).u8(0);
                }
            }
        }
        w.varu32(0).varu32(0); // dynamic enums, constraints
    })
}

// ---- 入室時の世界の設定 ----

pub mod id6 {
    pub const SET_HEALTH: u32 = 42;
    pub const SET_SPAWN_POSITION: u32 = 43;
    pub const PLAYER_HOT_BAR: u32 = 48;
    pub const SET_COMMANDS_ENABLED: u32 = 59;
    pub const SET_DIFFICULTY: u32 = 60;
    pub const UPDATE_ADVENTURE_SETTINGS: u32 = 188;
}

/// SetSpawnPosition（type 0 = プレイヤー, 1 = ワールド）
pub fn set_spawn_position(ty: i32, pos: [i32; 3], dim: i32, spawn: [i32; 3]) -> Vec<u8> {
    packet(id6::SET_SPAWN_POSITION, |w| {
        w.vari32(ty).block_pos(pos).vari32(dim).block_pos(spawn);
    })
}

pub fn set_difficulty(d: u32) -> Vec<u8> {
    packet(id6::SET_DIFFICULTY, |w| {
        w.varu32(d);
    })
}

pub fn set_commands_enabled(on: bool) -> Vec<u8> {
    packet(id6::SET_COMMANDS_ENABLED, |w| {
        w.bool(on);
    })
}

pub fn update_adventure_settings(no_pvm: bool, no_mvp: bool, immutable_world: bool, show_name_tags: bool, auto_jump: bool) -> Vec<u8> {
    packet(id6::UPDATE_ADVENTURE_SETTINGS, |w| {
        w.bool(no_pvm).bool(no_mvp).bool(immutable_world).bool(show_name_tags).bool(auto_jump);
    })
}

pub fn player_hot_bar(slot: u32, window: u8, select: bool) -> Vec<u8> {
    packet(id6::PLAYER_HOT_BAR, |w| {
        w.varu32(slot).u8(window).bool(select);
    })
}

pub fn set_health(h: i32) -> Vec<u8> {
    packet(id6::SET_HEALTH, |w| {
        w.vari32(h);
    })
}

/// LevelEvent（2001 = ブロックが壊れる粒と音、data はブロック）
pub fn level_event(event: i32, pos: [f32; 3], data: i32) -> Vec<u8> {
    packet(25, |w| {
        w.vari32(event).vec3(pos).vari32(data);
    })
}

/// LevelEventGeneric（124）。中身は名前つきの NBT のタグを並べて 0 で終える（compound の頭は無い）
pub fn level_event_generic(event: i32, tags: &[(&str, nbt::Value)]) -> Vec<u8> {
    packet(124, |w| {
        w.vari32(event);
        for (name, v) in tags {
            match v {
                nbt::Value::Int(x) => {
                    w.u8(3).string(name).vari32(*x);
                }
                nbt::Value::Float(x) => {
                    w.u8(5).string(name).f32(*x);
                }
                _ => {}
            }
        }
        w.u8(0);
    })
}

/// エンダーマンなどが跳んだ道筋の粒（2023 ParticlesTeleportTrail。BDS 1.26.66 で撮った並びと値: Count 128・DirScale 0.2）
pub fn teleport_trail(start: [f32; 3], end: [f32; 3], width: f32, height: f32) -> Vec<u8> {
    level_event_generic(
        2023,
        &[
            ("Count", nbt::Value::Int(128)),
            ("DirScale", nbt::Value::Float(0.2)),
            ("Endx", nbt::Value::Float(end[0])),
            ("Endy", nbt::Value::Float(end[1])),
            ("Endz", nbt::Value::Float(end[2])),
            ("Startx", nbt::Value::Float(start[0])),
            ("Starty", nbt::Value::Float(start[1])),
            ("Startz", nbt::Value::Float(start[2])),
            ("Variationx", nbt::Value::Float(width)),
            ("Variationy", nbt::Value::Float(height)),
        ],
    )
}

/// 入力の印（PlayerAuthInput の InputData の番号）
pub mod input {
    pub const SNEAKING: u32 = 8;
    pub const SPRINTING: u32 = 20;
    pub const START_SPRINTING: u32 = 25;
    pub const STOP_SPRINTING: u32 = 26;
    pub const START_SNEAKING: u32 = 27;
    pub const STOP_SNEAKING: u32 = 28;
    pub const START_SWIMMING: u32 = 29;
    pub const STOP_SWIMMING: u32 = 30;
    pub const START_CRAWLING: u32 = 40;
    pub const STOP_CRAWLING: u32 = 41;
    pub const START_GLIDING: u32 = 32;
    pub const STOP_GLIDING: u32 = 33;
    pub const PERFORM_ITEM_INTERACTION: u32 = 34;
    pub const START_FLYING: u32 = 42;
    pub const STOP_FLYING: u32 = 43;
    pub const START_USING_ITEM: u32 = 53;
    pub const HORIZONTAL_COLLISION: u32 = 49;
    pub const START_SPIN_ATTACK: u32 = 56;
    pub const STOP_SPIN_ATTACK: u32 = 57;
    pub const JUMPING: u32 = 6;
    /// 乗り物をクライアントが予測して動かしている（この間の PlayerAuthInput の位置は乗り物の位置）
    pub const CLIENT_PREDICTED_VEHICLE: u32 = 45;
    pub const JUMP_DOWN: u32 = 3;
    pub const SNEAK_DOWN: u32 = 9;
    pub const SPRINT_DOWN: u32 = 4;
    pub const UP: u32 = 10;
    pub const DOWN: u32 = 11;
    pub const LEFT: u32 = 12;
    pub const RIGHT: u32 = 13;
    /// サーバーが送った移動（MovePlayer）を当てた
    pub const HANDLED_TELEPORT: u32 = 37;
    pub const MISSED_SWING: u32 = 39;
    pub const START_JUMPING: u32 = 31;
    pub const VERTICAL_COLLISION: u32 = 50;
    /// 26.70 から: 左手と持ち替えるキー（1.26.66 の InternalUpdate と同じ位置）
    pub const SWAP_OFFHAND: u32 = 65;
}

/// 翻訳つきのメッセージ（クライアントの言語で出る。例: death.attack.fall）
pub fn text_translate(key: &str, params: &[&str]) -> Vec<u8> {
    packet(id::TEXT, |w| {
        w.bool(true).u8(2).u8(2).string(key);
        w.varu32(params.len() as u32);
        for p in params {
            w.string(p);
        }
        w.string("").string("").bool(false);
    })
}

/// ActorEvent（2 = 痛がる、3 = 死ぬ）
pub fn actor_event(rid: u64, event: u8, data: i32) -> Vec<u8> {
    packet(27, |w| {
        w.varu64(rid).u8(event).vari32(data).bool(false);
    })
}

/// Respawn（state 1 = 出られる）
pub fn respawn(pos: [f32; 3], state: u8, rid: u64) -> Vec<u8> {
    packet(45, |w| {
        w.vec3(pos).u8(state).varu64(rid);
    })
}

pub fn read_respawn_state(r: &mut Reader) -> Result<u8> {
    r.vec3()?;
    r.u8()
}

pub fn health_attr(rid: u64, health: f32, tick: u64) -> Vec<u8> {
    update_attributes(rid, &[Attr { name: "minecraft:health", min: 0.0, max: 20.0, value: health.max(0.0).ceil(), default: 20.0 }], tick)
}

/// Transfer（別のサーバーへ。同じサーバーへ送ると入り直しになる）
pub fn transfer(address: &str, port: u16) -> Vec<u8> {
    packet(85, |w| {
        w.string(address).u16(port).bool(false).bool(false);
    })
}

/// PlayerHotBar（持つ場所を変える）
pub fn player_hotbar(slot: u32) -> Vec<u8> {
    packet(48, |w| {
        w.varu32(slot).u8(0).bool(true);
    })
}

/// ChangeDimension（61）: 次元を変える。位置は足（BDS 1.26.66 と同じ）。loading_screen は毎回ちがう番号
/// （gophertunnel protocol/packet/change_dimension.go: varint32 次元・vec3 位置・bool リスポーンか・Optional[uint32]）
pub fn change_dimension(dim: i32, pos: [f32; 3], respawn: bool, loading_screen: u32) -> Vec<u8> {
    packet(61, |w| {
        w.vari32(dim).vec3(pos).bool(respawn).bool(true).u32(loading_screen);
    })
}

/// DimensionData（180）: 独自の次元（registerCustomDimension）の表。登録があるときだけ StartGame の前に送る。
/// BDS 1.26.66 で撮った値: 高さ −64〜（幅 384）・生成 5（void）・番号 1000〜・登録したパックの UUID・既定のバイオーム
/// minecraft:ocean・雲の高さ 128・雲なし（並びは gophertunnel protocol/world.go の DimensionDefinition）。
///
/// overworld = Some((下端, 上端の次, パックの UUID)): 地上の高さを変えたとき（server.properties の world-min-y・world-max-y）は、
/// minecraft:overworld の行も入れる。値は Geyser（GeyserSession#connect）と同じ: 生成 5（void）・種類 3・送っているパックの UUID・
/// 既定のバイオーム ""・雲 192 で雲あり。
/// 12/21 Earth で種類 0・生成 1・パックなし・"minecraft:plains" を送ったら、26.71 の実機が Spawning で切れた（Ladder・
/// InitialConnection-65）。Geyser 71a89248「Extended overworld height crashing 26.20 clients on join」が種類 0 → 3 で直した同じ落ち方
/// （gophertunnel の注記も「0〜2 は上書きできない」）。パックの UUID は 5da8f379、バイオーム "" は 4c345fbe で Geyser が足したもの。
pub fn dimension_data(list: &[(i32, &str, [u8; 16])], overworld: Option<(i32, i32, [u8; 16])>) -> Vec<u8> {
    packet(180, |w| {
        w.varu32(list.len() as u32 + overworld.is_some() as u32);
        if let Some((lo, hi, pack)) = overworld {
            w.string("minecraft:overworld").vari32(lo).vari32(hi - lo).vari32(5).vari32(3).uuid(pack).string("").vari32(192).bool(true);
        }
        for (id, name, pack) in list {
            w.string(name).vari32(-64).vari32(384).vari32(5).vari32(*id).uuid(*pack).string("minecraft:ocean").vari32(128).bool(false);
        }
    })
}

/// PlayerAction（36）をサーバーから（dragonfly と同じく DimensionChangeDone = 14 を先に送る）
pub fn player_action(runtime_id: u64, action: i32) -> Vec<u8> {
    packet(36, |w| {
        w.varu64(runtime_id).vari32(action).block_pos([0, 0, 0]).block_pos([0, 0, 0]).vari32(0);
    })
}

/// SetLastHurtBy（96）: 最後に傷を付けた物の ActorType（mobs::defs::actor_type）。BDS は傷を受けるたびに送る
pub fn set_last_hurt_by(actor_type: i32) -> Vec<u8> {
    packet(96, |w| {
        w.vari32(actor_type);
    })
}

#[cfg(test)]
mod publisher_saved_tests {
    /// BDS 1.26.66（client-side-chunk-generation-enabled=true）が送った NetworkChunkPublisherUpdate と同じバイト列になる（12/12 撮った）
    #[test]
    fn same_bytes_as_bds() {
        let bds = "ce018280043780020f0000000c000e010e000a070e070a000c070a010e050c010a050e030c050a030c03";
        let bds: Vec<u8> = (0..bds.len()).step_by(2).map(|i| u8::from_str_radix(&bds[i..i + 2], 16).unwrap()).collect();
        let saved = [(6, 0), (7, -1), (7, 0), (5, -4), (7, -4), (5, 0), (6, -4), (5, -1), (7, -3), (6, -1), (5, -3), (7, -2), (6, -3), (5, -2), (6, -2)];
        let ours = super::network_chunk_publisher_update_saved([103, 32769, -28], 256, &saved);
        assert!(ours.ends_with(&bds), "{ours:02x?}");
        // 印が無いときは 0 個（false の BDS と同じ形）
        assert!(super::network_chunk_publisher_update([103, 32769, -28], 256).ends_with(&[0x80, 0x02, 0, 0, 0, 0]));
    }
}

#[cfg(test)]
mod dimension_data_tests {
    /// 地上の高さを変えたときの minecraft:overworld の行が Geyser（GeyserSession#connect）と同じ値:
    /// 生成 5・種類 3（0 だと 26.20 以降の実機が入る途中で落ちる）・パックの UUID・既定のバイオーム ""・雲 192・雲あり
    #[test]
    fn overworld_row_like_geyser() {
        let pack = [7u8; 16];
        let p = super::dimension_data(&[], Some((-64, 496, pack)));
        let mut w = crate::proto::io::Writer::new();
        w.varu32(1).string("minecraft:overworld").vari32(-64).vari32(560).vari32(5).vari32(3).uuid(pack).string("").vari32(192).bool(true);
        let want = w.into_inner();
        assert!(p.ends_with(&want), "{p:02x?}");
    }
}

#[cfg(test)]
mod use_item_prediction_tests {
    /// 客の予測（BlockRuntimeID のあとの 1 バイト）を読む: 0 = 失敗と見た（何も起きなければ返事をしない）。無ければ成功と見る
    #[test]
    fn quiet_only_when_client_predicts_failure() {
        let use_item = |tail: &[u8]| {
            let mut w = crate::proto::io::Writer::new();
            w.vari32(0).u8(2).block_pos([1, 100, -3]).u8(1).vari32(0).u8(0); // 押しっぱなし・上の面
            w.u8(1).u8(0).u8(64).u8(0).varu32(0).u8(0).varu32(0).byte_slice(&[]); // 手の物
            w.vec3([1.5, 102.6, -2.5]).vec3([0.5, 1.0, 0.5]).varu32(7).bytes(tail);
            let b = w.into_inner();
            super::read_use_item(&mut crate::proto::io::Reader::new(&b)).unwrap()
        };
        let u = use_item(&[0, 0]);
        assert_eq!((u.pos, u.trigger, u.block_rid, u.quiet()), ([1, 100, -3], 2, 7, true));
        assert!(!use_item(&[1, 0]).quiet());
        assert!(!use_item(&[]).quiet());
    }
}
