// karo.blocks（ブロックをまとめて置く）の型。karo-server だけ（BDS には無い）。
// 使い方: karo-events.d.ts と同じフォルダに置く（Karo に blocks を足す）。BDS・古い版では undefined なので `globalThis.karo?.blocks` で見分ける。
import type { BlockPermutation, BlockType, Dimension, Vector3 } from "@minecraft/server";

export interface KaroBlockFill {
    /** 箱の 2 つの角（両方含む） */
    from: Vector3;
    to: Vector3;
    block: BlockPermutation | BlockType | string;
}

export interface KaroBlocks {
    /** 箱を順に重ねた結果（あとの箱が勝つ）を 1 回で書き、見ている人へも 1 回で送る。変わったブロックの数を返す。
     *  dimension.fillBlocks を何百回も続けるより、画面へ送る数がずっと少ない。1 回で合計 262,144 個まで。
     *  fillBlocks と同じく、鉄格子・塀などのつながりは計算し直さない。読み込まれていないチャンクかどうかは見ない（呼ぶ側で確かめる） */
    fillBatch(dimension: Dimension | string, fills: Iterable<KaroBlockFill>): number;
}

declare module "./karo-events" {
    interface Karo {
        readonly blocks?: KaroBlocks;
    }
}
