// アウトラインのフォント（内蔵のフォント、Web フォント、インストール済みフォント）。字ごとに並びを前から引き、
// どれにもなければ内蔵のフォントに落ちる
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use core::cell::RefCell;
use alloc::string::String;
use alloc::vec::Vec;

use crate::draw::Rect;
use crate::sfnt::{Contours, Sfnt};
use crate::shape::{Item, Shape};
use crate::script::{self, EMOJI};
use crate::{Font, Fonts, Glyph, Instance, Invalid, Metrics, Missing, Slant, Spacing, Style, Target, rast};

/// 作って覚えておく字の大きさの合計の上限（バイト）。超えたら全部捨てる
const CACHE_LIMIT: usize = 4 << 20;
// 絵がこれより大きい字は、捨てたあとも左右の端を覚えておく（バイト）
const LARGE: usize = 4096;
#[cfg(feature = "core-text")]
mod system;
const MAX_PX: u32 = 1000;
const SKEW: i64 = 64; // 斜体を作るときの傾き（1/256。0.25）

/// どの面にもない字の番号。何も描かない（0 は「字がない」ときの印を描く）
const BLANK: usize = 1 << 24;

/// 前の字にまとめた字の送り幅
const JOINED: i32 = i32::MIN;

/// 並べた字の 1 つ
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    /// 始まりの byte
    pub at: usize,
    pub font: usize,
    pub index: usize,
    pub advance: i32,
    /// 重ねて置く印なら、付く字の番号と、そこからの (右, 上)（1/64 px）
    pub on: Option<(usize, i32, i32)>,
}

/// add_outline が返す、読み込んだフォントの番号
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutlineId(pub u32);

/// 読み込んだフォントの名前と性質
pub struct OutlineInfo<'a> {
    /// family 名（小文字）
    pub families: &'a [String],
    /// フルネームと PostScript 名（小文字）
    pub names: &'a [String],
    pub weight: u16,
    /// 可変フォントの、太さの範囲
    pub weights: Option<(u16, u16)>,
    pub italic: bool,
    pub mono: bool,
}

/// 字を引く先の 1 つ。outline が None なら、まだ読み込み中（その範囲の字は何も描かず、内蔵のフォントの幅になる）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub outline: Option<OutlineId>,
    /// 使うコードポイントの範囲（両端を含む）。空なら全部
    pub ranges: Vec<(u32, u32)>,
    /// 斜体の絵がないので傾けて作る
    pub synthetic_italic: bool,
    /// 太字の絵がないので太らせて作る
    pub synthetic_bold: bool,
    /// 可変フォントの軸の位置（Fonts::coords）
    pub coords: Vec<i16>,
    /// OpenType の機能の指定（名前, 値）。同じ名前なら後ろのものが勝つ
    pub features: Vec<(u32, i32)>,
}

/// フォントごとの、合字と字の間の規則
pub(crate) struct Entry {
    outline: OutlineId,
    coords: Vec<i16>,
    features: Vec<(u32, i32)>,
    shape: Shape,
}

pub(crate) struct Web {
    links: Vec<Link>,
    /// links と同じ並びの、Fonts::shapes の番号（何もしないなら None）
    shapes: Vec<Option<u32>>,
    cache: Cache,
    pub(crate) seen: RefCell<Seen>,
}

/// 作った字の絵（字の番号 → 絵）
#[derive(Default)]
struct Cache {
    root: Vec<u16>, // 字の番号 >> 8 → pages の番号 + 1
    pages: Vec<Box<[u32; 256]>>, // 字の番号 & 0xFF → glyphs の番号 + 1
    glyphs: Vec<Cached>,
    /// 大きな絵の、左の端と幅。絵を捨てても残し、描く範囲の外にあるなら作り直さない
    spans: BTreeMap<usize, (i32, usize)>,
}

impl Cache {
    // 絵だけを捨てる
    fn evict(&mut self) {
        *self = Cache { spans: core::mem::take(&mut self.spans), ..Cache::default() };
    }

    #[inline]
    fn get(&self, index: usize) -> Option<&Cached> {
        let page = (*self.root.get(index >> 8)? as usize).checked_sub(1)?;
        self.glyphs.get((self.pages[page][index & 0xFF] as usize).checked_sub(1)?)
    }

