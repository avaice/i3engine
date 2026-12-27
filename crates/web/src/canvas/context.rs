//! CanvasRenderingContext2D の状態と、変形・スタイル・経路・塗りのメソッド。Path2D・CanvasGradient・CanvasPattern・TextMetrics
//!
//! 引数の変換はページの JS を動かすことがあるので、context や経路は変換が済んでから取り出す。

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::iterator::iterable_to_list_with;
use i3engine_js::builtins::{arg, data, native};
use i3engine_js::shape::{CONFIGURABLE, ENUMERABLE, ObjKind, WRITABLE};
use i3engine_js::vm::NativeFn;
use i3engine_js::{Gc, R, Value, Vm};

use super::paint::{Kind, Paint, Stop};
use super::path::{Arc, Path, UPRIGHT};
use super::raster::{self, IDENT, Mat, Stroke};
use super::{Canvas, Geo, canvas_of, draw, parse_font, stroke_outline};
use crate::binding::{iface, proto, str_arg, wrap};
use crate::encoding::dom_error;
use crate::net::unseal;
use crate::page;
use crate::reflect::def_data_accessor;

/// fillStyle・strokeStyle
#[derive(Clone, Copy)]
pub enum Style {
    Color([u8; 4]),
    /// CanvasGradient か CanvasPattern。中身は Objects にある
    Object(Value),
}

/// 描き方のうち、save() と restore() で出し入れするもの
#[derive(Clone)]
pub struct Look {
    pub m: Mat,
    pub fill: Style,
    pub stroke: Style,
    /// NUMBERS の順
    numbers: [f64; NUMBERS.len()],
    /// WORDS の順。値は、それぞれの候補の番号
    words: [u8; WORDS.len()],
    dash: Rc<[f64]>,
    shadow: [u8; 4],
    pub smooth: bool,
    /// TEXTS の順
    texts: [Rc<str>; TEXTS.len()],
    pub clip: Option<Rc<Vec<u8>>>,
}

type Number = (&'static str, f64, fn(f64) -> bool);
const NUMBERS: [Number; 7] = [
    ("globalAlpha", 1.0, |v| (0.0..=1.0).contains(&v)),
    ("lineWidth", 1.0, |v| v > 0.0),
    ("miterLimit", 10.0, |v| v > 0.0),
    ("lineDashOffset", 0.0, |_| true),
    ("shadowBlur", 0.0, |v| v >= 0.0),
    ("shadowOffsetX", 0.0, |_| true),
    ("shadowOffsetY", 0.0, |_| true),
];
const ALPHA: usize = 0;
const WIDTH: usize = 1;
const MITER: usize = 2;
const DASH_OFFSET: usize = 3;
const BLUR: usize = 4;
const SHADOW_X: usize = 5;
const SHADOW_Y: usize = 6;

/// 決まった語だけを取る属性（最初の値の番号つき）
const WORDS: [(&str, u8, &[&str]); 11] = [
    // 番号は paint::composite の演算
    (
        "globalCompositeOperation",
        0,
        &[
            "source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out", "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay",
            "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "clear",
        ],
    ),
    // 番号は raster::Stroke の cap と join
    ("lineCap", 0, &["butt", "round", "square"]),
    ("lineJoin", 0, &["miter", "round", "bevel"]),
    ("textAlign", 0, &["start", "end", "left", "right", "center"]),
    ("textBaseline", 3, &["top", "hanging", "middle", "alphabetic", "ideographic", "bottom"]),
    ("imageSmoothingQuality", 0, &["low", "medium", "high"]),
    ("direction", 2, &["ltr", "rtl", "inherit"]),
    ("fontKerning", 0, &["auto", "normal", "none"]),
    ("fontStretch", 4, &["ultra-condensed", "extra-condensed", "condensed", "semi-condensed", "normal", "semi-expanded", "expanded", "extra-expanded", "ultra-expanded"]),
    ("fontVariantCaps", 0, &["normal", "small-caps", "all-small-caps", "petite-caps", "all-petite-caps", "unicase", "titling-caps"]),
    ("textRendering", 0, &["auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision"]),
];
const OP: usize = 0;
const CAP: usize = 1;
const JOIN: usize = 2;
const ALIGN: usize = 3;
const BASELINE: usize = 4;

/// 文字列の属性と、書かれた値の検査（だめなら None）
const TEXTS: [(&str, &str, fn(&str) -> Option<String>); 5] = [
    ("font", "10px sans-serif", font_value),
    ("letterSpacing", "0px", spacing_value),
    ("wordSpacing", "0px", spacing_value),
    ("lang", "inherit", |v| Some(v.into())),
    ("filter", "none", filter_value),
];
const FONT: usize = 0;

impl Default for Look {
    fn default() -> Look {
        Look {
            m: IDENT,
            fill: Style::Color([0, 0, 0, 255]),
            stroke: Style::Color([0, 0, 0, 255]),
            numbers: NUMBERS.map(|n| n.1),
            words: WORDS.map(|w| w.1),
            dash: Rc::new([]),
            shadow: [0; 4],
            smooth: true,
            texts: TEXTS.map(|t| t.1.into()),
            clip: None,
        }
    }
}

impl Look {
    fn word(&self, i: usize) -> &'static str {
        WORDS[i].2[self.words[i] as usize]
    }

    pub fn op(&self) -> u8 {
        self.words[OP]
    }

    pub fn alpha(&self) -> f32 {
        self.numbers[ALPHA] as f32
    }

    /// 影の色（0〜1）、ぼかし、ずれ
    pub fn shadow(&self) -> ([f32; 4], f64, f64, f64) {
        (self.shadow.map(|v| f32::from(v) / 255.0), self.numbers[BLUR], self.numbers[SHADOW_X], self.numbers[SHADOW_Y])
    }

    pub fn font(&self) -> &str {
        &self.texts[FONT]
    }

    pub fn align(&self) -> &'static str {
        self.word(ALIGN)
    }

    pub fn baseline(&self) -> &'static str {
        self.word(BASELINE)
    }

    fn pen(&self) -> Stroke {
        Stroke { width: self.numbers[WIDTH], cap: self.words[CAP], join: self.words[JOIN], miter: self.numbers[MITER], offset: self.numbers[DASH_OFFSET], dash: self.dash.to_vec() }
    }

    // メモリに置くおよそのバイト数（クリップは除く）。save() したものと分け合っていても数える
    fn bytes(&self) -> usize {
        size_of::<Look>() + size_of_val(&*self.dash) + self.texts.iter().map(|t| t.len()).sum::<usize>()
    }

    pub(super) fn styles(&mut self) -> [&mut Style; 2] {
        [&mut self.fill, &mut self.stroke]
    }
}

// ---- 属性の値 ----

