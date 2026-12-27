//! <canvas> の 2D 描画（CanvasRenderingContext2D）
//!
//! 絵は要素ごとに 0xAARRGGBB（乗算していない）で持ち、変わった絵はアプリが take_changes で受け取って画面に重ねる。
//! ここは画素に関わること（塗り・線・クリップ・合成・影・画素の読み書き・PNG）を受け持つ。
//! 描画の状態（変形・スタイル・経路・save/restore）と、よく呼ばれるメソッドは context.rs にある。
//! 画像や ImageData を扱うメソッドは js/canvas.js が N.cv* を使って作る。
//! 経路は画面の座標の折れ線にして、AA つきの濃さ（raster.rs）を作り、色（paint.rs）と合成して書く。
//! 字の形と寸法はアプリに聞く（Embedder::text_metrics・text_coverage）。

mod context;
mod paint;
mod path;
mod raster;

use alloc::borrow::Cow;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, NodeId, names};
use i3engine_js::builtins::{self, arg, method};
use i3engine_js::{Gc, R, Value, Vm};
use libm::{ceil, floor};

use crate::binding::{iface, proto, str_arg, this_element, wrap};
use crate::encoding::{bytes_of, dom_error, new_u8};
use crate::net::{seal, unseal};
use crate::page;
use context::{Look, Objects, Style};
use paint::{Kind, Paint, composite, pack, unpack};
use path::Path;
use raster::{Mask, Mat, Stroke, Sub};

struct Canvas {
    node: NodeId,
    ctx: Value, // 弱い参照（trace が要素と一緒に生かす）。0 は回収された
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    changed: bool,
    /// 別のサイトの画像を描いた（画素を読ませない）
    tainted: bool,
    look: Look,
    /// save() したもの
    stack: Vec<Look>,
    /// 今の経路（画面の座標）
    path: Path,
}

impl Canvas {
    fn new(node: NodeId, ctx: Value, width: usize, height: usize) -> Canvas {
        Canvas { node, ctx, width, height, pixels: alloc::vec![0; width * height], changed: true, tainted: false, look: Look::default(), stack: Vec::new(), path: Path::default() }
    }

    fn bounds(&self) -> (i32, i32, i32, i32) {
        (0, 0, self.width as i32, self.height as i32)
    }

    // fillStyle・strokeStyle のオブジェクト（save() したものも）
    fn styles(&mut self) -> impl Iterator<Item = &mut Style> {
        core::iter::once(&mut self.look).chain(&mut self.stack).flat_map(Look::styles)
    }
}

#[derive(Default)]
pub struct State {
    list: Vec<Canvas>,
    /// 前に使った context の番号
    last: usize,
    objects: Objects,
    /// 絵を持ったまま解放された要素（まだアプリに伝えていない）
    gone: Vec<NodeId>,
    /// 前に読んだ色
    colors: [(String, [u8; 4]); 8],
}

impl State {
    /// JS のヒープの外に持つ、おおよそのバイト数
    pub(crate) fn memory(&self) -> usize {
        let clip = |look: &Look| look.clip.as_ref().map_or(0, |mask| mask.len());
        self.objects.held + self.list.iter().map(|c| c.pixels.capacity() * 4 + clip(&c.look) + c.stack.iter().map(clip).sum::<usize>()).sum::<usize>()
    }

    /// 要素と文脈は、片方が生きていれば両方生かす
    pub(crate) fn trace(&mut self, gc: &Gc, wrappers: &[Value], out: &mut Vec<Value>) {
        self.objects.trace(gc, out);
        for c in self.list.iter_mut().filter(|c| c.ctx.0 != 0) {
            if gc.is_marked(c.ctx) {
                out.extend(c.styles().filter_map(|s| if let Style::Object(v) = *s { Some(v) } else { None }).filter(|&v| !gc.is_marked(v)));
            }
            let Some(&w) = wrappers.get(c.node.index()).filter(|w| w.0 != 0) else { continue };
            match (gc.is_marked(w), gc.is_marked(c.ctx)) {
                (true, false) => out.push(c.ctx),
                (false, true) => out.push(w),
                _ => {}
            }
        }
    }

