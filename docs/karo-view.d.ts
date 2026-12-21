// karo.view（見る人ごとの見え方）の型。karo-server だけ（BDS には無い）。docs/karo-view.md と一緒に読む。
// 使い方: karo-events.d.ts と同じフォルダに置く（Karo に view を足す）。BDS では globalThis.karo が undefined。
import type { BlockPermutation, BlockType, Dimension, Entity, Player, Vector3, TimeOfDay, WeatherType } from "@minecraft/server";

export interface KaroViewTimeOptions {
    /** true（既定）: その時刻で止める（その人にだけ doDayLightCycle を false に見せる）。false: 全体と同じ速さで進める */
    frozen?: boolean;
}

/** 見る人（viewer）1 人にだけ、ほかの人と違う物を見せる。見た目だけで、サーバーの本当の値（当たり判定・時刻・天気・ゲームルールの働き）は変わらない。
 *  上書きはこの鯖の中だけ（保存しない）。viewer が抜ける・別の鯖へ移ると消える。viewer・entity がいなければ false / undefined */
export interface KaroView {
    // ---- 頭の上の名前 ----
    /** viewer にだけ entity（プレイヤー・モブ）の名前を nameTag に見せる。本体の nameTag が変わっても・近づき直しても上書きのまま */
    setNameTag(viewer: Player, entity: Entity, nameTag: string): boolean;
    /** 本当の名前へ戻す（entity を省くと全部）。戻したか */
    resetNameTag(viewer: Player, entity?: Entity): boolean;
    getNameTag(viewer: Player, entity: Entity): string | undefined;

    // ---- 隠す ----
    /** viewer にだけ entity（モブ・プレイヤー・落ちている物）を見えなくする。近づく・離れる・チャンクの出入りでも隠したまま。自分は隠せない（false） */
    hideEntity(viewer: Player, entity: Entity): boolean;
    /** 隠すのをやめる（entity を省くと全部）。プレイヤーは 5 tick・モブは 10 tick 以内に出る。飛び道具は次に範囲へ入ったときから */
    showEntity(viewer: Player, entity?: Entity): boolean;
    isEntityHidden(viewer: Player, entity: Entity): boolean;

    // ---- 偽ブロック ----
    /** viewer にだけ、その位置のブロックを permutation に見せる。チャンクの送り直し・本当のブロックの変化があっても上書きのまま。
     *  当たり判定・壊す・置く・レッドストーンはサーバーの本当のブロック（クライアントとずれる。空気に石を見せると、その人は石に乗ろうとして戻される） */
    setBlockPermutation(viewer: Player, dimension: Dimension | string, location: Vector3, permutation: BlockPermutation): boolean;
    setBlockType(viewer: Player, dimension: Dimension | string, location: Vector3, blockType: BlockType | string): boolean;
    getBlockPermutation(viewer: Player, dimension: Dimension | string, location: Vector3): BlockPermutation | undefined;
    /** 本当のブロックへ戻す。偽ブロックがあったか */
    resetBlock(viewer: Player, dimension: Dimension | string, location: Vector3): boolean;
    /** 全部戻す。戻した数 */
    resetBlocks(viewer: Player): number;
    getBlockCount(viewer: Player): number;

    // ---- 時刻 ----
    /** viewer にだけ一日の中の時刻（0〜23999。world.setTimeOfDay と同じ）を見せる */
    setTimeOfDay(viewer: Player, timeOfDay: number | TimeOfDay, options?: KaroViewTimeOptions): boolean;
    /** 見せている時刻（上書きが無ければ undefined） */
    getTimeOfDay(viewer: Player): number | undefined;
    isTimeFrozen(viewer: Player): boolean;
    /** 全体の時刻に戻す */
    resetTime(viewer: Player): boolean;

    // ---- 天気 ----
    /** viewer にだけ天気を見せる（"Clear" | "Rain" | "Thunder"）。見た目だけ（火は消えない・雷は落ちない） */
    setWeather(viewer: Player, weatherType: WeatherType | `${WeatherType}`): boolean;
    getWeather(viewer: Player): `${WeatherType}` | undefined;
    resetWeather(viewer: Player): boolean;

    // ---- ゲームルール ----
    /** viewer のクライアントにだけ違う値を送る（GameRule の名前。大文字小文字は問わない）。効くのはクライアントが使うものだけ
     *  （showCoordinates・showDaysPlayed・doDayLightCycle・doImmediateRespawn・locatorBar・showRecipeMessages など）。型が違うと例外 */
    setGameRule(viewer: Player, rule: string, value: boolean | number): boolean;
    getGameRule(viewer: Player, rule: string): boolean | number | undefined;
    /** 本当の値へ戻す（rule を省くと全部）。上書きがあったか */
    resetGameRule(viewer: Player, rule?: string): boolean;
    /** setGameRule(viewer, "showCoordinates", show) と同じ */
    setShowCoordinates(viewer: Player, show: boolean): boolean;

    /** viewer の上書きを全部外す（外した数） */
    reset(viewer: Player): number;
}

declare module "./karo-events" {
    interface Karo {
        readonly view: KaroView;
    }
}
