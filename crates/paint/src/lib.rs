//! 表示リスト（layout::DisplayList）を、画面のバッファに描く
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod blend;
mod diff;
mod filter;
mod gradient;
mod image;
pub mod vector;
mod index;
mod ink;
mod mask;
mod raster;
mod round;
mod shadow;
mod vertical;
mod webfont;
mod warp;
mod zoom;

use alloc::vec::Vec;

use font::{Font, Fonts, Spacing, Style, Target, UNIT};
use image::Images;
use index::Index;
use layout::{DisplayList, FontMetrics, FontSpec, Glyphs, Item, Measure, Rect, RADIUS_UNIT};
use round::Round;
use raster::Bounds;

pub use font::Missing;
pub use image::Image;

const FRAME: i32 = 2; // 選んでいるリンクの枠の太さ（px）
const FRAME_COLOR: u32 = 0xFF25_63EB;
const TINT_COLOR: u32 = 0x2825_63EB; // 枠の中に重ねる薄い色
const LONG_TEXT: usize = 256; // これより長い文字列（byte）は、見えている所だけを描く
const FAR: i64 = 1 << 24; // これより外の位置は 1/64 px にできないので描かない
const MANY_STALE: usize = 32; // 描き直す所がこれより多ければ、全体を描き直す
const SELECT_COLOR: u32 = 0xFF24_60B9; // 選んだ字の地（Kingy の部品の選択と同じ色）
const SELECT_INK: u32 = 0xFF_FFFF; // 選んだ字の色

// 字の指定からフォントを引く
struct Faces {
    fonts: Fonts,
    web: webfont::WebFonts,
    known: Vec<(FontSpec, Option<Font>)>, // None はファイルが足りない
    last: usize,                          // 直前に引いたもの（known の番号）
    missing: Option<Missing>,
    /// 引けるフォントが変わるたびに増える
    generation: u32,
    pictures: svg::Pictures,
}

fn spacing(spec: FontSpec) -> Spacing {
    Spacing { letter: spec.letter as i32, word: spec.word as i32 }
}

impl Faces {
    // 字の間を足した幅
    fn width(&mut self, font: Font, spec: FontSpec, text: &str) -> i32 {
        self.length(font, spec, text)
    }

    // 字の間はフォントを変えない
    fn get(&mut self, spec: FontSpec) -> Option<Font> {
        // font-size: 0 の字は、幅も高さもなく、描かない
        if spec.px == 0 {
            return None;
        }
        let spec = FontSpec { letter: 0, word: 0, turn: 0, glyphs: Glyphs::Along, ..spec };
        if let Some(&(known, font)) = self.known.get(self.last)
            && known == spec
        {
            return font;
        }
        self.last = match self.known.iter().position(|known| known.0 == spec) {
            Some(at) => at,
            None => {
                let style = Style { mono: spec.mono, bold: spec.bold, italic: spec.italic };
                let font = match spec.family {
                    0 => self.fonts.font(style, spec.px as u32),
                    _ => self.web.font(&mut self.fonts, spec, style),
                };
                if let Err(missing) = font {
                    self.missing.get_or_insert(missing);
                }
                self.known.push((spec, font.ok()));
                self.known.len() - 1
            }
        };
        self.known[self.last].1
    }

    // Web フォントの読み込みが進んで、並びが変わったものを引き直す
    fn reload_web(&mut self) {
        self.known.retain(|known| known.0.family == 0);
        self.last = 0;
        self.generation += 1;
        self.fonts.drop_web_fonts();
    }

    // spec の字 c が要る Web フォントの読み込みを頼む
    fn touch(&mut self, spec: FontSpec, c: char) {
        let spec = FontSpec { letter: 0, word: 0, turn: 0, glyphs: Glyphs::Along, ..spec };
        if self.web.touch(&self.fonts, spec, c) {
            self.reload_web();
        }
    }

    // 足りなかったものを、次に引くときに探し直す
    fn retry(&mut self) {
        self.known.retain(|known| known.1.is_some());
        self.missing = None;
    }
}

/// レイアウトに渡す、字幅を測る口。ファイルが足りない字はおよその幅を返し、Painter::missing で分かるようにする
pub struct Measurer<'a> {
    faces: &'a mut Faces,
    images: &'a Images,
    embedded: &'a mut vector::Embedded,
}

impl Measure for Measurer<'_> {
    fn metrics(&mut self, spec: FontSpec) -> FontMetrics {
        let m = match self.faces.get(spec) {
            Some(font) => {
                let metrics = self.faces.fonts.metrics(font);
                FontMetrics { ascent: metrics.ascent, descent: metrics.descent, line_gap: metrics.line_gap }
            }
            None => {
                let px = spec.px as i32 * UNIT;
                FontMetrics { ascent: px * 7 / 8, descent: px / 4, line_gap: 0 }
            }
        };
        if spec.glyphs == Glyphs::Along {
            return m;
        }
        // 起こす字がある並びの基準線は、字の真ん中
        let ascent = (m.ascent + m.descent) / 2;
        FontMetrics { ascent, descent: m.ascent + m.descent - ascent, ..m }
    }

    fn heights(&mut self, spec: FontSpec) -> (i32, i32) {
        match self.faces.get(spec) {
            Some(font) => self.faces.fonts.heights(font),
            None => (0, 0),
        }
    }

    fn family(&mut self, names: &[&str]) -> u16 {
        self.faces.web.family(names)
    }

    fn variation(&mut self, axes: &[(u32, i32)]) -> u16 {
        self.faces.web.variation(axes)
    }

    fn own_glyph(&mut self, spec: FontSpec, c: char) -> bool {
        self.faces.touch(spec, c);
        self.faces.get(spec).is_some_and(|font| self.faces.fonts.own_glyph(font, c))
    }

    fn advance(&mut self, spec: FontSpec, c: char) -> i32 {
        self.faces.touch(spec, c);
        match self.faces.get(spec) {
            Some(font) if spec.glyphs != Glyphs::Along => self.faces.length(font, spec, c.encode_utf8(&mut [0; 4])),
            Some(font) => self.faces.fonts.advance(font, c) + spec.spacing(c),
            None => spec.px as i32 * if c.is_ascii() { UNIT / 2 } else { UNIT },
        }
    }

    fn width(&mut self, spec: FontSpec, text: &str) -> i32 {
        if spec.family != 0 {
            text.chars().for_each(|c| self.faces.touch(spec, c));
        }
        match self.faces.get(spec) {
            Some(font) => self.faces.width(font, spec, text),
            None => {
                let width: i64 = text.chars().map(|c| self.advance(spec, c) as i64).sum();
                width.min(i32::MAX as i64) as i32
            }
        }
    }

    fn shapes(&mut self, spec: FontSpec) -> bool {
        spec.family != 0 && self.faces.get(spec).is_some_and(|font| self.faces.fonts.shapes(font))
    }

    fn run(&mut self, spec: FontSpec, text: &str) -> i32 {
        match self.faces.get(spec) {
            Some(font) => self.faces.width(font, spec, text),
            None => self.width(spec, text),
        }
    }

    fn image_size(&mut self, src: &str) -> Option<(u32, u32)> {
        self.images.size(src)
    }

    fn image_intrinsic(&mut self, src: &str) -> Option<layout::Intrinsic> {
        if let Some(intrinsic) = self.images.intrinsic(src) {
            return Some(intrinsic);
        }
        let (w, h) = self.images.size(src)?;
        Some(layout::Intrinsic { width: Some(w), height: Some(h), ratio: (w > 0 && h > 0).then_some((w, h)) })
    }

    fn image_hint(&mut self, src: &str) -> Option<layout::Intrinsic> {
        self.image_intrinsic(src).or_else(|| self.embedded.get(src))
    }
}

// 前に描いたときの様子
#[derive(Clone, Copy, PartialEq, Eq)]
struct Shown {
    width: usize,
    height: usize,
    area: Bounds,
    scroll: (i32, i32),
    focus: Option<usize>,
}

