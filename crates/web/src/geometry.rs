//! 位置と大きさ: getBoundingClientRect・offset*・client*・scroll*・scrollTo・elementFromPoint
//!
//! 値はアプリ（Embedder::layout_box など）に聞く。DOMRect は domext の JS で作る。

use alloc::vec::Vec;

use engine::{Document, Namespace, NodeId, NodeKind, QuirksMode, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, proto, this_element, this_node, wrap, wrap_opt};
use crate::page;

/// 要素の箱（アプリが作る）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutBox {
    /// ボーダーボックスの左上（ビューポートの座標。スクロールした分を引いたもの）と大きさ
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// 上と左のボーダーの太さ（clientTop / clientLeft）
    pub border_top: f64,
    pub border_left: f64,
    /// パディングボックスからスクロールバーを除いた大きさ（clientWidth / clientHeight）。インラインの箱は 0
    pub client_width: f64,
    pub client_height: f64,
    /// はみ出した中身まで含めた大きさ（scrollWidth / scrollHeight）
    pub scroll_width: f64,
    pub scroll_height: f64,
    /// position が static でない
    pub positioned: bool,
    /// position: fixed
    pub fixed: bool,
    /// 変換などで、絶対配置と fixed の子孫の包含ブロックになる
    pub holds: bool,
    /// 自分と祖先の変換。ビューポートの点を、見える位置の点に写す 3x3 の行列（行ごと）
    pub place: Option<[f64; 9]>,
}

impl LayoutBox {
    // 変換した後の、[x, y, 幅, 高さ] を囲む長方形
    fn seen(&self, r: [f64; 4]) -> [f64; 4] {
        let Some(h) = self.place else { return r };
        let show = |x: f64, y: f64| {
            let w = (h[6] * x + h[7] * y + h[8]).max(1e-6);
            ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w)
        };
        let [x, y, w, h] = r;
        around([show(x, y), show(x + w, y), show(x, y + h), show(x + w, y + h)])
    }
}

// place の逆: 見える位置の点の、置いた位置
fn unplace(h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    // h[0..3]・(px, py, 1) = x・w、h[3..6]・… = y・w を解く
    let (a, b, c) = (h[0] - x * h[6], h[1] - x * h[7], x * h[8] - h[2]);
    let (d, e, f) = (h[3] - y * h[6], h[4] - y * h[7], y * h[8] - h[5]);
    let det = a * e - b * d;
    (det != 0.0).then(|| ((c * e - b * f) / det, (a * f - c * d) / det))
}

// 4 つの点を囲む長方形
fn around(all: [(f64, f64); 4]) -> [f64; 4] {
    let edge = |pick: fn(&(f64, f64)) -> f64, best: fn(f64, f64) -> f64| all.iter().map(pick).reduce(best).map_or(0.0, |v| f64::from(v as f32));
    let (left, top) = (edge(|p| p.0, f64::min), edge(|p| p.1, f64::min));
    let (right, bottom) = (edge(|p| p.0, f64::max), edge(|p| p.1, f64::max));
    [left, top, right - left, bottom - top]
}

/// svg 要素の中身（アプリが作る）
pub struct SvgShapes {
    /// SVG の文章にしたもの
    pub text: alloc::string::String,
    /// 文章の中の要素（書いてある順）
    pub order: Vec<NodeId>,
    /// order と同じ並びの、座標と外接矩形。表示しないものは None
    pub items: Vec<Option<svg::Geometry>>,
}

impl SvgShapes {
    pub fn of(&self, n: NodeId) -> Option<svg::Geometry> {
        *self.items.get(self.order.iter().position(|&o| o == n)?)?
    }
}

/// いちばん外の svg 要素（n が SVG の要素でなければ None）
pub fn outer_svg(doc: &Document, n: NodeId) -> Option<NodeId> {
    let mut at = n;
    while doc.kind(at) == NodeKind::Element && doc.namespace(at) == Namespace::Svg {
        match doc.parent(at).filter(|&p| doc.kind(p) == NodeKind::Element && doc.namespace(p) == Namespace::Svg) {
            Some(p) => at = p,
            None => return (doc.atoms().name(doc.tag(at)) == "svg").then_some(at),
        }
    }
    None
}

// SVG の要素の座標と、svg の中身の左上（ビューポートの座標）
fn svg_geometry(vm: &Vm, n: NodeId) -> Option<(svg::Geometry, (f64, f64))> {
    let p = page(vm);
    if !p.doc.is_connected(n) {
        return None;
    }
    let (shapes, at) = p.embedder.svg_shapes(&p.doc, outer_svg(&p.doc, n)?)?;
    Some((shapes.of(n)?, at))
}