    fn insert(&mut self, index: usize, cached: Cached) {
        let at = index >> 8;
        if at >= 1 << 20 || self.pages.len() >= u16::MAX as usize {
            return;
        }
        if self.root.len() <= at {
            self.root.resize(at + 1, 0);
        }
        if self.root[at] == 0 {
            self.pages.push(Box::new([0; 256]));
            self.root[at] = self.pages.len() as u16;
        }
        self.glyphs.push(cached);
        self.pages[self.root[at] as usize - 1][index & 0xFF] = self.glyphs.len() as u32;
    }

    fn clear(&mut self) {
        *self = Cache::default();
    }
}

/// 引いた字の表（コードポイント → フォント・字の番号・送り幅）。ASCII でない字を、2回目からは表を引くだけにする
#[derive(Default)]
pub(crate) struct Seen {
    root: Vec<u16>, // コードポイント >> 8 → pages の番号 + 1
    pages: Vec<Box<[Hit; 256]>>,
}

#[derive(Clone, Copy)]
struct Hit {
    font: u16, // u16::MAX は、まだ引いていない
    index: u32,
    advance: i32,
}

impl Seen {
    #[inline]
    pub(crate) fn get(&self, c: char) -> Option<(usize, usize, i32)> {
        let page = (*self.root.get(c as usize >> 8)? as usize).checked_sub(1)?;
        let hit = self.pages[page][c as usize & 0xFF];
        (hit.font != u16::MAX).then_some((hit.font as usize, hit.index as usize, hit.advance))
    }

    pub(crate) fn set(&mut self, c: char, (font, index, advance): (usize, usize, i32)) {
        let at = c as usize >> 8;
        if self.root.len() <= at {
            self.root.resize(at + 1, 0);
        }
        if self.root[at] == 0 {
            if self.pages.len() >= u16::MAX as usize {
                return;
            }
            self.pages.push(Box::new([Hit { font: u16::MAX, index: 0, advance: 0 }; 256]));
            self.root[at] = self.pages.len() as u16;
        }
        self.pages[self.root[at] as usize - 1][c as usize & 0xFF] = Hit { font: font as u16, index: index as u32, advance };
    }

    pub(crate) fn clear(&mut self) {
        *self = Seen::default();
    }
}

impl Web {
    fn new(links: Vec<Link>, shapes: Vec<Option<u32>>) -> Box<Web> {
        Box::new(Web { links, shapes, cache: Cache::default(), seen: RefCell::default() })
    }
}

struct Cached {
    left: i32,
    top: i32,
    width: usize,
    height: usize,
    data: Vec<u8>,
}

// 字の番号に、どの Link かを足したもの
fn key(link: usize, gid: u16) -> usize {
    link << 16 | gid as usize
}

// 送り幅（1/64 px）。画素に丸める。字を置く位置が画素の境目にそろい、文字列をどこで分けて描いても同じ絵になる
fn step_units(units: i32, px: u32, upem: u32) -> i32 {
    (px_units(units, px, upem) + 32) & !63
}

fn px_units(units: i32, px: u32, upem: u32) -> i32 {
    ((units as i64 * px as i64 * 64 * 2 + upem as i64) / (upem as i64 * 2)) as i32
}

impl Web {
    fn covers(link: &Link, cp: u32) -> bool {
        link.ranges.is_empty() || link.ranges.iter().any(|&(a, b)| cp >= a && cp <= b)
    }
}

/// 合成の太字で太らせる量（1/256 px）。9px まで 1/24 em、36px から 1/32 em で、間は直線でつなぐ
fn bold_extra(px: i64) -> i64 {
    px * (2731 - (px - 9).clamp(0, 27) * 683 / 27) / 256
}

