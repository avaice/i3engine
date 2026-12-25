//! Kingy のブラウザ用フォント。アウトラインのフォント（TrueType・CFF・WOFF）を読み、字幅を測り、字を描く。
//! 内蔵のフォント（system/fonts/ の sans.ttf・mono.ttf と、そこにない字の emoji.ttf など）は add で渡す
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod brotli;
mod cff;
mod brotli_tables;
mod color;
mod draw;
mod inflate;
mod rast;
mod script;
mod sfnt;
mod shape;
mod var;
mod web;
mod woff2;

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::Cell;

use script::EXTRAS;
use sfnt::Sfnt;
use web::{Entry, Web};

pub use draw::{Rect, Target};
pub use script::{is_rtl, rtl};
pub use web::{Link, OutlineId, OutlineInfo};

/// 幅と x の位置の単位。1px が 64
pub const UNIT: i32 = 64;

/// font() で作る一番大きな字（px）。これより大きくは描かない
pub const MAX_SIZE: u16 = 480;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub mono: bool, // 等幅（ない字は本文用の字になる）
    pub bold: bool,
    pub italic: bool,
}

/// font() が返す、書体・太さ・大きさの組
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Font(u16);

/// 行の寸法（1/64 px）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub px: i32,       // 丸めた後の大きさ（px）
    pub ascent: i32,   // 基線から上
    pub descent: i32,  // 基線から下
    pub line_gap: i32, // 行と行の間に足す分
}

/// まだ add していないファイルが要る
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing {
    file: &'static str,
}

impl Missing {
    fn builtin(mono: bool) -> Missing {
        Missing { file: if mono { "mono.ttf" } else { "sans.ttf" } }
    }

    /// 要るファイルの名前
    pub fn file(&self) -> &'static str {
        self.file
    }
}

/// add に渡したものがフォントとして読めない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

/// 可変フォントの斜体の軸の使い方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slant {
    None,
    /// ital。なければ slnt
    Italic,
    /// slnt
    Oblique,
}

struct Instance {
    style: Style,
    px: u16,
    fallback: Option<usize>, // 並びにない字を引く、内蔵のフォント（内蔵のフォント自身は None）
    ascii: [u16; 128],       // ASCII の送り幅
    metrics: Metrics,
    web: Box<Web>,
}

/// 字のない空白の幅（1/64 em）
fn blank(c: char) -> Option<i32> {
    Some(match c {
        '\u{2000}' | '\u{2002}' => 32,
        '\u{2001}' | '\u{2003}' | '\u{3000}' => 64,
        '\u{2004}' => 21,
        '\u{2005}' | '\u{205f}' => 16,
        '\u{2006}' => 11,
        '\u{2007}' => 36,
        '\u{2008}' => 18,
        '\u{2009}' | '\u{202f}' => 13,
        '\u{200a}' => 6,
        '\t' | '\n' | '\r' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' => 0,
        '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}' => 0, // 異体字セレクタ
        _ => return None,
    })
}

/// 字の絵。左上の画素は (字を置く x + left, 基線 - top)
pub struct Glyph<'a> {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub data: &'a [u8], // 濃さ（0〜255）。1行が width 個
}

/// 字の間（1/64 px）。letter は字ごと、word は空白ごとに足す
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spacing {
    pub letter: i32,
    pub word: i32,
}

impl Spacing {
    fn after(self, c: char) -> i32 {
        self.letter + if matches!(c, ' ' | '\u{a0}') { self.word } else { 0 }
    }
}

pub struct Fonts {
    outlines: Vec<Sfnt>,
    builtin: [Option<OutlineId>; 2], // 内蔵のフォント（本文、等幅）
    wanted: Option<bool>,            // 最後に Missing で頼んだもの（等幅か）
    extras: [Option<OutlineId>; EXTRAS.len()],
    lacking: Cell<u8>, // 字が出てきたのに、まだ読んでいない EXTRAS（番号の bit）
    flat: bool,
    shapes: Vec<Entry>,
    /// outlines と同じ並びの、縦書きの字の形の規則（まだ調べていないものは None）
    verts: Vec<Option<shape::Shape>>,
    web_bytes: usize, // 作って覚えている字の大きさ
    fonts: Vec<Instance>,
    run: Vec<(usize, usize, i32)>, // 描く字（フォント・字の番号・送り幅）
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

impl Fonts {
    pub fn new() -> Fonts {
        Fonts { outlines: Vec::new(), builtin: [None; 2], wanted: None, extras: [None; EXTRAS.len()], lacking: Cell::new(0), flat: false, shapes: Vec::new(), verts: Vec::new(), web_bytes: 0, fonts: Vec::new(), run: Vec::new() }
    }