fn layout(vm: &Vm, n: NodeId) -> Option<LayoutBox> {
    let p = page(vm);
    if !p.doc.is_connected(n) {
        return None;
    }
    if let Some(b) = p.embedder.layout_box(&p.doc, n) {
        return Some(b);
    }
    // svg の中の要素
    let (g, (x, y)) = svg_geometry(vm, n)?;
    let [bx, by, w, h] = g.bbox.unwrap_or_default();
    let m = g.screen;
    let corner = |px: f32, py: f32| ((m[0] * px + m[2] * py + m[4]) as f64 + x, (m[1] * px + m[3] * py + m[5]) as f64 + y);
    let [x, y, width, height] = around([corner(bx, by), corner(bx + w, by), corner(bx, by + h), corner(bx + w, by + h)]);
    let outer = outer_svg(&p.doc, n)?;
    let place = p.embedder.layout_box(&p.doc, outer).and_then(|b| b.place);
    Some(LayoutBox { x, y, width, height, place, ..LayoutBox::default() })
}

/// SVG の要素 → [外接矩形の x, y, 幅, 高さ, 枠への変換 6 個, 画面への変換 6 個, 字の送り幅]。表示していなければ null
fn svg_geometry_js(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, arg(args, 0))?;
    let Some((g, (x, y))) = svg_geometry(vm, el) else { return Ok(Value::NULL) };
    let mut all: Vec<f64> = Vec::with_capacity(17);
    all.extend(g.bbox.unwrap_or_default().map(f64::from));
    all.extend(g.ctm.map(f64::from));
    let m = g.screen.map(f64::from);
    all.extend([m[0], m[1], m[2], m[3], m[4] + x, m[5] + y, f64::from(g.advance)]);
    numbers(vm, &all)
}

fn numbers(vm: &mut Vm, list: &[f64]) -> R<Value> {
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for &v in list {
        let v = vm.number(v);
        vm.array_push(arr, v);
    }
    vm.roots.pop();
    Ok(arr)
}

fn text_arg(vm: &mut Vm, args: &[Value]) -> R<alloc::string::String> {
    let s = vm.to_string(arg(args, 0))?;
    Ok(vm.to_rust(s))
}

fn svg_length(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let d = text_arg(vm, args)?;
    Ok(vm.number(f64::from(svg::path_length(&d))))
}

fn svg_point(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let d = text_arg(vm, args)?;
    let at = vm.to_number(arg(args, 1))?;
    let (x, y) = svg::path_point(&d, at as f32);
    numbers(vm, &[f64::from(x), f64::from(y)])
}

fn svg_inside(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let d = text_arg(vm, args)?;
    let (x, y) = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 3))?);
    Ok(Value::bool(svg::path_contains(&d, vm.to_boolean(arg(args, 1)), x as f32, y as f32)))
}

fn svg_on_line(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let d = text_arg(vm, args)?;
    let (width, x, y) = (vm.to_number(arg(args, 1))?, vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 3))?);
    Ok(Value::bool(svg::path_stroke_contains(&d, width as f32, x as f32, y as f32)))
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    method(vm, n, "svgGeometry", 1, svg_geometry_js);
    method(vm, n, "svgLength", 1, svg_length);
    method(vm, n, "svgPoint", 2, svg_point);
    method(vm, n, "svgInside", 4, svg_inside);
    method(vm, n, "svgOnLine", 4, svg_on_line);
}

fn line_boxes(vm: &Vm, n: NodeId) -> Vec<[f64; 4]> {
    let p = page(vm);
    p.embedder.line_boxes(&p.doc, n)
}

fn round(x: f64) -> i32 {
    if !x.is_finite() {
        0
    } else if x >= 0.0 {
        (x + 0.5) as i32
    } else {
        -((-x + 0.5) as i32)
    }
}

fn int(v: f64) -> Value {
    Value::smi(round(v))
}

fn root_element(vm: &Vm) -> Option<NodeId> {
    let doc = &page(vm).doc;
    doc.children(doc.root()).find(|&k| doc.kind(k) == NodeKind::Element)
}

fn body(vm: &Vm) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let html = root_element(vm)?;
    doc.children(html).find(|&k| doc.is_html(k, names::BODY))
}

/// document.scrollingElement（標準モードは html、互換モードは body）
pub(crate) fn scrolling_element(vm: &Vm) -> Option<NodeId> {
    if page(vm).doc.quirks_mode() == QuirksMode::Quirks { body(vm) } else { root_element(vm) }
}