fn font_value(text: &str) -> Option<String> {
    const WORDS: [&str; 7] = ["normal", "italic", "oblique", "small-caps", "bold", "bolder", "lighter"];
    let weight = |w: &str| w.len() == 3 && w.ends_with("00") && matches!(w.as_bytes()[0], b'1'..=b'9');
    let mut words = text.split_whitespace().skip_while(|w| WORDS.contains(w) || weight(w));
    let size = words.next()?;
    let (px, line) = size.split_once('/').map_or((size, None), |(px, line)| (px, Some(line)));
    if !decimal(px.strip_suffix("px")?, false) || line == Some("") {
        return None;
    }
    words.next()?;
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        // 行の高さは使わない
        out.push_str(if core::ptr::eq(word, size) { px } else { word });
    }
    Some(out)
}

// 符号のない小数。tail は "1." の形を許すか
fn decimal(text: &str, tail: bool) -> bool {
    let (whole, frac) = text.split_once('.').map_or((text, None), |(whole, frac)| (whole, Some(frac)));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && frac.is_none_or(digits) && if frac.is_some_and(|f| !f.is_empty()) { true } else { !whole.is_empty() && (tail || frac.is_none()) }
}

fn spacing_value(text: &str) -> Option<String> {
    const UNITS: [&str; 12] = ["px", "em", "rem", "pt", "cm", "mm", "in", "pc", "ex", "ch", "vw", "vh"];
    if text == "0" {
        return Some("0px".into());
    }
    let number = text.strip_prefix('-').unwrap_or(text);
    UNITS.iter().filter_map(|unit| number.strip_suffix(unit)).any(|n| decimal(n, true)).then(|| text.into())
}

fn filter_value(text: &str) -> Option<String> {
    const FUNCTIONS: [&str; 11] = ["blur", "brightness", "contrast", "drop-shadow", "grayscale", "hue-rotate", "invert", "opacity", "saturate", "sepia", "url"];
    let text = text.trim();
    let mut rest = text;
    while text != "none" {
        let (name, tail) = rest.split_once('(')?;
        if !FUNCTIONS.contains(&name) {
            return None;
        }
        rest = tail.split_once(')')?.1.trim_start();
        if rest.is_empty() {
            break;
        }
    }
    Some(text.into())
}

fn color_text([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 {
        return format!("#{r:02x}{g:02x}{b:02x}");
    }
    let round = |scale: f64| libm::floor(f64::from(a) / 255.0 * scale + 0.5) / scale;
    let short = round(100.0);
    let alpha = if libm::floor(short * 255.0 + 0.5) == f64::from(a) { short } else { round(1000.0) };
    format!("rgba({r}, {g}, {b}, {alpha})")
}

// 色の文字列。currentcolor は canvas 要素の color（文書の外と、canvas のない所では黒）
fn color(vm: &mut Vm, text: &str, context: Option<Value>) -> R<Option<[u8; 4]>> {
    let parse = |text: &str| {
        engine::css::parse_color(text).map(|c| {
            let (r, g, b, a) = c.rgba();
            [r, g, b, a]
        })
    };
    // 図形ごとに同じ色を書くページが多い
    let slot = text.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) as usize % 8;
    let known = &page(vm).canvas.colors[slot];
    if known.0 == text && !text.is_empty() {
        return Ok(Some(known.1));
    }
    if let Some(color) = parse(text) {
        if text.len() <= 64 {
            page(vm).canvas.colors[slot] = (text.into(), color);
        }
        return Ok(Some(color));
    }
    if !text.trim().eq_ignore_ascii_case("currentcolor") {
        return Ok(None);
    }
    let black = Some([0, 0, 0, 255]);
    let Some(context) = context else { return Ok(black) };
    let node = page(vm).canvas.list[canvas_of(vm, context)?].node;
    if !page(vm).doc.is_connected(node) {
        return Ok(black);
    }
    let el = wrap(vm, node);
    let style = crate::style::get_computed_style(vm, Value::UNDEFINED, &[el])?;
    let key = vm.key_from_str("color");
    let value = vm.get(style, key, style)?;
    let value = vm.to_rust_string(value)?;
    Ok(parse(&value).or(black))
}

// ---- Path2D・CanvasGradient・CanvasPattern ----

pub enum Object {
    Path(Path),
    Gradient { kind: Kind, stops: Vec<Stop> },
    /// pixels は RGBA の Uint8Array か、それを seal したもの
    Pattern { pixels: Value, kind: Kind, m: Mat },
}

/// JS のオブジェクトの中身（弱い参照。オブジェクトが回収されたら捨てる）
pub struct Objects {
    map: BTreeMap<u32, Object>,
    protos: Option<Protos>,
    /// 経路と描き方が使っているおよそのバイト数。JS のヒープの外なので、増えたら GC を促す
    pub(super) held: usize,
    collect_at: usize,
}

#[derive(Clone, Copy)]
struct Protos {
    gradient: Value,
    pattern: Value,
    metrics: Value,
}

const COLLECT: usize = 16 << 20;
const LIMIT: usize = 64 << 20;

impl Default for Objects {
    fn default() -> Objects {
        Objects { map: BTreeMap::new(), protos: None, held: 0, collect_at: COLLECT }
    }
}

impl Objects {
    pub fn get(&self, v: Value) -> Option<&Object> {
        self.map.get(&v.0)
    }

    fn path(&mut self, v: Value) -> Option<&mut Path> {
        match self.map.get_mut(&v.0) {
            Some(Object::Path(path)) => Some(path),
            _ => None,
        }
    }

    pub fn trace(&self, gc: &Gc, out: &mut Vec<Value>) {
        for (&object, content) in &self.map {
            if let Object::Pattern { pixels, .. } = content {
                if gc.is_marked(Value(object)) && !gc.is_marked(*pixels) {
                    out.push(*pixels);
                }
            }
        }
    }

    /// canvases は、canvas が持つ経路と描き方のバイト数
    pub fn sweep(&mut self, gc: &Gc, canvases: usize) {
        self.map.retain(|&object, _| gc.is_marked(Value(object)));
        let objects: usize = self
            .map
            .values()
            .map(|o| match o {
                Object::Path(path) => path_bytes(path),
                Object::Gradient { stops, .. } => OBJECT + size_of_val(&**stops),
                Object::Pattern { .. } => OBJECT,
            })
            .sum();
        self.held = canvases + objects;
        self.collect_at = (self.held * 2).clamp(COLLECT, LIMIT);
    }

    fn free(&mut self, bytes: usize) {
        self.held = self.held.saturating_sub(bytes);
    }
}

const OBJECT: usize = size_of::<Object>();

fn path_bytes(path: &Path) -> usize {
    OBJECT + path.cmds.len() * size_of::<f64>()
}

/// canvas が JS のヒープの外に持つバイト数（画素とクリップは除く）
pub fn held(c: &Canvas) -> usize {
    path_bytes(&c.path) + c.look.bytes() + c.stack.iter().map(Look::bytes).sum::<usize>()
}

// これから bytes だけ増やす
fn hold(vm: &mut Vm, bytes: usize) -> R<()> {
    let objects = &mut page(vm).canvas.objects;
    if objects.held + bytes > objects.collect_at {
        vm.gc();
        if page(vm).canvas.objects.held + bytes > LIMIT {
            return Err(vm.range_error("Out of memory"));
        }
    }
    page(vm).canvas.objects.held += bytes;
    Ok(())
}