pub struct Painter {
    faces: Faces,
    list: DisplayList,
    index: Index,
    specs: Vec<FontSpec>, // ページが使う字の指定
    found: Vec<u32>,      // 探した項目の置き場（使い回す）
    shown: Option<Shown>,
    images: Images,
    embedded: vector::Embedded,
    placed: Vec<Placed>, // ページに置かれた画像
    stale: Vec<Bounds>,       // 次の draw で描き直す所（ページの座標）
    units: Option<Vec<diff::Unit>>, // 次のページと比べるための、今のページの要約
    backdrops: Vec<Bounds>,   // backdrop-filter の場所（ページの座標）
    corners: Corners,         // 角丸の切り抜きの作業場（使い回す）
    selection: Vec<(u32, u32)>, // 選んでいる字（list.text の byte の範囲。順に並び、重ならない）
    ground: u32,              // ページの下の色
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Painter {
    pub fn new() -> Painter {
        let list = DisplayList::default();
        Painter {
            faces: Faces { fonts: Fonts::new(), web: Default::default(), known: Vec::new(), last: 0, missing: None, generation: 0, pictures: Default::default() },
            index: Index::new(&list),
            list,
            specs: Vec::new(),
            found: Vec::new(),
            shown: None,
            images: Images::default(),
            embedded: Default::default(),
            placed: Vec::new(),
            stale: Vec::new(),
            units: None,
            backdrops: Vec::new(),
            corners: Corners::default(),
            selection: Vec::new(),
            ground: 0xFF_FFFF,
        }
    }

    /// 内蔵のフォントのファイルの中身を渡す。読めない中身なら false
    pub fn add_font(&mut self, data: impl Into<alloc::borrow::Cow<'static, [u8]>>) -> bool {
        let added = self.faces.fonts.add(data).is_ok();
        self.faces.generation += 1;
        self.faces.retry();
        self.resolve();
        self.shown = None;
        added
    }

    /// インストール済みのフォント（TrueType か WOFF 1.0 のファイル）を登録する。font-family の名前で引かれる。読めなければ false
    pub fn install_font(&mut self, data: &[u8]) -> bool {
        let installed = self.faces.web.install(&mut self.faces.fonts, data);
        if installed {
            self.faces.reload_web();
            self.shown = None;
        }
        installed
    }

    /// 文書の @font-face の規則（src の URL は解決済みのもの）に置き換える。使われた規則の読み込みは take_wanted_fonts で頼まれる
    pub fn set_font_faces(&mut self, rules: Vec<layout::FontFaceRule>) {
        self.faces.web.set_rules(rules);
        self.faces.reload_web();
        self.shown = None;
    }

    /// 読み込みを頼まれた Web フォントの URL。取り出すと空になる。届いたら font_loaded で渡す
    pub fn take_wanted_fonts(&mut self) -> Vec<alloc::string::String> {
        self.faces.web.take_wanted()
    }

    /// url の Web フォントが届いた（読めなかった、失敗したなら None）。並べ直しが要るなら true
    pub fn font_loaded(&mut self, url: &str, data: Option<&[u8]>) -> bool {
        let changed = self.faces.web.loaded(&mut self.faces.fonts, url, data);
        if changed {
            self.faces.reload_web();
            self.shown = None;
        }
        changed
    }

    /// スクリプトが作った面（rule の src は url() 1 つ）を、中身 data で足す。読めなければ false
    pub fn add_font_face(&mut self, rule: layout::FontFaceRule, url: &str, data: &[u8]) -> bool {
        let added = self.faces.web.add_script(&mut self.faces.fonts, rule, url, data);
        if added {
            self.faces.reload_web();
            self.shown = None;
        }
        added
    }

    /// add_font_face で足した面を外す
    pub fn remove_font_face(&mut self, url: &str) {
        self.faces.web.remove_script(url);
        self.faces.reload_web();
        self.shown = None;
    }

    /// family（小文字）の面の読み込み状態。0 なし、1 読み込み中、2 読めた、3 だめだった。force なら、まだのものを読み始める
    pub fn font_state(&mut self, family: &str, force: bool) -> u8 {
        let (state, changed) = self.faces.web.family_state(&self.faces.fonts, family, force);
        if changed {
            self.faces.reload_web();
            self.shown = None;
        }
        state
    }

    /// 今の時刻（ms。単調に増えるもの）を知らせる。font-display の期間が変わって、並べ直しが要るなら true
    pub fn set_font_time(&mut self, now_ms: u64) -> bool {
        let changed = self.faces.web.set_time(now_ms);
        if changed {
            self.faces.reload_web();
            self.shown = None;
        }
        changed
    }

    /// 次に font-display の期間が変わる時刻（ms）。読み込み中の Web フォントがなければ None
    pub fn font_deadline(&self) -> Option<u64> {
        self.faces.web.deadline()
    }

    /// 文書の @font-face の規則と、読み込んだ Web フォントを捨てる（ページを離れるとき）。インストール済みのフォントは残る
    pub fn forget_web_fonts(&mut self) {
        self.faces.web.forget(&mut self.faces.fonts);
        self.faces.reload_web();
        self.shown = None;
    }

    /// 読み込み中の Web フォントがあるか
    pub fn fonts_pending(&self) -> bool {
        self.faces.web.has_pending()
    }

    /// 足りないフォントのファイル（file() が名前）。measure() を使ったレイアウトの後と、set_page・add_font の後に見る
    pub fn missing(&self) -> Option<Missing> {
        self.faces.missing.or_else(|| self.faces.fonts.missing())
    }

    /// ページが使うフォントを残し、使っていないフォントと生成済みの字形を捨てる。
    pub fn trim_fonts(&mut self) {
        let specs = &self.specs;
        let Faces { fonts, known, last, .. } = &mut self.faces;
        fonts.trim(|font| known.iter().any(|(spec, cached)| *cached == Some(font) && specs.contains(spec)));
        known.clear();
        *last = 0;
        self.faces.retry();
        self.resolve();
    }

    /// src（ページに書かれていたまま）の画像を渡す。同じ src なら差し替える。大きさと画素の数が合わなければ false
    pub fn add_image(&mut self, src: &str, image: Image) -> bool {
        self.add_image_with(src, image, None)
    }

    /// 動画のフレームのように続けて差し替わる、不透明な絵を渡す。画素は 0x00RRGGBB（AA を確かめたり直したりしない）
    pub fn add_frame(&mut self, src: &str, pixels: Vec<u32>, size: (u32, u32), natural: (u32, u32)) -> bool {
        debug_assert!(pixels.iter().all(|pixel| pixel >> 24 == 0));
        self.placed_image(src, |images, page| images.add_frame(src, pixels, size, natural, page))
    }

    /// add_image や add_frame で渡した、大きさが size の不透明な絵の rects（絵の中の座標）だけを、change で書き換える。
    /// 画素は 0x00RRGGBB。そのような絵がなければ、change を呼ばずに false
    pub fn change_image(&mut self, src: &str, size: (u32, u32), rects: &[Rect], change: impl FnOnce(&mut [u32])) -> bool {
        let Some(pixels) = self.images.opaque_pixels(src, size) else { return false };
        change(pixels);
        debug_assert!(pixels.iter().all(|pixel| pixel >> 24 == 0));
        let whole = Bounds { x0: 0, y0: 0, x1: size.0 as i32, y1: size.1 as i32 };
        let parts: Vec<Bounds> = rects.iter().map(|rect| Bounds::of(*rect).and(whole)).filter(|part| !part.is_empty()).collect();
        for placed in &self.placed {
            if self.list.images.get(placed.image as usize).is_none_or(|name| name != src) {
                continue;
            }
            match placed.even {
                Some((rect, around)) if (rect.w as u32, rect.h as u32) == size => {
                    let area = Bounds::of(placed.area);
                    self.stale.extend(parts.iter().map(|part| part.moved(rect.x as i64, rect.y as i64, Bounds::ALL).grown(around).and(area)));
                }
                _ if !parts.is_empty() => self.stale.push(Bounds::of(placed.area)),
                _ => {}
            }
        }
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
        true
    }

    /// src の画素の入れ物を取り出す（すぐに差し替えるときに、使い回す）
    pub fn take_pixels(&mut self, src: &str) -> Vec<u32> {
        self.images.take_pixels(src)
    }

    /// src の SVG（中身は bytes）を、plan の大きさの画素にして渡す。置く所がそれより大きければ take_redo に出る。
    /// 描けなければ None、大きさが合わなければ Some(false)
    pub fn add_svg(&mut self, src: &str, bytes: &[u8], plan: &vector::Plan, current_color: u32) -> Option<bool> {
        let fragment = src.split_once('#').map_or("", |p| p.1);
        let (image, letters) = vector::render(&mut self.faces, bytes, fragment, plan, current_color)?;
        let vector = image::Vector { intrinsic: plan.intrinsic, asked: plan.asked, fonts: letters.then_some(self.faces.generation) };
        Some(self.add_image_with(src, image, Some(vector)))
    }

    /// SVG の文章の、要素ごとの座標と外接矩形（書いてある順）
    pub fn svg_geometry(&mut self, text: &str) -> Vec<Option<svg::Geometry>> {
        vector::with_svg(&mut self.faces, text, |svg, letters| svg.geometry(Some(letters)))
    }

    /// SVG の文章の、(x, y) にある図形の番号。手前から
    pub fn svg_hits(&mut self, text: &str, x: f32, y: f32) -> Vec<usize> {
        vector::with_svg(&mut self.faces, text, |svg, letters| svg.hits(x, y, Some(letters)))
    }

    fn add_image_with(&mut self, src: &str, image: Image, vector: Option<image::Vector>) -> bool {
        self.placed_image(src, |images, page| images.add_vector(src, image, vector, page))
    }

    fn placed_image(&mut self, src: &str, add: impl FnOnce(&mut Images, &[alloc::string::String]) -> bool) -> bool {
        if !add(&mut self.images, &self.list.images) {
            return false;
        }
        // その画像を置いた所だけを、次の draw で描き直す
        let shows = |placed: &&Placed| self.list.images.get(placed.image as usize).is_some_and(|name| name == src);
        self.stale.extend(self.placed.iter().filter(shows).map(|placed| Bounds::of(placed.area)));
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
        true
    }

    /// ページの画像のうち、まだ渡されていないものの場所
    pub fn missing_images(&self) -> impl Iterator<Item = &str> {
        let missing = |(image, src): &(usize, &alloc::string::String)| !self.images.has(*image) && !src.starts_with('\0');
        self.list.images.iter().enumerate().filter(missing).map(|(_, src)| src.as_str())
    }

    /// 今のページにない、文書の中の svg の絵を捨てて、その場所を返す
    pub fn retire_drawings(&mut self) -> Vec<alloc::string::String> {
        self.images.retire(&self.list.images, layout::is_drawing)
    }

    /// src の画像を捨てる
    pub fn remove_image(&mut self, src: &str) {
        self.images.remove(src, &self.list.images);
    }

    /// 渡された画像を全部捨てる
    pub fn forget_images(&mut self) {
        self.images.forget();
        self.embedded.forget();
        self.faces.pictures = Default::default();
        self.shown = None;
    }

    /// 渡された画像の画素が limit（byte）を超えていたら、縦が top から bottom（ページの座標）に出ていないもの、
    /// 前に使ったものから画素を捨てる。keep はそのまま残す画像の src
    pub fn trim_images(&mut self, limit: usize, top: i32, bottom: i32, keep: &str) {
        let mut shown: Vec<usize> = (self.placed.iter())
            .filter(|placed| placed.area.y < bottom && placed.area.y + placed.area.h > top)
            .filter_map(|placed| self.list.images.get(placed.image as usize).and_then(|src| self.images.index(src)))
            .collect();
        shown.extend(self.images.index(keep));
        self.images.trim(limit, &shown);
    }

    /// 画素を捨てた画像のうち、描こうとしたもの（読み直しが要る）を取り出す
    pub fn take_redo(&mut self) -> Vec<alloc::string::String> {
        let mut redo = self.images.take_redo();
        for src in self.blurry_vectors() {
            if !redo.contains(&src) {
                redo.push(src);
            }
        }
        redo
    }

    // 置く所が、画素にした大きさより大きいか、文字のフォントが変わったベクタ画像（描く大きさで読み直す）
    fn blurry_vectors(&self) -> Vec<alloc::string::String> {
        let mut out = Vec::new();
        if !self.images.has_vectors() {
            return out;
        }
        for entry in &self.list.entries {
            let (rect, image) = match entry.item {
                Item::Image { rect, image, .. } | Item::Mask { rect, image, .. } => (rect, image),
                _ => continue,
            };
            let Some(src) = self.list.images.get(image as usize) else { continue };
            let Some(vector) = self.images.vector(src) else { continue };
            let (w, h) = vector.asked;
            let old = vector.fonts.is_some_and(|f| f != self.faces.generation);
            if (old || rect.w as u32 > w || rect.h as u32 > h) && rect.w > 0 && rect.h > 0 && !out.contains(src) {
                out.push(src.clone());
            }
        }
        out
    }

    /// 取り出していない読み直しの数
    pub fn redo_len(&self) -> usize {
        self.images.redo_len() + self.blurry_vectors().len()
    }

    /// フォントが使っているメモリ（byte）の (読み込んだ面, 作って覚えている字)
    pub fn font_memory(&self) -> (usize, usize) {
        self.faces.fonts.memory()
    }

    /// 画像が使っているメモリ（byte）の (渡された画像, 伸び縮みさせて覚えている絵)
    pub fn image_memory(&self) -> (usize, usize) {
        self.images.memory()
    }

    /// 伸び縮みさせた絵を覚えておく量の上限（byte）。次に覚えるときから効く
    pub fn set_scaled_limit(&mut self, bytes: usize) {
        self.images.set_limit(bytes);
    }

    /// layout::layout に渡す、字幅を測る口
    pub fn measure(&mut self) -> Measurer<'_> {
        self.faces.retry();
        Measurer { faces: &mut self.faces, images: &self.images, embedded: &mut self.embedded }
    }