    pub(crate) fn sweep(&mut self, gc: &Gc) {
        for c in self.list.iter_mut().filter(|c| c.ctx.0 != 0 && !gc.is_marked(c.ctx)) {
            c.ctx = Value(0);
            // 描き方が持っているオブジェクトも回収される
            c.look = Look::default();
            c.stack = Vec::new();
            c.path = Path::default();
        }
        self.objects.sweep(gc, self.list.iter().map(context::held).sum());
    }

    /// 解放された要素の絵を捨てる（番号が次の要素に使われる前に呼ぶ）
    pub(crate) fn forget_dead(&mut self, doc: &Document) {
        let gone = &mut self.gone;
        self.list.retain(|c| {
            let alive = doc.is_alive(c.node);
            if !alive {
                gone.push(c.node);
            }
            alive
        });
    }
}

// width・height の属性（なければ 300・150）
fn size_of(vm: &Vm, node: NodeId) -> (usize, usize) {
    let doc = &page(vm).doc;
    let read = |name, default| doc.attr(node, name).and_then(|v| crate::reflect::parse_int(v)).filter(|&v| (0..=1 << 14).contains(&v)).map_or(default, |v| v as usize);
    (read(names::WIDTH, 300), read(names::HEIGHT, 150))
}

// context の番号
fn canvas_of(vm: &mut Vm, ctx: Value) -> R<usize> {
    let state = &mut page(vm).canvas;
    if state.list.get(state.last).is_some_and(|c| c.ctx.0 != 0 && c.ctx == ctx) {
        return Ok(state.last);
    }
    match state.list.iter().position(|c| c.ctx.0 != 0 && c.ctx == ctx) {
        Some(index) => {
            state.last = index;
            Ok(index)
        }
        None => Err(vm.type_error("Illegal invocation")),
    }
}

/// width・height の属性が書かれた（同じ値でも）。絵を消して、描き方を最初の値に戻す
pub(crate) fn size_set(vm: &mut Vm, node: NodeId) {
    let Some(index) = page(vm).canvas.list.iter().position(|c| c.node == node) else { return };
    let (width, height) = size_of(vm, node);
    let canvas = &mut page(vm).canvas.list[index];
    *canvas = Canvas::new(node, canvas.ctx, width, height);
}

fn get_context(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let node = this_element(vm, this)?;
    let kind = str_arg(vm, args, 0)?;
    if kind != "2d" {
        return Ok(Value::NULL);
    }
    let index = page(vm).canvas.list.iter().position(|c| c.node == node);
    if let Some(ctx) = index.map(|i| page(vm).canvas.list[i].ctx).filter(|c| c.0 != 0) {
        return Ok(ctx);
    }
    let ctx = vm.new_plain_with(proto(vm, iface::CANVAS_2D), 0);
    if let Some(index) = index {
        page(vm).canvas.list[index].ctx = ctx;
        return Ok(ctx);
    }
    let (width, height) = size_of(vm, node);
    page(vm).canvas.list.push(Canvas::new(node, ctx, width, height));
    Ok(ctx)
}

fn canvas_getter(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let index = canvas_of(vm, this)?;
    let node = page(vm).canvas.list[index].node;
    Ok(wrap(vm, node))
}

// 範囲 [x0, x1) × [y0, y1) の画素を src（乗算済みの色）と合成する。whole は範囲の外でも src が透明として扱う演算
fn run(c: &mut Canvas, (x0, y0, x1, y1): (i32, i32, i32, i32), op: u8, whole: bool, mut src: impl FnMut(i32, i32) -> [f32; 4]) {
    let (cw, chh) = (c.width as i32, c.height as i32);
    let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(cw), y1.min(chh));
    let clip = c.look.clip.clone();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * cw + x) as usize;
            let k = clip.as_ref().map_or(255, |m| m[i]);
            if k == 0 {
                continue;
            }
            let s = src(x, y);
            if s[3] <= 0.0 && !whole {
                continue;
            }
            c.pixels[i] = blend(s, c.pixels[i], op, k);
        }
    }
    c.changed = true;
}

// 0 が続く数
fn zeros(cover: &[u8]) -> usize {
    let mut n = 0;
    while cover[n..].first_chunk::<8>().is_some_and(|c| u64::from_ne_bytes(*c) == 0) {
        n += 8;
    }
    n + cover[n..].iter().take_while(|c| **c == 0).count()
}