fn new_object(vm: &mut Vm, pick: fn(Protos) -> Value, content: Object) -> R<Value> {
    hold(vm, OBJECT)?;
    let Some(protos) = page(vm).canvas.objects.protos else { return Err(vm.type_error("Illegal invocation")) };
    let object = vm.new_plain_with(pick(protos), 0);
    page(vm).canvas.objects.map.insert(object.0, content);
    Ok(object)
}

/// style の塗り。描けないとき（変形が潰れているときなど）は None。2 つめは別のサイトの画像か
pub fn paint_of(vm: &Vm, look: &Look, style: Style) -> Option<(Paint<'static>, bool)> {
    let object = match style {
        Style::Color([r, g, b, a]) => return Some((Paint::solid([r, g, b, a].map(|v| f32::from(v) / 255.0)), false)),
        Style::Object(v) => page(vm).canvas.objects.get(v)?,
    };
    match object {
        Object::Path(_) => None,
        Object::Gradient { kind, stops } => Some((Paint { kind: *kind, inv: raster::invert(&look.m)?, stops, pixels: &[] }, false)),
        Object::Pattern { pixels, kind, m } => {
            let inv = raster::invert(&raster::concat(&look.m, m))?;
            let (pixels, sealed) = unseal(vm, *pixels)?;
            let mut kind = *kind;
            if let Kind::Pattern { smooth, .. } = &mut kind {
                *smooth = look.smooth;
            }
            Paint::image(kind, inv, pixels).map(|paint| (paint, sealed))
        }
    }
}

// ---- 引数 ----

fn need(vm: &mut Vm, args: &[Value], n: usize, what: &str, iface: &str) -> R<()> {
    if args.len() >= n {
        return Ok(());
    }
    let s = if n > 1 { "s" } else { "" };
    Err(vm.type_error(&format!("Failed to execute '{what}' on '{iface}': {n} argument{s} required, but only {} present.", args.len())))
}

fn number(vm: &mut Vm, v: Value) -> R<f64> {
    if vm.is_number(v) { Ok(vm.num(v)) } else { vm.to_number(v) }
}

fn numbers<const N: usize>(vm: &mut Vm, args: &[Value]) -> R<[f64; N]> {
    let mut out = [0.0; N];
    for (i, out) in out.iter_mut().enumerate() {
        *out = number(vm, arg(args, i))?;
    }
    Ok(out)
}

fn finite(v: &[f64]) -> bool {
    v.iter().all(|v| v.is_finite())
}

fn context(vm: &mut Vm, this: Value) -> R<&'static mut Canvas> {
    let index = canvas_of(vm, this)?;
    Ok(&mut page(vm).canvas.list[index])
}

const CONTEXT: &str = "CanvasRenderingContext2D";

// context のメソッドの、全部が数の引数
fn args_of<const N: usize>(vm: &mut Vm, this: Value, args: &[Value], what: &str) -> R<[f64; N]> {
    canvas_of(vm, this)?;
    need(vm, args, N, what, CONTEXT)?;
    numbers(vm, args)
}

fn rule_of(vm: &mut Vm, v: Value, what: &str) -> R<bool> {
    if v == Value::UNDEFINED {
        return Ok(false);
    }
    let rule = vm.to_rust_string(v)?;
    match rule.as_str() {
        "nonzero" => Ok(false),
        "evenodd" => Ok(true),
        _ => Err(vm.type_error(&format!("Failed to execute '{what}' on '{CONTEXT}': The provided value '{rule}' is not a valid enum value of type CanvasFillRule."))),
    }
}

// DOMMatrix2DInit
fn matrix_of(vm: &mut Vm, init: Value) -> R<Mat> {
    if init.is_nullish() {
        return Ok(IDENT);
    }
    if !vm.heap_is_object(init) {
        return Err(vm.type_error("The provided value is not of type 'DOMMatrix2DInit'."));
    }
    let mut m = IDENT;
    for (out, names) in m.iter_mut().zip([["a", "m11"], ["b", "m12"], ["c", "m21"], ["d", "m22"], ["e", "m41"], ["f", "m42"]]) {
        let mut found = [None; 2];
        for (found, name) in found.iter_mut().zip(names) {
            let key = vm.key_from_str(name);
            let v = vm.get(init, key, init)?;
            if v != Value::UNDEFINED {
                *found = Some(number(vm, v)?);
            }
        }
        if let [Some(a), Some(b)] = found {
            // 0 と -0 は別の値、NaN どうしは同じ値
            if a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()) {
                return Err(vm.type_error(&format!("The {} and {} members must be equal.", names[0], names[1])));
            }
        }
        *out = found[0].or(found[1]).unwrap_or(*out);
    }
    if finite(&m) { Ok(m) } else { Err(vm.type_error("The matrix contains a non-finite value.")) }
}

// ---- 経路のメソッド（context と Path2D で共通） ----

trait Target {
    const NAME: &'static str;
    /// 経路と、足す点に掛ける変形
    fn path(vm: &mut Vm, this: Value) -> R<(&'static mut Path, Mat)>;
}

struct OfContext;
struct OfPath;

impl Target for OfContext {
    const NAME: &'static str = CONTEXT;
    fn path(vm: &mut Vm, this: Value) -> R<(&'static mut Path, Mat)> {
        let c = context(vm, this)?;
        Ok((&mut c.path, c.look.m))
    }
}

impl Target for OfPath {
    const NAME: &'static str = "Path2D";
    fn path(vm: &mut Vm, this: Value) -> R<(&'static mut Path, Mat)> {
        match page(vm).canvas.objects.path(this) {
            Some(path) => Ok((path, IDENT)),
            None => Err(vm.type_error("Illegal invocation")),
        }
    }
}

// 引数を数にして、全部が有限なら f で経路に足す
fn extend<T: Target, const N: usize>(vm: &mut Vm, this: Value, args: &[Value], what: &str, f: fn(&mut Path, &Mat, [f64; N])) -> R<Value> {
    T::path(vm, this)?;
    need(vm, args, N, what, T::NAME)?;
    let v = numbers::<N>(vm, args)?;
    if finite(&v) {
        append::<T>(vm, this, |path, m| f(path, m, v))?;
    }
    Ok(Value::UNDEFINED)
}

fn append<T: Target>(vm: &mut Vm, this: Value, f: impl FnOnce(&mut Path, &Mat)) -> R<()> {
    // いちばん長い角丸の四角でも、これより短い
    const MOST: usize = 64 * size_of::<f64>();
    hold(vm, MOST)?;
    let (path, m) = T::path(vm, this)?;
    let before = path.cmds.len();
    f(path, &m);
    let grown = (path.cmds.len() - before) * size_of::<f64>();
    page(vm).canvas.objects.free(MOST.saturating_sub(grown));
    Ok(())
}

fn move_to<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    extend::<T, 2>(vm, this, args, "moveTo", |path, m, [x, y]| path.move_to(m, x, y))
}

