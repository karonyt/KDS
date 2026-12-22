// karo-server だけのイベント（BDS には無い）の型。docs/karo-events.md と一緒に読む。
// 使い方: アドオンの TypeScript に、このファイルをそのまま置く（`/// <reference path="karo-events.d.ts" />` など）。
// BDS では globalThis.karo が undefined。必ず `globalThis.karo?.…` か `if (globalThis.karo)` で見分ける。
import type { Block, Dimension, Entity, ItemStack, Player, Vector2, Vector3, InputMode } from "@minecraft/server";

export interface KaroSignal<T, O = undefined> {
    subscribe(callback: (arg: T) => void, options?: O): (arg: T) => void;
    unsubscribe(callback: (arg: T) => void): void;
}

/** before のイベントは cancel を true にすると、その動きをしない */
export interface KaroCancelable {
    cancel: boolean;
}

// ---- 体の状態 ----
export interface PlayerSneakEvent { readonly player: Player; readonly isSneaking: boolean }
export interface PlayerSprintEvent { readonly player: Player; readonly isSprinting: boolean }
export interface PlayerSwimEvent { readonly player: Player; readonly isSwimming: boolean }
export interface PlayerGlideEvent { readonly player: Player; readonly isGliding: boolean }
export interface PlayerGlideBeforeEvent extends KaroCancelable { readonly player: Player }
export interface PlayerFlyEvent { readonly player: Player; readonly isFlying: boolean }
export interface PlayerShieldEvent { readonly player: Player; readonly isBlocking: boolean }
export interface PlayerJumpEvent { readonly player: Player }
export interface PlayerFallStartEvent { readonly player: Player }
export interface PlayerLandEvent {
    readonly player: Player;
    /** 落ちた高さ（ブロック。落下ダメージは fallDistance − 3 から） */
    readonly fallDistance: number;
    /** 着いたブロック（足の下） */
    readonly block: Block;
    readonly dimension: Dimension;
    readonly wasGliding: boolean;
}
export interface PlayerLandOptions { minFallDistance?: number }
export interface PlayerHeldItemChangeEvent {
    readonly player: Player;
    readonly slot: number;
    readonly previousSlot: number;
    readonly beforeItemStack?: ItemStack;
    readonly itemStack?: ItemStack;
}
export type KaroEquipmentSlot = "Head" | "Chest" | "Legs" | "Feet" | "Offhand";
export interface PlayerEquipmentChangeEvent {
    readonly player: Player;
    readonly slot: KaroEquipmentSlot;
    readonly beforeItemStack?: ItemStack;
    readonly itemStack?: ItemStack;
}
export interface PlayerEquipmentChangeOptions { slots?: KaroEquipmentSlot[] }
export interface EntityMountEvent { readonly rider: Player; readonly mount: Entity }
export interface EntityMountBeforeEvent extends KaroCancelable { readonly rider: Player; readonly mount: Entity }
export interface PlayerXpChangeEvent { readonly player: Player; readonly previousXp: number; readonly xp: number; readonly previousLevel: number; readonly level: number }
export interface PlayerFoodChangeEvent { readonly player: Player; readonly previousFood: number; readonly food: number; readonly saturation: number }
export interface PlayerChunkChangeEvent {
    readonly player: Player;
    readonly dimension: Dimension;
    readonly previousDimension: Dimension;
    /** チャンクの座標（ブロック座標 >> 4） */
    readonly from: { x: number; z: number };
    readonly to: { x: number; z: number };
}
export interface PlayerBlockEnterEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension; readonly previousTypeId: string }
export interface PlayerPingChangeEvent { readonly player: Player; readonly previousPing?: number; readonly ping: number }

// ---- 範囲・近く ----
export interface RegionEvent { readonly player: Player; readonly regionId: string; readonly dimension: Dimension }
export interface RegionEnterBeforeEvent extends RegionEvent, KaroCancelable {}
export interface RegionOptions { regionIds?: string[] }
export interface EntityNearEvent { readonly player: Player; readonly entity: Entity; readonly watchId: string; readonly distance: number }
export interface EntityFarEvent { readonly player: Player; readonly entity?: Entity; readonly watchId: string }
export interface NearbyOptions { watchIds?: string[] }