// mask（canvas の中に収まるもの）の濃さで paint を合成する。mask の外を変えない演算だけ
fn cover(c: &mut Canvas, mask: &Mask, paint: &Paint, op: u8, alpha: f32) {
    let clip = c.look.clip.clone();
    let solid = matches!(paint.kind, Kind::Solid(_));
    // 近くの列で前に計算した画素。単色は、同じ濃さ・クリップ・下の色なら同じ結果になる
    let mut memo = [((0, 0, 0), 0); 4];
    for (row, cover) in mask.a.chunks_exact(mask.w).enumerate() {
        let y = mask.y0 + row as i32;
        let start = y as usize * c.width + mask.x0 as usize;
        let pixels = &mut c.pixels[start..start + mask.w];
        let mut x = 0;
        while x < mask.w {
            let cov = cover[x];
            if cov == 0 {
                x += zeros(&cover[x..]);
                continue;
            }
            let (at, pixel) = (x, &mut pixels[x]);
            x += 1;
            let k = clip.as_ref().map_or(255, |m| m[start + at]);
            if k == 0 {
                continue;
            }
            let (key, value) = &mut memo[at % 4];
            if !solid || *key != (cov, k, *pixel) {
                *key = (cov, k, *pixel);
                let p = paint.at(f64::from(mask.x0) + at as f64 + 0.5, f64::from(y) + 0.5);
                let t = f32::from(cov) / 255.0 * alpha;
                let s = [p[0] * t, p[1] * t, p[2] * t, p[3] * t];
                *value = if s[3] > 0.0 { blend(s, *pixel, op, k) } else { *pixel };
            }
            *pixel = *value;
        }
    }
    c.changed = true;
}

// 下の画素 pixel に、色 s（乗算済み）をクリップの濃さ k で合成した画素
fn blend(s: [f32; 4], pixel: u32, op: u8, k: u8) -> u32 {
    if op == 0 && s[3] >= 1.0 && k == 255 {
        return pack(s);
    }
    // 全部消す
    if op == 6 && s[3] >= 1.0 && k == 255 {
        return 0;
    }
    if op == 0 && k == 255 && pixel == 0 {
        return pack(s);
    }
    // 不透明な所に重ねると、不透明のまま
    if op == 0 && k == 255 && pixel >> 24 == 255 {
        let f = 1.0 - s[3];
        let q = |v: f32, shift: u32| ((v * 255.0 + (pixel >> shift & 0xFF) as f32 * f).clamp(0.0, 255.0) + 0.5) as u32;
        return 0xFF << 24 | q(s[0], 16) << 16 | q(s[1], 8) << 8 | q(s[2], 0);
    }
    let d = unpack(pixel);
    let mut r = composite(s, d, op);
    if k != 255 {
        let t = f32::from(k) / 255.0;
        for j in 0..4 {
            r[j] = d[j] + (r[j] - d[j]) * t;
        }
    }
    pack(r)
}

fn gaussian(plane: &mut [f32], w: usize, h: usize, sigma: f64) {
    let r = ceil(sigma * 3.0) as i64;
    if r < 1 {
        return;
    }
    let mut k: Vec<f32> = (-r..=r).map(|i| libm::exp(-((i * i) as f64) / (2.0 * sigma * sigma)) as f32).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    let mut tmp = alloc::vec![0.0f32; plane.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (j, kv) in k.iter().enumerate() {
                let xx = x as i64 + j as i64 - r;
                if (0..w as i64).contains(&xx) {
                    acc += plane[y * w + xx as usize] * kv;
                }
            }
            tmp[y * w + x] = acc;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0;
            for (j, kv) in k.iter().enumerate() {
                let yy = y as i64 + j as i64 - r;
                if (0..h as i64).contains(&yy) {
                    acc += tmp[yy as usize * w + x] * kv;
                }
            }
            plane[y * w + x] = acc;
        }
    }
}

// 塗る形
enum Geo {
    Subs(Vec<Sub>, bool), // 折れ線と、偶奇規則か
    Mask(Mask),
}