    /// 描くページを差し替える。前に描いたページと違う所を、次の draw で描き直す
    pub fn set_page(&mut self, list: DisplayList) {
        // 1項目は最大2升。小さなページに移ったら、大きすぎる作業領域を手放す。
        if self.found.capacity() > list.entries.len().saturating_mul(4) {
            self.found = Vec::new();
        }
        let index = Index::new(&list);
        if (self.list.background, self.list.canvas) != (list.background, list.canvas) || !self.selection.is_empty() {
            self.shown = None;
        }
        if self.shown.is_some_and(|shown| shown.focus.is_some()) {
            self.shown = None;
        }
        let units = self.shown.map(|shown| {
            let old = self.units.take().unwrap_or_else(|| diff::units(&self.list, &self.index));
            let new = diff::units(&list, &index);
            let area = shown.area;
            let (x, y) = shown.scroll;
            let view = Bounds { x0: x, y0: y, x1: x.saturating_add(area.x1 - area.x0), y1: y.saturating_add(area.y1 - area.y0) };
            self.stale.extend(diff::changed(&old, &new, view));
            new
        });
        self.units = units;
        self.backdrops = diff::backdrops(&list, &index);
        self.index = index;
        self.specs.clear();
        self.placed = placed(&list);
        for entry in &list.entries {
            match entry.item {
                Item::Text { font, .. } | Item::TextShadow { font, .. } if self.specs.last() != Some(&font) && !self.specs.contains(&font) => {
                    self.specs.push(font)
                }
                _ => {}
            }
        }
        self.images.bind(&list.images);
        self.selection.clear();
        self.list = list;
        self.faces.retry();
        self.resolve();
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
        if self.shown.is_none() {
            self.stale.clear();
        }
    }

    /// ページの一部を動かす（`Layouter::set_scroll` の結果）。動いた所を、次の draw で描き直す
    pub fn shift(&mut self, shifts: &layout::Shifts) {
        for &(a, b, dx, dy) in &shifts.entries {
            let mut all: Option<Bounds> = None;
            for entry in self.list.entries.get(a as usize..b as usize).unwrap_or_default() {
                if let Some(at) = extent(entry) {
                    all = Some(all.map_or(at, |all| all.around(at)));
                }
            }
            let Some(at) = all else { continue };
            self.stale.push(at);
            self.stale.push(Bounds { x0: at.x0 + dx, y0: at.y0 + dy, x1: at.x1 + dx, y1: at.y1 + dy });
        }
        self.list.shift(shifts);
        self.index = Index::new(&self.list);
        self.units = None;
        self.backdrops = diff::backdrops(&self.list, &self.index);
        self.placed = placed(&self.list);
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
    }

    pub fn page(&self) -> &DisplayList {
        &self.list
    }

    /// 選んでいる字（set_selection で渡したもの）
    pub fn selection(&self) -> &[(u32, u32)] {
        &self.selection
    }

    /// 選んでいる字を変える。ranges は DisplayList::text の byte の範囲（順に並び、重ならない、字の境目）。
    /// 選び方が変わった字の行を、次の draw で描き直す
    pub fn set_selection(&mut self, ranges: Vec<(u32, u32)>) {
        if ranges == self.selection {
            return;
        }
        // 前と今で、選んでいるかどうかが変わった範囲
        let mut edges: Vec<u32> = self.selection.iter().chain(&ranges).flat_map(|r| [r.0, r.1]).collect();
        edges.sort_unstable();
        let mut changed: Vec<(u32, u32)> = Vec::new();
        let mut inside = false;
        let mut i = 0;
        while i < edges.len() {
            // 同じ位置の端が偶数個なら打ち消し合う
            let at = edges[i];
            let n = edges[i..].iter().take_while(|&&e| e == at).count();
            if n % 2 == 1 {
                match (inside, changed.last_mut()) {
                    (true, Some(last)) => last.1 = at,
                    _ => changed.push((at, at)),
                }
                inside = !inside;
            }
            i += n;
        }
        self.selection = ranges;
        let mut band: Option<Bounds> = None;
        for entry in &self.list.entries {
            let Item::Text { start, len, .. } = entry.item else { continue };
            let end = start.saturating_add(len);
            let at = changed.partition_point(|r| r.1 <= start);
            if changed.get(at).is_some_and(|r| r.0 < end) {
                let row = Bounds { x0: i32::MIN / 2, y0: entry.top, x1: i32::MAX / 2, y1: entry.bottom };
                band = Some(band.map_or(row, |band| band.around(row)));
            }
        }
        self.stale.extend(band);
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
    }

    /// ページの下の色。白と黒に描くと、透け具合が分かる
    pub fn set_ground(&mut self, color: u32) {
        if self.ground != color {
            self.ground = color;
            self.shown = None;
        }
    }

    /// 次の draw で全体を描き直す（バッファをほかのものが書き換えたとき）
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// 前の draw のあと、バッファの rect にほかのものを描いた。ページの絵と一緒にずれるので、次の draw で描き直す
    pub fn overlaid(&mut self, rect: Rect) {
        let Some(shown) = self.shown else { return };
        let region = Bounds::of(rect).and(shown.area);
        if region.is_empty() {
            return;
        }
        let (dx, dy) = (shown.scroll.0 as i64 - shown.area.x0 as i64, shown.scroll.1 as i64 - shown.area.y0 as i64);
        self.stale.push(region.moved(dx, dy, Bounds::ALL));
        if self.stale.len() > MANY_STALE {
            self.shown = None;
        }
    }

    // ページが使うフォントを引いておく（足りないものが missing で分かる）
    fn resolve(&mut self) {
        for &spec in &self.specs {
            self.faces.get(spec);
        }
    }

    /// 前の draw と同じバッファの rect を、いま描き直す。ページの上にほかのものを描いた所を戻すのに使う
    pub fn repaint(&mut self, pixels: &mut [u32], rect: Rect) {
        let Some(shown) = self.shown else { return };
        let region = Bounds::of(rect).and(shown.area);
        if region.is_empty() || pixels.len() < shown.width * shown.height {
            return;
        }
        let mut pass = Pass {
            list: &self.list,
            index: &self.index,
            faces: &mut self.faces,
            images: &mut self.images,
            found: &mut self.found,
            corners: &mut self.corners,
            pixels,
            width: shown.width,
            height: shown.height,
            area: shown.area,
            scroll: shown.scroll,
            focus: shown.focus,
            selection: &self.selection,
            ground: self.ground,
            persp: None, space: None, apart: false, twin: None, hidden: None,
        };
        pass.paint(region);
    }