fn line_to<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    extend::<T, 2>(vm, this, args, "lineTo", |path, m, [x, y]| path.line_to(m, x, y))
}

fn close_path<T: Target>(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    append::<T>(vm, this, |path, _| path.close())?;
    Ok(Value::UNDEFINED)
}

fn quadratic_curve_to<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    extend::<T, 4>(vm, this, args, "quadraticCurveTo", Path::quad_to)
}

fn bezier_curve_to<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    extend::<T, 6>(vm, this, args, "bezierCurveTo", Path::cubic_to)
}

fn rect<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    extend::<T, 4>(vm, this, args, "rect", Path::rect)
}

fn negative_radius(vm: &mut Vm, what: &str, iface: &str, r: f64) -> Value {
    dom_error(vm, &format!("Failed to execute '{what}' on '{iface}': The radius provided ({r}) is negative."), "IndexSizeError")
}

fn arc_to<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    T::path(vm, this)?;
    need(vm, args, 5, "arcTo", T::NAME)?;
    let v = numbers::<5>(vm, args)?;
    if finite(&v) {
        if v[4] < 0.0 {
            return Err(negative_radius(vm, "arcTo", T::NAME, v[4]));
        }
        append::<T>(vm, this, |path, m| path.arc_to(m, v))?;
    }
    Ok(Value::UNDEFINED)
}

fn arc<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    T::path(vm, this)?;
    need(vm, args, 5, "arc", T::NAME)?;
    let [x, y, r, from, to] = numbers(vm, args)?;
    ellipse_arc::<T>(vm, this, "arc", [x, y, r, r, 0.0, from, to], arg(args, 5))
}

fn ellipse<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    T::path(vm, this)?;
    need(vm, args, 7, "ellipse", T::NAME)?;
    let v = numbers(vm, args)?;
    ellipse_arc::<T>(vm, this, "ellipse", v, arg(args, 7))
}

fn ellipse_arc<T: Target>(vm: &mut Vm, this: Value, what: &str, v: [f64; 7], ccw: Value) -> R<Value> {
    let [x, y, rx, ry, rotation, from, to] = v;
    let ccw = vm.to_boolean(ccw);
    if finite(&v) {
        if rx < 0.0 || ry < 0.0 {
            return Err(negative_radius(vm, what, T::NAME, if rx < 0.0 { rx } else { ry }));
        }
        let rotation = if rotation == 0.0 { UPRIGHT } else { (libm::sin(rotation), libm::cos(rotation)) };
        append::<T>(vm, this, |path, m| path.arc(m, &Arc { center: (x, y), radius: (rx, ry), rotation, from, to, ccw }))?;
    }
    Ok(Value::UNDEFINED)
}

fn round_rect<T: Target>(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    T::path(vm, this)?;
    need(vm, args, 4, "roundRect", T::NAME)?;
    let v = numbers::<4>(vm, args)?;
    if finite(&v) {
        if let Some(radii) = radii_of(vm, arg(args, 4))? {
            append::<T>(vm, this, |path, m| path.round_rect(m, v, radii))?;
        }
    }
    Ok(Value::UNDEFINED)
}

// 角丸の半径 → 左上・右上・右下・左下。有限でないものがあれば None
fn radii_of(vm: &mut Vm, radii: Value) -> R<Option<[(f64, f64); 4]>> {
    if radii == Value::UNDEFINED {
        return Ok(Some([(0.0, 0.0); 4]));
    }
    let base = vm.roots.len();
    let r = read_radii(vm, radii);
    vm.roots.truncate(base);
    let radii = r?;
    if radii.iter().any(|r| !finite(&[r.0, r.1])) {
        return Ok(None);
    }
    if radii.iter().any(|r| r.0 < 0.0 || r.1 < 0.0) {
        return Err(vm.range_error("radii must be non-negative"));
    }
    Ok(Some(match radii[..] {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return Err(vm.range_error("radii must have 1 to 4 elements")),
    }))
}

fn read_radii(vm: &mut Vm, radii: Value) -> R<Vec<(f64, f64)>> {
    let list = sequence(vm, radii)?.unwrap_or_else(|| alloc::vec![radii]);
    vm.roots.extend_from_slice(&list);
    let mut out = Vec::new();
    for v in list.into_iter().take(5) {
        out.push(if vm.heap_is_object(v) {
            let mut point = [0.0; 2];
            for (out, name) in point.iter_mut().zip(["x", "y"]) {
                let key = vm.key_from_str(name);
                let n = vm.get(v, key, v)?;
                if n != Value::UNDEFINED {
                    *out = number(vm, n)?;
                }
            }
            (point[0], point[1])
        } else {
            let r = number(vm, v)?;
            (r, r)
        });
    }
    Ok(out)
}

// 反復できるオブジェクトの中身（呼び出し側は結果を roots に積む）
fn sequence(vm: &mut Vm, v: Value) -> R<Option<Vec<Value>>> {
    if !vm.heap_is_object(v) {
        return Ok(None);
    }
    if vm.is_array(v) && vm.array_iteration_is_pristine(v) {
        return Ok(Some(vm.array_values(v)));
    }
    let key = vm.atoms.sym_iterator;
    let method = vm.get(v, key, v)?;
    if !vm.is_callable(method) {
        return Ok(None);
    }
    iterable_to_list_with(vm, v, method).map(Some)
}

// ---- 状態 ----

fn save(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let bytes = context(vm, this)?.look.bytes();
    hold(vm, bytes)?;
    let c = context(vm, this)?;
    c.stack.push(c.look.clone());
    Ok(Value::UNDEFINED)
}

fn restore(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let c = context(vm, this)?;
    if let Some(look) = c.stack.pop() {
        page(vm).canvas.objects.free(c.look.bytes());
        c.look = look;
    }
    Ok(Value::UNDEFINED)
}

fn reset(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let c = context(vm, this)?;
    *c = Canvas::new(c.node, c.ctx, c.width, c.height);
    Ok(Value::UNDEFINED)
}

fn number_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    let v = context(vm, this)?.look.numbers[i];
    Ok(vm.number(v))
}

fn number_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    canvas_of(vm, this)?;
    let v = number(vm, arg(args, 0))?;
    if v.is_finite() && NUMBERS[i].2(v) {
        context(vm, this)?.look.numbers[i] = v;
    }
    Ok(Value::UNDEFINED)
}

fn word_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    let word = context(vm, this)?.look.word(i);
    Ok(vm.intern_str(word))
}

fn word_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    canvas_of(vm, this)?;
    let word = str_arg(vm, args, 0)?;
    if let Some(word) = WORDS[i].2.iter().position(|w| *w == word) {
        context(vm, this)?.look.words[i] = word as u8;
    }
    Ok(Value::UNDEFINED)
}

fn text_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    let text = context(vm, this)?.look.texts[i].clone();
    Ok(vm.new_str(&text))
}