impl Geo {
    fn mask(&self, bounds: (i32, i32, i32, i32)) -> Option<Mask> {
        match self {
            Geo::Subs(subs, evenodd) => raster::rasterize(subs, *evenodd, bounds),
            Geo::Mask(m) => {
                let (x0, y0, x1, y1) = (m.x0.max(bounds.0), m.y0.max(bounds.1), (m.x0 + m.w as i32).min(bounds.2), (m.y0 + m.h as i32).min(bounds.3));
                if x0 >= x1 || y0 >= y1 {
                    return None;
                }
                let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
                let mut a = Vec::with_capacity(w * h);
                for y in y0..y1 {
                    let row = (y - m.y0) as usize * m.w + (x0 - m.x0) as usize;
                    a.extend_from_slice(&m.a[row..row + w]);
                }
                Some(Mask { x0, y0, w, h, a })
            }
        }
    }
}

// geo の形を paint で塗って、影と一緒に書く
fn draw(c: &mut Canvas, geo: &Geo, paint: &Paint) {
    let (op, ga) = (c.look.op(), c.look.alpha());
    let whole = matches!(op, 1 | 2 | 5 | 7 | 9);
    let full = c.bounds();
    let (shadow, blur, ox, oy) = c.look.shadow();
    if shadow[3] > 0.0 && (ox != 0.0 || oy != 0.0 || blur != 0.0) {
        let sigma = blur / 2.0;
        let pad = ceil(sigma * 3.0) as i32;
        let (dx, dy) = (floor(ox + 0.5) as i32, floor(oy + 0.5) as i32);
        // 影が画面に落ちる所に重なる範囲だけ作る
        let want = (full.0 - dx - pad, full.1 - dy - pad, full.2 - dx + pad, full.3 - dy + pad);
        if let Some(mask) = geo.mask(want) {
            let (pw, ph) = (mask.w + 2 * pad as usize, mask.h + 2 * pad as usize);
            let mut plane = alloc::vec![0.0f32; pw * ph];
            for y in 0..mask.h {
                for x in 0..mask.w {
                    let cov = mask.a[y * mask.w + x];
                    if cov != 0 {
                        let a = paint.at(f64::from(mask.x0) + x as f64 + 0.5, f64::from(mask.y0) + y as f64 + 0.5)[3];
                        plane[(y + pad as usize) * pw + x + pad as usize] = f32::from(cov) / 255.0 * a;
                    }
                }
            }
            gaussian(&mut plane, pw, ph, sigma);
            let (bx, by) = (mask.x0 - pad + dx, mask.y0 - pad + dy);
            let [r, g, b, a] = shadow;
            let region = if whole { full } else { (bx, by, bx + pw as i32, by + ph as i32) };
            run(c, region, op, whole, |x, y| {
                let (u, v) = (x - bx, y - by);
                if u < 0 || v < 0 || u >= pw as i32 || v >= ph as i32 {
                    return [0.0; 4];
                }
                let k = plane[v as usize * pw + u as usize] * a * ga;
                [r * k, g * k, b * k, k]
            });
        } else if whole {
            run(c, full, op, whole, |_, _| [0.0; 4]);
        }
    }
    let Some(mask) = geo.mask(full) else {
        if whole {
            run(c, full, op, whole, |_, _| [0.0; 4]);
        }
        return;
    };
    if !whole {
        return cover(c, &mask, paint, op, ga);
    }
    run(c, full, op, whole, |x, y| {
        let (u, v) = (x - mask.x0, y - mask.y0);
        if u < 0 || v < 0 || u >= mask.w as i32 || v >= mask.h as i32 {
            return [0.0; 4];
        }
        let cov = mask.a[v as usize * mask.w + u as usize];
        if cov == 0 {
            return [0.0; 4];
        }
        let k = f32::from(cov) / 255.0 * ga;
        let p = paint.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
        [p[0] * k, p[1] * k, p[2] * k, p[3] * k]
    });
}

