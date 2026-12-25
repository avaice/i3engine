// 宣言の解釈: プロパティ名を引き、値を検査して、個別のプロパティの宣言（Decl）にする

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::complex::Cx;
use super::math::{Math, Type};
use super::props_gen::{PROP_COUNT, PROP_OF_ATOM, PROPS, Prop, SHORTHANDS, Shorthand};
use super::style::{self as st, Arena, Axes};
use super::syntax::{Texts, next, skip_ws, trim};
use super::token::{Tk, Tokens};
use super::value::{ONE, self, CalcOp, ColorValue, Dim, PX, Units, fx, lower_atom};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

/// 揃えの値に safe が付いていた印（キーワードは下 8 bit）
pub(crate) const SAFE_BIT: i32 = 0x100;
/// last baseline の印
pub(crate) const LAST_BIT: i32 = 0x200;
/// unsafe を付けた揃えの印
pub(crate) const UNSAFE_BIT: i32 = 0x400;

/// 値の種類
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Vk {
    /// initial / inherit / unset / revert / revert-layer（v が WIDE_*）
    Wide,
    /// キーワード（v がプロパティごとの番号）
    Kw,
    /// 長さ（v が 1/64 px）。角の半径では x が縦の半径
    Px,
    /// 相対単位の長さ（v が倍率 16.16、aux が単位）
    Rel,
    /// 割合（v。1% = 65536）
    Pct,
    /// 数（v が 16.16）
    Num,
    /// 整数、またはビットの組
    Int,
    /// 色（x が RGBA）
    Color,
    CurrentColor,
    /// 計算時に解釈する値（x が文字列の番号）
    Raw,
    /// var() を含む値（x が文字列の番号、v が解釈に使うプロパティの番号）
    Pending,
    /// カスタムプロパティ（x が名前の番号、v が値の文字列の番号）
    Custom,
}

pub(crate) const WIDE_INITIAL: i32 = 0;
pub(crate) const WIDE_INHERIT: i32 = 1;
pub(crate) const WIDE_UNSET: i32 = 2;
pub(crate) const WIDE_REVERT: i32 = 3;
pub(crate) const WIDE_REVERT_LAYER: i32 = 4;

// 長さを取るプロパティのキーワード
pub(crate) const L_AUTO: i32 = 0;
pub(crate) const L_NONE: i32 = 1;
pub(crate) const L_NORMAL: i32 = 2;
pub(crate) const L_CONTENT: i32 = 3;
pub(crate) const L_MIN_CONTENT: i32 = 4;
pub(crate) const L_MAX_CONTENT: i32 = 5;
pub(crate) const L_FIT_CONTENT: i32 = 6;
pub(crate) const L_STRETCH: i32 = 7;

pub(crate) const PROP_CUSTOM: u16 = u16::MAX;
/// margin-inline-start など、書く向きで辺が決まる宣言の prop につける印（横書きで左から右へ書くときの番号に足す）
pub(crate) const LOGICAL: u16 = 0x4000;

/// margin-inline・block-size・border-start-end-radius のように、書く向きで辺や縦横が決まる名前か
pub(crate) fn sided(name: &str) -> bool {
    let part = |s: &str| name.as_bytes().windows(s.len()).any(|w| w.eq_ignore_ascii_case(s.as_bytes()));
    !name.starts_with("--") && ["-inline", "-block", "inline-size", "block-size", "border-start-", "border-end-"].iter().any(|s| part(s))
}

/// 書く向き（writing-mode と direction）
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Flow {
    pub axes: Axes,
    pub rtl: bool,
}

// 上・右・下・左の順に番号が続くもの
const TOPS: [Prop; 6] = [Prop::MarginTop, Prop::PaddingTop, Prop::Top, Prop::BorderTopWidth, Prop::BorderTopStyle, Prop::BorderTopColor];
// 横と縦の組
const PAIRS: [(Prop, Prop); 5] = [
    (Prop::Width, Prop::Height),
    (Prop::MinWidth, Prop::MinHeight),
    (Prop::MaxWidth, Prop::MaxHeight),
    (Prop::OverflowX, Prop::OverflowY),
    (Prop::ContainIntrinsicWidth, Prop::ContainIntrinsicHeight),
];

impl Flow {
    /// 横書きで左から右へ書くときか（論理の名前と画面の名前が、そのまま対応する）
    pub fn plain(self) -> bool {
        self == Flow::default()
    }

    pub fn code(self) -> u8 {
        (self.axes as u8) << 1 | self.rtl as u8
    }

    pub fn from_code(code: u8) -> Flow {
        let axes = [Axes::Down, Axes::Left, Axes::Right, Axes::RightUp][(code >> 1 & 3) as usize];
        Flow { axes, rtl: code & 1 != 0 }
    }

    // 論理の辺（上 = block-start、左 = inline-start）が、画面のどの辺か
    fn sides(self) -> [usize; 4] {
        let [top, right, bottom, left] = self.axes.sides();
        if self.rtl { [top, left, bottom, right] } else { [top, right, bottom, left] }
    }

    /// 横書きで左から右へ書くときの番号 prop が指すものの、この向きでの番号。向きによらなければ None
    pub fn physical(self, prop: u16) -> Option<u16> {
        let sides = self.sides();
        for first in TOPS.map(|p| p as u16) {
            if (first..first + 4).contains(&prop) {
                return Some(first + sides[(prop - first) as usize] as u16);
            }
        }
        let first = Prop::BorderTopLeftRadius as u16;
        if (first..first + 4).contains(&prop) {
            // 左上・右上・右下・左下の角を、両隣の辺で決める
            let i = (prop - first) as usize;
            let (a, b) = (sides[[0, 0, 2, 2][i]], sides[[3, 1, 1, 3][i]]);
            let corner = [(0, 3), (0, 1), (2, 1), (2, 3)].iter().position(|&c| c == (a, b) || c == (b, a))?;
            return Some(first + corner as u16);
        }
        PAIRS.iter().map(|&(x, y)| (x as u16, y as u16)).find_map(|(x, y)| match prop {
            p if p == x => Some(if self.axes.vertical() { y } else { x }),
            p if p == y => Some(if self.axes.vertical() { x } else { y }),
            _ => None,
        })
    }

    pub fn knows(self, prop: u16) -> bool {
        self.physical(prop).is_some()
    }
}

/// 個別のプロパティ 1 つの宣言
#[derive(Clone, Copy, Debug)]
pub(crate) struct Decl {
    pub prop: u16,
    pub kind: Vk,
    pub aux: u8,
    pub v: i32,
    pub x: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Val {
    kind: Vk,
    aux: u8,
    v: i32,
    x: u32,
}

impl Val {
    fn kw(v: i32) -> Val {
        Val { kind: Vk::Kw, aux: 0, v, x: 0 }
    }
    fn px(v: i32) -> Val {
        Val { kind: Vk::Px, aux: 0, v, x: 0 }
    }
    pub(super) fn int(v: i32) -> Val {
        Val { kind: Vk::Int, aux: 0, v, x: 0 }
    }
    fn num(v: i32) -> Val {
        Val { kind: Vk::Num, aux: 0, v, x: 0 }
    }
    fn pct(v: i32) -> Val {
        Val { kind: Vk::Pct, aux: 0, v, x: 0 }
    }
    fn raw(x: u32) -> Val {
        Val { kind: Vk::Raw, aux: 0, v: 0, x }
    }
    fn color(c: ColorValue) -> Val {
        match c {
            ColorValue::Rgba(c) => Val { kind: Vk::Color, aux: 0, v: 0, x: c.0 },
            ColorValue::Current | ColorValue::Deferred => Val { kind: Vk::CurrentColor, aux: 0, v: 0, x: 0 },
        }
    }
}

/// カスタムプロパティの名前に番号をつける
pub(crate) trait Names {
    fn custom(&mut self, name: &str) -> u32;
}

/// 解釈できなかった宣言の集計
#[derive(Default)]
pub struct Unsupported {
    /// 知らないプロパティ名 → 出てきた回数
    pub properties: BTreeMap<String, u32>,
    /// 知っているプロパティで、値を解釈できなかったもの → 回数
    pub values: BTreeMap<&'static str, u32>,
    /// 解釈できなかった値の例（プロパティ名, 値）。100 個まで
    pub samples: Vec<(&'static str, String)>,
}

// 長さの受け付け方
const AUTO: u32 = 1;
const NONE: u32 = 2;
const PCT: u32 = 4;
const NEG: u32 = 8;
const NORMAL: u32 = 16;
const SIZES: u32 = 32; // min-content / max-content / fit-content
const CONTENT: u32 = 64;

const SIDES: [[Prop; 4]; 6] = [
    [Prop::MarginTop, Prop::MarginRight, Prop::MarginBottom, Prop::MarginLeft],
    [Prop::PaddingTop, Prop::PaddingRight, Prop::PaddingBottom, Prop::PaddingLeft],
    [Prop::Top, Prop::Right, Prop::Bottom, Prop::Left],
    [Prop::BorderTopWidth, Prop::BorderRightWidth, Prop::BorderBottomWidth, Prop::BorderLeftWidth],
    [Prop::BorderTopStyle, Prop::BorderRightStyle, Prop::BorderBottomStyle, Prop::BorderLeftStyle],
    [Prop::BorderTopColor, Prop::BorderRightColor, Prop::BorderBottomColor, Prop::BorderLeftColor],
];
const CORNERS: [Prop; 4] = [
    Prop::BorderTopLeftRadius,
    Prop::BorderTopRightRadius,
    Prop::BorderBottomRightRadius,
    Prop::BorderBottomLeftRadius,
];

/// まとめて指定するプロパティが設定する個別のプロパティ
pub(crate) fn longhands(sh: Shorthand, out: &mut Vec<Prop>) {
    use Prop::*;
    let side = |i: usize| [SIDES[3][i], SIDES[4][i], SIDES[5][i]];
    let list: &[Prop] = match sh {
        Shorthand::Margin => &SIDES[0],
        Shorthand::Padding => &SIDES[1],
        Shorthand::Inset => &SIDES[2],
        Shorthand::BorderWidth => &SIDES[3],
        Shorthand::BorderStyle => &SIDES[4],
        Shorthand::BorderColor => &SIDES[5],
        Shorthand::Border => {
            out.extend(SIDES[3].iter().chain(&SIDES[4]).chain(&SIDES[5]));
            return;
        }
        Shorthand::BorderTop => return out.extend(side(0)),
        Shorthand::BorderRight => return out.extend(side(1)),
        Shorthand::BorderBottom => return out.extend(side(2)),
        Shorthand::BorderLeft => return out.extend(side(3)),
        Shorthand::BorderInline => return out.extend(side(3).into_iter().chain(side(1))),
        Shorthand::BorderBlock => return out.extend(side(0).into_iter().chain(side(2))),
        Shorthand::BorderInlineWidth => &[BorderLeftWidth, BorderRightWidth],
        Shorthand::BorderBlockWidth => &[BorderTopWidth, BorderBottomWidth],
        Shorthand::BorderInlineStyle => &[BorderLeftStyle, BorderRightStyle],
        Shorthand::BorderBlockStyle => &[BorderTopStyle, BorderBottomStyle],
        Shorthand::BorderInlineColor => &[BorderLeftColor, BorderRightColor],
        Shorthand::BorderBlockColor => &[BorderTopColor, BorderBottomColor],
        Shorthand::BorderRadius => &CORNERS,
        Shorthand::Outline => &[OutlineWidth, OutlineStyle, OutlineColor],
        Shorthand::BorderImage => &[BorderImageSource, BorderImageSlice, BorderImageWidth, BorderImageOutset, BorderImageRepeat],
        Shorthand::Background => {
            &[
                BackgroundColor,
                BackgroundImage,
                BackgroundPositionX,
                BackgroundPositionY,
                BackgroundSize,
                BackgroundRepeat,
                BackgroundOrigin,
                BackgroundClip,
                BackgroundAttachment,
            ]
        }
        Shorthand::BackgroundPosition => &[BackgroundPositionX, BackgroundPositionY],
        Shorthand::Mask => &[MaskImage, MaskPosition, MaskSize, MaskRepeat, MaskOrigin, MaskClip, MaskComposite],
        Shorthand::FontSynthesis => &[FontSynthesisWeight, FontSynthesisStyle],
        Shorthand::LineClamp | Shorthand::WebkitLineClamp => &[MaxLines, BlockEllipsis, Continue],
        Shorthand::WhiteSpace => &[WhiteSpaceCollapse, TextWrapMode],
        Shorthand::TextWrap => &[TextWrapMode, TextWrapStyle],
        Shorthand::Container => &[ContainerType, ContainerName],
        Shorthand::Animation => &[
            AnimationName, AnimationDuration, AnimationTimingFunction, AnimationDelay, AnimationIterationCount, AnimationDirection,
            AnimationFillMode, AnimationPlayState, AnimationTimeline, AnimationRangeStart, AnimationRangeEnd,
        ],
        Shorthand::AnimationRange => &[AnimationRangeStart, AnimationRangeEnd],
        Shorthand::Transition => {
            &[TransitionProperty, TransitionDuration, TransitionTimingFunction, TransitionDelay, TransitionBehavior]
        }
        Shorthand::Font => &[
            FontStyle, FontWeight, FontSize, LineHeight, FontFamily, FontVariationSettings, FontFeatureSettings, FontKerning, FontVariantLigatures,
            FontVariantNumeric, FontVariantCaps,
        ],
        Shorthand::FontVariant => &[FontVariantLigatures, FontVariantNumeric, FontVariantCaps],
        Shorthand::Flex => &[FlexGrow, FlexShrink, FlexBasis],
        Shorthand::FlexFlow => &[FlexDirection, FlexWrap],
        Shorthand::Gap => &[RowGap, ColumnGap],
        Shorthand::ContainIntrinsicSize => &[ContainIntrinsicWidth, ContainIntrinsicHeight],
        Shorthand::Columns => &[ColumnWidth, ColumnCount],
        Shorthand::ColumnRule => &[ColumnRuleWidth, ColumnRuleStyle, ColumnRuleColor],
        Shorthand::GridTemplate => &[GridTemplateRows, GridTemplateColumns, GridTemplateAreas],
        Shorthand::Grid => {
            &[GridTemplateRows, GridTemplateColumns, GridTemplateAreas, GridAutoRows, GridAutoColumns, GridAutoFlow]
        }
        Shorthand::GridLanes => &[GridTemplateRows, GridTemplateColumns, GridTemplateAreas, GridLanesDirection],
        Shorthand::GridRow => &[GridRowStart, GridRowEnd],
        Shorthand::GridColumn => &[GridColumnStart, GridColumnEnd],
        Shorthand::GridArea => &[GridRowStart, GridColumnStart, GridRowEnd, GridColumnEnd],
        Shorthand::PlaceContent => &[AlignContent, JustifyContent],
        Shorthand::PlaceItems => &[AlignItems, JustifyItems],
        Shorthand::PlaceSelf => &[AlignSelf, JustifySelf],
        Shorthand::Overflow => &[OverflowX, OverflowY],
        Shorthand::TextDecoration => &[TextDecorationLine, TextDecorationStyle, TextDecorationColor, TextDecorationThickness],
        Shorthand::ListStyle => &[ListStyleType, ListStylePosition, ListStyleImage],
        Shorthand::BorderSpacing => &[BorderSpacingX, BorderSpacingY],
        Shorthand::MarginInline => &[MarginLeft, MarginRight],
        Shorthand::MarginBlock => &[MarginTop, MarginBottom],
        Shorthand::PaddingInline => &[PaddingLeft, PaddingRight],
        Shorthand::PaddingBlock => &[PaddingTop, PaddingBottom],
        Shorthand::InsetInline => &[Left, Right],
        Shorthand::InsetBlock => &[Top, Bottom],
        Shorthand::All => {
            out.extend(PROPS.iter().filter(|p| **p != Direction));
            return;
        }
    };
    out.extend_from_slice(list);
}

/// プロパティ名から番号を引く。0 は知らない名前
pub(crate) fn property_code(name: &str) -> u16 {
    PROP_OF_ATOM.get(lower_atom(name).as_u32() as usize).copied().unwrap_or(0)
}

pub(crate) struct DeclParser<'a, N: Names> {
    pub src: &'a str,
    pub tk: &'a Tokens,
    pub texts: &'a mut Texts,
    /// この Texts の番号につける印
    pub tag: u32,
    pub out: &'a mut Vec<Decl>,
    /// 書式の検査に使う置き場
    pub scratch: &'a mut Arena,
    pub ops: &'a mut Vec<CalcOp>,
    pub names: &'a mut N,
    pub unsupported: Option<&'a mut Unsupported>,
    /// quirks モードの文書の宣言か
    pub quirks: bool,
}

/// text-align: match-parent（計算時に親を見て決める）
pub(crate) const TA_MATCH: i32 = 100;

/// Quirks Mode Standard の、単位のない長さと # のない色を受け付けるプロパティ
static QUIRKY: [&str; 39] = [
    "background-color", "border-color", "border-top-color", "border-right-color", "border-bottom-color", "border-left-color",
    "color", "border-spacing", "border-top-width", "border-right-width", "border-bottom-width", "border-left-width",
    "border-width", "bottom", "font-size", "height", "left", "letter-spacing", "margin", "margin-right", "margin-left",
    "margin-top", "margin-bottom", "max-height", "max-width", "min-height", "min-width", "padding", "padding-top",
    "padding-bottom", "padding-left", "padding-right", "right", "text-indent", "top", "vertical-align", "width",
    "word-spacing", "clip",
];

type Parts = ([(usize, usize); 12], usize);

impl<'a, N: Names> DeclParser<'a, N> {
    fn text(&self, i: usize) -> &'a str {
        let tk: &'a Tokens = self.tk;
        tk.text(self.src, &tk.toks[i])
    }

