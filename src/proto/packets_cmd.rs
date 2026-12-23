//! コマンドで使うパケット（gophertunnel v1.63.0 の packet/ の Marshal に合わせる）。

use super::io::{Reader, Result};
use super::packets::packet;

/// CommandRequest の送り主（返事の CommandOutput にそのまま入れて返す）。
#[derive(Clone, Debug, Default)]
pub struct CommandOrigin {
    /// "player" など（文字の列挙）
    pub origin: String,
    /// 読んだままの 16 バイト（並べ替えずに返す）
    pub uuid_raw: [u8; 16],
    pub request_id: String,
    pub player_unique_id: i64,
}

/// CommandRequest（コマンド行・送り主・Internal・版）。
pub fn read_command_request(r: &mut Reader) -> Result<(String, CommandOrigin)> {
    let line = r.string()?;
    let origin = r.string()?;
    let mut uuid_raw = [0u8; 16];
    uuid_raw.copy_from_slice(r.take(16)?);
    let request_id = r.string()?;
    let player_unique_id = r.i64()?;
    Ok((line, CommandOrigin { origin, uuid_raw, request_id, player_unique_id }))
}

/// CommandOutput（type "alloutput"）。messages は (翻訳キー, 成功か, 引数)。
pub fn command_output(o: &CommandOrigin, success_count: u32, messages: &[(String, bool, Vec<String>)]) -> Vec<u8> {
    command_output_typed(o, "alloutput", success_count, messages)
}

/// 出力の型つき（BDS は sendcommandfeedback が false のとき silent。12/13 BDS 1.26.70.3 で確かめた）
pub fn command_output_typed(o: &CommandOrigin, ty: &str, success_count: u32, messages: &[(String, bool, Vec<String>)]) -> Vec<u8> {
    packet(79, |w| {
        w.string(if o.origin.is_empty() { "player" } else { &o.origin });
        w.bytes(&o.uuid_raw);
        w.string(&o.request_id).i64(o.player_unique_id);
        w.string(ty).u32(success_count);
        w.varu32(messages.len() as u32);
        for (m, ok, params) in messages {
            w.string(m).bool(*ok).varu32(params.len() as u32);
            for p in params {
                w.string(p);
            }
        }
        w.bool(false); // DataSet なし
    })
}

/// Text の type 10（object）・9（object whisper）・11（object announcement）。中身は rawtext の JSON。
pub fn text_object(ty: u8, json: &str) -> Vec<u8> {
    packet(9, |w| {
        // BDS の JSON の文（tellraw・sendMessage）は末尾に改行が付く（12/8 ロビーで撮った 1.26.66.1）
        if json.ends_with('\n') {
            w.bool(false).u8(0).u8(ty).string(json);
        } else {
            w.bool(false).u8(0).u8(ty).string(&format!("{json}\n"));
        }
        w.string("").string("").bool(false);
    })
}

/// Text の type 8（announcement、/say）: 「[名前] 本文」。
pub fn text_announcement(source: &str, message: &str) -> Vec<u8> {
    packet(9, |w| {
        w.bool(false).u8(1).u8(8).string(source).string(message);
        w.string("").string("").bool(false);
    })
}

/// Text の発言者つきの形（type 1 chat・7 whisper・8 announcement）。
pub fn text_with_source(ty: u8, source: &str, message: &str) -> Vec<u8> {
    packet(9, |w| {
        w.bool(false).u8(1).u8(ty).string(source).string(message);
        w.string("").string("").bool(false);
    })
}

/// SetTitle。action: 0 clear・1 reset・2 title・3 subtitle・4 actionbar・5 times・6/7/8 は JSON（title/subtitle/actionbar）。
pub fn set_title(action: i32, text: &str, times: [i32; 3]) -> Vec<u8> {
    packet(88, |w| {
        w.vari32(action).string(text).vari32(times[0]).vari32(times[1]).vari32(times[2]);
        w.string("").string("").string("");
    })
}

/// PlaySound（位置は 8 倍の BlockPos）。
pub fn play_sound(name: &str, pos: [f32; 3], volume: f32, pitch: f32) -> Vec<u8> {
    packet(86, |w| {
        w.string(name);
        w.block_pos([(pos[0] * 8.0) as i32, (pos[1] * 8.0) as i32, (pos[2] * 8.0) as i32]);
        w.f32(volume).f32(pitch).vari32(0).bool(false);
        w.bool(false).bool(false); // Handle・PlaybackPositionSeconds なし
    })
}

