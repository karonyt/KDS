//! 残りのバニラのコマンド: camera・inputpermission・playanimation・transfer・reloadconfig・reload・tickingarea。
//! 返事の翻訳キーは BDS の en_US.lang と同じ。

use super::cmd_parse::Args;
use super::commands::{block_of, join_names, player_targets, resolve, syntax, targets, Ctx, Ent, Out, W};
use super::world_state::TickingArea;
use crate::proto::io::Writer;
use crate::proto::packets::packet;
use crate::sv;

// ---- パケット ----

const ID_ANIMATE_ENTITY: u32 = 158;
const ID_INPUT_LOCKS: u32 = 196;
const ID_CAMERA_INSTRUCTION: u32 = 300;
const ID_CAMERA_AIM_ASSIST: u32 = 316;
const ID_CONTROL_SCHEME_SET: u32 = 327;

/// CameraPresets（BDS のもの）の並び。番号はこの順。
const PRESETS: &[&str] = &["minecraft:first_person", "minecraft:fixed_boom", "minecraft:follow_orbit", "minecraft:free", "minecraft:third_person", "minecraft:third_person_front"];

const EASES: &[&str] = &[
    "linear", "spring", "in_quad", "out_quad", "in_out_quad", "in_cubic", "out_cubic", "in_out_cubic", "in_quart", "out_quart", "in_out_quart", "in_quint", "out_quint",
    "in_out_quint", "in_sine", "out_sine", "in_out_sine", "in_expo", "out_expo", "in_out_expo", "in_circ", "out_circ", "in_out_circ", "in_bounce", "out_bounce",
    "in_out_bounce", "in_back", "out_back", "in_out_back", "in_elastic", "out_elastic", "in_out_elastic",
];

#[derive(Default)]
struct CamSet {
    preset: u32,
    ease: Option<(u8, f32)>,
    pos: Option<[f32; 3]>,
    rot: Option<[f32; 2]>,
    facing: Option<[f32; 3]>,
    view: Option<[f32; 2]>,
    entity_offset: Option<[f32; 3]>,
    default: bool,
}

