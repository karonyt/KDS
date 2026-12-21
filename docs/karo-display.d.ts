// karo-server だけの「その人にだけ見せる表示」globalThis.karo.display の型。docs/karo-display.md と一緒に読む。
// karo-events.d.ts と同じ所に置く（Karo・KaroAfterEvents に足す）。BDS では globalThis.karo が undefined。
import type { Entity, ObjectiveSortOrder, Player, RawMessage } from "@minecraft/server";
import type { ModalFormData } from "@minecraft/server-ui";
import type { KaroSignal } from "./karo-events";

/** 文字か、{ text }・{ translate, with: string[] }（rawtext に 1 つだけ包んでもよい） */
export type KaroDisplayMessage = string | RawMessage | (string | RawMessage)[];

/**
 * 表示する時間（tick。20 tick = 1 秒）。書かない・0 はふつう（1 回送るだけ。ずっと出る物はずっと）。
 * - Popup・JukeboxPopup・Tip: クライアントが決まった時間で自分で消す。duration の間、1 秒（20 tick）ごとに送り直して出し続ける。
 *   最後に送ってからはクライアントの時間だけ残る（クライアントが何秒で消すかは本物のクライアントで測っていない。
 *   1 秒より短く消すなら途切れて見える）。早く消すことはできない（空の文字は送れない）。
 * - ボスバー・スコアの上書き・NPC の画面: 時間が来たらサーバーが消す・外す（共通の表示へ戻す）・閉じる（返事は canceled）。
 * - System（チャット欄）・トースト: 変えられない（チャットは履歴に残る。トーストはクライアントが決めた時間で消える）。
 */
export interface KaroDisplayDuration {
    duration?: number;
}

export type KaroBossBarColor = "Pink" | "Blue" | "Red" | "Green" | "Yellow" | "Purple" | "RebeccaPurple" | "White";
export type KaroBossBarStyle = "Progress" | "Notched6" | "Notched10" | "Notched12" | "Notched20";

export interface KaroBossBarOptions extends KaroDisplayDuration {
    /** バーの上の文字（翻訳キーは生のまま送る。BDS のボスと同じ） */
    title?: string;
    /** 0〜1（新しいバーは 1） */
    percent?: number;
    /** 新しいバーは Purple（番号 0〜7 でもよい） */
    color?: KaroBossBarColor | number;
    /** 新しいバーは Progress（番号 0〜4 でもよい） */
    style?: KaroBossBarStyle | number;
}

export interface KaroBossBarInfo {
    readonly id: string;
    readonly title: string;
    readonly percent: number;
    readonly color: KaroBossBarColor;
    readonly style: KaroBossBarStyle;
}

export interface KaroDisplayBossBar {
    /** 出す（無ければ作る）・変える。書かない欄はそのまま。1 人に何本でも（id で見分ける） */
    set(player: Player, id: string, options?: KaroBossBarOptions): boolean;
    setTitle(player: Player, id: string, title: string): boolean;
    setPercent(player: Player, id: string, percent: number): boolean;
    setColor(player: Player, id: string, color: KaroBossBarColor | number): boolean;
    /** 消す。無ければ false */
    remove(player: Player, id: string): boolean;
    /** その人のバーを全部消す */
    clear(player: Player): boolean;
    getAll(player: Player): KaroBossBarInfo[];
    readonly colors: Readonly<Record<KaroBossBarColor, number>>;
    readonly styles: Readonly<Record<KaroBossBarStyle, number>>;
}

export type KaroDisplaySlot = "Sidebar" | "List" | "BelowName";
/** 行: [名前か Player, 点] の並び・{ 名前: 点 }・Map・{ participant, score } の並び */
export type KaroScoreLines =
    | [string | Player, number][]
    | Record<string, number>
    | Map<string | Player, number>
    | { participant: string | Player; score: number }[];

