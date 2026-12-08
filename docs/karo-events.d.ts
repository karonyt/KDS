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
// 釣り（戦い）。hook は浮き（minecraft:fishing_hook）、location は浮きの位置
export interface FishEvent { readonly player: Player; readonly hook: Entity; readonly dimension: Dimension; readonly location: Vector3 }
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
    readonly fishCast: KaroSignal<FishEvent>;
    readonly fishBite: KaroSignal<FishEvent>;
    readonly fishCatch: KaroSignal<FishCatchEvent>;
    readonly [name: string]: KaroSignal<any, any>;
}

export interface KaroBeforeEvents {
    readonly playerGlide: KaroSignal<PlayerGlideBeforeEvent>;
    readonly entityMount: KaroSignal<EntityMountBeforeEvent>;
    readonly regionEnter: KaroSignal<RegionEnterBeforeEvent, RegionOptions>;
    readonly farmlandTrample: KaroSignal<FarmlandTrampleBeforeEvent>;
    readonly fishCatch: KaroSignal<FishCatchBeforeEvent>;
    readonly [name: string]: KaroSignal<any, any>;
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

export interface Karo {
    readonly isKaro: true;
    readonly version: number;
    readonly afterEvents: KaroAfterEvents;
    readonly beforeEvents: KaroBeforeEvents;
    readonly regions: KaroRegions;
    readonly nearby: KaroNearby;
    readonly inputButtons: readonly string[];
}

declare global {
    // eslint-disable-next-line no-var
    var karo: Karo | undefined;
}
