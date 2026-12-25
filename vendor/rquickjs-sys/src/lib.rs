#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(clippy::unreadable_literal)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::upper_case_acronyms)]
#![allow(clippy::uninlined_format_args)]
#![no_std]

use ::core::ptr;

/// Common error message for converting between C `size_t` and Rust `usize`;
pub const SIZE_T_ERROR: &str =
    "conversion between C type 'size_t' and Rust type 'usize' overflowed.";

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

#[cfg(not(feature = "bindgen"))]
include!(concat!("bindings/", bindings_env!("TARGET"), ".rs"));

#[cfg(target_pointer_width = "64")]
include!("inlines/ptr_64.rs");

#[cfg(target_pointer_width = "32")]
include!("inlines/ptr_32_nan_boxing.rs");

include!("inlines/common.rs");

// KDS で足した物（KDS.md）: 前の掃除から後に作られた物だけを見る、小さい掃除

/// 掃除の数と長さ。小さい掃除（young）と、全部の物を見る掃除（full）
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JSGCStats {
    pub young_count: u64,
    pub young_ns: u64,
    pub young_max_ns: u64,
    pub full_count: u64,
    pub full_ns: u64,
    pub full_max_ns: u64,
    /// 最後の掃除で残した物の数
    pub last_kept: u64,
    /// 最後の掃除のあとのメモリ（バイト）
    pub last_size: u64,
}

extern "C" {
    /// size バイト使うたびに小さい掃除をする。0（始めの値）なら、元の QuickJS と同じ（いつも全部の物を見る）
    pub fn JS_SetGCYoungSize(rt: *mut JSRuntime, size: usize);
    /// 数を読んで 0 に戻す
    pub fn JS_TakeGCStats(rt: *mut JSRuntime, stats: *mut JSGCStats);
}
