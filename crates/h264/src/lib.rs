//! Kingy のブラウザ用の H.264 デコーダ。Constrained Baseline・Main・High（8 ビット 4:2:0・フレームのみ）
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bits;
mod cabac;
mod cavlc;
mod dec;
mod deblock;
mod idct;
mod inter;
mod intra;
mod mb;
mod nal;
mod pic;
mod ps;
mod slice;
mod tables;

pub use dec::{Decoder, Frame};

/// 復号のエラー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// ビットストリームが壊れている
    Invalid,
    /// 対応していない機能（インターレース、FMO、4:4:4 など）
    Unsupported,
    /// SPS・PPS がない
    NoParams,
    /// 画面が大きすぎる
    TooLarge,
    /// データが足りない
    Truncated,
    /// 参照ピクチャがない
    NoReference,
}