    /// 内蔵のフォントのファイルの中身を渡す。font() が Missing を返したら、そのファイルを読んで渡す
    pub fn add(&mut self, data: impl Into<Cow<'static, [u8]>>) -> Result<(), Invalid> {
        let sfnt = Sfnt::open_shared(data.into()).ok_or(Invalid)?;
        if self.wanted.is_none() && self.lacking.get() != 0 {
            self.add_extra(self.lacking.get().trailing_zeros() as usize, sfnt);
            return Ok(());
        }
        let mono = self.wanted.take().unwrap_or(sfnt.mono);
        if self.builtin[mono as usize].is_none() {
            self.outlines.push(sfnt);
            self.builtin[mono as usize] = Some(OutlineId(self.outlines.len() as u32 - 1));
        }
        Ok(())
    }

    /// 引いた字のうち、内蔵のフォントのどれにもなかったものが要るファイル。add で渡して、幅を測り直す
    pub fn missing(&self) -> Option<Missing> {
        let lacking = self.lacking.get();
        (lacking != 0).then(|| Missing { file: EXTRAS[lacking.trailing_zeros() as usize] })
    }

    /// 絵文字も、draw に渡した 1 色で描く（影や切り抜きの形をとるとき）
    pub fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
    }

    /// px（画面の倍率を掛けた後の画素数）の大きさの、内蔵のフォント
    pub fn font(&mut self, style: Style, px: u32) -> Result<Font, Missing> {
        let px = px.clamp(1, MAX_SIZE as u32) as u16;
        #[cfg(feature = "core-text")]
        return self.system_font(style, px);
        #[cfg(not(feature = "core-text"))]
        self.builtin_font(style, px)
    }

    pub fn metrics(&self, font: Font) -> Metrics {
        match self.fonts.get(font.0 as usize) {
            Some(font) => font.metrics,
            None => Metrics { px: 0, ascent: 0, descent: 0, line_gap: 0 },
        }
    }

    // c を描くときに使う (フォント, 字の番号, 送り幅)。並びにない字は内蔵のフォントから引く
    #[inline]
    fn find(&self, font: usize, c: char) -> (usize, usize, i32) {
        let web = &self.fonts[font].web;
        if let Some(found) = web.seen.borrow().get(c) {
            return found;
        }
        let found = self.lookup(font, c);
        web.seen.borrow_mut().set(c, found);
        found
    }

    fn lookup(&self, font: usize, c: char) -> (usize, usize, i32) {
        if let Some(found) = self.find_web(font, c) {
            return found;
        }
        match self.fonts[font].fallback {
            Some(fallback) => self.find(fallback, c),
            None => self.absent(font, c),
        }
    }

    // ASCII は表を1回引くだけ
    #[inline(always)]
    fn step(&self, instance: &Instance, font: Font, c: char) -> i32 {
        match instance.ascii.get(c as usize) {
            Some(&advance) => advance as i32,
            None => self.find(font.0 as usize, c).2,
        }
    }

    /// c の送り幅（1/64 px）
    #[inline]
    pub fn advance(&self, font: Font, c: char) -> i32 {
        let Some(instance) = self.fonts.get(font.0 as usize) else { return 0 };
        self.step(instance, font, c)
    }

    /// text の幅（1/64 px）
    pub fn width(&self, font: Font, text: &str) -> i32 {
        self.width_spaced(font, text, Spacing::default())
    }

    /// 字の間を空けた text の幅（1/64 px）
    pub fn width_spaced(&self, font: Font, text: &str, spacing: Spacing) -> i32 {
        let Some(instance) = self.fonts.get(font.0 as usize) else { return 0 };
        let width: i64 = if self.shapes(font) || script::complex(text) {
            self.place(font.0 as usize, text, spacing).iter().map(|p| p.advance as i64).sum()
        } else {
            text.chars().map(|c| (self.step(instance, font, c) + spacing.after(c)) as i64).sum()
        };
        width.clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }

    /// text の先頭から、幅 max（1/64 px）に入る所までの (バイト数, 幅)
    pub fn fit(&self, font: Font, text: &str, max: i32) -> (usize, i32) {
        let Some(instance) = self.fonts.get(font.0 as usize) else { return (0, 0) };
        let mut width = 0i32;
        if self.shapes(font) || script::complex(text) {
            // 空白をまたぐ合字やカーニングは行わない（each と同じ区切り）。
            // 長い行を切り抜くとき、入らないと分かった後の単語は調整しない。
            let mut start = 0;
            while start < text.len() {
                let rest = &text[start..];
                let end = if rest.len() > 256 && max != i32::MAX {
                    rest.as_bytes()[128..].iter().position(|&b| b == b' ').map_or(text.len(), |i| start + 129 + i)
                } else {
                    text.len()
                };
                for p in self.place(font.0 as usize, &text[start..end], Spacing::default()) {
                    if width.saturating_add(p.advance) > max {
                        return (start + p.at, width);
                    }
                    width += p.advance;
                }
                start = end;
            }
            return (text.len(), width);
        }
        for (at, c) in text.char_indices() {
            let advance = self.step(instance, font, c);
            if width.saturating_add(advance) > max {
                return (at, width);
            }
            width += advance;
        }
        (text.len(), width)
    }