/// CameraInstruction の中身（1.26.66: Set・Clear・Fade・Target・RemoveTarget・FieldOfView・Spline・AttachToEntity・DetachFromEntity の順に「有る」印つき）
enum Cam {
    Set(CamSet),
    Clear,
    Fade { time: Option<[f32; 3]>, colour: Option<[f32; 3]> },
    /// fov_set・fov_clear（ease は名前の文字のまま送る）
    Fov { fov: f32, time: f32, ease: &'static str, clear: bool },
    Attach(i64),
    Detach,
}

/// 画面を暗くして戻す（時間は 入る・そのまま・戻る の秒。サーバー移動の切り替え: src/game/moving.rs）
pub(crate) fn camera_fade_pk(time: [f32; 3]) -> Vec<u8> {
    camera_pk(&Cam::Fade { time: Some(time), colour: Some([0.0; 3]) })
}

pub(crate) fn camera_clear_pk() -> Vec<u8> {
    camera_pk(&Cam::Clear)
}

fn camera_pk(c: &Cam) -> Vec<u8> {
    packet(ID_CAMERA_INSTRUCTION, |w| {
        // Set
        match c {
            Cam::Set(s) => {
                w.bool(true).u32(s.preset);
                opt(w, s.ease, |w, (t, d)| {
                    w.u8(t).f32(d);
                });
                opt(w, s.pos, |w, p| {
                    w.f32(p[0]).f32(p[1]).f32(p[2]);
                });
                opt(w, s.rot, |w, r| {
                    w.f32(r[0]).f32(r[1]);
                });
                opt(w, s.facing, |w, p| {
                    w.f32(p[0]).f32(p[1]).f32(p[2]);
                });
                opt(w, s.view, |w, r| {
                    w.f32(r[0]).f32(r[1]);
                });
                opt(w, s.entity_offset, |w, p| {
                    w.f32(p[0]).f32(p[1]).f32(p[2]);
                });
                opt(w, s.default.then_some(true), |w, b| {
                    w.bool(b);
                });
                // BDS は default のとき「始めの値を無視する」も立てる（12/8 撮った）
                w.bool(s.default);
            }
            _ => {
                w.bool(false);
            }
        }
        // Clear
        if matches!(c, Cam::Clear) {
            w.bool(true).bool(true);
        } else {
            w.bool(false);
        }
        // Fade
        match c {
            Cam::Fade { time, colour } => {
                w.bool(true);
                opt(w, *time, |w, t| {
                    w.f32(t[0]).f32(t[1]).f32(t[2]);
                });
                opt(w, *colour, |w, t| {
                    w.f32(t[0]).f32(t[1]).f32(t[2]);
                });
            }
            _ => {
                w.bool(false);
            }
        }
        // Target・RemoveTarget（コマンドからは出ない）
        w.bool(false).bool(false);
        // FieldOfView
        match c {
            Cam::Fov { fov, time, ease, clear } => {
                w.bool(true).f32(*fov).f32(*time).string(ease).bool(*clear);
            }
            _ => {
                w.bool(false);
            }
        }
        // Spline
        w.bool(false);
        // AttachToEntity
        match c {
            Cam::Attach(uid) => {
                w.bool(true).i64(*uid);
            }
            _ => {
                w.bool(false);
            }
        }
        // DetachFromEntity
        if matches!(c, Cam::Detach) {
            w.bool(true).bool(true);
        } else {
            w.bool(false);
        }
    })
}

fn opt<T: Copy>(w: &mut Writer, v: Option<T>, f: impl FnOnce(&mut Writer, T)) {
    match v {
        Some(x) => {
            w.bool(true);
            f(w, x);
        }
        None => {
            w.bool(false);
        }
    }
}

pub(crate) fn input_locks_pk(locks: u32) -> Vec<u8> {
    packet(ID_INPUT_LOCKS, |w| {
        w.varu32(locks);
    })
}

fn animate_pk(anim: &str, next: &str, stop: &str, controller: &str, blend: f32, rids: &[u64]) -> Vec<u8> {
    packet(ID_ANIMATE_ENTITY, |w| {
        // stop の式の版は 1（BDS 1.26.70.3）
        w.string(anim).string(next).string(stop).i32(1).string(controller).f32(blend);
        w.varu32(rids.len() as u32);
        for &r in rids {
            w.varu64(r);
        }
    })
}

// ---- camera ----

pub fn camera(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let cam = match a.next().as_deref() {
        Some("clear") => Cam::Clear,
        // fov_set <値> [時間] [種類]・fov_clear [時間] [種類]（12/8 BDS 1.26.66 で撮った: 値はそのまま・時間は負なら 0・種類の既定 linear・知らない種類は構文の誤り）
        Some(m @ ("fov_set" | "fov_clear")) => {
            let clear = m == "fov_clear";
            let fov = if clear {
                0.0
            } else {
                match a.float() {
                    Some(v) => v,
                    None => return syntax(a, o),
                }
            };
            let time = a.float().map(|t| t.max(0.0)).unwrap_or(0.0);
            let ease = match a.peek() {
                Some(n) => match EASES.iter().find(|x| **x == n) {
                    Some(e) => {
                        a.i += 1;
                        *e
                    }
                    None => return syntax(a, o),
                },
                None => "linear",
            };
            Cam::Fov { fov, time, ease, clear }
        }
        Some("detach_from_entity") => Cam::Detach,
        // 見る相手の追いかけは、追う形のプリセットを使っていないと断る（12/22 BDS: free のあとでも wrongTargetCamera）
        Some("target_entity") => return o.err("commands.generic.wrongTargetCamera", vec![]),
        Some("remove_target") => {
            let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
            return o.ok("commands.camera.success", sv![names]);
        }
        Some("attach_to_entity") => {
            let Some(es) = targets(w, ctx, a, o, false) else { return };
            let Some(&e) = es.first() else { return o.err("commands.generic.noTargetMatch", vec![]) };
            Cam::Attach(w.unique_id(e))
        }
        // 名前のスプラインは行動パックの camera の定義が要る。BDS は定義が無いと wrongTargetCamera
        Some("play_spline") => {
            if a.next().is_none() {
                return syntax(a, o);
            }
            return o.err("commands.generic.wrongTargetCamera", vec![]);
        }
        Some("fade") => {
            let mut time = None;
            let mut colour = None;
            loop {
                if a.eat("time") {
                    let (Some(i), Some(h), Some(out)) = (a.float(), a.float(), a.float()) else { return syntax(a, o) };
                    if ![i, h, out].iter().all(|v| (0.0..=10.0).contains(v)) {
                        return o.err("commands.camera.invalid.time", vec![]);
                    }
                    time = Some([i, h, out]);
                } else if a.eat("color") {
                    let (Some(r), Some(g), Some(b)) = (a.int(), a.int(), a.int()) else { return syntax(a, o) };
                    if ![r, g, b].iter().all(|v| (0..=255).contains(v)) {
                        return o.err("commands.camera.invalid.color", vec![]);
                    }
                    colour = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]);
                } else {
                    break;
                }
            }
            Cam::Fade { time, colour }
        }
        Some("set") => {
            let Some(name) = a.next() else { return syntax(a, o) };
            // minecraft: は省けない（12/22 BDS: camera @s set free は unknown.preset）
            let full = name.clone();
            // 行動パックのプリセットはバニラの後ろの番号（bp/camera.rs）
            let Some(preset) = PRESETS.iter().position(|p| *p == full).map(|i| i as u32).or_else(|| super::bp::camera::index(&full)) else {
                return o.err("commands.camera.unknown.preset", vec![]);
            };
            let mut s = CamSet { preset, ..Default::default() };
            if a.eat("ease") {
                let Some(t) = a.float() else { return syntax(a, o) };
                let Some(e) = a.next().and_then(|n| EASES.iter().position(|x| *x == n)) else { return syntax(a, o) };
                if full == "minecraft:first_person" || full.starts_with("minecraft:third_person") {
                    return o.err("commands.camera.invalid.easing", vec![]);
                }
                s.ease = Some((e as u8, t));
            }
            if a.eat("default") {
                s.default = true;
            }
            if a.eat("pos") {
                let Some(c) = a.pos() else { return syntax(a, o) };
                let p = resolve(ctx, &c, true);
                s.pos = Some([p[0] as f32, p[1] as f32, p[2] as f32]);
            }
            if a.eat("rot") {
                let (Some(x), Some(y)) = (a.rot(), a.rot()) else { return syntax(a, o) };
                let rx = if x.kind == super::cmd_parse::CoordKind::Rel { ctx.rot[1] as f64 + x.v } else { x.v };
                let ry = if y.kind == super::cmd_parse::CoordKind::Rel { ctx.rot[0] as f64 + y.v } else { y.v };
                if !(-90.0..=90.0).contains(&rx) {
                    return o.err("commands.camera.invalid.pitch", vec![]);
                }
                s.rot = Some([rx as f32, ry as f32]);
            } else if a.eat("facing") {
                // 位置か、エンティティ（の目）
                let save = a.i;
                match a.pos() {
                    Some(c) => {
                        let p = resolve(ctx, &c, true);
                        s.facing = Some([p[0] as f32, p[1] as f32, p[2] as f32]);
                    }
                    None => {
                        a.i = save;
                        let Some(es) = targets(w, ctx, a, o, false) else { return };
                        if es.len() > 1 {
                            return o.err("commands.generic.tooManyTargets", vec![]);
                        }
                        // 体の真ん中（プレイヤーは足 + 0.9。12/8 BDS で撮った）
                        let Some(&e) = es.first() else { return };
                        let c = match e {
                            Ent::Mob(r) => w.ents.mobs.list.get(&r).map(|m| m.center()),
                            _ => w.feet(e).map(|p| [p[0] as f32, p[1] as f32 + 0.9, p[2] as f32]),
                        };
                        let Some(c) = c else { return };
                        s.facing = Some(c);
                    }
                }
            }
            if a.eat("view_offset") {
                let (Some(x), Some(y)) = (a.float(), a.float()) else { return syntax(a, o) };
                if ![x, y].iter().all(|v| (-64.0..=64.0).contains(v)) {
                    return o.err("commands.camera.invalid.view.offset", vec![]);
                }
                s.view = Some([x, y]);
            }
            if a.eat("entity_offset") {
                let (Some(x), Some(y), Some(z)) = (a.float(), a.float(), a.float()) else { return syntax(a, o) };
                if ![x, y, z].iter().all(|v| (-64.0..=64.0).contains(v)) {
                    return o.err("commands.camera.invalid.entity.offset", vec![]);
                }
                s.entity_offset = Some([x, y, z]);
            }
            Cam::Set(s)
        }
        // targetEntity・removeTarget は 1.26.66 の BDS では構文の誤り（試験的な機能）。知らない語も構文の誤り（12/8 撮った）
        Some(_) => {
            a.i -= 1;
            return syntax(a, o);
        }
        None => return syntax(a, o),
    };
    let pk = camera_pk(&cam);
    let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
    for t in ts {
        w.send(t, pk.clone());
        // カメラが変わって今の操作方法が使えなくなったら、BDS は既定（0）へ戻して知らせる
        let reset = match w.sessions.get_mut(&t) {
            Some(s) => {
                match &cam {
                    Cam::Set(c) => s.camera_preset = Some(c.preset),
                    Cam::Clear => s.camera_preset = None,
                    Cam::Fade { .. } | Cam::Fov { .. } | Cam::Attach(_) | Cam::Detach => {}
                }
                s.camera_seen = true;
                let r = !scheme_ok(s.camera_preset, s.control_scheme);
                if r {
                    s.control_scheme = 0;
                }
                r
            }
            None => false,
        };
        if reset {
            w.send(t, control_scheme_pk(0));
        }
    }
    o.ok("commands.camera.success", sv![names]);
}

// ---- dialogue（mobs/npc.rs）----

pub fn dialogue(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let open = match a.next().as_deref() {
        Some("open") => true,
        Some("change") => false,
        _ => return syntax(a, o),
    };
    let Some(npcs) = targets(w, ctx, a, o, false) else { return };
    if npcs.len() > 1 {
        return o.err("commands.dialogue.tooManyNPCs", vec![]);
    }
    let Some(&npc) = npcs.first() else { return o.err("commands.dialogue.npcNotFound", vec![]) };
    if w.type_id(npc) != super::mobs::npc::ID {
        return o.err("commands.dialogue.noNpcComponent", vec![]);
    }
    if open {
        let Some(ps) = player_targets(w, ctx, a, o, false) else { return };
        // 場面（行動パックの dialogue/）は読まないので、指定されたら無い場面
        if a.next().is_some() {
            return o.err("commands.dialogue.invalidScene", vec![]);
        }
        let uid = w.unique_id(npc);
        let dim = w.dim_of(npc);
        for p in ps {
            if w.dim_of(Ent::Player(p)) != dim {
                let n = w.name(Ent::Player(p));
                o.err("commands.dialogue.npcNotInRange", sv![n]);
                continue;
            }
            w.send(p, super::mobs::npc::dialogue_pk(uid, 0));
            let n = w.name(Ent::Player(p));
            o.ok("commands.dialogue.success", sv![n]);
        }
    } else {
        if a.next().is_none() {
            return syntax(a, o);
        }
        o.err("commands.dialogue.invalidScene", vec![]);
    }
}

