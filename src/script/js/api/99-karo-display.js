// ScriptAPI の JS 側の一部（99-karo-display.js）。karo だけの「その人にだけ見せる」表示 globalThis.karo.display。
// 99-karo.js の前に置き、g.__karo_display（karo.display になる）と g.__karo_display_ev（karo.afterEvents に足すイベント）を作る。
// Rust: src/script/kdisplay.rs（N.kd_*）。一覧は docs/karo-display.md、型は docs/karo-display.d.ts。
    {
        const kdPid = (p, fn) => {
            if (!(p instanceof Player)) throw new TypeError(`karo.display.${fn}: player は Player`);
            if (!p.isValid) throw new KaroError(`karo.display.${fn}: player が無効（抜けた）`);
            return p.id;
        };
        // ---- 文字（Text 3 Popup・4 JukeboxPopup・5 Tip・6 System）----
        // 文字 → [本文, null]。RawMessage（{text}・{translate, with}・それらの rawtext）→ 文字か [キー, 引数]。
        // Text のこの型は rawtext の JSON を読まない（JSON の文が出せるのは sendMessage の型だけ）ので、ここで 1 つにほどく
        const plainOf = (m) => {
            if (typeof m === "string") return m;
            if (Array.isArray(m)) return m.map(plainOf).join("");
            if (m && typeof m === "object") {
                if (Array.isArray(m.rawtext) && Object.keys(m).length === 1) return m.rawtext.map(plainOf).join("");
                if (typeof m.text === "string" && Object.keys(m).length === 1) return m.text;
            }
            return undefined;
        };
        const kdMsg = (m, fn, withParams) => {
            const s = plainOf(m);
            if (s !== undefined) return [s, null];
            let t = m;
            if (Array.isArray(t) && t.length === 1) t = t[0];
            if (t && Array.isArray(t.rawtext) && t.rawtext.length === 1 && Object.keys(t).length === 1) t = t.rawtext[0];
            if (t && typeof t.translate === "string") {
                let w = t.with ?? [];
                if (!Array.isArray(w)) w = Array.isArray(w?.rawtext) ? w.rawtext : [w];
                const params = w.map((x) => { const p = plainOf(x); if (p === undefined) throw new TypeError(`karo.display.${fn}: with は文字（か {text}）だけ`); return p; });
                if (!withParams && params.length) throw new TypeError(`karo.display.${fn}: この表示（Tip・System）は翻訳の引数を送れない（Text の欄が無い）`);
                if (params.length > 4) throw new TypeError(`karo.display.${fn}: 翻訳の引数は 4 つまで`);
                return [t.translate, params];
            }
            throw new TypeError(`karo.display.${fn}: message は文字か RawMessage（text・translate+with）`);
        };
        // duration（tick）: 書かない・0 はふつう（1 回送るだけ・ずっと）
        const durOf = (o, fn) => {
            const d = o?.duration;
            if (d === undefined || d === null) return undefined;
            const n = +d;
            if (!Number.isFinite(n) || n < 0) throw new TypeError(`karo.display.${fn}: duration は 0 以上の tick 数`);
            return Math.trunc(n);
        };
        const kdText = (ty, fn, withParams) => (player, message, options) => {
            const pid = kdPid(player, fn);
            const [msg, params] = kdMsg(message, fn, withParams);
            if (msg.length === 0) throw new TypeError(`karo.display.${fn}: 空の文字は送れない`);
            if (msg.length > 65536) throw new TypeError(`karo.display.${fn}: 文字が長すぎる（65536 まで）`);
            return N.kd_text(pid, ty, msg, params, durOf(options, fn) ?? null);
        };
        // ---- ボスバー（BossEvent）----
        const BAR_COLORS = Object.freeze({ Pink: 0, Blue: 1, Red: 2, Green: 3, Yellow: 4, Purple: 5, RebeccaPurple: 6, White: 7 });
        const BAR_STYLES = Object.freeze({ Progress: 0, Notched6: 1, Notched10: 2, Notched12: 3, Notched20: 4 });
        const barOpts = (o, fn) => {
            const j = {};
            if (o?.title !== undefined) { const s = plainOf(o.title); if (s === undefined) throw new TypeError(`karo.display.${fn}: title は文字（翻訳キーは生のまま送る）`); j.title = s; }
            if (o?.percent !== undefined) { const v = +o.percent; if (!Number.isFinite(v)) throw new TypeError(`karo.display.${fn}: percent は 0〜1 の数`); j.percent = Math.min(1, Math.max(0, v)); }
            if (o?.color !== undefined) { const c = typeof o.color === "number" ? o.color : BAR_COLORS[o.color]; if (!(c >= 0 && c <= 7)) throw new TypeError(`karo.display.${fn}: color は ${Object.keys(BAR_COLORS).join("・")}`); j.color = c; }
            const d = durOf(o, fn);
            if (d !== undefined) j.duration = d;
            if (o?.style !== undefined) { const c = typeof o.style === "number" ? o.style : BAR_STYLES[o.style]; if (!(c >= 0 && c <= 4)) throw new TypeError(`karo.display.${fn}: style は ${Object.keys(BAR_STYLES).join("・")}`); j.overlay = c; }
            return j;
        };
        const barKey = (id, fn) => { if (typeof id !== "string" || !id) throw new TypeError(`karo.display.${fn}: id は空でない文字`); return id; };
        const bossBar = Object.freeze({
            // 出す（無ければ作る）・変える。options: { title, percent(0〜1), color, style }。書かない欄はそのまま（新しいバーは 空・1・Purple・Progress）
            set(player, id, options) { return N.kd_bar_set(kdPid(player, "bossBar.set"), barKey(id, "bossBar.set"), JSON.stringify(barOpts(options, "bossBar.set"))); },
            setTitle(player, id, title) { return this.set(player, id, { title }); },
            setPercent(player, id, percent) { return this.set(player, id, { percent }); },
            setColor(player, id, color) { return this.set(player, id, { color }); },
            remove(player, id) { return N.kd_bar_del(kdPid(player, "bossBar.remove"), barKey(id, "bossBar.remove")); },
            clear(player) { return N.kd_bar_del(kdPid(player, "bossBar.clear"), null); },
            // その人に出しているバー [{ id, title, percent, color, style }]
            getAll(player) {
                const r = N.kd_bar_get(kdPid(player, "bossBar.getAll"));
                if (!r) return [];
                const cn = Object.keys(BAR_COLORS), sn = Object.keys(BAR_STYLES);
                return JSON.parse(r).map((b) => ({ id: b.id, title: b.title, percent: b.percent, color: cn[b.color], style: sn[b.overlay] }));
            },
            colors: BAR_COLORS,
            styles: BAR_STYLES,
        });
        // ---- スコアの表示枠をその人だけ上書き（SetDisplayObjective・SetScore）----
        const SLOTS = ["Sidebar", "List", "BelowName"];
        const slotOf = (s, fn) => { const x = String(s ?? ""); if (!SLOTS.some((n) => n.toLowerCase() === x.toLowerCase())) throw new TypeError(`karo.display.${fn}: slot は ${SLOTS.join("・")}`); return x.toLowerCase(); };
        const whoOf = (w, fn) => {
            if (typeof w === "string") return { n: w };
            if (w instanceof Player) return { p: w.id };
            throw new TypeError(`karo.display.${fn}: 行の名前は文字か Player`);
        };
        const scoreList = (scores, fn) => {
            if (scores === undefined || scores === null) return [];
            const list = scores instanceof Map ? [...scores] : Array.isArray(scores) ? scores : Object.entries(scores);
            return list.map((e) => {
                const [who, v] = Array.isArray(e) ? e : [e?.participant, e?.score];
                const n = +v;
                if (!Number.isFinite(n)) throw new TypeError(`karo.display.${fn}: 点は数`);
                return [whoOf(who, fn), Math.trunc(n)];
            });
        };
        const scoreboard = Object.freeze({
            // その人のその枠を上書きする（行を全部置き換える）。options: { displayName, sortOrder(ObjectiveSortOrder・既定 Descending), scores }
            // scores: [[名前か Player, 点], ...]・{ 名前: 点 }・Map・[{ participant, score }]
            setSlot(player, slot, options) {
                const fn = "scoreboard.setSlot";
                const so = options?.sortOrder;
                const sort = so === undefined ? 1 : so === 0 || so === "Ascending" ? 0 : 1;
                return N.kd_sb_set(kdPid(player, fn), slotOf(slot, fn), JSON.stringify({ display: plainOf(options?.displayName ?? "") ?? "", sort, scores: scoreList(options?.scores, fn), duration: durOf(options, fn) }));
            },
            // 行を足す・変える（上書きしていない枠なら false）
            setScore(player, slot, participant, score) {
                const fn = "scoreboard.setScore";
                return N.kd_sb_scores(kdPid(player, fn), slotOf(slot, fn), JSON.stringify(scoreList([[participant, score]], fn)));
            },
            setScores(player, slot, scores) {
                const fn = "scoreboard.setScores";
                return N.kd_sb_scores(kdPid(player, fn), slotOf(slot, fn), JSON.stringify(scoreList(scores, fn)));
            },
            removeScore(player, slot, participant) {
                const fn = "scoreboard.removeScore";
                return N.kd_sb_scores(kdPid(player, fn), slotOf(slot, fn), JSON.stringify([[whoOf(participant, fn), null]]));
            },
            // 上書きを外して全員共通の表示へ戻す（slot を書かなければ全部の枠）
            clearSlot(player, slot) { const fn = "scoreboard.clearSlot"; return N.kd_sb_clear(kdPid(player, fn), slot === undefined ? null : slotOf(slot, fn)); },
            // 上書きの中身 { displayName, sortOrder, scores: [{ participant(名前か Player.id の Player), score }] }。上書きしていなければ undefined
            getSlot(player, slot) {
                const fn = "scoreboard.getSlot";
                const r = N.kd_sb_get(kdPid(player, fn), slotOf(slot, fn));
                if (!r) return undefined;
                const j = JSON.parse(r);
                return { displayName: j.display, sortOrder: j.sort, scores: j.scores.map(([w, s]) => ({ participant: w.n ?? entityOf(w.p, "player"), score: s })) };
            },
        });
        // ---- タイトル（SetTitle）の ScriptAPI に無いもの ----
        const title = Object.freeze({
            // 0 clear: 今のタイトルを消す（時間はそのまま）・1 reset: 時間も既定へ・5 times: 時間だけ決める（tick）
            clear(player) { N.title(kdPid(player, "title.clear"), 0, "", 0, 0, 0, false); },
            reset(player) { N.title(kdPid(player, "title.reset"), 1, "", 0, 0, 0, false); },
            setTimes(player, o) {
                const pid = kdPid(player, "title.setTimes");
                const t = (v, d) => (v === undefined ? d : Math.trunc(+v));
                N.title(pid, 5, "", t(o?.fadeInDuration, 10), t(o?.stayDuration, 70), t(o?.fadeOutDuration, 20), false);
            },
        });
        // ---- 返事のイベント（karo.afterEvents に足す）----
        const sig = (n) => { const s = new Signal("KaroAfterEvents", n); s._warned = true; return s; };
        const EV = { npcDialogueResponse: sig("npcDialogueResponse"), serverSettingsResponse: sig("serverSettingsResponse") };
        // ---- NPC の会話の画面（NPCDialogue・NPCRequest）----
        const npcOpen = new Map(); // 返事のフォームの番号 → { player, id }
        const npcDialogue = Object.freeze({
            // 開く。options: { id(返事で見分ける文字), npcName, text, buttons: [文字], entity?(会話の相手。書かなければその人にだけ見える仮の NPC), sceneName? }
            // 開いていた画面は閉じる（そちらの返事は canceled）。開けたら true
            open(player, options) {
                const fn = "npcDialogue.open";
                const pid = kdPid(player, fn);
                const id = String(options?.id ?? "");
                const buttons = [...(options?.buttons ?? [])].map((b) => { const s = plainOf(b); if (s === undefined) throw new TypeError(`karo.display.${fn}: buttons は文字`); return s; });
                let entity;
                if (options?.entity !== undefined) {
                    if (!(options.entity instanceof Entity) || options.entity instanceof Player) throw new TypeError(`karo.display.${fn}: entity はプレイヤーでない Entity`);
                    entity = options.entity.id;
                }
                const f = N.kd_npc_open(pid, JSON.stringify({ entity, name: plainOf(options?.npcName ?? "") ?? "", text: plainOf(options?.text ?? "") ?? "", scene: String(options?.sceneName ?? ""), buttons, duration: durOf(options, fn) }));
                if (!f) return false;
                npcOpen.set(f, { player: pid, id });
                return true;
            },
            // 閉じる（返事は canceled）。開いていなければ false
            close(player) { return N.kd_npc_close(kdPid(player, "npcDialogue.close")); },
        });
        // ---- 設定画面のサーバーのタブ（ServerSettingsRequest/Response）----
        const ssExtra = new Map(); // 設定の id → 欄の型の並び（返事の formValues を作る）
        const ssJson = (form, o, fn) => {
            if (!(form instanceof ModalFormData)) throw new TypeError(`karo.display.${fn}: form は ModalFormData`);
            const j = { content: form._c };
            const icon = o?.icon;
            j.icon = icon === undefined ? null : { data: String(icon), type: /^https?:/.test(String(icon)) ? "url" : "path" };
            if (form._submit !== undefined) j.submit = form._submit;
            j.title = form._t; j.type = "custom_form";
            return j;
        };
        const serverSettings = Object.freeze({
            // その人が設定画面を開いたときに出すフォーム（ModalFormData）。options: { icon?(path か URL) }。返事は karo.afterEvents.serverSettingsResponse
            set(player, id, form, options) {
                const fn = "serverSettings.set";
                const pid = kdPid(player, fn);
                const j = ssJson(form, options, fn);
                ssExtra.set(String(id), form._c.map((c) => c.type));
                return N.kd_ss_set(pid, String(id), JSON.stringify(j));
            },
            // 全員の既定（その人の分が無い人に出す）
            setDefault(id, form, options) {
                const j = ssJson(form, options, "serverSettings.setDefault");
                ssExtra.set(String(id), form._c.map((c) => c.type));
                return N.kd_ss_set("", String(id), JSON.stringify(j));
            },
            clear(player) { return N.kd_ss_clear(kdPid(player, "serverSettings.clear")); },
            clearDefault() { return N.kd_ss_clear(""); },
        });
        // 返事（フォームと同じ道: Rust の st.forms → __karo_form_done）。自分の番号でなければ 80-ui.js へ
        const formDone0 = g.__karo_form_done;
        g.__karo_form_done = function (id, data, cancel) {
            const n = npcOpen.get(id);
            if (n) {
                npcOpen.delete(id);
                if (cancel === -2) return; // 抜けた
                const sel = data === null || data === undefined ? undefined : Number(data);
                EV.npcDialogueResponse._fire({ player: entityOf(n.player, "player"), id: n.id, canceled: sel === undefined, selection: sel });
                return;
            }
            const ss = N.kd_ss_take(id);
            if (ss) {
                if (cancel === -2) return;
                const [pid, sid] = ss;
                let v;
                try { v = data === null || data === undefined ? null : JSON.parse(data); } catch { v = null; }
                const kinds = ssExtra.get(sid) ?? [];
                const vals = Array.isArray(v) ? v : null;
                EV.serverSettingsResponse._fire({
                    player: entityOf(pid, "player"), id: sid, canceled: !vals,
                    formValues: vals ? kinds.map((t, i) => (t === "label" || t === "header" || t === "divider" ? undefined : vals[i] ?? undefined)) : undefined,
                });
                return;
            }
            return formDone0(id, data, cancel);
        };
        g.__karo_display_ev = EV;
        g.__karo_display = Object.freeze({
            popup: kdText(3, "popup", true),
            jukeboxPopup: kdText(4, "jukeboxPopup", true),
            tip: kdText(5, "tip", false),
            system: kdText(6, "system", false),
            // 右上のトースト（題・本文）
            toast(player, title, message) {
                const pid = kdPid(player, "toast");
                const t = plainOf(title ?? ""), m = plainOf(message ?? "");
                if (t === undefined || m === undefined) throw new TypeError("karo.display.toast: title・message は文字");
                return N.kd_toast(pid, t, m);
            },
            bossBar,
            scoreboard,
            title,
            npcDialogue,
            serverSettings,
        });
    }
