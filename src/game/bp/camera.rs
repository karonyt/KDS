//! 行動パックの cameras/presets/*.json（minecraft:camera_preset）を、入室時の CameraPresets に足す。/camera set でも使える。
//!
//! BDS 1.26.66 で確かめた決まり（12/8、BDS に試しのパックを入れて CameraPresets を写した）:
//! - バニラの 6 つの後ろに足す（/camera の番号は 6 から）。1 つの形は gophertunnel の CameraPreset と同じ並び。
//! - listener は camera 0・player 1。apply_inherited_starting_rotation は書かなければ true（バニラも true）。
//! - 知らない項目があるもの（yaw_limit_min など）・horizontal_rotation_limit / vertical_rotation_limit を書いたものは、BDS が
//!   「Failed to load camera presets」で読まないので、こちらも読まない。
//! - 並びは BDS で b.json → a.json だった（ファイル名の逆順にそろえた。2 つで見ただけ）。

use super::super::addon::{walk_json, Pack, J};
use crate::proto::io::Writer;
use std::sync::OnceLock;

/// バニラのプリセットの数（data/vanilla の 198_CameraPresets と同じ）
const VANILLA: u32 = 6;

const KEYS: &[&str] = &[
    "identifier",
    "inherit_from",
    "pos_x",
    "pos_y",
    "pos_z",
    "rot_x",
    "rot_y",
    "rotation_speed",
    "snap_to_target",
    "continue_targeting",
    "tracking_radius",
    "view_offset",
    "entity_offset",
    "radius",
    "listener",
    "player_effects",
    "control_scheme",
    "apply_inherited_starting_rotation",
    "starting_rotation",
    "extend_player_rendering",
    "align_target_and_camera_forward",
];

/// 1 つの形（読めなければ Err で理由）
pub fn encode(p: &J) -> Result<(String, Vec<u8>), String> {
    let o = p.as_object().ok_or("minecraft:camera_preset が無い")?;
    if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("知らない項目 {k}（BDS も読まない）"));
    }
    let name = p["identifier"].as_str().ok_or("identifier が無い")?.to_string();
    let mut w = Writer::new();
    w.string(&name).string(p["inherit_from"].as_str().unwrap_or(""));
    let fl = |w: &mut Writer, v: &J| {
        match v.as_f64() {
            Some(x) => {
                w.bool(true).f32(x as f32);
            }
            None => {
                w.bool(false);
            }
        };
    };
    let bo = |w: &mut Writer, v: &J| {
        match v.as_bool() {
            Some(x) => {
                w.bool(true).bool(x);
            }
            None => {
                w.bool(false);
            }
        };
    };
    let vec = |w: &mut Writer, v: &J, n: usize| -> Result<(), String> {
        match v.as_array() {
            Some(a) if a.len() == n && a.iter().all(|x| x.is_number()) => {
                w.bool(true);
                for x in a {
                    w.f32(x.as_f64().unwrap_or(0.0) as f32);
                }
            }
            None if v.is_null() => {
                w.bool(false);
            }
            _ => return Err(format!("{n} つの数でない")),
        }
        Ok(())
    };
    for k in ["pos_x", "pos_y", "pos_z", "rot_x", "rot_y", "rotation_speed"] {
        fl(&mut w, &p[k]);
    }
    bo(&mut w, &p["snap_to_target"]);
    // horizontal_rotation_limit・vertical_rotation_limit（BDS が読まないので無し）
    w.bool(false).bool(false);
    bo(&mut w, &p["continue_targeting"]);
    fl(&mut w, &p["tracking_radius"]);
    vec(&mut w, &p["view_offset"], 2)?;
    vec(&mut w, &p["entity_offset"], 3)?;
    fl(&mut w, &p["radius"]);
    // min/max yaw
    w.bool(false).bool(false);
    match p["listener"].as_str() {
        Some("camera") => {
            w.bool(true).u8(0);
        }
        Some("player") => {
            w.bool(true).u8(1);
        }
        Some(x) => return Err(format!("listener {x}")),
        None => {
            w.bool(false);
        }
    }
    bo(&mut w, &p["player_effects"]);
    // aim_assist なし
    w.bool(false);
    match p["control_scheme"].as_str() {
        None => {
            w.bool(false);
        }
        Some(s) => {
            let i = ["locked_player_relative_strafe", "camera_relative", "camera_relative_strafe", "player_relative", "player_relative_strafe"]
                .iter()
                .position(|x| *x == s)
                .ok_or(format!("control_scheme {s}"))?;
            w.bool(true).u8(i as u8);
        }
    }
    w.bool(p["apply_inherited_starting_rotation"].as_bool().unwrap_or(true));
    vec(&mut w, &p["starting_rotation"], 2)?;
    Ok((name, w.into_inner()))
}

