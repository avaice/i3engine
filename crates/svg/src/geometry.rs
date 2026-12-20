//! 要素の座標と外接矩形（getBBox・getCTM など）と、点にある図形

use alloc::vec;
use alloc::vec::Vec;

use tiny_skia::{FillRule, Mask, Path, Point, Transform};

use crate::path;
use crate::render::{At, Kind, MAX_DEPTH, Renderer, Viewport, kind_of};
use crate::style::{Paint, Style};
use crate::value::{self, Aspect};
use crate::xml::{Doc, NONE};
use crate::{Svg, Type};

/// 要素 1 つの座標と外接矩形。変換は (a, b, c, d, e, f)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// 要素の座標での外接矩形（x, y, 幅, 高さ）。線の太さは含めない
    pub bbox: Option<[f32; 4]>,
    /// 要素の座標 → いちばん近い svg の枠
    pub ctm: [f32; 6],
    /// 要素の座標 → 根の svg の枠
    pub screen: [f32; 6],
    /// 文字の送り幅の合計
    pub advance: f32,
}

// 左, 上, 右, 下
type Edges = [f32; 4];

fn join(a: Option<Edges>, b: Option<Edges>) -> Option<Edges> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        (a, b) => a.or(b),
    }
}

fn mapped(b: Edges, ts: Transform) -> Edges {
    let mut corners = [Point::from_xy(b[0], b[1]), Point::from_xy(b[2], b[1]), Point::from_xy(b[0], b[3]), Point::from_xy(b[2], b[3])];
    ts.map_points(&mut corners);
    let first = [corners[0].x, corners[0].y, corners[0].x, corners[0].y];
    corners.iter().fold(first, |o, p| [o[0].min(p.x), o[1].min(p.y), o[2].max(p.x), o[3].max(p.y)])
}

fn row(ts: Transform) -> [f32; 6] {
    [ts.sx, ts.ky, ts.kx, ts.sy, ts.tx, ts.ty]
}

/// 点がパスの中にあるか
fn inside(path: &Path, rule: FillRule, point: Point) -> bool {
    let b = path.bounds();
    if point.x < b.left() || point.x > b.right() || point.y < b.top() || point.y > b.bottom() {
        return false;
    }
    let Some(mut mask) = Mask::new(1, 1) else { return false };
    // 点のまわりを広げて、1 画素の真ん中に置く
    const ZOOM: f32 = 64.0;
    mask.fill_path(path, rule, false, Transform::from_translate(-point.x, -point.y).post_scale(ZOOM, ZOOM).post_translate(0.5, 0.5));
    mask.data()[0] != 0
}

// たどっている途中の座標
#[derive(Clone, Copy)]
struct Place {
    screen: Transform,
    near: Transform,
    viewport: Viewport,
    depth: u32,
}

impl Place {
    fn pre(self, ts: Transform) -> Place {
        Place { screen: self.screen.pre_concat(ts), near: self.near.pre_concat(ts), ..self }
    }
}

struct Walk {
    out: Vec<Option<Geometry>>,
    point: Option<Point>, // 根の svg の枠での点
    hits: Vec<u32>,       // 点にある図形。手前のものが後ろ
    shadow: u32,          // use の中なら、その use
}

