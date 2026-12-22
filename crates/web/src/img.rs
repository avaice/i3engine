//! <img>（HTMLImageElement）の画像の読み込み
//!
//! 「update the image data」の手順・srcset・picture・available images は js/img.js が持つ。
//! ここは、DOM の変化（属性・挿入・取り外し）を JS に知らせることと、画像の検査（N.imgInfo）、
//! 読み込み中の画像が window の load を待たせる数だけ。通信は fetch（Embedder::fetch）、復号は crates/image。

use alloc::vec::Vec;

use engine::{Atom, NodeId, names};
use i3engine_js::builtins::{arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::wrap;
use crate::net::{seal, unseal};
use crate::events;
use crate::page;

#[derive(Default)]
pub(crate) struct State {
    /// JS の imgChanged(要素)
    hook: Option<Value>,
    /// 読み込み中で、window の load を待たせている画像の数
    busy: i32,
}

impl State {
    pub(crate) fn busy(&self) -> bool {
        self.busy > 0
    }
}

/// JS の imgChanged(要素, 種類, 名前)。種類: 0 属性、1 img が入った、2 入った木の中の img、3 picture から外れた、4 前の source が変わった
fn call(vm: &mut Vm, el: NodeId, kind: i32, name: &str) {
    let Some(f) = page(vm).img.hook else { return };
    let w = wrap(vm, el);
    vm.roots.push(w);
    let n = crate::binding::js_str(vm, name);
    vm.roots.push(n);
    if let Err(e) = vm.call(f, Value::UNDEFINED, &[w, Value::smi(kind), n]) {
        events::report_exception(vm, e);
    }
    vm.roots.pop();
    vm.roots.pop();
}

/// 属性が変わった（dom.rs の属性の通り道から）。img、または picture の中の source
pub(crate) fn attr_changed(vm: &mut Vm, el: NodeId, name: Atom) {
    let p = page(vm);
    if p.img.hook.is_none() {
        return;
    }
    if p.doc.is_html(el, names::IMG) {
        if matches!(name, names::SRC | names::SRCSET | names::SIZES | names::CROSSORIGIN | names::REFERRERPOLICY | names::LOADING) {
            let n = alloc::string::String::from(p.doc.atoms().name(name));
            call(vm, el, 0, &n);
        }
    } else if p.doc.is_html(el, names::SOURCE) && matches!(name, names::SRCSET | names::SIZES | names::MEDIA | names::TYPE) {
        following(vm, el, el);
    }
}

/// picture の中の source（の位置 from から後ろ）に続く img に知らせる
fn following(vm: &mut Vm, source: NodeId, from: NodeId) {
    let Some(parent) = page(vm).doc.parent(source) else { return };
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        if !doc.is_html(parent, names::PICTURE) {
            return;
        }
        let mut v = Vec::new();
        let mut at = Some(from);
        while let Some(n) = at {
            if doc.is_html(n, names::IMG) {
                v.push(n);
            }
            at = doc.next_sibling(n);
        }
        v
    };
    for img in list {
        call(vm, img, 4, "");
    }
}

/// ノードが入った（子孫の img は、まだ読み込みを始めていなければ始める）
pub(crate) fn inserted(vm: &mut Vm, nodes: &[NodeId]) {
    if page(vm).img.hook.is_none() {
        return;
    }
    for &n in nodes {
        let (list, source) = {
            let doc = &page(vm).doc;
            let v: Vec<NodeId> = core::iter::once(n).chain(doc.descendants(n)).filter(|&e| doc.is_html(e, names::IMG)).collect();
            (v, doc.is_html(n, names::SOURCE))
        };
        for e in list {
            call(vm, e, if e == n { 1 } else { 2 }, "");
        }
        if source {
            following(vm, n, n);
        }
    }
}

/// node が parent から外れた（picture の子だったなら、選び直す）。next は外れる前の次の兄弟
pub(crate) fn removed(vm: &mut Vm, node: NodeId, parent: NodeId, next: Option<NodeId>) {
    let p = page(vm);
    if p.img.hook.is_none() || !p.doc.is_html(parent, names::PICTURE) {
        return;
    }
    if p.doc.is_html(node, names::IMG) {
        call(vm, node, 3, "");
    } else if p.doc.is_html(node, names::SOURCE) {
        if let Some(next) = next {
            following_in(vm, parent, next);
        }
    }
}

fn following_in(vm: &mut Vm, parent: NodeId, from: NodeId) {
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        let mut v = Vec::new();
        let mut at = Some(from);
        while let Some(n) = at {
            if doc.is_html(n, names::IMG) && doc.parent(n) == Some(parent) {
                v.push(n);
            }
            at = doc.next_sibling(n);
        }
        v
    };
    for img in list {
        call(vm, img, 4, "");
    }
}

/// 文書にもとからある img の読み込みを始める
pub(crate) fn start(vm: &mut Vm) {
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        doc.descendants(doc.root()).filter(|&n| doc.is_html(n, names::IMG)).collect()
    };
    for n in list {
        call(vm, n, 2, "");
    }
}

/// 写し（cloneNode）の img も読み込みを始める
pub(crate) fn cloned(vm: &mut Vm, copy: NodeId) {
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        core::iter::once(copy).chain(doc.descendants(copy)).filter(|&e| doc.is_html(e, names::IMG)).collect()
    };
    for e in list {
        call(vm, e, 2, "");
    }
}