/// PlaySound に Handle（ScriptAPI の SoundInstance。あとで ClientboundUpdateSoundData で動かす）を付けたもの
pub fn play_sound_handle(name: &str, pos: [f32; 3], volume: f32, pitch: f32, handle: u64) -> Vec<u8> {
    packet(86, |w| {
        w.string(name);
        w.block_pos([(pos[0] * 8.0) as i32, (pos[1] * 8.0) as i32, (pos[2] * 8.0) as i32]);
        w.f32(volume).f32(pitch).vari32(0).bool(false);
        w.bool(true).u64(handle).bool(false); // Handle あり・PlaybackPositionSeconds なし
    })
}

/// ClientboundUpdateSoundData（348）: 鳴っている音（PlaySound の Handle）を動かす。
/// kind: 0 止める・1 音量(a)・2 音程(a)・3 だんだん(a 秒で b の音量へ)・4 位置へ飛ぶ(a 秒)・5 一時停止・6 再開。
/// 形は gophertunnel（1.26.30 から。#549 で型の前に variant の番号が要ると直った）: u64 Handle・varuint 番号・u8 型・値
pub fn update_sound_data(handle: u64, kind: u8, a: f32, b: f32) -> Vec<u8> {
    packet(348, |w| {
        w.u64(handle).varu32(kind as u32).u8(kind);
        match kind {
            1 | 2 | 4 => {
                w.f32(a);
            }
            3 => {
                w.f32(a).f32(b);
            }
            _ => {}
        }
    })
}

pub fn stop_sound(name: &str, all: bool) -> Vec<u8> {
    packet(87, |w| {
        w.string(name).bool(all).bool(false);
    })
}

/// SpawnParticleEffect（次元・エンティティ -1・位置・名前・MoLang なし）。
pub fn spawn_particle(dim: u8, pos: [f32; 3], name: &str) -> Vec<u8> {
    packet(118, |w| {
        w.u8(dim).vari64(-1).vec3(pos).string(name).bool(false);
    })
}

/// SpawnParticleEffect に MoLang の変数（JSON。BDS はスクリプトからは無くても "[]\n" を付ける）を付けて
pub fn spawn_particle_molang(dim: u8, pos: [f32; 3], name: &str, molang: &str) -> Vec<u8> {
    packet(118, |w| {
        w.u8(dim).vari64(-1).vec3(pos).string(name).bool(true).string(molang);
    })
}

/// CameraShake（type 0 位置・1 回転、action 0 add・1 stop）。
pub fn camera_shake(intensity: f32, duration: f32, ty: u8, action: u8) -> Vec<u8> {
    packet(159, |w| {
        w.f32(intensity).f32(duration).u8(ty).u8(action);
    })
}

pub fn player_fog(stack: &[String]) -> Vec<u8> {
    packet(160, |w| {
        w.varu32(stack.len() as u32);
        for s in stack {
            w.string(s);
        }
    })
}

/// SetHud（要素の番号・0 hide/1 reset）。
pub fn set_hud(elements: &[i32], visibility: i32) -> Vec<u8> {
    packet(308, |w| {
        w.varu32(elements.len() as u32);
        for e in elements {
            w.vari32(*e);
        }
        w.vari32(visibility);
    })
}

pub fn set_display_objective(slot: &str, objective: &str, display: &str, criteria: &str, sort: i32) -> Vec<u8> {
    packet(107, |w| {
        w.string(slot).string(objective).string(display).string(criteria).vari32(sort);
    })
}

pub fn remove_objective(name: &str) -> Vec<u8> {
    packet(106, |w| {
        w.string(name);
    })
}

