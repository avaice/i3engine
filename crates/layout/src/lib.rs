//! レイアウト: 文書と計算済みスタイルから、表示リストを作る
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bidi;
mod block;
mod border_image;
mod clip;
mod counter;
mod display;
mod flex;
mod gradient;
mod hit;
mod image;
mod incr;
mod inline;
mod intrinsic;
mod place;
mod replaced;
mod resolved;
mod round;
mod ruby;
mod scroll;
mod svg_inline;
mod table;
mod text;
mod tree;
mod turn;

use tree::{Tree, TreeStyles};
mod xform;

pub use engine::css::{Blend, FaceStyle, FontDisplay, FontFaceRule, FontSrc};
pub use display::*;
pub use incr::{Layouter, Stats};
pub use place::{Placement, holds_fixed};
pub use resolved::{computed_style, font_dims, layout_styled};
pub use replaced::live_image;
pub use scroll::{Followers, Scroller, Shifts};
pub use svg_inline::{is_drawing, svg_markup};

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::{Color, Family, FontSynthesis, FontStyle, Len, LineHeight, Style, Styles, TextStyle, VerticalAlign, Visibility, TextWrapMode, WhiteSpaceCollapse};
use engine::css::{Axes, OverflowWrap, TextTransform, WordBreak};
use engine::{Document, NodeId, NodeKind, names};

use counter::Counters;
use image::BgBoxes;
use inline::Line;
use turn::Turn;

pub(crate) const NONE: u32 = u32::MAX;
/// link_rects の番号につける印。リンクではなく、行内の要素の箱
pub(crate) const INLINE: u32 = 1 << 31;
/// INLINE と一緒につける印。multicol の中の箱が、段ごとに分かれた場所
pub(crate) const FRAG: u32 = 1 << 30;
/// 値がないことを表す
pub(crate) const UNSET: i32 = i32::MIN;
/// 箱の入れ子の上限。これより深い所は並べない（スタックを使い切らないため）
pub(crate) const MAX_DEPTH: u32 = 48;
/// 長さの上限（1/64 画素）
pub(crate) const LIM: i32 = 1 << 24;
/// トップレイヤーの箱の z-index（この値から）
pub(crate) const TOP: i32 = i32::MAX - (1 << 16);
/// 位置の上限
pub(crate) const POS: i32 = 1 << 29;

/// 位置を上限に収める
#[inline]
pub(crate) fn cl(v: i32) -> i32 {
    v.clamp(-POS, POS)
}

// 内部の長さの単位は 1/64 画素（スタイルの長さに倍率を掛けたもの）
#[inline]
pub(crate) fn px_of(v: i32) -> i32 {
    v.saturating_add(32) >> 6
}

/// 再利用の対象は末尾の4件だけ。表が大きくても、それより前は調べない。
#[inline]
fn recent_index<T: PartialEq>(items: &[T], value: &T) -> Option<u32> {
    let start = items.len().saturating_sub(4);
    items[start..].iter().rposition(|x| x == value).map(|i| (start + i) as u32)
}

#[test]
fn recent_index_uses_last_match_within_four() {
    assert_eq!(recent_index(&[], &1), None);
    assert_eq!(recent_index(&[1, 2], &1), Some(0));
    let v = [1, 2, 3, 4, 3];
    assert_eq!(recent_index(&v, &1), None);
    assert_eq!(recent_index(&v, &2), Some(1));
    assert_eq!(recent_index(&v, &3), Some(4));
    assert_eq!(recent_index(&v, &5), None);
}

/// 角丸の形を表に入れて番号を返す（末尾4件から使い回す）
pub(crate) fn push_shape(shapes: &mut Vec<Shape>, s: Shape) -> u32 {
    if let Some(i) = recent_index(shapes, &s) {
        return i;
    }
    shapes.push(s);
    (shapes.len() - 1) as u32
}

/// グラデーションを表に入れて番号を返す（末尾4件から使い回す）
pub(crate) fn push_gradient(gradients: &mut Vec<Gradient>, g: &Gradient) -> u32 {
    if let Some(i) = recent_index(gradients, g) {
        return i;
    }
    gradients.push(g.clone());
    (gradients.len() - 1) as u32
}

/// 影を表に入れて番号を返す（末尾4件から使い回す）
pub(crate) fn push_shadow(shadows: &mut Vec<BoxShadow>, s: BoxShadow) -> u32 {
    if let Some(i) = recent_index(shadows, &s) {
        return i;
    }
    shadows.push(s);
    (shadows.len() - 1) as u32
}

/// 画素の境目に合わせる
#[inline]
pub(crate) fn snap(v: i32) -> i32 {
    v.saturating_add(32) & !63
}

#[inline]
pub(crate) fn argb(c: Color) -> u32 {
    c.0 >> 8 | c.0 << 24
}

/// 相殺する余白。正の最大と負の最小を別に持つ
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Margin {
    pos: i32,
    neg: i32,
}

impl Margin {
    pub const ZERO: Margin = Margin { pos: 0, neg: 0 };

    pub fn of(v: i32) -> Margin {
        if v >= 0 { Margin { pos: v, neg: 0 } } else { Margin { pos: 0, neg: v } }
    }

    pub fn merge(&mut self, o: Margin) {
        self.pos = self.pos.max(o.pos);
        self.neg = self.neg.min(o.neg);
    }

    pub fn value(self) -> i32 {
        self.pos + self.neg
    }
}

/// 表示リストなどの「ここまで」の位置。後からまとめて動かす範囲を表す
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub e: u32,
    pub l: u32,
    pub a: u32,
    pub f: u32,
    /// 並べ終えた子の箱（差分レイアウトの記録）
    pub r: u32,
    /// リンクの切り抜き
    pub c: u32,
    /// multicol の切れ目の候補の数
    pub u: u32,
}

/// 巻き戻せる位置
pub(crate) struct Snap {
    m: Mark,
    text: usize,
    sources: usize,
    links: usize,
    undo: usize,
    scrolls: usize,
    over: [i32; 4],
}

/// 箱を置く場所。x と w は包含ブロックの内側、y は直前の箱の下端
#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub x: i32,
    pub w: i32,
    pub y: i32,
    pub pending: Margin,
    /// 上の余白を親の外へ出す（親と相殺する）
    pub top_escape: bool,
    /// 包含ブロックの中身の高さ（決まっていなければ UNSET）。高さの割合の基準
    pub h: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WMode {
    /// 包含ブロックの幅いっぱい
    Fill,
    /// 中身に合わせる
    Shrink,
    /// 枠まで含めた幅を指定
    Fixed(i32),
}

#[derive(Clone, Copy)]
pub(crate) struct BoxOpt {
    pub wmode: WMode,
    /// 余白を外と相殺しない
    pub bfc: bool,
    /// 左右の margin: auto を効かせる
    pub auto_margin: bool,
    /// 描かない枠線（上 1、右 2、下 4、左 8）
    pub skip: u8,
    /// リストの番号
    pub ordinal: i32,
    /// 枠まで含めた高さの指定（UNSET ならなし）
    pub force_h: i32,
    /// 枠まで含めた高さの下限
    pub min_h: i32,
    /// 余った幅での寄せ方。<center> の中央 1、右 2。justify-self は左 3、中央 4、右 5（safe なら +3）
    pub center: u8,
    /// height・min-height・max-height を無視して、中身の高さを測る
    pub no_h: bool,
    /// 枠線の幅（上・右・下・左）を決め打つ（border-collapse: collapse のセル）
    pub bw: Option<[i32; 4]>,
    /// 包含ブロックのうち使える幅と高さ（inset を除いた分。全部なら UNSET）
    pub room: (i32, i32),
}

impl BoxOut {
    pub fn blank(from: Mark) -> BoxOut {
        BoxOut { x: 0, y: 0, w: 0, h: 0, mt: Margin::ZERO, mb: Margin::ZERO, ml: 0, mr: 0, empty: true, baseline: UNSET, from, deco: 0, bw: [0; 4], lines: incr::NO_OVER }
    }
}

impl BoxOpt {
    pub const BLOCK: BoxOpt =
        BoxOpt { wmode: WMode::Fill, bfc: false, auto_margin: true, skip: 0, ordinal: 0, force_h: UNSET, min_h: 0, center: 0, no_h: false, bw: None, room: (UNSET, UNSET) };
    pub const SHRINK: BoxOpt =
        BoxOpt { wmode: WMode::Shrink, bfc: true, auto_margin: false, skip: 0, ordinal: 0, force_h: UNSET, min_h: 0, center: 0, no_h: false, bw: None, room: (UNSET, UNSET) };

    pub fn fixed(w: i32) -> BoxOpt {
        BoxOpt { wmode: WMode::Fixed(w), ..BoxOpt::SHRINK }
    }
}

/// 本来の高さの鍵: ノードの番号、並べ方（0 行の flex 1 列の flex 2 grid。無名の項目は +4）、幅、包含ブロックの幅と高さ
pub(crate) type NatKey = (u32, u8, i32, i32, i32);

/// 並べ終えた箱。x y w h は枠の外側
#[derive(Clone, Copy)]
pub(crate) struct BoxOut {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub mt: Margin,
    pub mb: Margin,
    pub ml: i32,
    pub mr: i32,
    /// 高さがなく、上下の余白が素通しになる
    pub empty: bool,
    /// 最後の行の基線（y から。なければ UNSET）
    pub baseline: i32,
    pub from: Mark,
    /// 背景と枠線の項目（from.e から並ぶ）。下 8 bit が項目の印、上が背景と枠線の間に入れた背景画像の数
    pub deco: u32,
    pub bw: [i32; 4],
    /// flex と grid の子のうち、記録を持たないもの（無名の項目と擬似要素）の行の範囲（画素）。`Lay::item_box` が入れる
    pub lines: [i32; 4],
}

/// Grid の子の絶対配置。内容領域の大きさと、線で決まった領域の（左, 右）（上, 下）。None は包含ブロックの縁
#[derive(Clone, Copy)]
pub(crate) struct GridCb {
    pub host: NodeId,
    pub w: i32,
    pub h: i32,
    pub x: Option<(Option<i32>, Option<i32>)>,
    pub y: Option<(Option<i32>, Option<i32>)>,
}

/// 流れから外した箱（position: absolute / fixed）。x y は流れの中にあった場合の位置
#[derive(Clone, Copy)]
pub(crate) struct AbsItem {
    pub node: NodeId,
    pub x: i32,
    pub y: i32,
    /// Grid の子のとき、親の内容領域と置かれた領域。
    pub grid_size: Option<GridCb>,
    /// flex の子のとき、親の内容領域の幅と高さ
    pub flex_size: Option<(i32, i32)>,
    /// 向きの違う箱から移したときの、親の内容領域（または置かれた領域）の大きさと揃え方
    pub lean: Option<Lean>,
    pub fixed: bool,
    /// opacity: 0 の箱の中か
    pub mute: bool,
    /// トップレイヤーの何番目か（1 から。違えば 0）
    pub top: u32,
    /// x が右端の位置か（右から左の行）
    pub rtl: bool,
    /// y が下端の位置か（向きの違う箱の中にあったもの）
    pub up: bool,
    /// これを包含ブロックとする、位置指定した行内の要素（Lay::inline_cbs の番号。なければ u32::MAX）
    pub icb: u32,
}

