//! 要素ごとのプロパティ。属性、`<style>` の規則、style 属性の順に重ね、親から継承する

use alloc::vec::Vec;

use tiny_skia::{FillRule, LineCap, LineJoin};

use crate::css::{self, Sheet};
use crate::value::{self, Length, Rgba};
use crate::xml::Doc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Paint<'d> {
    None,
    Current, // currentColor
    Color(Rgba),
    Url(&'d str, Fallback), // url(#id) と、参照先がないときの色
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fallback {
    None,
    Current,
    Color(Rgba),
}

/// transform-box。content-box は fill-box、border-box は stroke-box として扱う
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TransformBox {
    ViewBox,
    FillBox,
    StrokeBox,
}

/// text-anchor
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// dominant-baseline
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Baseline {
    Alphabetic,
    Middle,
    Central,
    Hanging,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub struct Style<'d> {
    // 継承する
    pub font_family: &'d str,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub letter_spacing: f32,
    pub anchor: Anchor,
    pub baseline: Baseline,
    pub preserve: bool, // 空白を詰めない
    pub fill: Paint<'d>,
    pub stroke: Paint<'d>,
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    pub stroke_width: Length,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f32,
    pub dash_array: &'d str, // 使うときに読む。"" は実線
    pub dash_offset: Length,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub color: Rgba,
    pub visible: bool,
    pub marker: bool, // 対応していない marker がある
    // 継承しない
    pub opacity: f32,
    pub blend: crate::blend::Blend,
    pub isolate: bool,
    pub display: bool,
    pub clip_path: &'d str,         // 参照先の id。"" はなし
    pub transform: Option<&'d str>, // CSS の transform。属性より優先する
    pub transform_origin: Option<&'d str>, // なければ 0 0
    pub transform_box: TransformBox,
    pub translate: Option<&'d str>,
    pub rotate: Option<&'d str>,
    pub scale: Option<&'d str>,
    pub stop_color: Paint<'d>,
    pub stop_opacity: f32,
    pub mask: &'d str,          // 参照先の id。"" はなし
    pub mask_alpha: bool,       // mask-type: alpha（mask 要素に付く）
    pub overflow_visible: bool, // 入れ子の svg と symbol の枠で切り抜かない
    pub filter: &'d str,        // 参照先の id。"" はなし
    pub filter_other: bool,     // url() 以外の filter の関数がある（描かない）
    pub linear: bool,           // color-interpolation-filters: linearRGB（継承する）
    pub flood: Paint<'d>,       // flood-color
    pub flood_opacity: f32,
}

/// `url(#id)` の id と、その後ろの残り
fn url(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("url(")?;
    let end = rest.find(')')?;
    let target = rest[..end].trim().trim_matches(['"', '\'']);
    Some((target.strip_prefix('#')?, rest[end + 1..].trim()))
}

fn paint(text: &str) -> Option<Paint<'_>> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") {
        return Some(Paint::None);
    }
    if text.eq_ignore_ascii_case("currentColor") {
        return Some(Paint::Current);
    }
    if text.starts_with("url(") {
        // 文書の外への参照は描けない
        let (id, rest) = url(text)?;
        let fallback = match paint(rest) {
            Some(Paint::Current) => Fallback::Current,
            Some(Paint::Color(color)) => Fallback::Color(color),
            _ => Fallback::None,
        };
        return Some(Paint::Url(id, fallback));
    }
    // context-fill など、ここで描けないものは塗らない
    if text.starts_with("context-") {
        return Some(Paint::None);
    }
    value::color(text).map(Paint::Color)
}

