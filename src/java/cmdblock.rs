//! Java のコマンドブロック（JAVA-PARITY.md B15）。
//! Java のクライアントは、OP の段 2 以上・クリエイティブでコマンドブロックを右クリックすると、自分で設定の画面を開く
//! （中身はクライアントの持つブロックエンティティ。ここで CommandBlock を Java の command_block（23）にして送る）。
//! 「完了」で SET_COMMAND_BLOCK が来るので、統合版の CommandBlockUpdate（Event::CommandBlock → game/command_block.rs の update）にする。
//! Java の画面に無い値（遅延 TickDelay・最初の tick に動く・名前）は、今のブロックエンティティの値のまま。
use super::codec::Nbt;
use crate::game::session::{Event, Session, Shared};
use crate::proto::nbt::Compound;

/// block_entity_type の command_block
pub const KIND: i32 = 23;

/// 統合版の CommandBlock → Java の NBT（BaseCommandBlock・CommandBlockEntity が読む名前）
pub fn java(be: &Compound) -> Option<(i32, Nbt)> {
    let b = |k: &str| Nbt::Byte((be.int(k).unwrap_or(0) != 0) as i8);
    let mut v = vec![
        ("Command".into(), Nbt::Str(be.str("Command").unwrap_or("").to_string())),
        ("SuccessCount".into(), Nbt::Int(be.int("SuccessCount").unwrap_or(0) as i32)),
        ("TrackOutput".into(), b("TrackOutput")),
        ("powered".into(), b("powered")),
        ("conditionMet".into(), b("conditionMet")),
        ("auto".into(), b("auto")),
    ];
    let out = be.str("LastOutput").unwrap_or("");
    if !out.is_empty() {
        v.push(("LastOutput".into(), Nbt::Str(out.to_string())));
    }
    Some((KIND, Nbt::Compound(v)))
}

/// SET_COMMAND_BLOCK（位置・コマンド・種類 varint（0 チェーン・1 リピート・2 インパルス）・印 byte（1 出力を残す・2 条件付き・4 常時））
pub(crate) fn set(s: &mut Session, shared: &Shared, pos: [i32; 3], command: String, mode: i32, flags: u8) {
    let be = shared.world().and_then(|w| w.block_entity(pos, &shared.blocks, shared.fallback_block)).unwrap_or_default();
    let u = crate::game::command_block::Update {
        block: true,
        pos,
        // 統合版の番号: 0 インパルス・1 リピート・2 チェーン
        mode: match mode {
            0 => 2,
            1 => 1,
            _ => 0,
        },
        needs_redstone: flags & 4 == 0,
        conditional: flags & 2 != 0,
        minecart: 0,
        command,
        last_output: String::new(),
        name: be.str("CustomName").unwrap_or("").to_string(),
        filtered_name: String::new(),
        track_output: flags & 1 != 0,
        tick_delay: be.int("TickDelay").unwrap_or(0).max(0) as u32,
        first_tick: be.int("ExecuteOnFirstTick").unwrap_or(1) != 0,
    };
    s.events.push(Event::CommandBlock(u));
}