    /// ページの scroll から右下を、バッファ（0x00RRGGBB、1行が width 個）の area に描く。focus は選んでいるリンクの番号。
    /// 前の draw から変わった所だけを描き、画面に出し直す範囲を返す（変わっていなければ None）
    pub fn draw(
        &mut self,
        pixels: &mut [u32],
        width: usize,
        area: Rect,
        scroll: (i32, i32),
        focus: Option<usize>,
    ) -> Option<Rect> {
        let width = width.min(i32::MAX as usize);
        let height = pixels.len().checked_div(width).unwrap_or(0).min(i32::MAX as usize);
        let area = Bounds::of(area).and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: height as i32 });
        if area.is_empty() {
            self.shown = None;
            return None;
        }
        let old = self.shown.replace(Shown { width, height, area, scroll, focus });
        let stale = core::mem::take(&mut self.stale);
        self.images.next_draw();
        let list = &self.list;
        let mut pass = Pass {
            list,
            index: &self.index,
            faces: &mut self.faces,
            images: &mut self.images,
            found: &mut self.found,
            corners: &mut self.corners,
            pixels,
            width,
            height,
            area,
            scroll,
            focus,
            selection: &self.selection,
            ground: self.ground,
            persp: None, space: None, apart: false, twin: None, hidden: None,
        };
        let from = old.map_or((0, 0), |old| old.scroll);
        let by = (scroll.0 as i64 - from.0 as i64, scroll.1 as i64 - from.1 as i64);
        let near = by.0 == 0 && by.1.abs() < (area.y1 - area.y0) as i64 || by.1 == 0 && by.0.abs() < (area.x1 - area.x0) as i64;
        let same = |old: &Shown| (old.width, old.height, old.area) == (width, height, area) && near;
        let Some(old) = old.filter(same) else {
            pass.paint(area);
            return Some(area.rect());
        };

        let mut changed = None;
        let mut regions = Vec::new();
        if by != (0, 0) {
            // 中身をずらして、新しく出た帯だけを描く
            let by = (by.0 as i32, by.1 as i32);
            raster::shift(pass.pixels, width, area, by);
            let band = match by {
                (x, 0) if x > 0 => Bounds { x0: area.x1 - x, ..area },
                (x, 0) => Bounds { x1: area.x0 - x, ..area },
                (_, y) if y > 0 => Bounds { y0: area.y1 - y, ..area },
                (_, y) => Bounds { y1: area.y0 - y, ..area },
            };
            let (dx, dy) = pass.offset();
            regions.push(diff::cover(band.moved(-dx, -dy, Bounds::ALL), &self.backdrops).moved(dx, dy, area));
            changed = Some(area);
        }
        // 選んでいるリンクが変わった所と、画像が届いた所
        let (dx, dy) = pass.offset();
        let links = [old.focus, focus].into_iter().flatten().filter_map(|link| list.links.get(link));
        let frames = links
            .filter(|_| old.focus != focus)
            .flat_map(|link| &link.rects)
            .map(|rect| Bounds::of(*rect).grown(FRAME));
        regions.extend(frames.chain(stale).map(|bounds| diff::cover(bounds, &self.backdrops).moved(dx, dy, area)));
        regions.retain(|region| !region.is_empty());
        diff::merge(&mut regions);
        for region in regions {
            pass.paint(region);
            changed = Some(changed.map_or(region, |changed| region.around(changed)));
        }
        changed.map(Bounds::rect)
    }
}

// ページに置かれた画像
struct Placed {
    image: u32,
    /// 描く範囲。変換した絵の中の画像は、その絵の範囲
    area: Rect,
    /// 平行移動だけで置いたときの、画像の場所と、端数のために広げる量
    even: Option<(Rect, i32)>,
}

fn placed(list: &DisplayList) -> Vec<Placed> {
    let mut out = Vec::new();
    // いちばん外の変換した絵の (終わり, 範囲, 平行移動だけなら動かす量)
    let mut group: Option<(usize, Rect, Option<(i32, i32)>)> = None;
    for (at, entry) in list.entries.iter().enumerate() {
        if group.is_some_and(|g| at > g.0) {
            group = None;
        }
        // 並べる画像は、並べる範囲の全体に出る
        let tiled = match at.checked_sub(1).map(|before| list.entries[before].item) {
            Some(Item::Repeat { rect, .. }) => Some(rect),
            _ => None,
        };
        match entry.item {
            Item::PushOpacity { transform, .. } if transform != u32::MAX => match &mut group {
                None => {
                    let by = list.transforms.get(transform as usize).and_then(shift_of);
                    group = Some((diff::close(list, at), diff::area(list, at).rect(), by));
                }
                Some(group) => group.2 = None,
            },
            Item::Image { image, .. } | Item::Mask { image, .. } if let Some(area) = tiled => {
                out.push(Placed { image, area: group.map_or(area, |g| g.1), even: None })
            }
            Item::Image { rect, image, .. } => out.push(match group {
                None => Placed { image, area: rect, even: Some((rect, 0)) },
                Some((_, area, by)) => {
                    let moved = |(x, y)| Rect { x: rect.x.saturating_add(x), y: rect.y.saturating_add(y), ..rect };
                    Placed { image, area, even: by.map(|by| (moved(by), 2)) }
                }
            }),
            Item::Mask { rect, image, .. } => out.push(Placed { image, area: group.map_or(rect, |g| g.1), even: None }),
            _ => {}
        }
    }
    out
}

// 平行移動だけの変換なら、動かす量（端数は切り捨てる）
fn shift_of(t: &layout::Transform) -> Option<(i32, i32)> {
    let mut m = t.m;
    let (x, y) = (core::mem::take(&mut m[12]), core::mem::take(&mut m[13]));
    let still = m == warp::translate(0.0, 0.0) && t.filter.1 == 0 && !t.preserve && !t.in_space && !t.in_persp;
    (still && x.abs() < 1e6 && y.abs() < 1e6).then(|| (warp::floor(x), warp::floor(y)))
}

// 項目が描く範囲（ページの座標。字の幅は多めに見る）。何も描かなければ None
fn extent(entry: &layout::Entry) -> Option<Bounds> {
    let (y0, y1) = index::range(entry);
    let (x0, x1) = match entry.item {
        Item::Rect { rect, .. }
        | Item::Underline { rect, .. }
        | Item::RRect { rect, .. }
        | Item::RBorder { rect, .. }
        | Item::Repeat { rect, .. }
        | Item::Backdrop { rect, .. }
        | Item::Image { rect, .. }
        | Item::Mask { rect, .. }
        | Item::Gradient { rect, .. } => (rect.x, rect.x.saturating_add(rect.w.max(0))),
        Item::Text { x, font, .. } if font.turn != 0 => {
            let px = font.px.max(12) as i32 * 2;
            (x - px, x.saturating_add(px))
        }
        Item::Text { x, font, len, .. } => {
            let px = font.px.max(12) as i32;
            (x - px, x.saturating_add((len as i32).saturating_add(2).saturating_mul(px * 2)))
        }
        Item::BoxShadow { .. } | Item::TextShadow { .. } | Item::PushOpacity { .. } => (i32::MIN / 2, i32::MAX / 2),
        _ => return None,
    };
    (y0 < y1 && x0 < x1).then_some(Bounds { x0, y0, x1, y1 })
}

// 選んでいる範囲のうち、list.text の start から len byte に掛かるもの
fn selected(selection: &[(u32, u32)], start: u32, len: u32) -> &[(u32, u32)] {
    let end = start.saturating_add(len);
    let from = selection.partition_point(|r| r.1 <= start);
    let to = from + selection[from..].partition_point(|r| r.0 < end);
    &selection[from..to]
}

// ページの rect を、(dx, dy) だけ動かした画面の範囲にする（はみ出しても切り落とさない）
fn screen(rect: Rect, dx: i64, dy: i64) -> Bounds {
    let at = |v: i32, by: i64| (v as i64 + by).clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32;
    let (x0, y0) = (at(rect.x, dx), at(rect.y, dy));
    Bounds { x0, y0, x1: x0.saturating_add(rect.w.max(0)), y1: y0.saturating_add(rect.h.max(0)) }
}

// PushRound / PushOpacity から PopClip までの間の印。どちらも始まりで画素を写し、終わりで混ぜる
enum Frame {
    /// (形, 描く範囲, saved の始まり)
    Round(Round, Bounds, usize),
    /// (範囲, 不透明度 0〜255, saved の始まり, Masked の場所（なければ 0）)
    Fade(Bounds, u32, usize, usize),
    /// (範囲, saved の始まり, 字の数)。background-clip: text
    Glyphs(Bounds, usize, usize),
}

// 角丸の切り抜きの途中経過。切り抜きの始まりで角の画素を写しておき、終わりで角丸の coverage で混ぜ戻す
#[derive(Default)]
struct Corners {
    frames: Vec<Frame>,
    saved: Vec<u32>,
    shadow: shadow::Scratch,
}

// 1回の draw の間に使うもの
struct Pass<'a> {
    list: &'a DisplayList,
    index: &'a Index,
    faces: &'a mut Faces,
    images: &'a mut Images,
    found: &'a mut Vec<u32>,
    corners: &'a mut Corners,
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
    area: Bounds,
    scroll: (i32, i32),
    focus: Option<usize>,
    selection: &'a [(u32, u32)],
    ground: u32,
    /// 中の変換にかける遠近 (d, 消失点 x, y)（ページの座標）。変換した絵の中だけ
    persp: Option<[f32; 3]>,
    /// 中の変換とつなげる、3D の空間の変換（ページの座標）
    space: Option<warp::M4>,
    /// 変換した絵の中では pixels は黒地の絵で、白地の絵にも同じものを描く
    twin: Option<(&'a mut [u32], &'a mut Corners)>,
    /// 別の絵に描いている途中か（下の画素が見えないので、backdrop-filter は掛けない）
    apart: bool,
    /// 後で塗りつぶされる範囲（画面の座標）と、塗りつぶす項目。それより前の項目は、ここを塗らなくてよい
    hidden: Option<(usize, Bounds)>,
}

/// 同じ 3D の空間にある絵 1 枚
struct Piece {
    range: (usize, usize),
    whole: bool, // 範囲の始まりが、絵の PushOpacity か（違えば、親の面の一部）
    rect: Rect,
    m: warp::M4,
    persp: Option<[f32; 3]>,
}

impl Piece {
    // 画面に写した範囲
    fn bounds(&self) -> Option<Bounds> {
        warp::bounds(&warp::project(&self.m), Bounds::of(self.rect))
    }

    // 画面の (x, y) での奥行き（手前が大きい）
    fn depth(&self, x: f32, y: f32) -> Option<f32> {
        let m = &self.m;
        let (px, py) = warp::map(&warp::invert(&warp::project(m))?, x, y)?;
        let w = m[3] * px + m[7] * py + m[15];
        (w > 1e-6).then(|| (m[2] * px + m[6] * py + m[14]) / w)
    }
}