// 線の輪郭を画面の座標で作る
fn stroke_outline(path: &[f64], m: &Mat, st: &Stroke) -> Option<Vec<Sub>> {
    let inv = raster::invert(m)?;
    let mut subs = raster::flatten(path, &raster::IDENT, 0.05);
    for s in &mut subs {
        for p in &mut s.pts {
            *p = raster::apply(&inv, p.0, p.1);
        }
    }
    let scale = libm::sqrt(libm::fabs(m[0] * m[3] - m[1] * m[2])).max(1e-9);
    let mut out = raster::stroke(&subs, st, 0.05 / scale);
    for s in &mut out {
        for p in &mut s.pts {
            *p = raster::apply(m, p.0, p.1);
        }
    }
    raster::orient(&mut out);
    Some(out)
}

fn clip(c: &mut Canvas, subs: &[Sub], evenodd: bool) {
    let mut next = alloc::vec![0u8; c.width * c.height];
    if let Some(mask) = raster::rasterize(subs, evenodd, c.bounds()) {
        for y in 0..mask.h {
            for x in 0..mask.w {
                let i = (mask.y0 as usize + y) * c.width + mask.x0 as usize + x;
                let m = u32::from(mask.a[y * mask.w + x]);
                let old = c.look.clip.as_ref().map_or(255, |o| u32::from(o[i]));
                next[i] = (m * old / 255) as u8;
            }
        }
    }
    c.look.clip = Some(Rc::new(next));
}

// 経路の中を透明にする
fn clear(c: &mut Canvas, path: &[f64]) {
    let subs = raster::flatten(path, &raster::IDENT, 0.05);
    if let Some(mask) = raster::rasterize(&subs, false, c.bounds()) {
        cover(c, &mask, &Paint::solid([0.0, 0.0, 0.0, 1.0]), 6, 1.0);
    }
}

