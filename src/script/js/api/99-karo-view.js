// ScriptAPI の JS 側の一部（99-karo-view.js）。karo だけの API: 見る人ごとの見え方（karo.view）。99-karo.js の後ろ。
// Rust: src/script/host/view.rs（N.vw_*）・src/game/view.rs（送る直前の書き換え）。型は docs/karo-view.d.ts、説明は docs/karo-view.md。
// 見る人（viewer: Player）1 人にだけ、名前・隠す・偽ブロック・時刻・天気・ゲームルールを変えて見せる。ほかの人には変わらない。
// 上書きはこの鯖の中だけ（保存しない）。見る人が抜ける・別の鯖へ移ると消える。
// 見た目だけ: 当たり判定・壊す・置く・ゲームの時刻と天気・ゲームルールの働きは、サーバーの本当の値のまま。
    {
        const vwPid = (p, what) => { if (!(p instanceof Player)) throw new TypeError(`karo.view.${what}: viewer は Player`); return p.id; };
        const vwEid = (e, what) => { if (!(e instanceof Entity)) throw new TypeError(`karo.view.${what}: entity は Entity`); return e.id; };
        const vwDim = (d, what) => {
            const i = typeof d === "number" ? d : d instanceof Dimension ? d._i : dimIndex(typeof d === "string" ? d : d?.id ?? "");
            if (!(i >= 0)) throw new KaroError(`karo.view.${what}: Dimension '${d?.id ?? d}' is invalid.`);
            return i;
        };
        const vwLoc = (l, what) => {
            if (!l || ![l.x, l.y, l.z].every(Number.isFinite)) throw new TypeError(`karo.view.${what}: location は {x, y, z}`);
            return [Math.floor(l.x), Math.floor(l.y), Math.floor(l.z)];
        };
        const WEATHER = ["Clear", "Rain", "Thunder"];
        const view = Object.freeze({
            // ---- 頭の上の名前 ----
            // setNameTag(viewer, entity, nameTag): viewer にだけ entity の名前を nameTag に見せる（"" で名前を消して見せる）。
            // 本体の nameTag が変わっても、近づき直しても、上書きのまま
            setNameTag(viewer, entity, nameTag) { return N.vw_name(vwPid(viewer, "setNameTag"), vwEid(entity, "setNameTag"), String(nameTag ?? "")) ?? false; },
            // resetNameTag(viewer, entity?): 本当の名前に戻す（entity を省くと全部）
            resetNameTag(viewer, entity) {
                if (entity === undefined) return N.vw_reset(vwPid(viewer, "resetNameTag"), "names") > 0;
                return N.vw_name(vwPid(viewer, "resetNameTag"), vwEid(entity, "resetNameTag"), null) ?? false;
            },
            // getNameTag(viewer, entity): 上書きした名前（無ければ undefined）
            getNameTag(viewer, entity) { return N.vw_name_get(vwPid(viewer, "getNameTag"), vwEid(entity, "getNameTag")) ?? undefined; },

            // ---- 隠す・見せる ----
            // hideEntity(viewer, entity): viewer にだけ entity（モブ・プレイヤー・落ちている物）を見えなくする。自分は隠せない
            hideEntity(viewer, entity) { return N.vw_hide(vwPid(viewer, "hideEntity"), vwEid(entity, "hideEntity"), true) ?? false; },
            // showEntity(viewer, entity?): 隠すのをやめる（entity を省くと全部）。モブは 10 tick 以内、プレイヤーは 5 tick 以内に出る
            showEntity(viewer, entity) {
                if (entity === undefined) return N.vw_reset(vwPid(viewer, "showEntity"), "hidden") > 0;
                return N.vw_hide(vwPid(viewer, "showEntity"), vwEid(entity, "showEntity"), false) ?? false;
            },
            isEntityHidden(viewer, entity) { return N.vw_hidden(vwPid(viewer, "isEntityHidden"), vwEid(entity, "isEntityHidden")); },

            // ---- 偽ブロック ----
            // setBlockPermutation(viewer, dimension, location, permutation): viewer にだけ、その位置のブロックを permutation に見せる。
            // 当たり判定・壊す・置く・レッドストーンはサーバーの本当のブロックのまま（クライアントの見た目とずれる。
            // 例: 空気に石を見せると、その人は石の上に立とうとしてサーバーに戻される・石に見えるだけで中を歩ける）
            setBlockPermutation(viewer, dimension, location, permutation) {
                if (!(permutation instanceof BlockPermutation)) throw new TypeError("karo.view.setBlockPermutation: permutation は BlockPermutation");
                const [x, y, z] = vwLoc(location, "setBlockPermutation");
                return N.vw_block(vwPid(viewer, "setBlockPermutation"), vwDim(dimension, "setBlockPermutation"), x, y, z, permutation._r) !== null;
            },
            // setBlockType(viewer, dimension, location, blockType): blockType は "minecraft:stone" か BlockType（既定の状態）
            setBlockType(viewer, dimension, location, blockType) {
                const p = BlockPermutation.resolve(typeof blockType === "string" ? blockType : blockType?.id);
                return view.setBlockPermutation(viewer, dimension, location, p);
            },
            // getBlockPermutation(viewer, dimension, location): 見せている偽ブロック（無ければ undefined）
            getBlockPermutation(viewer, dimension, location) {
                const [x, y, z] = vwLoc(location, "getBlockPermutation");
                const r = N.vw_block_get(vwPid(viewer, "getBlockPermutation"), vwDim(dimension, "getBlockPermutation"), x, y, z);
                return r < 0 ? undefined : permOf(r);
            },
            // resetBlock(viewer, dimension, location): 本当のブロックに戻す。前に偽ブロックがあったか
            resetBlock(viewer, dimension, location) {
                const [x, y, z] = vwLoc(location, "resetBlock");
                return (N.vw_block(vwPid(viewer, "resetBlock"), vwDim(dimension, "resetBlock"), x, y, z, -1) ?? -1) >= 0;
            },
            // resetBlocks(viewer): 偽ブロックを全部戻す（戻した数）
            resetBlocks(viewer) { return N.vw_reset(vwPid(viewer, "resetBlocks"), "blocks"); },
            getBlockCount(viewer) { return N.vw_block_count(vwPid(viewer, "getBlockCount")); },

            // ---- 時刻 ----
            // setTimeOfDay(viewer, timeOfDay, { frozen? }): viewer にだけ時刻を見せる（world.setTimeOfDay と同じ 0〜23999・TimeOfDay）。
            // frozen（既定 true）: その時刻で止める（その人にだけ doDayLightCycle を false に見せる）。
            // frozen: false: 今の時刻からずらして、全体と同じ速さで進める
            setTimeOfDay(viewer, timeOfDay, options) {
                const t = Number(timeOfDay);
                if (!Number.isFinite(t)) throw new TypeError("karo.view.setTimeOfDay: timeOfDay は数");
                return N.vw_time(vwPid(viewer, "setTimeOfDay"), options?.frozen === false ? 2 : 1, Math.floor(t));
            },
            // getTimeOfDay(viewer): 見せている一日の中の時刻（上書きが無ければ undefined）
            getTimeOfDay(viewer) { const r = N.vw_time_get(vwPid(viewer, "getTimeOfDay")); return r ? r[0] : undefined; },
            isTimeFrozen(viewer) { const r = N.vw_time_get(vwPid(viewer, "isTimeFrozen")); return r ? r[1] === 1 : false; },
            // resetTime(viewer): 全体の時刻に戻す
            resetTime(viewer) { return N.vw_reset(vwPid(viewer, "resetTime"), "time") > 0; },

            // ---- 天気 ----
            // setWeather(viewer, weatherType): "Clear" | "Rain" | "Thunder"（WeatherType）。雨・雷はその人の見た目だけ（火は消えない・作物は濡れない）
            setWeather(viewer, weatherType) {
                const k = WEATHER.indexOf(String(weatherType));
                if (k < 0) throw new TypeError(`karo.view.setWeather: weatherType は ${WEATHER.join(" | ")}`);
                return N.vw_weather(vwPid(viewer, "setWeather"), k);
            },
            getWeather(viewer) { const k = N.vw_weather_get(vwPid(viewer, "getWeather")); return k < 0 ? undefined : WEATHER[k]; },
            resetWeather(viewer) { return N.vw_reset(vwPid(viewer, "resetWeather"), "weather") > 0; },

            // ---- ゲームルール ----
            // setGameRule(viewer, rule, value): その人のクライアントにだけ違う値を送る（GameRule の名前。大文字小文字は問わない）。
            // 効くのはクライアントが使うものだけ: showCoordinates・showDaysPlayed・doDayLightCycle（空の動き）・doImmediateRespawn（死んだ画面）・
            // locatorBar・showRecipeMessages・recipesUnlock など。サーバーが決めるもの（keepInventory・pvp・fallDamage…）はサーバーの値のまま
            setGameRule(viewer, rule, value) {
                if (typeof value !== "boolean" && typeof value !== "number") throw new TypeError("karo.view.setGameRule: value は boolean か number");
                const err = N.vw_rule(vwPid(viewer, "setGameRule"), String(rule), JSON.stringify(value));
                if (err) throw new KaroError(`karo.view.setGameRule: ${err}`);
                return true;
            },
            // getGameRule(viewer, rule): 上書きした値（無ければ undefined）
            getGameRule(viewer, rule) { const j = N.vw_rule_get(vwPid(viewer, "getGameRule"), String(rule)); return j === null || j === undefined ? undefined : JSON.parse(j); },
            // resetGameRule(viewer, rule?): 本当の値に戻す（rule を省くと全部）
            resetGameRule(viewer, rule) {
                if (rule === undefined) return N.vw_reset(vwPid(viewer, "resetGameRule"), "rules") > 0;
                const had = N.vw_rule_get(vwPid(viewer, "resetGameRule"), String(rule)) !== null;
                const err = N.vw_rule(vwPid(viewer, "resetGameRule"), String(rule), null);
                if (err) throw new KaroError(`karo.view.resetGameRule: ${err}`);
                return had;
            },
            // 座標の表示（setGameRule(viewer, "showCoordinates", show) と同じ）
            setShowCoordinates(viewer, show) { return view.setGameRule(viewer, "showCoordinates", !!show); },

            // ---- まとめて ----
            // reset(viewer): その人の上書きを全部外す（外した数）
            reset(viewer) { return N.vw_reset(vwPid(viewer, "reset"), "all"); },
        });
        // karo は凍っているので、view を足した物に取り替える（99-karo.js を書き換えない）
        g.karo = Object.freeze({ ...g.karo, view });
    }