struct Cams {
    names: Vec<String>,
    body: Vec<u8>,
}

static CAMS: OnceLock<Cams> = OnceLock::new();

/// パックを読む（起動時に 1 回）
pub fn load(packs: &[Pack]) {
    let mut list: Vec<(std::path::PathBuf, J)> = vec![];
    for p in packs {
        let mut l = walk_json(&p.dir, "cameras/presets");
        l.sort_by(|a, b| b.0.cmp(&a.0));
        list.extend(l);
    }
    let mut names = vec![];
    let mut items = vec![];
    for (path, j) in list {
        match encode(&j["minecraft:camera_preset"]) {
            Ok((n, b)) if !names.contains(&n) => {
                names.push(n);
                items.push(b);
            }
            Ok(_) => {}
            Err(e) => eprintln!("アドオン: カメラのプリセットを読まない {}: {e}", path.display()),
        }
    }
    if names.is_empty() {
        return;
    }
    // バニラの中身（数の後ろ）にそのまま足す
    let van = crate::data::vanilla().bds[&198].to_vec();
    let mut r = crate::proto::io::Reader::new(&van);
    let n = r.varu32().unwrap_or(VANILLA);
    let mut w = Writer::new();
    w.varu32(n + items.len() as u32);
    w.bytes(r.rest());
    for b in &items {
        w.bytes(b);
    }
    eprintln!("アドオン: カメラのプリセット {}", names.len());
    let _ = CAMS.set(Cams { names, body: w.into_inner() });
}

/// 入室時の CameraPresets
pub fn packet() -> Vec<u8> {
    match CAMS.get() {
        Some(c) => crate::proto::packets::packet(198, |w| {
            w.bytes(&c.body);
        }),
        None => crate::data::bds_packet(198),
    }
}

/// /camera set の番号（パックのもの）
pub fn index(name: &str) -> Option<u32> {
    CAMS.get()?.names.iter().position(|n| n == name).map(|i| VANILLA + i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.66 が送った t:cam_a・t:cam_b と同じ形
    #[test]
    fn like_bds() {
        let a: J = serde_json::from_str(r#"{"identifier":"t:cam_a","inherit_from":"minecraft:free","player_effects":false,"listener":"player","pos_x":1,"pos_y":2,"pos_z":3,"rot_x":10,"rot_y":20}"#).unwrap();
        let (_, b) = encode(&a).unwrap();
        let want = "07743a63616d5f610e6d696e6563726166743a6672656501" .to_string()
            + "0000803f01000000400100004040010000204101" + "0000a041" + "0000000000000000000000" + "0101" + "0100" + "0000" + "0100";
        assert_eq!(hex(&b), want);
        let bj: J = serde_json::from_str(r#"{"identifier":"t:cam_b","inherit_from":"minecraft:follow_orbit","radius":6,"view_offset":[1.5,0.5],"entity_offset":[0,1,0],"rotation_speed":0.2,"snap_to_target":true,"continue_targeting":true,"tracking_radius":40,"listener":"camera","player_effects":true}"#).unwrap();
        let (_, b) = encode(&bj).unwrap();
        let want = "07743a63616d5f62166d696e6563726166743a666f6c6c6f775f6f72626974".to_string()
            + "0000000000" + "01cdcc4c3e" + "0101" + "0000" + "0101" + "0100002042" + "010000c03f0000003f" + "01000000000000803f00000000" + "010000c040" + "0000" + "0100" + "0101" + "0000" + "0100";
        assert_eq!(hex(&b), want);
        let bad: J = serde_json::from_str(r#"{"identifier":"t:x","yaw_limit_min":-45}"#).unwrap();
        assert!(encode(&bad).is_err());
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
}