// 画像のバイト列 → [幅, 高さ, RGBA]。読めなければ null
fn cv_decode(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(bytes) = bytes_of(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    let Ok(img) = image::decode(bytes, None) else { return Ok(Value::NULL) };
    let mut rgba = Vec::with_capacity(img.pixels.len() * 4);
    for &p in &img.pixels {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
    }
    let data = new_u8(vm, &rgba)?;
    vm.roots.push(data);
    let (w, h) = (vm.number(f64::from(img.width)), vm.number(f64::from(img.height)));
    let out = vm.array_from(&[w, h, data]);
    vm.roots.pop();
    Ok(out)
}

fn tainted(vm: &mut Vm, what: &str) -> Value {
    dom_error(vm, &format!("Failed to execute '{}': The canvas has been tainted by cross-origin data.", what), "SecurityError")
}

// ctx が context でなければ TypeError
fn cv_check(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    canvas_of(vm, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

// ctx, sx, sy, sw, sh, out（RGBA、sw*sh*4 バイト）
fn cv_get(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let index = canvas_of(vm, arg(args, 0))?;
    let [sx, sy, sw, sh] = [1, 2, 3, 4].map(|i| vm.to_number(arg(args, i)).unwrap_or(0.0) as i64);
    if page(vm).canvas.list[index].tainted {
        return Err(tainted(vm, "getImageData"));
    }
    let Some(out) = bytes_of(vm, arg(args, 5)) else { return Ok(Value::UNDEFINED) };
    let c = &page(vm).canvas.list[index];
    let (cw, ch) = (c.width as i64, c.height as i64);
    for y in 0..sh {
        let cy = sy + y;
        for x in 0..sw {
            let cx = sx + x;
            let o = ((y * sw + x) * 4) as usize;
            if o + 4 > out.len() {
                return Ok(Value::UNDEFINED);
            }
            let p = if (0..cw).contains(&cx) && (0..ch).contains(&cy) { c.pixels[(cy * cw + cx) as usize] } else { 0 };
            out[o] = (p >> 16) as u8;
            out[o + 1] = (p >> 8) as u8;
            out[o + 2] = p as u8;
            out[o + 3] = (p >> 24) as u8;
        }
    }
    Ok(Value::UNDEFINED)
}

// 全部の画素 → RGBA（別のサイトの画像を描いた canvas なら seal したもの）
fn cv_pixels(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let index = canvas_of(vm, arg(args, 0))?;
    let c = &page(vm).canvas.list[index];
    let mut rgba = Vec::with_capacity(c.pixels.len() * 4);
    for &p in &c.pixels {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
    }
    let sealed = c.tainted;
    let data = new_u8(vm, &rgba)?;
    Ok(if sealed { seal(vm, data) } else { data })
}

// RGBA, w, h, sx, sy, sw, sh, ow, oh, 上下を返すか → 切り取って ow × oh にした RGBA（元が seal したものなら seal したもの）
fn cv_scale(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let [w, h, sx, sy, sw, sh, ow, oh] = [1, 2, 3, 4, 5, 6, 7, 8].map(|i| vm.to_number(arg(args, i)).unwrap_or(0.0) as i64);
    let flip = vm.to_boolean(arg(args, 9));
    let Some((src, sealed)) = unseal(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    let Some(len) = usize::try_from(ow).ok().zip(usize::try_from(oh).ok()).and_then(|(w, h)| w.checked_mul(h)?.checked_mul(4)).filter(|&len| len <= 1 << 30) else {
        return Err(vm.range_error("The image is too large."));
    };
    let mut out = alloc::vec![0; len];
    for y in 0..oh {
        let from = if flip { oh - 1 - y } else { y };
        let py = sy + (floor((from as f64 + 0.5) * sh as f64 / oh as f64) as i64).min(sh - 1);
        for x in 0..ow {
            let px = sx + (floor((x as f64 + 0.5) * sw as f64 / ow as f64) as i64).min(sw - 1);
            if !(0..w).contains(&px) || !(0..h).contains(&py) {
                continue;
            }
            let (i, j) = (((py * w + px) * 4) as usize, ((y * ow + x) * 4) as usize);
            if let Some(p) = src.get(i..i + 4) {
                out[j..j + 4].copy_from_slice(p);
            }
        }
    }
    let data = new_u8(vm, &out)?;
    Ok(if sealed { seal(vm, data) } else { data })
}

// ctx, data, dw, dh, dx, dy, sx, sy, sw, sh
fn cv_put(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let index = canvas_of(vm, arg(args, 0))?;
    let [dw, dh, dx, dy, sx, sy, sw, sh] = [2, 3, 4, 5, 6, 7, 8, 9].map(|i| vm.to_number(arg(args, i)).unwrap_or(0.0) as i64);
    let Some(data) = bytes_of(vm, arg(args, 1)) else { return Ok(Value::UNDEFINED) };
    let c = &mut page(vm).canvas.list[index];
    let (cw, ch) = (c.width as i64, c.height as i64);
    for y in sy..sy + sh {
        for x in sx..sx + sw {
            let (cx, cy) = (dx + x, dy + y);
            if !(0..dw).contains(&x) || !(0..dh).contains(&y) || !(0..cw).contains(&cx) || !(0..ch).contains(&cy) {
                continue;
            }
            let o = ((y * dw + x) * 4) as usize;
            if o + 4 > data.len() {
                continue;
            }
            let (r, g, b, a) = (u32::from(data[o]), u32::from(data[o + 1]), u32::from(data[o + 2]), u32::from(data[o + 3]));
            c.pixels[(cy * cw + cx) as usize] = if a == 0 { 0 } else { a << 24 | r << 16 | g << 8 | b };
        }
    }
    c.changed = true;
    Ok(Value::UNDEFINED)
}

// font の px の語を k 倍にする
fn scale_font(font: &str, k: f64) -> String {
    let mut done = false;
    let words: Vec<String> = font
        .split_whitespace()
        .map(|word| {
            let size = word.split('/').next().unwrap_or(word);
            match size.strip_suffix("px").and_then(|px| px.parse::<f64>().ok()) {
                Some(px) if !done => {
                    done = true;
                    format!("{}px", px * k)
                }
                _ => word.into(),
            }
        })
        .collect();
    words.join(" ")
}

// raster の座標に描いた字の濃さを、m で画面の座標に写す（双一次補間）
fn transform_mask(src: &Mask, m: &Mat, bounds: (i32, i32, i32, i32)) -> Option<Mask> {
    let inv = raster::invert(m)?;
    let (x0, y0) = (f64::from(src.x0), f64::from(src.y0));
    let (x1, y1) = (x0 + src.w as f64, y0 + src.h as f64);
    let corners = [raster::apply(m, x0, y0), raster::apply(m, x1, y0), raster::apply(m, x0, y1), raster::apply(m, x1, y1)];
    let left = corners.iter().fold(f64::INFINITY, |v, p| v.min(p.0));
    let top = corners.iter().fold(f64::INFINITY, |v, p| v.min(p.1));
    let right = corners.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.0));
    let bottom = corners.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.1));
    let (left, top) = ((floor(left) as i32).max(bounds.0), (floor(top) as i32).max(bounds.1));
    let (right, bottom) = ((ceil(right) as i32).min(bounds.2), (ceil(bottom) as i32).min(bounds.3));
    if left >= right || top >= bottom {
        return None;
    }
    let (w, h) = ((right - left) as usize, (bottom - top) as usize);
    let at = |x: f64, y: f64| {
        if x < 0.0 || y < 0.0 || x >= src.w as f64 || y >= src.h as f64 {
            0.0
        } else {
            f64::from(src.a[y as usize * src.w + x as usize])
        }
    };
    let mut a = alloc::vec![0u8; w * h];
    for (i, out) in a.iter_mut().enumerate() {
        let (x, y) = (f64::from(left) + (i % w) as f64 + 0.5, f64::from(top) + (i / w) as f64 + 0.5);
        let (u, v) = raster::apply(&inv, x, y);
        let (u, v) = (u - x0 - 0.5, v - y0 - 0.5);
        let (iu, iv) = (floor(u), floor(v));
        let (fu, fv) = (u - iu, v - iv);
        let upper = at(iu, iv) * (1.0 - fu) + at(iu + 1.0, iv) * fu;
        let lower = at(iu, iv + 1.0) * (1.0 - fu) + at(iu + 1.0, iv + 1.0) * fu;
        *out = (upper * (1.0 - fv) + lower * fv + 0.5) as u8;
    }
    Some(Mask { x0: left, y0: top, w, h, a })
}