fn viewport(vm: &Vm) -> (f64, f64) {
    let e = page(vm).embedder.environment();
    (e.inner_width, e.inner_height)
}

fn window_scroll(vm: &Vm) -> (f64, f64) {
    let p = page(vm);
    p.embedder.scroll_position(&p.doc, None)
}

// ---- DOMRect ----

/// DOMRect を作る（domext の JS の関数で）
pub(crate) fn rect(vm: &mut Vm, x: f64, y: f64, w: f64, h: f64) -> R<Value> {
    let f = page(vm).elems.make_rect;
    let a = [vm.number(x), vm.number(y), vm.number(w), vm.number(h)];
    vm.call(f, Value::UNDEFINED, &a)
}

fn rect_list(vm: &mut Vm, boxes: &[[f64; 4]]) -> R<Value> {
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for &[x, y, w, h] in boxes {
        let r = rect(vm, x, y, w, h);
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                vm.roots.pop();
                return Err(e);
            }
        };
        vm.array_push(arr, r);
    }
    let f = page(vm).elems.make_rect_list;
    let r = vm.call(f, Value::UNDEFINED, &[arr]);
    vm.roots.pop();
    r
}

fn bounding_rect(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let b = layout(vm, el).unwrap_or_default();
    let [x, y, w, h] = b.seen([b.x, b.y, b.width, b.height]);
    rect(vm, x, y, w, h)
}

fn client_rects(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let mut boxes = Vec::new();
    if let Some(b) = layout(vm, el) {
        boxes = line_boxes(vm, el);
        if boxes.is_empty() {
            boxes.push([b.x, b.y, b.width, b.height]);
        }
        boxes.iter_mut().for_each(|r| *r = b.seen(*r));
    }
    rect_list(vm, &boxes)
}

/// ビューポートの点の、ページの左上からの位置（MouseEvent の pageX / pageY）
pub(crate) fn page_point(vm: &Vm, x: f64, y: f64) -> (f64, f64) {
    let (sx, sy) = window_scroll(vm);
    (x + sx, y + sy)
}

/// ビューポートの点の、el の padding の左上からの位置（MouseEvent の offsetX / offsetY）
pub(crate) fn point_in(vm: &Vm, el: NodeId, x: f64, y: f64) -> Option<(f64, f64)> {
    let n = outer_svg(&page(vm).doc, el).unwrap_or(el);
    let b = layout(vm, n)?;
    let (x, y) = match b.place {
        Some(h) => unplace(&h, x, y)?,
        None => (x, y),
    };
    let zoom = zoom_of(vm, n);
    Some(((x - b.x - b.border_left) / zoom, (y - b.y - b.border_top) / zoom))
}

fn check_visibility(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(layout(vm, el).is_some()))
}

// ---- offset* ----

fn offset_parent_of(vm: &Vm, el: NodeId) -> Option<NodeId> {
    let b = layout(vm, el)?;
    let doc = &page(vm).doc;
    if Some(el) == root_element(vm) || doc.is_html(el, names::BODY) {
        return None;
    }
    let mut at = doc.parent(el);
    while let Some(n) = at {
        if doc.kind(n) != NodeKind::Element {
            break;
        }
        if b.fixed {
            if layout(vm, n).is_some_and(|pb| pb.holds) {
                return Some(n);
            }
            at = doc.parent(n);
            continue;
        }
        if doc.is_html(n, names::BODY) {
            return Some(n);
        }
        if let Some(pb) = layout(vm, n) {
            if pb.positioned || pb.holds || (!b.positioned && (doc.is_html(n, names::TD) || doc.is_html(n, names::TH) || doc.is_html(n, names::TABLE))) {
                return Some(n);
            }
        }
        at = doc.parent(n);
    }
    None
}

fn offset_parent(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let p = offset_parent_of(vm, el);
    Ok(wrap_opt(vm, p))
}

