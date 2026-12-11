// ScriptAPI の JS 側の一部（99-sapi-ev.js）。99-hooks.js の後ろ。A_EVENTS に足す。
// - portalActivate（after）: プレイヤーが火打石などでネザーゲートに火をつけたとき（Rust: game/ticking/use_item.rs）。
//   BDS の出る条件・location（枠の中のどこか）は撮っていない。ここでは火をつけた所（火を置こうとした場所）を渡す。dimension はその人の今の次元。
// - virtualContainerClose・virtualContainerItemChange・soundCompleted・worldClockOnRestart: 名前（購読口）だけ。
//   出す元が KDS に無い（66-virtual-sound.js・64-clock.js の説明）。
    Object.assign(A_EVENTS, {
        "WorldAfterEvents.portalActivate": (a) => ({ dimension: dims[a.d ?? 0], location: v3(a.l), player: E_(a.player) }),
    });
