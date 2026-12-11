// ScriptAPI の JS 側の一部（66-virtual-sound.js）。mod.rs の JS_PARTS の順に 1 つの関数 (function (N, API) { … }) の中へつないで動かす。
// @minecraft/server 2.13.0-beta（BDS 1.26.70.3）で増えた VirtualContainer 系と SoundInstance 系の名前。
// **実際の BDS では撮っていない**（名前と欄は api.json＝index.d.ts から。引数の形・失敗の文は推測）。
// - VirtualContainer: 中身は JS の中だけに持つ入れ物（Container の読み書きはすべて使える）。
//   KDS には「スクリプトが作った入れ物を開く窓」（ContainerOpen と、窓の中の持ち物の操作の受け取り）が無いので、
//   open() は VirtualContainerOpenError で断る（理由は、死んでいる・観戦中ならその理由、それ以外は PlayerNotReady。
//   BDS には「窓が作れない」という理由が無く、どれが近いかは未確認）。見ている人がいないので getViewers() はいつも []、
//   close() は何もしない、virtualContainerClose・virtualContainerItemChange は（窓から人が操作したときだけ出るので）出ない。
// - SoundInstance・SoundDefinition・SoundDurationInfo: 作れない入れ物のクラス（new は TypeError）。KDS は音の長さを持たない
//   （world.soundDefinitionRegistry.getDefinitions() も BDS のバニラどおり []）ので、soundCompleted は出ない。
//   playSound が SoundInstance を返すかは 2.13 の型で確かめていないので、playSound の返り値は今のまま（undefined）。
    const VirtualContainerOpenError = karoErrClass("VirtualContainerOpenError");
    const vcErr = (r, m) => new VirtualContainerOpenError(m ?? `Failed to open virtual container: ${r}`, { reason: r });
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
        close() { /* 見ている人がいないので何もしない */ }
        getViewers() { return []; }
        open(player) {
            // 窓を出す仕組みが KDS に無い（未確認: BDS では死んでいる・観戦中・寝ている・別の画面を開いている人に対して理由つきで投げる）
            let gm = "";
            try { gm = player.getGameMode(); } catch { /* 無効な人 */ }
            if (gm === "Spectator") throw vcErr("PlayerSpectating");
            throw vcErr("PlayerNotReady", "Failed to open virtual container: KDS cannot show script-created container windows yet.");
        }
    }
    class VirtualContainerManager {
        constructor() { throw new TypeError("No constructor for native class 'VirtualContainerManager'."); }
        // 引数の形は推測: create(title, size?) か create({ title, size })。大きさの既定は 27（チェスト）、1〜54
        create(a, b) {
            const o = a !== null && typeof a === "object" && !("rawtext" in a) ? a : { title: a, size: b };
            const size = o.size === undefined ? 27 : Math.floor(+o.size);
            if (!(size >= 1 && size <= 54)) throw new RangeError(`Unsupported or out of bounds value passed to function argument. Value: ${size}, Argument min: 1, Argument max: 54`);
            const c = Object.create(VirtualContainer.prototype);
            // transferItem が this._k / this._o で同じ入れ物かを比べるので、入れ物ごとに別の値を持たせる
            c._k = -1; c._o = `virtual:${++vcSeq}`; c._n = size;
            VC_STORE.set(c, { title: o.title ?? "", items: new Array(size).fill(null) });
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
    // stop は stopsound で止められる。音量・音程・一時停止・シークは KDS が送れない（BDS の振る舞いは未確認）
    SoundInstance.prototype.stop = function () { const r = SND.get(this)?.recipient; if (r?.isValid) r.stopSound(this.soundEventId); };
    for (const m of ["fade", "pause", "resume", "seekTo", "setPitch", "setVolume"]) {
        SoundInstance.prototype[m] = function () { missing(`SoundInstance.${m}`); throw new KaroError(`SoundInstance.${m} is not supported by KDS yet.`); };
    }
    exportApi(S, { VirtualContainer, VirtualContainerManager, VirtualContainerOpenError, SoundInstance, SoundDefinition, SoundDurationInfo });