// (x, y) を揃える点にして、今の描き方で字を塗る
fn draw_text(vm: &mut Vm, index: usize, text: &str, x: f64, y: f64) {
    let look = &page(vm).canvas.list[index].look;
    let m = look.m;
    // 字は k 倍の大きさで作る。縦横同じ倍率の拡大と移動だけなら、画面の座標に直接描ける
    let k = libm::sqrt(m[2] * m[2] + m[3] * m[3]);
    if !(k > 0.0 && k.is_finite()) {
        return;
    }
    let direct = m[1] == 0.0 && m[2] == 0.0 && m[0] == m[3] && m[0] > 0.0;
    let (x, y) = if direct { raster::apply(&m, x, y) } else { (x * k, y * k) };
    let font = if k == 1.0 { Cow::Borrowed(look.font()) } else { Cow::Owned(scale_font(look.font(), k)) };
    let (width, ascent, descent) = page(vm).embedder.text_metrics(&font, text);
    let left = match look.align() {
        "center" => x - width / 2.0,
        "end" | "right" => x - width,
        _ => x,
    };
    let base = match look.baseline() {
        "top" | "hanging" => y + ascent,
        "middle" => y + (ascent - descent) / 2.0,
        "bottom" | "ideographic" => y - descent,
        _ => y,
    };
    let (bx, by) = (floor(left), floor(base - ascent));
    let (bw, bh) = (ceil(left + width) - bx + 1.0, ceil(base + descent) - by + 1.0);
    if !(bw > 0.0 && bh > 0.0 && bw * bh < 1.0e7) {
        return;
    }
    let (bw, bh) = (bw as usize, bh as usize);
    let mut coverage = alloc::vec![0u8; bw * bh];
    page(vm).embedder.text_coverage(&font, text, left - bx, base - by, &mut coverage, bw);
    let mut mask = Mask { x0: bx as i32, y0: by as i32, w: bw, h: bh, a: coverage };
    if !direct {
        let to_screen = [m[0] / k, m[1] / k, m[2] / k, m[3] / k, m[4], m[5]];
        let Some(moved) = transform_mask(&mask, &to_screen, page(vm).canvas.list[index].bounds()) else { return };
        mask = moved;
    }
    context::fill_geo(vm, index, &Geo::Mask(mask), look.fill);
}

fn crc32(data: &[u8], mut crc: u32) -> u32 {
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = !crc32(data, crc32(kind, !0));
    out.extend_from_slice(&crc.to_be_bytes());
}