// 奥から順に並べる。重ならないものと、同じ奥行きのものは、元の順
fn order(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<(Piece, Option<Bounds>)> = Vec::with_capacity(pieces.len());
    for p in pieces {
        let b = p.bounds();
        let mut to = out.len();
        for i in (0..out.len()).rev() {
            let (q, c) = &out[i];
            let (Some(b), Some(c)) = (b, *c) else { continue };
            let both = b.and(c);
            if both.is_empty() {
                continue;
            }
            let (x, y) = ((both.x0 as f32 + both.x1 as f32) / 2.0, (both.y0 as f32 + both.y1 as f32) / 2.0);
            let (Some(own), Some(other)) = (p.depth(x, y), q.depth(x, y)) else { continue };
            if own >= other - 0.01 {
                break;
            }
            to = i;
        }
        out.insert(to, (p, b));
    }
    out.into_iter().map(|e| e.0).collect()
}

impl Pass<'_> {
    // ページの座標に足すと、画面の座標になる量
    fn offset(&self) -> (i64, i64) {
        (self.area.x0 as i64 - self.scroll.0 as i64, self.area.y0 as i64 - self.scroll.1 as i64)
    }

    // region（画面の座標。area の中）を描き直す
    fn paint(&mut self, region: Bounds) {
        self.corners.frames.clear();
        self.corners.saved.clear();
        let (dx, dy) = self.offset();
        let (top, bottom) = (region.y0 as i64 - dy, region.y1 as i64 - dy);
        self.index.find(top, bottom, self.found);
        let found = core::mem::take(self.found);
        self.hidden = self.covered(&found, region);
        let ground = if self.ground == 0xFF_FFFF { self.list.background } else { self.list.canvas };
        self.fill_shown(0, region, raster::over(ground, self.ground) | 0xFF00_0000);
        let mut skip = 0usize;
        for &at in &found {
            if at as usize <= skip && skip != 0 {
                continue;
            }
            self.each(at as usize, region, &mut skip);
        }
        *self.found = found;
        self.hidden = None;
        self.corners.shadow.trim();

        let Some(link) = self.focus.and_then(|link| self.list.links.get(link)) else { return };
        for rect in link.rects.iter().filter(|rect| rect.w > 0 && rect.h > 0) {
            let outer = Bounds::of(*rect).grown(FRAME);
            let edges = [
                Bounds { y1: outer.y0.saturating_add(FRAME), ..outer },
                Bounds { y0: outer.y1.saturating_sub(FRAME), ..outer },
                Bounds { x1: outer.x0.saturating_add(FRAME), ..outer },
                Bounds { x0: outer.x1.saturating_sub(FRAME), ..outer },
            ];
            raster::paint(self.pixels, self.width, outer.moved(dx, dy, region), TINT_COLOR);
            for edge in edges {
                raster::paint(self.pixels, self.width, edge.moved(dx, dy, region), FRAME_COLOR);
            }
        }
    }

    // region の半分より広い範囲を塗りつぶす、いちばん手前の項目と、その範囲（画面の座標）。
    // 後ろの画素を使うものが残る所は除く
    fn covered(&self, found: &[u32], region: Bounds) -> Option<(usize, Bounds)> {
        let (dx, dy) = self.offset();
        let size = |b: Bounds| if b.is_empty() { 0 } else { (b.x1 - b.x0) as i64 * (b.y1 - b.y0) as i64 };
        let mut open: Vec<Option<Bounds>> = Vec::new(); // 開いている組の、後ろの画素を使わない範囲（なければ None）
        let mut best = None;
        for &at in found {
            let entry = self.list.entries.get(at as usize)?;
            let solid = match entry.item {
                // 周りの画素も読む
                Item::Backdrop { .. } => return best,
                Item::PushOpacity { transform, .. } if transform != u32::MAX => {
                    let end = diff::close(self.list, at as usize);
                    if self.list.entries[at as usize..end].iter().any(|e| matches!(e.item, Item::Backdrop { .. })) {
                        return best;
                    }
                    open.push(None);
                    continue;
                }
                Item::PushRound { rect, shape } => {
                    let shape = self.list.shapes.get(shape as usize)?;
                    open.push(Some(Round::from_shape(screen(rect, dx, dy), shape).middle()));
                    continue;
                }
                Item::PushOpacity { alpha, .. } => {
                    let plain = alpha == 255 && !matches!(self.list.entries.get(at as usize + 1).map(|e| e.item), Some(Item::Masked { .. }));
                    open.push(plain.then_some(Bounds::ALL));
                    continue;
                }
                Item::PushText { .. } => {
                    open.push(None);
                    continue;
                }
                Item::PopClip => {
                    open.pop();
                    continue;
                }
                Item::Rect { rect, color } if color >> 24 == 255 => rect,
                Item::Image { rect, image, .. } if self.images.solid(image) => rect,
                _ => continue,
            };
            let mut inner = Bounds::of(solid).moved(dx, dy, self.index.clip(at).moved(dx, dy, region));
            for group in &open {
                inner = group.map_or(Bounds { x1: inner.x0, ..inner }, |group| inner.and(group));
            }
            if size(inner) * 2 > size(region) {
                best = Some((at as usize, inner));
            }
        }
        best
    }

    // area のうち、項目 at より後に塗りつぶされない所
    fn shown(&self, at: usize, area: Bounds) -> [Bounds; 4] {
        let none = Bounds { x0: 0, y0: 0, x1: 0, y1: 0 };
        let hidden = self.hidden.filter(|hidden| at < hidden.0).map(|hidden| hidden.1.and(area));
        let Some(hidden) = hidden.filter(|hidden| !hidden.is_empty()) else { return [area, none, none, none] };
        [
            Bounds { y1: hidden.y0, ..area },
            Bounds { y0: hidden.y1, ..area },
            Bounds { x1: hidden.x0, y0: hidden.y0, y1: hidden.y1, ..area },
            Bounds { x0: hidden.x1, y0: hidden.y0, y1: hidden.y1, ..area },
        ]
    }

    // 項目 at の area を color で塗る
    fn fill_shown(&mut self, at: usize, area: Bounds, color: u32) {
        for part in self.shown(at, area) {
            raster::paint(self.pixels, self.width, part, color);
        }
    }

    // 項目 at を描く。白地の絵があれば、そちらにも描く
    fn each(&mut self, at: usize, region: Bounds, skip: &mut usize) {
        let Some((white, corners)) = self.twin.take() else { return self.step(at, region, skip) };
        if matches!(self.list.entries.get(at).map(|e| e.item), Some(Item::PushOpacity { transform, .. }) if transform != u32::MAX) {
            // 変換した絵は、一度作って両方に重ねる
            self.twin = Some((white, corners));
            return self.step(at, region, skip);
        }
        let before = *skip;
        self.step(at, region, skip);
        *skip = before;
        let black = core::mem::replace(&mut self.pixels, white);
        let own = core::mem::replace(&mut self.corners, corners);
        self.step(at, region, skip);
        let white = core::mem::replace(&mut self.pixels, black);
        let corners = core::mem::replace(&mut self.corners, own);
        self.twin = Some((white, corners));
    }

    // 項目 at を、画面の region（area の中）に描く。変換した絵なら中身ごと描いて、終わりの位置を skip に入れる
    fn step(&mut self, at: usize, region: Bounds, skip: &mut usize) {
        let (dx, dy) = self.offset();
        let (top, bottom) = (region.y0 as i64 - dy, region.y1 as i64 - dy);
        let at = at as u32;
            let Some(entry) = self.list.entries.get(at as usize) else { return };
            // 組の PopClip は、始まりと同じ範囲で扱う（普通の PopClip は索引に入っていない）
            let (above, below) = if matches!(entry.item, Item::PopClip) { self.index.end(at) } else { index::range(entry) };
            let clip = self.index.clip(at).moved(dx, dy, region);
            if above as i64 >= bottom || below as i64 <= top || clip.is_empty() {
                if matches!(entry.item, Item::PushOpacity { transform, .. } if transform != u32::MAX) {
                    *skip = self.end_of(at as usize); // 中身は写す前の座標なので、単独では描かない
                }
                return;
            }
            match entry.item {
                Item::Rect { rect, color } => {
                    self.fill_shown(at as usize, Bounds::of(rect).moved(dx, dy, clip), color)
                }
                Item::Underline { rect, color, all } => self.underline(at as usize, rect, color, all, (dx, dy), clip),
                Item::RRect { rect, color, shape, .. } => match self.list.shapes.get(shape as usize) {
                    Some(shape) => {
                        let round = Round::from_shape(screen(rect, dx, dy), shape);
                        for part in self.shown(at as usize, clip) {
                            round::fill(self.pixels, self.width, &round, part, color);
                        }
                    }
                    None => raster::paint(self.pixels, self.width, Bounds::of(rect).moved(dx, dy, clip), color),
                },
                Item::BoxShadow { rect, shadow } => {
                    let Some(sh) = self.list.shadows.get(shadow as usize) else { return };
                    let at = screen(rect, dx, dy);
                    shadow::paint(self.pixels, self.width, &mut self.corners.shadow, clip, at, sh);
                }
                Item::Backdrop { .. } if self.apart => {}
                Item::Backdrop { rect, shape, filter: (start, n) } => {
                    let Some(ops) = self.list.filters.get(start as usize..(start + n) as usize) else { return };
                    let Some(shape) = self.list.shapes.get(shape as usize) else { return };
                    let at = screen(rect, dx, dy);
                    let round = Round::from_shape(at, shape);
                    filter::backdrop(self.pixels, self.width, at.and(clip), ops, &round);
                }
                Item::RBorder { rect, shape, .. } => {
                    let Some(shape) = self.list.shapes.get(shape as usize) else { return };
                    let round = Round::from_shape(screen(rect, dx, dy), shape);
                    let widths = shape.width.map(|w| if w == 0 { 0 } else { ((w as i32 + RADIUS_UNIT / 2) / RADIUS_UNIT).max(1) });
                    let mut draw = |clip: Bounds| round::border(self.pixels, self.width, &round, widths, shape.color, shape.style, clip);
                    if shape.gap[1] == 0 {
                        draw(clip);
                        return;
                    }
                    // legend の所を除いて、左・右・下の 3 つに分けて描く
                    let at = screen(rect, dx, dy);
                    let x0 = at.x0 + shape.gap[0] as i32 / RADIUS_UNIT;
                    let x1 = x0 + shape.gap[1] as i32 / RADIUS_UNIT;
                    draw(Bounds { x1: x0.min(clip.x1), ..clip });
                    draw(Bounds { x0: x1.max(clip.x0), ..clip });
                    draw(Bounds { x0: x0.max(clip.x0), x1: x1.min(clip.x1), y0: (at.y0 + widths[0]).max(clip.y0), ..clip });
                }
                Item::PushRound { rect, shape } => {
                    let Some(shape) = self.list.shapes.get(shape as usize) else { return };
                    let round = Round::from_shape(screen(rect, dx, dy), shape);
                    let start = self.corners.saved.len();
                    round::save(self.pixels, self.width, &round, clip, &mut self.corners.saved);
                    self.corners.frames.push(Frame::Round(round, clip, start));
                }
                Item::PushOpacity { transform, .. } if transform != u32::MAX => {
                    self.group(at as usize, region, clip, skip);
                }
                Item::PushOpacity { rect, alpha, .. } => {
                    // そのまま重ねるだけなら、下の絵を取っておかない
                    let plain = alpha == 255 && !matches!(self.list.entries.get(at as usize + 1).map(|e| e.item), Some(Item::Masked { .. }));
                    let area = if plain { Bounds { x0: 0, y0: 0, x1: 0, y1: 0 } } else { screen(rect, dx, dy).and(clip) };
                    let start = self.corners.saved.len();
                    raster::save(self.pixels, self.width, area, &mut self.corners.saved);
                    self.corners.frames.push(Frame::Fade(area, alpha, start, 0));
                }
                Item::PushText { rect, n } => {
                    let area = screen(rect, dx, dy).and(clip);
                    let start = self.corners.saved.len();
                    raster::save(self.pixels, self.width, area, &mut self.corners.saved);
                    self.corners.frames.push(Frame::Glyphs(area, start, n as usize));
                }
                Item::PopClip => match self.corners.frames.pop() {
                    Some(Frame::Glyphs(area, start, n)) => self.glyphs(at as usize, area, start, n, region),
                    Some(Frame::Round(round, clip, start)) => {
                        let saved = self.corners.saved.get(start..).unwrap_or(&[]);
                        round::restore(self.pixels, self.width, &round, clip, saved);
                        self.corners.saved.truncate(start);
                    }
                    Some(Frame::Fade(area, alpha, start, 0)) => {
                        let saved = self.corners.saved.get(start..).unwrap_or(&[]);
                        raster::mix(self.pixels, self.width, area, saved, alpha);
                        self.corners.saved.truncate(start);
                    }
                    Some(Frame::Fade(area, alpha, start, mask)) => {
                        if let Some(cover) = self.cover(mask, area, (dx, dy)) {
                            let saved = self.corners.saved.get(start..).unwrap_or(&[]);
                            mask::mix(self.pixels, self.width, area, saved, &cover, alpha);
                        }
                        self.corners.saved.truncate(start);
                    }
                    None => {}
                },
                Item::Text { x, y, font, color, start, len } => {
                    let Some(text) = self.list.text.get(start as usize..(start as usize).saturating_add(len as usize))
                    else {
                        return;
                    };
                    let (x, y) = (x as i64 + dx, y as i64 + dy);
                    let picked = selected(self.selection, start, len);
                    for &(a, b) in picked {
                        self.mark(clip, (x, y), entry, dy, font, text, a.max(start) - start, b.min(start + len) - start);
                    }
                    match color >> 24 {
                        0 => {}
                        255 => self.text(clip, x, y, font, color, text),
                        alpha => {
                            // 半透明の字: 不透明に描いて、下の画素と混ぜる
                            let area = self.text_area(clip, x, y, font, text);
                            let start = self.corners.saved.len();
                            raster::save(self.pixels, self.width, area, &mut self.corners.saved);
                            self.text(clip, x, y, font, color, text);
                            raster::mix(self.pixels, self.width, area, &self.corners.saved[start..], alpha);
                            self.corners.saved.truncate(start);
                        }
                    }
                    // 選んだ所の字は、地の上に見える色で描き直す
                    for &(a, b) in picked {
                        let band = self.mark_area(clip, (x, y), entry, dy, font, text, a.max(start) - start, b.min(start + len) - start);
                        self.text(band, x, y, font, SELECT_INK, text);
                    }
                }
                Item::TextShadow { x, y, font, color, start, len, blur } => {
                    let Some(text) = self.list.text.get(start as usize..(start as usize).saturating_add(len as usize)) else { return };
                    self.text_shadow(clip, x as i64 + dx, y as i64 + dy, font, color, blur, text);
                }
                Item::Repeat { rect, step, count } => self.tiles(at as usize + 1, screen(rect, dx, dy).and(clip), step, count),
                Item::Image { rect, image, pixelated } => {
                    self.images.draw(self.pixels, self.width, image, rect, (dx, dy), clip, None, pixelated)
                }
                Item::Mask { rect, image, color } => {
                    self.images.draw(self.pixels, self.width, image, rect, (dx, dy), clip, Some(color), false)
                }
                Item::Gradient { rect, gradient } => {
                    if let Some(g) = self.list.gradients.get(gradient as usize) {
                        gradient::paint(self.pixels, self.width, screen(rect, dx, dy), clip, g);
                    }
                }
                Item::Masked { layers, .. } => {
                    if let Some(Frame::Fade(.., mask)) = self.corners.frames.last_mut() {
                        *mask = at as usize;
                    }
                    *skip = at as usize + layers as usize;
                }
                Item::ImageSize { .. } | Item::MaskLayer { .. } | Item::Field { .. } | Item::PushClip { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => {}
            }
    }

    // 項目 at を、step ずつずらして count 個並べる。area（画面の座標）の中にだけ描く
    fn tiles(&mut self, at: usize, area: Bounds, step: [i32; 2], count: [u32; 2]) {
        let Some(Item::Image { rect, .. } | Item::Mask { rect, .. } | Item::Gradient { rect, .. }) = self.list.entries.get(at).map(|e| e.item) else { return };
        if area.is_empty() || step[0] <= 0 || step[1] <= 0 {
            return;
        }
        let (dx, dy) = self.offset();
        // 1 枚目の左上と、並べる番号の範囲
        let first = [rect.x as i64 + dx, rect.y as i64 + dy];
        let size = [rect.w as i64, rect.h as i64];
        let range = |k: usize, lo: i32, hi: i32| {
            let s = step[k] as i64;
            let a = ((lo as i64 - first[k] - size[k]) * 64).div_euclid(s);
            let b = ((hi as i64 - first[k]) * 64).div_euclid(s) + 1;
            (a.clamp(0, count[k] as i64), b.clamp(0, count[k] as i64))
        };
        let ((x0, x1), (y0, y1)) = (range(0, area.x0, area.x1), range(1, area.y0, area.y1));
        let saved = self.area;
        let near = |v: i64| ((v + 32) >> 6) as i32;
        for j in y0..y1 {
            for i in x0..x1 {
                self.area.x0 = saved.x0.saturating_add(near(i * step[0] as i64));
                self.area.y0 = saved.y0.saturating_add(near(j * step[1] as i64));
                self.each(at, area, &mut 0);
            }
        }
        self.area = saved;
    }

    // background-clip: text の終わり。いまの画素（背景）を、直前の n_text 個の Text の文字の形にだけ、saved[start..]（背景を描く前）の上へ残す
    fn glyphs(&mut self, at: usize, area: Bounds, start: usize, n_text: usize, region: Bounds) {
        let n = (area.x1 - area.x0).max(0) as usize * (area.y1 - area.y0).max(0) as usize;
        let ok = n > 0 && self.corners.saved.len() == start + n;
        if ok {
            let (dx, dy) = self.offset();
            // 背景を写して、文字の濃さ（白で描いた字）を黒い地に作る
            raster::save(self.pixels, self.width, area, &mut self.corners.saved);
            raster::fill(self.pixels, self.width, area, 0);
            for i in at.saturating_sub(n_text)..at {
                let entry = &self.list.entries[i];
                let Item::Text { x, y, font, start: from, len, .. } = entry.item else { continue };
                let Some(text) = self.list.text.get(from as usize..(from as usize).saturating_add(len as usize)) else { continue };
                let (above, below) = index::range(entry);
                if above as i64 + dy >= area.y1 as i64 || below as i64 + dy <= area.y0 as i64 {
                    continue;
                }
                let clip = self.index.clip(i as u32).moved(dx, dy, region).and(area);
                if !clip.is_empty() {
                    self.text(clip, x as i64 + dx, y as i64 + dy, font, 0xFFFF_FFFF, text);
                }
            }
            raster::keep(self.pixels, self.width, area, &self.corners.saved[start..start + n], &self.corners.saved[start + n..]);
        }
        self.corners.saved.truncate(start);
    }

    // 変換した絵（at の PushOpacity から対の PopClip まで）を、写して重ねる。PopClip の位置を skip に入れる
    fn group(&mut self, at: usize, region: Bounds, clip: Bounds, skip: &mut usize) {
        let end = self.end_of(at);
        *skip = end;
        let Some((m, rect, t)) = self.placed(at) else { return };
        let (rx, ry) = (rect.x as f32, rect.y as f32);
        let persp = (t.persp[0] > 0.0).then(|| [t.persp[0], rx + t.persp[1], ry + t.persp[2]]);
        if !t.preserve {
            return self.stamp((at, end), rect, &t, &m, persp, region, clip);
        }
        let mut pieces = Vec::new();
        let saved = (self.space, self.persp);
        self.pieces((at, end), rect, &t, &m, persp, &mut pieces);
        for i in order(pieces) {
            (self.space, self.persp) = (None, None);
            let plain = layout::Transform { filter: (0, 0), ..t };
            let t = if i.whole { self.list.entries.get(i.range.0).and_then(|e| self.transform_of(e)).unwrap_or(plain) } else { plain };
            self.stamp(i.range, i.rect, &t, &i.m, i.persp, region, clip);
        }
        (self.space, self.persp) = saved;
    }

    fn transform_of(&self, e: &layout::Entry) -> Option<layout::Transform> {
        let Item::PushOpacity { transform, .. } = e.item else { return None };
        self.list.transforms.get(transform as usize).copied()
    }

    // at から始まる組の終わり（対の PopClip の番号）
    fn end_of(&self, at: usize) -> usize {
        diff::close(self.list, at)
    }

    // 変換した絵 at の、ページの座標での行列
    fn placed(&self, at: usize) -> Option<(warp::M4, Rect, layout::Transform)> {
        let e = self.list.entries.get(at)?;
        let Item::PushOpacity { rect, .. } = e.item else { return None };
        let t = self.transform_of(e)?;
        let (rx, ry) = (rect.x as f32, rect.y as f32);
        let mut m = warp::mul(&warp::mul(&warp::translate(rx, ry), &t.m), &warp::translate(-rx, -ry));
        if let (Some(p), true) = (self.persp, t.in_persp) {
            m = warp::mul(&warp::perspective(p[0], p[1], p[2]), &m);
        }
        if let (Some(space), true) = (&self.space, t.in_space) {
            m = warp::mul(space, &m);
        }
        Some((m, rect, t))
    }

    // 3D の空間を作る組の中を、自分の面と、同じ空間の子に分ける
    fn pieces(&mut self, (at, end): (usize, usize), rect: Rect, t: &layout::Transform, m: &warp::M4, persp: Option<[f32; 3]>, out: &mut Vec<Piece>) {
        let shown = !t.hidden_back || warp::det(&warp::project(m)) >= 0.0;
        let saved = (self.space, self.persp);
        (self.space, self.persp) = (Some(*m), persp);
        let (mut i, mut from) = (at + 1, at + 1);
        while i <= end {
            let group = match self.list.entries.get(i).map(|e| e.item) {
                Some(Item::PushOpacity { .. }) => self.placed(i).filter(|(.., t)| t.in_space),
                _ => None,
            };
            if group.is_none() && i < end {
                i = match self.list.entries[i].item {
                    Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } | Item::PushText { .. } => self.end_of(i) + 1,
                    _ => i + 1,
                };
                continue;
            }
            let drawn = |e: &layout::Entry| !matches!(e.item, Item::Pos { .. } | Item::Layer { .. } | Item::Part { .. } | Item::Body);
            if shown && self.list.entries[from..i].iter().any(drawn) {
                out.push(Piece { range: (from - 1, i), whole: false, rect, m: *m, persp: None });
            }
            let Some((m, rect, t)) = group else { break };
            let stop = self.end_of(i);
            let own = (t.persp[0] > 0.0).then(|| [t.persp[0], rect.x as f32 + t.persp[1], rect.y as f32 + t.persp[2]]);
            if t.preserve {
                self.pieces((i, stop), rect, &t, &m, own, out);
            } else {
                out.push(Piece { range: (i, stop), whole: true, rect, m, persp: own });
            }
            (i, from) = (stop + 1, stop + 1);
        }
        (self.space, self.persp) = saved;
    }

    // 絵 1 枚（at の次から end の前まで）を m で写して重ねる
    #[allow(clippy::too_many_arguments)]
    fn stamp(&mut self, (at, end): (usize, usize), rect: Rect, t: &layout::Transform, m: &warp::M4, persp: Option<[f32; 3]>, region: Bounds, clip: Bounds) {
        let entries = &self.list.entries;
        let alpha = match entries[at].item {
            Item::PushOpacity { alpha, .. } => alpha,
            _ => 255,
        };
        let h = warp::project(m);
        if t.hidden_back && warp::det(&h) < 0.0 {
            return;
        }
        let Some(inverse) = warp::invert(&h) else { return };
        let (dx, dy) = self.offset();
        let shown = Bounds { x0: 0, y0: 0, x1: self.width as i32, y1: self.height as i32 }.and(region).and(clip);
        if shown.is_empty() {
            return;
        }
        // 平行移動だけで不透明なら、画素に丸めて、そのまま描く（字がぼけない）
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let ops = self.list.filters.get(t.filter.0 as usize..(t.filter.0 + t.filter.1) as usize).unwrap_or(&[]);
        let masked = matches!(entries.get(at + 1).map(|e| e.item), Some(Item::Masked { .. }));
        if ops.is_empty() && !masked && !t.isolate && t.blend == layout::Blend::Normal && alpha >= 255 && near(h[0], 1.0) && near(h[1], 0.0) && near(h[3], 0.0) && near(h[4], 1.0) && near(h[8], 1.0) && h[6].abs() < 1e-7 && h[7].abs() < 1e-7 {
            let round = |v: f32| warp::floor(v + 0.5) as i64;
            let saved = self.area;
            self.area = Bounds {
                x0: (saved.x0 as i64 + round(h[2])).clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32,
                y0: (saved.y0 as i64 + round(h[5])).clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32,
                ..saved
            };
            let around = (core::mem::replace(&mut self.persp, persp), self.space.take());
            let mut next = 0usize;
            for i in at + 1..end {
                if i <= next && next != 0 {
                    continue;
                }
                self.each(i, shown, &mut next);
            }
            (self.persp, self.space) = around;
            self.area = saved;
            return;
        }
        // この箱の backdrop-filter は、絵ではなく下の画素に掛ける
        let still = near(h[0], 1.0) && near(h[1], 0.0) && near(h[3], 0.0) && near(h[4], 1.0) && h[6].abs() < 1e-7 && h[7].abs() < 1e-7;
        let first = (at + 1..end).find(|&i| !matches!(entries[i].item, Item::Pos { .. } | Item::Layer { .. } | Item::Part { .. }));
        if still && !self.apart && !masked && let Some(Item::Backdrop { rect, .. }) = first.map(|i| entries[i].item) {
            let moved = (dx + warp::floor(h[2] + 0.5) as i64, dy + warp::floor(h[5] + 0.5) as i64);
            let area = screen(rect, moved.0, moved.1).and(shown);
            let start = self.corners.saved.len();
            raster::save(self.pixels, self.width, area, &mut self.corners.saved);
            let saved = self.area;
            self.area.x0 += (moved.0 - dx) as i32;
            self.area.y0 += (moved.1 - dy) as i32;
            self.step(first.unwrap_or(at), shown, &mut 0);
            self.area = saved;
            raster::mix(self.pixels, self.width, area, &self.corners.saved[start..], alpha);
            self.corners.saved.truncate(start);
        }
        // 画面に出す範囲に対応する、絵の範囲（ページの座標）
        let back = |v: i32, by: i64| (v as i64 - by).clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32;
        let page = Bounds { x0: back(shown.x0, dx), y0: back(shown.y0, dy), x1: back(shown.x1, dx), y1: back(shown.y1, dy) };
        let reach = filter::reach(ops);
        let want = match warp::bounds(&inverse, page) {
            Some(b) => b.grown(reach).and(Bounds::of(rect)),
            None => Bounds::of(rect),
        };
        if want.is_empty() {
            return;
        }
        // 拡大して写すなら、写す先の倍率で絵を作る（字や線をぼかさない）
        let area_px = (want.x1 - want.x0) as f64 * (want.y1 - want.y0) as f64;
        let zoom = {
            let s = (libm_hypot(h[0], h[3]).max(libm_hypot(h[1], h[4])) / h[8].abs().max(1e-6)) as f64;
            let fit = libm_sqrt((1 << 22) as f64 / area_px.max(1.0)).min(8000.0 / (want.x1 - want.x0).max(1) as f64).min(8000.0 / (want.y1 - want.y0).max(1) as f64);
            let k = s.min(fit).min(4.0);
            (h[6].abs() < 1e-7 && h[7].abs() < 1e-7 && persp.is_none() && self.persp.is_none() && self.space.is_none() && !masked && k > 1.05).then_some(k)
        };
        let end_at = end;
        let zoomed = zoom.and_then(|k| zoom::scaled(self.list, at, end_at, k, t.filter, self.selection).map(|z| (k, z)));
        let (k, list, ops, want_z, rect_z, inverse) = match &zoomed {
            Some((k, z)) => {
                let f = *k;
                let lo = |v: i32| warp::floor((v as f64 * f) as f32);
                let hi = |v: i32| warp::floor((v as f64 * f) as f32) + 1;
                let wz = Bounds { x0: lo(want.x0), y0: lo(want.y0), x1: hi(want.x1), y1: hi(want.y1) };
                let rz = Rect { x: warp::floor((rect.x as f64 * f + 0.5) as f32), y: warp::floor((rect.y as f64 * f + 0.5) as f32), w: rect.w, h: rect.h };
                let mut inv = inverse;
                for v in &mut inv[..6] {
                    *v *= f as f32;
                }
                let ops = z.list.filters.get(z.filter.0 as usize..(z.filter.0 + z.filter.1) as usize).unwrap_or(&[]);
                (f, &z.list, ops, wz, rz, inv)
            }
            None => (1.0, self.list, ops, want, rect, inverse),
        };
        let (w, h2) = ((want_z.x1 - want_z.x0) as usize, (want_z.y1 - want_z.y0) as usize);
        if w > 8192 || h2 > 8192 || w * h2 > 1 << 22 {
            return;
        }
        let Some(mut pair) = warp::Pair::new(w, h2) else { return };
        let area = Bounds { x0: -want_z.x0, y0: -want_z.y0, x1: w as i32 - want_z.x0, y1: h2 as i32 - want_z.y0 };
        {
            let mut corners = Corners::default();
            let local = zoomed.as_ref().map(|_| Index::new(list));
            let mut sub = Pass {
                list,
                index: local.as_ref().unwrap_or(self.index),
                faces: &mut *self.faces,
                images: &mut *self.images,
                found: &mut *self.found,
                corners: &mut *self.corners,
                pixels: &mut pair.black[..],
                twin: Some((&mut pair.white[..], &mut corners)),
                width: w,
                height: h2,
                area,
                scroll: (0, 0),
                focus: None,
                selection: match &zoomed { Some((_, z)) => &z.selection, None => self.selection },
                ground: self.ground,
                persp,
                space: None,
                apart: true,
                hidden: None,
            };
            let inner = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h2 as i32 };
            let mut next = 0usize;
            let (from, to) = if zoomed.is_some() { (1, list.entries.len() - 1) } else { (at + 1, end) };
            for i in from..to {
                if i <= next && next != 0 {
                    continue;
                }
                sub.each(i, inner, &mut next);
            }
        }
        filter::apply(&mut pair, w, h2, ops, &list.text, (want_z.x0 - rect_z.x, want_z.y0 - rect_z.y));
        if masked && let Some(cover) = self.cover(at + 1, Bounds { x0: 0, y0: 0, x1: w as i32, y1: h2 as i32 }, (-want.x0 as i64, -want.y0 as i64)) {
            mask::cut(&mut pair, &cover);
        }
        let dest = match warp::bounds(&h, want) {
            Some(b) => b.moved(dx, dy, shown),
            None => shown,
        };
        let alpha = alpha.min(255);
        let _ = k;
        warp::composite(self.pixels, self.twin.as_mut().map(|t| &mut *t.0), self.width, dest, (dx, dy), &inverse, &pair.black, &pair.white, (want_z.x0, want_z.y0), (w, h2), alpha, t.blend);
    }

    // 字の a から b byte の地の範囲（画面の座標。clip の中）。x は字の左端、高さは行の高さ
    #[allow(clippy::too_many_arguments)]
    fn mark_area(&mut self, clip: Bounds, (x, y): (i64, i64), entry: &layout::Entry, dy: i64, spec: FontSpec, text: &str, a: u32, b: u32) -> Bounds {
        let Some(font) = self.faces.get(spec) else { return Bounds { x0: 0, y0: 0, x1: 0, y1: 0 } };
        let at = |v: i64| v.clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32;
        // 隣の字のかたまりとの間に隙間ができないよう、終わりは切り上げる
        let width = |faces: &mut Faces, s: &str| faces.width(font, spec, s) as i64;
        let (mut from, mut to) = (width(&mut self.faces, text.get(..a as usize).unwrap_or("")), width(&mut self.faces, text.get(..b as usize).unwrap_or("")));
        if spec.glyphs == Glyphs::Combined && a < b {
            // 並びの全体で 1 字なので、一部でも全体を塗る
            (from, to) = (0, width(&mut self.faces, text));
        } else if font::rtl(text) {
            let all = width(&mut self.faces, text);
            (from, to) = (all - to, all - from);
        }
        if spec.turn != 0 {
            let (a, b) = (from >> 6, ((to + 63) >> 6).max((from >> 6) + 1));
            let m = self.faces.fonts.metrics(font);
            let (mut up, mut down) = ((m.ascent + 63) as i64 >> 6, (m.descent + 63) as i64 >> 6);
            if spec.glyphs != Glyphs::Along {
                (up, down) = ((up + down + 1) / 2, (up + down) / 2);
            }
            let band = match spec.turn {
                3 => Bounds { x0: at(x - up), y0: at(y - b), x1: at(x + down), y1: at(y - a) },
                _ => Bounds { x0: at(x - down), y0: at(y + a), x1: at(x + up), y1: at(y + b) },
            };
            return band.and(clip);
        }
        let (x0, x1) = (x + (from >> 6), x + ((to + 63) >> 6));
        Bounds { x0: at(x0), y0: at(entry.top as i64 + dy), x1: at(x1.max(x0 + 1)), y1: at(entry.bottom as i64 + dy) }.and(clip)
    }

    // 選んだ所の地を塗る
    #[allow(clippy::too_many_arguments)]
    fn mark(&mut self, clip: Bounds, x: (i64, i64), entry: &layout::Entry, dy: i64, spec: FontSpec, text: &str, a: u32, b: u32) {
        let band = self.mark_area(clip, x, entry, dy, spec, text, a, b);
        raster::paint(self.pixels, self.width, band, SELECT_COLOR);
    }

    // 画面の (x, y) を左端・基線にして描く字が掛かる範囲（clip の中）
    fn text_area(&mut self, clip: Bounds, x: i64, y: i64, spec: FontSpec, text: &str) -> Bounds {
        let Some(font) = self.faces.get(spec) else { return Bounds { x0: 0, y0: 0, x1: 0, y1: 0 } };
        let wide = if spec.turn == 0 && x >= clip.x1 as i64 || x.abs() > FAR || y.abs() > FAR { 0 } else { self.faces.width(font, spec, text) as i64 >> 6 };
        vertical::reach(spec, (x, y), wide).and(clip)
    }

    // 字の影。字の形をぼかして、色を重ねる
    #[allow(clippy::too_many_arguments)]
    fn text_shadow(&mut self, clip: Bounds, x: i64, y: i64, spec: FontSpec, color: u32, blur: u32, text: &str) {
        let m = (blur as i32 * 3 / 2 + RADIUS_UNIT - 1) / RADIUS_UNIT + 1;
        let all = Bounds { x0: clip.x0 - 2 * m, y0: clip.y0 - 2 * m, x1: clip.x1 + 2 * m, y1: clip.y1 + 2 * m };
        let area = self.text_area(all, x, y, spec, text).grown(m).and(all);
        let visible = area.and(clip);
        if visible.is_empty() {
            return;
        }
        shadow::glyphs(self.pixels, self.width, &mut self.corners.shadow, area, visible, color, blur, |pixels, w, h| {
            let at = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
            self.faces.fonts.set_flat(true);
            draw_line(self.faces, pixels, (w, h), at, (x - area.x0 as i64, y - area.y0 as i64), spec, 0xFF_FFFF, text);
            self.faces.fonts.set_flat(false);
        });
    }

    // 字に掛かる所を空けて線を引く（CSS Text Decoration 4 §2.8）
    fn underline(&mut self, at: usize, rect: Rect, color: u32, all: bool, (dx, dy): (i64, i64), clip: Bounds) {
        let seen = Bounds::of(rect).moved(dx, dy, clip);
        if seen.is_empty() {
            return;
        }
        let view = Bounds { x0: (seen.x0 as i64 - dx) as i32, y0: (seen.y0 as i64 - dy) as i32, x1: (seen.x1 as i64 - dx) as i32, y1: (seen.y1 as i64 - dy) as i32 };
        for part in ink::pieces(self.faces, &self.list.text, self.list.entries[at + 1..].iter().map(|e| &e.item), rect, all, view) {
            raster::paint(self.pixels, self.width, Bounds::of(part).moved(dx, dy, clip), color);
        }
    }

    // 画面の (x, y) を左端・基線にして字を描く
    fn text(&mut self, clip: Bounds, x: i64, y: i64, spec: FontSpec, color: u32, text: &str) {
        draw_line(self.faces, self.pixels, (self.width, self.height), clip, (x, y), spec, color, text);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(faces: &mut Faces, pixels: &mut [u32], size: (usize, usize), clip: Bounds, (x, y): (i64, i64), spec: FontSpec, color: u32, text: &str) {
    if spec.turn != 0 || spec.glyphs != Glyphs::Along {
        vertical::draw(faces, pixels, size, clip, (x, y), spec, color, text);
    } else if x < clip.x1 as i64 && x >= -FAR && y.abs() <= FAR {
        draw_text(faces, pixels, size, clip, x * UNIT as i64, y, spec, color, text);
    }
}

// 横に並べた字を描く。pen は左端（1/64 px）
#[allow(clippy::too_many_arguments)]
fn draw_text(faces: &mut Faces, pixels: &mut [u32], (width, height): (usize, usize), clip: Bounds, mut pen: i64, y: i64, spec: FontSpec, color: u32, mut text: &str) {
    let Some(font) = faces.get(spec) else { return };
    let fonts = &mut faces.fonts;
    let spaced = spec.letter != 0 || spec.word != 0;
    if text.len() > LONG_TEXT && !spaced && !font::rtl(text) {
        // 切り抜きの左に隠れる字と、右にはみ出す字を省く
        let room = |width: i64| width.clamp(0, i32::MAX as i64) as i32;
        let slack = spec.px.max(12) as i64 * 2 * UNIT as i64; // 字の絵が送り幅からはみ出す分
        let (hidden, width) = fonts.fit(font, text, room(clip.x0 as i64 * UNIT as i64 - slack - pen));
        text = text.get(hidden..).unwrap_or("");
        pen += width as i64;
        let (visible, _) = fonts.fit(font, text, room(clip.x1 as i64 * UNIT as i64 + slack - pen));
        text = text.get(..visible).unwrap_or("");
    }
    let mut target = Target { pixels, width, height, stride: width, clip: font::Rect { x0: clip.x0, y0: clip.y0, x1: clip.x1, y1: clip.y1 } };
    let pen = pen.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let color = color & 0xFF_FFFF;
    fonts.draw_spaced(&mut target, font, pen, y as i32, color, text, spacing(spec));
}

fn libm_hypot(a: f32, b: f32) -> f32 {
    libm_sqrt((a * a + b * b) as f64) as f32
}

// 平方根（ニュートン法）
fn libm_sqrt(v: f64) -> f64 {
    if !(v > 0.0) {
        return 0.0;
    }
    let mut x = if v > 1.0 { v } else { 1.0 };
    for _ in 0..40 {
        x = 0.5 * (x + v / x);
    }
    x
}