// ---- 入力 ----
/** InputData の印の名前（karo.inputButtons と同じ。gophertunnel の InputFlag から "InputFlag" を除いた名前） */
export type KaroInputButton = string;
export interface PlayerInputEvent {
    readonly player: Player;
    /** 押した印（Start… など「その時だけ」の印もここに入る） */
    readonly pressed: KaroInputButton[];
    /** 離した印（押し続ける印だけ） */
    readonly released: KaroInputButton[];
    /** 今押している印（押し続ける印だけ） */
    readonly held: KaroInputButton[];
    readonly moveVector: Vector2;
    readonly inputMode: InputMode;
}
export interface PlayerInputOptions { buttons?: KaroInputButton[] }
export interface PlayerMoveVectorEvent { readonly player: Player; readonly previousMoveVector: Vector2; readonly moveVector: Vector2 }
export interface PlayerBlockDigEvent {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly blockFace: "Down" | "Up" | "North" | "South" | "West" | "East";
    readonly action: "Start" | "Abort" | "Stop" | "Continue";
}

// ---- サーバー ----
export interface TickEndEvent { readonly currentTick: number; readonly durationMs: number; readonly tps: number }

// ---- ほかの担当 ----
export interface FarmlandTrampleBeforeEvent extends KaroCancelable { readonly entity: Entity; readonly block: Block; readonly dimension: Dimension; readonly fallDistance: number }
/** 額縁から物を取る（叩いて落とす・壊して落とす・クリエイティブで消す）。frameType は "minecraft:frame" か "minecraft:glow_frame" */
export interface ItemFrameItemRemoveEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension; readonly itemStack: ItemStack; readonly frameType: string }
/** cancel で物を額縁に残す（落とさない・消さない。額縁も壊れない） */
export interface ItemFrameItemRemoveBeforeEvent extends ItemFrameItemRemoveEvent, KaroCancelable {}
// 釣り（戦い）。hook は浮き（minecraft:fishing_hook）、location は浮きの位置
// isInWater: 浮きが水に浮いているか（fishCast は false・fishBite は true・物が釣れる fishCatch はいつも true）
export interface FishEvent { readonly player: Player; readonly hook: Entity; readonly dimension: Dimension; readonly location: Vector3; readonly isInWater: boolean }
export interface FishCatchEvent extends FishEvent {
    /** 獲れる物（写し）。生き物を引いたときは undefined */
    readonly itemStack?: ItemStack;
    /** 引き寄せる生き物 */
    readonly hookedEntity?: Entity;
    readonly lootTable?: "fish" | "junk" | "treasure";
    readonly experience: number;
}
/** cancel で物も経験値も渡さない。itemStack・experience を書き換えるとその物・量を渡す（undefined で物なし） */
export interface FishCatchBeforeEvent extends FishEvent, KaroCancelable { itemStack?: ItemStack; readonly hookedEntity?: Entity; readonly lootTable?: "fish" | "junk" | "treasure"; experience: number }

// ==== A: ブロックの変化（kev-blocks） ここから ====
export type BlockChangeCause = "Piston" | "Explosion" | "Fluid" | "Fire" | "LeafDecay" | "Mob" | "Melt" | "Grow" | "Dispenser";
export interface BlockChangeEntry {
    /** 変わる位置（before は今のブロック・after は変わったあと） */
    readonly block: Block;
    readonly previousPermutation: import("@minecraft/server").BlockPermutation;
    readonly newPermutation: import("@minecraft/server").BlockPermutation;
    /** その位置の karo.regions の id */
    readonly regionIds: string[];
}
export interface BlockChangeAfterEvent extends BlockChangeEntry {
    readonly dimension: Dimension;
    readonly cause: BlockChangeCause;
    /** モブ（Entity）・ディスペンサーやピストン（Block）・骨粉のプレイヤー。無いこともある */
    readonly source?: Entity | Block;
    /** 水を含むブロックの水の層の変化 */
    readonly isLiquidLayer: boolean;
}
export interface BlockChangeBeforeEvent extends BlockChangeAfterEvent, KaroCancelable {
    /** 爆発・ピストンだけ: 1 回で変わる物全部。爆発は外した物だけを残す（ピストンは 1 つでも外すと止める） */
    blocks?: BlockChangeEntry[];
}
export interface BlockChangeEventOptions {
    causes?: BlockChangeCause[];
    regionIds?: string[];
}
// ==== A ここまで ====