/// 絶対配置の静的位置の揃え方。余りの何分の 2 だけ動かすかを、余りが正のときと負のときに分けて持つ
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Lean {
    pub size: (i32, i32),
    pub x: [i32; 2],
    pub y: [i32; 2],
}

/// 位置指定した行内の要素（CSS Position 3 §2.1）。最初と最後の断片の内側の余白の端から、包含ブロックを作る
pub(crate) struct InlineCb {
    pub node: NodeId,
    /// fixed の箱の包含ブロックにもなるか
    pub fixed: bool,
    /// 要素が始まったときの、表示リストの長さ
    pub at: u32,
    /// 中にある絶対配置の箱
    pub items: Vec<AbsItem>,
    /// 最初と最後の断片の、内側の余白の端（x0, y0, x1, y1）。まだなければ first[0] が UNSET
    pub first: [i32; 4],
    pub last: [i32; 4],
    /// 要素が始まったときの位置（ブロックだけを包んでいて、断片がないときの包含ブロックの上端）
    pub top: i32,
    pub rtl: bool,
}

/// 回り込みの箱（余白まで含めた範囲）
#[derive(Clone, Copy)]
pub(crate) struct FloatBox {
    pub x0: i32,
    pub x1: i32,
    pub y0: i32,
    pub y1: i32,
    pub left: bool,
}

pub(crate) struct FontInfo {
    pub spec: FontSpec,
    pub asc: i32,
    pub desc: i32,
    pub gap: i32,
    ascii: [i32; 128],
    /// 合字やカーニングがある
    shaped: bool,
}

pub(crate) const F_COLLAPSE: u16 = 1; // 空白をまとめる
pub(crate) const F_WRAP: u16 = 2; // 折り返す
pub(crate) const F_NL: u16 = 4; // 改行を残す
pub(crate) const F_ANY: u16 = 8; // どこでも折り返せる
pub(crate) const F_OVERFLOW: u16 = 16; // はみ出す語は途中で折る
pub(crate) const F_KEEP: u16 = 32; // CJK の字の間で折らない
pub(crate) const F_HIDDEN: u16 = 64; // 描かない
pub(crate) const F_MUTE: u16 = 128; // opacity: 0 の中（押せるが、描かない）
pub(crate) const F_STRICT: u16 = 8192; // line-break: strict（小さい仮名と長音を行頭に置かない）
pub(crate) const F_BSP: u16 = 4096; // white-space: break-spaces（行末の空白もぶら下げない）
pub(crate) const F_SMCP: u16 = 1024; // font-variant-caps: small-caps（字を小さい大文字で作る）
pub(crate) const F_SMCP_ALL: u16 = 2048; // all-small-caps（大文字も小さくする）
pub(crate) const F_INK: u16 = 16384; // text-decoration-skip-ink が none でない
pub(crate) const F_INK_ALL: u16 = 32768; // text-decoration-skip-ink: all（CJK の字も避ける）
pub(crate) const F_NOHY: u16 = 512; // hyphens: none（&shy; で折らない）
pub(crate) const F_ANYWHERE: u16 = 256; // F_OVERFLOW の折り目を、最小の幅にも数える

/// 文字の飾り（線の種類の bit と下 3 bit より上に様式、色、太さ、位置）
pub(crate) type Deco = (u8, u32, [i32; 2]);
pub(crate) const DECO_AUTO: i32 = i32::MIN;
pub(crate) const NO_DECO: Deco = (0, 0, [DECO_AUTO; 2]);

/// 文字の描き方
#[derive(Clone, Copy)]
pub(crate) struct TextSt {
    pub font: u16,
    pub flags: u16,
    pub deco: u8,
    pub transform: TextTransform,
    pub color: u32,
    pub deco_color: u32,
    /// 線の太さと、下線の位置（基線から下線の上端）。AUTO は既定
    pub deco_th: i32,
    pub deco_off: i32,
    /// 全角約物の詰め（text-spacing-trim が space-all でない）
    pub trim: bool,
    /// 詰めた約物。dx は描く位置を左へずらす量、orig は詰める前の番号
    pub cut: bool,
    pub dx: i32,
    pub orig: u32,
    pub lh: i32,
    pub asc: i32,
    pub desc: i32,
    /// 基線を上げる量
    pub shift: i32,
    pub size: i32,
    pub link: u32,
    /// 字の影の並び（Styles::shadows。0 はなし）
    pub shadow: u32,
    /// タブの幅（字の数）
    pub tab: u32,
    /// 縦中横にする字の設定（Lay::combine の番号。0 はしない）
    pub combine: u16,
}

/// line-clamp で行を数えている間の状態（同じブロック整形文脈の行だけを数える）
pub(crate) struct ClampSt {
    /// 数える行の上限
    pub limit: u32,
    pub count: u32,
    /// 切る位置に着いた。これ以降は並べない
    pub done: bool,
    /// 切ったあとに、見える中身があった
    pub more: bool,
    /// 最後の行に入れる省略記号
    pub ellipsis: Option<alloc::string::String>,
    /// 行ごとの下端（中身の上端から、閉じる箱の下の余白と枠を足した高さ）
    pub bottoms: Vec<i32>,
    /// 中身の上端
    pub top: i32,
    /// 中にある箱の下の余白と枠の合計
    pub extra: i32,
}

pub(crate) struct Lay<'a> {
    pub doc: Tree<'a>,
    pub styles: TreeStyles<'a>,
    pub(crate) m: &'a mut dyn Measure,
    /// CSS の 1px が、内部の単位（1/64 画素）でいくつか
    pub scale: i32,
    pub vw: i32,
    pub vh: i32,
    /// quirks モードの文書か
    pub quirks: bool,
    pub out: DisplayList,
    /// リンクの場所（リンクの要素, 場所）。切り抜く前のもの
    pub link_rects: Vec<(u32, Rect)>,
    /// リンクの要素（作った順）
    pub(crate) link_nodes: Vec<u32>,
    /// リンクの場所を切り抜く範囲（link_rects の始まり, 終わり, 切り抜く長方形）。最後にまとめて切り抜く
    pub(crate) clips: Vec<(u32, u32, Rect)>,
    /// 並べているリンクの要素（なければ NONE）
    pub cur_link: u32,
    pub cur_deco: Deco,
    /// 行で分かれた箱を描くとき、左端・右端がこの行にあるか
    pub slice: [bool; 2],
    /// 描いている箱の、上の枠線の切れ目（`Shape::gap`）
    pub gap: [u16; 2],
    pub depth: u32,
    /// 0 でなければ描かない（opacity: 0 の中）
    pub mute: u32,
    pub(crate) fonts: Vec<Box<FontInfo>>,
    /// 縦中横にするフォント（もとの番号、字の数ごとの指定）
    combined: Vec<(u16, [FontSpec; 4])>,
    /// font-family の番号 → Measure::family が返した番号
    pub(crate) families: Vec<(u32, u16)>,
    /// 中身から決まる幅（最小, 最大）の覚え。枠まで含む
    pub memo: Vec<(i32, i32)>,
    /// 大きさがまだ分からない画像と、それを使う要素（`Layouter::image_ready` で並べ直す）
    pub waiting: BTreeSet<(u64, u32)>,
    pub abs: Vec<AbsItem>,
    /// 位置指定した行内の要素が包含ブロックになる、絶対配置の箱
    pub(crate) inline_cbs: Vec<InlineCb>,
    pub floats: Vec<FloatBox>,
    /// 回り込みを見る範囲の始まり（いまのブロック整形文脈）
    pub float_base: usize,
    /// 上の余白が親の外へ出る箱の列の、いちばん外の箱を並べ始めたときの floats の数
    pub esc_fmark: usize,
    pub lines: Vec<Box<Line>>,
    /// 地の色に回したので、背景を描かない要素
    pub no_bg: [u32; 2],
    /// mix-blend-mode を使う文書か（積み重ねの文脈を、下の絵から切り離す）
    pub blends: bool,
    /// overflow の指定がページに移った要素（html か body。なければ NONE）
    pub view_ov: u32,
    /// スクロールする箱に、つまみを描く
    pub bars: bool,
    /// 中でスクロールした箱の位置（画素）
    pub offsets: BTreeMap<u32, (i32, i32)>,
    /// キャンバスの背景画像の項目が並ぶ最初の位置（なければ NONE）。finish で先頭へ回す
    pub canvas_at: u32,
    /// flex・grid の子の、本来の高さ（と行の頭からの基線）。並べ直しが入れ子でも、測るのは条件ごとに 1 度で済む
    pub naturals: BTreeMap<NatKey, (i32, i32)>,
    /// 前回までに測った、flex と grid の子の本来の大きさ（差分レイアウトのとき）
    pub kept: BTreeMap<(u32, u8), incr::Kept>,
    /// subgrid に渡す、親の格子のトラック
    pub subs: BTreeMap<u32, flex::SubGrid>,
    /// 行が subgrid の箱を測ったときの、中の子が行に寄与する高さ
    pub sub_rows: BTreeMap<u32, Vec<flex::SzItem>>,
    /// 格子のトラックの大きさ（列、行）
    pub grids: BTreeMap<u32, [Vec<i32>; 2]>,
    /// 並べた箱の数と、その上限。超えたら並べ直しをやめる（条件の違う測り直しが重なって、終わらなくならないように）
    pub work: u32,
    pub budget: u32,
    /// grid-lanes の子を置きうる所に広げてよい、残りの量と、途中の空きを探すのに調べてよい、残りの回数
    pub spread: core::cell::Cell<usize>,
    pub looks: usize,
    /// 縦横比から決まった高さ。次に並べる flex コンテナが子に決まった高さとして渡す
    pub flex_ratio_h: i32,
    /// 部品の値の字を並べている間（中身の印を置かない）
    pub flat: bool,
    /// Layer / Pos / Body の印を置いた
    pub marks: bool,
    /// 画像の場所から DisplayList::images の番号
    pub(crate) image_ids: BTreeMap<alloc::borrow::Cow<'a, str>, u32>,
    /// 並べている間は動かない TextStyle の場所と向きから、フォントの番号
    font_memo: [Option<((usize, Axes), u16)>; 32],
    /// 近ごろ絵にしたインライン svg（要素、大きさ、画像の番号）
    pub(crate) drawings: Vec<(NodeId, [f32; 2], u32)>,
    /// インライン svg の参照先を引く id の表（要るときに作る）
    pub(crate) svg_ids: Option<BTreeMap<(NodeId, &'a str), NodeId>>,
    /// 差分レイアウトの記録（layout では None）
    pub(crate) inc: Option<Box<incr::Inc<'a>>>,
    /// 次に足す字の出どころ（テキストノード, UTF-16 の位置）。文書の字でなければ node が NONE
    pub(crate) src: (u32, u32),
    /// 最後の Source に続けられる、次の字の位置（続けられなければ NONE）
    pub(crate) src_next: u32,
    /// line-clamp の行を数えているとき
    pub(crate) clamp: Option<Box<ClampSt>>,
    /// multicol の中身を並べている間、行と箱の切れ目を覚える
    pub(crate) brk: Option<Box<block::BreakSt>>,
    /// multicol の中身を並べている間は、箱の記録が列に分ける前の位置になるので、使い回さない
    pub(crate) in_mc: u32,
    /// 幅を測っている箱の中身の高さ（決まっていなければ UNSET）。割合の高さの置換要素の幅に使う
    pub(crate) intr_h: i32,
    /// 高さが決まっていない包含ブロックの割合の高さを見たか（表のセルを並べ直す目印）
    pub(crate) pct_miss: core::cell::Cell<bool>,
    /// カウンタの値
    pub(crate) counters: &'a Counters,
    /// 縦書きの要素がある文書か
    pub(crate) vertical: bool,
    /// ページの始まりが右端で、左へはみ出すか
    pub(crate) leftward: bool,
    /// ページの左端と右端（画素）
    pub(crate) sides: (i32, i32),
    /// ルートの要素（向きは、ページ全体の向き）
    pub(crate) root: u32,
    /// 次に並べる箱の、余白の割合の基準（包含ブロックと向きが違うとき。なければ UNSET）
    pub(crate) edge_base: i32,
    /// 次に並べる箱の幅の割合を、決まらないものとして扱う（直交する箱で、行の長さの基準が決まっていないとき）
    pub(crate) loose: bool,
    /// 幅を測る grid が、auto-fill と auto-fit の列で埋める幅
    pub(crate) fill: i32,
    /// 字の上側が行の終わりにある行（vertical-lr）を描いている間、行の上端と下端の和。なければ UNSET
    pub(crate) mirror: i32,
    /// 直交する箱の幅。(要素, 行の長さ) ごと
    pub(crate) crossed: BTreeMap<(u32, i32, bool), i32>,
}