/// (offsetLeft, offsetTop)
fn offset_pos(vm: &Vm, el: NodeId) -> (f64, f64) {
    let Some(mut b) = layout(vm, el) else { return (0.0, 0.0) };
    if let Some(first) = line_boxes(vm, el).first() {
        [b.x, b.y, ..] = *first;
    }
    if page(vm).doc.is_html(el, names::BODY) {
        return (0.0, 0.0);
    }
    let to = offset_parent_of(vm, el).filter(|&p| !page(vm).doc.is_html(p, names::BODY));
    // 間の箱のスクロールは数えない
    let (mut sx, mut sy) = (0.0, 0.0);
    if b.fixed && to.is_none() {
        return (b.x, b.y);
    }
    let mut at = page(vm).doc.flat_parent(el);
    while let Some(n) = at {
        let p = page(vm);
        if p.doc.kind(n) == NodeKind::Element && !is_viewport_element(vm, n) {
            let (x, y) = p.embedder.scroll_position(&p.doc, Some(n));
            (sx, sy) = (sx + x, sy + y);
        }
        if to == Some(n) {
            break;
        }
        at = page(vm).doc.flat_parent(n);
    }
    match to {
        Some(p) => {
            let pb = layout(vm, p).unwrap_or_default();
            (b.x - pb.x - pb.border_left + sx, b.y - pb.y - pb.border_top + sy)
        }
        None => {
            // 文書の原点から
            let (wx, wy) = window_scroll(vm);
            (b.x + wx + sx, b.y + wy + sy)
        }
    }
}

/// 祖先の分も掛けた zoom。offset* や scroll* は、これで割った値になる
fn zoom_of(vm: &Vm, el: NodeId) -> f64 {
    let p = page(vm);
    p.embedder.css_zoom(&p.doc, el)
}

fn current_css_zoom(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = if layout(vm, el).is_some() { zoom_of(vm, el) } else { 1.0 };
    Ok(vm.number(v))
}

fn offset_left(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(offset_pos(vm, el).0 / zoom_of(vm, el)))
}

fn offset_top(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(offset_pos(vm, el).1 / zoom_of(vm, el)))
}

fn offset_width(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(layout(vm, el).map_or(0.0, |b| b.width) / zoom_of(vm, el)))
}

fn offset_height(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(layout(vm, el).map_or(0.0, |b| b.height) / zoom_of(vm, el)))
}

// ---- client* ----

fn is_viewport_element(vm: &Vm, el: NodeId) -> bool {
    Some(el) == scrolling_element(vm)
}

fn client_top(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(layout(vm, el).map_or(0.0, |b| b.border_top) / zoom_of(vm, el)))
}

fn client_left(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(int(layout(vm, el).map_or(0.0, |b| b.border_left) / zoom_of(vm, el)))
}

fn client_width(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if is_viewport_element(vm, el) {
        return Ok(int(viewport(vm).0));
    }
    Ok(int(layout(vm, el).map_or(0.0, |b| b.client_width) / zoom_of(vm, el)))
}

fn client_height(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if is_viewport_element(vm, el) {
        return Ok(int(viewport(vm).1));
    }
    Ok(int(layout(vm, el).map_or(0.0, |b| b.client_height) / zoom_of(vm, el)))
}

// ---- scroll* ----

fn scroll_width(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let w = layout(vm, el).map_or(0.0, |b| b.scroll_width) / zoom_of(vm, el);
    let w = if is_viewport_element(vm, el) { w.max(viewport(vm).0) } else { w };
    Ok(int(w))
}

fn scroll_height(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let h = layout(vm, el).map_or(0.0, |b| b.scroll_height) / zoom_of(vm, el);
    let h = if is_viewport_element(vm, el) { h.max(viewport(vm).1) } else { h };
    Ok(int(h))
}

/// 要素のスクロール位置（scrollingElement ならウィンドウ）
fn scroll_of(vm: &Vm, el: NodeId) -> (f64, f64) {
    if is_viewport_element(vm, el) {
        return window_scroll(vm);
    }
    if layout(vm, el).is_none() {
        return (0.0, 0.0);
    }
    let zoom = zoom_of(vm, el);
    let p = page(vm);
    let (x, y) = p.embedder.scroll_position(&p.doc, Some(el));
    (x / zoom, y / zoom)
}

fn scroll_el(vm: &Vm, el: NodeId, x: f64, y: f64, smooth: bool) {
    let (target, zoom) = if is_viewport_element(vm, el) {
        (None, 1.0)
    } else if layout(vm, el).is_some() {
        (Some(el), zoom_of(vm, el))
    } else {
        return;
    };
    let p = page(vm);
    p.embedder.scroll_to(&p.doc, target, x * zoom, y * zoom, smooth);
}

fn scroll_top(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = scroll_of(vm, el).1;
    Ok(vm.number(v))
}

fn scroll_left(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = scroll_of(vm, el).0;
    Ok(vm.number(v))
}

fn finite(vm: &mut Vm, v: Value) -> R<f64> {
    let x = vm.to_number(v)?;
    Ok(if x.is_finite() { x } else { 0.0 })
}