fn hooks(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).img.hook = Some(f);
    Ok(Value::UNDEFINED)
}

/// SVG の、画像としての大きさ（内在寸法。足りないところは比と既定の 300x150 から決める）
fn svg_natural(bytes: &[u8]) -> Option<(u32, u32)> {
    let i = svg::intrinsic(bytes, "")?;
    let ok = |v: f32| v >= 0.0 && v.is_finite();
    let (w, h) = (i.width.filter(|&v| ok(v)), i.height.filter(|&v| ok(v)));
    let ratio = i.ratio.filter(|r| r.0 > 0.0 && r.1 > 0.0);
    let (w, h) = match (w, h, ratio) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(r)) => (w, w * r.1 / r.0),
        (None, Some(h), Some(r)) => (h * r.0 / r.1, h),
        (Some(w), None, None) => (w, 150.0),
        (None, Some(h), None) => (300.0, h),
        (None, None, Some(r)) => {
            if 300.0 * r.1 >= 150.0 * r.0 {
                (150.0 * r.0 / r.1, 150.0)
            } else {
                (300.0, 300.0 * r.1 / r.0)
            }
        }
        (None, None, None) => (300.0, 150.0),
    };
    Some((libm::roundf(w) as u32, libm::roundf(h) as u32))
}

/// 読み込み中の数を増やす・減らす。0 になったら、待っていた load を進める
fn busy(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let d = vm.to_number(arg(args, 0))? as i32;
    let p = page(vm);
    p.img.busy = (p.img.busy + d).max(0);
    if p.img.busy == 0 {
        crate::script::kick(vm);
    }
    Ok(Value::UNDEFINED)
}

/// 画像のバイト列 → [幅, 高さ, 自分の幅と高さを持つか]。復号できなければ null
fn info(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some((bytes, _)) = unseal(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    if svg::is_svg(bytes) {
        let Some((w, h)) = svg_natural(bytes) else { return Ok(Value::NULL) };
        let (w, h) = (vm.number(f64::from(w)), vm.number(f64::from(h)));
        let sized = svg::intrinsic(bytes, "").is_some_and(|i| i.width.is_some() && i.height.is_some());
        return Ok(vm.array_from(&[w, h, if sized { Value::TRUE } else { Value::FALSE }]));
    }
    // 大きさは見出しで分かる。画素まで読むと、大きな写真は 1 枚で長く止まる（描く側も読むので 2 度になる）
    let Some((w, h)) = image::probe(bytes, Some((1, 1))) else { return Ok(Value::NULL) };
    let (w, h) = (vm.number(f64::from(w)), vm.number(f64::from(h)));
    Ok(vm.array_from(&[w, h, Value::TRUE]))
}

/// 画像のバイト列 → [幅, 高さ, RGBA]。SVG は width x height に描く。読めなければ null。別のサイトの画像の RGBA は seal したもの
fn pixels(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some((bytes, sealed)) = unseal(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    let (w, h, argb) = if svg::is_svg(bytes) {
        let Some((w, h)) = svg_natural(bytes) else { return Ok(Value::NULL) };
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > svg::MAX_PIXELS {
            return Ok(Value::NULL);
        }
        let Some(p) = svg::render(bytes, w, h, 0xFF00_0000) else { return Ok(Value::NULL) };
        (w, h, p)
    } else {
        let Ok(img) = image::decode(bytes, None) else { return Ok(Value::NULL) };
        (img.width, img.height, img.pixels)
    };
    let mut rgba = Vec::with_capacity(argb.len() * 4);
    for &p in &argb {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
    }
    let mut data = crate::encoding::new_u8(vm, &rgba)?;
    if sealed {
        data = seal(vm, data);
    }
    vm.roots.push(data);
    let (w, h) = (vm.number(f64::from(w)), vm.number(f64::from(h)));
    let out = vm.array_from(&[w, h, data]);
    vm.roots.pop();
    Ok(out)
}

/// N.imgPick(img, URL か null（src のまま）, 密度, 大きさの属性を持つ source か null, 幅, 高さ（まだなら 0）)
fn pick(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let el = crate::binding::this_node(vm, arg(args, 0))?;
    let url = arg(args, 1);
    let url = if url.is_nullish() { None } else { Some(vm.to_rust_string(url)?) };
    let [w, h] = [vm.to_number(arg(args, 4))? as u32, vm.to_number(arg(args, 5))? as u32];
    let natural = (w > 0 && h > 0).then_some((w, h));
    let pick = if url.is_none() && natural.is_none() {
        None
    } else {
        let density = vm.to_number(arg(args, 2))?;
        let source = arg(args, 3);
        let size = if source.is_nullish() {
            None
        } else {
            let s = crate::binding::this_node(vm, source)?;
            let doc = &page(vm).doc;
            Some([names::WIDTH, names::HEIGHT].map(|n| doc.attr(s, n).map(Into::into)))
        };
        Some(engine::ImagePick { url, natural, density: if density > 0.0 { density } else { 1.0 }, size })
    };
    page(vm).doc.set_image_pick(el, pick);
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    method(vm, n, "imgHooks", 1, hooks);
    method(vm, n, "imgBusy", 1, busy);
    method(vm, n, "imgPick", 6, pick);
    method(vm, n, "imgInfo", 1, info);
    method(vm, n, "imgPixels", 1, pixels);
}