/// 結果のうち、DisplayList に入れないもの（差分レイアウトで次に使う）
pub(crate) struct Extra {
    pub raw: Option<Vec<Entry>>,
    pub link_rects: Vec<(u32, Rect)>,
    pub link_nodes: Vec<u32>,
    pub clips: Vec<(u32, u32, Rect)>,
    /// fixed と sticky の箱の (要素, entries の範囲)
    pub movers: Vec<(u32, u32, u32)>,
}

/// 文書を viewport の幅に合わせて並べる
pub fn layout(doc: &Document, styles: &Styles, viewport: Viewport, measure: &mut dyn Measure) -> DisplayList {
    Layouter::new().layout(doc, styles, viewport, measure).clone()
}

/// リンクの一覧を作る。old は前の一覧（入れ物を使い回す）
pub(crate) fn build_links(doc: &Document, x: &Extra, mut old: Vec<Link>) -> Vec<Link> {
    let sorted;
    let nodes: &[u32] = if x.link_nodes.windows(2).all(|w| w[0] < w[1]) {
        &x.link_nodes
    } else {
        let mut v = x.link_nodes.clone();
        v.sort_unstable();
        v.dedup();
        sorted = v;
        &sorted
    };
    let href_of = |n: u32| {
        let node = NodeId::from_index(n as usize);
        if doc.is_html(node, names::A) { doc.attr(node, names::HREF).unwrap_or("") } else { "" }
    };
    // 前の一覧から、同じ要素のものを使い回す
    let mut links: Vec<Link> = Vec::with_capacity(nodes.len());
    let mut oi = 0;
    for &n in nodes {
        while oi < old.len() && old[oi].node < n {
            oi += 1;
        }
        let href = href_of(n);
        if oi < old.len() && old[oi].node == n {
            let mut l = core::mem::replace(&mut old[oi], Link { node: 0, href: String::new(), rects: Vec::new() });
            oi += 1;
            if l.href != href {
                l.href = String::from(href);
            }
            l.rects.clear();
            links.push(l);
        } else {
            links.push(Link { node: n, href: String::from(href), rects: Vec::new() });
        }
    }
    let mut at = 0usize;
    let mut put = |n: u32, r: Rect| {
        if r.w <= 0 || r.h <= 0 || n & INLINE != 0 {
            return;
        }
        // 場所は、だいたい要素の順に並んでいる
        let i = if nodes.get(at) == Some(&n) {
            at
        } else if nodes.get(at + 1) == Some(&n) {
            at + 1
        } else {
            match nodes.binary_search(&n) {
                Ok(i) => i,
                Err(_) => return,
            }
        };
        at = i;
        let rects = &mut links[i].rects;
        // 同じ行で隣り合うものはつなげる
        if let Some(p) = rects.last_mut()
            && p.y == r.y
            && p.h == r.h
            && p.x + p.w >= r.x - 1
            && p.x <= r.x
        {
            p.w = (r.x + r.w - p.x).max(p.w);
            return;
        }
        rects.push(r);
    };
    if x.clips.is_empty() {
        for &(n, r) in &x.link_rects {
            put(n, r);
        }
    } else {
        // 切り抜く
        let mut rects = x.link_rects.clone();
        for &(a, b, c) in &x.clips {
            let n = rects.len();
            for (_, r) in &mut rects[(a as usize).min(n)..(b as usize).min(n)] {
                let (x0, y0) = (r.x.max(c.x), r.y.max(c.y));
                let (x1, y1) = ((r.x + r.w).min(c.x + c.w), (r.y + r.h).min(c.y + c.h));
                *r = if x1 > x0 && y1 > y0 { Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } } else { Rect { x: 0, y: 0, w: 0, h: 0 } };
            }
        }
        for (n, r) in rects {
            put(n, r);
        }
    }
    links
}

/// 積み重ね文脈の中の箱 1 つ（Layer か Pos の印の場所）
#[derive(Clone, Copy)]
struct Stacked {
    z: i32,
    node: u32,
    late: bool,
    at: usize,
    ctx: bool,
    /// 入っている切り抜き（Settle::chains の番号。なければ NONE）
    chain: u32,
    /// ほかの文脈の中に並べてあった（Settle::away の番号。なければ NONE）
    away: u32,
}

/// 包含ブロックの並べ終わりに置いた箱と、その間の積み重ね文脈
struct Away {
    /// 属する文脈の要素
    owner: u32,
    at: usize,
    /// 並べた所で掛かっている切り抜き（場所）
    clips: Vec<usize>,
    /// もう集めた（行内の要素の文脈は、行ごとに分かれている）
    taken: bool,
}

/// 文書順の番号をつける箱
struct Numbered {
    order: u32,
    /// 番号をつける子の数と、その 1 つ
    kids: u32,
    kid: NodeId,
}

/// 要素と擬似要素から Numbered を引く
#[derive(Default)]
struct Wanted {
    boxes: Vec<Numbered>,
    /// 要素の番号 → boxes の番号
    real: Vec<u32>,
    /// 擬似要素の種類と元の要素の番号 → boxes の番号（擬似要素が出てきたら作る）
    generated: Vec<u32>,
}

impl Wanted {
    fn find(&self, n: NodeId) -> Option<usize> {
        let at = match tree::generated_box(n) {
            Some((host, kind)) => self.generated.get(host * tree::KINDS + kind),
            None => self.real.get(n.index()),
        };
        at.filter(|&&at| at != NONE).map(|&at| at as usize)
    }

    /// boxes の番号と、初めて加えたか
    fn add(&mut self, n: NodeId, len: usize) -> (usize, bool) {
        if let Some(at) = self.find(n) {
            return (at, false);
        }
        let at = self.boxes.len();
        self.boxes.push(Numbered { order: u32::MAX, kids: 0, kid: n });
        let (list, i, len) = match tree::generated_box(n) {
            Some((host, kind)) => (&mut self.generated, host * tree::KINDS + kind, len * tree::KINDS),
            None => (&mut self.real, n.index(), len),
        };
        if list.is_empty() {
            list.resize(len, NONE);
        }
        if let Some(slot) = list.get_mut(i) {
            *slot = at as u32;
        }
        (at, true)
    }
}

/// 印（Layer / Pos / Body）を外して、CSS 2.1 Appendix E の順に並べ替える
struct Settle<'s> {
    src: &'s [Entry],
    out: &'s mut Vec<Entry>,
    doc: Tree<'s>,
    styles: TreeStyles<'s>,
    /// 文書順の番号（親の並べ終わりに置いた箱を、木の順に並べるときだけ作る）
    order: Option<Wanted>,
    /// 切り抜きの印 (外側, 場所)
    chains: Vec<(u32, usize)>,
    /// 文脈の最後に描く outline (場所, 切り抜き)
    over: Vec<(usize, u32)>,
    /// fixed と sticky の箱の (要素, 出した範囲)
    movers: Vec<(u32, u32, u32)>,
    /// 並べた所と属する文脈が違う箱（場所の順）
    away: Vec<Away>,
    /// 今入っている切り抜きと組 (場所, 切り抜きか)
    open: Vec<(usize, bool)>,
    /// 属する文脈に戻した箱を出した範囲
    back: Vec<(u32, u32, bool)>,
    /// 集めた、スクロールバーのつまみ (場所, 切り抜き)
    thumbs: Vec<(usize, u32)>,
    /// 中の positioned の箱より後に描く（流れの中では描かない）つまみの場所
    held: Vec<usize>,
}