fn set_scroll_top(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let y = finite(vm, arg(args, 0))?;
    let x = scroll_of(vm, el).0;
    scroll_el(vm, el, x, y, false);
    Ok(Value::UNDEFINED)
}

fn set_scroll_left(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let x = finite(vm, arg(args, 0))?;
    let y = scroll_of(vm, el).1;
    scroll_el(vm, el, x, y, false);
    Ok(Value::UNDEFINED)
}

fn get_opt(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    let k = vm.key_from_str(name);
    vm.get(o, k, o)
}

/// scrollTo / scrollBy の引数を読む: (x, y, smooth)。指定のない向きは None
fn scroll_args(vm: &mut Vm, args: &[Value]) -> R<(Option<f64>, Option<f64>, bool)> {
    let a = arg(args, 0);
    if args.len() >= 2 {
        let x = finite(vm, a)?;
        let y = finite(vm, args[1])?;
        return Ok((Some(x), Some(y), false));
    }
    if !vm.heap_is_object(a) {
        if a.is_nullish() {
            return Ok((None, None, false));
        }
        return Err(vm.type_error("Failed to execute 'scrollTo': parameter 1 ('options') is not an object."));
    }
    let l = get_opt(vm, a, "left")?;
    let x = if l == Value::UNDEFINED { None } else { Some(finite(vm, l)?) };
    let t = get_opt(vm, a, "top")?;
    let y = if t == Value::UNDEFINED { None } else { Some(finite(vm, t)?) };
    let b = get_opt(vm, a, "behavior")?;
    let smooth = if b == Value::UNDEFINED { false } else { vm.to_rust_string(b)? == "smooth" };
    Ok((x, y, smooth))
}

fn el_scroll_to(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let (x, y, smooth) = scroll_args(vm, args)?;
    let (cx, cy) = scroll_of(vm, el);
    scroll_el(vm, el, x.unwrap_or(cx), y.unwrap_or(cy), smooth);
    Ok(Value::UNDEFINED)
}

fn el_scroll_by(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let (x, y, smooth) = scroll_args(vm, args)?;
    let (cx, cy) = scroll_of(vm, el);
    scroll_el(vm, el, cx + x.unwrap_or(0.0), cy + y.unwrap_or(0.0), smooth);
    Ok(Value::UNDEFINED)
}

fn win_scroll_to(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let (x, y, smooth) = scroll_args(vm, args)?;
    let (cx, cy) = window_scroll(vm);
    let p = page(vm);
    p.embedder.scroll_to(&p.doc, None, x.unwrap_or(cx), y.unwrap_or(cy), smooth);
    Ok(Value::UNDEFINED)
}

fn win_scroll_by(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let (x, y, smooth) = scroll_args(vm, args)?;
    let (cx, cy) = window_scroll(vm);
    let p = page(vm);
    p.embedder.scroll_to(&p.doc, None, cx + x.unwrap_or(0.0), cy + y.unwrap_or(0.0), smooth);
    Ok(Value::UNDEFINED)
}

/// 0 start 1 center 2 end 3 nearest
fn align(s: &str, default: u8) -> u8 {
    match s {
        "start" => 0,
        "center" => 1,
        "end" => 2,
        "nearest" => 3,
        _ => default,
    }
}

/// 箱 [lo, lo+size) を見える範囲 [0, view) に合わせるための移動量。flip は開始端が大きい側（右・下）にある向き
fn delta(lo: f64, size: f64, view: f64, how: u8, flip: bool) -> f64 {
    if flip && how != 3 {
        // 開始端を反対側に映して、符号を戻す
        return -delta(view - (lo + size), size, view, how, false);
    }
    match how {
        0 => lo,
        1 => lo + size / 2.0 - view / 2.0,
        2 => lo + size - view,
        _ => {
            // nearest。両端が中にあるか、両端がはみ出していれば、動かさない（CSSOM View §6.1）
            let (before, after) = (lo < 0.0, lo + size > view);
            if before == after {
                0.0
            } else if before == (size <= view) {
                lo
            } else {
                lo + size - view
            }
        }
    }
}

fn style_of(vm: &Vm, el: NodeId, name: &str) -> alloc::string::String {
    let p = page(vm);
    p.embedder.computed_style(&p.doc, el, "", name)
}

/// 親をたどる（シャドウツリーの根からはホストへ）
fn flat_parent(vm: &Vm, n: NodeId) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let p = doc.parent(n)?;
    match doc.kind(p) {
        NodeKind::Element => Some(p),
        _ => doc.shadow_host(p),
    }
}