// ==== B: 容器・ホッパー（kev-cont） ここから ====
// karo.afterEvents / karo.beforeEvents の containerOpen・containerItemMove・hopperItemMove（docs/karo-events.md の「容器・ホッパー」）
export interface ContainerOpenEvent {
    readonly player: Player;
    /** ブロックを開いたとき */
    readonly block?: Block;
    /** モブ（馬・トロッコ・ボート）の持ち物を開いたとき */
    readonly entity?: Entity;
    readonly dimension: Dimension;
    /** ブロックかモブの typeId（"minecraft:chest"・"minecraft:crafting_table"・"minecraft:chest_minecart" など） */
    readonly containerType: string;
}
export interface ContainerOpenBeforeEvent extends ContainerOpenEvent, KaroCancelable {}
export interface ContainerOpenOptions { containerTypes?: string[] }
export type KaroContainerSlotType = "container" | "ui" | "inventory" | "armor" | "offhand" | "cursor" | "bundle" | "drop" | "destroy" | "none";
export interface KaroContainerSlot { readonly type: KaroContainerSlotType; readonly slot?: number }
export interface ContainerItemMoveEvent {
    readonly player: Player;
    /** 動いた物（amount は動いた数） */
    readonly itemStack: ItemStack;
    readonly amount: number;
    readonly from: KaroContainerSlot;
    readonly to: KaroContainerSlot;
    /** 開いている入れ物の typeId（開いていなければ undefined） */
    readonly containerType?: string;
    readonly block?: Block;
    readonly entity?: Entity;
    readonly dimension: Dimension;
}
export interface ContainerItemMoveBeforeEvent extends ContainerItemMoveEvent, KaroCancelable {}
export interface ContainerItemMoveOptions {
    containerTypes?: string[];
    /** 持ち物の中だけの動き（container・ui に触れない）も出す。既定 false */
    includePlayerInventory?: boolean;
}
export interface KaroHopperEnd {
    readonly type: "block" | "entity" | "item" | "world" | "none";
    readonly block?: Block;
    /** トロッコ・落ちている物 */
    readonly entity?: Entity;
    readonly slot?: number;
}
export interface HopperItemMoveEvent {
    /** ホッパー・ドロッパー・ディスペンサー */
    readonly block: Block;
    readonly dimension: Dimension;
    readonly itemStack: ItemStack;
    readonly from: KaroHopperEnd;
    readonly to: KaroHopperEnd;
    /** そのブロックが入っている karo.regions の id */
    readonly regionIds: string[];
}
export interface HopperItemMoveBeforeEvent extends HopperItemMoveEvent, KaroCancelable {}
/** regionIds を付けると Rust がその範囲の中のホッパーだけ見る（付けない購読が 1 つでもあると全部のホッパー） */
export interface HopperItemMoveOptions {
    regionIds?: string[];
    /** 行き先（to）がこの種類のブロックの動きだけ（`*` は何文字でも。例 `mc:furniture_*_refrigerator`）。to がブロックでない動き（前へ落とす・トロッコ）は来ない */
    toBlockTypes?: string[];
}
// ==== B ここまで ====

// ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ====
export interface EntityDamageBeforeEvent extends KaroCancelable {
    readonly entity: Entity;
    /** 防具・耐性で減らした後の量（書き換え可。0 以下は取消と同じ） */
    damage: number;
    /** 減らす前の量（正式の entityHurt を通った量） */
    readonly rawDamage: number;
    readonly cause: string;
    readonly damagingEntity?: Entity;
    readonly damagingProjectile?: Entity;
    /** 殴った手の物（プレイヤーの近接だけ。素手は undefined） */
    readonly weapon?: ItemStack;
    readonly isCritical: boolean;
}
export interface EntityDamageOptions { entityTypes?: string[]; causes?: string[] }
export interface ProjectileHitBeforeEvent extends KaroCancelable {
    readonly projectile: Entity;
    readonly source?: Entity;
    readonly dimension: Dimension;
    readonly location: Vector3;
    readonly hitVector: Vector3;
    readonly hitEntity?: Entity;
    readonly hitBlock?: Block;
    readonly blockFace?: "Down" | "Up" | "North" | "South" | "West" | "East";
}
export type KaroWarpCause = "EnderPearl" | "ChorusFruit";
export interface PlayerWarpEvent {
    readonly player: Player;
    readonly dimension: Dimension;
    readonly fromLocation: Vector3;
    readonly toLocation: Vector3;
    readonly cause: KaroWarpCause;
}
export interface PlayerWarpBeforeEvent extends KaroCancelable {
    readonly player: Player;
    readonly dimension: Dimension;
    readonly fromLocation: Vector3;
    /** 足の位置（書き換え可） */
    toLocation: Vector3;
    readonly cause: KaroWarpCause;
}
export interface PlayerWarpOptions { causes?: KaroWarpCause[] }
export interface PlayerPortalBeforeEvent extends KaroCancelable {
    readonly player: Player;
    readonly fromDimension: Dimension;
    readonly toDimension: Dimension;
    readonly portal: "Nether" | "End" | "EndGateway";
}
export type KaroSpawnCause = "Natural" | "Spawner" | "SpawnEgg" | "Born" | "Command";
export interface EntitySpawnBeforeEvent extends KaroCancelable {
    readonly typeId: string;
    readonly location: Vector3;
    readonly dimension: Dimension;
    readonly cause: KaroSpawnCause;
}
export interface EntitySpawnBeforeOptions { entityTypes?: string[]; causes?: KaroSpawnCause[] }
/** x・z はチャンク座標（ブロック座標 >> 4） */
export interface ChunkEvent { readonly dimension: Dimension; readonly x: number; readonly z: number }
// ==== C ここまで ====

// ==== D: 文字・コマンド（kev-text） ここから ====
/** 看板の文字（karo.beforeEvents.signChange・afterEvents.signChange） */
export interface SignChangeEvent {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly side: "Front" | "Back";
    /** 書いた文字（改行は \n） */
    readonly text: string;
    readonly previousText: string;
}
export interface SignChangeBeforeEvent extends KaroCancelable {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly side: "Front" | "Back";
    /** 書き換えると、その文字で書く（256 バイトまで） */
    text: string;
    readonly previousText: string;
}
/** 本と羽ペン（karo.beforeEvents.bookEdit・afterEvents.bookEdit） */
export interface BookEditEvent {
    readonly player: Player;
    /** 持ち物の場所 */
    readonly slot: number;
    /** 書いたあとの全ページ */
    readonly pages: string[];
    readonly previousPages: string[];
    /** 署名して記入済みの本にした */
    readonly isSigning: boolean;
    readonly title?: string;
    readonly author?: string;
}
export interface BookEditBeforeEvent extends KaroCancelable {
    readonly player: Player;
    readonly slot: number;
    /** 書き換えると、そのページで書く（50 ページ・1 ページ 256 バイトまで） */
    pages: string[];
    readonly previousPages: string[];
    readonly isSigning: boolean;
    /** 署名の時だけ。書き換えると、その題で署名する（32 文字まで） */
    title?: string;
    readonly author?: string;
}
export type KaroCommandSourceType = "Player" | "CommandBlock" | "Function" | "Entity" | "Script" | "Server";
/** どのコマンドでも打つ前（karo.beforeEvents.commandRun） */
export interface CommandRunBeforeEvent extends KaroCancelable {
    readonly sourceType: KaroCommandSourceType;
    readonly source?: Entity;
    readonly sourceBlock?: Block;
    readonly dimension: Dimension;
    /** 先頭の / なし。書き換えると、その行を打つ */
    commandLine: string;
}
/** 打ったあと（karo.afterEvents.commandRun） */
export interface CommandRunEvent {
    readonly sourceType: KaroCommandSourceType;
    readonly source?: Entity;
    readonly sourceBlock?: Block;
    readonly dimension: Dimension;
    readonly commandLine: string;
    readonly successCount: number;
    /** 返事（翻訳キーと引数。RawMessage にそのまま渡せる） */
    readonly outputs: { translate: string; with: string[]; success: boolean }[];
}
// ==== D ここまで ====

// ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ====
// 取引: karo.beforeEvents.villagerTrade・karo.afterEvents.villagerTrade
export interface VillagerTradeAfterEvent { readonly player: Player; readonly entity: Entity; readonly inputs: ItemStack[]; readonly result: ItemStack }
/** result を書き換えるともらう物が変わる（undefined は cancel） */
export interface VillagerTradeBeforeEvent extends KaroCancelable { readonly player: Player; readonly entity: Entity; readonly inputs: ItemStack[]; result: ItemStack | undefined }
export interface KaroEnchantment { readonly type: { readonly id: string }; readonly level: number }
export interface ItemEnchantAfterEvent {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly itemStack?: ItemStack;
    readonly result: ItemStack;
    readonly enchantments: KaroEnchantment[];
    /** 使うレベル（ラピスの数） */
    readonly levelCost: number;
    readonly requiredLevel: number;
}
export interface ItemEnchantBeforeEvent extends KaroCancelable, Omit<ItemEnchantAfterEvent, "result"> { result: ItemStack | undefined }
export interface AnvilUseAfterEvent {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly left: ItemStack;
    readonly right?: ItemStack;
    readonly result: ItemStack;
    /** 名前付けの新しい名前 */
    readonly name?: string;
    readonly levelCost: number;
}
/** name を変えると結果の名前を付け直す（undefined・空で消す） */
export interface AnvilUseBeforeEvent extends KaroCancelable, Omit<AnvilUseAfterEvent, "result" | "name"> { result: ItemStack | undefined; name?: string }
export interface GrindstoneUseAfterEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension; readonly inputs: ItemStack[]; readonly result: ItemStack; readonly experience: number }
export interface GrindstoneUseBeforeEvent extends KaroCancelable, Omit<GrindstoneUseAfterEvent, "result" | "experience"> { result: ItemStack | undefined; experience: number }
/** experience は今は 0（karo はかまどの経験値をまだ渡していない） */
export interface FurnaceTakeAfterEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension; readonly itemStack: ItemStack; readonly experience: number }
export interface FurnaceTakeBeforeEvent extends KaroCancelable, FurnaceTakeAfterEvent {}
export interface BrewCompleteAfterEvent { readonly block: Block; readonly dimension: Dimension; readonly items: ItemStack[] }
/** after は正式の world.afterEvents.playerCraftRecipe */
export interface PlayerCraftBeforeEvent extends KaroCancelable { readonly player: Player; readonly block?: Block; readonly dimension?: Dimension; readonly recipeId?: string; result: ItemStack | undefined }
export interface PlayerSleepAfterEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension }
export interface PlayerSleepBeforeEvent extends KaroCancelable, PlayerSleepAfterEvent {}
export type PlayerWakeReason = "Morning" | "Left" | "Died" | "BedBroken";
export interface PlayerWakeAfterEvent { readonly player: Player; readonly block: Block; readonly dimension: Dimension; readonly reason: PlayerWakeReason }
/** cancel で持ち物に戻す */
export interface PlayerItemDropBeforeEvent extends KaroCancelable { readonly player: Player; readonly itemStack: ItemStack; readonly slot?: number }
// ==== E ここまで ====