fn text_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    canvas_of(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    let old = context(vm, this)?.look.texts[i].clone();
    if *old != *text {
        if let Some(text) = TEXTS[i].2(&text) {
            hold(vm, text.len())?;
            context(vm, this)?.look.texts[i] = text.into();
            page(vm).canvas.objects.free(old.len());
        }
    }
    Ok(Value::UNDEFINED)
}

fn style_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    match *context(vm, this)?.look.styles()[i] {
        Style::Color(c) => Ok(vm.new_str(&color_text(c))),
        Style::Object(v) => Ok(v),
    }
}

fn style_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    canvas_of(vm, this)?;
    let v = arg(args, 0);
    let style = match page(vm).canvas.objects.get(v) {
        Some(Object::Gradient { .. } | Object::Pattern { .. }) => Style::Object(v),
        _ => {
            let text = str_arg(vm, args, 0)?;
            match color(vm, &text, Some(this))? {
                Some(c) => Style::Color(c),
                None => return Ok(Value::UNDEFINED),
            }
        }
    };
    *context(vm, this)?.look.styles()[i] = style;
    Ok(Value::UNDEFINED)
}

fn shadow_color(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let text = color_text(context(vm, this)?.look.shadow);
    Ok(vm.new_str(&text))
}

fn set_shadow_color(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    if let Some(c) = color(vm, &text, Some(this))? {
        context(vm, this)?.look.shadow = c;
    }
    Ok(Value::UNDEFINED)
}

fn smoothing(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    Ok(Value::bool(context(vm, this)?.look.smooth))
}

fn set_smoothing(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let on = vm.to_boolean(arg(args, 0));
    context(vm, this)?.look.smooth = on;
    Ok(Value::UNDEFINED)
}

fn set_line_dash(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    need(vm, args, 1, "setLineDash", CONTEXT)?;
    let Some(list) = sequence(vm, arg(args, 0))? else {
        return Err(vm.type_error("Failed to execute 'setLineDash' on 'CanvasRenderingContext2D': The provided value cannot be converted to a sequence."));
    };
    let base = vm.roots.len();
    vm.roots.extend_from_slice(&list);
    let r = list.into_iter().map(|v| number(vm, v)).collect::<R<Vec<f64>>>();
    vm.roots.truncate(base);
    let mut dash = r?;
    if dash.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Ok(Value::UNDEFINED);
    }
    if dash.len() % 2 == 1 {
        dash.extend_from_within(..);
    }
    if dash.iter().all(|v| *v == 0.0) {
        dash.clear();
    }
    hold(vm, size_of_val(&*dash))?;
    let old = core::mem::replace(&mut context(vm, this)?.look.dash, dash.into());
    page(vm).canvas.objects.free(size_of_val(&*old));
    Ok(Value::UNDEFINED)
}

fn get_line_dash(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let dash = context(vm, this)?.look.dash.clone();
    Ok(number_list(vm, &dash))
}

fn number_list(vm: &mut Vm, list: &[f64]) -> Value {
    let out = vm.new_array(0);
    vm.roots.push(out);
    for &v in list {
        let v = vm.number(v);
        vm.array_push(out, v);
    }
    vm.roots.pop();
    out
}

// ---- 変形 ----

// 今の変形の右から m を掛ける
fn multiply(vm: &mut Vm, this: Value, m: &Mat) -> R<Value> {
    let look = &mut context(vm, this)?.look;
    look.m = raster::concat(&look.m, m);
    Ok(Value::UNDEFINED)
}

fn scale(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v @ [x, y] = args_of(vm, this, args, "scale")?;
    if finite(&v) { multiply(vm, this, &[x, 0.0, 0.0, y, 0.0, 0.0]) } else { Ok(Value::UNDEFINED) }
}

fn rotate(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let [angle] = args_of(vm, this, args, "rotate")?;
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    if angle.is_finite() { multiply(vm, this, &[c, s, -s, c, 0.0, 0.0]) } else { Ok(Value::UNDEFINED) }
}

fn translate(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v @ [x, y] = args_of(vm, this, args, "translate")?;
    if finite(&v) { multiply(vm, this, &[1.0, 0.0, 0.0, 1.0, x, y]) } else { Ok(Value::UNDEFINED) }
}

fn transform(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = args_of(vm, this, args, "transform")?;
    if finite(&m) { multiply(vm, this, &m) } else { Ok(Value::UNDEFINED) }
}

fn set_transform(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = if args.len() >= 2 {
        args_of(vm, this, args, "setTransform")?
    } else {
        canvas_of(vm, this)?;
        matrix_of(vm, arg(args, 0))?
    };
    if finite(&m) {
        context(vm, this)?.look.m = m;
    }
    Ok(Value::UNDEFINED)
}

fn reset_transform(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    context(vm, this)?.look.m = IDENT;
    Ok(Value::UNDEFINED)
}

/// ctx → [a, b, c, d, e, f]
pub fn cv_matrix(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let m = context(vm, arg(args, 0))?.look.m;
    Ok(number_list(vm, &m))
}

// ---- 塗り ----

/// 今の描き方で geo を塗る
pub fn fill_geo(vm: &mut Vm, index: usize, geo: &Geo, style: Style) {
    let c = &mut page(vm).canvas.list[index];
    if let Some((paint, sealed)) = paint_of(vm, &c.look, style) {
        c.tainted |= sealed;
        draw(c, geo, &paint);
    }
}

fn fill_path(vm: &mut Vm, index: usize, cmds: &[f64], m: &Mat, evenodd: bool) {
    let style = page(vm).canvas.list[index].look.fill;
    fill_geo(vm, index, &Geo::Subs(raster::flatten(cmds, m, 0.05), evenodd), style);
}

fn stroke_path(vm: &mut Vm, index: usize, cmds: &[f64]) {
    let look = &page(vm).canvas.list[index].look;
    if let Some(subs) = stroke_outline(cmds, &look.m, &look.pen()) {
        fill_geo(vm, index, &Geo::Subs(subs, false), look.stroke);
    }
}

fn rect_cmds(m: &Mat, v: [f64; 4]) -> Vec<f64> {
    let mut path = Path::default();
    path.rect(m, v);
    // 終わりに足した次の部分経路の始点は、線に写るので除く
    path.cmds.truncate(13);
    path.cmds
}

fn fill_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v: [f64; 4] = args_of(vm, this, args, "fillRect")?;
    if finite(&v) && v[2] != 0.0 && v[3] != 0.0 {
        let index = canvas_of(vm, this)?;
        let cmds = rect_cmds(&page(vm).canvas.list[index].look.m, v);
        fill_path(vm, index, &cmds, &IDENT, false);
    }
    Ok(Value::UNDEFINED)
}

fn stroke_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v: [f64; 4] = args_of(vm, this, args, "strokeRect")?;
    if finite(&v) && (v[2] != 0.0 || v[3] != 0.0) {
        let index = canvas_of(vm, this)?;
        let cmds = rect_cmds(&page(vm).canvas.list[index].look.m, v);
        stroke_path(vm, index, &cmds);
    }
    Ok(Value::UNDEFINED)
}