/// 箱をスクロールコンテナ 1 つに合わせる。(横の揃え, 縦の揃え) は (inline, block) をスクロールコンテナの書字方向で物理軸に直したもの
fn align_in(vm: &mut Vm, scroller: Option<NodeId>, el: NodeId, block: u8, inline: u8, smooth: bool, ahead: &mut (f64, f64)) {
    let Some(mut t) = layout(vm, el) else { return };
    if scroller.is_none() {
        [t.x, t.y, t.width, t.height] = t.seen([t.x, t.y, t.width, t.height]);
    }
    let (sx, sy) = match scroller {
        Some(s) => scroll_of(vm, s),
        None => window_scroll(vm),
    };
    // スクロールポートの左上と大きさ（ビューポートの座標）
    let (ox, oy, vw, vh, rtl, wm) = match scroller {
        None => {
            let (w, h) = viewport(vm);
            // ページ全体の向きは、body の指定で決まる
            let (rtl, wm) = match body(vm).or_else(|| root_element(vm)) {
                Some(r) => (style_of(vm, r, "direction") == "rtl", style_of(vm, r, "writing-mode")),
                None => (false, alloc::string::String::new()),
            };
            (0.0, 0.0, w, h, rtl, wm)
        }
        Some(s) => {
            let Some(b) = layout(vm, s) else { return };
            (b.x + b.border_left, b.y + b.border_top, b.client_width, b.client_height, style_of(vm, s, "direction") == "rtl", style_of(vm, s, "writing-mode"))
        }
    };
    let vertical = wm.starts_with("vertical") || wm.starts_with("sideways");
    // 開始端が右（横）・下（縦）にある向き
    let (x_how, y_how, x_flip, y_flip) = if !vertical {
        (inline, block, rtl, false)
    } else {
        let block_flip = wm == "vertical-rl" || wm == "sideways-rl";
        let inline_flip = rtl != (wm == "sideways-lr");
        (block, inline, block_flip, inline_flip)
    };
    let dx = delta(t.x - ahead.0 - ox, t.width, vw, x_how, x_flip);
    let dy = delta(t.y - ahead.1 - oy, t.height, vh, y_how, y_flip);
    let by = scroll_el_or_window(vm, scroller, sx + dx, sy + dy, smooth);
    *ahead = (ahead.0 + by.0, ahead.1 + by.1);
}

fn scroll_el_or_window(vm: &Vm, scroller: Option<NodeId>, x: f64, y: f64, smooth: bool) -> (f64, f64) {
    let p = page(vm);
    p.embedder.scroll_to(&p.doc, scroller, x, y, smooth)
}

/// scrollIntoView(arg): 祖先のスクロールコンテナを内側から順に、最後にウィンドウをスクロールする
fn scroll_into_view(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let a = arg(args, 0);
    let (mut block, mut inline, mut smooth) = (0u8, 3u8, false);
    if vm.heap_is_object(a) {
        let b = get_opt(vm, a, "block")?;
        if b != Value::UNDEFINED {
            block = align(&vm.to_rust_string(b)?, 0);
        }
        let i = get_opt(vm, a, "inline")?;
        if i != Value::UNDEFINED {
            inline = align(&vm.to_rust_string(i)?, 3);
        }
        let s = get_opt(vm, a, "behavior")?;
        smooth = s != Value::UNDEFINED && vm.to_rust_string(s)? == "smooth";
    } else if a != Value::UNDEFINED && !vm.to_boolean(a) {
        block = 2;
    }
    align_all(vm, el, block, inline, smooth);
    Ok(Value::UNDEFINED)
}

fn align_all(vm: &mut Vm, el: NodeId, block: u8, inline: u8, smooth: bool) {
    if layout(vm, el).is_none() {
        return;
    }
    // 内側の箱が、これから動く量
    let mut ahead = (0.0, 0.0);
    let mut cur = flat_parent(vm, el);
    while let Some(n) = cur {
        cur = flat_parent(vm, n);
        if is_viewport_element(vm, n) || Some(n) == body(vm) && cur == root_element(vm) {
            continue;
        }
        let scrolls = |v: &str| matches!(v, "hidden" | "scroll" | "auto");
        if scrolls(&style_of(vm, n, "overflow-x")) || scrolls(&style_of(vm, n, "overflow-y")) {
            align_in(vm, Some(n), el, block, inline, smooth, &mut ahead);
        }
    }
    align_in(vm, None, el, block, inline, smooth, &mut ahead);
}