impl Settle<'_> {
    /// 絶対配置の箱は包含ブロックの終わりに並べてあるので、その間に積み重ね文脈があれば、そちらで描く
    fn find_away(&mut self, hi: usize) {
        let late = |e: &Entry| matches!(e.item, Item::Layer { late: true, .. } | Item::Pos { late: true, .. });
        if !self.src[..hi].iter().any(late) {
            return;
        }
        let mut layers: Vec<(u32, usize, usize)> = Vec::new();
        for (i, e) in self.src[..hi].iter().enumerate() {
            if let Item::Layer { len, node, .. } = e.item {
                layers.push((node, i, self.end(i, len, hi)));
            }
        }
        if layers.is_empty() {
            return;
        }
        // 要素から、その文脈（同じ要素が行ごとに分かれていれば、最初のもの）を引く
        layers.sort_unstable();
        let mut real = alloc::vec![NONE; self.doc.len()];
        for (k, l) in layers.iter().enumerate().rev() {
            if let Some(slot) = real.get_mut(l.0 as usize) {
                *slot = k as u32;
            }
        }
        let find = |n: NodeId| match real.get(n.index()) {
            Some(&k) => (k != NONE).then_some(k as usize),
            None => Some(layers.partition_point(|l| l.0 < n.index() as u32)).filter(|&k| layers.get(k).is_some_and(|l| l.0 == n.index() as u32)),
        };
        let mut open: Vec<(usize, bool)> = Vec::new();
        for (i, e) in self.src[..hi].iter().enumerate() {
            match e.item {
                Item::PushClip { .. } | Item::PushRound { .. } => open.push((i, true)),
                Item::PushOpacity { .. } | Item::PushText { .. } => open.push((i, false)),
                Item::PopClip => {
                    open.pop();
                }
                // トップレイヤーの箱は、どの文脈にも属さない
                Item::Layer { z, .. } if z >= TOP => {}
                Item::Layer { node, late: true, .. } | Item::Pos { node, late: true, .. } => {
                    let mut up = self.doc.flat_parent(NodeId::from_index(node as usize));
                    while let Some(p) = up {
                        if let Some(k) = find(p) {
                            let (owner, a, b) = layers[k];
                            if i < a || i >= b {
                                let clips = open.iter().filter(|o| o.1).map(|o| o.0).collect();
                                self.away.push(Away { owner, at: i, clips, taken: false });
                            }
                            break;
                        }
                        up = self.doc.flat_parent(p);
                    }
                }
                _ => {}
            }
        }
    }

    fn order_of(&mut self, node: u32) -> u32 {
        let (doc, styles, src) = (self.doc, self.styles, self.src);
        let order = self.order.get_or_insert_with(|| {
            // 文書順。flex / grid の子は order で並べ替えた順（order-modified document order）。
            // 並べ替える箱と、その祖先だけに番号をつける
            let mut wanted = Wanted::default();
            for e in src {
                let (Item::Layer { node, .. } | Item::Pos { node, .. }) = e.item else { continue };
                let mut child = None;
                let mut up = Some(NodeId::from_index(node as usize));
                while let Some(c) = up {
                    let (at, fresh) = wanted.add(c, doc.len());
                    if let Some(k) = child {
                        wanted.boxes[at].kids += 1;
                        wanted.boxes[at].kid = k;
                    }
                    if !fresh {
                        break;
                    }
                    child = Some(c);
                    up = doc.flat_parent(c);
                }
            }
            let mut n = 0u32;
            let mut stack = alloc::vec![doc.root()];
            let mut kids = Vec::new();
            while let Some(c) = stack.pop() {
                let Some(at) = wanted.find(c) else { continue };
                let w = &mut wanted.boxes[at];
                w.order = n;
                n += 1;
                let (count, kid) = (w.kids as usize, w.kid);
                if count <= 1 {
                    stack.extend((count == 1).then_some(kid));
                    continue;
                }
                kids.clear();
                kids.extend(doc.flat_children(c).filter(|&k| wanted.find(k).is_some()).take(count));
                if styles.get(c).is_some_and(|s| s.boxs.display.is_flex() || s.boxs.display.is_grid()) {
                    // absolute / fixed の子は flex item ではないので、order は効かない
                    kids.sort_by_cached_key(|&k| {
                        styles.get(k).map_or(0, |s| if matches!(s.boxs.position, engine::css::Position::Absolute | engine::css::Position::Fixed) { 0 } else { s.flex.order })
                    });
                }
                stack.extend(kids.iter().rev());
            }
            wanted
        });
        order.find(NodeId::from_index(node as usize)).map_or(u32::MAX, |at| order.boxes[at].order)
    }

    fn sort(&mut self, v: &mut [Stacked], by_z: bool) {
        if v.iter().any(|m| m.late) {
            let mut keys: Vec<u32> = v.iter().map(|m| self.order_of(m.node)).collect();
            let mut idx: Vec<usize> = (0..v.len()).collect();
            idx.sort_by_key(|&i| (if by_z { v[i].z } else { 0 }, keys[i]));
            let sorted: Vec<Stacked> = idx.iter().map(|&i| v[i]).collect();
            v.copy_from_slice(&sorted);
            keys.clear();
        } else if by_z {
            v.sort_by_key(|m| m.z);
        }
    }

    fn end(&self, at: usize, len: u32, hi: usize) -> usize {
        (at + 1).saturating_add(len as usize).min(hi)
    }

    // 切り抜きの出入りを追う。印の場所ごとに、外側から続く切り抜きの列を覚えておき、動かした先でも同じように切り抜く
    fn track(&mut self, i: usize, chain: &mut u32) {
        match self.src[i].item {
            Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } | Item::PushText { .. } => {
                self.chains.push((*chain, i));
                *chain = self.chains.len() as u32 - 1;
            }
            Item::PopClip if *chain != NONE => *chain = self.chains[*chain as usize].0,
            _ => {}
        }
    }

    // base の中で chain の切り抜きに入る。入った数を返す
    fn enter(&mut self, mut chain: u32, base: u32) -> usize {
        let mut path = Vec::new();
        while chain != base && chain != NONE {
            let (parent, i) = self.chains[chain as usize];
            if matches!(self.src[i].item, Item::PushClip { .. } | Item::PushRound { .. }) {
                path.push(i);
            }
            chain = parent;
        }
        self.out.extend(path.iter().rev().map(|&i| self.src[i]));
        self.open.extend(path.iter().rev().map(|&i| (i, true)));
        path.len()
    }

    fn leave(&mut self, n: usize) {
        self.open.truncate(self.open.len().saturating_sub(n));
        self.out.extend(core::iter::repeat_n(Entry { top: 0, bottom: 0, item: Item::PopClip }, n));
    }

    // lo..hi の中の Layer と Pos を、z-index が負・0 と auto・正に分けて集める。own はこの範囲の先頭の箱の Settle::away の番号
    fn collect(&mut self, lo: usize, hi: usize, own: u32, sets: &mut [Vec<Stacked>; 3]) {
        let src = self.src;
        let mut i = lo;
        let mut chain = NONE;
        while i < hi {
            let away = if i == lo { own } else { NONE };
            if let Item::Layer { len, .. } | Item::Pos { len, .. } = src[i].item
                && away == NONE
                && !self.away.is_empty()
                && self.away.binary_search_by_key(&i, |a| a.at).is_ok()
            {
                i = self.end(i, len, hi);
                continue;
            }
            match src[i].item {
                Item::Layer { len, z, node, late } => {
                    sets[(z.signum() + 1) as usize].push(Stacked { z, node, late, at: i, ctx: true, chain, away });
                    i = self.end(i, len, hi);
                }
                Item::Pos { node, late, .. } => {
                    sets[1].push(Stacked { z: 0, node, late, at: i, ctx: false, chain, away });
                    i += 1;
                }
                _ => {
                    if matches!(src[i].item, Item::RRect { thumb: true, .. }) {
                        self.thumbs.push((i, chain));
                    }
                    self.track(i, &mut chain);
                    i += 1;
                }
            }
        }
    }

    /// つまみ (at, chain) のスクロールする箱の中身か。スクロールする箱の切り抜きは、つまみのすぐ外側にある
    fn scrolled(&self, i: usize, (at, chain): (usize, u32)) -> bool {
        self.chains.get(chain as usize).is_some_and(|c| (c.1..at).contains(&i))
    }

    /// 積み重ね文脈の中身（lo..hi）を出す。node はその要素
    fn ctx(&mut self, lo: usize, hi: usize, node: u32, root: bool, depth: u32) {
        let src = self.src;
        if depth >= 64 {
            self.out.extend(src[lo..hi].iter().filter(|e| !matches!(e.item, Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body)));
            return;
        }
        let mut sets = [Vec::new(), Vec::new(), Vec::new()];
        let thumbs = self.thumbs.len();
        self.collect(lo, hi, NONE, &mut sets);
        for k in 0..self.away.len() {
            if self.away[k].owner == node && !self.away[k].taken {
                self.away[k].taken = true;
                let at = self.away[k].at;
                let (Item::Layer { len, .. } | Item::Pos { len, .. }) = src[at].item else { continue };
                self.collect(at, self.end(at, len, src.len()), k as u32, &mut sets);
            }
        }
        let [mut neg, mut mid, mut pos] = sets;
        self.sort(&mut neg, true);
        self.sort(&mut pos, true);
        self.sort(&mut mid, false);
        // つまみは、スクロールする箱の中身のうち、いちばん手前のもののすぐ後に描く
        for t in self.thumbs.split_off(thumbs) {
            for v in [&mut pos, &mut mid] {
                if let Some(k) = v.iter().rposition(|m| self.scrolled(m.at, t)) {
                    v.insert(k + 1, Stacked { z: 0, node: NONE, late: false, at: t.0, ctx: false, chain: t.1, away: NONE });
                    self.held.push(t.0);
                    break;
                }
            }
        }
        let over = self.over.len();
        let mut negs = false;
        if root {
            self.stacked(&neg, hi, depth);
            negs = true;
        }
        // 背景と、流れの中の中身
        self.phases(lo, hi, Some((&neg, &mut negs)), NONE, hi, depth);
        if !negs {
            self.stacked(&neg, hi, depth);
        }
        self.stacked(&mid, hi, depth);
        self.stacked(&pos, hi, depth);
        // outline は、この文脈のいちばん手前
        for (i, chain) in self.over.split_off(over) {
            let n = self.enter(chain, NONE);
            self.out.push(src[i]);
            self.leave(n);
        }
    }

    /// 1 つの塊（文脈か z-index: auto の箱など）の自分の分を、ブロックの背景・回り込み・行内の順に出す。
    /// 中の Layer / Pos は外の文脈が並べるので飛ばす。neg は Body の所で出す。base はもう入っている切り抜き
    fn phases(&mut self, lo: usize, hi: usize, neg: Option<(&[Stacked], &mut bool)>, base: u32, top: usize, depth: u32) {
        let src = self.src;
        if depth >= 64 {
            self.out.extend(src[lo..hi].iter().filter(|e| !matches!(e.item, Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body)));
            return;
        }
        let (mut floats, mut lines, mut thumbs) = (Vec::new(), Vec::new(), Vec::new());
        let mut neg = neg;
        let mut i = lo;
        let mut chain = base;
        while i < hi {
            match src[i].item {
                Item::Layer { len, .. } | Item::Pos { len, .. } => i = self.end(i, len, hi),
                Item::Part { len, inline } => {
                    let e = self.end(i, len, hi);
                    if inline {
                        lines.push((i, e, chain));
                    } else {
                        floats.push((i, e, chain));
                    }
                    i = e;
                }
                Item::Body => {
                    if let Some((v, done)) = neg.as_mut()
                        && !**done
                    {
                        **done = true;
                        let v = *v;
                        self.stacked(v, top, depth);
                    }
                    i += 1;
                }
                Item::RBorder { over: true, .. } => {
                    self.over.push((i, chain));
                    i += 1;
                }
                Item::RRect { thumb: true, .. } => {
                    if self.held.contains(&i) {
                        i += 1;
                        continue;
                    }
                    if floats.iter().chain(&lines).any(|p: &(usize, usize, u32)| self.scrolled(p.0, (i, chain))) {
                        thumbs.push((i, chain));
                    } else {
                        self.out.push(src[i]);
                    }
                    i += 1;
                }
                _ => {
                    self.track(i, &mut chain);
                    self.out.push(src[i]);
                    i += 1;
                }
            }
        }
        let mut parts = floats;
        parts.append(&mut lines);
        for t in thumbs {
            if let Some(k) = parts.iter().rposition(|p| self.scrolled(p.0, t)) {
                parts.insert(k + 1, (t.0, t.0, t.1));
            }
        }
        let (mut now, mut n) = (base, 0);
        for (a, e, chain) in parts {
            // 同じ切り抜きの中のものは、まとめて 1 度だけ入る
            if chain != now {
                self.leave(n);
                n = self.enter(chain, base);
                now = chain;
            }
            if a == e {
                self.out.push(src[a]); // つまみ
            } else {
                self.phases(a + 1, e, None, chain, top, depth + 1);
            }
        }
        self.leave(n);
    }

    fn stacked(&mut self, v: &[Stacked], hi: usize, depth: u32) {
        let src = self.src;
        let (mut now, mut n) = (NONE, 0);
        for m in v {
            let len = match src[m.at].item {
                Item::Layer { len, .. } | Item::Pos { len, .. } => len,
                _ => 0,
            };
            let end = self.end(m.at, len, src.len());
            if m.chain != now {
                self.leave(n);
                n = self.enter(m.chain, NONE);
                now = m.chain;
            }
            if matches!(src[m.at].item, Item::RRect { .. }) {
                self.out.push(src[m.at]); // つまみ
                continue;
            }
            // この箱には掛からない切り抜きから出る（途中に組があれば出られない）
            let mut left = Vec::new();
            if let Some(a) = self.away.get(m.away as usize) {
                let keep = self.open.iter().position(|o| o.1 && !a.clips.contains(&o.0)).filter(|&k| self.open[k..].iter().all(|o| o.1));
                left = self.open.split_off(keep.unwrap_or(self.open.len()));
                self.out.extend(core::iter::repeat_n(Entry { top: 0, bottom: 0, item: Item::PopClip }, left.len()));
            }
            let from = self.out.len() as u32;
            if m.ctx {
                // opacity と transform の範囲には、後から描く行内の文字や positioned の子も含む。
                let start = m.at + 1;
                let first = self.out.len() as u32;
                if end >= start + 2 && matches!(src[start].item, Item::PushOpacity { .. }) && matches!(src[end - 1].item, Item::PopClip) {
                    // マスクは、絵の始まりに付いたまま
                    let skip = if let Item::Masked { layers, .. } = src[start + 1].item { 2 + layers as usize } else { 1 };
                    self.out.extend_from_slice(&src[start..start + skip]);
                    self.open.push((start, false));
                    self.ctx(start + skip, end - 1, m.node, false, depth + 1);
                    self.open.pop();
                    self.out.push(src[end - 1]);
                } else {
                    self.ctx(start, end, m.node, false, depth + 1);
                }
                let node = NodeId::from_index(m.node as usize);
                if self.styles.get(node).is_some_and(|s| matches!(s.boxs.position, engine::css::Position::Fixed | engine::css::Position::Sticky)) {
                    self.movers.push((m.node, first, self.out.len() as u32));
                }
            } else {
                // z-index: auto の箱は、自分の分だけ（中の箱は、外の文脈が並べる）
                self.phases(m.at + 1, end, None, m.chain, hi, depth + 1);
            }
            if m.away != NONE {
                let moves = self.styles.get(NodeId::from_index(m.node as usize)).is_some_and(|s| s.boxs.position == engine::css::Position::Fixed);
                self.back.push((from, self.out.len() as u32, moves));
                self.out.extend(left.iter().map(|&(i, _)| src[i]));
                self.open.extend(left);
            }
        }
        self.leave(n);
    }
}