fn clear_rect(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v: [f64; 4] = args_of(vm, this, args, "clearRect")?;
    if finite(&v) && v[2] != 0.0 && v[3] != 0.0 {
        let c = context(vm, this)?;
        super::clear(c, &rect_cmds(&c.look.m, v));
    }
    Ok(Value::UNDEFINED)
}

/// drawImage の続き。pixels は RGBA か seal したもの
// ctx, pixels, w, h, sx, sy, sw, sh, dx, dy, dw, dh
pub fn cv_image(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let v: [f64; 10] = numbers(vm, args.get(2..).unwrap_or_default())?;
    let [w, h, sx, sy, sw, sh, dx, dy, dw, dh] = v;
    if !finite(&v) || [sw, sh, dw, dh].contains(&0.0) {
        return Ok(Value::UNDEFINED);
    }
    // 元の矩形を画像の中に収め、先の矩形も同じ割合で縮める
    let (kx, ky) = (dw / sw, dh / sh);
    let (left, right) = (sx.min(sx + sw).max(0.0), sx.max(sx + sw).min(w));
    let (top, bottom) = (sy.min(sy + sh).max(0.0), sy.max(sy + sh).min(h));
    if left >= right || top >= bottom {
        return Ok(Value::UNDEFINED);
    }
    let (x0, x1) = (dx + (left - sx) * kx, dx + (right - sx) * kx);
    let (y0, y1) = (dy + (top - sy) * ky, dy + (bottom - sy) * ky);
    let c = context(vm, arg(args, 0))?;
    let Some(inv) = raster::invert(&raster::concat(&c.look.m, &[kx, 0.0, 0.0, ky, dx - sx * kx, dy - sy * ky])) else { return Ok(Value::UNDEFINED) };
    let Some((pixels, sealed)) = unseal(vm, arg(args, 1)) else { return Ok(Value::UNDEFINED) };
    let kind = Kind::Pattern { w: w as usize, h: h as usize, repeat_x: false, repeat_y: false, smooth: c.look.smooth, clamp: true };
    if let Some(paint) = Paint::image(kind, inv, pixels) {
        c.tainted |= sealed;
        let cmds = rect_cmds(&c.look.m, [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()]);
        draw(c, &Geo::Subs(raster::flatten(&cmds, &IDENT, 0.05), false), &paint);
    }
    Ok(Value::UNDEFINED)
}

fn begin_path(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let c = context(vm, this)?;
    page(vm).canvas.objects.free(path_bytes(&c.path) - OBJECT);
    c.path.clear();
    Ok(Value::UNDEFINED)
}

// 最初の引数が Path2D なら、画面の座標にしたその経路と残りの引数。でなければ今の経路と全部の引数
fn path_arg<'a>(vm: &Vm, index: usize, args: &'a [Value]) -> (Cow<'static, [f64]>, &'a [Value]) {
    let state = &mut page(vm).canvas;
    let c = &state.list[index];
    match state.objects.path(arg(args, 0)) {
        Some(path) => (Cow::Owned(path.moved(&c.look.m)), &args[1..]),
        None => (Cow::Borrowed(&c.path.cmds), args),
    }
}

fn is_path(vm: &Vm, v: Value) -> bool {
    page(vm).canvas.objects.path(v).is_some()
}

fn fill(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    let rule = arg(args, usize::from(is_path(vm, arg(args, 0))));
    let evenodd = rule_of(vm, rule, "fill")?;
    let index = canvas_of(vm, this)?;
    let (cmds, _) = path_arg(vm, index, args);
    fill_path(vm, index, &cmds, &IDENT, evenodd);
    Ok(Value::UNDEFINED)
}

fn stroke(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let index = canvas_of(vm, this)?;
    let (cmds, rest) = path_arg(vm, index, args);
    if rest.len() == args.len() && arg(args, 0) != Value::UNDEFINED {
        return Err(vm.type_error("Failed to execute 'stroke' on 'CanvasRenderingContext2D': parameter 1 is not of type 'Path2D'."));
    }
    stroke_path(vm, index, &cmds);
    Ok(Value::UNDEFINED)
}

fn clip(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    let rule = arg(args, usize::from(is_path(vm, arg(args, 0))));
    let evenodd = rule_of(vm, rule, "clip")?;
    let index = canvas_of(vm, this)?;
    let (cmds, _) = path_arg(vm, index, args);
    let subs = raster::flatten(&cmds, &IDENT, 0.05);
    super::clip(&mut page(vm).canvas.list[index], &subs, evenodd);
    Ok(Value::UNDEFINED)
}

fn is_point_in_path(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    let skip = usize::from(is_path(vm, arg(args, 0)));
    need(vm, args, 2 + skip, "isPointInPath", CONTEXT)?;
    let [x, y] = numbers(vm, &args[skip..])?;
    let evenodd = rule_of(vm, arg(args, 2 + skip), "isPointInPath")?;
    let index = canvas_of(vm, this)?;
    let (cmds, _) = path_arg(vm, index, args);
    Ok(Value::bool(finite(&[x, y]) && raster::contains(&raster::flatten(&cmds, &IDENT, 0.05), evenodd, x, y)))
}

fn is_point_in_stroke(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    let skip = usize::from(is_path(vm, arg(args, 0)));
    need(vm, args, 2 + skip, "isPointInStroke", CONTEXT)?;
    let [x, y] = numbers(vm, &args[skip..])?;
    let index = canvas_of(vm, this)?;
    let (cmds, _) = path_arg(vm, index, args);
    let look = &page(vm).canvas.list[index].look;
    Ok(Value::bool(finite(&[x, y]) && stroke_outline(&cmds, &look.m, &look.pen()).is_some_and(|subs| raster::contains(&subs, false, x, y))))
}

// ---- グラデーションとパターン ----

fn gradient<const N: usize>(vm: &mut Vm, this: Value, args: &[Value], what: &str, make: fn([f64; N]) -> Kind) -> R<Value> {
    let v = args_of(vm, this, args, what)?;
    if !finite(&v) {
        return Err(vm.type_error(&format!("Failed to execute '{what}' on '{CONTEXT}': The provided double value is non-finite.")));
    }
    let kind = make(v);
    if matches!(kind, Kind::Radial(v) if v[2] < 0.0 || v[5] < 0.0) {
        return Err(dom_error(vm, "Failed to execute 'createRadialGradient' on 'CanvasRenderingContext2D': The radius provided is negative.", "IndexSizeError"));
    }
    new_object(vm, |p| p.gradient, Object::Gradient { kind, stops: Vec::new() })
}

fn create_linear_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gradient(vm, this, args, "createLinearGradient", Kind::Linear)
}

fn create_radial_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gradient(vm, this, args, "createRadialGradient", Kind::Radial)
}

fn create_conic_gradient(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gradient(vm, this, args, "createConicGradient", |[angle, x, y]| Kind::Conic(angle, x, y))
}

