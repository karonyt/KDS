// karo.mobs（モブの狙う相手を決める）の型。karo-server だけ（BDS には無い）。
// 使い方: karo-events.d.ts と同じフォルダに置く（Karo に mobs を足す）。BDS・古い版では undefined なので `globalThis.karo?.mobs` で見分ける。
import type { Entity, Player } from "@minecraft/server";

export interface KaroMobs {
    /** モブの狙う人を決める（undefined なら外す）。できたら true。人・矢など、モブでないもの、別のディメンションの人には false。
     *  決めたあとは普段の狙いと同じ: 見失う（離れすぎ・別のディメンション・クリエイティブ）と外れ、reselect_targets の振る舞いは選び直す。
     *  外すと、モブが次に探すときに自分で選び直す。続けて狙わせたいときは、ときどき呼び直す */
    setTarget(entity: Entity, player: Player | undefined): boolean;
}

declare module "./karo-events" {
    interface Karo {
        readonly mobs?: KaroMobs;
    }
}