    /// text を、左端 x（1/64 px）・基線 y（px）から color（0x00RRGGBB）で描く。次の字の x を返す。
    /// 字の位置は画素に丸める
    pub fn draw(&mut self, target: &mut Target, font: Font, x: i32, y: i32, color: u32, text: &str) -> i32 {
        self.draw_spaced(target, font, x, y, color, text, Spacing::default())
    }

    /// 字の間を空けて描く
    #[allow(clippy::too_many_arguments)]
    pub fn draw_spaced(&mut self, target: &mut Target, font: Font, x: i32, y: i32, color: u32, text: &str, spacing: Spacing) -> i32 {
        if font.0 as usize >= self.fonts.len() {
            return x;
        }
        let clip = target.clip.within(target);
        // 描ける所がないか、行ごと切り抜きの外なら、字を引かずに幅だけ進める（字は基線から上に 2em、下に 1em を超えない）
        let px = self.fonts[font.0 as usize].metrics.px;
        let empty = clip.x0 >= clip.x1 || clip.y0 >= clip.y1;
        if empty || y.saturating_sub(2 * px) >= clip.y1 || y.saturating_add(px) <= clip.y0 {
            return x.saturating_add(self.width_spaced(font, text, spacing));
        }
        let mut pen = x;
        let mut run = core::mem::take(&mut self.run);
        run.clear();
        if self.shapes(font) || script::complex(text) {
            self.run = run;
            return self.draw_placed(target, clip, font.0 as usize, (x, y), color, text, spacing);
        }
        run.extend(text.chars().map(|c| {
            let (font, index, advance) = self.find(font.0 as usize, c);
            (font, index, advance + spacing.after(c))
        }));
        for &(font, index, advance) in &run {
            self.draw_glyph(target, clip, font, index, pen, y, color);
            pen = pen.saturating_add(advance);
        }
        self.run = run;
        pen
    }

    // 字の形と位置を決めて描く。次の字の x を返す
    #[allow(clippy::too_many_arguments)]
    fn draw_placed(&mut self, target: &mut Target, clip: Rect, font: usize, (x, y): (i32, i32), color: u32, text: &str, spacing: Spacing) -> i32 {
        let placed = self.place(font, text, spacing);
        let mut order: Vec<usize> = (0..placed.len()).collect();
        if script::rtl(text) {
            let chars: Vec<char> = placed.iter().filter_map(|p| text[p.at..].chars().next()).collect();
            order = script::visual(&chars);
        }
        let mut pens = alloc::vec![x; placed.len()];
        let mut pen = x;
        for i in order {
            pens[i] = pen;
            pen = pen.saturating_add(placed[i].advance);
        }
        let mut at: Vec<(i32, i32)> = Vec::with_capacity(placed.len());
        for (p, &pen) in placed.iter().zip(&pens) {
            // 印は、付く字からの位置に置く
            let on = p.on.and_then(|(base, dx, dy)| at.get(base).map(|b: &(i32, i32)| (b.0.saturating_add(dx), b.1.saturating_sub(dy))));
            at.push(on.unwrap_or((pen, y.saturating_mul(UNIT))));
        }
        for (p, (x, y)) in placed.iter().zip(at) {
            self.draw_glyph(target, clip, p.font, p.index, x, y.saturating_add(UNIT / 2) >> 6, color);
        }
        pen
    }

    /// c の絵。描くものがなければ None
    pub fn glyph(&mut self, font: Font, c: char) -> Option<Glyph<'_>> {
        if font.0 as usize >= self.fonts.len() {
            return None;
        }
        let (font, index, _) = self.find(font.0 as usize, c);
        self.make_web(font, index);
        self.picture(font, index)
    }

    /// 作って覚えている字を捨てる（次に描くときに作り直す）
    pub fn forget(&mut self) {
        self.forget_web();
    }

    /// 使うフォントとその代替フォントを残し、ほかのフォントと作って覚えている字を捨てる。
    /// 番号が変わるので、呼び出し前に取得した Font は引き直す。
    pub fn trim(&mut self, mut keep: impl FnMut(Font) -> bool) {
        // 代替フォントは先に作られる。後ろから見ると、残したフォントの参照だけを調べればよい。
        for index in (0..self.fonts.len()).rev() {
            let needed = self.fonts[index + 1..].iter().any(|font| font.fallback == Some(index));
            if keep(Font(index as u16)) || needed {
                continue;
            }
            self.fonts.remove(index);
            for font in &mut self.fonts[index..] {
                if let Some(fallback) = &mut font.fallback
                    && *fallback > index
                {
                    *fallback -= 1;
                }
            }
        }
        // 字を引いた結果は、フォントの番号を持っている
        self.forget_found();
        self.forget();
        self.run = Vec::new();
    }

    /// 使っているメモリ（バイト）の (読み込んだフォント, 作って覚えている字)
    pub fn memory(&self) -> (usize, usize) {
        (self.outlines.iter().map(|o| o.bytes()).sum(), self.web_bytes)
    }
}