fn stops_of(vm: &mut Vm, this: Value) -> R<&'static mut Vec<Stop>> {
    match page(vm).canvas.objects.map.get_mut(&this.0) {
        Some(Object::Gradient { stops, .. }) => Ok(stops),
        _ => Err(vm.type_error("Illegal invocation")),
    }
}

fn add_color_stop(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stops_of(vm, this)?;
    need(vm, args, 2, "addColorStop", "CanvasGradient")?;
    let at = number(vm, arg(args, 0))?;
    let text = str_arg(vm, args, 1)?;
    if !at.is_finite() {
        return Err(vm.type_error("Failed to execute 'addColorStop' on 'CanvasGradient': The provided double value is non-finite."));
    }
    if !(0.0..=1.0).contains(&at) {
        return Err(dom_error(vm, &format!("Failed to execute 'addColorStop' on 'CanvasGradient': The provided value ({at}) is outside the range (0.0, 1.0)."), "IndexSizeError"));
    }
    let Some(color) = color(vm, &text, None)? else {
        return Err(dom_error(vm, &format!("Failed to execute 'addColorStop' on 'CanvasGradient': The value provided ('{text}') could not be parsed as a color."), "SyntaxError"));
    };
    hold(vm, size_of::<Stop>())?;
    let stops = stops_of(vm, this)?;
    let at = at as f32;
    let place = stops.partition_point(|s| s.at <= at);
    stops.insert(place, Stop { at, rgba: color.map(|v| f32::from(v) / 255.0) });
    Ok(Value::UNDEFINED)
}

/// pixels（RGBA か seal したもの）, w, h, 横に繰り返すか, 縦に繰り返すか → CanvasPattern
pub fn cv_pattern(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let [w, h] = numbers(vm, args.get(1..).unwrap_or_default())?;
    let kind = Kind::Pattern { w: w as usize, h: h as usize, repeat_x: vm.to_boolean(arg(args, 3)), repeat_y: vm.to_boolean(arg(args, 4)), smooth: true, clamp: false };
    new_object(vm, |p| p.pattern, Object::Pattern { pixels: arg(args, 0), kind, m: IDENT })
}

fn pattern_set_transform(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let is_pattern = |vm: &Vm| matches!(page(vm).canvas.objects.get(this), Some(Object::Pattern { .. }));
    if !is_pattern(vm) {
        return Err(vm.type_error("Illegal invocation"));
    }
    let matrix = matrix_of(vm, arg(args, 0))?;
    if let Some(Object::Pattern { m, .. }) = page(vm).canvas.objects.map.get_mut(&this.0) {
        *m = matrix;
    }
    Ok(Value::UNDEFINED)
}

// ---- Path2D ----

// 残りの量に収まらなければ None
fn parse_path(vm: &Vm, text: &str) -> Option<Path> {
    let left = LIMIT.saturating_sub(page(vm).canvas.objects.held + OBJECT);
    Path::parse(text, left / size_of::<f64>())
}

/// Path2D のコンストラクタの続き。this, Path2D か SVG のパス文字列か undefined
pub fn cv_path(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let (this, from) = (arg(args, 0), arg(args, 1));
    let path = if from == Value::UNDEFINED {
        hold(vm, OBJECT)?;
        Path::default()
    } else if let Some(path) = page(vm).canvas.objects.path(from) {
        let bytes = path_bytes(path);
        hold(vm, bytes)?;
        // hold の GC で中身の置き場所が動くことがあるので、取り直す
        OfPath::path(vm, from)?.0.clone()
    } else {
        let text = str_arg(vm, args, 1)?;
        let path = match parse_path(vm, &text) {
            Some(path) => path,
            None => {
                vm.gc();
                match parse_path(vm, &text) {
                    Some(path) => path,
                    None => return Err(vm.range_error("Out of memory")),
                }
            }
        };
        hold(vm, path_bytes(&path))?;
        path
    };
    page(vm).canvas.objects.map.insert(this.0, Object::Path(path));
    Ok(Value::UNDEFINED)
}

fn add_path(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    OfPath::path(vm, this)?;
    need(vm, args, 1, "addPath", "Path2D")?;
    if !is_path(vm, arg(args, 0)) {
        return Err(vm.type_error("Failed to execute 'addPath' on 'Path2D': parameter 1 is not of type 'Path2D'."));
    }
    let m = matrix_of(vm, arg(args, 1))?;
    // 自分自身を足すこともある
    let other = OfPath::path(vm, arg(args, 0))?.0.clone();
    hold(vm, other.cmds.len() * size_of::<f64>())?;
    OfPath::path(vm, this)?.0.add(&other, &m);
    Ok(Value::UNDEFINED)
}

// ---- 文字 ----

fn fill_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    need(vm, args, 3, "fillText", CONTEXT)?;
    let text = str_arg(vm, args, 0)?.replace(['\t', '\n', '\x0C', '\r'], " ");
    let [x, y] = numbers(vm, &args[1..])?;
    if arg(args, 3) != Value::UNDEFINED {
        let width = number(vm, arg(args, 3))?;
        if width.is_nan() || width <= 0.0 {
            return Ok(Value::UNDEFINED);
        }
    }
    let index = canvas_of(vm, this)?;
    if finite(&[x, y]) && !text.is_empty() {
        super::draw_text(vm, index, &text, x, y);
    }
    Ok(Value::UNDEFINED)
}

fn stroke_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    need(vm, args, 3, "strokeText", CONTEXT)?;
    Ok(Value::UNDEFINED)
}

const TAG_METRICS: i32 = 45;
/// TextMetrics の固定フィールド: TAG_METRICS、幅、揃えの点から左、揃えの線から基線、基線から上、基線から下、字の大きさ
const METRICS_FIELDS: u32 = 7;

fn measure_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, this)?;
    need(vm, args, 1, "measureText", CONTEXT)?;
    let text = str_arg(vm, args, 0)?;
    let look = &context(vm, this)?.look;
    let (width, up, down) = page(vm).embedder.text_metrics(look.font(), &text);
    let size = parse_font(look.font()).map_or(10.0, |f| f.2);
    let left = match look.align() {
        "center" => width / 2.0,
        "right" | "end" => width,
        _ => 0.0,
    };
    let base = match look.baseline() {
        "top" => -up,
        "hanging" => -up * 0.8,
        "middle" => (down - up) / 2.0,
        "bottom" | "ideographic" => down,
        _ => 0.0,
    };
    let Some(protos) = page(vm).canvas.objects.protos else { return Err(vm.type_error("Illegal invocation")) };
    let shape = vm.fixed_host_shape(protos.metrics, METRICS_FIELDS, 0);
    let out = vm.new_object(shape);
    let tag = vm.host_value(TAG_METRICS);
    vm.set_fixed(out, 0, tag);
    for (i, v) in (1..).zip([width, left, base, up, down, size]) {
        let v = vm.number(v);
        vm.set_fixed(out, i, v);
    }
    Ok(out)
}