impl Fonts {
    // 内蔵のフォント。等幅は、等幅のフォントにない字を本文用から引く
    #[cfg(not(feature = "core-text"))]
    pub(crate) fn builtin_font(&mut self, style: Style, px: u16) -> Result<Font, Missing> {
        let mut need = |mono: bool| {
            self.builtin[mono as usize].ok_or_else(|| {
                self.wanted = Some(mono);
                Missing::builtin(mono)
            })
        };
        let sans = need(false)?;
        let mono = if style.mono { Some(need(true)?) } else { None };
        if let Some(i) = self.fonts.iter().position(|f| f.fallback.is_none() && f.style == style && f.px == px) {
            return Ok(Font(i as u16));
        }
        if self.fonts.len() >= u16::MAX as usize {
            return Err(Missing::builtin(style.mono));
        }
        let weight = if style.bold { 700 } else { 400 };
        let links: Vec<Link> = mono
            .into_iter()
            .chain([sans])
            .map(|o| {
                let s = &self.outlines[o.0 as usize];
                let used = s.weights().map_or(s.weight, |(low, high)| weight.clamp(low, high));
                Link {
                    outline: Some(o),
                    ranges: Vec::new(),
                    synthetic_italic: style.italic && !s.italic,
                    synthetic_bold: style.bold && used < 600,
                    coords: s.coords(used, px as u32, if style.italic && s.italic { Slant::Italic } else { Slant::None }, &[]),
                    features: Vec::new(),
                }
            })
            .chain(self.extras.iter().flatten().map(|&o| self.extra_link(o, style, px)))
            .collect();
        let s = &self.outlines[links[0].outline.map_or(0, |o| o.0 as usize)];
        let r = |v: i32| (px_units(v, px as u32, s.upem) + 32) & !63;
        let metrics = Metrics { px: px as i32, ascent: r(s.ascent), descent: r(s.descent), line_gap: r(s.line_gap) };
        // 内蔵のフォントは、合字や字の間の調整をしない（前後の字で形が変わる字のものは除く）
        let shapes = links.iter().map(|l| l.outline.filter(|o| self.extras.contains(&Some(*o))).and_then(|_| self.shape_of(l))).collect();
        self.fonts.push(Instance { style, px, fallback: None, ascii: [0; 128], metrics, web: Web::new(links, shapes) });
        let font = self.fonts.len() - 1;
        for c in 0..128u8 {
            let advance = self.find(font, c as char).2;
            self.fonts[font].ascii[c as usize] = advance.clamp(0, u16::MAX as i32) as u16;
        }
        Ok(Font(font as u16))
    }

    fn extra_link(&self, o: OutlineId, style: Style, px: u16) -> Link {
        let s = &self.outlines[o.0 as usize];
        let weight = if style.bold { 700 } else { 400 };
        let used = s.weights().map_or(s.weight, |(low, high)| weight.clamp(low, high));
        let colored = s.color.is_some();
        Link {
            outline: Some(o),
            ranges: Vec::new(),
            synthetic_italic: style.italic && !colored,
            synthetic_bold: style.bold && used < 600 && !colored,
            coords: s.coords(used, px as u32, Slant::None, &[]),
            features: Vec::new(),
        }
    }

    // EXTRAS の k 番目が読めた。作ってある内蔵のフォントの、並びの最後に足す
    pub(crate) fn add_extra(&mut self, k: usize, sfnt: Sfnt) {
        self.lacking.set(self.lacking.get() & !(1 << k));
        self.outlines.push(sfnt);
        let o = OutlineId(self.outlines.len() as u32 - 1);
        self.extras[k] = Some(o);
        for i in 0..self.fonts.len() {
            if self.fonts[i].fallback.is_none() {
                let link = self.extra_link(o, self.fonts[i].style, self.fonts[i].px);
                let shape = self.shape_of(&link);
                self.fonts[i].web.links.push(link);
                self.fonts[i].web.shapes.push(shape);
            }
        }
        self.forget_found();
    }

    // 字を引いた結果を捨てる
    pub(crate) fn forget_found(&mut self) {
        for f in &mut self.fonts {
            f.web.seen.get_mut().clear();
        }
    }

    // 絵文字のフォントから c を引く
    fn find_emoji(&self, font: usize, c: char) -> Option<(usize, usize, i32)> {
        let base = self.fonts[font].fallback.unwrap_or(font);
        let Some(o) = self.extras[EMOJI] else {
            self.lacking.set(self.lacking.get() | 1 << EMOJI);
            return None;
        };
        let instance = &self.fonts[base];
        let k = instance.web.links.iter().position(|l| l.outline == Some(o))?;
        let s = &self.outlines[o.0 as usize];
        let gid = s.glyph_id(c);
        (gid != 0).then(|| (base, key(k, gid), step_units(s.advance_at(gid, &[]) as i32, instance.px as u32, s.upem)))
    }