    fn atom(&self, i: usize) -> Atom {
        lower_atom(self.text(i))
    }

    pub(super) fn push(&mut self, prop: Prop, v: Val) {
        self.out.push(Decl { prop: prop as u16, kind: v.kind, aux: v.aux, v: v.v, x: v.x });
    }

    // 値の文字列を保存する
    fn save(&mut self, lo: usize, hi: usize) -> u32 {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let s =
            if lo < hi { self.src.get(toks[lo].start as usize..toks[hi - 1].end as usize).unwrap_or("") } else { "" };
        self.texts.add(s) | self.tag
    }

    pub(super) fn cx(&mut self) -> Cx<'_> {
        self.scratch.clear();
        Cx { src: self.src, tk: self.tk, units: &Units::DEFAULT, current: None, arena: self.scratch, ops: self.ops }
    }

    // 空白で区切られた構成要素に分ける（多すぎれば None）
    fn parts(&self, lo: usize, hi: usize) -> Option<Parts> {
        let toks = &self.tk.toks;
        let mut out = ([(0, 0); 12], 0);
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            let end = next(toks, i, hi);
            if out.1 >= out.0.len() {
                return None;
            }
            out.0[out.1] = (i, end);
            out.1 += 1;
            i = skip_ws(toks, end, hi);
        }
        Some(out)
    }

    fn single(&self, lo: usize, hi: usize) -> Option<usize> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        (lo < hi && next(&self.tk.toks, lo, hi) == hi).then_some(lo)
    }

    fn ident(&self, lo: usize, hi: usize) -> Option<Atom> {
        let i = self.single(lo, hi)?;
        (self.tk.toks[i].kind == Tk::Ident).then(|| self.atom(i))
    }

    fn keyword(&self, table: &[(Atom, u8)], lo: usize, hi: usize) -> Option<Val> {
        let a = self.ident(lo, hi)?;
        if a == Atom::EMPTY {
            return None;
        }
        table.iter().find(|e| e.0 == a).map(|e| Val::kw(e.1 as i32))
    }

    fn color(&mut self, lo: usize, hi: usize) -> Option<Val> {
        match value::parse_color(self.src, self.tk, lo, hi) {
            Some(ColorValue::Deferred) => return Some(Val::raw(self.save(lo, hi))),
            Some(c) => return Some(Val::color(c)),
            None => {}
        }
        if !self.quirks {
            return None;
        }
        // hashless hex color quirk
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        let first = self.tk.toks.get(lo)?;
        let s = self.src.get(first.start as usize..self.tk.toks[hi.checked_sub(1)?].end as usize)?;
        let ident = first.kind == Tk::Ident;
        // 数字で始まるものは、前に 0 を補って 6 桁とみなす
        if s.len() > 6 || ident && !matches!(s.len(), 3 | 6) || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(s, 16).ok()?;
        let n = if ident && s.len() == 3 { (n >> 8) * 0x11_0000 | (n >> 4 & 15) * 0x1100 | (n & 15) * 0x11 } else { n };
        Some(Val::color(value::ColorValue::Rgba(crate::css::Color(n << 8 | 0xFF))))
    }

    fn length(&mut self, lo: usize, hi: usize, flags: u32) -> Option<Val> {
        let i = self.single(lo, hi)?;
        let t = self.tk.toks[i];
        match t.kind {
            Tk::Ident => {
                let (flag, v) = match self.atom(i) {
                    k::AUTO => (AUTO, L_AUTO),
                    k::NONE => (NONE, L_NONE),
                    k::NORMAL => (NORMAL, L_NORMAL),
                    k::CONTENT => (CONTENT, L_CONTENT),
                    k::MIN_CONTENT | k::_WEBKIT_MIN_CONTENT | k::_MOZ_MIN_CONTENT => (SIZES, L_MIN_CONTENT),
                    k::MAX_CONTENT | k::_WEBKIT_MAX_CONTENT | k::_MOZ_MAX_CONTENT => (SIZES, L_MAX_CONTENT),
                    k::FIT_CONTENT | k::_WEBKIT_FIT_CONTENT | k::_MOZ_FIT_CONTENT => (SIZES, L_FIT_CONTENT),
                    k::STRETCH => (SIZES, L_STRETCH),
                    _ if self.text(i).eq_ignore_ascii_case("-webkit-fill-available") || self.text(i).eq_ignore_ascii_case("-moz-available") => {
                        (SIZES, L_STRETCH)
                    }
                    _ => return None,
                };
                (flags & flag != 0).then_some(Val::kw(v))
            }
            Tk::Number if t.val() == 0 => Some(Val::px(0)),
            // unitless length quirk
            Tk::Number if self.quirks && (t.val() > 0 || flags & NEG != 0) => match value::dimension(t.val(), "px")? {
                Dim::Px(v) => Some(Val::px(v)),
                _ => None,
            },
            Tk::Percentage if flags & PCT != 0 => {
                let v = fx(t.val());
                (v >= 0 || flags & NEG != 0).then_some(Val::pct(v))
            }
            Tk::Dimension => {
                let neg = t.val() < 0;
                if neg && flags & NEG == 0 {
                    return None;
                }
                match value::dimension(t.val(), self.tk.unit(self.src, &t))? {
                    Dim::Px(v) => Some(Val::px(v)),
                    Dim::Rel(u, v) => Some(Val { kind: Vk::Rel, aux: u as u8, v, x: 0 }),
                    _ => None,
                }
            }
            Tk::Function => {
                // calc() など。書式と型を確かめて、計算時に解釈する
                if lower_atom(self.text(i)) == k::FIT_CONTENT && flags & SIZES != 0 {
                    self.cx().size(i, hi)?;
                    return Some(Val::raw(self.save(lo, hi)));
                }
                let len = self.cx().length(i, hi)?;
                if flags & PCT == 0 && !matches!(len, value::Len::Px(_)) {
                    return None;
                }
                Some(Val::raw(self.save(lo, hi)))
            }
            _ => None,
        }
    }

    fn number(&mut self, lo: usize, hi: usize, min: i32) -> Option<Val> {
        let i = self.single(lo, hi)?;
        let t = self.tk.toks[i];
        match t.kind {
            Tk::Number => (fx(t.val()) >= min).then_some(Val::num(fx(t.val()))),
            Tk::Function => {
                self.cx().number(i, hi)?;
                Some(Val::raw(self.save(lo, hi)))
            }
            _ => None,
        }
    }

    fn integer(&mut self, lo: usize, hi: usize) -> Option<Val> {
        let i = self.single(lo, hi)?;
        let t = self.tk.toks[i];
        match t.kind {
            Tk::Number => t.is_int().then(|| Val::int(value::clamp_i32(t.val() >> 16))),
            Tk::Function => {
                self.cx().integer(i, hi)?;
                Some(Val::raw(self.save(lo, hi)))
            }
            _ => None,
        }
    }

    fn line_width(&mut self, lo: usize, hi: usize) -> Option<Val> {
        match self.ident(lo, hi) {
            Some(k::THIN) => Some(Val::px(PX)),
            Some(k::MEDIUM) => Some(Val::px(3 * PX)),
            Some(k::THICK) => Some(Val::px(5 * PX)),
            Some(_) => None,
            None => self.length(lo, hi, 0),
        }
    }

    // 検査してから、文字列のまま持つ
    fn raw(&mut self, ok: bool, lo: usize, hi: usize) -> Option<Val> {
        ok.then(|| Val::raw(self.save(lo, hi)))
    }

    fn font_size(&mut self, lo: usize, hi: usize) -> Option<Val> {
        static SIZES_KW: [(Atom, u8); 9] = [
            (k::XX_SMALL, 0),
            (k::X_SMALL, 1),
            (k::SMALL, 2),
            (k::MEDIUM, 3),
            (k::LARGE, 4),
            (k::X_LARGE, 5),
            (k::XX_LARGE, 6),
            (k::XXX_LARGE, 7),
            (k::_WEBKIT_XXX_LARGE, 7),
        ];
        match self.ident(lo, hi) {
            Some(k::LARGER) => Some(Val::kw(8)),
            Some(k::SMALLER) => Some(Val::kw(9)),
            Some(_) => self.keyword(&SIZES_KW, lo, hi),
            None => self.length(lo, hi, PCT),
        }
    }

    fn font_weight(&mut self, lo: usize, hi: usize) -> Option<Val> {
        match self.ident(lo, hi) {
            Some(k::NORMAL) => Some(Val::int(400)),
            Some(k::BOLD) => Some(Val::int(700)),
            Some(k::BOLDER) => Some(Val::kw(0)),
            Some(k::LIGHTER) => Some(Val::kw(1)),
            Some(_) => None,
            None => {
                let v = self.number(lo, hi, 1)?;
                (v.kind == Vk::Num && v.v <= 1000 << 16).then(|| Val::int(v.v >> 16))
            }
        }
    }

    fn line_height(&mut self, lo: usize, hi: usize) -> Option<Val> {
        if self.ident(lo, hi) == Some(k::NORMAL) {
            return Some(Val::kw(L_NORMAL));
        }
        let i = self.single(lo, hi)?;
        if self.tk.toks[i].kind == Tk::Number {
            return self.number(lo, hi, 0);
        }
        self.length(lo, hi, PCT)
    }

    /// 個別のプロパティの値
    fn longhand(&mut self, prop: Prop, lo: usize, hi: usize) -> Option<Val> {
        use Prop::*;
        match prop {
            OutlineColor if matches!(self.ident(lo, hi), Some(k::AUTO | k::INVERT)) => Some(Val::color(ColorValue::Current)),
            Color | BackgroundColor | OutlineColor | TextDecorationColor | WebkitTextFillColor | StopColor | BorderTopColor | BorderRightColor | BorderBottomColor
            | BorderLeftColor => self.color(lo, hi),
            Fill | Stroke => {
                if self.ident(lo, hi) == Some(k::NONE) {
                    return Some(Val::kw(0));
                }
                if self.tk.toks.get(skip_ws(&self.tk.toks, lo, hi)).is_some_and(|t| t.kind == Tk::Url || t.kind == Tk::Function)
                    && self.cx().svg_url(lo, hi).is_some()
                {
                    return self.raw(true, lo, hi);
                }
                self.color(lo, hi)
            }
            StrokeLinecap => self.keyword(st::StrokeLinecap::TABLE, lo, hi),
            StrokeLinejoin => self.keyword(st::StrokeLinejoin::TABLE, lo, hi),
            FillRule | ClipRule => self.keyword(st::FillRule::TABLE, lo, hi),
            TextAnchor => self.keyword(st::TextAnchor::TABLE, lo, hi),
            DominantBaseline => self.keyword(st::DominantBaseline::TABLE, lo, hi),
            StrokeMiterlimit => self.number(lo, hi, 1),
            StrokeDasharray => {
                if self.ident(lo, hi) == Some(k::NONE) {
                    return Some(Val::kw(0));
                }
                let ok = self.cx().dash_array(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            StrokeDashoffset => {
                let i = self.single(lo, hi)?;
                let t = self.tk.toks[i];
                if t.kind == Tk::Number {
                    return Some(Val::px(value::clamp_i32(t.val() >> 10)));
                }
                self.length(lo, hi, PCT | NEG)
            }
            StrokeWidth => {
                // 単位なしの数は px
                let i = self.single(lo, hi)?;
                let t = self.tk.toks[i];
                if t.kind == Tk::Number && t.val() >= 0 {
                    return Some(Val::px(value::clamp_i32(t.val() >> 10)));
                }
                self.length(lo, hi, 0)
            }
            FontFamily => {
                let ok = self.cx().font_family(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            FontSize => self.font_size(lo, hi),
            FontWeight => self.font_weight(lo, hi),
            FontStyle => {
                // oblique の角度は読み飛ばす
                let p = self.parts(lo, hi)?;
                self.keyword(st::FontStyle::TABLE, p.0[0].0, p.0[0].1).filter(|v| p.1 == 1 || (p.1 == 2 && v.v == 2))
            }
            LineHeight => self.line_height(lo, hi),
            TextAlign if self.ident(lo, hi) == Some(k::MATCH_PARENT) => Some(Val::kw(TA_MATCH)),
            TextAlign => self.keyword(st::TextAlign::TABLE, lo, hi),
            TextTransform => self.keyword(st::TextTransform::TABLE, lo, hi),
            WhiteSpaceCollapse => self.keyword(st::WhiteSpaceCollapse::TABLE, lo, hi),
            TextWrapMode => self.keyword(st::TextWrapMode::TABLE, lo, hi),
            TextWrapStyle => self.keyword(st::TextWrapStyle::TABLE, lo, hi),
            TextSpacingTrim => self.keyword(st::TextSpacingTrim::TABLE, lo, hi),
            Hyphens => self.keyword(st::Hyphens::TABLE, lo, hi),
            TextJustify => self.keyword(st::TextJustify::TABLE, lo, hi),
            LineBreak => self.keyword(st::LineBreak::TABLE, lo, hi),
            TextAlignLast => self.keyword(st::TextAlignLast::TABLE, lo, hi),
            FontVariationSettings => {
                if self.ident(lo, hi) == Some(k::NORMAL) {
                    return Some(Val::kw(0));
                }
                let ok = self.cx().font_variations(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            FontFeatureSettings => {
                if self.ident(lo, hi) == Some(k::NORMAL) {
                    return Some(Val::kw(0));
                }
                let ok = self.cx().font_features(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            FontKerning => self.keyword(st::FontKerning::TABLE, lo, hi),
            FontVariantCaps => self.keyword(st::FontCaps::TABLE, lo, hi),
            FontVariantLigatures => match self.ident(lo, hi) {
                Some(k::NORMAL) => Some(Val::kw(0)),
                Some(k::NONE) => Some(Val::kw(st::NO_LIGATURES as i32)),
                _ => self.variant_bits(&st::LIGATURES, 8, lo, hi),
            },
            FontVariantNumeric => match self.ident(lo, hi) {
                Some(k::NORMAL) => Some(Val::kw(0)),
                _ => self.variant_bits(&st::NUMERIC, 6, lo, hi),
            },
            WordBreak => self.keyword(st::WordBreak::TABLE, lo, hi),
            OverflowWrap => self.keyword(st::OverflowWrap::TABLE, lo, hi),
            TextDecorationThickness | TextUnderlineOffset => {
                if self.ident(lo, hi) == Some(k::FROM_FONT) {
                    Some(Val::kw(L_NORMAL))
                } else {
                    self.length(lo, hi, AUTO | PCT | NEG)
                }
            }
            LetterSpacing | WordSpacing => self.length(lo, hi, NORMAL | NEG),
            TextIndent => self.length(lo, hi, PCT | NEG),
            Quotes => {
                let ok = self.cx().quotes(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            TabSize => match self.single(lo, hi).filter(|&i| self.tk.toks[i].kind == Tk::Number) {
                Some(i) => Some(Val::num(value::clamp_i32(self.tk.toks[i].val()))).filter(|v| v.v >= 0),
                None => self.length(lo, hi, 0),
            },
            TextShadow => {
                let ok = self.cx().shadows(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            ListStyleImage | BorderImageSource => {
                let ok = self.cx().image(lo, hi).is_some() || self.ident(lo, hi) == Some(k::NONE);
                self.raw(ok, lo, hi)
            }
            BorderImageSlice | BorderImageWidth | BorderImageOutset => {
                let kind = match prop {
                    BorderImageSlice => 0,
                    BorderImageWidth => 1,
                    _ => 2,
                };
                let ok = self.cx().border_image_values(lo, hi, kind).is_some();
                self.raw(ok, lo, hi)
            }
            BorderImageRepeat => self.border_image_repeat(lo, hi).map(Val::int),
            PointerEvents => self.keyword(st::PointerEvents::TABLE, lo, hi),
            OutlineWidth => self.line_width(lo, hi),
            OutlineStyle => self.keyword(st::OutlineStyle::TABLE, lo, hi),
            OutlineOffset => self.length(lo, hi, NEG),
            ObjectFit => self.keyword(st::ObjectFit::TABLE, lo, hi),
            ScrollbarWidth => self.keyword(st::ScrollbarWidth::TABLE, lo, hi),
            ContentVisibility => self.keyword(st::ContentVisibility::TABLE, lo, hi),
            Isolation => self.keyword(st::Isolation::TABLE, lo, hi),
            // 0 は 1 とみなす
            Zoom => match self.ident(lo, hi) {
                Some(k::NORMAL | k::RESET) => Some(Val::num(ONE)),
                _ => {
                    let t = self.tk.toks[self.single(lo, hi)?];
                    let v = match t.kind {
                        Tk::Number => fx(t.val()),
                        Tk::Percentage => fx(t.val() / 100),
                        _ => return None,
                    };
                    (v >= 0).then(|| Val::num(if v == 0 { ONE } else { v }))
                }
            },
            MixBlendMode => self.keyword(st::Blend::TABLE, lo, hi),
            ContainerType => self.cx().container_type(lo, hi).map(|v| Val::int(v as i32)),
            ContainerName => {
                let ok = self.cx().container_name(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            Contain => {
                let p = self.parts(lo, hi)?;
                let mut bits = 0;
                for &(a, b) in &p.0[..p.1] {
                    let bit = match self.ident(a, b)? {
                        k::NONE if p.1 == 1 => 0,
                        k::STRICT if p.1 == 1 => st::CONTAIN_SIZE | st::CONTAIN_LAYOUT | st::CONTAIN_STYLE | st::CONTAIN_PAINT,
                        k::CONTENT if p.1 == 1 => st::CONTAIN_LAYOUT | st::CONTAIN_STYLE | st::CONTAIN_PAINT,
                        k::SIZE => st::CONTAIN_SIZE,
                        k::INLINE_SIZE => st::CONTAIN_INLINE_SIZE,
                        k::LAYOUT => st::CONTAIN_LAYOUT,
                        k::STYLE => st::CONTAIN_STYLE,
                        k::PAINT => st::CONTAIN_PAINT,
                        _ => return None,
                    } as i32;
                    if bits & bit != 0 {
                        return None;
                    }
                    bits |= bit;
                }
                (p.1 > 0).then_some(Val::int(bits))
            }
            ObjectPosition => {
                let ok = self.cx().position(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            ListStyleType => {
                // 知らない名前は @counter-style の名前かもしれないので受け付ける（decimal として扱う）
                let Some(a) = self.ident(lo, hi) else {
                    let i = self.single(lo, hi)?;
                    return (self.tk.toks[i].kind == Tk::String).then(|| Val::raw(self.save(lo, hi)));
                };
                if matches!(a, k::INHERIT | k::INITIAL | k::UNSET | k::REVERT | k::DEFAULT) {
                    return None;
                }
                Some(Val::kw(super::complex::list_style_type(a) as i32))
            }
            ListStylePosition => self.keyword(st::ListStylePosition::TABLE, lo, hi),
            Visibility => self.keyword(st::Visibility::TABLE, lo, hi),
            ImageRendering => self.keyword(st::ImageRendering::TABLE, lo, hi),
            FontSynthesisWeight | FontSynthesisStyle => self.keyword(st::FontSynthesis::TABLE, lo, hi),
            Direction => self.keyword(st::Direction::TABLE, lo, hi),
            WritingMode => self.keyword(st::WritingMode::TABLE, lo, hi),
            TextOrientation => self.keyword(st::TextOrientation::TABLE, lo, hi),
            TextCombineUpright => self.keyword(st::TextCombine::TABLE, lo, hi),
            TextDecorationSkipInk => self.keyword(st::SkipInk::TABLE, lo, hi),
            Cursor => {
                // 画像の指定（url(...), ...）は飛ばして、最後のキーワードを使う
                let toks = &self.tk.toks;
                let mut last = lo;
                let mut i = lo;
                while i < hi {
                    if toks[i].kind == Tk::Comma {
                        last = i + 1;
                    }
                    i = next(toks, i, hi);
                }
                self.keyword(st::Cursor::TABLE, last, hi).or_else(|| self.ident(last, hi).map(|_| Val::kw(1)))
            }
            BorderCollapse => self.keyword(st::BorderCollapse::TABLE, lo, hi),
            BorderSpacingX | BorderSpacingY => self.length(lo, hi, 0),
            CaptionSide => self.keyword(st::CaptionSide::TABLE, lo, hi),
            EmptyCells => self.keyword(st::EmptyCells::TABLE, lo, hi),
            Display => self.keyword(st::Display::TABLE, lo, hi).map(|v| match self.ident(lo, hi) {
                // -webkit-box 系は、-webkit-line-clamp の扱いで区別が要るので印を付ける
                Some(k::_WEBKIT_BOX) => Val { aux: 1, ..v },
                Some(k::_WEBKIT_INLINE_BOX) => Val { aux: 2, ..v },
                _ => v,
            }).or_else(|| {
                // 2 語の書き方のうち、よく使うもの
                let p = self.parts(lo, hi)?;
                if p.1 != 2 {
                    return None;
                }
                let (a, b) = (self.ident(p.0[0].0, p.0[0].1)?, self.ident(p.0[1].0, p.0[1].1)?);
                let d = match (a, b) {
                    (k::BLOCK, k::FLOW) | (k::FLOW, k::BLOCK) => st::Display::Block,
                    (k::INLINE, k::FLOW) | (k::FLOW, k::INLINE) => st::Display::Inline,
                    (k::BLOCK, k::FLOW_ROOT) | (k::FLOW_ROOT, k::BLOCK) => st::Display::FlowRoot,
                    (k::INLINE, k::FLOW_ROOT) | (k::FLOW_ROOT, k::INLINE) => st::Display::InlineBlock,
                    (k::BLOCK, k::FLEX) | (k::FLEX, k::BLOCK) => st::Display::Flex,
                    (k::INLINE, k::FLEX) | (k::FLEX, k::INLINE) => st::Display::InlineFlex,
                    (k::BLOCK, k::GRID) | (k::GRID, k::BLOCK) => st::Display::Grid,
                    (k::INLINE, k::GRID) | (k::GRID, k::INLINE) => st::Display::InlineGrid,
                    (k::BLOCK, k::GRID_LANES) | (k::GRID_LANES, k::BLOCK) => st::Display::GridLanes,
                    (k::INLINE, k::GRID_LANES) | (k::GRID_LANES, k::INLINE) => st::Display::InlineGridLanes,
                    (k::BLOCK, k::TABLE) | (k::TABLE, k::BLOCK) => st::Display::Table,
                    (k::INLINE, k::TABLE) | (k::TABLE, k::INLINE) => st::Display::InlineTable,
                    (k::INLINE, k::RUBY) | (k::RUBY, k::INLINE) => st::Display::Ruby,
                    _ => return None,
                };
                Some(Val::kw(d as i32))
            }),
            Position => self.keyword(st::Position::TABLE, lo, hi),
            Float => self.keyword(st::Float::TABLE, lo, hi),
            Clear => self.keyword(st::Clear::TABLE, lo, hi),
            BoxSizing => self.keyword(st::BoxSizing::TABLE, lo, hi),
            OverflowX | OverflowY => self.keyword(st::Overflow::TABLE, lo, hi),
            ZIndex => {
                if self.ident(lo, hi) == Some(k::AUTO) {
                    return Some(Val::kw(L_AUTO));
                }
                self.integer(lo, hi)
            }
            Opacity | FillOpacity | StrokeOpacity | StopOpacity => {
                let i = self.single(lo, hi)?;
                let t = self.tk.toks[i];
                match t.kind {
                    Tk::Number => Some(Val::num(fx(t.val()))),
                    Tk::Percentage => Some(Val::num(fx(t.val() / 100))),
                    _ => {
                        let ok = self.cx().number_or_percent(lo, hi).is_some();
                        self.raw(ok, lo, hi)
                    }
                }
            }
            VerticalAlign => self.keyword(st::VERTICAL_ALIGN, lo, hi).or_else(|| self.length(lo, hi, PCT | NEG)),
            TextDecorationLine => {
                let p = self.parts(lo, hi)?;
                let mut bits = 0;
                for &(a, b) in &p.0[..p.1] {
                    bits |= match self.ident(a, b)? {
                        k::NONE if p.1 == 1 => 0,
                        k::UNDERLINE => st::UNDERLINE,
                        k::OVERLINE => st::OVERLINE,
                        k::LINE_THROUGH => st::LINE_THROUGH,
                        k::BLINK => 0,
                        _ => return None,
                    } as i32;
                }
                (p.1 > 0).then_some(Val::int(bits))
            }
            TextDecorationStyle => self.keyword(st::TextDecorationStyle::TABLE, lo, hi),
            TableLayout => self.keyword(st::TableLayout::TABLE, lo, hi),
            UserSelect => self.keyword(st::UserSelect::TABLE, lo, hi),
            Appearance => self.keyword(st::Appearance::TABLE, lo, hi),
            TextOverflow => {
                let ok = self.cx().text_overflow(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            MaxLines => self.max_lines(lo, hi),
            Continue => self.keyword(st::Continue::TABLE, lo, hi),
            WebkitBoxOrient => match self.ident(lo, hi)? {
                k::HORIZONTAL | k::INLINE_AXIS => Some(Val::kw(0)),
                k::VERTICAL | k::BLOCK_AXIS => Some(Val::kw(1)),
                _ => None,
            },
            BlockEllipsis => match self.ident(lo, hi) {
                Some(k::NO_ELLIPSIS) => Some(Val::kw(0)),
                Some(k::ELLIPSIS) => Some(Val::kw(1)),
                Some(_) => None,
                None => {
                    let i = self.single(lo, hi)?;
                    (self.tk.toks[i].kind == Tk::String).then(|| Val::raw(self.save(lo, hi)))
                }
            },
            Content => {
                let ok = self.cx().content(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            AspectRatio => {
                let ok = self.cx().aspect_ratio(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            BackgroundImage | MaskImage => {
                let ok = self.cx().images(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            BackgroundPositionX | BackgroundPositionY => {
                let ok = self.cx().axis_positions(lo, hi, prop == BackgroundPositionY, false).is_some();
                self.raw(ok, lo, hi)
            }
            // 描くのは最初の層の値だけ
            BackgroundAttachment => {
                let end = (lo..hi).find(|&i| self.tk.toks[i].kind == Tk::Comma).unwrap_or(hi);
                self.keyword(st::Attachment::TABLE, lo, end)
            }
            MaskPosition => {
                let ok = self.cx().positions(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            BackgroundSize | MaskSize => {
                let ok = self.cx().image_sizes(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            MaskOrigin | MaskClip => {
                let ok = self.cx().bg_boxes(lo, hi, false).is_some();
                self.raw(ok, lo, hi)
            }
            MaskComposite => {
                let ok = self.cx().composites(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            ClipPath => {
                let ok = self.cx().clip_path(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            Clip => {
                let ok = self.cx().clip_rect(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            BoxShadow => {
                let ok = self.cx().shadows(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            // 文字列のまま持つ（SVG 要素に使うとき、描く側で読む）
            Transform => {
                let ok = self.cx().transform_list(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            Filter | BackdropFilter => {
                let ok = self.cx().filters(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            Translate | Rotate | Scale => {
                let ok = self.cx().individual(lo, hi, match prop { Translate => 0, Rotate => 1, _ => 2 }).is_some();
                self.raw(ok, lo, hi)
            }
            TransformOrigin | PerspectiveOrigin => {
                let ok = self.cx().origin(lo, hi, prop == TransformOrigin).is_some();
                self.raw(ok, lo, hi)
            }
            Perspective => {
                if self.ident(lo, hi) == Some(k::NONE) {
                    return Some(Val::kw(0));
                }
                self.length(lo, hi, 0)
            }
            TransformBox => self.keyword(st::TransformBox::TABLE, lo, hi),
            TransformStyle => self.keyword(st::TransformStyle::TABLE, lo, hi),
            BackfaceVisibility => self.keyword(st::BackfaceVisibility::TABLE, lo, hi),
            BackgroundOrigin | BackgroundClip => {
                let ok = self.cx().bg_boxes(lo, hi, prop == BackgroundClip).is_some();
                self.raw(ok, lo, hi)
            }
            BackgroundRepeat | MaskRepeat => {
                let ok = self.cx().image_repeats(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            CounterReset | CounterIncrement | CounterSet => {
                let ok = self.cx().counters(lo, hi, 0).is_some();
                self.raw(ok, lo, hi)
            }
            Width | Height => self.length(lo, hi, AUTO | PCT | SIZES),
            MinWidth | MinHeight => self.length(lo, hi, AUTO | PCT | SIZES),
            MaxWidth | MaxHeight => self.length(lo, hi, NONE | PCT | SIZES),
            // auto は覚えた大きさの指定。覚えないので、あとに続く長さだけを使う
            ContainIntrinsicWidth | ContainIntrinsicHeight => {
                let p = self.parts(lo, hi)?;
                if p.1 == 2 && self.ident(p.0[0].0, p.0[0].1) == Some(k::AUTO) {
                    self.length(p.0[1].0, p.0[1].1, NONE)
                } else {
                    self.length(lo, hi, NONE)
                }
            }
            MarginTop | MarginRight | MarginBottom | MarginLeft => self.length(lo, hi, AUTO | PCT | NEG),
            PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => self.length(lo, hi, PCT),
            Top | Right | Bottom | Left => self.length(lo, hi, AUTO | PCT | NEG),
            BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => self.line_width(lo, hi),
            BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle => {
                self.keyword(st::LineStyle::TABLE, lo, hi)
            }
            BorderTopLeftRadius | BorderTopRightRadius | BorderBottomRightRadius | BorderBottomLeftRadius => {
                let p = self.parts(lo, hi)?;
                if p.1 == 0 || p.1 > 2 {
                    return None;
                }
                let h = self.length(p.0[0].0, p.0[0].1, PCT)?;
                let v = if p.1 == 2 { self.length(p.0[1].0, p.0[1].1, PCT)? } else { h };
                self.corner(h, v, lo, hi)
            }
            FlexDirection => self.keyword(st::FlexDirection::TABLE, lo, hi),
            FlexWrap => self.keyword(st::FlexWrap::TABLE, lo, hi),
            FlexGrow | FlexShrink => self.number(lo, hi, 0),
            FlexBasis => self.length(lo, hi, AUTO | PCT | SIZES | CONTENT),
            JustifyContent | AlignItems | AlignSelf | AlignContent | JustifyItems | JustifySelf => {
                self.align(prop, lo, hi)
            }
            Order => {
                self.integer(lo, hi)
            }
            RowGap | ColumnGap => self.length(lo, hi, NORMAL | PCT),
            ColumnCount => match self.ident(lo, hi) {
                Some(k::AUTO) => Some(Val::int(0)),
                Some(_) => None,
                None => {
                    let t = self.tk.toks[self.single(lo, hi)?];
                    (t.kind == Tk::Number && t.is_int() && t.val() >> 16 >= 1).then(|| Val::int(value::clamp_i32(t.val() >> 16)))
                }
            },
            ColumnWidth => self.length(lo, hi, AUTO),
            ColumnRuleWidth => self.line_width(lo, hi),
            ColumnRuleStyle => self.keyword(st::LineStyle::TABLE, lo, hi),
            ColumnRuleColor => self.color(lo, hi),
            ColumnSpan => match self.ident(lo, hi)? {
                k::NONE => Some(Val::kw(0)),
                k::ALL => Some(Val::kw(1)),
                _ => None,
            },
            ColumnFill => match self.ident(lo, hi)? {
                k::BALANCE | k::BALANCE_ALL => Some(Val::kw(0)),
                k::AUTO => Some(Val::kw(1)),
                _ => None,
            },
            ScrollbarColor => {
                let p = self.parts(lo, hi)?;
                match p.1 {
                    1 if self.ident(lo, hi) == Some(k::AUTO) => Some(Val::kw(0)),
                    2 => {
                        let thumb = self.color(p.0[0].0, p.0[0].1)?;
                        self.color(p.0[1].0, p.0[1].1)?;
                        Some(thumb)
                    }
                    _ => None,
                }
            }
            ScrollbarGutter => {
                let p = self.parts(lo, hi)?;
                let (mut stable, mut both) = (false, false);
                for &(a, b) in &p.0[..p.1] {
                    match self.ident(a, b)? {
                        k::AUTO if p.1 == 1 => {}
                        k::STABLE if !stable => stable = true,
                        k::BOTH_EDGES if stable && !both => both = true,
                        _ => return None,
                    }
                }
                (p.1 > 0).then(|| Val::kw(stable as i32 | (both as i32) << 1))
            }
            // 箱の種類は、並べ方の違いが小さいので読み捨てる
            OverflowClipMargin => {
                let p = self.parts(lo, hi)?;
                let mut len = None;
                let mut boxed = false;
                for &(a, b) in &p.0[..p.1] {
                    if matches!(self.ident(a, b), Some(k::CONTENT_BOX | k::PADDING_BOX | k::BORDER_BOX)) && !boxed {
                        boxed = true;
                    } else if len.is_none() {
                        len = Some(self.length(a, b, 0)?);
                    } else {
                        return None;
                    }
                }
                if p.1 == 0 {
                    return None;
                }
                len.or_else(|| Some(Val::kw(0)))
            }
            BreakInside => match self.ident(lo, hi)? {
                k::AUTO => Some(Val::kw(0)),
                k::AVOID | k::AVOID_COLUMN | k::AVOID_PAGE => Some(Val::kw(1)),
                _ => None,
            },
            GridTemplateColumns | GridTemplateRows => {
                let ok = self.cx().track_list(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            GridTemplateAreas => {
                let ok = self.cx().template_areas(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            GridAutoColumns | GridAutoRows => {
                let ok = self.cx().auto_tracks(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            GridAutoFlow => {
                let p = self.parts(lo, hi)?;
                let (mut column, mut dense, mut seen) = (false, false, 0);
                for &(a, b) in &p.0[..p.1] {
                    match self.ident(a, b)? {
                        k::ROW if seen & 1 == 0 => seen |= 1,
                        k::COLUMN if seen & 1 == 0 => {
                            seen |= 1;
                            column = true;
                        }
                        k::DENSE if !dense => dense = true,
                        _ => return None,
                    }
                }
                (p.1 > 0).then_some(Val::kw(column as i32 + 2 * dense as i32))
            }
            GridLanesDirection => self.lanes_direction(lo, hi).map(Val::kw),
            GridLanesPack => match self.ident(lo, hi)? {
                k::NORMAL => Some(Val::kw(0)),
                k::DENSE => Some(Val::kw(1)),
                _ => None,
            },
            FitTolerance if self.ident(lo, hi) == Some(k::INFINITE) => Some(Val::kw(L_NONE)),
            FitTolerance => self.length(lo, hi, NORMAL | PCT),
            GridRowStart | GridRowEnd | GridColumnStart | GridColumnEnd => {
                let ok = self.cx().grid_line(lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
            AnimationName | AnimationDuration | AnimationTimingFunction | AnimationDelay | AnimationIterationCount | AnimationDirection
            | AnimationFillMode | AnimationPlayState | AnimationTimeline | AnimationRangeStart | AnimationRangeEnd | TransitionProperty | TransitionDuration | TransitionTimingFunction | TransitionDelay
            | TransitionBehavior => {
                let ok = self.cx().motion(prop, lo, hi).is_some();
                self.raw(ok, lo, hi)
            }
        }
    }

    // 角の半径（横, 縦）。両方が同じ種類の単純な値なら Decl 1 つに収める
    fn corner(&mut self, h: Val, v: Val, lo: usize, hi: usize) -> Option<Val> {
        match (h.kind, v.kind) {
            (Vk::Px, Vk::Px) | (Vk::Pct, Vk::Pct) => Some(Val { kind: h.kind, aux: 0, v: h.v, x: v.v as u32 }),
            _ => Some(Val::raw(self.save(lo, hi))),
        }
    }

    // [safe | unsafe]? <位置>、[first | last]? baseline、justify-items だけ legacy && [left | right | center]
    fn align(&mut self, prop: Prop, lo: usize, hi: usize) -> Option<Val> {
        use st::Align::*;
        let p = self.parts(lo, hi)?;
        let (lead, at) = match p.1 {
            1 => (None, p.0[0]),
            2 if self.ident(p.0[1].0, p.0[1].1)? == k::LEGACY => (Some(k::LEGACY), p.0[0]),
            2 => (Some(self.ident(p.0[0].0, p.0[0].1)?), p.0[1]),
            _ => return None,
        };
        if lead.is_none() && prop == Prop::JustifyItems && self.ident(at.0, at.1)? == k::LEGACY {
            return Some(Val::kw(Normal as i32));
        }
        // safe などは印で持つ（キーワードは下 8 bit）
        let mut v: Val = self.keyword(st::Align::TABLE, at.0, at.1)?;
        let al = st::Align::from_u8(v.v as u8);
        let content = matches!(prop, Prop::JustifyContent | Prop::AlignContent);
        let across = matches!(prop, Prop::JustifyContent | Prop::JustifyItems | Prop::JustifySelf);
        let place = match al {
            Center | Start | End | FlexStart | FlexEnd => true,
            SelfStart | SelfEnd => !content,
            Left | Right => across,
            _ => false,
        };
        let ok = match lead {
            None => {
                place
                    || match al {
                        Normal | Stretch => true,
                        Baseline => prop != Prop::JustifyContent,
                        SpaceBetween | SpaceAround | SpaceEvenly => content,
                        Auto => matches!(prop, Prop::AlignSelf | Prop::JustifySelf),
                        _ => false,
                    }
            }
            Some(k::SAFE) => {
                v.v |= SAFE_BIT;
                place || al == Normal && !content
            }
            Some(k::UNSAFE) => {
                v.v |= UNSAFE_BIT;
                place || al == Normal && !content
            }
            Some(k::FIRST) => al == Baseline && prop != Prop::JustifyContent,
            Some(k::LAST) => {
                v.v |= LAST_BIT;
                al == Baseline && prop != Prop::JustifyContent
            }
            Some(k::LEGACY) => prop == Prop::JustifyItems && matches!(al, Left | Right | Center),
            _ => false,
        };
        ok.then_some(v)
    }

    // 上・右・下・左（1〜4 個の値）
    fn sides(&mut self, props: &[Prop; 4], lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 || p.1 > 4 {
            return false;
        }
        let mut vals = [None; 4];
        for i in 0..p.1 {
            vals[i] = self.longhand(props[i], p.0[i].0, p.0[i].1);
            if vals[i].is_none() {
                return false;
            }
        }
        let pick = [
            0,
            if p.1 > 1 { 1 } else { 0 },
            if p.1 > 2 { 2 } else { 0 },
            if p.1 > 3 {
                3
            } else if p.1 > 1 {
                1
            } else {
                0
            },
        ];
        for i in 0..4 {
            if let Some(v) = vals[pick[i]] {
                self.push(props[i], v);
            }
        }
        true
    }

    // 2 つの辺（1〜2 個の値）
    fn pair(&mut self, a: Prop, b: Prop, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 {
            return false;
        }
        // 揃え方は、safe や last などとその次の語で 1 つの値
        let lead = matches!(self.ident(p.0[0].0, p.0[0].1), Some(k::SAFE | k::UNSAFE | k::FIRST | k::LAST | k::LEGACY)) && p.1 > 1;
        let n = 1 + lead as usize;
        let Some(first) = self.longhand(a, p.0[0].0, p.0[n - 1].1) else { return false };
        let second = match b {
            _ if p.1 > n => self.longhand(b, p.0[n].0, p.0[p.1 - 1].1),
            // place-content の baseline は、justify-content では start になる
            Prop::JustifyContent if first.v & 0xff == st::Align::Baseline as i32 => Some(Val::kw(st::Align::Start as i32)),
            _ => Some(first),
        };
        let Some(second) = second else { return false };
        self.push(a, first);
        self.push(b, second);
        true
    }

    // 幅・種類・色を好きな順で（border など）
    fn border(&mut self, sides: &[usize], lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 || p.1 > 3 {
            return false;
        }
        let mut width = None;
        let mut style = None;
        let mut color = None;
        for &(a, b) in &p.0[..p.1] {
            if style.is_none()
                && let Some(v) = self.keyword(st::LineStyle::TABLE, a, b)
            {
                style = Some(v);
            } else if width.is_none()
                && let Some(v) = self.line_width(a, b)
            {
                width = Some(v);
            } else if color.is_none()
                && let Some(v) = self.color(a, b)
            {
                color = Some(v);
            } else {
                return false;
            }
        }
        for &s in sides {
            self.push(SIDES[3][s], width.unwrap_or(Val::px(3 * PX)));
            self.push(SIDES[4][s], style.unwrap_or(Val::kw(0)));
            self.push(SIDES[5][s], color.unwrap_or(Val::color(ColorValue::Current)));
        }
        true
    }

    // columns: 幅と数（順不同。auto は空いた方に）
    fn columns(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 || p.1 > 2 {
            return false;
        }
        let (mut width, mut count): (Option<Val>, Option<Val>) = (None, None);
        let mut autos = 0;
        for &(a, b) in &p.0[..p.1] {
            if self.ident(a, b) == Some(k::AUTO) {
                autos += 1;
                continue;
            }
            if count.is_none()
                && let Some(v) = self.longhand(Prop::ColumnCount, a, b)
            {
                count = Some(v);
            } else if width.is_none()
                && let Some(v) = self.length(a, b, 0)
            {
                width = Some(v);
            } else {
                return false;
            }
        }
        if autos + width.is_some() as usize + count.is_some() as usize != p.1 {
            return false;
        }
        self.push(Prop::ColumnWidth, width.unwrap_or(Val::kw(L_AUTO)));
        self.push(Prop::ColumnCount, count.unwrap_or(Val::int(0)));
        true
    }

    fn border_radius(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        // 「横 / 縦」に分ける
        let slash = p.0[..p.1].iter().position(|&(a, _)| self.tk.toks[a].is_delim(b'/'));
        let (hn, vn) = match slash {
            Some(s) => (s, p.1 - s - 1),
            None => (p.1, 0),
        };
        if hn == 0 || hn > 4 || vn > 4 || (slash.is_some() && vn == 0) {
            return false;
        }
        let pick = |n: usize| {
            [
                0,
                if n > 1 { 1 } else { 0 },
                if n > 2 { 2 } else { 0 },
                if n > 3 {
                    3
                } else if n > 1 {
                    1
                } else {
                    0
                },
            ]
        };
        let mut h = [None; 4];
        let mut v = [None; 4];
        for i in 0..hn {
            h[i] = self.length(p.0[i].0, p.0[i].1, PCT);
        }
        for i in 0..vn {
            let (a, b) = p.0[hn + 1 + i];
            v[i] = self.length(a, b, PCT);
        }
        if h[..hn].iter().any(Option::is_none) || v[..vn].iter().any(Option::is_none) {
            return false;
        }
        for c in 0..4 {
            let hv = h[pick(hn)[c]];
            let vv = if vn > 0 { v[pick(vn)[c]] } else { hv };
            let (Some(hv), Some(vv)) = (hv, vv) else { return false };
            let val = match (hv.kind, vv.kind) {
                (Vk::Px, Vk::Px) | (Vk::Pct, Vk::Pct) => Val { kind: hv.kind, aux: 0, v: hv.v, x: vv.v as u32 },
                // 単位が混ざる角は、横と縦を並べた文字列にして計算時に解釈する
                _ => {
                    let (a, b) = p.0[pick(hn)[c]];
                    let (c2, d) = if vn > 0 { p.0[hn + 1 + pick(vn)[c]] } else { (a, b) };
                    let toks = &self.tk.toks;
                    let mut s = String::new();
                    s.push_str(self.src.get(toks[a].start as usize..toks[b - 1].end as usize).unwrap_or(""));
                    s.push(' ');
                    s.push_str(self.src.get(toks[c2].start as usize..toks[d - 1].end as usize).unwrap_or(""));
                    Val::raw(self.texts.add(&s) | self.tag)
                }
            };
            self.push(CORNERS[c], val);
        }
        true
    }

    // background: 最後のレイヤーから色だけを取り出す（画像などは読み飛ばす）
    // background / mask の一括指定。層ごとに「画像 || 位置 [/ 大きさ]? || 繰り返し || …」。background は最後の層に色を書ける
    fn image_layers(&mut self, lo: usize, hi: usize, mask: bool) -> bool {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let src: &'a str = self.src;
        let slice = |a: usize, b: usize| src.get(toks[a].start as usize..toks[b - 1].end as usize).unwrap_or("");
        // 画像・位置・大きさ・繰り返しを、プロパティごとのコンマ区切りの文字列にまとめる
        let mut texts: [String; 6] = Default::default();
        let mut written = [false; 6];
        let mut color = None;
        let mut ops = String::new();
        let mut attachment = Val::kw(0); // 最初の層のもの
        let mut layers = 0;
        let mut start = lo;
        loop {
            let end = super::complex::comma_end(toks, start, hi);
            let last = end >= hi;
            let mut part: [Option<(usize, usize)>; 4] = [None; 4];
            // 箱: (始め, 終わり, text か)
            let mut boxes: [Option<(usize, usize, bool)>; 2] = [None; 2];
            let mut op = "add";
            let mut i = skip_ws(toks, start, end);
            if i >= end {
                return false;
            }
            while i < end {
                let mut e = next(toks, i, end);
                let t = &toks[i];
                // 0: 画像 1: 位置 2: 大きさ 3: 繰り返し 4: 読み飛ばす 5: 色
                let mut what = match t.kind {
                    Tk::Url => 0,
                    Tk::Number | Tk::Dimension | Tk::Percentage => 1,
                    Tk::Hash => 5,
                    Tk::Delim if t.is_delim(b'/') => 2,
                    Tk::Function => {
                        if self.cx().image(i, e).is_some() {
                            0
                        } else if value::is_math(tk.text(src, t)) {
                            1
                        } else {
                            5
                        }
                    }
                    Tk::Ident => match lower_atom(tk.text(src, t)) {
                        k::NONE => 0,
                        k::LEFT | k::RIGHT | k::TOP | k::BOTTOM | k::CENTER => 1,
                        k::REPEAT | k::REPEAT_X | k::REPEAT_Y | k::SPACE | k::ROUND | k::NO_REPEAT => 3,
                        k::BORDER_BOX | k::PADDING_BOX | k::CONTENT_BOX => 6,
                        k::TEXT if !mask => 6,
                        k::SCROLL | k::FIXED | k::LOCAL if !mask => 4,
                        k::ADD | k::SUBTRACT | k::INTERSECT | k::EXCLUDE if mask => {
                            op = tk.text(src, t);
                            4
                        }
                        k::FILL_BOX | k::STROKE_BOX | k::VIEW_BOX | k::NO_CLIP | k::ALPHA | k::LUMINANCE | k::MATCH_SOURCE if mask => 4,
                        _ => 5,
                    },
                    _ => return false,
                };
                match what {
                    1 => {
                        // 位置は、続く値（4 つまで）をまとめて読む
                        let mut count = 1;
                        let mut j = skip_ws(toks, e, end);
                        while j < end && count < 4 {
                            let u = &toks[j];
                            let more = match u.kind {
                                Tk::Number | Tk::Dimension | Tk::Percentage => true,
                                Tk::Function => value::is_math(tk.text(src, u)),
                                Tk::Ident => super::complex::position_keyword(lower_atom(tk.text(src, u))).is_some(),
                                _ => false,
                            };
                            if !more {
                                break;
                            }
                            e = next(toks, j, end);
                            count += 1;
                            j = skip_ws(toks, e, end);
                        }
                        if self.cx().position(i, e).is_none() {
                            return false;
                        }
                    }
                    2 => {
                        // 「/ 大きさ」は位置の後にだけ書ける。値は 1 つか 2 つ
                        if part[1].is_none() {
                            return false;
                        }
                        let a = skip_ws(toks, e, end);
                        if a >= end {
                            return false;
                        }
                        let e1 = next(toks, a, end);
                        let b = skip_ws(toks, e1, end);
                        let e2 = if b < end { next(toks, b, end) } else { e1 };
                        i = a;
                        e = if e2 > e1 && self.cx().image_size(a, e2).is_some() {
                            e2
                        } else if self.cx().image_size(a, e1).is_some() {
                            e1
                        } else {
                            return false;
                        };
                    }
                    3 => {
                        let b = skip_ws(toks, e, end);
                        if b < end {
                            let e2 = next(toks, b, end);
                            if self.cx().image_repeat(i, e2).is_some() {
                                e = e2;
                            }
                        }
                        if self.cx().image_repeat(i, e).is_none() {
                            return false;
                        }
                    }
                    5 => {
                        let c = if !mask && last && color.is_none() { self.color(i, e) } else { None };
                        match c {
                            Some(c) => color = Some(c),
                            None => return false,
                        }
                        what = 4;
                    }
                    6 => {
                        let Some(slot) = boxes.iter_mut().find(|b| b.is_none()) else { return false };
                        *slot = Some((i, e, lower_atom(tk.text(src, t)) == k::TEXT));
                        what = 4;
                    }
                    4 if layers == 0 && !mask => attachment = self.keyword(st::Attachment::TABLE, i, e).unwrap_or(attachment),
                    _ => {}
                }
                if what < 4 {
                    if part[what].is_some() {
                        return false;
                    }
                    part[what] = Some((i, e));
                }
                i = skip_ws(toks, e, end);
            }
            for (k, default) in ["none", "0% 0%", "auto", "repeat"].into_iter().enumerate() {
                if layers > 0 {
                    texts[k].push_str(", ");
                }
                texts[k].push_str(part[k].map_or(default, |(a, b)| slice(a, b)));
                written[k] |= part[k].is_some();
            }
            // 箱が 1 つなら origin と clip の両方、2 つなら origin、clip の順。text は clip だけ
            let [b0, b1] = boxes;
            let (origin, clip) = match (b0, b1) {
                (None, _) => (None, None),
                (Some(a), None) if a.2 => (None, Some(a)),
                (Some(a), None) => (Some(a), Some(a)),
                (Some(a), Some(b)) if a.2 && b.2 => return false,
                (Some(a), Some(b)) if a.2 => (Some(b), Some(a)),
                (Some(a), Some(b)) if b.2 => (Some(a), Some(b)),
                (Some(a), Some(b)) => (Some(a), Some(b)),
            };
            if layers > 0 {
                ops.push_str(", ");
            }
            ops.push_str(op);
            for (k, (b, default)) in [(origin, if mask { "border-box" } else { "padding-box" }), (clip, "border-box")].into_iter().enumerate() {
                if layers > 0 {
                    texts[4 + k].push_str(", ");
                }
                texts[4 + k].push_str(b.map_or(default, |(a, e, _)| slice(a, e)));
                written[4 + k] |= b.is_some();
            }
            layers += 1;
            if layers > 32 {
                return false;
            }
            if last {
                break;
            }
            start = end + 1;
        }
        let props = if mask {
            [Prop::MaskImage, Prop::MaskPosition, Prop::MaskSize, Prop::MaskRepeat, Prop::MaskOrigin, Prop::MaskClip]
        } else {
            [
                Prop::BackgroundImage,
                Prop::BackgroundPositionX,
                Prop::BackgroundSize,
                Prop::BackgroundRepeat,
                Prop::BackgroundOrigin,
                Prop::BackgroundClip,
            ]
        };
        for k in 0..6 {
            // 書かれなかったものは初期値に戻す
            let v = if written[k] { self.raw_str(&texts[k]) } else { Val::kw(0) };
            if props[k] == Prop::BackgroundPositionX {
                let v = Val { aux: 1, ..v };
                self.push(Prop::BackgroundPositionX, v);
                self.push(Prop::BackgroundPositionY, v);
                continue;
            }
            self.push(props[k], v);
        }
        if mask {
            let v = self.raw_str(&ops);
            self.push(Prop::MaskComposite, v);
        } else {
            self.push(Prop::BackgroundAttachment, attachment);
            self.push(Prop::BackgroundColor, color.unwrap_or(Val { kind: Vk::Color, aux: 0, v: 0, x: 0 }));
        }
        true
    }

    fn font(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else {
            // 名前が長いフォントの並びなどで要素が多いとき: 先頭から読めるところまで読む
            return self.font_long(lo, hi);
        };
        self.font_parts(&p.0[..p.1], hi)
    }

    fn font_long(&mut self, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        let mut parts = [(0, 0); 12];
        let mut n = 0;
        let mut i = skip_ws(toks, lo, hi);
        while i < hi && n < parts.len() {
            let end = next(toks, i, hi);
            parts[n] = (i, end);
            n += 1;
            i = skip_ws(toks, end, hi);
        }
        self.font_parts(&parts[..n], hi)
    }

    fn font_parts(&mut self, p: &[(usize, usize)], hi: usize) -> bool {
        if p.len() == 1 {
            // システムフォントの名前は、既定のまま
            return matches!(
                self.ident(p[0].0, p[0].1),
                Some(k::CAPTION | k::ICON | k::MENU | k::MESSAGE_BOX | k::SMALL_CAPTION | k::STATUS_BAR)
            );
        }
        let mut style = None;
        let mut weight = None;
        let mut caps = 0;
        let mut i = 0;
        let mut size = None;
        while i < p.len() && i < 5 {
            let (a, b) = p[i];
            if let Some(v) = self.font_size(a, b) {
                size = Some(v);
                break;
            }
            match self.ident(a, b) {
                Some(k::NORMAL) => {}
                Some(k::SMALL_CAPS) => caps = st::FontCaps::SmallCaps as i32,
                Some(
                    k::ULTRA_CONDENSED
                    | k::EXTRA_CONDENSED
                    | k::CONDENSED
                    | k::SEMI_CONDENSED
                    | k::SEMI_EXPANDED
                    | k::EXPANDED
                    | k::EXTRA_EXPANDED
                    | k::ULTRA_EXPANDED,
                ) => {}
                _ => {
                    if style.is_none()
                        && let Some(v) = self.keyword(st::FontStyle::TABLE, a, b)
                    {
                        style = Some(v);
                    } else if weight.is_none()
                        && let Some(v) = self.font_weight(a, b)
                    {
                        weight = Some(v);
                    } else {
                        return false;
                    }
                }
            }
            i += 1;
        }
        let Some(size) = size else { return false };
        i += 1;
        let mut line_height = Val::kw(L_NORMAL);
        if i + 1 < p.len() && self.tk.toks[p[i].0].is_delim(b'/') {
            match self.line_height(p[i + 1].0, p[i + 1].1) {
                Some(v) => line_height = v,
                None => return false,
            }
            i += 2;
        }
        if i >= p.len() {
            return false;
        }
        let family_lo = p[i].0;
        let Some(family) = self.longhand(Prop::FontFamily, family_lo, hi) else { return false };
        self.push(Prop::FontStyle, style.unwrap_or(Val::kw(0)));
        self.push(Prop::FontWeight, weight.unwrap_or(Val::int(400)));
        self.push(Prop::FontSize, size);
        self.push(Prop::LineHeight, line_height);
        self.push(Prop::FontFamily, family);
        for p in [Prop::FontVariationSettings, Prop::FontFeatureSettings, Prop::FontKerning, Prop::FontVariantLigatures, Prop::FontVariantNumeric] {
            self.push(p, Val::kw(0));
        }
        self.push(Prop::FontVariantCaps, Val::kw(caps));
        true
    }

    fn flex(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 1 && self.ident(p.0[0].0, p.0[0].1) == Some(k::NONE) {
            self.push(Prop::FlexGrow, Val::num(0));
            self.push(Prop::FlexShrink, Val::num(0));
            self.push(Prop::FlexBasis, Val::kw(L_AUTO));
            return true;
        }
        if p.1 == 0 || p.1 > 3 {
            return false;
        }
        let mut nums: [Option<Val>; 2] = [None; 2];
        let mut n = 0;
        let mut basis = None;
        for (idx, &(a, b)) in p.0[..p.1].iter().enumerate() {
            let t = self.tk.toks[a];
            // 3 つ並んだときの最後の 0 は basis
            let zero_basis = idx == 2 && t.kind == Tk::Number && t.val() == 0;
            if n < 2
                && !zero_basis
                && let Some(v) = self.number(a, b, 0)
            {
                nums[n] = Some(v);
                n += 1;
            } else if basis.is_none()
                && let Some(v) = self.length(a, b, AUTO | PCT | SIZES | CONTENT)
            {
                basis = Some(v);
            } else {
                return false;
            }
        }
        self.push(Prop::FlexGrow, nums[0].unwrap_or(Val::num(value::ONE)));
        self.push(Prop::FlexShrink, nums[1].unwrap_or(Val::num(value::ONE)));
        // 数だけのときの basis は 0
        self.push(Prop::FlexBasis, basis.unwrap_or(if n > 0 { Val::pct(0) } else { Val::kw(L_AUTO) }));
        true
    }

    // 好きな順で 1 つずつ（flex-flow、list-style、text-decoration など）
    fn any_order(&mut self, props: &[Prop], defaults: &[Val], lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 {
            return false;
        }
        let mut vals = [None; 4];
        'part: for &(a, b) in &p.0[..p.1] {
            for (i, &prop) in props.iter().enumerate() {
                if vals[i].is_none()
                    && let Some(v) = self.longhand(prop, a, b)
                {
                    vals[i] = Some(v);
                    continue 'part;
                }
            }
            return false;
        }
        for (i, &prop) in props.iter().enumerate() {
            self.push(prop, vals[i].unwrap_or(defaults[i]));
        }
        true
    }

    fn white_space(&mut self, lo: usize, hi: usize) -> bool {
        use st::{TextWrapMode as W, WhiteSpaceCollapse as C};
        let single = match self.ident(lo, hi) {
            Some(k::NORMAL) => Some((C::Collapse, W::Wrap)),
            Some(k::PRE) => Some((C::Preserve, W::Nowrap)),
            Some(k::PRE_WRAP | k::_MOZ_PRE_WRAP) => Some((C::Preserve, W::Wrap)),
            Some(k::PRE_LINE) => Some((C::PreserveBreaks, W::Wrap)),
            _ => None,
        };
        match single {
            Some((c, w)) => {
                self.push(Prop::WhiteSpaceCollapse, Val::kw(c as i32));
                self.push(Prop::TextWrapMode, Val::kw(w as i32));
                true
            }
            None => self.any_order(&[Prop::WhiteSpaceCollapse, Prop::TextWrapMode], &[Val::kw(0), Val::kw(0)], lo, hi),
        }
    }

    // none | [ weight || style || small-caps || position ]。書かれた種類だけ auto で、ほかは none
    // 組になった値の並び（names の先頭 pairs 個は、2 つずつどちらか 1 つ）を、ビットにする
    fn variant_bits(&mut self, names: &[Atom; 8], pairs: usize, lo: usize, hi: usize) -> Option<Val> {
        let p = self.parts(lo, hi)?;
        let mut bits = 0;
        for &(a, b) in &p.0[..p.1] {
            let name = self.ident(a, b)?;
            let i = names.iter().position(|&n| n == name)?;
            let group = if i < pairs { 3 << (i & !1) } else { 1 << i };
            if bits & group != 0 {
                return None;
            }
            bits |= 1 << i;
        }
        (bits != 0).then(|| Val::kw(bits))
    }

    fn font_variant(&mut self, lo: usize, hi: usize) -> bool {
        use Prop::{FontVariantCaps, FontVariantLigatures, FontVariantNumeric};
        let Some(p) = self.parts(lo, hi) else { return false };
        let (mut ligatures, mut numeric, mut caps) = (0, 0, None);
        match (p.1, self.ident(p.0[0].0, p.0[0].1)) {
            (0, _) => return false,
            (1, Some(k::NORMAL)) => {}
            (1, Some(k::NONE)) => ligatures = st::NO_LIGATURES as i32,
            _ => {
                for &(a, b) in &p.0[..p.1] {
                    if let Some(v) = self.variant_bits(&st::LIGATURES, 8, a, b) {
                        ligatures |= v.v;
                    } else if let Some(v) = self.variant_bits(&st::NUMERIC, 6, a, b) {
                        numeric |= v.v;
                    } else if caps.is_none() && let Some(v) = self.keyword(st::FontCaps::TABLE, a, b).filter(|v| v.v != 0) {
                        caps = Some(v.v);
                    } else {
                        return false;
                    }
                }
                // 組のどちらか 1 つだけ
                if (ligatures & ligatures >> 1) & 0x55 != 0 || (numeric & numeric >> 1) & 0x15 != 0 {
                    return false;
                }
            }
        }
        self.push(FontVariantLigatures, Val::kw(ligatures));
        self.push(FontVariantNumeric, Val::kw(numeric));
        self.push(FontVariantCaps, Val::kw(caps.unwrap_or(0)));
        true
    }

    fn font_synthesis(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 {
            return false;
        }
        let (mut weight, mut style, mut seen) = (false, false, [false; 4]);
        for &(a, b) in &p.0[..p.1] {
            let Some(id) = self.ident(a, b) else { return false };
            let slot = match id {
                k::NONE if p.1 == 1 => {
                    seen[0] = true;
                    continue;
                }
                k::WEIGHT => 1,
                k::STYLE => 2,
                k::SMALL_CAPS => 3,
                k::POSITION => 3,
                _ => return false,
            };
            if seen[slot] && slot != 3 {
                return false;
            }
            seen[slot] = true;
            weight |= slot == 1;
            style |= slot == 2;
        }
        self.push(Prop::FontSynthesisWeight, Val::kw(if weight { 0 } else { 1 }));
        self.push(Prop::FontSynthesisStyle, Val::kw(if style { 0 } else { 1 }));
        true
    }

    fn text_decoration(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        let mut line = 0;
        let (mut has_line, mut style, mut color, mut thick) = (false, None, None, None);
        for &(a, b) in &p.0[..p.1] {
            if let Some(v) = self.longhand(Prop::TextDecorationLine, a, b) {
                line |= v.v;
                has_line = true;
            } else if style.is_none()
                && let Some(v) = self.keyword(st::TextDecorationStyle::TABLE, a, b)
            {
                style = Some(v);
            } else if color.is_none()
                && let Some(v) = self.color(a, b)
            {
                color = Some(v);
            } else if thick.is_none()
                && let Some(v) = self.longhand(Prop::TextDecorationThickness, a, b)
            {
                thick = Some(v);
            } else {
                return false;
            }
        }
        if p.1 == 0 {
            return false;
        }
        let _ = has_line;
        self.push(Prop::TextDecorationLine, Val::int(line));
        self.push(Prop::TextDecorationStyle, style.unwrap_or(Val::kw(0)));
        self.push(Prop::TextDecorationColor, color.unwrap_or(Val::color(ColorValue::Current)));
        self.push(Prop::TextDecorationThickness, thick.unwrap_or(Val::kw(L_AUTO)));
        true
    }

    // border-image-repeat: 1〜2 つのキーワード。下位 4 ビットが横、次の 4 ビットが縦
    fn border_image_repeat(&self, lo: usize, hi: usize) -> Option<i32> {
        let p = self.parts(lo, hi)?;
        let word = |(a, b): (usize, usize)| -> Option<i32> {
            match self.ident(a, b)? {
                k::STRETCH => Some(0),
                k::REPEAT => Some(1),
                k::ROUND => Some(2),
                k::SPACE => Some(3),
                _ => None,
            }
        };
        match p.1 {
            1 => word(p.0[0]).map(|v| v | v << 4),
            2 => Some(word(p.0[0])? | word(p.0[1])? << 4),
            _ => None,
        }
    }

    // border-image: <source> || <slice> [/ <width>? [/ <outset>]?]? || <repeat>
    fn border_image(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        let (mut source, mut repeat): (Option<Val>, Option<i32>) = (None, None);
        let mut spans: [Option<(usize, usize)>; 3] = [None; 3];
        let mut stage = 0usize;
        let mut j = 0;
        let numeric = |this: &mut Self, (a, b): (usize, usize), stage: usize| -> bool {
            this.cx().border_image_values(a, b, stage as u8).is_some() && !(stage == 0 && this.ident(a, b) == Some(k::NONE))
        };
        while j < p.1 {
            let (a, b) = p.0[j];
            if self.tk.toks[a].is_delim(b'/') {
                if stage == 2 {
                    return false;
                }
                stage += 1;
                // 「/」のあとは、値が 1 つ以上要る（width だけは省ける）
                let more = j + 1 < p.1 && !self.tk.toks[p.0[j + 1].0].is_delim(b'/');
                if !more && stage == 2 {
                    return false;
                }
                if !more && stage == 1 && !(j + 1 < p.1) {
                    return false;
                }
                j += 1;
                continue;
            }
            let part = (a, b);
            let take = |spans: &mut [Option<(usize, usize)>; 3], s: usize| {
                spans[s] = Some(match spans[s] {
                    Some((x, _)) => (x, b),
                    None => (a, b),
                });
            };
            if stage > 0 && numeric(self, part, stage) {
                take(&mut spans, stage);
            } else if stage == 0 && spans[0].is_none_or(|_| true) && self.tk.toks[a].kind != Tk::Ident && numeric(self, part, 0) {
                take(&mut spans, 0);
            } else if stage == 0 && self.ident(a, b) == Some(k::FILL) {
                take(&mut spans, 0);
            } else if repeat.is_none() && self.border_image_repeat(a, b).is_some() {
                repeat = self.border_image_repeat(a, b);
                if stage > 0 {
                    stage = 3;
                }
            } else if source.is_none() && (self.cx().image(a, b).is_some() || self.ident(a, b) == Some(k::NONE)) {
                source = Some(Val::raw(self.save(a, b)));
                if stage > 0 {
                    stage = 3;
                }
            } else {
                return false;
            }
            if stage == 3 {
                // スラッシュのあとの並びが終わった。あとは source と repeat だけ
                stage = 4;
            }
            j += 1;
            if stage == 4 {
                while j < p.1 {
                    let (a, b) = p.0[j];
                    if repeat.is_none() && self.border_image_repeat(a, b).is_some() {
                        repeat = self.border_image_repeat(a, b);
                    } else if source.is_none() && (self.cx().image(a, b).is_some() || self.ident(a, b) == Some(k::NONE)) {
                        source = Some(Val::raw(self.save(a, b)));
                    } else {
                        return false;
                    }
                    j += 1;
                }
            }
        }
        if p.1 == 0 {
            return false;
        }
        let kw0 = Val::kw(0);
        let mut vals = [kw0; 3];
        for (n, span) in spans.iter().enumerate() {
            if let Some((a, b)) = *span {
                vals[n] = Val::raw(self.save(a, b));
            }
        }
        self.push(Prop::BorderImageSource, source.unwrap_or(kw0));
        self.push(Prop::BorderImageSlice, vals[0]);
        self.push(Prop::BorderImageWidth, vals[1]);
        self.push(Prop::BorderImageOutset, vals[2]);
        self.push(Prop::BorderImageRepeat, Val::int(repeat.unwrap_or(0)));
        true
    }

    fn list_style(&mut self, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        let (mut ty, mut pos) = (None, None);
        let mut image = None;
        let mut nones = 0;
        for &(a, b) in &p.0[..p.1] {
            if self.ident(a, b) == Some(k::NONE) {
                nones += 1;
            } else if pos.is_none()
                && let Some(v) = self.keyword(st::ListStylePosition::TABLE, a, b)
            {
                pos = Some(v);
            } else if ty.is_none()
                && let Some(v) = self.keyword(st::ListStyleType::TABLE, a, b)
            {
                ty = Some(v);
            } else if ty.is_none() && self.tk.toks[a].kind == Tk::String && a + 1 == b {
                ty = Some(Val::raw(self.save(a, b)));
            } else if image.is_none() && self.cx().image(a, b).is_some() {
                image = Some(Val::raw(self.save(a, b)));
            } else {
                return false;
            }
        }
        if p.1 == 0 || nones > 2 {
            return false;
        }
        // none は、種類が指定されていなければ種類に当てる
        let none = Val::kw(st::ListStyleType::None as i32);
        self.push(Prop::ListStyleType, ty.unwrap_or(if nones > 0 { none } else { Val::kw(0) }));
        self.push(Prop::ListStylePosition, pos.unwrap_or(Val::kw(0)));
        self.push(Prop::ListStyleImage, image.unwrap_or(Val::kw(0)));
        true
    }

    // 「/」で区切る
    fn split_slash(&self, lo: usize, hi: usize) -> ([(usize, usize); 4], usize) {
        let toks = &self.tk.toks;
        let mut out = ([(0, 0); 4], 0);
        let mut start = lo;
        let mut i = lo;
        while i <= hi {
            if i == hi || toks[i].is_delim(b'/') {
                if out.1 < 4 {
                    out.0[out.1] = (start, i);
                }
                out.1 += 1;
                start = i + 1;
                if i == hi {
                    break;
                }
                i += 1;
            } else {
                i = next(toks, i, hi);
            }
        }
        out
    }

    // grid-row / grid-column / grid-area: 「/」区切りの線
    fn grid_lines(&mut self, props: &[Prop], lo: usize, hi: usize) -> bool {
        let (parts, n) = self.split_slash(lo, hi);
        if n == 0 || n > props.len() {
            return false;
        }
        let mut vals = [None; 4];
        for i in 0..n {
            vals[i] = self.longhand(props[i], parts[i].0, parts[i].1);
            if vals[i].is_none() {
                return false;
            }
        }
        // 省かれた線は、もとになる線が名前だけなら同じ名前、そうでなければ auto。
        // grid-area では、列の始まりと行の終わりは行の始まりに、列の終わりは列の始まりに倣う
        let mut named = [false; 4];
        for i in 0..n {
            let (a, b) = trim(&self.tk.toks, parts[i].0, parts[i].1);
            named[i] = a + 1 == b && self.tk.toks[a].kind == Tk::Ident && !matches!(self.atom(a), k::AUTO | k::SPAN);
        }
        for i in n..props.len() {
            let from = if i == 3 { 1 } else { 0 };
            named[i] = named[from];
            vals[i] = if named[from] { vals[from] } else { Some(self.raw_str("auto")) };
        }
        for (i, &prop) in props.iter().enumerate() {
            if let Some(v) = vals[i] {
                self.push(prop, v);
            }
        }
        true
    }

    pub(super) fn raw_str(&mut self, s: &str) -> Val {
        Val::raw(self.texts.add(s) | self.tag)
    }

    // grid-template: none | 行 / 列 | [名前]? "領域" 大きさ? ... [/ 列]?
    fn grid_template(&mut self, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        if self.ident(lo, hi) == Some(k::NONE) {
            let none = self.raw_str("none");
            self.push(Prop::GridTemplateRows, none);
            self.push(Prop::GridTemplateColumns, none);
            self.push(Prop::GridTemplateAreas, none);
            return true;
        }
        let (parts, n) = self.split_slash(lo, hi);
        if n == 0 || n > 2 {
            return false;
        }
        let has_string = (parts[0].0..parts[0].1).any(|i| toks[i].kind == Tk::String);
        if !has_string {
            if n != 2 {
                return false;
            }
            let (Some(rows), Some(cols)) = (
                self.longhand(Prop::GridTemplateRows, parts[0].0, parts[0].1),
                self.longhand(Prop::GridTemplateColumns, parts[1].0, parts[1].1),
            ) else {
                return false;
            };
            let none = self.raw_str("none");
            self.push(Prop::GridTemplateRows, rows);
            self.push(Prop::GridTemplateColumns, cols);
            self.push(Prop::GridTemplateAreas, none);
            return true;
        }
        // 文字列（領域）と、それ以外（線の名前と行の大きさ）に分けて組み立て直す
        let mut areas = String::new();
        let mut rows = String::new();
        let mut i = skip_ws(toks, parts[0].0, parts[0].1);
        let mut pending_size = false;
        // 続いている [名前] の数
        let mut names = 0;
        while i < parts[0].1 {
            let end = next(toks, i, parts[0].1);
            let s = self.src.get(toks[i].start as usize..toks[end - 1].end as usize).unwrap_or("");
            names = if toks[i].kind == Tk::LBracket { names + 1 } else { 0 };
            match toks[i].kind {
                Tk::String => {
                    if pending_size {
                        rows.push_str("auto ");
                    }
                    areas.push_str(s);
                    areas.push(' ');
                    pending_size = true;
                }
                Tk::LBracket => {
                    if pending_size {
                        rows.push_str("auto ");
                        pending_size = false;
                    }
                    // 前の行の終わりと次の行の始まりの名前は、1 つの組にする
                    match (names, rows.trim_end().strip_suffix(']').map(str::len)) {
                        (2, Some(end)) if !areas.is_empty() => {
                            rows.truncate(end);
                            rows.push(' ');
                            rows.push_str(&s[1..]);
                        }
                        (1, _) => rows.push_str(s),
                        _ => return false,
                    }
                    rows.push(' ');
                }
                _ => {
                    if !pending_size {
                        return false;
                    }
                    rows.push_str(s);
                    rows.push(' ');
                    pending_size = false;
                }
            }
            i = skip_ws(toks, end, parts[0].1);
        }
        if names > 1 {
            return false;
        }
        if pending_size {
            rows.push_str("auto");
        }
        let cols = if n == 2 {
            match self.longhand(Prop::GridTemplateColumns, parts[1].0, parts[1].1) {
                Some(v) => v,
                None => return false,
            }
        } else {
            self.raw_str("none")
        };
        // 組み立てた文字列を検査する
        let mut tk = Tokens::new();
        for (s, areas_prop) in [(&areas, true), (&rows, false)] {
            tk.tokenize(s);
            self.scratch.clear();
            let mut cx = Cx { src: s, tk: &tk, units: &Units::DEFAULT, current: None, arena: self.scratch, ops: self.ops };
            let ok = if areas_prop {
                cx.template_areas(0, tk.toks.len()).is_some()
            } else {
                cx.track_list(0, tk.toks.len()).is_some()
            };
            if !ok {
                return false;
            }
        }
        let (rows, areas) = (self.raw_str(&rows), self.raw_str(&areas));
        self.push(Prop::GridTemplateRows, rows);
        self.push(Prop::GridTemplateColumns, cols);
        self.push(Prop::GridTemplateAreas, areas);
        true
    }

    // grid: grid-template の書き方か、auto-flow を含む書き方
    fn grid(&mut self, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        let flow_at = (lo..hi).find(|&i| toks[i].kind == Tk::Ident && self.atom(i) == k::AUTO_FLOW);
        let auto = self.raw_str("auto");
        let none = self.raw_str("none");
        let Some(_) = flow_at else {
            let at = self.out.len();
            if !self.grid_template(lo, hi) {
                self.out.truncate(at);
                return false;
            }
            self.push(Prop::GridAutoRows, auto);
            self.push(Prop::GridAutoColumns, auto);
            self.push(Prop::GridAutoFlow, Val::kw(0));
            return true;
        };
        let (parts, n) = self.split_slash(lo, hi);
        if n != 2 {
            return false;
        }
        // auto-flow がある側: auto-flow dense? 大きさ?
        let flow_side = |s: &mut Self, lo: usize, hi: usize| -> Option<(bool, Option<Val>, bool)> {
            let p = s.parts(lo, hi)?;
            let mut i = 0;
            let mut dense = false;
            let mut seen = false;
            while i < p.1 && i < 2 {
                match s.ident(p.0[i].0, p.0[i].1) {
                    Some(k::AUTO_FLOW) if !seen => seen = true,
                    Some(k::DENSE) if !dense => dense = true,
                    _ => break,
                }
                i += 1;
            }
            if !seen {
                return None;
            }
            let size = if i < p.1 { Some(s.longhand(Prop::GridAutoRows, p.0[i].0, hi)?) } else { None };
            Some((dense, size, true))
        };
        let in_rows = flow_at.is_some_and(|f| f < parts[0].1);
        if in_rows {
            let Some((dense, size, _)) = flow_side(self, parts[0].0, parts[0].1) else { return false };
            let Some(cols) = self.longhand(Prop::GridTemplateColumns, parts[1].0, parts[1].1) else { return false };
            self.push(Prop::GridTemplateRows, none);
            self.push(Prop::GridTemplateColumns, cols);
            self.push(Prop::GridTemplateAreas, none);
            self.push(Prop::GridAutoRows, size.unwrap_or(auto));
            self.push(Prop::GridAutoColumns, auto);
            self.push(Prop::GridAutoFlow, Val::kw(2 * dense as i32));
        } else {
            let Some(rows) = self.longhand(Prop::GridTemplateRows, parts[0].0, parts[0].1) else { return false };
            let Some((dense, size, _)) = flow_side(self, parts[1].0, parts[1].1) else { return false };
            self.push(Prop::GridTemplateRows, rows);
            self.push(Prop::GridTemplateColumns, none);
            self.push(Prop::GridTemplateAreas, none);
            self.push(Prop::GridAutoRows, auto);
            self.push(Prop::GridAutoColumns, size.unwrap_or(auto));
            self.push(Prop::GridAutoFlow, Val::kw(1 + 2 * dense as i32));
        }
        true
    }

    // normal | [row | column] [fill-reverse || track-reverse]?
    fn lanes_direction(&self, lo: usize, hi: usize) -> Option<i32> {
        use st::LanesDirection as D;
        let p = self.parts(lo, hi)?;
        let (first, rest) = p.0[..p.1].split_first()?;
        let mut bits = match self.ident(first.0, first.1)? {
            k::NORMAL if rest.is_empty() => return Some(0),
            k::ROW => D::ROW,
            k::COLUMN => D::COLUMN,
            _ => return None,
        };
        for &(a, b) in rest {
            let bit = match self.ident(a, b)? {
                k::FILL_REVERSE => D::FILL_REVERSE,
                k::TRACK_REVERSE => D::TRACK_REVERSE,
                _ => return None,
            };
            if bits & bit != 0 {
                return None;
            }
            bits |= bit;
        }
        Some(bits)
    }

    // grid-lanes: none | [領域 || トラック || 向き]。向きがなければ column
    fn grid_lanes(&mut self, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        // 同じ種類の続く範囲に分ける（0 領域、1 トラック、2 向き）
        let mut parts = [None::<(usize, usize)>; 3];
        let mut last = usize::MAX;
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            let end = next(toks, i, hi);
            let kind = match toks[i].kind {
                Tk::String => 0,
                Tk::Ident if matches!(self.atom(i), k::NORMAL | k::ROW | k::COLUMN | k::FILL_REVERSE | k::TRACK_REVERSE) => 2,
                _ => 1,
            };
            match &mut parts[kind] {
                Some(p) if last == kind && kind != 0 => p.1 = end,
                Some(_) => return false,
                p => *p = Some((i, end)),
            }
            last = kind;
            i = skip_ws(toks, end, hi);
        }
        let [areas, tracks, direction] = parts;
        let direction = match direction {
            Some((a, b)) => match self.lanes_direction(a, b) {
                Some(v) => v,
                None => return false,
            },
            None => st::LanesDirection::COLUMN,
        };
        let rows = direction & st::LanesDirection::ROW != 0;
        let none = self.raw_str("none");
        let tracks = match tracks {
            Some((a, b)) => match self.longhand(Prop::GridTemplateRows, a, b) {
                Some(v) => v,
                None => return false,
            },
            None => none,
        };
        let areas = match areas {
            // 行を並べるなら、領域は 1 つずつ別の行になる
            Some((a, b)) if rows => {
                if self.longhand(Prop::GridTemplateAreas, a, b).is_none() {
                    return false;
                }
                let text = self.tk.text(self.src, &toks[a]);
                let split: Vec<String> = super::complex::area_cells(text).flatten().map(|c| alloc::format!("\"{}\"", if c.is_empty() { "." } else { c })).collect();
                self.raw_str(&split.join(" "))
            }
            Some((a, b)) => match self.longhand(Prop::GridTemplateAreas, a, b) {
                Some(v) => v,
                None => return false,
            },
            None => none,
        };
        self.push(Prop::GridTemplateRows, if rows { tracks } else { none });
        self.push(Prop::GridTemplateColumns, if rows { none } else { tracks });
        self.push(Prop::GridTemplateAreas, areas);
        self.push(Prop::GridLanesDirection, Val::kw(direction));
        parts.iter().any(Option::is_some)
    }

    // max-lines: 行数と auto（順不同、どちらも 1 回まで）
    fn max_lines(&mut self, lo: usize, hi: usize) -> Option<Val> {
        let p = self.parts(lo, hi)?;
        if p.1 == 0 || p.1 > 2 {
            return None;
        }
        let (mut lines, mut auto) = (0, false);
        for &(a, b) in &p.0[..p.1] {
            if self.ident(a, b) == Some(k::AUTO) && !auto {
                auto = true;
                continue;
            }
            let t = self.tk.toks[self.single(a, b)?];
            if lines != 0 || t.kind != Tk::Number || !t.is_int() || t.val() >> 16 < 1 {
                return None;
            }
            lines = value::clamp_i32(t.val() >> 16);
        }
        Some(Val { kind: Vk::Int, aux: (auto || lines == 0) as u8, v: lines, x: 0 })
    }

    // line-clamp と -webkit-line-clamp
    fn line_clamp(&mut self, legacy_only: bool, lo: usize, hi: usize) -> bool {
        let Some(p) = self.parts(lo, hi) else { return false };
        if p.1 == 0 {
            return false;
        }
        let max_lines = |lines: i32, auto: bool| Val { kind: Vk::Int, aux: auto as u8, v: lines, x: 0 };
        if p.1 == 1 && self.ident(p.0[0].0, p.0[0].1) == Some(k::NONE) {
            self.push(Prop::MaxLines, max_lines(0, true));
            self.push(Prop::BlockEllipsis, Val::kw(0));
            self.push(Prop::Continue, Val::kw(0));
            return true;
        }
        let (mut lines, mut auto, mut ellipsis, mut legacy, mut other) = (0, false, None, false, false);
        for &(a, b) in &p.0[..p.1] {
            let Some(i) = self.single(a, b) else { return false };
            let t = self.tk.toks[i];
            match t.kind {
                Tk::Number if lines == 0 && t.is_int() && t.val() >> 16 >= 1 => {
                    lines = value::clamp_i32(t.val() >> 16);
                    other = true;
                }
                Tk::String if !legacy_only && ellipsis.is_none() => {
                    ellipsis = Some(Val::raw(self.save(a, b)));
                    other = true;
                }
                Tk::Ident => match self.atom(i) {
                    k::AUTO if !legacy_only && !auto => {
                        auto = true;
                        other = true;
                    }
                    k::NO_ELLIPSIS if !legacy_only && ellipsis.is_none() => {
                        ellipsis = Some(Val::kw(0));
                        other = true;
                    }
                    k::ELLIPSIS if !legacy_only && ellipsis.is_none() => {
                        ellipsis = Some(Val::kw(1));
                        other = true;
                    }
                    k::_WEBKIT_LEGACY if !legacy_only && !legacy => legacy = true,
                    _ => return false,
                },
                _ => return false,
            }
        }
        if !other {
            return false;
        }
        self.push(Prop::MaxLines, max_lines(lines, auto || lines == 0));
        self.push(Prop::BlockEllipsis, ellipsis.unwrap_or(Val::kw(1)));
        // -webkit-line-clamp は、display: -webkit-box とともに働く旧来の動き
        self.push(Prop::Continue, Val::kw(if legacy || legacy_only { 3 } else { 1 }));
        true
    }

    fn shorthand(&mut self, sh: Shorthand, lo: usize, hi: usize) -> bool {
        use Prop::*;
        let kw0 = Val::kw(0);
        match sh {
            Shorthand::Margin => self.sides(&SIDES[0], lo, hi),
            Shorthand::Padding => self.sides(&SIDES[1], lo, hi),
            Shorthand::Inset => self.sides(&SIDES[2], lo, hi),
            Shorthand::BorderWidth => self.sides(&SIDES[3], lo, hi),
            Shorthand::BorderStyle => self.sides(&SIDES[4], lo, hi),
            Shorthand::BorderColor => self.sides(&SIDES[5], lo, hi),
            Shorthand::Border => self.border(&[0, 1, 2, 3], lo, hi),
            Shorthand::BorderTop => self.border(&[0], lo, hi),
            Shorthand::BorderRight => self.border(&[1], lo, hi),
            Shorthand::BorderBottom => self.border(&[2], lo, hi),
            Shorthand::BorderLeft => self.border(&[3], lo, hi),
            Shorthand::BorderInline => self.border(&[3, 1], lo, hi),
            Shorthand::BorderBlock => self.border(&[0, 2], lo, hi),
            Shorthand::BorderInlineWidth => self.pair(BorderLeftWidth, BorderRightWidth, lo, hi),
            Shorthand::BorderBlockWidth => self.pair(BorderTopWidth, BorderBottomWidth, lo, hi),
            Shorthand::BorderInlineStyle => self.pair(BorderLeftStyle, BorderRightStyle, lo, hi),
            Shorthand::BorderBlockStyle => self.pair(BorderTopStyle, BorderBottomStyle, lo, hi),
            Shorthand::BorderInlineColor => self.pair(BorderLeftColor, BorderRightColor, lo, hi),
            Shorthand::BorderBlockColor => self.pair(BorderTopColor, BorderBottomColor, lo, hi),
            Shorthand::BorderRadius => self.border_radius(lo, hi),
            Shorthand::Outline => self.any_order(&[OutlineStyle, OutlineWidth, OutlineColor], &[kw0, Val::px(3 * PX), Val::color(ColorValue::Current)], lo, hi),
            Shorthand::Background => self.image_layers(lo, hi, false),
            Shorthand::Mask => self.image_layers(lo, hi, true),
            Shorthand::BackgroundPosition => {
                if self.cx().positions(lo, hi).is_none() {
                    return false;
                }
                let v = Val { aux: 1, ..Val::raw(self.save(lo, hi)) };
                self.push(BackgroundPositionX, v);
                self.push(BackgroundPositionY, v);
                true
            }
            Shorthand::Font => self.font(lo, hi),
            Shorthand::FontVariant => self.font_variant(lo, hi),
            Shorthand::FontSynthesis => self.font_synthesis(lo, hi),
            Shorthand::WhiteSpace => self.white_space(lo, hi),
            Shorthand::TextWrap => self.any_order(&[TextWrapMode, TextWrapStyle], &[kw0, kw0], lo, hi),
            Shorthand::Container => self.container(lo, hi),
            Shorthand::Animation | Shorthand::Transition => self.motion(sh == Shorthand::Animation, lo, hi),
            Shorthand::AnimationRange => self.animation_range(lo, hi),
            Shorthand::Flex => self.flex(lo, hi),
            Shorthand::FlexFlow => self.any_order(&[FlexDirection, FlexWrap], &[kw0, kw0], lo, hi),
            Shorthand::Gap => self.pair(RowGap, ColumnGap, lo, hi),
            Shorthand::ContainIntrinsicSize => {
                let Some(p) = self.parts(lo, hi) else { return false };
                // auto L は L だけを使う（覚えない）
                let mut v: Vec<(usize, usize)> = Vec::new();
                let mut i = 0;
                while i < p.1 {
                    if self.ident(p.0[i].0, p.0[i].1) == Some(k::AUTO) && i + 1 < p.1 {
                        i += 1;
                    }
                    v.push(p.0[i]);
                    i += 1;
                }
                if v.is_empty() || v.len() > 2 {
                    return false;
                }
                let Some(a) = self.longhand(ContainIntrinsicWidth, v[0].0, v[0].1) else { return false };
                let Some(b) = (if v.len() == 2 { self.longhand(ContainIntrinsicHeight, v[1].0, v[1].1) } else { Some(a) }) else { return false };
                self.push(ContainIntrinsicWidth, a);
                self.push(ContainIntrinsicHeight, b);
                true
            }
            Shorthand::Columns => self.columns(lo, hi),
            Shorthand::ColumnRule => {
                let Some(p) = self.parts(lo, hi) else { return false };
                if p.1 == 0 || p.1 > 3 {
                    return false;
                }
                let (mut width, mut style, mut color) = (None, None, None);
                for &(a, b) in &p.0[..p.1] {
                    if style.is_none()
                        && let Some(v) = self.keyword(st::LineStyle::TABLE, a, b)
                    {
                        style = Some(v);
                    } else if width.is_none()
                        && let Some(v) = self.line_width(a, b)
                    {
                        width = Some(v);
                    } else if color.is_none()
                        && let Some(v) = self.color(a, b)
                    {
                        color = Some(v);
                    } else {
                        return false;
                    }
                }
                self.push(ColumnRuleWidth, width.unwrap_or(Val::px(3 * PX)));
                self.push(ColumnRuleStyle, style.unwrap_or(Val::kw(0)));
                self.push(ColumnRuleColor, color.unwrap_or(Val::color(ColorValue::Current)));
                true
            }
            Shorthand::GridTemplate => self.grid_template(lo, hi),
            Shorthand::Grid => self.grid(lo, hi),
            Shorthand::GridLanes => self.grid_lanes(lo, hi),
            Shorthand::GridRow => self.grid_lines(&[GridRowStart, GridRowEnd], lo, hi),
            Shorthand::GridColumn => self.grid_lines(&[GridColumnStart, GridColumnEnd], lo, hi),
            Shorthand::GridArea => self.grid_lines(&[GridRowStart, GridColumnStart, GridRowEnd, GridColumnEnd], lo, hi),
            Shorthand::PlaceContent => self.pair(AlignContent, JustifyContent, lo, hi),
            Shorthand::PlaceItems => self.pair(AlignItems, JustifyItems, lo, hi),
            Shorthand::PlaceSelf => self.pair(AlignSelf, JustifySelf, lo, hi),
            Shorthand::Overflow => self.pair(OverflowX, OverflowY, lo, hi),
            Shorthand::TextDecoration => self.text_decoration(lo, hi),
            Shorthand::ListStyle => self.list_style(lo, hi),
            Shorthand::BorderImage => self.border_image(lo, hi),
            Shorthand::BorderSpacing => self.pair(BorderSpacingX, BorderSpacingY, lo, hi),
            Shorthand::MarginInline => self.pair(MarginLeft, MarginRight, lo, hi),
            Shorthand::MarginBlock => self.pair(MarginTop, MarginBottom, lo, hi),
            Shorthand::PaddingInline => self.pair(PaddingLeft, PaddingRight, lo, hi),
            Shorthand::PaddingBlock => self.pair(PaddingTop, PaddingBottom, lo, hi),
            Shorthand::InsetInline => self.pair(Left, Right, lo, hi),
            Shorthand::InsetBlock => self.pair(Top, Bottom, lo, hi),
            // all は initial などの共通キーワードだけを取る
            Shorthand::LineClamp => self.line_clamp(false, lo, hi),
            Shorthand::WebkitLineClamp => self.line_clamp(true, lo, hi),
            Shorthand::All => false,
        }
    }

    /// プロパティ（番号で指定）の値を解釈して out に足す。var() を置き換えた後の値にも使う
    pub fn property(&mut self, code: u16, lo: usize, hi: usize) -> bool {
        if self.property_as_is(code, lo, hi) {
            return true;
        }
        // 数を 1 つのトークンとして読むところのために、数になる calc() などを数に置き換えて読み直す。整数には丸める
        [false, true].into_iter().any(|round| {
            let Some(src) = self.fold_numbers(lo, hi, round) else { return false };
            let mut tk = Tokens::new();
            tk.tokenize(&src);
            let (lo, hi) = trim(&tk.toks, 0, tk.toks.len());
            DeclParser {
                src: &src,
                tk: &tk,
                texts: &mut *self.texts,
                tag: self.tag,
                out: &mut *self.out,
                scratch: &mut *self.scratch,
                ops: &mut *self.ops,
                names: &mut *self.names,
                unsupported: None,
                quirks: self.quirks,
            }
            .property_as_is(code, lo, hi)
        })
    }

    // 数になる計算関数を数に置き換えた文字列。1 つもなければ None
    fn fold_numbers(&self, lo: usize, hi: usize, round: bool) -> Option<String> {
        let toks = &self.tk.toks;
        let (mut out, mut found, mut i) = (String::new(), false, lo);
        while i < hi {
            let t = &toks[i];
            if t.kind == Tk::Function && value::is_math(self.text(i)) {
                let end = (t.c as usize + 1).min(hi);
                // フォントの大きさなどで決まる長さを含むものは、ここでは数にできない
                let fixed = toks[i..end].iter().all(|t| {
                    t.kind != Tk::Dimension || !matches!(value::dimension(t.val(), self.tk.unit(self.src, t)), Some(Dim::Rel(..)))
                });
                let m = Math { src: self.src, tk: self.tk, units: &Units::DEFAULT, names: &|_| None };
                if let Some(v) = m.value(i, end, 0).filter(|v| fixed && v.ty == Type::Num) {
                    let v = if v.v.is_nan() { 0.0 } else { v.v.clamp(-1e9, 1e9) };
                    out.push_str(&super::serialize::number(if round { libm::floor(v + 0.5) } else { v }));
                    (found, i) = (true, end);
                    continue;
                }
            }
            out.push_str(self.src.get(t.start as usize..t.end as usize)?);
            i += 1;
        }
        found.then_some(out)
    }

    fn property_as_is(&mut self, code: u16, lo: usize, hi: usize) -> bool {
        let at = self.out.len();
        let ok = if code & 0x8000 != 0 {
            match SHORTHANDS.get((code & 0x7FFF) as usize) {
                Some(&sh) => self.shorthand(sh, lo, hi),
                None => false,
            }
        } else {
            match PROPS.get((code as usize).wrapping_sub(1)) {
                Some(&prop) => match self.longhand(prop, lo, hi) {
                    Some(v) => {
                        self.push(prop, v);
                        true
                    }
                    None => false,
                },
                None => false,
            }
        };
        if !ok {
            self.out.truncate(at);
        }
        ok
    }

    // 値の中に var() があるか（入れ子の中も見る）
    fn has_var(&self, lo: usize, hi: usize) -> bool {
        self.tk.toks[lo..hi]
            .iter()
            .any(|t| t.kind == Tk::Function && matches!(lower_atom(self.tk.text(self.src, t)), k::VAR | k::ENV))
    }

    /// 宣言 1 つ。解釈できたら out に足して true を返す
    pub fn declaration(&mut self, name: &str, lo: usize, hi: usize) -> bool {
        let at = self.out.len();
        let ok = self.declare(name, lo, hi);
        if ok && sided(name) {
            for d in &mut self.out[at..] {
                if Flow::default().knows(d.prop) {
                    d.prop |= LOGICAL;
                }
            }
        }
        ok
    }

    fn declare(&mut self, name: &str, lo: usize, hi: usize) -> bool {
        if name.starts_with("--") {
            let value = self.save(lo, hi);
            let id = self.names.custom(name);
            self.out.push(Decl { prop: PROP_CUSTOM, kind: Vk::Custom, aux: 0, v: value as i32, x: id });
            return true;
        }
        let code = property_code(name);
        if code == 0 {
            if let Some(u) = self.unsupported.as_deref_mut() {
                *u.properties.entry(name.to_ascii_lowercase()).or_insert(0) += 1;
            }
            return false;
        }
        self.quirks &= QUIRKY.iter().any(|q| name.eq_ignore_ascii_case(q));
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        let mut props: Vec<Prop> = Vec::new();
        let wide = match self.ident(lo, hi) {
            Some(k::INITIAL) => Some(WIDE_INITIAL),
            Some(k::INHERIT) => Some(WIDE_INHERIT),
            Some(k::UNSET) => Some(WIDE_UNSET),
            Some(k::REVERT) => Some(WIDE_REVERT),
            Some(k::REVERT_LAYER) => Some(WIDE_REVERT_LAYER),
            _ => None,
        };
        let pending = wide.is_none() && self.has_var(lo, hi);
        if wide.is_some() || pending {
            if code & 0x8000 != 0 {
                if let Some(&sh) = SHORTHANDS.get((code & 0x7FFF) as usize) {
                    longhands(sh, &mut props);
                }
            } else if let Some(&p) = PROPS.get(code as usize - 1) {
                props.push(p);
            }
            let text = if pending { self.save(lo, hi) } else { 0 };
            for p in props {
                self.out.push(match wide {
                    Some(w) => Decl { prop: p as u16, kind: Vk::Wide, aux: 0, v: w, x: 0 },
                    None => Decl { prop: p as u16, kind: Vk::Pending, aux: 0, v: code as i32, x: text },
                });
            }
            return true;
        }
        if self.property(code, lo, hi) {
            return true;
        }
        if let Some(u) = self.unsupported.as_deref_mut() {
            let name = if code & 0x8000 != 0 {
                SHORTHAND_NAMES.get((code & 0x7FFF) as usize).copied().unwrap_or("")
            } else {
                super::props_gen::PROP_NAMES.get(code as usize - 1).copied().unwrap_or("")
            };
            *u.values.entry(name).or_insert(0) += 1;
            if u.samples.len() < 100 && lo < hi {
                let toks = &self.tk.toks;
                let text = self.src.get(toks[lo].start as usize..toks[hi - 1].end as usize).unwrap_or("");
                u.samples.push((name, text.chars().take(80).collect()));
            }
        }
        false
    }
}

use super::props_gen::SHORTHAND_NAMES;

const _: () = assert!(PROP_COUNT < LOGICAL as usize && size_of::<Decl>() == 12);