/// RGBA 8bit の PNG（圧縮しない）
fn encode_png(width: usize, height: usize, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width * 4 + 1) * height);
    for y in 0..height {
        raw.push(0);
        for &p in &pixels[y * width..(y + 1) * width] {
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
        }
    }
    let mut z = alloc::vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    if blocks.peek().is_none() {
        z.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(b) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        z.extend_from_slice(&(b.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + u32::from(v)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&(b << 16 | a).to_be_bytes());
    let mut out = alloc::vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut head = Vec::new();
    head.extend_from_slice(&(width as u32).to_be_bytes());
    head.extend_from_slice(&(height as u32).to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &head);
    png_chunk(&mut out, b"IDAT", &z);
    png_chunk(&mut out, b"IEND", &[]);
    out
}

// 要素 → PNG のバイト列（context がなければ透明）
fn cv_png(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let node = this_element(vm, arg(args, 0))?;
    if page(vm).canvas.list.iter().any(|c| c.node == node && c.tainted) {
        return Err(tainted(vm, "toDataURL"));
    }
    let png = match page(vm).canvas.list.iter().find(|c| c.node == node) {
        Some(c) => encode_png(c.width, c.height, &c.pixels),
        None => {
            let (w, h) = size_of(vm, node);
            encode_png(w, h, &alloc::vec![0; w * h])
        }
    };
    new_u8(vm, &png)
}

/// 前に呼んでから絵が変わった canvas の (要素, 幅, 高さ, 画素 0xAARRGGBB)。文書から外れた canvas は捨てる
// Embedder が受け取る canvas の font（`bold 12px sans-serif` の形）から、太字・斜体・px を読む
pub fn parse_font(text: &str) -> Option<(bool, bool, f64)> {
    let (mut bold, mut italic) = (false, false);
    for word in text.split_whitespace() {
        match word.to_ascii_lowercase().as_str() {
            "normal" | "small-caps" | "lighter" | "100" | "200" | "300" | "400" => {}
            "bold" | "bolder" | "500" | "600" | "700" | "800" | "900" => bold = true,
            "italic" | "oblique" => italic = true,
            word => {
                let size = word.split('/').next()?;
                let px = size.strip_suffix("px")?.parse::<f64>().ok().filter(|px| px.is_finite() && *px >= 0.0)?;
                return Some((bold, italic, px));
            }
        }
    }
    None
}

/// 変わった絵（要素, 幅, 高さ, 画素）。解放された要素は大きさ 0 で、番号を継いだ要素の絵より先に返す
pub fn take_changes(vm: &mut Vm) -> Vec<(NodeId, usize, usize, Vec<u32>)> {
    let p = page(vm);
    let mut out: Vec<_> = p.canvas.gone.drain(..).map(|n| (n, 0, 0, Vec::new())).collect();
    for canvas in p.canvas.list.iter_mut().filter(|c| c.changed) {
        canvas.changed = false;
        out.push((canvas.node, canvas.width, canvas.height, canvas.pixels.clone()));
    }
    out
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    let list: &[(&str, u32, fn(&mut Vm, Value, &[Value]) -> R<Value>)] = &[
        ("cvCheck", 1, cv_check),
        ("cvClasses", 4, context::cv_classes),
        ("cvPath", 2, context::cv_path),
        ("cvMatrix", 1, context::cv_matrix),
        ("cvPattern", 5, context::cv_pattern),
        ("cvImage", 12, context::cv_image),
        ("cvDecode", 1, cv_decode),
        ("cvGet", 6, cv_get),
        ("cvPixels", 1, cv_pixels),
        ("cvScale", 10, cv_scale),
        ("cvPut", 10, cv_put),
        ("cvPng", 1, cv_png),
    ];
    for &(name, len, f) in list {
        builtins::method(vm, n, name, len, f);
    }
}

pub(crate) fn init(vm: &mut Vm) {
    let cv = proto(vm, iface::HTML_CANVAS);
    method(vm, cv, "getContext", 1, get_context);
    let o = proto(vm, iface::CANVAS_2D);
    builtins::accessor(vm, o, "canvas", Some(canvas_getter), None);
    context::init(vm);
}