impl<'d> Style<'d> {
    pub fn root(color: Rgba) -> Style<'d> {
        Style {
            font_family: "",
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            letter_spacing: 0.0,
            anchor: Anchor::Start,
            baseline: Baseline::Alphabetic,
            preserve: false,
            fill: Paint::Color(Rgba::BLACK),
            stroke: Paint::None,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            stroke_width: Length::px(1.0),
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 4.0,
            dash_array: "",
            dash_offset: Length::ZERO,
            fill_rule: FillRule::Winding,
            clip_rule: FillRule::Winding,
            color,
            visible: true,
            marker: false,
            opacity: 1.0,
            blend: crate::blend::Blend::Normal,
            isolate: false,
            display: true,
            clip_path: "",
            transform: None,
            transform_origin: None,
            transform_box: TransformBox::ViewBox,
            translate: None,
            rotate: None,
            scale: None,
            stop_color: Paint::Color(Rgba::BLACK),
            stop_opacity: 1.0,
            mask: "",
            mask_alpha: false,
            overflow_visible: false,
            filter: "",
            filter_other: false,
            linear: true,
            flood: Paint::Color(Rgba::BLACK),
            flood_opacity: 1.0,
        }
    }

    /// 子に渡すもの。継承しないプロパティを初期値に戻す
    fn inherited(&self) -> Style<'d> {
        Style {
            opacity: 1.0,
            blend: crate::blend::Blend::Normal,
            isolate: false,
            display: true,
            clip_path: "",
            transform: None,
            transform_origin: None,
            transform_box: TransformBox::ViewBox,
            translate: None,
            rotate: None,
            scale: None,
            stop_color: Paint::Color(Rgba::BLACK),
            stop_opacity: 1.0,
            mask: "",
            mask_alpha: false,
            overflow_visible: false,
            filter: "",
            filter_other: false,
            flood: Paint::Color(Rgba::BLACK),
            flood_opacity: 1.0,
            ..*self
        }
    }

    /// font の一括の指定: [斜体 | 太さ ...]* 大きさ[/行の高さ] 名前
    fn font(&mut self, parent: &Style<'d>, text: &'d str) {
        let (mut italic, mut bold) = (false, 400);
        let mut rest = text;
        loop {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = &rest[..end];
            let size = word.split('/').next().unwrap_or("");
            match word {
                "" => return,
                "italic" | "oblique" => italic = true,
                "normal" | "small-caps" => {}
                _ if !size.ends_with(|c: char| c.is_ascii_digit()) && font_size(size, parent.font_size).is_some() => {
                    self.font_size = font_size(size, parent.font_size).unwrap_or(16.0);
                    (self.italic, self.font_weight, self.font_family) = (italic, bold, rest[end..].trim());
                    return;
                }
                _ => match weight(word, parent.font_weight) {
                    Some(w) => bold = w,
                    None => return,
                },
            }
            rest = rest[end..].trim_start();
        }
    }

    /// 1 つの宣言を当てる。読めない値は無視する
    fn set(&mut self, parent: &Style<'d>, name: &str, text: &'d str) {
        let text = text.trim();
        if text == "inherit" {
            match name {
                "fill" => self.fill = parent.fill,
                "stroke" => self.stroke = parent.stroke,
                "opacity" => self.opacity = parent.opacity,
                "display" => self.display = parent.display,
                "stop-color" => self.stop_color = parent.stop_color,
                "stop-opacity" => self.stop_opacity = parent.stop_opacity,
                "color" => self.color = parent.color,
                _ => {}
            }
            return;
        }
        let rule = |text: &str| match text {
            "nonzero" => Some(FillRule::Winding),
            "evenodd" => Some(FillRule::EvenOdd),
            _ => None,
        };
        match name {
            "fill" => self.fill = paint(text).unwrap_or(self.fill),
            "stroke" => self.stroke = paint(text).unwrap_or(self.stroke),
            "fill-opacity" => self.fill_opacity = value::ratio(text).unwrap_or(self.fill_opacity),
            "stroke-opacity" => self.stroke_opacity = value::ratio(text).unwrap_or(self.stroke_opacity),
            "opacity" => self.opacity = value::ratio(text).unwrap_or(self.opacity),
            "stop-opacity" => self.stop_opacity = value::ratio(text).unwrap_or(self.stop_opacity),
            "stroke-width" => {
                self.stroke_width =
                    value::length(text).filter(|length| length.value >= 0.0).unwrap_or(self.stroke_width)
            }
            "stroke-linecap" => {
                self.line_cap = match text {
                    "butt" => LineCap::Butt,
                    "round" => LineCap::Round,
                    "square" => LineCap::Square,
                    _ => self.line_cap,
                }
            }
            "stroke-linejoin" => {
                self.line_join = match text {
                    "miter" | "miter-clip" | "arcs" => LineJoin::Miter,
                    "round" => LineJoin::Round,
                    "bevel" => LineJoin::Bevel,
                    _ => self.line_join,
                }
            }
            "stroke-miterlimit" => {
                self.miter_limit = value::number(text).filter(|&limit| limit >= 1.0).unwrap_or(self.miter_limit)
            }
            "stroke-dasharray" => self.dash_array = if text == "none" { "" } else { text },
            "stroke-dashoffset" => self.dash_offset = value::length(text).unwrap_or(self.dash_offset),
            "fill-rule" => self.fill_rule = rule(text).unwrap_or(self.fill_rule),
            "clip-rule" => self.clip_rule = rule(text).unwrap_or(self.clip_rule),
            "color" => {
                // color: currentColor は親の色のまま
                if !text.eq_ignore_ascii_case("currentColor") {
                    self.color = value::color(text).unwrap_or(self.color);
                }
            }
            "font-family" => self.font_family = text,
            "font-size" => self.font_size = font_size(text, parent.font_size).unwrap_or(self.font_size),
            "font-weight" => self.font_weight = weight(text, parent.font_weight).unwrap_or(self.font_weight),
            "font-style" => self.italic = text.starts_with("italic") || text.starts_with("oblique"),
            "font" => self.font(parent, text),
            "letter-spacing" => {
                self.letter_spacing = match text.strip_suffix("em").filter(|n| !n.ends_with('r')) {
                    Some(n) => value::number(n).map_or(0.0, |v| v * self.font_size),
                    None => value::length(text).map_or(0.0, |length| length.resolve(self.font_size)),
                }
            }
            "text-anchor" => {
                self.anchor = match text {
                    "start" => Anchor::Start,
                    "middle" => Anchor::Middle,
                    "end" => Anchor::End,
                    _ => self.anchor,
                }
            }
            "dominant-baseline" | "alignment-baseline" => {
                self.baseline = match text {
                    "middle" => Baseline::Middle,
                    "central" | "mathematical" => Baseline::Central,
                    "hanging" => Baseline::Hanging,
                    "text-top" | "text-before-edge" | "before-edge" => Baseline::Top,
                    "text-bottom" | "text-after-edge" | "after-edge" | "ideographic" => Baseline::Bottom,
                    "auto" | "alphabetic" | "baseline" => Baseline::Alphabetic,
                    _ => self.baseline,
                }
            }
            "xml:space" => self.preserve = text == "preserve",
            "white-space" => self.preserve = text.starts_with("pre") && text != "pre-line",
            "stop-color" => self.stop_color = paint(text).unwrap_or(self.stop_color),
            "visibility" => {
                self.visible = match text {
                    "visible" => true,
                    "hidden" | "collapse" => false,
                    _ => self.visible,
                }
            }
            "display" => self.display = text != "none",
            "clip-path" => self.clip_path = url(text).map_or("", |(id, _)| id),
            "transform" => {
                if value::css_transform(text, 0.0, 0.0).is_some() {
                    self.transform = Some(text);
                }
            }
            "translate" => {
                if value::translate_property(text, 0.0, 0.0).is_some() {
                    self.translate = Some(text);
                }
            }
            "rotate" => {
                if value::rotate_property(text).is_some() {
                    self.rotate = Some(text);
                }
            }
            "scale" => {
                if value::scale_property(text).is_some() {
                    self.scale = Some(text);
                }
            }
            "transform-origin" => {
                if value::origin(text).is_some() {
                    self.transform_origin = Some(text);
                }
            }
            "transform-box" => {
                self.transform_box = match text {
                    "view-box" => TransformBox::ViewBox,
                    "fill-box" | "content-box" => TransformBox::FillBox,
                    "stroke-box" | "border-box" => TransformBox::StrokeBox,
                    _ => self.transform_box,
                }
            }
            "mask" => self.mask = url(text).map_or("", |(id, _)| id),
            "mix-blend-mode" => self.blend = crate::blend::Blend::parse(text).unwrap_or(self.blend),
            "isolation" => self.isolate = text == "isolate",
            "mask-type" => self.mask_alpha = text == "alpha",
            "overflow" => self.overflow_visible = matches!(text, "visible" | "auto"),
            "marker" | "marker-start" | "marker-mid" | "marker-end" => self.marker = text != "none",
            "filter" => {
                self.filter = "";
                self.filter_other = false;
                // url() が 1 つだけのときは描ける。関数との組は描かない
                match url(text) {
                    Some((id, rest)) if rest.is_empty() => self.filter = id,
                    _ => self.filter_other = text != "none",
                }
            }
            "color-interpolation-filters" => {
                self.linear = match text {
                    "sRGB" => false,
                    "linearRGB" | "auto" => true,
                    _ => self.linear,
                }
            }
            "flood-color" => self.flood = paint(text).unwrap_or(self.flood),
            "flood-opacity" => self.flood_opacity = value::ratio(text).unwrap_or(self.flood_opacity).clamp(0.0, 1.0),
            _ => {}
        }
    }
}