impl<'d> Renderer<'d> {
    fn visit(&mut self, walk: &mut Walk, node: u32, parent: &Style<'d>, at: Place) -> Option<Edges> {
        let doc = self.doc;
        let kind = kind_of(doc, node);
        if at.depth > MAX_DEPTH || !self.visit_one() {
            return None;
        }
        let style = self.compute(node, parent);
        if !style.display {
            return None;
        }
        let own = self.own_matrix(node, &style, at.viewport, 0);
        let here = at.pre(own);
        let inner = Place { depth: at.depth + 1, ..here };
        let mut advance = 0.0;
        let bbox = match kind {
            Kind::Shape => {
                let path = self.shape(node, doc.nodes[node as usize].name, at.viewport);
                if let Some(path) = &path {
                    self.probe(walk, node, &style, path, here);
                }
                path.map(|path| path::tight(&path)).map(|b| [b.left(), b.top(), b.right(), b.bottom()])
            }
            Kind::Group | Kind::Switch => self.visit_children(walk, node, &style, inner),
            Kind::Quiet => {
                let point = walk.point.take();
                self.visit_children(walk, node, &style, inner);
                walk.point = point;
                None
            }
            Kind::Svg => {
                let frame = self.frame(node, None, at.viewport);
                let (fit, bbox) = self.visit_frame(walk, node, &style, inner, frame)?;
                if walk.shadow == NONE {
                    // 入れ子の svg は、中の座標で答える
                    let place = here.pre(fit);
                    let bbox = bbox.map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
                    walk.out[node as usize] = Some(Geometry { bbox, ctm: row(place.near), screen: row(place.screen), advance });
                }
                return bbox.map(|b| mapped(b, own.pre_concat(fit)));
            }
            Kind::Use => self.visit_use(walk, node, &style, inner),
            Kind::Text if doc.nodes[node as usize].name == "text" => {
                let cells = self.text_cells(node, &style, At { ts: here.screen, viewport: at.viewport, depth: at.depth });
                let own = |walk: &mut Walk, of: u32, cell: Edges, wide: f32| {
                    let entry = walk.out[of as usize].get_or_insert(Geometry { bbox: None, ctm: row(here.near), screen: row(here.screen), advance: 0.0 });
                    let old = entry.bbox.map(|b| [b[0], b[1], b[0] + b[2], b[1] + b[3]]);
                    entry.bbox = join(old, Some(cell)).map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
                    entry.advance += wide;
                };
                let mut all = None;
                for (from, cell) in cells {
                    let wide = cell[2] - cell[0];
                    advance += wide;
                    all = join(all, Some(cell));
                    if walk.shadow == NONE {
                        let mut of = from;
                        while of != node && of != NONE {
                            own(walk, of, cell, wide);
                            of = doc.nodes[of as usize].parent;
                        }
                    }
                    if style.visible
                        && let Some(p) = Self::local_point(walk, here)
                        && p.x >= cell[0] && p.x <= cell[2] && p.y >= cell[1] && p.y <= cell[3]
                    {
                        walk.hits.push(if walk.shadow == NONE { from } else { walk.shadow });
                    }
                }
                all
            }
            Kind::Image | Kind::ForeignObject => {
                let [x, y, w, h] = ["x", "y", "width", "height"].map(|name| {
                    self.length(node, name, if matches!(name, "x" | "width") { at.viewport.width } else { at.viewport.height }).unwrap_or(0.0)
                });
                let b = [x, y, x + w.max(0.0), y + h.max(0.0)];
                if style.visible
                    && let Some(p) = Self::local_point(walk, here)
                    && p.x >= b[0] && p.x <= b[2] && p.y >= b[1] && p.y <= b[3]
                {
                    walk.hits.push(if walk.shadow == NONE { node } else { walk.shadow });
                }
                Some(b)
            }
            _ => None,
        };
        if walk.shadow == NONE {
            let bbox = bbox.map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
            walk.out[node as usize] = Some(Geometry { bbox, ctm: row(here.near), screen: row(here.screen), advance });
        }
        // 定義だけのものは、親の箱に入れない
        bbox.filter(|_| kind != Kind::Quiet).map(|b| mapped(b, own))
    }

    fn visit_children(&mut self, walk: &mut Walk, node: u32, style: &Style<'d>, at: Place) -> Option<Edges> {
        let doc = self.doc;
        let mut all = None;
        for child in doc.children(node) {
            if doc.nodes[child as usize].name != "#text" {
                all = join(all, self.visit(walk, child, style, at));
            }
        }
        all
    }

    // 入れ子の svg と symbol の枠（x, y, 幅, 高さ）。幅と高さは use のものが優先
    fn frame(&self, node: u32, user: Option<u32>, viewport: Viewport) -> [f32; 4] {
        let place = |name: &str, base: f32| self.length(node, name, base).unwrap_or(0.0);
        let size = |name: &str, base: f32| user.and_then(|user| self.length(user, name, base)).or_else(|| self.length(node, name, base)).unwrap_or(base);
        let symbol = self.doc.nodes[node as usize].name == "symbol";
        let (x, y) = if symbol { (0.0, 0.0) } else { (place("x", viewport.width), place("y", viewport.height)) };
        [x, y, size("width", viewport.width), size("height", viewport.height)]
    }

    // 枠の中をたどる。中の座標からの変換と、中の座標での箱を返す
    fn visit_frame(&mut self, walk: &mut Walk, node: u32, style: &Style<'d>, at: Place, [x, y, width, height]: [f32; 4]) -> Option<(Transform, Option<Edges>)> {
        let doc = self.doc;
        let mut fit = Transform::from_translate(x, y);
        let mut viewport = Viewport { x: 0.0, y: 0.0, width, height };
        if let Some(vb) = doc.attr(node, "viewBox").and_then(value::view_box) {
            let aspect = doc.attr(node, "preserveAspectRatio").map_or(Aspect::default(), value::aspect);
            fit = fit.pre_concat(value::fit(vb, aspect, width, height)?);
            viewport = Viewport { x: vb[0], y: vb[1], width: vb[2], height: vb[3] };
        }
        let inner = Place { screen: at.screen.pre_concat(fit), near: fit, viewport, depth: at.depth + 1 };
        Some((fit, self.visit_children(walk, node, style, inner)))
    }

    fn visit_use(&mut self, walk: &mut Walk, node: u32, style: &Style<'d>, at: Place) -> Option<Edges> {
        let doc = self.doc;
        let target = self.target(node).filter(|target| !self.uses.contains(target))?;
        let x = self.length(node, "x", at.viewport.width).unwrap_or(0.0);
        let y = self.length(node, "y", at.viewport.height).unwrap_or(0.0);
        let shift = Transform::from_translate(x, y);
        let inner = at.pre(shift);
        let outside = walk.shadow;
        if outside == NONE {
            walk.shadow = node;
        }
        self.uses.push(target);
        let name = doc.nodes[target as usize].name;
        let bbox = if name == "symbol" || name == "svg" {
            let target_style = self.compute(target, style);
            let frame = self.frame(target, Some(node), at.viewport);
            (target_style.display || name == "symbol").then(|| self.visit_frame(walk, target, &target_style, inner, frame)).flatten().and_then(|(fit, b)| b.map(|b| mapped(b, fit)))
        } else {
            self.visit(walk, target, style, inner)
        };
        self.uses.pop();
        walk.shadow = outside;
        bbox.map(|b| mapped(b, shift))
    }

