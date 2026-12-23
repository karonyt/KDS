// ScriptAPI の JS 側の一部（66-virtual-sound.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// @minecraft/server 2.13.0-beta（BDS 1.26.70.3）で増えた VirtualContainer 系と SoundInstance 系の名前。
// 形・投げる例外は 2.13.0-beta.1.26.70-stable の index.d.ts（/srv/bulk/work/sapi-dts/）の説明文に合わせた（12/11）。**実際の BDS では撮っていない**。
// - VirtualContainer: 中身は JS の中だけに持つ入れ物（Container の読み書きはすべて使える）。create({ size, title? }) で作る。
//   KDS には「スクリプトが作った入れ物を開く窓」（ContainerOpen と、窓の中の持ち物の操作の受け取り）が無いので、
//   open() は VirtualContainerOpenError で断る（理由は、死んでいる・寝ている・観戦中ならその理由、それ以外は PlayerNotReady。
//   窓が作れないときに BDS がどの理由を使うかは未確認）。見ている人がいないので getViewers() はいつも []、
//   close() は 0（閉じるよう頼んだ窓が無い）、virtualContainerClose・virtualContainerItemChange は（窓から人が操作したときだけ出るので）出ない。
// - SoundInstance・SoundDefinition・SoundDurationInfo: 作れない入れ物のクラス（new は TypeError）。KDS は音の長さを持たない
//   （world.soundDefinitionRegistry.getDefinitions() も BDS のバニラどおり []）ので、soundCompleted は出ない。
//   Dimension.playSound・Player.playSound・playMusic が SoundInstance を返し、fade・seekTo・setPitch・setVolume・pause・resume・stop は
//   PlaySound の Handle あてに ClientboundUpdateSoundData を送る（12/13）。
    const VirtualContainerOpenError = karoErrClass("VirtualContainerOpenError");
    errField(VirtualContainerOpenError.prototype, "reason"); // 投げる前からクラスに reason の getter がある（ERR_REASON と同じ）
    const vcErr = (r, m) => new VirtualContainerOpenError(m ?? `Failed to open virtual container: ${r}`, { reason: r });
    const utf8len = (str) => { let n = 0; for (const ch of String(str)) { const c = ch.codePointAt(0); n += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4; } return n; };
    const vcPlayer = (p) => {
        if (!(p instanceof Player)) throw new TypeError("Native type conversion failed.\nFunction argument [0] ('player') expected type: Player");
        if (!p.isValid) throw new (EXPORT[S]?.InvalidEntityError ?? KaroError)("Failed to call function 'VirtualContainer' due to Entity being invalid (has the Entity been removed?).", { id: p.id, type: "minecraft:player" });
        return p;
    };
    const VC_STORE = new WeakMap(); // VirtualContainer → { title, items: [データ|null] }
    let vcSeq = 0;
    class VirtualContainer extends Container {
        constructor() { throw new TypeError("No constructor for native class 'VirtualContainer'."); }
        _s() { return VC_STORE.get(this); }
        get title() { return this._s().title; }
        get isValid() { return true; }
        get size() { return this._s().items.length; }
        get emptySlotsCount() { return this._s().items.filter((x) => x === null).length; }
        _list() { return this._s().items.slice(); }
        getItem(slot) { const d = this._s().items[this._slot(slot)]; return d === null ? undefined : ItemStack._from(JSON.parse(JSON.stringify(d))); }
        setItem(slot, item) {
            if (item !== undefined && item !== null && !(item instanceof ItemStack)) throw new TypeError("setItem: itemStack");
            this._s().items[this._slot(slot)] = item ? JSON.parse(item._to()) : null;
        }
        addItem(item) {
            // 実際の入れ物と同じく、持てる数までに切り、同じ物の山へ足してから空きへ入れる
            const max = item.maxAmount;
            let left = Math.min(item._d.n, max);
            const items = this._s().items;
            const put = (i, base) => {
                const n = Math.min(left, max - (base?.n ?? 0));
                if (n <= 0) return;
                items[i] = base ? { ...base, n: base.n + n } : { ...JSON.parse(item._to()), n };
                left -= n;
            };
            for (let i = 0; i < items.length && left > 0; i++) if (items[i] && ItemStack._from(items[i]).isStackableWith(item)) put(i, items[i]);
            for (let i = 0; i < items.length && left > 0; i++) if (items[i] === null) put(i, null);
            if (left === 0) return undefined;
            const r = item.clone(); r._d.n = left; return r;
        }
        clearAll() { this._s().items.fill(null); }
        // 閉じるよう頼んだ画面の数を返す（KDS は画面を出さないので、いつも 0）。player が無効なら InvalidEntityError
        close(player) { if (player !== undefined) vcPlayer(player); return 0; }
        getViewers() { return []; }
        open(player) {
            vcPlayer(player);
            // 窓を出す仕組みが KDS に無い。d.ts の理由: ContainerScreenOpen・PlayerDead・PlayerNotReady・PlayerSleeping・PlayerSpectating・PreviousScreenClosing
            let gm = "", dead = false, sleeping = false;
            try { gm = player.getGameMode(); } catch { /* 無効な人 */ }
            try { dead = (player.getComponent("minecraft:health")?.currentValue ?? 1) <= 0; } catch { /* 体力が読めない */ }
            try { sleeping = !!player.isSleeping; } catch { /* 読めない */ }
            if (dead) throw vcErr("PlayerDead");
            if (gm === "Spectator") throw vcErr("PlayerSpectating");
            if (sleeping) throw vcErr("PlayerSleeping");
            throw vcErr("PlayerNotReady", "Failed to open virtual container: KDS cannot show script-created container windows yet.");
        }
    }
    class VirtualContainerManager {
        constructor() { throw new TypeError("No constructor for native class 'VirtualContainerManager'."); }
        // d.ts: create(options: VirtualContainerOptions)。size（1〜54・必須）と title（256 バイトまで・既定は空）。外は PropertyOutOfBoundsError
        create(options) {
            if (options === null || typeof options !== "object") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('options') expected type: VirtualContainerOptions");
            if (typeof options.size !== "number" || Number.isNaN(options.size)) throw new TypeError("Native type conversion failed.\nFunction argument [0] ('options') expected type: VirtualContainerOptions (size: number)");
            if (options.title !== undefined && typeof options.title !== "string") throw new TypeError("Native type conversion failed.\nFunction argument [0] ('options') expected type: VirtualContainerOptions (title?: string)");
            const size = Math.floor(options.size);
            const title = options.title ?? "";
            if (!(size >= 1 && size <= 54)) throw ierr("PropertyOutOfBoundsError", `Unsupported or out of bounds value set on Property: size, Value: ${size}, Property bounds: [1, 54]`);
            if (utf8len(title) > 256) throw ierr("PropertyOutOfBoundsError", `Unsupported or out of bounds value set on Property: title, Value: ${utf8len(title)}, Property bounds: [0, 256]`);
            const c = Object.create(VirtualContainer.prototype);
            // transferItem が this._k / this._o で同じ入れ物かを比べるので、入れ物ごとに別の値を持たせる
            c._k = -1; c._o = `virtual:${++vcSeq}`; c._n = size;
            VC_STORE.set(c, { title, items: new Array(size).fill(null) });
            return c;
        }
    }
    const vcMgr = Object.create(VirtualContainerManager.prototype);
    Object.defineProperty(World.prototype, "virtualContainerManager", { get() { return vcMgr; }, enumerable: true, configurable: true });

    // ---- 音 ----
    // 中身は WeakMap に入れる（作る口は今は無い。音の長さ・再生の制御を KDS が持ったら playSound から作る）
    const SND = new WeakMap();
    const noCtor = (name, fields) => {
        const C = ({ [name]: class { constructor() { throw new TypeError(`No constructor for native class '${name}'.`); } } })[name];
        for (const f of fields) Object.defineProperty(C.prototype, f, { get() { return SND.get(this)?.[f]; }, enumerable: true, configurable: true });
        return C;
    };
    const SoundInstance = noCtor("SoundInstance", ["attachedEntity", "durationInfo", "id", "recipient", "soundEventId"]);
    const SoundDefinition = noCtor("SoundDefinition", ["durationInfo", "musicInfo", "soundEventId", "tags"]);
    const SoundDurationInfo = noCtor("SoundDurationInfo", ["duration", "isActive"]);
    SoundDurationInfo.prototype.getPlaybackPosition = function () { return SND.get(this)?.pos ?? 0; };
    // 鳴っている音は PlaySound の Handle（SoundInstance の id）で ClientboundUpdateSoundData（348）を送って動かす（1.26.30 からのパケット）。
    // 引数の範囲は d.ts どおりに確かめる（範囲の外は ArgumentOutOfBoundsError）
    const sndNum = (i, n, v, lo, hi) => {
        if (typeof v !== "number" || Number.isNaN(v)) throw new TypeError(`Native type conversion failed.\nFunction argument [${i}] ('${n}') expected type: number`);
        if (v < lo || v > hi) throw argOut(i, v, lo, hi);
    };
    // kind: 0 止める・1 音量・2 音程・3 だんだん・4 位置へ飛ぶ・5 一時停止・6 再開（packets_cmd.rs の update_sound_data）
    const sndUpd = (o, kind, a = 0, b = 0) => { const d = SND.get(o); if (d?.h) N.sound_upd(d.to.dim, d.to.players, d.h, kind, a, b); };
    SoundInstance.prototype.fade = function (duration, targetVolume) { sndNum(0, "duration", duration, 0, Infinity); sndNum(1, "targetVolume", targetVolume, 0, Infinity); sndUpd(this, 3, duration, targetVolume); };
    SoundInstance.prototype.seekTo = function (seconds) { sndNum(0, "seconds", seconds, 0, 107374184); sndUpd(this, 4, seconds); };
    SoundInstance.prototype.setPitch = function (pitch) { sndNum(0, "pitch", pitch, 0.01, 10); sndUpd(this, 2, pitch); };
    SoundInstance.prototype.setVolume = function (volume) { sndNum(0, "volume", volume, 0, 10); sndUpd(this, 1, volume); };
    SoundInstance.prototype.pause = function () { sndUpd(this, 5); };
    SoundInstance.prototype.resume = function () { sndUpd(this, 6); };
    SoundInstance.prototype.stop = function () { sndUpd(this, 0); };
    // playSound / playMusic が返す SoundInstance を作る（10-entity・40-dimension・60-world から呼ぶ）。
    // to: 送り先 { dim, players: [Entity.id…]（空ならその次元の全員） }・send(handle): PlaySound を Handle 付きで送る。id は Handle の文字。
    // durationInfo は KDS が音の長さを持たないので undefined（BDS の値は未確認）
    // 番号は本体を起こした時刻から数える。KDS は人をつないだまま本体の入れ替え・サーバー移動をするので、1 から数え直すと、
    // クライアントが前に受け取った番号をもう一度使うことになる（BDS は起こし直すと必ずつなぎ直しになり、同じ番号は来ない）。
    // 同じ番号の音をクライアントが鳴らさないかは確かめていない（推測。12/23「レベルアップの音が鳴らない」の用心）
    let sndSeq = Date.now() * 1000;
    globalThis[Symbol.for("karo.mkSound")] = (soundEventId, recipient, attachedEntity, to, send) => {
        const h = ++sndSeq;
        send?.(h);
        const o = Object.create(SoundInstance.prototype);
        SND.set(o, { id: String(h), h, to: to ?? { dim: 0, players: [] }, soundEventId, recipient, attachedEntity, durationInfo: undefined });
        return o;
    };
    exportApi(S, { VirtualContainer, VirtualContainerManager, VirtualContainerOpenError, SoundInstance, SoundDefinition, SoundDurationInfo });