// ---- packstack ----
// BDS 1.26.66: packstack server → 1 つずつ成功のメッセージ（"名前 (版)\n"）。スクリプトの 2 つ・バニラのあとに行動パック。
// client → "Minecraft Texture Pack (0.0.1)\n"。verbose は BDS が全部の版の歴史を出すので、karo は同じ形（Pack Name/UUID/Type/Version）で今の版だけ。

pub fn packstack(_w: &mut W, a: &mut Args, o: &mut Out) {
    let server = match a.next().as_deref() {
        Some("server") => true,
        Some("client") => false,
        _ => return syntax(a, o),
    };
    let verbose = a.eat("verbose");
    let mut list: Vec<(String, String, String)> = vec![];
    if server {
        list.push(("@minecraft/server TS Library".into(), "37ca4282-69e9-4402-b40b-0b07de579f02".into(), "0.0.1".into()));
        list.push(("@minecraft/server-ui TS Library".into(), "f53f490f-9d47-45ca-86de-0946b6d1c366".into(), "0.0.1".into()));
        list.push(("resourcePack.vanilla_server.name".into(), "fe9f8597-5454-481a-8730-8d070a8e2e58".into(), "1.26.66".into()));
        for p in crate::game::addon::get().map(|x| x.packs.as_slice()).unwrap_or(&[]) {
            let m: serde_json::Value = std::fs::read(p.dir.join("manifest.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let h = &m["header"];
            let ver = match &h["version"] {
                serde_json::Value::Array(v) => v.iter().map(|x| x.as_i64().unwrap_or(0).to_string()).collect::<Vec<_>>().join("."),
                serde_json::Value::String(s) => s.clone(),
                _ => String::new(),
            };
            list.push((h["name"].as_str().unwrap_or(&p.name).to_string(), h["uuid"].as_str().unwrap_or("").to_string(), ver));
        }
    } else {
        list.push(("Minecraft Texture Pack".into(), String::new(), "0.0.1".into()));
    }
    for (name, uuid, ver) in list {
        let line = if verbose {
            format!("Pack Name: {name}\n  UUID: {uuid}\n  Type: {}\n  Version: {ver}\n\n", if server { "Behavior" } else { "Resources" })
        } else {
            format!("{name} ({ver})\n")
        };
        o.ok(&line, vec![]);
    }
}

// ---- sendshowstoreoffer ----
// BDS 1.26.66（コンソールから撮った）: <人> marketplace|character <UUID> → ShowStoreOffer {OfferID, Type 0|1} を送り
// "Request packet sent to target player"。UUID でない・server の形 → "Command had invalid UUID for the offerId parameter"（server も同じ）。

pub fn sendshowstoreoffer(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let ty: u8 = match a.next().as_deref() {
        Some("marketplace") => 0,
        Some("character") => 1,
        Some("server") => return o.err("Command had invalid UUID for the offerId parameter", vec![]),
        _ => return syntax(a, o),
    };
    let Some(id) = a.next().map(|s| super::cmd_parse::unquote(&s)).and_then(|s| super::packs::parse_uuid(&s)) else {
        return o.err("Command had invalid UUID for the offerId parameter", vec![]);
    };
    let pk = packet(91, |w| {
        w.uuid(id).u8(ty);
    });
    for t in ts {
        w.send(t, pk.clone());
    }
    o.ok("Request packet sent to target player", vec![]);
}

// ---- aimassist・controlscheme ----
// BDS 1.26.66 を gt-join で撮った（12/7）:
// - aimassist set: 角度 10〜90・距離 1〜16・プリセット名を確かめたあと、カメラを問わず（付けていない・first_person・
//   third_person・free・fixed_boom・follow_orbit のどれでも）成功扱いで commands.aimassist.unsupportedCameraType を返し、何も送らない。
// - aimassist clear: CameraAimAssist {Preset "", Angle [30 45], Distance 5.7, TargetMode 0, Action 1(clear), debug false} と success。
// - controlscheme: 0 locked_player_relative_strafe はいつでも可。free・fixed_boom は 0〜4 すべて、follow_orbit は 0・1・3、
//   カメラなし・first_person・third_person(_front) は 0 だけ。通らないと failed [名前] で何も送らない。
//   clear は今の状態を問わず ClientBoundControlSchemeSet 0 と success。カメラを変えて使えなくなると 0 を送る（上の camera）。
//   ただし /camera を一度も受けていない人には、locked も clear も failed（入ってすぐの BDS で撮った）。

const SCHEMES: &[&str] = &["locked_player_relative_strafe", "camera_relative", "camera_relative_strafe", "player_relative", "player_relative_strafe"];
const AIM_PRESETS: &[&str] = &["minecraft:aim_assist_default"];

fn control_scheme_pk(s: u8) -> Vec<u8> {
    packet(ID_CONTROL_SCHEME_SET, |w| {
        w.u8(s);
    })
}

fn scheme_ok(cam: Option<u32>, s: u8) -> bool {
    let name = cam.and_then(|c| PRESETS.get(c as usize)).copied().unwrap_or("");
    match name {
        _ if s == 0 => true,
        "minecraft:free" | "minecraft:fixed_boom" => true,
        "minecraft:follow_orbit" => s == 1 || s == 3,
        _ => false,
    }
}

pub fn controlscheme(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let want = match a.next().as_deref() {
        Some("clear") => None,
        Some("set") => match a.next().and_then(|n| SCHEMES.iter().position(|x| *x == n)) {
            Some(i) => Some(i as u8),
            None => return syntax(a, o),
        },
        _ => return syntax(a, o),
    };
    let mut good = vec![];
    let mut bad = vec![];
    for t in ts {
        let Some(s) = w.sessions.get_mut(&t) else { continue };
        let sc = want.unwrap_or(0);
        if !s.camera_seen || (want.is_some() && !scheme_ok(s.camera_preset, sc)) {
            bad.push(Ent::Player(t));
            continue;
        }
        s.control_scheme = sc;
        w.send(t, control_scheme_pk(sc));
        good.push(Ent::Player(t));
    }
    if !good.is_empty() {
        let n = join_names(w, &good);
        o.ok("commands.controlscheme.success", sv![n]);
    }
    if !bad.is_empty() {
        let n = join_names(w, &bad);
        o.err("commands.controlscheme.failed", sv![n]);
    }
}

pub fn aimassist(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    match a.next().as_deref() {
        Some("clear") => {
            let pk = packet(ID_CAMERA_AIM_ASSIST, |w| {
                w.string("").f32(30.0).f32(45.0).f32(5.7).u8(0).u8(1).bool(false);
            });
            let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
            for t in ts {
                w.send(t, pk.clone());
            }
            o.ok("commands.aimassist.success", sv![names]);
        }
        Some("set") => {
            if let Some(x) = a.float() {
                if !(10.0..=90.0).contains(&x) {
                    return o.err("commands.aimassist.invalidxangle", vec![]);
                }
                if let Some(y) = a.float() {
                    if !(10.0..=90.0).contains(&y) {
                        return o.err("commands.aimassist.invalidyangle", vec![]);
                    }
                    if let Some(d) = a.float() {
                        if !(1.0..=16.0).contains(&d) {
                            return o.err("commands.aimassist.invaliddistance", vec![]);
                        }
                        if a.eat("angle") || a.eat("distance") {
                            if let Some(p) = a.next().map(|s| super::cmd_parse::unquote(&s)) {
                                let full = match p.matches(':').count() {
                                    0 => format!("minecraft:{p}"),
                                    1 => p.clone(),
                                    _ => return o.err("commands.aimassist.error.invalidNamespace", sv![p]),
                                };
                                if !AIM_PRESETS.contains(&full.as_str()) {
                                    return o.err("commands.aimassist.error.unknownPreset", sv![full]);
                                }
                            }
                        }
                    }
                }
            }
            o.ok("commands.aimassist.unsupportedCameraType", vec![]);
        }
        _ => syntax(a, o),
    }
}

// ---- inputpermission ----

/// 操作の権限が使えるか（セレクタの haspermission）
pub fn input_allowed(locks: u32, name: &str) -> bool {
    LOCKS.iter().find(|(n, _)| *n == name).is_none_or(|(_, bit)| locks & bit == 0)
}

const LOCKS: &[(&str, u32)] = &[
    ("camera", 1 << 1),
    ("movement", 1 << 2),
    ("lateral_movement", 1 << 4),
    ("sneak", 1 << 5),
    ("jump", 1 << 6),
    ("mount", 1 << 7),
    ("dismount", 1 << 8),
    ("move_forward", 1 << 9),
    ("move_backward", 1 << 10),
    ("move_left", 1 << 11),
    ("move_right", 1 << 12),
];

pub fn inputpermission(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(op) = a.next() else { return syntax(a, o) };
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let Some(perm) = a.next() else { return o.err("commands.inputpermission.set.missingpermission", vec![]) };
    let Some(&(_, bit)) = LOCKS.iter().find(|(n, _)| *n == perm) else { return o.err("commands.inputpermission.set.missingpermission", vec![]) };
    // BDS 1.26.66 は en_US の文を埋めた形で返す（引数は残りもの）。そのまま合わせる（12/8 BDS で確かめた）
    let label = match perm.as_str() {
        "camera" => "Camera",
        "movement" => "Movement",
        "jump" => "Jump",
        "sneak" => "Sneak",
        "mount" => "Mount ",
        "dismount" => "Dismount ",
        "lateral_movement" => "Lateral Movement ",
        "move_forward" => "Move Forward ",
        "move_backward" => "Move Backward",
        "move_left" => "Move Left",
        _ => "Move Right",
    };
    match op.as_str() {
        "set" => {
            let enable = match a.next().as_deref() {
                Some("enabled") => true,
                Some("disabled") => false,
                _ => return o.err("commands.inputpermission.set.missingstate", vec![]),
            };
            let state = if enable { "enabled" } else { "disabled" };
            let n = ts.len();
            let first = ts.first().map(|&t| w.name(Ent::Player(t))).unwrap_or_default();
            for t in ts {
                if let Some(s) = w.sessions.get_mut(&t) {
                    if enable {
                        s.input_locks &= !bit;
                    } else {
                        s.input_locks |= bit;
                    }
                    let l = s.input_locks;
                    crate::script::events::input_perm(s, bit.trailing_zeros(), enable);
                    w.send(t, input_locks_pk(l));
                }
            }
            if n == 1 {
                o.ok(&format!("{label} input {state} for {first}  "), sv![n]);
            } else {
                o.ok(&format!("{label} input {state} for {n} players  "), sv![n]);
            }
        }
        "query" => {
            let want = match a.next().as_deref() {
                Some("enabled") => Some(true),
                Some("disabled") => Some(false),
                None => None,
                _ => return o.err("commands.inputpermission.set.missingstate", vec![]),
            };
            let on_names: Vec<String> = ts.iter().filter(|t| w.sessions.get(t).is_some_and(|s| s.input_locks & bit == 0)).map(|&t| w.name(Ent::Player(t))).collect();
            let off_names: Vec<String> = ts.iter().filter(|t| w.sessions.get(t).is_some_and(|s| s.input_locks & bit != 0)).map(|&t| w.name(Ent::Player(t))).collect();
            let (on, off) = (on_names.len(), off_names.len());
            match want {
                // 成功数は、その状態の人の数（12/22 BDS: 0 disabled → 0）
                Some(true) => {
                    o.ok(&format!("<{label}>: {on} enabled"), sv![on_names.join(", ")]);
                    o.success = on as u32;
                }
                Some(false) => {
                    o.ok(&format!("<{label}>: {off} disabled"), sv![off_names.join(", ")]);
                    o.success = off as u32;
                }
                None => o.ok(&format!("<{label}>: {on} enabled | {off} disabled"), sv![on_names.join(", ")]),
            }
        }
        _ => syntax(a, o),
    }
}

// ---- playanimation ----

pub fn playanimation(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(es) = targets(w, ctx, a, o, false) else { return };
    let uq = |s: String| super::cmd_parse::unquote(&s);
    let Some(anim) = a.next().map(uq) else { return syntax(a, o) };
    // 省いたときは BDS 1.26.70.3 の既定（Player.playAnimation で撮った: next=default・stop=query.any_animation_finished・
    // controller=__runtime_controller）。stop を空で送ると、繰り返すアニメーション（ワイヤー機動装置の fly）が止まらなかった
    let next = a.next().map(uq).filter(|s| !s.is_empty()).unwrap_or_else(|| "default".into());
    let blend = a.float().unwrap_or(0.0);
    let stop = a.next().map(uq).filter(|s| !s.is_empty()).unwrap_or_else(|| "query.any_animation_finished".into());
    let controller = a.next().map(uq).filter(|s| !s.is_empty()).unwrap_or_else(|| "__runtime_controller".into());
    let rids: Vec<u64> = es.iter().map(|&e| w.unique_id(e) as u64).collect();
    let pk = animate_pk(&anim, &next, &stop, &controller, blend, &rids);
    w.broadcast(&pk);
    o.ok("commands.playanimation.success", vec![]);
}

// ---- transfer ----

pub fn transfer(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let Some(host) = a.next().map(|s| super::cmd_parse::unquote(&s)) else { return syntax(a, o) };
    let port = match a.int() {
        Some(p) if (0..=65535).contains(&p) => p as u16,
        Some(_) => return o.err("commands.transferserver.invalid.port", vec![]),
        None => 19132,
    };
    for t in ts {
        // 行き先が入口の別の本体なら、切らずに渡す（ロード画面なし: src/game/moving.rs）
        let moved = w.sessions.get(&t).and_then(|s| super::moving::try_transfer(s, w.shared, t, &host, port));
        match moved {
            Some(None) => {}
            Some(Some(msg)) => w.send(t, msg),
            None => w.send(t, crate::proto::packets::transfer(&host, port)),
        }
    }
    o.ok("commands.transferserver.successful", vec![]);
}

// ---- reloadconfig・reload ----

/// permissions.json・allowlist.json を読み直す（止めずに反映）。入っている人の権限も直す。
pub fn reloadconfig(w: &mut W, o: &mut Out) {
    if let Err(e) = w.shared.config.reload_lists() {
        eprintln!("reloadconfig: 読めない: {e}");
        return o.err("commands.reload.error", vec![]);
    }
    let ids = w.players();
    for id in ids {
        let Some(s) = w.sessions.get_mut(&id) else { continue };
        let p = w.shared.config.permission_of(&s.identity.xuid);
        if p != s.permission {
            let cheats = super::cmd_extra::cheats(&w.shared.config);
            s.set_permission(p, cheats);
        }
    }
    o.ok("commands.reloadconfig.success", sv![w.shared.config.root.display()]);
}

/// 関数（functions/）を読み直す。スクリプトは無いので、関数だけ。
pub fn reload(w: &mut W, o: &mut Out) {
    super::commands::reload_functions(w.shared);
    o.ok("commands.reload.success", vec![]);
}

// ---- tickingarea ----

const MAX_AREAS: usize = 10;
const MAX_CHUNKS: usize = 100;
const MAX_RADIUS: i32 = 4;

pub fn tickingarea(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let ws = &w.shared.ws;
    match a.next().as_deref() {
        Some("add") => {
            let circle = a.eat("circle");
            let Some(c1) = a.pos() else { return syntax(a, o) };
            let p1 = block_of(resolve(ctx, &c1, false));
            let (to, radius) = if circle {
                let Some(r) = a.int() else { return syntax(a, o) };
                if r < 0 {
                    return o.err("commands.generic.radiusNegative", vec![]);
                }
                if r > MAX_RADIUS {
                    return o.err("commands.tickingarea-add.radiusfailure", sv![MAX_RADIUS]);
                }
                (p1, Some(r))
            } else {
                let Some(c2) = a.pos() else { return syntax(a, o) };
                (block_of(resolve(ctx, &c2, false)), None)
            };
            let name = a.next().map(|s| super::cmd_parse::unquote(&s));
            let preload = a.boolean().unwrap_or(false);
            let mut areas = ws.ticking_areas.lock().unwrap();
            if areas.len() >= MAX_AREAS {
                return o.err("commands.tickingarea-add.failure", sv![MAX_AREAS]);
            }
            // 名前なしは「Area0」から空いている番号（BDS は 1 つ目が Area0。2 つ目の番号の決まりは分かっていない）
            let name = name.unwrap_or_else(|| (0..).map(|i| format!("Area{i}")).find(|n| !areas.iter().any(|x| x.name == *n)).unwrap());
            if areas.iter().any(|x| x.name == name) {
                return o.err("commands.tickingarea-add.conflictingname", sv![name]);
            }
            let area = TickingArea { name, dim: ctx.dim, from: (p1[0] >> 4, p1[2] >> 4), to: (to[0] >> 4, to[2] >> 4), circle: radius, preload };
            if area.chunks().len() > MAX_CHUNKS {
                return o.err("commands.tickingarea-add.chunkfailure", sv![MAX_CHUNKS]);
            }
            // BDS の返事はチャンクにそろえた座標で、y はいつも 0（円は中心チャンクの真ん中。12/8 BDS で確かめた）
            let (x0, z0) = (area.from.0.min(area.to.0) * 16, area.from.1.min(area.to.1) * 16);
            let (x1, z1) = (area.from.0.max(area.to.0) * 16 + 15, area.from.1.max(area.to.1) * 16 + 15);
            let (cx, cz) = (area.from.0 * 16 + 8, area.from.1 * 16 + 8);
            areas.push(area);
            let n = areas.len();
            drop(areas);
            ws.ticking_changed();
            let pre = if preload { ".preload" } else { "" };
            match radius {
                Some(r) => o.ok(&format!("commands.tickingarea-add-circle{pre}.success"), sv![format!("{cx}, 0, {cz}"), r]),
                None => o.ok(&format!("commands.tickingarea-add-bounds{pre}.success"), sv![format!("{x0}, 0, {z0}"), format!("{x1}, 0, {z1}")]),
            }
            o.ok("commands.tickingarea.inuse", sv![n, MAX_AREAS]);
            o.success -= 1;
        }
        Some("remove") => {
            let save = a.i;
            let mut areas = ws.ticking_areas.lock().unwrap();
            let removed: Vec<TickingArea>;
            match a.pos() {
                Some(c) => {
                    let p = block_of(resolve(ctx, &c, false));
                    let dim = ctx.dim;
                    removed = areas.iter().filter(|x| x.dim == dim && area_hit(x, (p[0] >> 4, p[2] >> 4))).cloned().collect();
                    areas.retain(|x| !(x.dim == dim && area_hit(x, (p[0] >> 4, p[2] >> 4))));
                    if removed.is_empty() {
                        return o.err("commands.tickingarea-remove.failure", sv![format!("{}, {}, {}", p[0], p[1], p[2])]);
                    }
                }
                None => {
                    a.i = save;
                    let Some(n) = a.next().map(|s| super::cmd_parse::unquote(&s)) else { return syntax(a, o) };
                    removed = areas.iter().filter(|x| x.name == n).cloned().collect();
                    areas.retain(|x| x.name != n);
                    if removed.is_empty() {
                        return o.err("commands.tickingarea-remove.byname.failure", sv![n]);
                    }
                }
            }
            let left = areas.iter().filter(|x| x.dim == ctx.dim).count();
            drop(areas);
            ws.ticking_changed();
            // BDS: 成功の文・消した場所（1 つ目だけ）・使っている数（12/8 BDS で確かめた）
            o.ok("commands.tickingarea-remove.success", vec![]);
            o.msgs.push((removed.iter().map(|x| area_line(x) + "\n").collect::<String>(), true, vec![]));
            o.msgs.push(("commands.tickingarea.inuse".into(), true, sv![left, MAX_AREAS]));
        }
        Some("remove_all") => {
            // 実行者の次元のぶんだけ消す。返事は成功の文・消した場所（最後の 1 つだけ）・使っている数（12/8 BDS で確かめた）
            let mut areas = ws.ticking_areas.lock().unwrap();
            let removed: Vec<TickingArea> = areas.iter().filter(|x| x.dim == ctx.dim).cloned().collect();
            if removed.is_empty() {
                return o.err("commands.tickingarea.noneExist.currentDimension", vec![]);
            }
            areas.retain(|x| x.dim != ctx.dim);
            drop(areas);
            ws.ticking_changed();
            o.ok("commands.tickingarea-remove_all.success", vec![]);
            o.msgs.push((removed.iter().map(|x| area_line(x) + "\n").collect::<String>(), true, vec![]));
            o.msgs.push(("commands.tickingarea.inuse".into(), true, sv![0, MAX_AREAS]));
        }
        Some("preload") => {
            let save = a.i;
            let mut areas = ws.ticking_areas.lock().unwrap();
            let (fail_key, fail_arg): (&str, String);
            let sel: Box<dyn Fn(&TickingArea) -> bool> = match a.pos() {
                Some(c) => {
                    let p = block_of(resolve(ctx, &c, false));
                    (fail_key, fail_arg) = ("commands.tickingarea-preload.byposition.failure", format!("{}, {}, {}", p[0], p[1], p[2]));
                    Box::new(move |x: &TickingArea| area_hit(x, (p[0] >> 4, p[2] >> 4)))
                }
                None => {
                    a.i = save;
                    let Some(n) = a.next().map(|s| super::cmd_parse::unquote(&s)) else { return syntax(a, o) };
                    (fail_key, fail_arg) = ("commands.tickingarea-preload.byname.failure", n.clone());
                    Box::new(move |x: &TickingArea| x.name == n)
                }
            };
            let set = a.boolean();
            let mut hit = 0;
            let mut lines: Vec<String> = vec![];
            for x in areas.iter_mut().filter(|x| sel(x)) {
                hit += 1;
                if let Some(b) = set {
                    x.preload = b;
                }
                lines.push(area_line(x));
            }
            if hit == 0 {
                return o.err(fail_key, sv![fail_arg]);
            }
            drop(areas);
            if set.is_some() {
                ws.ticking_changed();
                // 成功の文・変えた場所・先に読む場所の数（12/22 BDS）
                o.ok("commands.tickingarea-preload.success", vec![]);
                o.msgs.push((lines.join("\n"), true, vec![]));
                o.msgs.push(("commands.tickingarea-preload.count".into(), true, sv![hit]));
            } else {
                o.ok("commands.tickingarea-preload.count", sv![hit]);
            }
        }
        Some("list") => {
            let all = a.eat("all-dimensions");
            // all-dimensions でなければ実行者の次元だけ
            let areas: Vec<TickingArea> = ws.ticking_areas.lock().unwrap().iter().filter(|x| all || x.dim == ctx.dim).cloned().collect();
            if areas.is_empty() {
                return o.err(if all { "commands.tickingarea-list.failure.allDimensions" } else { "commands.tickingarea.noneExist.currentDimension" }, vec![]);
            }
            // 1 つの文に改行でつなぐ（all-dimensions は次元ごとに「%dimension.dimensionNameN: 」の見出し。12/8 BDS で確かめた）
            if all {
                o.ok("§a%commands.tickingarea-list.success.allDimensions", vec![]);
                let mut dims: Vec<i32> = areas.iter().map(|x| x.dim).collect();
                dims.sort();
                dims.dedup();
                let mut lines: Vec<String> = vec![];
                for d in dims {
                    lines.push(format!("%dimension.dimensionName{d}: "));
                    lines.extend(areas.iter().filter(|x| x.dim == d).map(area_line));
                }
                o.msgs.push((lines.join("\n"), true, vec![]));
            } else {
                o.ok("§a%commands.tickingarea-list.success.currentDimension", vec![]);
                o.msgs.push((areas.iter().map(area_line).collect::<Vec<_>>().join("\n"), true, vec![]));
            }
            let here = ws.ticking_areas.lock().unwrap().iter().filter(|x| x.dim == ctx.dim).count();
            o.msgs.push(("commands.tickingarea.inuse".into(), true, sv![here, MAX_AREAS]));
        }
        _ => syntax(a, o),
    }
}

/// 場所で選ぶとき: 円は外接する四角（チャンク）で見る（BDS は中心 72 半径 4 の円を 0 0 0 で消した。12/8 BDS で確かめた）
fn area_hit(x: &TickingArea, c: (i32, i32)) -> bool {
    match x.circle {
        Some(r) => (x.from.0 - c.0).abs() <= r && (x.from.1 - c.1).abs() <= r,
        None => x.contains(c),
    }
}

/// tickingarea list・remove の 1 行（BDS の形。y はいつも 0）
fn area_line(x: &TickingArea) -> String {
    let line = match x.circle {
        Some(r) => format!("- {} (%commands.tickingarea-list.type.circle): {} 0 {} %commands.tickingarea-list.circle.radius: {} %commands.tickingarea-list.chunks", x.name, x.from.0 * 16 + 8, x.from.1 * 16 + 8, r),
        None => format!(
            "- {}: {} 0 {} %commands.tickingarea-list.to {} 0 {}",
            x.name,
            x.from.0.min(x.to.0) * 16,
            x.from.1.min(x.to.1) * 16,
            x.from.0.max(x.to.0) * 16 + 15,
            x.from.1.max(x.to.1) * 16 + 15
        ),
    };
    if x.preload {
        format!("{line} %commands.tickingarea-list.preload")
    } else {
        line
    }
}

// ---- structure ----

/// 名前空間の無い構造物は mystructure: を付けて返す（load の成功だけは打ったまま。12/8 BDS で確かめた）
pub fn full_id(n: &str) -> String {
    if n.contains(':') {
        n.to_string()
    } else {
        format!("mystructure:{n}")
    }
}

pub fn world_root(w: &W) -> Option<std::path::PathBuf> {
    w.shared.world()?;
    w.shared.players_dir.parent().map(|p| p.to_path_buf())
}

/// 範囲を読んで構造物にする（/structure save とストラクチャーブロック。min は小さい角）
pub fn capture_area(w: &W, min: [i32; 3], size: [i32; 3], include_blocks: bool, include_entities: bool) -> Option<super::structures::Structure> {
    use super::structures as st;
    let shared = w.shared;
    let world = shared.world()?;
    let (blocks, air, fb) = (&shared.blocks, shared.air, shared.fallback_block);
    let n = (size[0] * size[1] * size[2]).max(0) as usize;
    let mut s = st::Structure { size, blocks: vec![None; n], blocks2: vec![None; n], block_entities: Default::default(), entities: vec![] };
    if include_blocks {
        let mut ps = Vec::with_capacity(n);
        for x in 0..size[0] {
            for y in 0..size[1] {
                for z in 0..size[2] {
                    ps.push([min[0] + x, min[1] + y, min[2] + z]);
                }
            }
        }
        let mut layers = vec![(0u32, 0u32); ps.len()];
        world.layers_many(&ps, &mut layers, blocks, air, fb);
        for (k, p) in ps.iter().enumerate() {
            let (x, y, z) = (p[0] - min[0], p[1] - min[1], p[2] - min[2]);
            let i = s.idx(x, y, z);
            s.blocks[i] = Some(layers[k].0);
            if layers[k].1 != air {
                s.blocks2[i] = Some(layers[k].1);
            }
            if let Some(be) = world.block_entity(*p, blocks, fb) {
                s.block_entities.insert(i, be);
            }
        }
    }
    if include_entities {
        s.entities = w.ents.mobs.capture_box(shared, &w.ents.items, min, size);
    }
    Some(s)
}

/// 範囲を名前で保存する。Err は (翻訳キー, 引数)
pub fn save_area(w: &W, name: &str, min: [i32; 3], size: [i32; 3], include_blocks: bool, include_entities: bool) -> Result<(), (&'static str, Vec<String>)> {
    use super::structures as st;
    let Some(root) = world_root(w) else { return Err(("commands.structure.error", vec![])) };
    if (0..3).any(|i| size[i] > st::MAX_SIZE[i]) {
        return Err(("commands.structure.size.tooBig", sv![st::MAX_SIZE[0], st::MAX_SIZE[1], st::MAX_SIZE[2], size[0], size[1], size[2]]));
    }
    let Some(s) = capture_area(w, min, size, include_blocks, include_entities) else { return Err(("commands.structure.error", vec![])) };
    // 中身が空でも、モブを入れる指定なら保存できる（12/22 BDS: … true memory false は成功）
    if !include_blocks && !include_entities {
        return Err(("commands.structure.empty.save", vec![]));
    }
    let bytes = st::encode(&s, min, w.shared);
    st::save_to_world(&root, name, &bytes).map_err(|e| {
        eprintln!("structure: 書けない {name}: {e}");
        ("commands.structure.error", vec![])
    })
}

/// 読み込みの設定（/structure load とストラクチャーブロック）
pub struct LoadOpts {
    pub rot: u8,
    pub mirror: (bool, bool),
    pub include_entities: bool,
    pub include_blocks: bool,
    pub waterlogged: bool,
    pub integrity: f32,
    pub seed: Option<String>,
}

/// 名前の構造物を to（小さい角）に置く。Err は (翻訳キー, 引数)
pub fn load_at(w: &mut W, name: &str, to: [i32; 3], op: &LoadOpts) -> Result<(), (&'static str, Vec<String>)> {
    use super::structures as st;
    let Some(root) = world_root(w) else { return Err(("commands.structure.error", vec![])) };
    if !(0.0..=100.0).contains(&op.integrity) {
        return Err(("commands.structure.invalid.integrity", vec![]));
    }
    let Some(s) = st::load(w.shared, &root, name) else { return Err(("commands.structure.notFound", sv![full_id(name)])) };
    let (rot, mirror, integrity) = (op.rot, op.mirror, op.integrity);
    let rs = st::rotated_size(s.size, rot);
    let (wlo, whi) = crate::world::terrain_gen::y_cur();
    if to[1] + rs[1] - 1 > whi - 1 {
        return Err(("commands.structure.y.tooHigh", sv![whi - rs[1]]));
    }
    if to[1] < wlo {
        return Err(("commands.structure.y.tooLow", sv![wlo]));
    }
    let shared = w.shared;
    let world = shared.world().unwrap();
    let (blocks, air, fb) = (&shared.blocks, shared.air, shared.fallback_block);
    // integrity と seed（同じ seed なら同じ欠け方）
    let mut rng: u64 = match &op.seed {
        Some(t) if !t.is_empty() => t.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) | 1,
        _ => (w.tick ^ 0x9e3779b97f4a7c15) | 1,
    };
    let mut keep = || {
        if integrity >= 100.0 {
            return true;
        }
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        ((rng >> 11) as f64 / (1u64 << 53) as f64) * 100.0 < integrity as f64
    };
    let water = blocks.default_of("minecraft:water").map(|b| b.network_hash);
    let mut changes: Vec<([i32; 3], u32)> = vec![];
    let mut layer2: Vec<([i32; 3], u32)> = vec![];
    let mut bes: Vec<([i32; 3], crate::proto::nbt::Compound)> = vec![];
    if op.include_blocks {
        for x in 0..s.size[0] {
            for y in 0..s.size[1] {
                for z in 0..s.size[2] {
                    let i = s.idx(x, y, z);
                    let Some(b) = s.blocks[i] else { continue };
                    if !keep() {
                        continue;
                    }
                    let d = st::transform([x, y, z], s.size, rot, mirror);
                    let p = [to[0] + d[0], to[1] + d[1], to[2] + d[2]];
                    changes.push((p, st::rotate_block(blocks, b, rot, mirror)));
                    match s.blocks2[i] {
                        Some(b2) if b2 != air => layer2.push((p, b2)),
                        _ if op.waterlogged => {
                            if let Some(wh) = water {
                                if world.layers_at(p, blocks, air, fb).is_some_and(|(_, l2)| l2 == wh) {
                                    layer2.push((p, wh));
                                }
                            }
                        }
                        _ => layer2.push((p, air)),
                    }
                    if let Some(be) = s.block_entities.get(&i) {
                        let mut be = be.clone();
                        be.insert("x", crate::proto::nbt::Value::Int(p[0]));
                        be.insert("y", crate::proto::nbt::Value::Int(p[1]));
                        be.insert("z", crate::proto::nbt::Value::Int(p[2]));
                        bes.push((p, be));
                    }
                }
            }
        }
    }
    // integrity 0 で 1 つも置かなくても成功。両方入れない指定だけ empty.load（12/22 BDS）
    if !op.include_blocks && !op.include_entities {
        return Err(("commands.structure.empty.load", vec![]));
    }
    // 置き換える場所の古いブロックエンティティは中身を落とさずに消す（開いている窓も閉じる。blocks/replaced.rs）
    let ps: Vec<[i32; 3]> = changes.iter().map(|c| c.0).collect();
    for p in crate::game::blocks::replaced::with_be(w.shared, &ps) {
        let o0 = world.block_at(p, blocks, air, fb).unwrap_or(air);
        crate::game::blocks::replaced::clear(w.sessions, w.shared, p, o0, false, &mut vec![], w.out, w.ents, w.rng);
    }
    world.set_blocks(&changes, blocks, air, fb);
    for (p, b2) in &layer2 {
        world.set_block_layer(*p, 1, *b2, blocks, air, fb);
    }
    super::cmd_blocks::reshape_changes(w, &mut changes);
    super::cmd_blocks::send_changes(w, &changes);
    for (p, be) in bes {
        world.set_block_entity(p, Some(be.clone()), blocks, fb);
        let pk = super::blocks::block_actor_data(p, &be);
        let ids = w.players();
        for id in ids {
            if w.sessions[&id].wants_chunk(p[0] >> 4, p[2] >> 4) {
                w.send(id, pk.clone());
            }
        }
    }
    // 中のモブと落とし物（12/22 まで読み書きとも捨てていた）
    if op.include_entities && !s.entities.is_empty() {
        w.ents.mobs.place_box(shared, &s.entities, to, s.size, rot, mirror);
    }
    Ok(())
}

pub fn structure(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    use super::structures as st;
    let Some(root) = world_root(w) else { return o.err("commands.structure.error", vec![]) };
    match a.next().as_deref() {
        Some("save") => {
            let Some(name) = a.next().map(|n| st::full_name(&n)) else { return syntax(a, o) };
            let (Some(c1), Some(c2)) = (a.pos(), a.pos()) else { return syntax(a, o) };
            let p1 = block_of(resolve(ctx, &c1, false));
            let p2 = block_of(resolve(ctx, &c2, false));
            // [includeEntities] [saveMode] [includeBlocks]（saveMode だけのときもある）
            let (mut include_blocks, mut include_entities) = (true, true);
            if let Some(b) = a.boolean() {
                include_entities = b;
                let _ = a.eat("memory") || a.eat("disk");
                include_blocks = a.boolean().unwrap_or(true);
            } else {
                let _ = a.eat("memory") || a.eat("disk");
            }
            let min = [0, 1, 2].map(|i| p1[i].min(p2[i]));
            let max = [0, 1, 2].map(|i| p1[i].max(p2[i]));
            let size = [0, 1, 2].map(|i| max[i] - min[i] + 1);
            // 読み込んでいない所は保存できない。名前に : は 1 つまで（12/22 BDS）
            if name.matches(':').count() > 1 || name.trim_matches('"').trim_start_matches("mystructure:").is_empty() {
                return o.err("commands.structure.invalid.name", vec![]);
            }
            if !w.loaded_box(min, max) {
                return o.err("commands.generic.outOfWorld", vec![]);
            }
            match save_area(w, &name, min, size, include_blocks, include_entities) {
                Ok(()) => o.ok("commands.structure.save.success", sv![full_id(&name)]),
                Err((k, p)) => o.err(k, p),
            }
        }
        Some("load") => {
            // 成功の返事は打ったままの名前（12/8 BDS で確かめた: "s1"）
            let Some(typed) = a.next().map(|n| n.trim_matches('"').to_string()) else { return syntax(a, o) };
            let name = st::full_name(&typed);
            let Some(c) = a.pos() else { return syntax(a, o) };
            let to = block_of(resolve(ctx, &c, false));
            let rot: u8 = match a.peek() {
                Some("0_degrees") => 0,
                Some("90_degrees") => 1,
                Some("180_degrees") => 2,
                Some("270_degrees") => 3,
                _ => 9,
            };
            let rot = if rot == 9 { 0 } else {
                a.next();
                rot
            };
            let mirror = match a.peek() {
                Some("none") => (false, false),
                Some("x") => (true, false),
                Some("z") => (false, true),
                Some("xz") => (true, true),
                _ => (false, false),
            };
            if matches!(a.peek(), Some("none" | "x" | "z" | "xz")) {
                a.next();
            }
            // 動き（block_by_block・layer_by_layer）は一度に置く
            if a.eat("block_by_block") || a.eat("layer_by_layer") {
                let _ = a.float();
            }
            let include_entities = a.boolean().unwrap_or(true);
            let include_blocks = a.boolean().unwrap_or(true);
            let waterlogged = a.boolean().unwrap_or(false);
            let integrity = a.float().unwrap_or(100.0);
            let seed = a.next().map(|s| super::cmd_parse::unquote(&s));
            let op = LoadOpts { rot, mirror, include_entities, include_blocks, waterlogged, integrity: integrity as f32, seed };
            // 読み込んでいない所の返事は queued（12/22 BDS。KDS はその場で置く）
            let waits = !w.loaded_box(to, to);
            match load_at(w, &name, to, &op) {
                Ok(()) if waits => o.ok("commands.structure.load.queued", vec![]),
                Ok(()) => o.ok("commands.structure.load.success", sv![typed]),
                Err((k, p)) => o.err(k, p),
            }
        }
        Some("delete") => {
            let Some(name) = a.next().map(|n| st::full_name(&n)) else { return syntax(a, o) };
            if st::delete(&root, &name) {
                o.ok("commands.structure.delete.success", sv![full_id(&name)]);
            } else {
                o.err("commands.structure.notFound", sv![full_id(&name)]);
            }
        }
        _ => o.err("commands.structure.unknown.action", vec![]),
    }
}

// ---- loot ----

/// /loot <spawn <pos> | give <players>> <loot <表> | kill <entity> | mine <pos>> [mainhand|tool]
/// 表はモブのドロップ表（mobs.json の loot_tables、"entities/zombie" のようにも書ける）。
pub fn loot(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    enum Dest {
        Spawn([f32; 3]),
        Give(Vec<crate::nethernet::server::ConnId>),
    }
    let dest = match a.next().as_deref() {
        Some("spawn") => {
            let Some(c) = a.pos() else { return syntax(a, o) };
            let p = resolve(ctx, &c, true);
            Dest::Spawn([p[0] as f32, p[1] as f32, p[2] as f32])
        }
        Some("give") => {
            let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
            Dest::Give(ts)
        }
        Some("insert" | "replace") => return o.err("commands.generic.notimplemented", vec![]),
        _ => return syntax(a, o),
    };
    let held = |w: &W, a: &mut Args| -> Option<super::items::Stack> {
        if a.eat("mainhand") {
            ctx.executor.and_then(|e| if let Ent::Player(id) = e { w.sessions.get(&id).and_then(|s| s.inv.held().cloned()) } else { None })
        } else {
            let _ = a.eat("tool") || a.eat("offhand");
            None
        }
    };
    let mobs = super::mobs::tables();
    let lctx = super::mobs::defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: w.shared.body.difficulty(), luck: 0 };
    let stacks: Vec<super::items::Stack> = match a.next().as_deref() {
        Some("loot") => {
            let Some(t) = a.next().map(|s| super::cmd_parse::unquote(&s)) else { return syntax(a, o) };
            let path = if t.starts_with("loot_tables/") { t.clone() } else { format!("loot_tables/{t}") };
            let path = if path.ends_with(".json") { path } else { format!("{path}.json") };
            let _ = held(w, a);
            if !mobs.has_loot(&path) {
                // 引数は直した道筋（loot_tables/….json。12/8 BDS で確かめた）
                return o.err("commands.loot.failure.invalidLootTable", sv![path]);
            }
            let mut v = mobs.roll(&path, &lctx, &w.shared.tables, w.rng);
            // 宝の地図は行き先を探した地図にする（BDS の /loot は本物の探検家の地図を出す）
            super::loot::resolve_maps(w.shared, &mut v, ctx.dim, [ctx.pos[0] as f32, ctx.pos[1] as f32, ctx.pos[2] as f32]);
            v
        }
        Some("kill") => {
            let Some(es) = targets(w, ctx, a, o, false) else { return };
            let _ = held(w, a);
            let mut v = vec![];
            for e in es {
                let Ent::Mob(r) = e else { return o.err("commands.loot.failure.entityNoLootTable", sv![w.name(e)]) };
                let Some(path) = w.ents.mobs.list.get(&r).and_then(|m| m.def().loot.clone()) else { return o.err("commands.loot.failure.entityNoLootTable", sv![w.name(e)]) };
                v.extend(mobs.roll(&path, &lctx, &w.shared.tables, w.rng));
            }
            v
        }
        Some("mine") => {
            let Some(c) = a.pos() else { return syntax(a, o) };
            let p = block_of(resolve(ctx, &c, false));
            let tool = held(w, a);
            let shared = w.shared;
            let Some(world) = shared.world() else { return o.err("commands.structure.error", vec![]) };
            let Some(b) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { return o.err("commands.generic.outOfWorld", vec![]) };
            shared.tables.drops_for(b, tool.as_ref(), w.rng).0
        }
        _ => return syntax(a, o),
    };
    let n: u32 = stacks.iter().map(|s| s.count as u32).sum();
    match dest {
        Dest::Spawn(p) => {
            for st in stacks {
                w.ents.spawn_item(w.shared, w.sessions, w.out, st, p, [0.0, 0.2, 0.0], 10);
            }
        }
        Dest::Give(ts) => {
            for t in ts {
                let mut drops = vec![];
                if let Some(s) = w.sessions.get_mut(&t) {
                    for st in stacks.iter().cloned() {
                        if let (Some(r), _) = s.inv.add(st, &w.shared.tables) {
                            drops.push(r);
                        }
                    }
                    s.send_inventory(w.shared);
                }
                let pos = w.feet(Ent::Player(t)).unwrap_or_default().map(|v| v as f32);
                for d in drops {
                    w.ents.spawn_item(w.shared, w.sessions, w.out, d, [pos[0], pos[1] + 0.5, pos[2]], [0.0; 3], 0);
                }
            }
        }
    }
    o.ok("commands.loot.success", sv![n]);
}