const METRICS: [(&str, fn([f64; 6]) -> f64); 12] = [
    ("width", |[width, ..]| width),
    ("actualBoundingBoxLeft", |[_, left, ..]| left),
    ("actualBoundingBoxRight", |[width, left, ..]| width - left),
    ("fontBoundingBoxAscent", |[_, _, base, up, ..]| up - base),
    ("fontBoundingBoxDescent", |[_, _, base, _, down, _]| down + base),
    ("actualBoundingBoxAscent", |[_, _, base, up, ..]| up - base),
    ("actualBoundingBoxDescent", |[_, _, base, _, down, _]| down + base),
    ("emHeightAscent", |[_, _, base, .., size]| size * 0.8 - base),
    ("emHeightDescent", |[_, _, base, .., size]| size * 0.2 + base),
    ("hangingBaseline", |[_, _, base, up, ..]| up * 0.8 - base),
    ("alphabeticBaseline", |[_, _, base, ..]| 0.0 - base),
    ("ideographicBaseline", |[_, _, base, _, down, _]| -down - base),
];

fn metric(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let i = data(vm).as_smi() as usize;
    if !vm.heap_is_object(this) || vm.obj_kind(this) != ObjKind::Host || vm.fixed(this, 0) != vm.host_value(TAG_METRICS) {
        return Err(vm.type_error("Illegal invocation"));
    }
    let v = [1, 2, 3, 4, 5, 6].map(|i| vm.num(vm.fixed(this, i)));
    Ok(vm.number(METRICS[i].1(v)))
}

// ---- 登録 ----

fn methods(vm: &mut Vm, o: Value, list: &[(&'static str, u32, NativeFn)]) {
    for &(name, length, f) in list {
        let f = native(vm, name, length, f);
        vm.put_str(o, name, f, WRITABLE | ENUMERABLE | CONFIGURABLE);
    }
}

fn path_methods<T: Target>(vm: &mut Vm, o: Value) {
    methods(
        vm,
        o,
        &[
            ("moveTo", 2, move_to::<T>),
            ("lineTo", 2, line_to::<T>),
            ("closePath", 0, close_path::<T>),
            ("quadraticCurveTo", 4, quadratic_curve_to::<T>),
            ("bezierCurveTo", 6, bezier_curve_to::<T>),
            ("arcTo", 5, arc_to::<T>),
            ("rect", 4, rect::<T>),
            ("roundRect", 4, round_rect::<T>),
            ("arc", 5, arc::<T>),
            ("ellipse", 7, ellipse::<T>),
        ],
    );
}

/// JS で作ったクラスの prototype にメソッドを足す: Path2D, CanvasGradient, CanvasPattern, TextMetrics
pub fn cv_classes(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let [path, gradient, pattern, metrics] = [0, 1, 2, 3].map(|i| arg(args, i));
    vm.persistent.extend_from_slice(&[gradient, pattern, metrics]);
    page(vm).canvas.objects.protos = Some(Protos { gradient, pattern, metrics });
    path_methods::<OfPath>(vm, path);
    methods(vm, path, &[("addPath", 1, add_path)]);
    methods(vm, gradient, &[("addColorStop", 2, add_color_stop)]);
    methods(vm, pattern, &[("setTransform", 0, pattern_set_transform)]);
    for (i, (name, _)) in METRICS.into_iter().enumerate() {
        def_data_accessor(vm, metrics, name, metric, None, Value::smi(i as i32));
    }
    Ok(Value::UNDEFINED)
}

pub fn init(vm: &mut Vm) {
    let o = proto(vm, iface::CANVAS_2D);
    path_methods::<OfContext>(vm, o);
    methods(
        vm,
        o,
        &[
            ("save", 0, save),
            ("restore", 0, restore),
            ("reset", 0, reset),
            ("scale", 2, scale),
            ("rotate", 1, rotate),
            ("translate", 2, translate),
            ("transform", 6, transform),
            ("setTransform", 0, set_transform),
            ("resetTransform", 0, reset_transform),
            ("fillRect", 4, fill_rect),
            ("strokeRect", 4, stroke_rect),
            ("clearRect", 4, clear_rect),
            ("beginPath", 0, begin_path),
            ("fill", 0, fill),
            ("stroke", 0, stroke),
            ("clip", 0, clip),
            ("isPointInPath", 2, is_point_in_path),
            ("isPointInStroke", 2, is_point_in_stroke),
            ("createLinearGradient", 4, create_linear_gradient),
            ("createRadialGradient", 6, create_radial_gradient),
            ("createConicGradient", 3, create_conic_gradient),
            ("fillText", 3, fill_text),
            ("strokeText", 3, stroke_text),
            ("measureText", 1, measure_text),
            ("setLineDash", 1, set_line_dash),
            ("getLineDash", 0, get_line_dash),
        ],
    );
    let attribute = |vm: &mut Vm, name, get, set, i: usize| def_data_accessor(vm, o, name, get, Some(set), Value::smi(i as i32));
    for (i, name) in ["fillStyle", "strokeStyle"].into_iter().enumerate() {
        attribute(vm, name, style_get as NativeFn, style_set as NativeFn, i);
    }
    for (i, (name, ..)) in NUMBERS.into_iter().enumerate() {
        attribute(vm, name, number_get, number_set, i);
    }
    for (i, (name, ..)) in WORDS.into_iter().enumerate() {
        attribute(vm, name, word_get, word_set, i);
    }
    for (i, (name, ..)) in TEXTS.into_iter().enumerate() {
        attribute(vm, name, text_get, text_set, i);
    }
    attribute(vm, "shadowColor", shadow_color, set_shadow_color, 0);
    attribute(vm, "imageSmoothingEnabled", smoothing, set_smoothing, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(font_value("  bold  12px/1.5 A,  B ").as_deref(), Some("bold 12px A, B"));
        assert_eq!(font_value("italic 700 .5px x").as_deref(), Some("italic 700 .5px x"));
        for bad in ["12px", "12 px A", "12pt A", "1.px A", "px A", "12px/ A", "050 12px A", ""] {
            assert_eq!(font_value(bad), None, "{bad}");
        }
        for ok in ["1px", "-1.em", ".5rem", "0px"] {
            assert_eq!(spacing_value(ok).as_deref(), Some(ok));
        }
        for bad in ["1", "px", ".px", "--1px", "1 px", "1.2.3px"] {
            assert_eq!(spacing_value(bad), None, "{bad}");
        }
        for ok in ["none", "blur(1px)", "blur(1px) sepia(1)", "blur(1px)url(#a)"] {
            assert_eq!(filter_value(ok).as_deref(), Some(ok));
        }
        for bad in ["", "blur", "blur(1px", "blur(1px) none", "x(1)"] {
            assert_eq!(filter_value(bad), None, "{bad}");
        }
        assert_eq!(color_text([1, 2, 255, 255]), "#0102ff");
        assert_eq!(color_text([1, 2, 3, 128]), "rgba(1, 2, 3, 0.5)");
        assert_eq!(color_text([1, 2, 3, 0]), "rgba(1, 2, 3, 0)");
    }
}