export interface KaroDisplayScoreboard {
    /** その人のその枠を上書きする（行を全部置き換える）。sortOrder の既定は Descending */
    setSlot(player: Player, slot: KaroDisplaySlot, options: { displayName?: string; sortOrder?: ObjectiveSortOrder; scores?: KaroScoreLines; duration?: number }): boolean;
    /** 行を足す・変える。上書きしていない枠は false */
    setScore(player: Player, slot: KaroDisplaySlot, participant: string | Player, score: number): boolean;
    setScores(player: Player, slot: KaroDisplaySlot, scores: KaroScoreLines): boolean;
    removeScore(player: Player, slot: KaroDisplaySlot, participant: string | Player): boolean;
    /** 上書きを外して全員共通の表示へ戻す（slot を書かなければ全部の枠） */
    clearSlot(player: Player, slot?: KaroDisplaySlot): boolean;
    getSlot(player: Player, slot: KaroDisplaySlot): { displayName: string; sortOrder: ObjectiveSortOrder; scores: { participant: string | Player; score: number }[] } | undefined;
}

export interface KaroDisplayTitle {
    /** SetTitle 0（clear）: 出ているタイトルを消す */
    clear(player: Player): void;
    /** SetTitle 1（reset）: 消して、時間も既定に戻す */
    reset(player: Player): void;
    /** SetTitle 5（times）: 時間だけ決める（tick。書かない欄は 10・70・20） */
    setTimes(player: Player, times: { fadeInDuration?: number; stayDuration?: number; fadeOutDuration?: number }): void;
}

export interface KaroNpcDialogueOptions extends KaroDisplayDuration {
    /** 返事（npcDialogueResponse）で見分ける文字 */
    id?: string;
    npcName?: string;
    text?: string;
    buttons?: string[];
    /** 会話の相手（プレイヤーでないエンティティ）。書かなければ、その人にだけ見える仮の NPC */
    entity?: Entity;
    sceneName?: string;
}

export interface KaroDisplayNpcDialogue {
    /** 開く（開いていた画面は閉じ、その返事は canceled）。開けたら true */
    open(player: Player, options: KaroNpcDialogueOptions): boolean;
    /** 閉じる（返事は canceled）。開いていなければ false */
    close(player: Player): boolean;
}

export interface KaroDisplayServerSettings {
    /** その人が設定画面を開いたとき、サーバーのタブに出すフォーム。icon はパスか URL */
    set(player: Player, id: string, form: ModalFormData, options?: { icon?: string }): boolean;
    /** その人の分が無い人に出すフォーム */
    setDefault(id: string, form: ModalFormData, options?: { icon?: string }): boolean;
    clear(player: Player): boolean;
    clearDefault(): boolean;
}

export interface KaroDisplay {
    /** Text 3（Popup。ホットバーの上） */
    popup(player: Player, message: KaroDisplayMessage, options?: KaroDisplayDuration): boolean;
    /** Text 4（JukeboxPopup。「再生中」の位置） */
    jukeboxPopup(player: Player, message: KaroDisplayMessage, options?: KaroDisplayDuration): boolean;
    /** Text 5（Tip）。翻訳の引数は送れない */
    tip(player: Player, message: KaroDisplayMessage, options?: KaroDisplayDuration): boolean;
    /** Text 6（System。チャット欄）。翻訳の引数は送れない。表示の時間は変えられない（チャットの履歴に残る。duration は無視） */
    system(player: Player, message: KaroDisplayMessage, options?: KaroDisplayDuration): boolean;
    /** ToastRequest（右上のトースト）。表示の時間は変えられない（クライアントが決める。秒数は確かめていない） */
    toast(player: Player, title: string, message: string): boolean;
    readonly bossBar: KaroDisplayBossBar;
    readonly scoreboard: KaroDisplayScoreboard;
    readonly title: KaroDisplayTitle;
    readonly npcDialogue: KaroDisplayNpcDialogue;
    readonly serverSettings: KaroDisplayServerSettings;
}

export interface NpcDialogueResponseEvent {
    readonly player: Player;
    readonly id: string;
    /** 閉じた（ボタンを押していない） */
    readonly canceled: boolean;
    /** 押したボタンの番号（0 から） */
    readonly selection?: number;
}

export interface ServerSettingsResponseEvent {
    readonly player: Player;
    readonly id: string;
    readonly canceled: boolean;
    /** ModalFormResponse.formValues と同じ（label・header・divider は undefined） */
    readonly formValues?: (boolean | number | string | undefined)[];
}

declare module "./karo-events" {
    interface Karo {
        readonly display: KaroDisplay;
    }
    interface KaroAfterEvents {
        readonly npcDialogueResponse: KaroSignal<NpcDialogueResponseEvent>;
        readonly serverSettingsResponse: KaroSignal<ServerSettingsResponseEvent>;
    }
}