// ---- mobevent ----

/// /mobevent <event> [value]（BDS の 3 つと events_enabled。状態は覚えて保存する。パトロール・行商人・ドラゴンそのものはまだ無い）
pub fn mobevent(w: &mut W, a: &mut Args, o: &mut Out) {
    const EVENTS: &[&str] = &["minecraft:pillager_patrols_event", "minecraft:wandering_trader_event", "minecraft:ender_dragon_event", "events_enabled"];
    let Some(ev) = a.next() else { return syntax(a, o) };
    if !EVENTS.contains(&ev.as_str()) {
        a.i -= 1;
        return syntax(a, o);
    }
    let set = a.boolean();
    let mut m = w.shared.ws.mob_events.lock().unwrap();
    if let Some(v) = set {
        m.insert(ev.clone(), v);
    }
    let all = m.get("events_enabled").copied().unwrap_or(true);
    let v = m.get(&ev).copied().unwrap_or(true);
    drop(m);
    if set.is_some() {
        w.shared.ws.mark_dirty();
    }
    let verb = if set.is_some() { "Set" } else { "Is" };
    if ev == "events_enabled" {
        return o.ok(&format!("commands.mobevent.eventsEnabled{verb}To{}", if v { "True" } else { "False" }).replace("IsTo", "Is"), vec![]);
    }
    let key = match (v, all) {
        (true, true) => format!("commands.mobevent.event{verb}ToTrue"),
        (true, false) => format!("commands.mobevent.event{verb}ToTrueButEventsDisabled"),
        (false, _) => format!("commands.mobevent.event{verb}ToFalse"),
    };
    // 1 つ目は出てくるモブの名前のキー（12/8 BDS で確かめた）
    let mob = ev.trim_start_matches("minecraft:").trim_end_matches("_event").replace("pillager_patrols", "pillager");
    o.ok(&key.replace("IsTo", "Is"), sv![format!("%entity.{mob}.name"), ev]);
}
