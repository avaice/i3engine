//! スクリプトのアニメーション（Web Animations）。スタイルのカスケードが、CSS アニメーションの上に重ねる

use alloc::string::String;
use alloc::vec::Vec;

use crate::css::{AnimationDirection, FillMode};

/// 時刻は 1/1000 秒
#[derive(Clone, PartialEq, Debug)]
pub struct Effect {
    /// 重ねる順の番号。後に作ったものが上になる
    pub id: u32,
    /// 擬似要素（"::before" など）。要素そのものなら空
    pub pseudo: String,
    pub frames: Vec<EffectFrame>,
    pub duration: f64,
    pub delay: f64,
    pub end_delay: f64,
    /// 繰り返しの数。無限なら INFINITY
    pub count: f64,
    pub iteration_start: f64,
    pub direction: AnimationDirection,
    pub fill: FillMode,
    /// 繰り返し全体の加速のしかた（CSS の文字列）
    pub easing: String,
    /// 時刻 `since` での経過時間
    pub local: f64,
    pub since: f64,
    /// 進む速さ。0 なら止まっている
    pub rate: f64,
}

/// キーフレーム 1 つ
#[derive(Clone, PartialEq, Debug)]
pub struct EffectFrame {
    /// 0〜1
    pub offset: f64,
    /// 宣言の並び
    pub css: String,
    /// 次のキーフレームまでの加速のしかた（CSS の文字列）
    pub easing: String,
}