// ==== F: 地図（jfx） ここから ====
export interface MapCopyAfterEvent { readonly player: Player; readonly mapId: number; readonly blockType: "crafting_table" | "cartography_table"; readonly count: number }
/** blockedBy があればもう止まっている（"server": karo-map-copy=false・"mark": 写せない印で持ち主ではない） */
export interface MapCopyBeforeEvent extends KaroCancelable, MapCopyAfterEvent { readonly blockedBy?: "server" | "mark" }
export interface KaroMaps {
    setCopyLocked(map: number | ItemStack, locked: boolean, options?: { owner?: Player | string }): boolean;
    isCopyLocked(map: number | ItemStack): boolean;
    getCopyOwner(map: number | ItemStack): string | undefined;
    getMapId(itemStack: ItemStack): number | undefined;
}
// ==== F ここまで ====

/** 壊したブロックのドロップ（karo.afterEvents.blockDrops）。そのブロック自身のドロップだけ（中身・支えを失った物は入らない） */
export interface BlockDropsEvent {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly brokenBlockPermutation: import("@minecraft/server").BlockPermutation;
    /** 壊した道具（素手は undefined） */
    readonly itemStack?: ItemStack;
    readonly drops: ItemStack[];
    readonly experience: number;
}
/** before: drops（空で物なし・64 個まで）と experience を書き換えられる。cancel で物も経験値も出さない */
export interface BlockDropsBeforeEvent extends KaroCancelable {
    readonly player: Player;
    readonly block: Block;
    readonly dimension: Dimension;
    readonly brokenBlockPermutation: import("@minecraft/server").BlockPermutation;
    readonly itemStack?: ItemStack;
    drops: ItemStack[];
    experience: number;
}
export interface KaroAfterEvents {
    readonly playerSneak: KaroSignal<PlayerSneakEvent>;
    readonly playerSprint: KaroSignal<PlayerSprintEvent>;
    readonly playerSwim: KaroSignal<PlayerSwimEvent>;
    readonly playerGlide: KaroSignal<PlayerGlideEvent>;
    readonly playerFly: KaroSignal<PlayerFlyEvent>;
    readonly playerShield: KaroSignal<PlayerShieldEvent>;
    readonly playerJump: KaroSignal<PlayerJumpEvent>;
    readonly playerFallStart: KaroSignal<PlayerFallStartEvent>;
    readonly playerLand: KaroSignal<PlayerLandEvent, PlayerLandOptions>;
    readonly playerHeldItemChange: KaroSignal<PlayerHeldItemChangeEvent>;
    readonly playerEquipmentChange: KaroSignal<PlayerEquipmentChangeEvent, PlayerEquipmentChangeOptions>;
    readonly entityMount: KaroSignal<EntityMountEvent>;
    readonly entityDismount: KaroSignal<EntityMountEvent>;
    readonly playerXpChange: KaroSignal<PlayerXpChangeEvent>;
    readonly playerFoodChange: KaroSignal<PlayerFoodChangeEvent>;
    readonly playerChunkChange: KaroSignal<PlayerChunkChangeEvent>;
    readonly playerBlockEnter: KaroSignal<PlayerBlockEnterEvent>;
    readonly playerPingChange: KaroSignal<PlayerPingChangeEvent>;
    readonly regionEnter: KaroSignal<RegionEvent, RegionOptions>;
    readonly regionLeave: KaroSignal<RegionEvent, RegionOptions>;
    readonly entityNear: KaroSignal<EntityNearEvent, NearbyOptions>;
    readonly entityFar: KaroSignal<EntityFarEvent, NearbyOptions>;
    readonly playerInput: KaroSignal<PlayerInputEvent, PlayerInputOptions>;
    readonly playerMoveVector: KaroSignal<PlayerMoveVectorEvent>;
    readonly playerBlockDig: KaroSignal<PlayerBlockDigEvent>;
    readonly tickEnd: KaroSignal<TickEndEvent>;
    readonly itemFrameItemRemove: KaroSignal<ItemFrameItemRemoveEvent>;
    readonly fishCast: KaroSignal<FishEvent>;
    readonly fishBite: KaroSignal<FishEvent>;
    readonly fishCatch: KaroSignal<FishCatchEvent>;
    readonly blockDrops: KaroSignal<BlockDropsEvent>;
}

