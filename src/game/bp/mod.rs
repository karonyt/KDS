//! 行動パック（JSON で書くアドオン）をサーバーで動かすための共通の部品。
//! - molang.rs: Molang を木にして評価する
//! - filter.rs: filters を木にして評価する
//! 独自モブの動き（出来事・部品・振る舞い）は mobs/custom.rs・mobs/custom_ai.rs、読み込みは addon_entities.rs。

pub mod anim;
pub mod biome;
pub mod entity;
pub mod feature;
pub mod filter;
pub mod block;
pub mod camera;
pub mod item;
pub mod molang;