impl<'a> Lay<'a> {
    pub(crate) fn new(doc: &'a Document, styles: &'a Styles, viewport: Viewport, measure: &'a mut dyn Measure, counters: &'a Counters) -> Lay<'a> {
        let scale = viewport.scale.clamp(16, 512);
        let width = viewport.width.clamp(1, 1 << 16);
        Lay {
            doc: Tree { doc, styles, counters },
            styles: TreeStyles(styles, Axes::Down),
            m: measure,
            scale,
            vw: width * 64,
            vh: viewport.height.clamp(0, 1 << 16) * 64,
            quirks: doc.quirks_mode() == engine::QuirksMode::Quirks,
            out: DisplayList { width, background: 0xFFFF_FFFF, ..DisplayList::default() },
            link_rects: Vec::new(),
            link_nodes: Vec::new(),
            clips: Vec::new(),
            cur_link: NONE,
            cur_deco: NO_DECO,
            slice: [true; 2],
            gap: [0; 2],
            depth: 0,
            mute: 0,
            fonts: Vec::new(),
            combined: Vec::new(),
            families: Vec::new(),
            memo: Vec::new(),
            waiting: BTreeSet::new(),
            abs: Vec::new(),
            floats: Vec::new(),
            float_base: 0,
            esc_fmark: 0,
            lines: Vec::new(),
            no_bg: [NONE; 2],
            blends: styles.blends(),
            view_ov: NONE,
            bars: false,
            offsets: BTreeMap::new(),
            canvas_at: NONE,
            naturals: BTreeMap::new(),
            kept: BTreeMap::new(),
            subs: BTreeMap::new(),
            sub_rows: BTreeMap::new(),
            grids: BTreeMap::new(),
            work: 0,
            budget: (doc.len() as u32).saturating_mul(24).saturating_add(40_000),
            spread: core::cell::Cell::new(crate::flex::MAX_SPREAD),
            looks: crate::flex::MAX_LOOKS,
            flex_ratio_h: UNSET,
            flat: false,
            marks: false,
            image_ids: BTreeMap::new(),
            font_memo: [None; 32],
            drawings: Vec::new(),
            svg_ids: None,
            inc: None,
            src: (NONE, 0),
            src_next: NONE,
            clamp: None,
            brk: None,
            in_mc: 0,
            intr_h: UNSET,
            pct_miss: core::cell::Cell::new(false),
            inline_cbs: Vec::new(),
            counters,
            vertical: styles.has_vertical(),
            leftward: false,
            sides: (0, 0),
            root: NONE,
            edge_base: UNSET,
            loose: false,
            fill: 0,
            mirror: UNSET,
            crossed: BTreeMap::new(),
        }
    }

    pub(crate) fn run(&mut self) {
        let doc = self.doc;
        let Some(html) = doc.children(doc.root()).find(|&n| doc.kind(n) == NodeKind::Element) else { return };
        let Some(st) = self.styles.get(html) else { return };
        // ルートの背景（なければ body の背景）は、キャンバスに描く（CSS Backgrounds 3 §2.11.2）
        let paints = |s: Style<'a>| s.border.background_color.0 & 0xFF != 0 || self.styles.images(s.border.background_image).iter().any(|i| *i != engine::css::Image::None);
        let mut canvas = st;
        if paints(st) {
            self.no_bg[0] = html.index() as u32;
        } else if let Some(body) = doc.children(html).find(|&n| doc.is_html(n, names::BODY)) {
            if let Some(bs) = self.styles.get(body) {
                if paints(bs) {
                    self.no_bg[0] = body.index() as u32;
                    canvas = bs;
                }
            }
        }
        let bg = canvas.border.background_color;
        if bg.0 & 0xFF != 0 {
            self.out.background = over_white(bg);
            self.out.canvas = argb(bg);
        }
        // ルートの overflow（visible なら body のもの）は、ページのスクロールに使う
        let hides = |s: Style<'a>| (s.boxs.overflow_x, s.boxs.overflow_y) != (engine::css::Overflow::Visible, engine::css::Overflow::Visible);
        let mut view = Some((html, st)).filter(|_| hides(st));
        let body = doc.children(html).find(|&n| doc.is_html(n, names::BODY)).and_then(|b| Some((b, self.styles.get(b)?)));
        if st.boxs.contained() != 0 || body.is_some_and(|b| b.1.boxs.contained() != 0) {
            view = None;
        } else if view.is_none() {
            view = body.filter(|v| hides(v.1));
        }
        if let Some((n, s)) = view {
            self.view_ov = n.index() as u32;
            let stuck = |o| matches!(o, engine::css::Overflow::Hidden | engine::css::Overflow::Clip);
            (self.out.locked_across, self.out.locked) = (stuck(s.boxs.overflow_x), stuck(s.boxs.overflow_y));
        }
        // ページ全体の向きは、body の writing-mode（CSS Writing Modes 4 §8）
        self.root = html.index() as u32;
        let whole = st.boxs.contained() == 0 && body.is_none_or(|b| b.1.boxs.contained() == 0);
        let main = &body.filter(|_| whole).map_or(st, |b| b.1).text;
        let axes = main.writing_mode.axes();
        self.leftward = axes == Axes::Left || axes == Axes::Down && turn::rtl(main);
        let turn = Turn::of(axes);
        self.styles.1 = axes;
        let (w, h) = turn.size((self.vw, self.vh));
        let cx = Ctx { x: 0, w, y: 0, pending: Margin::ZERO, top_escape: false, h };
        let mut out = self.layout_box(html, self.styles.get(html).unwrap_or(st), &cx, &BoxOpt { bfc: true, ..BoxOpt::BLOCK });
        let view = [0, 0, w, h.max(64)];
        self.abs_flush(0, view, true, html);
        self.top_flush(view, html);
        self.styles.1 = Axes::Down;
        let mut bottom = out.y + out.h + out.mb.value();
        if axes != Axes::Down {
            // 行の並びと字の進む向きの始まりを、画面の端に合わせる
            let [x, y, w, h] = turn.quad([0, 0, w, h]);
            let turn = Turn { dx: px_of(self.vw).min(-px_of(x)).max(0), dy: -px_of(y), ..turn };
            debug_assert!(w >= 0 && h >= 0);
            let from = Mark { e: 0, l: 0, a: 0, f: 0, r: 0, c: 0, u: 0 };
            self.bake(from, &turn);
            let own = Turn { dx: turn.dx * 64, dy: turn.dy * 64, ..turn };
            [out.x, out.y, out.w, out.h] = own.quad([out.x, out.y, out.w, out.h]);
            out.bw = turn::sides(axes, Axes::Down, out.bw);
            bottom = out.y + out.h + self.len(st.size.margin[2], self.vw).unwrap_or(0);
            if let Some(i) = self.inc.as_deref_mut() {
                i.page = turn;
            }
        }
        // ページの高さ。ルートの箱からはみ出したもの（切り抜かれていないもの）も含める
        let mut height = px_of(bottom).max(0);
        let mut clips = 0;
        // PopClip と対になる印ごとの、切り抜くか
        let mut open: Vec<bool> = Vec::new();
        let mut skip = 0;
        for (i, e) in self.out.entries.iter().enumerate() {
            if i < skip {
                continue;
            }
            match e.item {
                // 画面に止まる箱は、ページの高さに入れない
                Item::Layer { len, node, .. }
                    if self.styles.get(NodeId::from_index(node as usize)).is_some_and(|s| s.boxs.position == engine::css::Position::Fixed) =>
                {
                    skip = i + 1 + len as usize;
                }
                Item::PushClip { .. } | Item::PushRound { .. } => {
                    if clips == 0 {
                        height = height.max(e.bottom);
                    }
                    clips += 1;
                    open.push(true);
                }
                Item::PushOpacity { .. } | Item::PushText { .. } => open.push(false),
                Item::PopClip => clips -= open.pop().unwrap_or(true) as i32,
                Item::ImageSize { .. } | Item::Field { .. } | Item::BoxShadow { .. } | Item::TextShadow { .. } | Item::Masked { .. } | Item::MaskLayer { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => {}
                _ if clips == 0 => height = height.max(e.bottom),
                _ => {}
            }
        }
        self.out.height = height.min(POS / 64);
        if let Some(i) = self.inc.as_deref() {
            let over = i.page.span(i.kids_extent(0, |_| true));
            self.out.height = self.out.height.max(over[3].min(POS / 64));
            self.sides = if self.leftward { (over[0].clamp(-POS / 64, 0), over[2].clamp(0, px_of(self.vw).max(0))) } else { (0, over[2].clamp(0, POS / 64)) };
        }
        // 背景画像は、ルートの箱を基準に、キャンバス全体へ
        if self.no_bg[0] != NONE && canvas.border.background_image != 0 && self.mute == 0 {
            let sz = st.size;
            let pad = [0, 1, 2, 3].map(|i| self.len(sz.padding[i], self.vw).unwrap_or(0).max(0));
            let (left, right) = (self.sides.0 * 64, (self.sides.1 * 64).max(self.vw));
            let rect = [left, 0, right - left, (self.out.height as i32).saturating_mul(64).max(self.vh)];
            self.canvas_at = self.out.entries.len() as u32;
            let boxes = BgBoxes::new([out.x, out.y, out.w, out.h], out.bw, pad);
            self.background_images(canvas, &boxes, false, Some(rect));
            if self.out.entries.len() as u32 == self.canvas_at {
                self.canvas_at = NONE;
            } else {
                self.marks = true;
            }
        }
    }

    /// 積み重ね文脈や z-index: auto の positioned の箱の印を置く。置いた場所を返す
    pub(crate) fn stack_begin(&mut self, item: Item) -> u32 {
        self.marks = true;
        self.out.entries.push(Entry { top: 0, bottom: 0, item });
        (self.out.entries.len() - 1) as u32
    }

    /// 回り込み（inline が偽）か行内の中身の印を置く
    pub(crate) fn part_begin(&mut self, inline: bool) -> u32 {
        if self.flat {
            return NONE;
        }
        self.stack_begin(Item::Part { len: 0, inline })
    }

    /// 印（Layer / Pos / Part）に、そこから今までの数を入れる
    pub(crate) fn mark_end(&mut self, at: u32) {
        let n = self.out.entries.len() as u32;
        if let Some(Entry { item: Item::Layer { len, .. } | Item::Pos { len, .. } | Item::Part { len, .. }, .. }) = self.out.entries.get_mut(at as usize) {
            *len = n - at - 1;
        }
    }

    /// 結果をまとめる。画像の番号は、entries に出てくる順に振り直す（並べた順によらないように）。
    /// keep_raw なら、重なり順を変える前の entries も返す
    pub(crate) fn finish(mut self, keep_raw: bool) -> (DisplayList, Extra) {
        self.renumber_images();
        self.renumber_shapes();
        self.renumber_shadows();
        self.renumber_gradients();
        let mut raw = None;
        let mut movers = Vec::new();
        if self.marks {
            if keep_raw {
                raw = Some(self.out.entries.clone());
            }
            let old = core::mem::take(&mut self.out.entries);
            self.out.entries.reserve(old.len());
            // キャンバスの背景は、いちばん奥
            let cut = if self.canvas_at == NONE { old.len() } else { (self.canvas_at as usize).min(old.len()) };
            self.out.entries.extend_from_slice(&old[cut..]);
            let mut st = Settle { src: &old, out: &mut self.out.entries, doc: self.doc, styles: self.styles, order: None, chains: Vec::new(), over: Vec::new(), movers: Vec::new(), away: Vec::new(), open: Vec::new(), back: Vec::new(), thumbs: Vec::new(), held: Vec::new() };
            st.find_away(cut);
            st.ctx(0, cut, NONE, true, 0);
            movers = st.movers;
            let back = st.back;
            if !back.is_empty() {
                self.regroup(&back);
            }
        }
        let extra = Extra {
            raw,
            link_rects: core::mem::take(&mut self.link_rects),
            link_nodes: core::mem::take(&mut self.link_nodes),
            clips: core::mem::take(&mut self.clips),
            movers,
        };
        (self.out, extra)
    }

    /// 角丸の形の番号を、entries に出てくる順に振り直す（使われなくなった形を捨てる）
    fn renumber_shapes(&mut self) {
        let old = core::mem::take(&mut self.out.shapes);
        if old.is_empty() {
            return;
        }
        let mut map = alloc::vec![NONE; old.len()];
        for e in &mut self.out.entries {
            if let Item::RRect { shape, .. } | Item::RBorder { shape, .. } | Item::PushRound { shape, .. } | Item::Backdrop { shape, .. } = &mut e.item {
                let Some(m) = map.get_mut(*shape as usize) else { continue };
                if *m == NONE {
                    *m = self.out.shapes.len() as u32;
                    self.out.shapes.push(old[*shape as usize]);
                }
                *shape = *m;
            }
        }
    }

    /// グラデーションの番号を、entries に出てくる順に振り直す
    fn renumber_gradients(&mut self) {
        let mut old = core::mem::take(&mut self.out.gradients);
        if old.is_empty() {
            return;
        }
        let mut map = alloc::vec![NONE; old.len()];
        for e in &mut self.out.entries {
            if let Item::Gradient { gradient, .. } = &mut e.item {
                let Some(m) = map.get_mut(*gradient as usize) else { continue };
                if *m == NONE {
                    *m = self.out.gradients.len() as u32;
                    self.out.gradients.push(core::mem::replace(&mut old[*gradient as usize], Gradient { shape: GradientShape::Conic { x: 0, y: 0, from: 0 }, repeating: false, stops: Vec::new() }));
                }
                *gradient = *m;
            }
        }
    }

    /// 影の番号を、entries に出てくる順に振り直す
    fn renumber_shadows(&mut self) {
        let old = core::mem::take(&mut self.out.shadows);
        if old.is_empty() {
            return;
        }
        let mut map = alloc::vec![NONE; old.len()];
        for e in &mut self.out.entries {
            if let Item::BoxShadow { shadow, .. } = &mut e.item {
                let Some(m) = map.get_mut(*shadow as usize) else { continue };
                if *m == NONE {
                    *m = self.out.shadows.len() as u32;
                    self.out.shadows.push(old[*shadow as usize]);
                }
                *shadow = *m;
            }
        }
    }

    fn renumber_images(&mut self) {
        let n = self.out.images.len();
        if n == 0 {
            return;
        }
        let mut map = alloc::vec![NONE; n];
        let mut next = 0u32;
        let mut same = true;
        for e in &mut self.out.entries {
            match &mut e.item {
                Item::Image { image, .. } | Item::Mask { image, .. } | Item::ImageSize { image } => {
                    let Some(m) = map.get_mut(*image as usize) else { continue };
                    if *m == NONE {
                        *m = next;
                        next += 1;
                    }
                    same &= *m == *image;
                    *image = *m;
                }
                _ => {}
            }
        }
        if same && next as usize == n {
            return;
        }
        let old = core::mem::take(&mut self.out.images);
        let mut names = alloc::vec![String::new(); next as usize];
        for (i, s) in old.into_iter().enumerate() {
            if map[i] != NONE {
                names[map[i] as usize] = s;
            }
        }
        self.out.images = names;
    }

    // ---- 長さ ----

    /// スタイルの長さ（1/64 CSS px）を内部の単位に
    #[inline]
    pub(crate) fn px(&self, v: i32) -> i32 {
        (v as i64 * self.scale as i64 / 64).clamp(-LIM as i64, LIM as i64) as i32
    }

    /// 割合を含む長さ。auto などは None
    pub(crate) fn len(&self, l: Len, base: i32) -> Option<i32> {
        match l {
            Len::Px(v) => Some(self.px(v)),
            Len::Percent(_) | Len::Calc(_) => self.styles.resolve(l, (base as i64 * 64 / self.scale as i64) as i32).map(|v| self.px(v)),
            _ => None,
        }
    }

    /// 割合に頼らない長さだけ（高さなど、基準が決まらない所に使う）
    pub(crate) fn abs_len(&self, l: Len) -> Option<i32> {
        match l {
            Len::Px(v) => Some(self.px(v)),
            _ => None,
        }
    }

    // ---- 字 ----

    fn is_mono(&self, id: u32) -> bool {
        for f in self.styles.font_family(id) {
            match *f {
                Family::Monospace => return true,
                Family::Named(n) => {
                    let s = self.styles.string(n);
                    if s.len() < 40 {
                        let mut buf = [0u8; 40];
                        let b = &mut buf[..s.len()];
                        b.copy_from_slice(s.as_bytes());
                        b.make_ascii_lowercase();
                        let has = |w: &[u8]| b.windows(w.len()).any(|x| x == w);
                        if has(b"mono") || has(b"courier") || has(b"consolas") || has(b"menlo") {
                            return true;
                        }
                    }
                }
                _ => return false,
            }
        }
        false
    }

    /// font-family の並びのうち、名前つきで、ジェネリックより前のものを Measure に渡して番号にする
    fn family(&mut self, id: u32) -> u16 {
        if id == 0 {
            return 0;
        }
        if let Some(&(_, f)) = self.families.iter().find(|x| x.0 == id) {
            return f;
        }
        let mut names: Vec<&str> = Vec::new();
        for f in self.styles.font_family(id) {
            match *f {
                Family::Named(n) => names.push(self.styles.string(n)),
                _ => break,
            }
        }
        let f = if names.is_empty() { 0 } else { self.m.family(&names) };
        self.families.push((id, f));
        f
    }

    // font-kerning・font-variant・font-feature-settings を、機能の並びにする（後ろのものが勝つ）
    fn features(&mut self, t: &TextStyle, extra: Option<&[u8; 4]>) -> u16 {
        use engine::css::{FontCaps, FontKerning};
        if extra.is_none() && t.font_features == 0 && t.font_kerning != FontKerning::None && t.font_ligatures == 0 && t.font_numeric == 0 && t.font_caps == FontCaps::Normal {
            return 0;
        }
        let mut list: Vec<(u32, i32)> = Vec::new();
        let mut set = |tag: &[u8; 4], v: i32| list.push((u32::from_be_bytes(*tag), v));
        if t.font_kerning == FontKerning::None {
            set(b"kern", 0);
        }
        let on = |bits: u8, i: u32| bits & 1 << i != 0;
        let none = t.font_ligatures == engine::css::NO_LIGATURES;
        for (i, tags) in [[b"liga", b"clig"], [b"dlig"; 2], [b"hlig"; 2], [b"calt"; 2]].into_iter().enumerate() {
            let i = i as u32 * 2;
            if none || on(t.font_ligatures, i + 1) {
                tags.into_iter().for_each(|tag| set(tag, 0));
            } else if on(t.font_ligatures, i) {
                tags.into_iter().for_each(|tag| set(tag, 1));
            }
        }
        for (i, tag) in [b"lnum", b"onum", b"pnum", b"tnum", b"frac", b"afrc", b"ordn", b"zero"].into_iter().enumerate() {
            if on(t.font_numeric, i as u32) {
                set(tag, 1);
            }
        }
        let caps: &[&[u8; 4]] = match t.font_caps {
            FontCaps::Normal => &[],
            FontCaps::SmallCaps => &[b"smcp"],
            FontCaps::AllSmallCaps => &[b"smcp", b"c2sc"],
            FontCaps::PetiteCaps => &[b"pcap"],
            FontCaps::AllPetiteCaps => &[b"pcap", b"c2pc"],
            FontCaps::Unicase => &[b"unic"],
            FontCaps::TitlingCaps => &[b"titl"],
        };
        caps.iter().copied().chain(extra).for_each(|tag| set(tag, 1));
        list.extend_from_slice(self.styles.font_variations(t.font_features));
        self.m.variation(&list)
    }

    /// font の大きさを num/den 倍にしたフォント（合字などの設定は同じ）
    pub(crate) fn font_scaled(&mut self, font: u16, num: u32, den: u32) -> u16 {
        let Some(f) = self.fonts.get(font as usize) else { return font };
        let mut spec = f.spec;
        spec.px = ((spec.px as u32 * num + den / 2) / den).max(1) as u16;
        self.font_of(spec).unwrap_or(font)
    }

    // spec の番号。種類が多すぎれば None
    fn font_of(&mut self, spec: FontSpec) -> Option<u16> {
        if let Some(i) = self.fonts.iter().position(|f| f.spec == spec) {
            return Some(i as u16);
        }
        if self.fonts.len() >= 4096 {
            return None;
        }
        let m = self.m.metrics(spec);
        self.fonts.push(Box::new(FontInfo {
            spec,
            asc: m.ascent.clamp(0, LIM),
            desc: m.descent.clamp(0, LIM),
            gap: m.line_gap.clamp(0, LIM),
            ascii: [UNSET; 128],
            shaped: self.m.shapes(spec),
        }));
        Some((self.fonts.len() - 1) as u16)
    }

    /// 縦中横にする字の設定の番号（しないなら 0）。font は字のフォント
    fn combine(&mut self, t: &TextStyle, font: u16) -> u16 {
        use engine::css::{TextCombine, WritingMode};
        let vertical = matches!(t.writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr) && self.styles.1 != Axes::Down;
        if t.text_combine == TextCombine::None || !vertical {
            return 0;
        }
        if let Some(i) = self.combined.iter().position(|c| c.0 == font) {
            return i as u16 + 1;
        }
        let Some(f) = self.fonts.get(font as usize) else { return 0 };
        let spec = FontSpec { letter: 0, word: 0, glyphs: Glyphs::Combined, ..f.spec };
        // 2〜4 字のときに使う、幅の狭い字の形（組み込みのフォントは持たない）
        let mut tags = [spec.features; 4];
        if spec.family != 0 {
            for (i, tag) in [b"hwid", b"twid", b"qwid"].into_iter().enumerate() {
                tags[i + 1] = self.features(t, Some(tag));
            }
        }
        self.combined.push((font, tags.map(|features| FontSpec { features, ..spec })));
        self.combined.len() as u16
    }

    /// 縦中横の並び s を描くフォント。combine は TextSt::combine
    pub(crate) fn combined_font(&mut self, combine: u16, s: &str) -> u16 {
        let Some(&(font, specs)) = self.combined.get((combine as usize).wrapping_sub(1)) else { return 0 };
        let em = specs[0].px as i32 * 64;
        let n = s.chars().count();
        let mut wide = |spec: FontSpec| self.m.run(FontSpec { glyphs: Glyphs::Along, turn: 0, ..spec }, s);
        // 入りきらない並びは、入りきる狭い字の形があれば使う。なければ描くときに縮める
        let spec = match specs.get(n.wrapping_sub(1)) {
            Some(&narrow) if n > 1 && narrow != specs[0] && wide(specs[0]) > em && wide(narrow) <= em => narrow,
            _ => specs[0],
        };
        self.font_of(spec).unwrap_or(font)
    }

    pub(crate) fn font(&mut self, t: &'a TextStyle) -> u16 {
        let key = (core::ptr::from_ref(t) as usize, self.styles.1);
        let at = key.0 / size_of::<TextStyle>() % self.font_memo.len();
        if let Some((k, font)) = self.font_memo[at]
            && k == key
        {
            return font;
        }
        let font = self.make_font(t);
        self.font_memo[at] = Some((key, font));
        font
    }

    fn make_font(&mut self, t: &TextStyle) -> u16 {
        let (glyphs, turn) = self.glyphs(t);
        let px = ((t.font_size.clamp(0, 1 << 20) as i64 * self.scale as i64 + 2048) >> 12).min(1000) as u16;
        let spec = FontSpec {
            mono: t.font_family != 0 && self.is_mono(t.font_family),
            bold: t.font_weight >= 600,
            italic: t.font_style != FontStyle::Normal,
            px,
            weight: t.font_weight.clamp(1, 1000),
            family: self.family(t.font_family),
            vary: if t.font_variations == 0 { 0 } else { self.m.variation(self.styles.font_variations(t.font_variations)) },
            features: self.features(t, None),
            synth: (t.font_synthesis_weight == FontSynthesis::Auto) as u8 | ((t.font_synthesis_style == FontSynthesis::Auto) as u8) << 1,
            glyphs,
            turn,
            letter: self.px(t.letter_spacing).clamp(-0x7000, 0x7000) as i16,
            word: self.px(t.word_spacing).clamp(-0x7000, 0x7000) as i16,
        };
        self.font_of(spec).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn adv(&mut self, font: u16, c: char) -> i32 {
        let Some(f) = self.fonts.get_mut(font as usize) else { return 0 };
        if (c as u32) < 128 {
            let v = f.ascii[c as usize];
            if v != UNSET {
                return v;
            }
            let a = self.m.advance(f.spec, c).clamp(0, LIM);
            f.ascii[c as usize] = a;
            a
        } else {
            self.m.advance(f.spec, c).clamp(0, LIM)
        }
    }

    /// 合字やカーニングのあるフォントか
    #[inline]
    pub(crate) fn shaped(&self, font: u16) -> bool {
        self.fonts.get(font as usize).is_some_and(|f| f.shaped)
    }

    /// text に入れた字の並び a..b の幅（合字とカーニングを入れる）
    pub(crate) fn run_width(&mut self, font: u16, a: u32, b: u32) -> i32 {
        let (Some(f), Some(s)) = (self.fonts.get(font as usize), self.out.text.get(a as usize..b as usize)) else { return 0 };
        self.m.run(f.spec, s).clamp(0, LIM)
    }

    pub(crate) fn str_width(&mut self, font: u16, s: &str) -> i32 {
        if let Some(f) = self.fonts.get(font as usize).filter(|f| f.shaped || f.spec.glyphs == Glyphs::Combined) {
            return self.m.width(f.spec, s).clamp(0, LIM);
        }
        if s.len() > 1
            && s.chars().any(text::complex)
            && let Some(f) = self.fonts.get(font as usize)
        {
            return self.m.width(f.spec, s).clamp(0, LIM);
        }
        let mut w = 0i32;
        for c in s.chars() {
            w = w.saturating_add(self.adv(font, c));
        }
        w
    }

    /// 要素の text-decoration から、子へ伝える飾りを作る
    pub(crate) fn deco_of(&self, st: Style<'a>) -> Deco {
        let fs = st.text.font_size;
        let em = |l: Len| match l {
            Len::Px(_) | Len::Percent(_) | Len::Calc(_) => self.styles.resolve(l, fs).map_or(DECO_AUTO, |v| self.px(v)),
            _ => DECO_AUTO,
        };
        let b = &st.boxs;
        (b.text_decoration_line | (b.text_decoration_style as u8) << 3, argb(b.text_decoration_color), [em(b.text_decoration_thickness), em(st.text.text_underline_offset)])
    }

    /// 要素のスタイルから、文字の描き方を作る。up は親から引き継ぐ基線のずれ
    pub(crate) fn tst(&mut self, st: Style<'a>, up: i32) -> TextSt {
        let t = st.text;
        let font = self.font(t);
        let (asc, desc, gap) = self.fonts.get(font as usize).map(|f| (f.asc, f.desc, f.gap)).unwrap_or((0, 0, 0));
        let size = self.px(t.font_size);
        let lh = match t.line_height {
            LineHeight::Normal => asc + desc + gap,
            LineHeight::Number(n) => ((size as i64 * n.clamp(0, 1 << 24) as i64) >> 16).min(LIM as i64) as i32,
            LineHeight::Length(v) => self.px(v).max(0),
        };
        let mut flags = match t.white_space_collapse {
            WhiteSpaceCollapse::Collapse => F_COLLAPSE,
            WhiteSpaceCollapse::Preserve => F_NL,
            WhiteSpaceCollapse::BreakSpaces => F_NL | F_BSP,
            WhiteSpaceCollapse::PreserveBreaks => F_COLLAPSE | F_NL,
            WhiteSpaceCollapse::PreserveSpaces => 0,
        };
        if t.text_wrap_mode == TextWrapMode::Wrap {
            flags |= F_WRAP;
        }
        match t.word_break {
            WordBreak::BreakAll => flags |= F_ANY,
            WordBreak::BreakWord => flags |= F_OVERFLOW | F_ANYWHERE,
            WordBreak::KeepAll => flags |= F_KEEP,
            WordBreak::Normal => {}
        }
        if t.overflow_wrap != OverflowWrap::Normal {
            flags |= F_OVERFLOW;
        }
        if t.overflow_wrap == OverflowWrap::Anywhere {
            flags |= F_ANYWHERE;
        }
        match t.font_caps {
            engine::css::FontCaps::SmallCaps | engine::css::FontCaps::PetiteCaps => flags |= F_SMCP,
            engine::css::FontCaps::AllSmallCaps | engine::css::FontCaps::AllPetiteCaps => flags |= F_SMCP | F_SMCP_ALL,
            _ => {}
        }
        match t.line_break {
            engine::css::LineBreak::Strict => flags |= F_STRICT,
            engine::css::LineBreak::Anywhere => flags |= F_ANY | F_ANYWHERE,
            _ => {}
        }
        match t.text_decoration_skip_ink {
            engine::css::SkipInk::None => {}
            engine::css::SkipInk::Auto => flags |= F_INK,
            engine::css::SkipInk::All => flags |= F_INK | F_INK_ALL,
        }
        if t.hyphens == engine::css::Hyphens::None {
            flags |= F_NOHY;
        }
        if t.visibility != Visibility::Visible {
            flags |= F_HIDDEN;
        }
        let shift = up + match st.boxs.vertical_align {
            VerticalAlign::Sub => -size / 5,
            VerticalAlign::Super => size / 3,
            VerticalAlign::Length(l) => self.len(l, lh).unwrap_or(0),
            _ => 0,
        };
        let tab = match t.tab_size {
            engine::css::TabSize::Spaces(n) => (n >> 16).clamp(0, 1000) as u32,
            engine::css::TabSize::Length(v) => (self.px(v) / self.adv(font, ' ').max(1)).clamp(0, 1000) as u32,
        };
        TextSt {
            shadow: t.text_shadow,
            tab,
            font,
            flags,
            deco: self.cur_deco.0,
            transform: t.text_transform,
            color: argb(t.text_fill.unwrap_or(t.color)),
            deco_color: self.cur_deco.1,
            deco_th: self.cur_deco.2[0],
            deco_off: self.cur_deco.2[1],
            trim: t.text_spacing_trim != engine::css::TextSpacingTrim::SpaceAll && !self.styles.1.vertical(),
            cut: false,
            dx: 0,
            orig: 0,
            lh,
            asc,
            desc,
            shift,
            size,
            link: self.cur_link,
            combine: self.combine(t, font),
        }
    }

    // ---- 出力 ----

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            e: self.out.entries.len() as u32,
            l: self.link_rects.len() as u32,
            a: self.abs.len() as u32,
            f: self.floats.len() as u32,
            r: self.inc.as_ref().map_or(0, |i| i.kids.len() as u32),
            c: self.clips.len() as u32,
            u: self.brk.as_deref().map_or(0, |b| b.len()),
        }
    }

    /// 並べ直すために、ここまでの出力の長さを覚える。終わったら release を呼ぶ
    pub(crate) fn snapshot(&mut self) -> Snap {
        let (undo, scrolls) = match self.inc.as_mut() {
            Some(i) => {
                i.snaps += 1;
                (i.undo.len(), i.scroll_undo.len())
            }
            None => (0, 0),
        };
        let over = self.inc.as_ref().map_or(incr::NO_OVER, |i| i.over());
        Snap { m: self.mark(), text: self.out.text.len(), links: self.link_nodes.len(), undo, scrolls, sources: self.out.sources.len(), over }
    }

    pub(crate) fn release(&mut self, _s: Snap) {
        if let Some(i) = self.inc.as_mut() {
            i.snaps -= 1;
            if i.snaps == 0 {
                i.undo.clear();
                i.scroll_undo.clear();
            }
        }
    }

    /// 子を、高さを変えて並べ直してよいか
    pub(crate) fn may_redo(&self) -> bool {
        self.work < self.budget
    }

    /// snapshot の時点まで出力を巻き戻す
    pub(crate) fn rewind(&mut self, s: &Snap) {
        if let Some(b) = self.brk.as_deref_mut() {
            b.rewind(s.m.u);
        }
        self.out.entries.truncate(s.m.e as usize);
        self.link_rects.truncate(s.m.l as usize);
        self.abs.truncate(s.m.a as usize);
        self.floats.truncate(s.m.f as usize);
        self.clips.truncate(s.m.c as usize);
        self.out.text.truncate(s.text);
        self.out.sources.truncate(s.sources);
        if let Some(last) = self.out.sources.last_mut() {
            last.len = last.len.min((s.text as u32).saturating_sub(last.out));
        }
        self.src_next = NONE;
        self.link_nodes.truncate(s.links);
        if let Some(i) = self.inc.as_mut() {
            i.rewind(s.m.r as usize, s.undo, s.scrolls);
            i.set_over(s.over);
        }
    }

    /// from から to までに出したものを動かす
    pub(crate) fn shift(&mut self, from: Mark, to: Mark, dx: i32, dy: i32) {
        if dy != 0 && let Some(b) = self.brk.as_deref_mut() {
            b.shift(from.u, to.u, dy);
        }
        let (dx, dy) = (px_of(dx), px_of(dy));
        if dx == 0 && dy == 0 {
            return;
        }
        let n = self.out.entries.len();
        for e in &mut self.out.entries[(from.e as usize).min(n)..(to.e as usize).min(n)] {
            if matches!(e.item, Item::Body | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. }) {
                continue;
            }
            e.top = e.top.saturating_add(dy);
            e.bottom = e.bottom.saturating_add(dy);
            match &mut e.item {
                Item::Rect { rect, .. }
                | Item::Underline { rect, .. }
                | Item::RRect { rect, .. }
                | Item::RBorder { rect, .. }
                | Item::PushRound { rect, .. }
                | Item::PushText { rect, .. }
                | Item::PushOpacity { rect, .. }
                | Item::Masked { rect, .. }
                | Item::BoxShadow { rect, .. }
                | Item::Repeat { rect, .. }
                | Item::Backdrop { rect, .. }
                | Item::Field { rect, .. }
                | Item::Image { rect, .. }
                | Item::Mask { rect, .. }
                | Item::Gradient { rect, .. }
                | Item::PushClip { rect } => {
                    rect.x = rect.x.saturating_add(dx);
                    rect.y = rect.y.saturating_add(dy);
                }
                Item::Text { x, y, .. } | Item::TextShadow { x, y, .. } => {
                    *x = x.saturating_add(dx);
                    *y = y.saturating_add(dy);
                }
                Item::ImageSize { .. } | Item::PopClip | Item::MaskLayer { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => {}
            }
        }
        let n = self.link_rects.len();
        for (_, r) in &mut self.link_rects[(from.l as usize).min(n)..(to.l as usize).min(n)] {
            r.x = r.x.saturating_add(dx);
            r.y = r.y.saturating_add(dy);
        }
        let n = self.abs.len();
        for a in &mut self.abs[(from.a as usize).min(n)..(to.a as usize).min(n)] {
            a.x = cl(a.x.saturating_add(dx.saturating_mul(64)));
            a.y = cl(a.y.saturating_add(dy.saturating_mul(64)));
        }
        let n = self.floats.len();
        for f in &mut self.floats[(from.f as usize).min(n)..(to.f as usize).min(n)] {
            let (dx, dy) = (dx.saturating_mul(64), dy.saturating_mul(64));
            f.x0 = cl(f.x0.saturating_add(dx));
            f.x1 = cl(f.x1.saturating_add(dx));
            f.y0 = cl(f.y0.saturating_add(dy));
            f.y1 = cl(f.y1.saturating_add(dy));
        }
        let n = self.clips.len();
        for (_, _, r) in &mut self.clips[(from.c as usize).min(n)..(to.c as usize).min(n)] {
            r.x = r.x.saturating_add(dx);
            r.y = r.y.saturating_add(dy);
        }
        if let Some(i) = self.inc.as_mut() {
            i.shift(from.r as usize, to.r as usize, dx, dy);
        }
    }

    /// px_rect と同じだが、幅や高さが 0 のままのこともある
    fn exact_rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        let (x0, y0) = (px_of(x), px_of(y));
        Rect { x: x0, y: y0, w: px_of(x.saturating_add(w)) - x0, h: px_of(y.saturating_add(h)) - y0 }
    }

    fn px_rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        let (x0, y0) = (px_of(x), px_of(y));
        let x1 = px_of(x.saturating_add(w)).max(x0 + 1);
        let y1 = px_of(y.saturating_add(h)).max(y0 + 1);
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    pub(crate) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if color >> 24 == 0 || w <= 0 || h <= 0 || self.mute != 0 {
            return;
        }
        let rect = Self::px_rect(x, y, w, h);
        self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Rect { rect, color } });
    }

    /// すでに text に入れた文字を描く。top と bottom は行の範囲
    pub(crate) fn text_item(&mut self, x: i32, base: i32, font: u16, color: u32, start: u32, len: u32, top: i32, bottom: i32) {
        if self.mute != 0 || len == 0 {
            return;
        }
        let Some(f) = self.fonts.get(font as usize) else { return };
        self.out.entries.push(Entry {
            top: px_of(top),
            bottom: px_of(bottom).max(px_of(top) + 1),
            item: Item::Text { x: px_of(x), y: px_of(base), font: f.spec, color, start, len },
        });
    }

    /// text の out から len byte に足した字の出どころを残す。字は c（元の字が UTF-16 で n16 個）
    #[inline]
    pub(crate) fn note_src(&mut self, out: u32, len: u32, n16: u32, c: char) {
        let (node, src) = self.src;
        if node == NONE {
            return;
        }
        match self.out.sources.last_mut() {
            Some(s) if s.node == node && s.out + s.len == out && self.src_next == src => s.len += len,
            _ => self.out.sources.push(Source { out, len, node, src }),
        }
        // 字の長さが変わった（大文字にしたなど）ときは、その後ろを続けない
        self.src_next = if c.len_utf16() as u32 == n16 { src + n16 } else { NONE };
    }

    /// 字の影（先頭がいちばん手前なので、後ろから描く）
    pub(crate) fn text_shadows(&mut self, x: i32, base: i32, t: &TextSt, start: u32, len: u32) {
        if t.shadow == 0 || self.mute != 0 || len == 0 {
            return;
        }
        let Some(font) = self.fonts.get(t.font as usize).map(|f| f.spec) else { return };
        for s in self.styles.0.shadows(t.shadow).iter().rev() {
            let color = if s.current { t.color } else { argb(s.color) };
            if color >> 24 == 0 {
                continue;
            }
            let at = |l: Len| self.len(l, 0).unwrap_or(0);
            // ずれは画面の向き
            let (dx, dy) = Turn::between(Axes::Down, self.styles.1).way((at(s.offset[0]), at(s.offset[1])));
            let (x, y) = (px_of(x + dx), px_of(base + dy));
            let blur = (at(s.blur).max(0) * RADIUS_UNIT / 64) as u32;
            let m = (blur as i32 * 3 / 2 + RADIUS_UNIT - 1) / RADIUS_UNIT + 1;
            let px = font.px.max(12) as i32;
            self.out.entries.push(Entry { top: y - px * 3 / 2 - m, bottom: y + px * 3 / 4 + m, item: Item::TextShadow { x, y, font, color, start, len, blur } });
        }
    }

    /// 文字列を足して描く
    pub(crate) fn text_str(&mut self, x: i32, base: i32, t: &TextSt, s: &str) {
        let start = self.out.text.len() as u32;
        self.out.text.push_str(s);
        self.text_shadows(x, base, t, start, s.len() as u32);
        self.text_item(x, base, t.font, t.color, start, s.len() as u32, base - t.asc, base + t.desc);
    }

    /// 画像を rect（1/64 画素）に描く
    pub(crate) fn picture(&mut self, src: alloc::borrow::Cow<'a, str>, x: i32, y: i32, w: i32, h: i32, pixelated: bool) {
        if self.mute != 0 || w <= 0 || h <= 0 || src.is_empty() {
            return;
        }
        let id = self.name_id(src);
        self.place_image(id, x, y, w, h, pixelated);
    }

    pub(crate) fn place_image(&mut self, image: u32, x: i32, y: i32, w: i32, h: i32, pixelated: bool) {
        let rect = Self::px_rect(x, y, w, h);
        self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Image { rect, image, pixelated } });
    }

    /// リンクを作る。番号は要素の番号
    pub(crate) fn new_link(&mut self, node: NodeId) -> u32 {
        let n = node.index() as u32;
        self.link_nodes.push(n);
        n
    }

    pub(crate) fn link_rect(&mut self, link: u32, x: i32, y: i32, w: i32, h: i32) {
        if link == NONE || self.mute != 0 || w <= 0 || h <= 0 {
            return;
        }
        self.link_rects.push((link, Self::px_rect(x, y, w, h)));
    }
}

fn over_white(c: Color) -> u32 {
    let (r, g, b, a) = c.rgba();
    let mix = |v: u8| (v as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255;
    0xFF00_0000 | mix(r) << 16 | mix(g) << 8 | mix(b)
}