/// 移動の行き先の # が指すところ
enum Indicated {
    Top,
    Element(NodeId),
    Nothing,
}

fn indicated(vm: &mut Vm) -> Indicated {
    let p = page(vm);
    let Some((_, fragment)) = p.indicated_url.as_ref().unwrap_or(&p.url).split_once('#') else { return Indicated::Nothing };
    if fragment.is_empty() {
        return Indicated::Top;
    }
    let decoded = alloc::string::String::from_utf8_lossy(&crate::url::percent_decode(fragment.as_bytes())).into_owned();
    let root = p.doc.root();
    for id in [fragment, decoded.as_str()] {
        if let Some(el) = p.doc.element_by_id(root, id) {
            return Indicated::Element(el);
        }
        if let Some(el) = p.doc.descendants(root).find(|&n| p.doc.is_html(n, names::A) && p.doc.attr(n, names::NAME) == Some(id)) {
            return Indicated::Element(el);
        }
    }
    if decoded.eq_ignore_ascii_case("top") { Indicated::Top } else { Indicated::Nothing }
}

/// 移動の行き先を今の URL にする（解析中は決めない）
pub(crate) fn indicate(vm: &mut Vm) {
    if crate::events::ready_state(vm) > 0 {
        let p = page(vm);
        p.indicated_url = Some(p.url.clone());
    }
}

/// 移動の行き先が、今の URL か
pub fn indicates_url(vm: &Vm) -> bool {
    let p = page(vm);
    p.indicated_url.as_ref().is_none_or(|url| *url == p.url)
}

/// :target の要素を、移動の行き先に合わせる
pub fn update_target(vm: &mut Vm) {
    page(vm).target = match indicated(vm) {
        Indicated::Element(el) => Some(el),
        _ => None,
    };
}

/// 移動の行き先の # が指すところまでスクロールする。指すものがなければ false。
/// 文書が伸びて合わせ直すときは again にして、ウィンドウだけを動かす（中の箱とフォーカスは利用者が動かしているかもしれない）
pub fn scroll_to_fragment(vm: &mut Vm, again: bool) -> bool {
    match indicated(vm) {
        Indicated::Nothing => return false,
        Indicated::Top => {
            page(vm).target = None;
            scroll_el_or_window(vm, None, 0.0, 0.0, false);
        }
        Indicated::Element(el) => {
            page(vm).target = Some(el);
            if again {
                align_in(vm, None, el, 0, 3, false, &mut (0.0, 0.0));
                return true;
            }
            align_all(vm, el, 0, 3, false);
            if !crate::input::focus_element(vm, el) {
                crate::Page::set_focus(vm, None);
            }
        }
    }
    true
}

/// :target の要素
pub fn target(vm: &Vm) -> Option<NodeId> {
    let p = page(vm);
    p.target.filter(|&n| p.doc.is_alive(n) && crate::shadow::is_connected(&p.doc, n))
}

fn scroll_into_view_if_needed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let center = args.is_empty() || vm.to_boolean(args[0]);
    let el = this_element(vm, this)?;
    let Some(mut b) = layout(vm, el) else { return Ok(Value::UNDEFINED) };
    [b.x, b.y, b.width, b.height] = b.seen([b.x, b.y, b.width, b.height]);
    let (vw, vh) = viewport(vm);
    if b.y >= 0.0 && b.y + b.height <= vh && b.x >= 0.0 && b.x + b.width <= vw {
        return Ok(Value::UNDEFINED);
    }
    let how = if center { 1 } else { 3 };
    let (sx, sy) = window_scroll(vm);
    let x = sx + delta(b.x, b.width, vw, how, false);
    let y = sy + delta(b.y, b.height, vh, how, false);
    let p = page(vm);
    p.embedder.scroll_to(&p.doc, None, x, y, false);
    Ok(Value::UNDEFINED)
}

// ---- document ----

fn hits(vm: &mut Vm, args: &[Value]) -> R<Vec<NodeId>> {
    let x = vm.to_number(arg(args, 0))?;
    let y = vm.to_number(arg(args, 1))?;
    if !x.is_finite() || !y.is_finite() {
        return Err(vm.type_error("Failed to execute 'elementFromPoint' on 'Document': The provided double value is non-finite."));
    }
    let (vw, vh) = viewport(vm);
    if x < 0.0 || y < 0.0 || x > vw || y > vh {
        return Ok(Vec::new());
    }
    let p = page(vm);
    let found = p.embedder.hit_test(&p.doc, x, y);
    // テキストに当たったら親の要素
    let doc = &p.doc;
    let element = |n: NodeId| if doc.kind(n) == NodeKind::Element { Some(n) } else { doc.parent(n).filter(|&n| doc.kind(n) == NodeKind::Element) };
    let mut out: Vec<NodeId> = found.into_iter().filter_map(element).collect();
    // 何もない所は、根の要素
    if let Some(root) = doc.children(doc.root()).find(|&n| doc.kind(n) == NodeKind::Element)
        && !out.contains(&root)
    {
        out.push(root);
    }
    Ok(out)
}