fn font_size(text: &str, parent: f32) -> Option<f32> {
    let keyword = match text {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "larger" => parent * 1.2,
        "smaller" => parent / 1.2,
        _ => 0.0,
    };
    if keyword > 0.0 {
        return Some(keyword);
    }
    if let Some(n) = text.strip_suffix("em").filter(|n| !n.ends_with('r')) {
        return value::number(n).map(|v| v * parent).filter(|&v| v >= 0.0);
    }
    value::length(text).map(|length| length.resolve(parent)).filter(|&v| v >= 0.0)
}

fn weight(text: &str, parent: u16) -> Option<u16> {
    Some(match text {
        "normal" => 400,
        "bold" => 700,
        "bolder" if parent < 400 => 400,
        "bolder" => 900.min(parent.max(700)),
        "lighter" if parent < 600 => 100,
        "lighter" => 400,
        _ => value::number(text).filter(|v| (1.0..=1000.0).contains(v))? as u16,
    })
}

/// 要素のプロパティを決める
pub fn compute<'d>(
    doc: &'d Doc,
    sheet: &Sheet<'d>,
    node: u32,
    parent: &Style<'d>,
    scratch: &mut Vec<&'d str>,
) -> Style<'d> {
    let mut style = parent.inherited();
    let mut inline = "";
    for attr in doc.attrs(node) {
        match attr.name {
            "style" => inline = attr.value.as_ref(),
            "transform" => {} // 属性の transform は描く側で読む
            name => style.set(parent, name, attr.value.as_ref()),
        }
    }
    sheet.matching(doc, node, scratch);
    if scratch.is_empty() && inline.is_empty() {
        return style;
    }
    let bodies = scratch.iter().copied().chain(core::iter::once(inline));
    for (name, text, important) in bodies.clone().flat_map(css::declarations) {
        if !important {
            style.set(parent, name, text);
        }
    }
    for (name, text, important) in bodies.flat_map(css::declarations) {
        if important {
            style.set(parent, name, text);
        }
    }
    style
}