/// スコアの 1 行。
pub enum ScoreEntry<'a> {
    /// 消す（entry id, objective）
    Remove(i64, &'a str),
    /// プレイヤー（entry id, objective, 点, unique id）
    Player(i64, &'a str, i32, i64),
    /// 名前だけ（entry id, objective, 点, 表示名）
    Fake(i64, &'a str, i32, &'a str),
}

/// SetScore（ScoreboardEntry: varuint32 の種類 → 種類の名前 → entry id → 中身）。
pub fn set_score(entries: &[ScoreEntry]) -> Vec<u8> {
    packet(108, |w| {
        w.varu32(entries.len() as u32);
        for e in entries {
            match e {
                ScoreEntry::Remove(id, obj) => {
                    w.varu32(0).string("remove").vari64(*id);
                    w.bool(true).string(obj);
                }
                ScoreEntry::Player(id, obj, score, uid) => {
                    w.varu32(1).string("changeplayer").vari64(*id);
                    w.string(obj).i32(*score).vari64(*uid);
                }
                ScoreEntry::Fake(id, obj, score, name) => {
                    w.varu32(3).string("changefakeplayer").vari64(*id);
                    w.string(obj).i32(*score).string(name);
                }
            }
        }
    })
}

/// UpdateSoftEnum（action 0 add・1 remove・2 set）。
pub fn update_soft_enum(name: &str, options: &[String], action: u8) -> Vec<u8> {
    packet(114, |w| {
        w.string(name).varu32(options.len() as u32);
        for o in options {
            w.string(o);
        }
        w.u8(action);
    })
}

/// UnlockedRecipes（2 newly unlocked・3 remove・4 remove all）。
pub fn unlocked_recipes(ty: u32, recipes: &[String]) -> Vec<u8> {
    packet(199, |w| {
        w.u32(ty).varu32(recipes.len() as u32);
        for r in recipes {
            w.string(r);
        }
    })
}

/// CorrectPlayerMovePrediction（クライアントの位置をサーバーの位置へ直す。ピストンに押されたとき BDS が入力ごとに送る）。
pub fn correct_player_move(pos: [f32; 3], delta: [f32; 3], pitch: f32, yaw: f32, on_ground: bool, tick: u64) -> Vec<u8> {
    packet(161, |w| {
        w.u8(0).vec3(pos).vec3(delta).f32(pitch).f32(yaw);
        w.bool(false); // vehicle angular velocity なし
        w.bool(on_ground).varu64(tick);
    })
}

/// MoveActorAbsolute（落ちている物などを動かす。flags 1 = 地面、2 = teleport）。
pub fn move_actor_absolute(rid: u64, pos: [f32; 3], flags: u8) -> Vec<u8> {
    packet(18, |w| {
        w.varu64(rid).u8(flags).vec3(pos).u8(0).u8(0).u8(0);
    })
}

/// MoveActorDelta（111）で、本人の体も動かす（ForceMoveLocalEntity）。pos は目の位置の絶対値で、None の軸は付けない。
/// BDS 1.26.70.3 がピストンで人を押した tick に本人へ送る形（12/23 #1628）: 向きなし・OnGround/ForceMove/ForceCompletion は false・Ticks 0
pub fn move_local_player(rid: u64, pos: [Option<f32>; 3]) -> Vec<u8> {
    packet(111, |w| {
        w.varu64(rid);
        for v in pos {
            w.bool(v.is_some());
            if let Some(v) = v {
                w.f32(v);
            }
        }
        // 向き 3 つ（なし）・OnGround・ForceMove・ForceMoveLocalEntity・ForceCompletion・Ticks
        w.bool(false).bool(false).bool(false).bool(false).bool(false).bool(true).bool(false).varu64(0);
    })
}

#[cfg(test)]
mod sound_tests {
    use super::*;

    /// 本人を動かす MoveActorDelta（gophertunnel の Marshal と同じ並び）
    #[test]
    fn move_local_player_bytes() {
        let p = move_local_player(1, [None, Some(104.62001), None]);
        let mut want = vec![111, 1, 0, 1];
        want.extend_from_slice(&104.62001f32.to_le_bytes());
        want.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0, 0]);
        assert_eq!(p, want);
    }

    /// ClientboundUpdateSoundData の形（gophertunnel の Marshal と同じ並び）
    #[test]
    fn update_sound_data_bytes() {
        // 見出し 348 = varuint [0xdc, 0x02]
        let p = update_sound_data(7, 3, 1.5, 0.25);
        assert_eq!(&p[..2], &[0xdc, 0x02]);
        let mut want = vec![0xdc, 0x02];
        want.extend_from_slice(&7u64.to_le_bytes());
        want.extend_from_slice(&[3, 3]);
        want.extend_from_slice(&1.5f32.to_le_bytes());
        want.extend_from_slice(&0.25f32.to_le_bytes());
        assert_eq!(p, want);
        // 止める・一時停止は値なし
        assert_eq!(update_sound_data(1, 5, 0.0, 0.0).len(), 2 + 8 + 2);
    }

    /// Handle 付きの PlaySound は Handle なしより 8 バイト長い（あり印 1 + u64）
    #[test]
    fn play_sound_handle_len() {
        let a = play_sound("note.harp", [0.0; 3], 1.0, 1.0);
        let b = play_sound_handle("note.harp", [0.0; 3], 1.0, 1.0, 9);
        assert_eq!(b.len(), a.len() + 8);
    }
}
