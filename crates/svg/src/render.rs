//! 要素の木をたどって tiny-skia で描く

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, Mask, Paint as SkPaint, Path, PathBuilder, PathStroker, Pattern,
    Pixmap, PixmapMut, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

use crate::blend::Blend;
use crate::css::Sheet;
use crate::gradient::{Gradient, Shape, div255};
use crate::style::{self, Fallback, Paint, Style, TransformBox};
use crate::value::{self, Aspect, Length, Rgba, Scanner};
use crate::xml::{Doc, NONE};
use crate::{Skipped, path};

pub(crate) const MAX_DEPTH: u32 = 48; // 入れ子（use の先も数える）
const MAX_VISITS: u32 = 200_000; // 描く要素の延べ数（use で増える）
const MAX_LAYERS: u32 = 4; // 不透明度と切り抜きのための重ね描きの入れ子
const MAX_STOPS: usize = 256;
struct ImageFrame<'d> {
    href: &'d str,
    size: (f32, f32), // 画像の元の大きさ
    rect: Rect,
    fit: Transform,
}

const MAX_PICTURES: usize = 16; // 1 枚の中で読む画像の数
const MAX_PICTURE_BYTES: usize = 1 << 26; // 読む画像の画素の合計（バイト）
const MAX_KEPT: usize = 8 << 20; // Pictures に置く量（バイト）
const MAX_HREF: usize = 8; // グラデーションの href をたどる回数
const MAX_CLIP_DEPTH: u32 = 4; // clipPath の clip-path をたどる回数
const MAX_DASHES: f32 = 20_000.0; // 1 本のパスの破線の数
const MAX_TILE: u32 = 2048; // パターンの 1 枚の一辺（画素）
const MAX_TILE_AREA: u32 = 1 << 22; // パターンの 1 枚の画素数
const MAX_COORDINATE: f32 = 1e6; // 画素にした座標の大きさ。これより遠くに及ぶ図形は描かない（tiny-skia の計算が狂う）

/// 描く場所: 画素への変換、% の基準、入れ子の深さ
#[derive(Clone, Copy)]
pub(crate) struct At {
    pub ts: Transform,
    pub viewport: Viewport,
    pub depth: u32,
}

/// % の基準になる、いまのビューポートの大きさ
#[derive(Clone, Copy)]
pub(crate) struct Viewport {
    pub x: f32, // viewBox の左上
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Viewport {
    /// 縦横どちらでもない長さ（半径、線の幅）の基準
    pub(crate) fn diagonal(self) -> f32 {
        libm::sqrtf((self.width * self.width + self.height * self.height) / 2.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Shape,
    Group,
    Svg,
    Use,
    Switch,
    Quiet, // 描かないもの、定義だけのもの
    Text,
    Image,
    Animation,
    Script,
    ForeignObject,
    Unknown,
}

fn kind(name: &str) -> Kind {
    match name {
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => Kind::Shape,
        "g" | "a" => Kind::Group,
        "svg" => Kind::Svg,
        "use" => Kind::Use,
        "switch" => Kind::Switch,
        "" | "#text" | "defs" | "symbol" | "linearGradient" | "radialGradient" | "stop" | "clipPath" | "title" | "desc"
        | "metadata" | "style" | "mask" | "filter" | "pattern" | "marker" | "view" | "font" | "font-face"
        | "cursor" => Kind::Quiet,
        "text" | "tspan" | "textPath" | "tref" => Kind::Text,
        "image" => Kind::Image,
        "animate" | "animateTransform" | "animateMotion" | "animateColor" | "set" => Kind::Animation,
        "script" => Kind::Script,
        "foreignObject" => Kind::ForeignObject,
        _ => Kind::Unknown,
    }
}

/// filter の効果の要素か
pub(crate) fn is_primitive(name: &str) -> bool {
    name.starts_with("fe") && !matches!(name, "feMergeNode" | "feFuncR" | "feFuncG" | "feFuncB" | "feFuncA" | "feDistantLight" | "fePointLight" | "feSpotLight")
}

pub struct Renderer<'d> {
    pub(crate) doc: &'d Doc<'d>,
    sheet: Sheet<'d>,
    pub(crate) ids: BTreeMap<&'d str, u32>,
    pictures: BTreeMap<&'d str, Option<alloc::rc::Rc<Picture>>>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    base: Style<'d>, // 何も指定がないときのプロパティ
    pub skipped: Skipped,
    visits: u32,
    layers: u32,
    pub(crate) uses: Vec<u32>,         // たどっている途中の use の先（循環を見つける）
    coverage: Option<Mask>, // 自前のグラデーションで使う、図形の濃さを入れる面
    scratch: Vec<&'d str>,
    /// フラグメントで選んだ view 要素
    pub view: Option<u32>,
    /// 字の形をくれる相手
    pub letters: Option<&'d mut dyn crate::Type>,
    /// 字を描かずに、字の箱（要素, 左, 上, 右, 下）だけを集める
    pub(crate) cells: Option<Vec<(u32, [f32; 4])>>,
    patterns: Vec<u32>, // 描いている途中の pattern（循環を見つける）
}

/// % でない長さの属性
fn absolute(doc: &Doc, node: u32, name: &str) -> Option<f32> {
    let length = doc.attr(node, name).and_then(value::length)?;
    (length.unit == value::Unit::Px && length.value >= 0.0 && length.value.is_finite()).then_some(length.value)
}

/// 文書そのものの幅と高さ（px）。width と height、なければ viewBox、どれもなければ 300x150
pub fn size(doc: &Doc, root: u32) -> (f32, f32) {
    let absolute = |name: &str| absolute(doc, root, name);
    let view_box = doc.attr(root, "viewBox").and_then(value::view_box).filter(|vb| vb[2] > 0.0 && vb[3] > 0.0);
    match (absolute("width"), absolute("height"), view_box) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some(vb)) => (width, width * vb[3] / vb[2]),
        (None, Some(height), Some(vb)) => (height * vb[2] / vb[3], height),
        (None, None, Some(vb)) => (vb[2], vb[3]),
        (width, height, None) => (width.unwrap_or(300.0), height.unwrap_or(150.0)),
    }
}

/// 画像としての内在寸法（CSS Images 3）。% や無指定の幅・高さは None。比は width と height が正ならその比、なければ viewBox の比
pub fn intrinsic(doc: &Doc, root: u32, view: Option<u32>) -> ((Option<f32>, Option<f32>), Option<(f32, f32)>) {
    let (width, height) = (absolute(doc, root, "width"), absolute(doc, root, "height"));
    let view_box = doc.attr(view.unwrap_or(root), "viewBox").and_then(value::view_box).filter(|vb| vb[2] > 0.0 && vb[3] > 0.0);
    let ratio = match (width, height, view_box) {
        (Some(w), Some(h), _) if w > 0.0 && h > 0.0 => Some((w, h)),
        (_, _, Some(vb)) => Some((vb[2], vb[3])),
        _ => None,
    };
    ((width, height), ratio)
}