fn element_from_point(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let at = this_node(vm, this)?;
    let n = hits(vm, args)?.first().map(|&n| crate::shadow::retarget(&page(vm).doc, n, Some(at)));
    Ok(wrap_opt(vm, n))
}

fn elements_from_point(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let at = this_node(vm, this)?;
    let mut chain: Vec<NodeId> = hits(vm, args)?.into_iter().map(|n| crate::shadow::retarget(&page(vm).doc, n, Some(at))).collect();
    chain.dedup();
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for x in chain {
        let w = wrap(vm, x);
        vm.array_push(arr, w);
    }
    vm.roots.pop();
    Ok(arr)
}

fn scrolling_element_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_node(vm, this)?;
    let n = scrolling_element(vm);
    Ok(wrap_opt(vm, n))
}

pub(crate) fn init(vm: &mut Vm) {
    let el = proto(vm, iface::ELEMENT);
    method(vm, el, "getBoundingClientRect", 0, bounding_rect);
    method(vm, el, "getClientRects", 0, client_rects);
    method(vm, el, "checkVisibility", 0, check_visibility);
    accessor(vm, el, "clientTop", Some(client_top), None);
    accessor(vm, el, "clientLeft", Some(client_left), None);
    accessor(vm, el, "clientWidth", Some(client_width), None);
    accessor(vm, el, "clientHeight", Some(client_height), None);
    accessor(vm, el, "currentCSSZoom", Some(current_css_zoom), None);
    accessor(vm, el, "scrollWidth", Some(scroll_width), None);
    accessor(vm, el, "scrollHeight", Some(scroll_height), None);
    accessor(vm, el, "scrollTop", Some(scroll_top), Some(set_scroll_top));
    accessor(vm, el, "scrollLeft", Some(scroll_left), Some(set_scroll_left));
    method(vm, el, "scrollTo", 0, el_scroll_to);
    method(vm, el, "scroll", 0, el_scroll_to);
    method(vm, el, "scrollBy", 0, el_scroll_by);
    method(vm, el, "scrollIntoView", 0, scroll_into_view);
    method(vm, el, "scrollIntoViewIfNeeded", 0, scroll_into_view_if_needed);
    let he = proto(vm, iface::HTML_ELEMENT);
    accessor(vm, he, "offsetParent", Some(offset_parent), None);
    accessor(vm, he, "offsetTop", Some(offset_top), None);
    accessor(vm, he, "offsetLeft", Some(offset_left), None);
    accessor(vm, he, "offsetWidth", Some(offset_width), None);
    accessor(vm, he, "offsetHeight", Some(offset_height), None);
    for i in [iface::DOCUMENT, iface::SHADOW_ROOT] {
        let d = proto(vm, i);
        method(vm, d, "elementFromPoint", 2, element_from_point);
        method(vm, d, "elementsFromPoint", 2, elements_from_point);
    }
    let d = proto(vm, iface::DOCUMENT);
    accessor(vm, d, "scrollingElement", Some(scrolling_element_js), None);
    let g = vm.global;
    method(vm, g, "scrollTo", 0, win_scroll_to);
    method(vm, g, "scroll", 0, win_scroll_to);
    method(vm, g, "scrollBy", 0, win_scroll_by);
}

#[cfg(test)]
mod tests {
    use super::delta;

    // 大きさ size の箱を、幅 100 の範囲にいちばん近い端で合わせる
    #[test]
    fn nearest() {
        for (lo, size, want) in [
            (10.0, 50.0, 0.0),
            (-10.0, 50.0, -10.0),
            (80.0, 50.0, 30.0),
            // 広い箱。始まりが見えていれば動かさず、右だけはみ出していれば始まりに、左だけなら終わりに合わせる
            (0.0, 300.0, 0.0),
            (-50.0, 300.0, 0.0),
            (40.0, 300.0, 40.0),
            (-250.0, 300.0, -50.0),
        ] {
            assert_eq!(delta(lo, size, 100.0, 3, false), want, "{lo} {size}");
        }
    }
}