    // 内蔵のフォントにもない字。空白は幅だけ空け、ほかは「字がない」印（.notdef）
    pub(crate) fn absent(&self, font: usize, c: char) -> (usize, usize, i32) {
        let instance = &self.fonts[font];
        if let Some(width) = crate::blank(c) {
            return (font, BLANK, instance.px as i32 * width);
        }
        if let Some(k) = script::extra(c).filter(|&k| self.extras[k].is_none()) {
            self.lacking.set(self.lacking.get() | 1 << k);
        } else if script::extra(c).is_some()
            && let Some(found) = self.find_emoji(font, c)
        {
            return found;
        }
        let Some(link) = instance.web.links.first() else { return (font, BLANK, 0) };
        let Some(s) = link.outline.and_then(|o| self.outlines.get(o.0 as usize)) else { return (font, BLANK, 0) };
        (font, key(0, 0), step_units(s.advance_at(0, &link.coords) as i32, instance.px as u32, s.upem))
    }

    /// sfnt（TrueType）か WOFF 1.0 のファイルを読む。CFF のものや壊れたものは Err
    pub fn add_outline(&mut self, data: &[u8]) -> Result<OutlineId, Invalid> {
        let sfnt = Sfnt::open(data).ok_or(Invalid)?;
        if self.outlines.len() >= 4096 {
            return Err(Invalid);
        }
        self.outlines.push(sfnt);
        Ok(OutlineId(self.outlines.len() as u32 - 1))
    }