    fn local_point(walk: &Walk, at: Place) -> Option<Point> {
        let mut point = walk.point?;
        at.screen.invert()?.map_point(&mut point);
        Some(point)
    }

    // 点が図形の塗りか線の上にあれば、hits に入れる
    fn probe(&mut self, walk: &mut Walk, node: u32, style: &Style<'d>, path: &Path, at: Place) {
        let Some(point) = Self::local_point(walk, at).filter(|_| style.visible) else { return };
        let filled = style.fill != Paint::None && inside(path, style.fill_rule, point);
        let mut stroked = || {
            let line = self.stroke(node, style, path, at.viewport)?;
            Some(inside(&path.stroke(&line, 1.0)?, FillRule::Winding, point))
        };
        if filled || style.stroke != Paint::None && stroked() == Some(true) {
            walk.hits.push(if walk.shadow == NONE { node } else { walk.shadow });
        }
    }
}

// 要素の番号（書いてある順）→ 節の番号
fn elements(doc: &Doc) -> Vec<u32> {
    (0..doc.nodes.len() as u32).filter(|&node| doc.nodes[node as usize].name != "#text").collect()
}

impl Svg<'_> {
    fn walk<'b>(&'b self, point: Option<Point>, letters: Option<&'b mut dyn Type>) -> Option<Walk> {
        let (width, height) = crate::render::size(&self.doc, self.root);
        // 字をくれる相手は、描くときと同じ寿命で渡す
        let mut renderer = Renderer::new(&self.doc, &self.css, 1, 1, 0xFF00_0000);
        renderer.letters = letters;
        let mut walk = Walk { out: vec![None; self.doc.nodes.len()], point, hits: Vec::new(), shadow: NONE };
        let base = renderer.base();
        let style = renderer.compute(self.root, &base);
        let identity = Transform::identity();
        let at = Place { screen: identity, near: identity, viewport: Viewport { x: 0.0, y: 0.0, width, height }, depth: 0 };
        let (fit, bbox) = renderer.visit_frame(&mut walk, self.root, &style, at, [0.0, 0.0, width, height])?;
        let bbox = bbox.map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
        walk.out[self.root as usize] = Some(Geometry { bbox, ctm: row(fit), screen: row(fit), advance: 0.0 });
        Some(walk)
    }

    /// 要素ごとの座標と外接矩形（書いてある順）。表示しないものは None
    pub fn geometry<'b>(&'b self, letters: Option<&'b mut dyn Type>) -> Vec<Option<Geometry>> {
        let Some(walk) = self.walk(None, letters) else { return Vec::new() };
        elements(&self.doc).iter().map(|&node| walk.out[node as usize]).collect()
    }

    /// 点（根の svg の左上からの px）にある図形の番号。手前から
    pub fn hits<'b>(&'b self, x: f32, y: f32, letters: Option<&'b mut dyn Type>) -> Vec<usize> {
        let Some(walk) = self.walk(Some(Point::from_xy(x, y)), letters) else { return Vec::new() };
        let order = elements(&self.doc);
        walk.hits.iter().rev().filter_map(|node| order.binary_search(node).ok()).collect()
    }
}

/// d のパスの全長
pub fn path_length(d: &str) -> f32 {
    path::data(d).map_or(0.0, |path| path::length(&path))
}

/// d のパスを始まりから distance だけ進んだ点
pub fn path_point(d: &str, distance: f32) -> (f32, f32) {
    let Some(path) = path::data(d) else { return (0.0, 0.0) };
    let mut left = distance.max(0.0);
    let mut last = Point::zero();
    path::walk(&path, &mut |from, to, drawn| {
        last = to;
        if !drawn {
            return true;
        }
        let step = from.distance(to);
        if step >= left && step > 0.0 {
            let t = left / step;
            last = Point::from_xy(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            return false;
        }
        left -= step;
        true
    });
    (last.x, last.y)
}

/// 点が d のパスの塗りの中にあるか
pub fn path_contains(d: &str, even_odd: bool, x: f32, y: f32) -> bool {
    path::data(d).is_some_and(|path| inside(&path, if even_odd { FillRule::EvenOdd } else { FillRule::Winding }, Point::from_xy(x, y)))
}

/// 点が d のパスの線（太さ width）の上にあるか
pub fn path_stroke_contains(d: &str, width: f32, x: f32, y: f32) -> bool {
    let stroke = tiny_skia::Stroke { width, ..Default::default() };
    path::data(d).and_then(|path| path.stroke(&stroke, 1.0)).is_some_and(|line| inside(&line, FillRule::Winding, Point::from_xy(x, y)))
}