export interface KaroBeforeEvents {
    readonly playerGlide: KaroSignal<PlayerGlideBeforeEvent>;
    readonly entityMount: KaroSignal<EntityMountBeforeEvent>;
    readonly regionEnter: KaroSignal<RegionEnterBeforeEvent, RegionOptions>;
    readonly farmlandTrample: KaroSignal<FarmlandTrampleBeforeEvent>;
    readonly itemFrameItemRemove: KaroSignal<ItemFrameItemRemoveBeforeEvent>;
    readonly fishCatch: KaroSignal<FishCatchBeforeEvent>;
    readonly blockDrops: KaroSignal<BlockDropsBeforeEvent>;
}

export type KaroRegion =
    | { dimension?: Dimension | string; min: Vector3; max: Vector3 }
    | { dimension?: Dimension | string; center: Vector3; radius: number; height?: number };

export interface KaroRegions {
    add(id: string, region: KaroRegion): string;
    remove(id: string): boolean;
    has(id: string): boolean;
    getIds(): string[];
    clear(): void;
    getRegionsAt(dimension: Dimension | string, location: Vector3): string[];
    getPlayerRegions(player: Player): string[];
}

export interface KaroNearby {
    add(id: string, watch: { types: string[]; radius: number; leaveRadius?: number }): string;
    remove(id: string): boolean;
    getIds(): string[];
}

/** karo.abilities の印。false が外す（書かない・true は外さない） */
export interface KaroAbilityFlags {
    build?: boolean;
    mine?: boolean;
    doors?: boolean;
    containers?: boolean;
    attackPlayers?: boolean;
    attackMobs?: boolean;
}

/** 能力の印（UpdateAbilities）を外す。ゲームモード・op の値から外すだけで、reset で元に戻る。入り直すと外れる（全部 true） */
export interface KaroAbilities {
    /** 外す印を入れ替える（前の set は残らない）。変えて送ったら true */
    set(player: Player, flags: KaroAbilityFlags): boolean;
    reset(player: Player): boolean;
    get(player: Player): Required<KaroAbilityFlags> | undefined;
}

/** 独自コマンドの補完（候補・一覧）を、登録のあとで・人ごとに変える。見た目だけで、打てる値・実行の可否は変わらない */
export interface KaroCommands {
    /** その人だけの候補（registerEnum で登録した列挙）。変えて送ったら true。入り直すと消える */
    setEnum(player: Player, enumName: string, values: Iterable<string>): boolean;
    /** 全員と同じ候補へ戻す */
    resetEnum(player: Player, enumName: string): boolean;
    /** 全員の候補（あとから入る人にも。setEnum した人はそのまま） */
    setEnumForAll(enumName: string, values: Iterable<string>): boolean;
    /** その人の一覧に出さない独自コマンド（名前空間つき）を入れ替える。[] で全部出す */
    setHidden(player: Player, commandNames: Iterable<string>): boolean;
}

export interface Karo {
    readonly isKaro: true;
    readonly version: number;
    readonly afterEvents: KaroAfterEvents;
    readonly beforeEvents: KaroBeforeEvents;
    readonly regions: KaroRegions;
    readonly nearby: KaroNearby;
    readonly abilities: KaroAbilities;
    readonly commands: KaroCommands;
    // ==== F: 地図（jfx） ここから ====
    readonly maps: KaroMaps;
    // ==== F ここまで ====
    readonly inputButtons: readonly string[];
}

declare global {
    // eslint-disable-next-line no-var
    var karo: Karo | undefined;
}