impl<'d> Renderer<'d> {
    pub fn new(doc: &'d Doc<'d>, css: &'d str, width: u32, height: u32, current_color: u32) -> Renderer<'d> {
        let mut ids = BTreeMap::new();
        for index in 0..doc.nodes.len() as u32 {
            if let Some(id) = doc.attr(index, "id") {
                ids.entry(id).or_insert(index); // 同じ id は先のものが勝つ
            }
        }
        let sheet = Sheet::parse(css);
        let mut skipped = Skipped { css: sheet.unsupported, ..Skipped::default() };
        skipped.limit += doc.truncated as u32;
        Renderer {
            doc,
            sheet,
            ids,
            pictures: BTreeMap::new(),
            width,
            height,
            base: Style::root(Rgba::from_argb(current_color)),
            skipped,
            visits: 0,
            layers: 0,
            uses: Vec::new(),
            coverage: None,
            scratch: Vec::new(),
            view: None,
            letters: None,
            cells: None,
            patterns: Vec::new(),
        }
    }

    /// 画素は 0xAARRGGBB（乗算済みでない）。画素の置き場が確保できなければ None
    pub fn render(&mut self, root: u32) -> Option<Vec<u32>> {
        let doc = self.doc;
        let (width, height) = (self.width, self.height);
        let count = width as usize * height as usize;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, 0u32);
        let Some(mut canvas) = PixmapMut::from_bytes(bytemuck::cast_slice_mut(&mut pixels), width, height) else {
            return Some(pixels);
        };
        let base = self.base;
        let style = self.compute(root, &base);
        // viewBox がなければ、文書の幅と高さ（両方とも絶対の長さのとき）を viewBox の代わりにして出力に合わせる
        let view_box = doc.attr(self.view.unwrap_or(root), "viewBox").and_then(value::view_box).or_else(|| {
            let (w, h) = (absolute(doc, root, "width")?, absolute(doc, root, "height")?);
            Some([0.0, 0.0, w, h])
        });
        let aspect = doc.attr(self.view.unwrap_or(root), "preserveAspectRatio").map_or(Aspect::default(), value::aspect);
        let (ts, viewport) = match view_box {
            Some(view_box) => (
                value::fit(view_box, aspect, width as f32, height as f32),
                Viewport { x: view_box[0], y: view_box[1], width: view_box[2], height: view_box[3] },
            ),
            None => (Some(Transform::identity()), Viewport { x: 0.0, y: 0.0, width: width as f32, height: height as f32 }),
        };
        if let (Some(ts), true) = (ts, style.display)
            && let Some(ts) = self.local(root, &style, ts, viewport)
        {
            let at = At { ts, viewport, depth: 1 };
            self.count_effects(&style);
            self.composite(&style, at, None, &mut canvas, |this, canvas| {
                for child in doc.children(root) {
                    this.draw_node(child, &style, at, canvas);
                }
            });
        }
        // tiny-skia の画素は乗算済みの R, G, B, A の並び
        for pixel in pixels.iter_mut() {
            let [r, g, b, a] = pixel.to_le_bytes();
            *pixel = match a {
                0 => 0,
                255 => 0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32,
                _ => {
                    let a = a as u32;
                    let straight = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255);
                    a << 24 | straight(r) << 16 | straight(g) << 8 | straight(b)
                }
            };
        }
        Some(pixels)
    }

    /// 何も指定がないときのプロパティ
    pub(crate) fn base(&self) -> Style<'d> {
        self.base
    }

    /// たどる要素を数える。上限を超えたら false
    pub(crate) fn visit_one(&mut self) -> bool {
        self.visits += 1;
        self.visits < MAX_VISITS
    }

    /// use の先
    pub(crate) fn target(&self, node: u32) -> Option<u32> {
        self.doc.href(node).and_then(|href| href.trim().strip_prefix('#')).and_then(|id| self.ids.get(id).copied())
    }

    pub(crate) fn compute(&mut self, node: u32, parent: &Style<'d>) -> Style<'d> {
        style::compute(self.doc, &self.sheet, node, parent, &mut self.scratch)
    }

    pub(crate) fn length(&self, node: u32, name: &str, base: f32) -> Option<f32> {
        self.doc.attr(node, name).and_then(value::length).map(|length| length.resolve(base))
    }

    /// 要素の transform（transform-origin と transform-box を含む）を ts に掛ける。描けない変換なら None
    fn local(&mut self, node: u32, style: &Style<'d>, ts: Transform, viewport: Viewport) -> Option<Transform> {
        let ts = ts.pre_concat(self.own_matrix(node, style, viewport, 0));
        (ts.is_finite() && ts.invert().is_some()).then_some(ts)
    }

    /// 要素の transform だけの行列。origin を中心にする。なければ単位行列
    pub(crate) fn own_matrix(&mut self, node: u32, style: &Style<'d>, viewport: Viewport, depth: u32) -> Transform {
        let css = style.transform;
        let text = css.or_else(|| self.doc.attr(node, "transform"));
        let individual = style.translate.is_some() || style.rotate.is_some() || style.scale.is_some();
        if text.is_none_or(|text| text.trim() == "none") && !individual {
            return Transform::identity();
        }
        // 基準の箱（左, 上, 右, 下）
        let reference = match style.transform_box {
            // viewBox の左上ではなく、座標系の原点に置く
            TransformBox::ViewBox => [0.0, 0.0, viewport.width, viewport.height],
            TransformBox::FillBox | TransformBox::StrokeBox => self
                .object_box(node, style, viewport, style.transform_box == TransformBox::StrokeBox, depth)
                .unwrap_or([0.0; 4]),
        };
        let (width, height) = (reference[2] - reference[0], reference[3] - reference[1]);
        // 読めない transform は、変換なしとして扱う
        let mut matrix = match (css, text) {
            (Some(text), _) => value::css_transform(text, width, height),
            (None, Some(text)) => value::transform(text),
            (None, None) => None,
        }
        .unwrap_or_default();
        // translate、rotate、scale の順に、transform の外側に掛ける
        if let Some(text) = style.scale {
            matrix = value::scale_property(text).unwrap_or_default().pre_concat(matrix);
        }
        if let Some(text) = style.rotate {
            matrix = value::rotate_property(text).unwrap_or_default().pre_concat(matrix);
        }
        if let Some(text) = style.translate {
            matrix = value::translate_property(text, width, height).unwrap_or_default().pre_concat(matrix);
        }
        let [x, y] = style.transform_origin.and_then(value::origin).unwrap_or([Length::ZERO; 2]);
        let (x, y) = (reference[0] + x.resolve(width), reference[1] + y.resolve(height));
        Transform::from_translate(x, y).pre_concat(matrix).pre_translate(-x, -y)
    }

    /// 要素の外接矩形（左, 上, 右, 下）。要素自身の transform の内側の座標。stroke なら線の分も含める
    fn object_box(&mut self, node: u32, style: &Style<'d>, viewport: Viewport, stroke: bool, depth: u32) -> Option<[f32; 4]> {
        let doc = self.doc;
        if depth >= MAX_DEPTH || self.visits >= MAX_VISITS {
            return None;
        }
        let name = doc.nodes[node as usize].name;
        match kind(name) {
            Kind::Shape => {
                let path = self.shape(node, name, viewport)?;
                let mut bounds = path::tight(&path);
                if stroke
                    && style.stroke != Paint::None
                    && let Some(line) = self.stroke(node, style, &path, viewport)
                    && let Some(outline) = path.stroke(&line, 1.0)
                {
                    bounds = outline.bounds();
                }
                Some([bounds.left(), bounds.top(), bounds.right(), bounds.bottom()])
            }
            Kind::Group | Kind::Use => {
                let (children, shift): (Vec<(u32, Style<'d>)>, Transform) = if kind(name) == Kind::Use {
                    let target = doc
                        .href(node)
                        .and_then(|href| href.trim().strip_prefix('#'))
                        .and_then(|id| self.ids.get(id).copied())?;
                    if self.uses.contains(&target) {
                        return None;
                    }
                    let x = self.length(node, "x", viewport.width).unwrap_or(0.0);
                    let y = self.length(node, "y", viewport.height).unwrap_or(0.0);
                    (vec![(target, *style)], Transform::from_translate(x, y))
                } else {
                    (doc.children(node).map(|child| (child, *style)).collect(), Transform::identity())
                };
                let mut union: Option<[f32; 4]> = None;
                let is_use = kind(name) == Kind::Use;
                if is_use {
                    self.uses.push(children[0].0);
                }
                for (child, parent) in children {
                    if !matches!(kind_of(doc, child), Kind::Shape | Kind::Group | Kind::Use) {
                        continue;
                    }
                    let child_style = self.compute(child, &parent);
                    if !child_style.display {
                        continue;
                    }
                    let Some(inner) = self.object_box(child, &child_style, viewport, stroke, depth + 1) else { continue };
                    let own = self.own_matrix(child, &child_style, viewport, depth + 1);
                    let mut corners = [
                        Point::from_xy(inner[0], inner[1]),
                        Point::from_xy(inner[2], inner[1]),
                        Point::from_xy(inner[0], inner[3]),
                        Point::from_xy(inner[2], inner[3]),
                    ];
                    shift.pre_concat(own).map_points(&mut corners);
                    for point in corners {
                        let b = union.get_or_insert([point.x, point.y, point.x, point.y]);
                        b[0] = b[0].min(point.x);
                        b[1] = b[1].min(point.y);
                        b[2] = b[2].max(point.x);
                        b[3] = b[3].max(point.y);
                    }
                }
                if is_use {
                    self.uses.pop();
                }
                union
            }
            _ => None,
        }
    }

    /// 祖先からたどって決めた、要素のプロパティ
    pub(crate) fn inherited_style(&mut self, node: u32) -> Style<'d> {
        let mut chain = [node; MAX_DEPTH as usize];
        let mut count = 1;
        while count < chain.len() {
            let parent = self.doc.nodes[chain[count - 1] as usize].parent;
            if parent == NONE {
                break;
            }
            chain[count] = parent;
            count += 1;
        }
        let mut style = self.base;
        for &node in chain[..count].iter().rev() {
            style = self.compute(node, &style);
        }
        style
    }

    fn count_effects(&mut self, style: &Style) {
        self.skipped.filter += style.filter_other as u32;
    }

    fn draw_node(&mut self, node: u32, parent: &Style<'d>, at: At, canvas: &mut PixmapMut) {
        let doc = self.doc;
        let name = doc.nodes[node as usize].name;
        let kind = kind(name);
        match kind {
            Kind::Quiet => return,
            Kind::Image => {}
            Kind::Animation => self.skipped.animation += 1,
            Kind::Script => self.skipped.script += 1,
            Kind::ForeignObject => self.skipped.foreign_object += 1,
            Kind::Unknown => self.skipped.unknown += 1,
            Kind::Shape | Kind::Text | Kind::Group | Kind::Svg | Kind::Use | Kind::Switch => {}
        }
        if !matches!(kind, Kind::Shape | Kind::Text | Kind::Group | Kind::Svg | Kind::Use | Kind::Switch | Kind::Image) {
            return;
        }
        if at.depth > MAX_DEPTH || self.visits >= MAX_VISITS {
            self.skipped.limit += 1;
            return;
        }
        self.visits += 1;
        let style = self.compute(node, parent);
        if !style.display {
            return;
        }
        let Some(ts) = self.local(node, &style, at.ts, at.viewport) else { return };
        let at = At { ts, ..at };
        let inside = At { depth: at.depth + 1, ..at };
        self.count_effects(&style);
        // objectBoundingBox の単位に要る外接矩形
        let bounds = if matches!(kind, Kind::Group | Kind::Use | Kind::Switch)
            && (!style.filter.is_empty() || !style.mask.is_empty() || !style.clip_path.is_empty())
        {
            self.object_box(node, &style, at.viewport, false, 0).and_then(|b| Rect::from_ltrb(b[0], b[1], b[2], b[3]))
        } else {
            None
        };
        match kind {
            Kind::Shape => self.draw_shape(node, name, &style, at, canvas),
            Kind::Image => {
                if let Some(frame) = self.image_frame(node, &style, at) {
                    self.composite(&style, at, None, canvas, |this, canvas| this.draw_image(&frame, at, canvas));
                }
            }
            Kind::Text if name == "text" => self.draw_text(node, &style, at, canvas),
            Kind::Group => self.composite(&style, at, bounds, canvas, |this, canvas| {
                for child in doc.children(node) {
                    this.draw_node(child, &style, inside, canvas);
                }
            }),
            Kind::Switch => {
                // 条件に合う最初の子だけを描く
                let pick = doc.children(node).find(|&child| {
                    let known = !matches!(kind_of(doc, child), Kind::Quiet | Kind::Unknown | Kind::ForeignObject);
                    let language = doc.attr(child, "systemLanguage").is_none_or(|list| {
                        list.split(',').any(|tag| matches!(tag.trim().split('-').next(), Some("en" | "ja")))
                    });
                    known && language && doc.attr(child, "requiredExtensions").is_none()
                });
                if let Some(child) = pick {
                    self.composite(&style, at, bounds, canvas, |this, canvas| {
                        this.draw_node(child, &style, inside, canvas);
                    });
                }
            }
            Kind::Svg => {
                let viewport = at.viewport;
                let x = self.length(node, "x", viewport.width).unwrap_or(0.0);
                let y = self.length(node, "y", viewport.height).unwrap_or(0.0);
                let width = self.length(node, "width", viewport.width).unwrap_or(viewport.width);
                let height = self.length(node, "height", viewport.height).unwrap_or(viewport.height);
                self.composite(&style, at, None, canvas, |this, canvas| {
                    this.draw_viewport(node, &style, at, (x, y, width, height), canvas);
                });
            }
            Kind::Use => self.composite(&style, at, bounds, canvas, |this, canvas| {
                this.draw_use(node, &style, at, canvas);
            }),
            _ => {}
        }
    }

    /// image 要素の画像と置き場所。描けない（画像が読めない、大きさがない）なら None
    fn image_frame(&mut self, node: u32, style: &Style<'d>, at: At) -> Option<ImageFrame<'d>> {
        let doc = self.doc;
        let href = doc.href(node)?.trim();
        if !style.visible || !style.display {
            return None;
        }
        let Some((iw, ih)) = self.picture(href, None).map(|p| p.size) else {
            self.skipped.image += 1;
            return None;
        };
        let viewport = at.viewport;
        let x = self.length(node, "x", viewport.width).unwrap_or(0.0);
        let y = self.length(node, "y", viewport.height).unwrap_or(0.0);
        // 大きさの指定がなければ、画像そのものの大きさ（片方だけなら比を保つ）
        let (width, height) = match (self.length(node, "width", viewport.width), self.length(node, "height", viewport.height)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ih / iw),
            (None, Some(h)) => (h * iw / ih, h),
            (None, None) => (iw, ih),
        };
        if !(width > 0.0 && height > 0.0) {
            return None;
        }
        let rect = Rect::from_xywh(x, y, width, height)?;
        let aspect = doc.attr(node, "preserveAspectRatio").map_or(Aspect::default(), value::aspect);
        let fit = value::fit([0.0, 0.0, iw, ih], aspect, width, height)?;
        Some(ImageFrame { href, size: (iw, ih), rect, fit })
    }

    fn draw_image(&mut self, frame: &ImageFrame<'d>, at: At, canvas: &mut PixmapMut) {
        let rect = frame.rect;
        let ts = at.ts.pre_translate(rect.x(), rect.y()).pre_concat(frame.fit);
        if !ts.is_finite() || !in_range(rect, 0.0, at.ts) {
            return;
        }
        let (iw, ih) = frame.size;
        let side = |a: f32, b: f32, len: f32| (libm::hypotf(a, b) * len + 1.0).min(65535.0) as u32;
        let shown = (side(ts.sx, ts.ky, iw), side(ts.kx, ts.sy, ih));
        let Some(picture) = self.picture(frame.href, Some(shown)) else { return };
        let Some(pixels) = &picture.pixels else { return };
        let ts = ts.pre_scale(iw / pixels.width() as f32, ih / pixels.height() as f32);
        let mut mask = Mask::new(self.width, self.height);
        if let Some(mask) = &mut mask {
            mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, at.ts);
        }
        let paint = tiny_skia::PixmapPaint { opacity: 1.0, blend_mode: tiny_skia::BlendMode::SourceOver, quality: FilterQuality::Bilinear };
        canvas.draw_pixmap(0, 0, pixels.as_ref(), &paint, ts, mask.as_ref());
    }

    /// href の画像（data: URL のみ）を覚えておく。shown（描く大きさ）があれば、それより小さくない画素まで読む
    fn picture(&mut self, href: &'d str, shown: Option<(u32, u32)>) -> Option<alloc::rc::Rc<Picture>> {
        if let Some(found) = self.pictures.get(href) {
            if found.as_ref().is_none_or(|p| p.enough(shown)) {
                return found.clone();
            }
        } else if self.pictures.len() >= MAX_PICTURES {
            return None;
        }
        let kept = self.letters.as_mut().and_then(|letters| letters.pictures()).and_then(|kept| kept.find(href, shown));
        let made = kept.or_else(|| {
            let made = alloc::rc::Rc::new(decode_picture(href, shown)?);
            if let Some(kept) = self.letters.as_mut().and_then(|letters| letters.pictures()) {
                kept.keep(href, &made);
            }
            Some(made)
        });
        self.pictures.insert(href, made.clone());
        made
    }

    /// 入れ子の svg と symbol の中身を、枠（x, y, 幅, 高さ）に合わせて描く。枠の外は描かない
    fn draw_viewport(
        &mut self,
        node: u32,
        style: &Style<'d>,
        at: At,
        frame: (f32, f32, f32, f32),
        canvas: &mut PixmapMut,
    ) {
        let doc = self.doc;
        let (x, y, width, height) = frame;
        let Some(rect) = Rect::from_xywh(x, y, width, height) else { return };
        if !(width > 0.0 && height > 0.0) {
            return;
        }
        let ts = at.ts.pre_translate(x, y);
        let (ts, viewport) = match doc.attr(node, "viewBox").and_then(value::view_box) {
            Some(view_box) => {
                let aspect = doc.attr(node, "preserveAspectRatio").map_or(Aspect::default(), value::aspect);
                let Some(fit) = value::fit(view_box, aspect, width, height) else { return };
                (ts.pre_concat(fit), Viewport { x: view_box[0], y: view_box[1], width: view_box[2], height: view_box[3] })
            }
            None => (ts, Viewport { x: 0.0, y: 0.0, width, height }),
        };
        if !ts.is_finite() {
            return;
        }
        let inside = At { ts, viewport, depth: at.depth + 1 };
        // 枠が出力の全体を覆っていれば、切り抜く必要はない
        let mut mask = None;
        if !style.overflow_visible && !self.covers(at.ts, rect) {
            mask = Mask::new(self.width, self.height);
            if !in_range(rect, 0.0, at.ts) {
                self.skipped.limit += 1;
                return;
            }
            if let Some(mask) = &mut mask {
                mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, at.ts);
            }
        }
        self.layered(mask, 1.0, None, (Blend::Normal, false), canvas, |this, canvas| {
            for child in doc.children(node) {
                this.draw_node(child, style, inside, canvas);
            }
        });
    }

    /// ts で置いた rect が出力の全体を覆うか
    fn covers(&self, ts: Transform, rect: Rect) -> bool {
        let Some(inverse) = ts.invert() else { return false };
        let (width, height) = (self.width as f32, self.height as f32);
        let mut corners = [
            Point::from_xy(0.0, 0.0),
            Point::from_xy(width, 0.0),
            Point::from_xy(0.0, height),
            Point::from_xy(width, height),
        ];
        inverse.map_points(&mut corners);
        let slack = (rect.width() + rect.height()) * 1e-4;
        corners.iter().all(|point| {
            point.x >= rect.left() - slack
                && point.x <= rect.right() + slack
                && point.y >= rect.top() - slack
                && point.y <= rect.bottom() + slack
        })
    }

    fn draw_use(&mut self, node: u32, style: &Style<'d>, at: At, canvas: &mut PixmapMut) {
        let doc = self.doc;
        let viewport = at.viewport;
        let Some(target) = self.target(node) else {
            self.skipped.reference += 1; // 文書の外か、ない id
            return;
        };
        if self.uses.contains(&target) {
            self.skipped.limit += 1; // 循環
            return;
        }
        let x = self.length(node, "x", viewport.width).unwrap_or(0.0);
        let y = self.length(node, "y", viewport.height).unwrap_or(0.0);
        let ts = at.ts.pre_translate(x, y);
        if !ts.is_finite() {
            return;
        }
        let inside = At { ts, viewport, depth: at.depth + 1 };
        self.uses.push(target);
        let target_kind = doc.nodes[target as usize].name;
        if target_kind == "symbol" || target_kind == "svg" {
            let target_style = self.compute(target, style);
            // 幅と高さは use のものが優先
            let size = |this: &Self, name: &str, base: f32| {
                this.length(node, name, base).or_else(|| this.length(target, name, base)).unwrap_or(base)
            };
            let (width, height) = (size(self, "width", viewport.width), size(self, "height", viewport.height));
            let (x, y) = if target_kind == "svg" {
                (
                    self.length(target, "x", viewport.width).unwrap_or(0.0),
                    self.length(target, "y", viewport.height).unwrap_or(0.0),
                )
            } else {
                (0.0, 0.0)
            };
            if target_style.display || target_kind == "symbol" {
                if at.depth < MAX_DEPTH {
                    self.draw_viewport(target, &target_style, inside, (x, y, width, height), canvas);
                } else {
                    self.skipped.limit += 1;
                }
            }
        } else {
            self.draw_node(target, style, inside, canvas);
        }
        self.uses.pop();
    }

    /// 不透明度、切り抜き、マスクがあれば、別の面に描いてから重ねる
    pub(crate) fn composite(
        &mut self,
        style: &Style<'d>,
        at: At,
        bounds: Option<Rect>,
        canvas: &mut PixmapMut,
        draw: impl FnOnce(&mut Self, &mut PixmapMut),
    ) {
        if style.opacity <= 0.0 {
            return;
        }
        let mut mask =
            if style.clip_path.is_empty() { None } else { self.clip_mask(style.clip_path, at.ts, bounds, 0) };
        if !style.mask.is_empty()
            && let Some(other) = self.mask_layer(style.mask, at, bounds)
        {
            mask = Some(match mask {
                Some(mask) => multiply(mask, &other),
                None => other,
            });
        }
        let filter = (!style.filter.is_empty()).then_some((style.filter, at, bounds));
        self.layered(mask, style.opacity, filter, (style.blend, style.isolate), canvas, draw);
    }

    fn layered(
        &mut self,
        mask: Option<Mask>,
        opacity: f32,
        filter: Option<(&str, At, Option<Rect>)>,
        (mode, isolate): (Blend, bool),
        canvas: &mut PixmapMut,
        draw: impl FnOnce(&mut Self, &mut PixmapMut),
    ) {
        if opacity >= 1.0 && mask.is_none() && filter.is_none() && mode == Blend::Normal && !isolate {
            return draw(self, canvas);
        }
        if self.layers >= MAX_LAYERS {
            self.skipped.limit += 1;
            return draw(self, canvas);
        }
        let Some(mut layer) = Pixmap::new(self.width, self.height) else { return };
        self.layers += 1;
        draw(self, &mut layer.as_mut());
        self.layers -= 1;
        if let Some((id, at, bounds)) = filter {
            self.apply_filter(id, &mut layer, at, bounds);
        }
        let opacity = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        blend(canvas.data_mut(), layer.data(), mask.as_ref().map(|mask| mask.data()), opacity, mode);
    }

    /// mask の先を描いて、明るさ（mask-type: alpha なら不透明度）をマスクにする
    fn mask_layer(&mut self, id: &str, at: At, bounds: Option<Rect>) -> Option<Mask> {
        let doc = self.doc;
        let node = self.ids.get(id).copied().filter(|&node| doc.nodes[node as usize].name == "mask");
        let Some(node) = node else {
            self.skipped.reference += 1;
            return None;
        };
        if self.layers >= MAX_LAYERS || at.depth >= MAX_DEPTH {
            self.skipped.limit += 1;
            return None;
        }
        let mut ts = at.ts;
        if doc.attr(node, "maskContentUnits") == Some("objectBoundingBox") {
            let Some(bounds) = bounds else {
                self.skipped.mask += 1; // グループの外接矩形は求めていない
                return None;
            };
            ts = ts.pre_concat(Transform::from_row(bounds.width(), 0.0, 0.0, bounds.height(), bounds.x(), bounds.y()));
        }
        let style = self.inherited_style(node);
        let mut layer = Pixmap::new(self.width, self.height)?;
        let inside = At { ts, viewport: at.viewport, depth: at.depth + 1 };
        self.layers += 1;
        for child in doc.children(node) {
            self.draw_node(child, &style, inside, &mut layer.as_mut());
        }
        self.layers -= 1;
        let alpha = style.mask_alpha || doc.attr(node, "mask-type") == Some("alpha");
        let mut mask = Mask::new(self.width, self.height)?;
        for (out, pixel) in mask.data_mut().iter_mut().zip(layer.data().chunks_exact(4)) {
            // 乗算済みの色の明るさは、明るさ × 不透明度になっている
            let luminance = (54 * pixel[0] as u32 + 183 * pixel[1] as u32 + 19 * pixel[2] as u32) >> 8;
            *out = if alpha { pixel[3] } else { luminance as u8 };
        }
        Some(mask)
    }

    /// clip-path の先を、出力と同じ大きさのマスクにする。参照先が clipPath でなければ None（切り抜かない）
    fn clip_mask(&mut self, id: &str, ts: Transform, bounds: Option<Rect>, depth: u32) -> Option<Mask> {
        let doc = self.doc;
        let Some(&node) = self.ids.get(id) else {
            self.skipped.reference += 1;
            return None;
        };
        if doc.nodes[node as usize].name != "clipPath" {
            self.skipped.reference += 1;
            return None;
        }
        if depth > MAX_CLIP_DEPTH {
            self.skipped.limit += 1;
            return None;
        }
        let style = self.inherited_style(node);
        let view = Viewport { x: 0.0, y: 0.0, width: self.width as f32, height: self.height as f32 };
        let mut inner = self.local(node, &style, ts, view)?;
        if doc.attr(node, "clipPathUnits") == Some("objectBoundingBox") {
            let Some(bounds) = bounds else {
                self.skipped.limit += 1; // グループの外接矩形は求めていない
                return None;
            };
            inner = inner.pre_concat(Transform::from_row(
                bounds.width(),
                0.0,
                0.0,
                bounds.height(),
                bounds.x(),
                bounds.y(),
            ));
        }
        let mut mask = Mask::new(self.width, self.height)?;
        for child in doc.children(node) {
            self.clip_child(child, &style, inner, &mut mask, true);
        }
        if !style.clip_path.is_empty()
            && let Some(outer) = self.clip_mask(style.clip_path, ts, bounds, depth + 1)
        {
            mask = multiply(mask, &outer);
        }
        Some(mask)
    }

    fn clip_child(&mut self, node: u32, parent: &Style<'d>, ts: Transform, mask: &mut Mask, follow_use: bool) {
        let doc = self.doc;
        let name = doc.nodes[node as usize].name;
        let kind = kind(name);
        if !matches!(kind, Kind::Shape | Kind::Use | Kind::Text) || self.visits >= MAX_VISITS {
            return;
        }
        self.visits += 1;
        let style = self.compute(node, parent);
        if !style.display {
            return;
        }
        // 切り抜きの形は、同じ大きさの見当で % を解く（ほぼ使われない）
        let viewport = Viewport { x: 0.0, y: 0.0, width: self.width as f32, height: self.height as f32 };
        let Some(ts) = self.local(node, &style, ts, viewport) else { return };
        if kind == Kind::Use {
            let target =
                doc.href(node).and_then(|href| href.trim().strip_prefix('#')).and_then(|id| self.ids.get(id).copied());
            if let (Some(target), true) = (target, follow_use) {
                let x = self.length(node, "x", viewport.width).unwrap_or(0.0);
                let y = self.length(node, "y", viewport.height).unwrap_or(0.0);
                self.clip_child(target, &style, ts.pre_translate(x, y), mask, false);
            }
            return;
        }
        if !style.visible {
            return;
        }
        if kind == Kind::Text {
            // 字の形に塗って、その濃さを足す
            let Some(mut layer) = Pixmap::new(self.width, self.height) else { return };
            let solid = Style { fill: Paint::Color(Rgba::BLACK), stroke: Paint::None, fill_opacity: 1.0, opacity: 1.0, mask: "", filter: "", ..style };
            self.draw_text(node, &solid, At { ts, viewport, depth: MAX_DEPTH }, &mut layer.as_mut());
            for (out, pixel) in mask.data_mut().iter_mut().zip(layer.data().chunks_exact(4)) {
                *out = (*out).max(pixel[3]);
            }
            return;
        }
        if let Some(path) = self.shape(node, name, viewport) {
            if in_range(path.bounds(), 0.0, ts) {
                mask.fill_path(&path, style.clip_rule, true, ts);
            } else {
                self.skipped.limit += 1;
            }
        }
    }

    pub(crate) fn shape(&self, node: u32, name: &str, viewport: Viewport) -> Option<Path> {
        let doc = self.doc;
        let x = |name: &str| self.length(node, name, viewport.width).unwrap_or(0.0);
        let y = |name: &str| self.length(node, name, viewport.height).unwrap_or(0.0);
        // rx と ry は、片方だけなら同じ値にする
        let radii = |base_x: f32, base_y: f32| {
            let rx = self.length(node, "rx", base_x).filter(|&r| r >= 0.0);
            let ry = self.length(node, "ry", base_y).filter(|&r| r >= 0.0);
            (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))
        };
        match name {
            "path" => path::data(doc.attr(node, "d")?),
            "rect" => {
                let (width, height) = (x("width"), y("height"));
                let (rx, ry) = radii(viewport.width, viewport.height);
                path::rect(x("x"), y("y"), width, height, rx.min(width / 2.0), ry.min(height / 2.0))
            }
            "circle" => {
                let r = self.length(node, "r", viewport.diagonal()).unwrap_or(0.0);
                path::ellipse(x("cx"), y("cy"), r, r)
            }
            "ellipse" => {
                let (rx, ry) = radii(viewport.width, viewport.height);
                path::ellipse(x("cx"), y("cy"), rx, ry)
            }
            "line" => path::line(x("x1"), y("y1"), x("x2"), y("y2")),
            "polyline" => path::points(doc.attr(node, "points")?, false),
            "polygon" => path::points(doc.attr(node, "points")?, true),
            _ => None,
        }
    }

    fn draw_shape(&mut self, node: u32, name: &str, style: &Style<'d>, at: At, canvas: &mut PixmapMut) {
        if !style.visible || style.opacity <= 0.0 {
            return;
        }
        let Some(path) = self.shape(node, name, at.viewport) else { return };
        let bounds = path.bounds();
        let fill = if name == "line" { Paint::None } else { style.fill };
        let stroke = if style.stroke == Paint::None { None } else { self.stroke(node, style, &path, at.viewport) };
        self.skipped.marker += (style.marker && matches!(name, "path" | "line" | "polyline" | "polygon")) as u32;
        let both = fill != Paint::None && stroke.is_some();
        if !style.mask.is_empty() || !style.filter.is_empty() || style.blend != Blend::Normal || (both && style.opacity < 1.0) {
            // 塗りと線が重なる所があるので、まとめて描いてから薄くする
            let solid = Style { opacity: 1.0, ..*style };
            return self.composite(style, at, Some(bounds), canvas, |this, canvas| {
                this.paint_shape(&path, &solid, fill, stroke.as_ref(), at, canvas, None);
            });
        }
        let mask =
            if style.clip_path.is_empty() { None } else { self.clip_mask(style.clip_path, at.ts, Some(bounds), 0) };
        self.paint_shape(&path, style, fill, stroke.as_ref(), at, canvas, mask.as_ref());
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_shape(
        &mut self,
        path: &Path,
        style: &Style<'d>,
        fill: Paint<'d>,
        stroke: Option<&Stroke>,
        at: At,
        canvas: &mut PixmapMut,
        mask: Option<&Mask>,
    ) {
        // グラデーションなどの基準になる箱は、曲線の制御点を含めない
        let url = |paint: &Paint| matches!(paint, Paint::Url(..));
        let bounds = if url(&fill) || url(&style.stroke) { path::tight(path) } else { path.bounds() };
        // 線は幅の半分（とがった角はその miter-limit 倍）だけ外へ出る
        let outset = stroke.map_or(0.0, |stroke| stroke.width * stroke.miter_limit.max(1.0));
        if !in_range(bounds, outset, at.ts) {
            self.skipped.limit += 1;
            return;
        }
        match self.source(fill, style.fill_opacity * style.opacity, style.color, bounds, at) {
            Some(Source::Shader(shader)) => {
                let paint = SkPaint { shader, ..SkPaint::default() };
                canvas.fill_path(path, &paint, style.fill_rule, at.ts, mask);
            }
            Some(Source::Tile(tile, ts, opacity)) => {
                let paint = SkPaint {
                    shader: Pattern::new(tile.as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, opacity, ts),
                    ..SkPaint::default()
                };
                canvas.fill_path(path, &paint, style.fill_rule, at.ts, mask);
            }
            Some(Source::Ramp(gradient, opacity)) => {
                self.shade(canvas, path, style.fill_rule, at.ts, mask, &gradient, opacity);
            }
            None => {}
        }
        let Some(stroke) = stroke else { return };
        match self.source(style.stroke, style.stroke_opacity * style.opacity, style.color, bounds, at) {
            Some(Source::Shader(shader)) => {
                let paint = SkPaint { shader, ..SkPaint::default() };
                canvas.stroke_path(path, &paint, stroke, at.ts, mask);
            }
            Some(Source::Tile(tile, ts, opacity)) => {
                let paint = SkPaint {
                    shader: Pattern::new(tile.as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, opacity, ts),
                    ..SkPaint::default()
                };
                canvas.stroke_path(path, &paint, stroke, at.ts, mask);
            }
            Some(Source::Ramp(gradient, opacity)) => {
                // 線の輪郭をパスにして、塗りと同じように塗る
                let scale = PathStroker::compute_resolution_scale(&at.ts);
                let dashed = stroke.dash.as_ref().and_then(|dash| path.dash(dash, scale));
                if let Some(outline) = dashed.as_ref().unwrap_or(path).stroke(stroke, scale) {
                    self.shade(canvas, &outline, FillRule::Winding, at.ts, mask, &gradient, opacity);
                }
            }
            None => {}
        }
    }

    pub(crate) fn stroke(&mut self, node: u32, style: &Style, path: &Path, viewport: Viewport) -> Option<Stroke> {
        let base = viewport.diagonal();
        let width = style.stroke_width.resolve(base);
        if !(width > 0.0 && width.is_finite()) {
            return None;
        }
        let mut dash = None;
        if !style.dash_array.is_empty() {
            let mut scanner = Scanner::new(style.dash_array);
            let mut array = Vec::new();
            let mut valid = true;
            loop {
                scanner.skip_separator();
                if scanner.at_end() {
                    break;
                }
                match value::scan_length(&mut scanner).map(|length| length.resolve(base)) {
                    Some(value) if value >= 0.0 && value.is_finite() && array.len() < 64 => array.push(value),
                    _ => {
                        valid = false;
                        break;
                    }
                }
            }
            if valid && array.len() % 2 == 1 {
                array.extend_from_within(..); // 奇数個なら 2 回繰り返す
            }
            // pathLength があれば、パスの全長をその値として測る
            let mut unit = 1.0;
            if let Some(told) = self.doc.attr(node, "pathLength").and_then(|t| t.trim().parse::<f32>().ok()).filter(|v| *v > 0.0) {
                unit = path::length(path) / told;
                array.iter_mut().for_each(|v| *v *= unit);
            }
            let total: f32 = array.iter().sum();
            if valid && total > 0.0 {
                // 細かすぎる破線は実線にする
                let points = path.points();
                let length: f32 = points.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
                if length / total * (array.len() / 2) as f32 <= MAX_DASHES {
                    dash = StrokeDash::new(array, style.dash_offset.resolve(base) * unit);
                } else {
                    self.skipped.limit += 1;
                }
            }
        }
        Some(Stroke {
            width,
            miter_limit: style.miter_limit,
            line_cap: style.line_cap,
            line_join: style.line_join,
            dash,
        })
    }

    /// 塗りの元を作る。塗らないなら None
    pub(crate) fn source(
        &mut self,
        paint: Paint<'d>,
        opacity: f32,
        current: Rgba,
        bounds: Rect,
        at: At,
    ) -> Option<Source> {
        let viewport = at.viewport;
        let opacity = opacity.clamp(0.0, 1.0);
        let solid = |color: Rgba| {
            let mut color = Color::from_rgba8(color.0, color.1, color.2, color.3);
            color.apply_opacity(opacity);
            (color.alpha() > 0.0).then_some(Source::Shader(Shader::SolidColor(color)))
        };
        match paint {
            Paint::None => None,
            Paint::Current => solid(current),
            Paint::Color(color) => solid(color),
            Paint::Url(id, fallback) => {
                let server = self.ids.get(id).copied();
                let name = server.map_or("", |node| self.doc.nodes[node as usize].name);
                if let (Some(node), "linearGradient" | "radialGradient") = (server, name) {
                    // 外接矩形がつぶれていて作れないときは、代わりの色で塗る
                    if let Ok(source) = self.gradient(node, bounds, viewport) {
                        return match source? {
                            Source::Shader(mut shader) => {
                                shader.apply_opacity(opacity);
                                Some(Source::Shader(shader))
                            }
                            Source::Ramp(gradient, _) => Some(Source::Ramp(gradient, (opacity * 255.0 + 0.5) as u32)),
                            Source::Tile(..) => None,
                        };
                    }
                } else if let (Some(node), "pattern") = (server, name) {
                    // 外接矩形がつぶれているか、描けない大きさのときは、代わりの色で塗る
                    if let Ok(tile) = self.pattern(node, bounds, at, opacity) {
                        return tile;
                    }
                } else {
                    self.skipped.reference += 1;
                }
                match fallback {
                    Fallback::None => None,
                    Fallback::Current => solid(current),
                    Fallback::Color(color) => solid(color),
                }
            }
        }
    }

    /// pattern を 1 枚描いて、並べる元にする。Err は、作れないとき（代わりの色で塗る）
    #[allow(clippy::result_unit_err)]
    fn pattern(&mut self, node: u32, bounds: Rect, at: At, opacity: f32) -> Result<Option<Source>, ()> {
        let doc = self.doc;
        // href をたどって、足りない属性と子を借りる
        let mut chain = [node; MAX_HREF];
        let mut count = 1;
        while count < MAX_HREF {
            let next = doc
                .href(chain[count - 1])
                .and_then(|href| href.trim().strip_prefix('#'))
                .and_then(|id| self.ids.get(id));
            match next {
                Some(&next) if !chain[..count].contains(&next) && doc.nodes[next as usize].name == "pattern" => {
                    chain[count] = next;
                    count += 1;
                }
                _ => break,
            }
        }
        let chain = &chain[..count];
        let attr = |name: &str| chain.iter().find_map(|&node| doc.attr(node, name));
        if self.patterns.contains(&node) || at.depth >= MAX_DEPTH || self.layers >= MAX_LAYERS {
            self.skipped.limit += 1;
            return Ok(None);
        }
        let content = chain.iter().copied().find(|&node| doc.children(node).next().is_some());

        let bbox_units = attr("patternUnits") != Some("userSpaceOnUse");
        let content_bbox = attr("patternContentUnits") == Some("objectBoundingBox");
        let view_box = attr("viewBox").and_then(value::view_box);
        if (bbox_units || (content_bbox && view_box.is_none())) && !(bounds.width() > 0.0 && bounds.height() > 0.0) {
            return Err(());
        }
        let coordinate = |name: &str, base: f32| attr(name).and_then(value::length).map_or(0.0, |l| l.resolve(base));
        let (mut x, mut y, mut width, mut height);
        if bbox_units {
            x = coordinate("x", 1.0);
            y = coordinate("y", 1.0);
            width = coordinate("width", 1.0);
            height = coordinate("height", 1.0);
            x = bounds.x() + x * bounds.width();
            y = bounds.y() + y * bounds.height();
            width *= bounds.width();
            height *= bounds.height();
        } else {
            x = coordinate("x", at.viewport.width);
            y = coordinate("y", at.viewport.height);
            width = coordinate("width", at.viewport.width);
            height = coordinate("height", at.viewport.height);
        }
        if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite() && x.is_finite() && y.is_finite()) {
            return Err(());
        }
        let user = attr("patternTransform").map_or(Transform::identity(), |text| value::transform(text).unwrap_or_default());
        if !user.is_finite() || user.invert().is_none() {
            return Ok(None);
        }
        // 1 枚を描く細かさ。画面に写る大きさに合わせる
        let total = at.ts.pre_concat(user);
        let scale_x = libm::hypotf(total.sx, total.ky);
        let scale_y = libm::hypotf(total.kx, total.sy);
        if !(scale_x > 0.0 && scale_y > 0.0 && scale_x.is_finite() && scale_y.is_finite()) {
            return Ok(None);
        }
        let tile_width = libm::ceilf(width * scale_x).max(1.0);
        let tile_height = libm::ceilf(height * scale_y).max(1.0);
        if tile_width > MAX_TILE as f32 || tile_height > MAX_TILE as f32 || tile_width * tile_height > MAX_TILE_AREA as f32 {
            self.skipped.limit += 1;
            return Err(());
        }
        let (scale_x, scale_y) = (tile_width / width, tile_height / height);
        let Some(mut tile) = Pixmap::new(tile_width as u32, tile_height as u32) else { return Err(()) };
        // 中身の座標系
        let inner = match view_box {
            Some(view_box) => {
                let aspect = attr("preserveAspectRatio").map_or(Aspect::default(), value::aspect);
                let Some(fit) = value::fit(view_box, aspect, width, height) else { return Ok(None) };
                fit
            }
            None if content_bbox => Transform::from_scale(bounds.width(), bounds.height()),
            None => Transform::identity(),
        };
        let ts = Transform::from_scale(scale_x, scale_y).pre_concat(inner);
        if let Some(content) = content
            && ts.is_finite()
        {
            let style = self.inherited_style(content);
            let viewport = match view_box {
                Some(view_box) => Viewport { x: view_box[0], y: view_box[1], width: view_box[2], height: view_box[3] },
                None => at.viewport,
            };
            let inside = At { ts, viewport, depth: at.depth + 1 };
            // 出力の大きさを 1 枚の大きさに替えて描く
            let (saved_width, saved_height) = (self.width, self.height);
            let saved_coverage = self.coverage.take();
            self.width = tile.width();
            self.height = tile.height();
            self.patterns.push(node);
            self.layers += 1;
            for child in doc.children(content) {
                self.draw_node(child, &style, inside, &mut tile.as_mut());
            }
            self.layers -= 1;
            self.patterns.pop();
            self.width = saved_width;
            self.height = saved_height;
            self.coverage = saved_coverage;
        }
        let place = user.pre_translate(x, y).pre_scale(1.0 / scale_x, 1.0 / scale_y);
        Ok(Some(Source::Tile(tile, place, opacity)))
    }

    /// 自前のグラデーションで path を塗る
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shade(
        &mut self,
        canvas: &mut PixmapMut,
        path: &Path,
        rule: FillRule,
        ts: Transform,
        clip: Option<&Mask>,
        gradient: &Gradient,
        opacity: u32,
    ) {
        // 塗る範囲。縁のぼかしの分だけ広げる
        let (width, height) = (self.width as usize, self.height as usize);
        let Some(device) = path.clone().transform(ts) else { return };
        let bounds = device.bounds();
        let edge = |value: f32, max: usize| (value.clamp(0.0, max as f32) as usize).min(max);
        let (x0, y0) = (edge(bounds.left() - 2.0, width), edge(bounds.top() - 2.0, height));
        let (x1, y1) = (edge(bounds.right() + 3.0, width), edge(bounds.bottom() + 3.0, height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // 図形の濃さを入れる面は使い回す。使った行は消しておく
        let Some(mut coverage) = self.coverage.take().or_else(|| Mask::new(self.width, self.height)) else { return };
        coverage.fill_path(&device, rule, true, Transform::identity());
        gradient.shade(canvas.data_mut(), width, (x0, y0, x1, y1), &coverage, clip, ts, opacity);
        coverage.data_mut()[y0 * width..y1 * width].fill(0);
        self.coverage = Some(coverage);
    }

    /// Err は、外接矩形がつぶれていて作れないとき
    #[allow(clippy::result_unit_err)]
    fn gradient(&mut self, node: u32, bounds: Rect, viewport: Viewport) -> Result<Option<Source>, ()> {
        let doc = self.doc;
        // href をたどって、足りない属性と stop を借りる
        let mut chain = [node; MAX_HREF];
        let mut count = 1;
        while count < MAX_HREF {
            let next = doc
                .href(chain[count - 1])
                .and_then(|href| href.trim().strip_prefix('#'))
                .and_then(|id| self.ids.get(id));
            match next {
                Some(&next)
                    if !chain[..count].contains(&next)
                        && matches!(doc.nodes[next as usize].name, "linearGradient" | "radialGradient") =>
                {
                    chain[count] = next;
                    count += 1;
                }
                _ => break,
            }
        }
        let chain = &chain[..count];
        let attr = |name: &str| chain.iter().find_map(|&node| doc.attr(node, name));

        let mut stops: Vec<(u32, [u8; 4])> = Vec::new();
        for &source in chain {
            if !doc.children(source).any(|child| doc.nodes[child as usize].name == "stop") {
                continue;
            }
            let parent = self.inherited_style(source);
            let mut last = 0.0f32;
            for child in doc.children(source) {
                if doc.nodes[child as usize].name != "stop" || stops.len() >= MAX_STOPS {
                    continue;
                }
                let style = self.compute(child, &parent);
                let offset = doc.attr(child, "offset").and_then(value::ratio).unwrap_or(0.0).max(last);
                last = offset;
                let color = match style.stop_color {
                    Paint::Color(color) => color,
                    Paint::Current => style.color,
                    _ => Rgba::BLACK,
                };
                let alpha = (color.3 as f32 * style.stop_opacity + 0.5) as u8;
                stops.push(((offset * 65536.0 + 0.5) as u32, [color.0, color.1, color.2, alpha]));
            }
            break;
        }
        // stop が 1 つのときと、線や円がつぶれているときは、最後の色で塗る
        let Some(&(_, [r, g, b, a])) = stops.last() else { return Ok(None) };
        let last_only = Ok(Some(Source::Shader(Shader::SolidColor(Color::from_rgba8(r, g, b, a)))));
        if stops.len() == 1 {
            return last_only;
        }

        let user_space = attr("gradientUnits") == Some("userSpaceOnUse");
        let mut ts = attr("gradientTransform").and_then(value::transform).unwrap_or_default();
        // 外接矩形が基準のときは、0〜1 の座標で作って矩形に合わせる
        let (base_x, base_y, base_r) = if user_space {
            (viewport.width, viewport.height, viewport.diagonal())
        } else {
            if !(bounds.width() > 0.0 && bounds.height() > 0.0) {
                return Err(());
            }
            ts = Transform::from_row(bounds.width(), 0.0, 0.0, bounds.height(), bounds.x(), bounds.y()).pre_concat(ts);
            (1.0, 1.0, 1.0)
        };
        if !ts.is_finite() || ts.invert().is_none() {
            return Ok(None);
        }
        let coordinate = |name: &str, base: f32, default: Length| {
            attr(name).and_then(value::length).unwrap_or(default).resolve(base)
        };
        let mode = match attr("spreadMethod") {
            Some("reflect") => SpreadMode::Reflect,
            Some("repeat") => SpreadMode::Repeat,
            _ => SpreadMode::Pad,
        };
        let finite = |point: Point| point.x.is_finite() && point.y.is_finite();
        let shape = if doc.nodes[node as usize].name == "linearGradient" {
            let start = Point::from_xy(coordinate("x1", base_x, Length::ZERO), coordinate("y1", base_y, Length::ZERO));
            let end = Point::from_xy(
                coordinate("x2", base_x, Length::percent(100.0)),
                coordinate("y2", base_y, Length::ZERO),
            );
            if !finite(start) || !finite(end) {
                return Ok(None);
            }
            if start == end {
                return last_only;
            }
            Shape::Linear { start, end }
        } else {
            let half = Length::percent(50.0);
            let center = Point::from_xy(coordinate("cx", base_x, half), coordinate("cy", base_y, half));
            let radius = coordinate("r", base_r, half);
            if !finite(center) || !radius.is_finite() {
                return Ok(None);
            }
            if radius <= 0.0 {
                return last_only;
            }
            let focal = Point::from_xy(
                attr("fx").and_then(value::length).map_or(center.x, |length| length.resolve(base_x)),
                attr("fy").and_then(value::length).map_or(center.y, |length| length.resolve(base_y)),
            );
            let focal_radius = coordinate("fr", base_r, Length::ZERO).max(0.0);
            if focal != center || focal_radius > 0.0 {
                // 焦点が中心からずれた放射は tiny-skia に任せる（画素ごとに浮動小数点を使うので遅い）
                let stops = stops
                    .iter()
                    .map(|&(offset, [r, g, b, a])| {
                        GradientStop::new(offset as f32 / 65536.0, Color::from_rgba8(r, g, b, a))
                    })
                    .collect();
                let shader = RadialGradient::new(focal, focal_radius, center, radius, stops, mode, ts);
                return Ok(shader.map(Source::Shader));
            }
            Shape::Radial { center, radius }
        };
        Ok(Some(Source::Ramp(Gradient { stops, shape, ts, mode }, 255)))
    }
}

/// 塗りの元
pub(crate) enum Source {
    Shader(Shader<'static>), // 単色と、tiny-skia に任せるグラデーション
    Tile(Pixmap, Transform, f32), // パターンの 1 枚と、それを並べる変換、不透明度
    Ramp(Gradient, u32),     // 自前で塗るグラデーションと、その不透明度（0〜255）
}

pub(crate) fn kind_of(doc: &Doc, node: u32) -> Kind {
    kind(doc.nodes[node as usize].name)
}

/// bounds を outset だけ広げて ts で画素にしたとき、tiny-skia に渡せる範囲に収まるか
pub(crate) fn in_range(bounds: Rect, outset: f32, ts: Transform) -> bool {
    let (left, top) = (bounds.left() - outset, bounds.top() - outset);
    let (right, bottom) = (bounds.right() + outset, bounds.bottom() + outset);
    let mut corners = [
        Point::from_xy(left, top),
        Point::from_xy(right, top),
        Point::from_xy(left, bottom),
        Point::from_xy(right, bottom),
    ];
    ts.map_points(&mut corners);
    // NaN と無限大も外
    corners.iter().all(|point| point.x.abs() <= MAX_COORDINATE && point.y.abs() <= MAX_COORDINATE)
}

/// 2 つのマスクの重なり
fn multiply(mut mask: Mask, other: &Mask) -> Mask {
    for (a, b) in mask.data_mut().iter_mut().zip(other.data()) {
        *a = div255(*a as u32 * *b as u32) as u8;
    }
    mask
}

/// layer を canvas に重ねる。どちらも乗算済みの RGBA。mask と opacity（0〜255）で薄くする
fn blend(canvas: &mut [u8], layer: &[u8], mask: Option<&[u8]>, opacity: u32, mode: Blend) {
    for (index, (dst, src)) in canvas.as_chunks_mut::<4>().0.iter_mut().zip(layer.chunks_exact(4)).enumerate() {
        if src[3] == 0 {
            continue;
        }
        let coverage = match mask {
            Some(mask) => div255(opacity * mask.get(index).copied().unwrap_or(0) as u32),
            None => opacity,
        };
        if coverage == 0 {
            continue;
        }
        if mode != Blend::Normal {
            let f = |p: &[u8]| core::array::from_fn::<f32, 4, _>(|i| p[i] as f32 / 255.0);
            let mut s = f(src);
            s = s.map(|v| v * coverage as f32 / 255.0);
            let o = crate::blend::over(mode, f(dst), s);
            for i in 0..4 {
                dst[i] = (o[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
            continue;
        }
        let keep = 255 - div255(src[3] as u32 * coverage);
        for channel in 0..4 {
            let value = div255(src[channel] as u32 * coverage) + div255(dst[channel] as u32 * keep);
            dst[channel] = value.min(255) as u8;
        }
    }
}

/// image 要素の画像
struct Picture {
    size: (f32, f32), // 元の大きさ
    shown: (u32, u32), // 足りる大きさ
    pixels: Option<Pixmap>,
}

impl Picture {
    fn enough(&self, shown: Option<(u32, u32)>) -> bool {
        shown.is_none_or(|s| self.pixels.is_some() && s.0 <= self.shown.0 && s.1 <= self.shown.1)
    }
}

/// image 要素の写真の、画素にしたもの。新しく使った順
#[derive(Default)]
pub struct Pictures(Vec<(alloc::string::String, alloc::rc::Rc<Picture>)>);

impl Pictures {
    fn find(&mut self, href: &str, shown: Option<(u32, u32)>) -> Option<alloc::rc::Rc<Picture>> {
        let at = self.0.iter().position(|(name, picture)| name == href && picture.enough(shown))?;
        self.0[..=at].rotate_right(1);
        Some(self.0[0].1.clone())
    }

    fn keep(&mut self, href: &str, picture: &alloc::rc::Rc<Picture>) {
        let Some(pixels) = &picture.pixels else { return };
        if pixels.data().len() > MAX_KEPT {
            return;
        }
        self.0.retain(|(name, _)| name != href);
        self.0.insert(0, (href.into(), picture.clone()));
        let mut total = 0;
        self.0.retain(|(name, picture)| {
            total += name.len() + picture.pixels.as_ref().map_or(0, |pixels| pixels.data().len());
            total <= MAX_KEPT
        });
    }
}

// data: URL の PNG・JPEG・GIF・WebP を、乗算済みの画素にする
fn decode_picture(href: &str, shown: Option<(u32, u32)>) -> Option<Picture> {
    let rest = href.strip_prefix("data:")?;
    let (head, body) = rest.split_once(',')?;
    if !head.ends_with(";base64") {
        return None;
    }
    let bytes = value::base64(body)?;
    let (w, h) = image::size(&bytes)?;
    let size = (w as f32, h as f32);
    let Some(shown) = shown else { return Some(Picture { size, shown: (0, 0), pixels: None }) };
    let image = image::decode_within(&bytes, Some(shown), MAX_PICTURE_BYTES).ok()?;
    let mut pixmap = Pixmap::new(image.width, image.height)?;
    for (out, &px) in pixmap.pixels_mut().iter_mut().zip(&image.pixels) {
        let a = px >> 24;
        let premul = |c: u32| div255((c & 0xFF) * a) as u8;
        *out = tiny_skia::ColorU8::from_rgba(premul(px >> 16), premul(px >> 8), premul(px), a as u8).premultiply();
    }
    let shown = (if image.width >= w { u32::MAX } else { image.width }, if image.height >= h { u32::MAX } else { image.height });
    Some(Picture { size, shown, pixels: Some(pixmap) })
}
