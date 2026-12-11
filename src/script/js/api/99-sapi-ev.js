// ScriptAPI の JS 側の一部（99-sapi-ev.js）。99-hooks.js の後ろ。A_EVENTS に足す。
// 形は 2.13.0-beta.1.26.70-stable の index.d.ts（/srv/bulk/work/sapi-dts/）に合わせた。BDS では撮っていない。
// - portalActivate（after）: PortalActivateAfterEvent { dimension（火をつけた次元）・location（火をつけた位置）・player?（火をつけた人。分からなければ undefined） }。
//   プレイヤーが火打石などでネザーゲートに火をつけたとき（Rust: game/ticking/use_item.rs）。BDS の出る条件・location（枠の中のどこか）は撮っていない。
//   ここでは火をつけた所（火を置こうとした場所）を渡す。ディスペンサーの火の玉・火の広がりでつくときは出さない（d.ts は出すと読めるが、KDS はまだ見ていない）。
// - entityUpgrade・soundCompleted・virtualContainerClose・virtualContainerItemChange・worldClockOnRestart: 名前（購読口）だけ。
//   出す元が KDS に無い（66-virtual-sound.js・64-clock.js の説明）。購読すると「未実装」に数える（A_NOT_YET）。
//   引数の形（d.ts）: EntityUpgradeAfterEvent { entity, upgradeId, getModifiers() }・SoundCompletedAfterEvent { soundInstanceId }・
//   VirtualContainerCloseAfterEvent { container, items, player, reason }・VirtualContainerItemChangeAfterEvent { beforeItemStack?, container, itemStack?, player, slot }・
//   WorldClockOnRestartBeforeEvent { cancel, clock, newTime }。購読の絞り込みは VirtualContainerEventOptions { containers? }・WorldClockEventOptions・EntityDataDrivenTriggerEventOptions。
    Object.assign(A_EVENTS, {
        "WorldAfterEvents.portalActivate": (a) => ({ dimension: dims[a.d ?? 0], location: v3(a.l), player: E_(a.player) }),
    });
    for (const n of ["WorldAfterEvents.entityUpgrade", "WorldAfterEvents.soundCompleted", "WorldAfterEvents.virtualContainerClose", "WorldAfterEvents.virtualContainerItemChange", "WorldBeforeEvents.worldClockOnRestart"]) A_NOT_YET.add(n);