    pub fn outline_info(&self, id: OutlineId) -> Option<OutlineInfo<'_>> {
        let s = self.outlines.get(id.0 as usize)?;
        Some(OutlineInfo { families: &s.families, names: &s.names, weight: s.weight, weights: s.weights(), italic: s.italic, mono: s.mono })
    }

    /// 可変フォントの軸の位置。太さ・字の大きさ・斜体と直接の指定から決める。可変でなければ空
    pub fn coords(&self, id: OutlineId, weight: u16, px: u32, slant: Slant, settings: &[(u32, i32)]) -> Vec<i16> {
        self.outlines.get(id.0 as usize).map_or(Vec::new(), |s| s.coords(weight, px, slant, settings))
    }

    /// そのフォントに c の字があるか
    pub fn has_glyph(&self, id: OutlineId, c: char) -> bool {
        self.outlines.get(id.0 as usize).is_some_and(|s| s.glyph_id(c) != 0)
    }

    /// links を前から引く、px（整数）の大きさのフォント。ないか、ある範囲に links がなければ、内蔵のフォントになる
    pub fn web_font(&mut self, style: Style, px: u32, links: &[Link]) -> Result<Font, Missing> {
        let base = self.font(style, px)?.0 as usize;
        let links: Vec<Link> = links.iter().filter(|l| l.outline.is_none_or(|o| (o.0 as usize) < self.outlines.len())).cloned().collect();
        if links.is_empty() {
            return Ok(Font(base as u16));
        }
        let px = px.clamp(1, MAX_PX);
        if let Some(i) = self.fonts.iter().position(|f| {
            f.fallback == Some(base) && f.px as u32 == px && f.style == style && f.web.links == links
        }) {
            return Ok(Font(i as u16));
        }
        if self.fonts.len() >= u16::MAX as usize {
            return Err(Missing::builtin(style.mono));
        }
        // 縦の寸法は、最初に読めている Link のフォントのもの（unicode-range は見ない）
        let metrics = match links.iter().find_map(|l| l.outline) {
            Some(o) => {
                let s = &self.outlines[o.0 as usize];
                let r = |v: i32| (px_units(v, px, s.upem) + 32) & !63;
                Metrics { px: px as i32, ascent: r(s.ascent), descent: r(s.descent), line_gap: r(s.line_gap) }
            }
            None => self.fonts[base].metrics,
        };
        let shapes = links.iter().map(|l| self.shape_of(l)).collect();
        self.fonts.push(Instance { style, px: px as u16, fallback: Some(base), ascii: [0; 128], metrics, web: Web::new(links, shapes) });
        let font = self.fonts.len() - 1;
        for c in 0..128u8 {
            let advance = self.find(font, c as char).2;
            self.fonts[font].ascii[c as usize] = advance.clamp(0, u16::MAX as i32) as u16;
        }
        Ok(Font(font as u16))
    }

    // link の規則の番号。何もしないなら None
    fn shape_of(&mut self, link: &Link) -> Option<u32> {
        let outline = link.outline?;
        let known = self.shapes.iter().position(|e| e.outline == outline && e.coords == link.coords && e.features == link.features);
        let at = known.unwrap_or_else(|| {
            let shape = self.outlines[outline.0 as usize].shape(&link.coords, &link.features);
            self.shapes.push(Entry { outline, coords: link.coords.clone(), features: link.features.clone(), shape });
            self.shapes.len() - 1
        });
        (!self.shapes[at].shape.is_empty() || self.shapes[at].shape.has_marks()).then_some(at as u32)
    }

    /// 並びによって字の形や間が変わるフォントか（送り幅の合計が、並びの幅と同じとは限らない）
    #[inline]
    pub fn shapes(&self, font: Font) -> bool {
        self.fonts.get(font.0 as usize).is_some_and(|f| f.fallback.is_some() && f.web.shapes.iter().flatten().any(|&s| !self.shapes[s as usize].shape.is_empty()))
    }

    // text の字を、形を選び、置き換えと字の間の調整をして並べる（書いてある順）
    pub(crate) fn place(&self, font: usize, text: &str, spacing: Spacing) -> Vec<Placed> {
        let complex = script::complex(text);
        let letters = if complex { script::letters(text) } else { Vec::new() };
        let mut run: Vec<Placed> = Vec::with_capacity(text.len());
        let mut items: Vec<Item> = Vec::new();
        // 同じフォントの続きごとに調整する（空白で切る。行の折り返しで並びが変わらないように）
        let mut shape = |run: &mut [Placed], from: usize| {
            let Some(&Placed { font, index, .. }) = run.get(from) else { return };
            let (link, px) = (index >> 16, self.fonts[font].px as u32);
            let Some(e) = self.fonts[font].web.shapes.get(link).copied().flatten().map(|s| &self.shapes[s as usize]) else { return };
            let s = &self.outlines[e.outline.0 as usize];
            items.clear();
            items.extend(run[from..].iter().map(|g| Item { gid: g.index as u16, changed: false, count: 1, kern: 0, on: None }));
            e.shape.run(s.data(), &mut items, spacing.letter != 0, complex);
            for (g, i) in run[from..].iter_mut().zip(&items) {
                g.index = key(link, i.gid);
                if i.count == 0 {
                    g.advance = JOINED;
                } else if i.changed || i.kern != 0 {
                    // 字の間の調整は、送り幅に足してから画素に丸める
                    g.advance = step_units(s.advance_at(i.gid, &e.coords) as i32 + i.kern, px, s.upem) + spacing.letter;
                }
                g.on = i.on.map(|(base, dx, dy)| (from + base, px_units(dx, px, s.upem), px_units(dy, px, s.upem)));
            }
        };
        let mut from = 0;
        for (i, (at, c)) in text.char_indices().enumerate() {
            let letter = letters.get(i);
            if letter.is_some_and(|l| l.joined) {
                continue;
            }
            let emoji = letter.filter(|l| l.emoji).and_then(|_| self.find_emoji(font, c));
            let (found, index, advance) = emoji.unwrap_or_else(|| match letter {
                // 選んだ形がなければ、もとの字を使う
                Some(l) if l.c != c => {
                    let (plain, picked) = (self.find(font, c), self.find(font, l.c));
                    if picked.0 == plain.0 && picked.1 & 0xFFFF != 0 { picked } else { plain }
                }
                _ => self.find(font, c),
            });
            let own = index < BLANK && !matches!(c, ' ' | '\u{a0}');
            if from < run.len() && !(own && found == run[from].font && index >> 16 == run[from].index >> 16) {
                shape(&mut run, from);
                from = run.len();
            }
            run.push(Placed { at, font: found, index, advance: advance + spacing.after(c), on: None });
            if !own {
                from = run.len();
            }
        }
        shape(&mut run, from);
        // まとめた字を除く。印が付く字の番号も詰める
        let mut out: Vec<Placed> = Vec::with_capacity(run.len());
        let mut moved: Vec<usize> = Vec::with_capacity(run.len());
        for mut p in run {
            moved.push(out.len());
            if p.advance == JOINED {
                continue;
            }
            if complex && matches!(text[p.at..].chars().next(), Some('\u{200d}' | '\u{fe0f}')) {
                // まとまらなかったつなぎは描かない
                (p.index, p.advance) = (BLANK, 0);
            }
            p.on = p.on.map(|(base, dx, dy)| (moved[base], dx, dy));
            out.push(p);
        }
        out
    }

    /// 内蔵のフォントから引かず、font 自身（Web フォントなど）が c の字を持つか
    pub fn own_glyph(&self, font: Font, c: char) -> bool {
        self.fonts.get(font.0 as usize).is_some_and(|f| f.fallback.is_some()) && self.find_web(font.0 as usize, c).is_some()
    }

    // font の並びで c を引く。(フォント, Link と字の番号, 送り幅)
    pub(crate) fn find_web(&self, font: usize, c: char) -> Option<(usize, usize, i32)> {
        let instance = &self.fonts[font];
        let web = &instance.web;
        #[cfg(feature = "core-text")]
        if instance.fallback.is_none() {
            return Some((font, c as usize, system::advance(instance, c)));
        }
        if instance.fallback.is_none()
            && script::emoji_look(c)
            && let Some(found) = self.find_emoji(font, c)
        {
            return Some(found);
        }
        let cp = c as u32;
        for (k, link) in web.links.iter().enumerate() {
            // 記号として出す字は、絵文字のフォントより後の、記号のフォントから引く
            if !Web::covers(link, cp) || link.outline.is_some() && link.outline == self.extras[EMOJI] {
                continue;
            }
            match link.outline {
                Some(o) => {
                    let s = &self.outlines[o.0 as usize];
                    let gid = s.glyph_id(c);
                    if gid != 0 {
                        return Some((font, key(k, gid), step_units(s.advance_at(gid, &link.coords) as i32, instance.px as u32, s.upem)));
                    }
                }
                None => {
                    // 読み込み中。何も描かず、内蔵のフォントの幅だけ空ける
                    let (f, _, advance) = self.find(instance.fallback?, c);
                    return Some((f, BLANK, advance));
                }
            }
        }
        None
    }

    /// 小文字の x と大文字の H の高さ（1/64 px。分からなければ 0）。ex・cap の単位に使う
    pub fn heights(&self, font: Font) -> (i32, i32) {
        let Some(instance) = self.fonts.get(font.0 as usize) else { return (0, 0) };
        let px = instance.px as u32;
        let web = &instance.web;
        for (k, link) in web.links.iter().enumerate() {
            let Some(o) = link.outline else { continue };
            let s = &self.outlines[o.0 as usize];
            // 最初に使えるフォントは、空白を持つもの（unicode-range が空白を外していれば飛ばす）
            if s.glyph_id('x') == 0 || !Web::covers(link, 0x20) {
                continue;
            }
            let of = |c: char, units: i32| {
                if units > 0 {
                    return px_units(units, px, s.upem);
                }
                let gid = s.glyph_id(c);
                // OS/2 にないときは、字の絵の高さ
                Self::outline_glyph(&self.outlines, web, px, key(k, gid)).map_or(0, |g| g.top * 64)
            };
            return (of('x', s.x_height), of('H', s.cap_height));
        }
        match instance.fallback {
            Some(base) => self.heights(Font(base as u16)),
            None => (0, 0),
        }
    }

    // 字の絵を、まだなければ作って覚える
    pub(crate) fn make_web(&mut self, font: usize, index: usize) {
        let Fonts { outlines, fonts, .. } = self;
        let instance = &mut fonts[font];
        let web = &mut instance.web;
        if web.cache.get(index).is_some() {
            return;
        }
        #[cfg(feature = "core-text")]
        let cached = if instance.fallback.is_none() {
            system::rasterize(instance.style, instance.px, index as u32)
        } else {
            let Some(glyph) = Self::outline_glyph(outlines, web, instance.px as u32, index) else { return };
            glyph
        };
        #[cfg(not(feature = "core-text"))]
        let Some(cached) = Self::outline_glyph(outlines, web, instance.px as u32, index) else { return };
        self.cache_glyph(font, index, cached);
    }

    // 字を描く。色のついた字は、層を奥から重ねる
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_glyph(&mut self, target: &mut Target, clip: Rect, font: usize, index: usize, pen: i32, y: i32, color: u32) {
        let link = index >> 16;
        let sfnt = |fonts: &Fonts| Some(fonts.fonts[font].web.links.get(link)?.outline?.0 as usize);
        if index < BLANK
            && let Some(o) = sfnt(self)
            && let Some(table) = self.outlines[o].color
            && let Some((first, n)) = table.layers(self.outlines[o].data(), index as u16)
        {
            for i in first..first + n {
                let Some((gid, own)) = table.layer(self.outlines[o].data(), i) else { break };
                if self.outside(clip, font, key(link, gid), pen) {
                    continue;
                }
                self.make_web(font, key(link, gid));
                let color = own.filter(|_| !self.flat).unwrap_or(0xFF00_0000 | color);
                self.draw_web(target, clip, font, key(link, gid), pen, y, color, color >> 24);
            }
            return;
        }
        if self.outside(clip, font, index, pen) {
            return;
        }
        self.make_web(font, index);
        self.draw_web(target, clip, font, index, pen, y, color, 255);
    }

    // 前に作ったことのある大きな字が、左右とも clip の外にあるか
    fn outside(&self, clip: Rect, font: usize, index: usize, pen: i32) -> bool {
        let spans = &self.fonts[font].web.cache.spans;
        !spans.is_empty()
            && spans.get(&index).is_some_and(|&(left, width)| {
                let x0 = (pen.saturating_add(32) >> 6).saturating_add(left) as i64;
                x0 >= clip.x1 as i64 || x0 + width as i64 <= clip.x0 as i64
            })
    }

    pub(crate) fn picture(&self, font: usize, index: usize) -> Option<Glyph<'_>> {
        let c = self.fonts[font].web.cache.get(index).filter(|c| c.width > 0)?;
        Some(Glyph { left: c.left, top: c.top, width: c.width, data: &c.data })
    }

    fn outline_glyph(outlines: &[Sfnt], web: &Web, px: u32, index: usize) -> Option<Cached> {
        let link = web.links.get(index >> 16)?;
        let o = link.outline?;
        let s = &outlines[o.0 as usize];
        let mut contours = Contours::default();
        s.outline((index & 0xFFFF) as u16, &link.coords, &mut contours);
        let skew = if link.synthetic_italic { SKEW } else { 0 };
        let round = |v: i32| ((px_units(v, px, s.upem) + 32) >> 6) as i64;
        let fit = rast::Fit { ascent: s.ascent as i64, up: round(s.ascent), descent: s.descent as i64, down: round(s.descent) };
        let cov = rast::fill(&contours, s.upem, px, skew, Some(fit), if link.synthetic_bold { bold_extra(px as i64) } else { 0 });
        let cached = match cov {
            Some(c) => Cached { left: c.left, top: c.top, width: c.width, height: c.height, data: c.data },
            None => Cached { left: 0, top: 0, width: 0, height: 0, data: Vec::new() },
        };
        Some(cached)
    }

    fn cache_glyph(&mut self, font: usize, index: usize, cached: Cached) {
        let Fonts { fonts, web_bytes, .. } = self;
        if *web_bytes > CACHE_LIMIT {
            // 全部捨てる
            for f in fonts.iter_mut() {
                f.web.cache.evict();
            }
            *web_bytes = 0;
        }
        *web_bytes += cached.data.len() + 48;
        let cache = &mut fonts[font].web.cache;
        if cached.data.len() >= LARGE {
            cache.spans.insert(index, (cached.left, cached.width));
        }
        cache.insert(index, cached);
    }

    // 覚えた字を絵にして描く。clip は target に収まっていること
    #[allow(clippy::too_many_arguments)]
    fn draw_web(&self, target: &mut Target, clip: Rect, font: usize, index: usize, pen: i32, y: i32, color: u32, alpha: u32) {
        let Some(c) = self.fonts[font].web.cache.get(index) else { return };
        let x0 = (pen.saturating_add(32) >> 6).saturating_add(c.left) as i64;
        let y0 = y.saturating_sub(c.top) as i64;
        // 絵の中で、描く範囲
        let (i0, i1) = ((clip.x0 as i64 - x0).max(0), (clip.x1 as i64 - x0).min(c.width as i64));
        let (j0, j1) = ((clip.y0 as i64 - y0).max(0), (clip.y1 as i64 - y0).min(c.height as i64));
        if i0 >= i1 || j0 >= j1 {
            return;
        }
        let color = color & 0xFF_FFFF;
        let (ink_rb, ink_g) = (color & 0xFF_00FF, color & 0xFF00);
        for j in j0..j1 {
            let from = j as usize * c.width;
            let at = (y0 + j) as usize * target.stride + (x0 + i0) as usize;
            let (Some(row), Some(under)) = (c.data.get(from + i0 as usize..from + i1 as usize), target.pixels.get_mut(at..at + (i1 - i0) as usize)) else {
                return;
            };
            // (色 × a + 下の色 × (255 - a) + 127) / 255 を、赤と青はまとめて計算する。分岐しないので、まとめて計算できる
            for (under, &a) in under.iter_mut().zip(row) {
                let a = (a as u32 * (alpha * 257 + 1)) >> 16;
                let rest = 255 - a;
                let rb = ink_rb * a + (*under & 0xFF_00FF) * rest + 0x7F_007F;
                let g = ink_g * a + (*under & 0xFF00) * rest + 0x7F00;
                let rb = (rb + 0x01_0001 + (rb >> 8 & 0xFF_00FF)) >> 8 & 0xFF_00FF;
                let g = (g + 0x0100 + (g >> 8 & 0xFF00)) >> 8 & 0xFF00;
                *under = rb | g;
            }
        }
    }

    pub(crate) fn forget_web(&mut self) {
        for f in self.fonts.iter_mut() {
            f.web.cache.clear();
        }
        self.web_bytes = 0;
    }

    /// Web フォントの並びを持つフォントを捨てる（読み込みが進んで並びが変わるときに、古いものを残さないため）。
    /// 取得済みの Font は引き直す
    pub fn drop_web_fonts(&mut self) {
        // 作った字は、まとめて web_bytes に数えているので、内蔵のフォントのものも捨てる
        for f in self.fonts.iter_mut() {
            if f.fallback.is_some() {
                f.web.links = Vec::new();
                f.web.shapes = Vec::new();
                f.web.seen.get_mut().clear();
            }
            f.web.cache.clear();
        }
        self.web_bytes = 0;
    }

    /// 読み込んだフォントの中身を捨てる（番号は残り、字はなくなる。Web フォントを読み込んだページを離れるとき）
    pub fn release_outline(&mut self, id: OutlineId) {
        if self.builtin.contains(&Some(id)) || self.extras.contains(&Some(id)) {
            return;
        }
        if let Some(s) = self.outlines.get_mut(id.0 as usize) {
            s.release();
        }
        for e in self.shapes.iter_mut().filter(|e| e.outline == id) {
            e.shape = Shape::default();
        }
        if let Some(v) = self.verts.get_mut(id.0 as usize) {
            *v = None;
        }
        self.forget_found();
    }

    /// c の縦書きの字の形があれば、横の真ん中を x（1/64 px）、基線を y（px）に置いて描く。なければ何も描かずに false
    pub fn draw_vertical(&mut self, target: &mut Target, font: Font, x: i32, y: i32, color: u32, c: char) -> bool {
        if font.0 as usize >= self.fonts.len() {
            return false;
        }
        let (found, index, _) = self.find(font.0 as usize, c);
        if index >= BLANK {
            return false;
        }
        let instance = &self.fonts[found];
        let Some(o) = instance.web.links.get(index >> 16).and_then(|l| l.outline).map(|o| o.0 as usize) else { return false };
        if self.verts.len() <= o {
            self.verts.resize_with(o + 1, || None);
        }
        let s = &self.outlines[o];
        let rules = self.verts[o].get_or_insert_with(|| s.vertical());
        let mut item = [Item { gid: index as u16, changed: false, count: 1, kern: 0, on: None }];
        rules.run(s.data(), &mut item, false, false);
        if !item[0].changed {
            return false;
        }
        let gid = item[0].gid;
        let advance = step_units(s.advance_at(gid, &instance.web.links[index >> 16].coords) as i32, instance.px as u32, s.upem);
        let clip = target.clip.within(target);
        if clip.x0 < clip.x1 && clip.y0 < clip.y1 {
            self.draw_glyph(target, clip, found, key(index >> 16, gid), x.saturating_sub(advance / 2), y, color);
        }
        true
    }
}
