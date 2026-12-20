//! ISO BMFF（MP4）の読み取り。MSE 用の断片化 MP4 を逐次に、通常の MP4 を標本表で扱う
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod file;
mod frag;
mod mime;
mod moov;
mod reader;
mod table;

pub use file::{Mp4File, Source};
pub use frag::{Demuxer, Event, Sample};
pub use mime::{MimeType, is_type_supported, parse_mime};
pub use moov::{Codec, Edit, Moov, Track, TrackKind, Trex};
pub use table::{SampleInfo, SampleTable};

/// 解析の失敗。どの入力でもパニックせずこれを返す
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// 構造が壊れている
    Malformed(&'static str),
    /// 上限（箱・標本数）を超えた
    TooLarge,
    /// 入力が途中で終わっている
    Truncated,
    /// 未対応の形式
    Unsupported(&'static str),
    /// 以前のエラーで解析が止まっている
    Poisoned,
}

pub type Result<T> = core::result::Result<T, Error>;

/// moov の上限（バイト）
pub const MAX_MOOV: u64 = 32 << 20;
/// moof の上限（バイト）
pub const MAX_MOOF: u64 = 16 << 20;
/// 1 標本の上限（バイト）
pub const MAX_SAMPLE: u32 = 64 << 20;
/// 1 トラックの標本数の上限
pub const MAX_SAMPLES: u32 = 1 << 22;
/// 1 つの moof の標本数の上限
pub const MAX_MOOF_SAMPLES: usize = 1 << 17;
