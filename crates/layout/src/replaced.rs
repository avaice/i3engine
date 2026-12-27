// 中身を自前で並べない要素（画像、入力欄など）。大きさを決めて、枠と代わりの文字を描く
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;

use engine::css::{Axes, BoxSizing, Display, Pseudo, Style, Visibility};
use engine::{Namespace, NodeId, NodeKind, names};

use crate::incr::image_key;
use crate::inline::Flow;
use crate::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repl {
    Img,
    Svg,
    Input,
    Textarea,
    Select,
    Media,
    Gauge, // progress と meter
}

const LINE: u32 = 0xFF76_7676; // 部品の枠
const ACCENT: u32 = 0xFF00_75FF;
const OFF: u32 = 0xFFC5_C5C5; // 使えない部品の枠
const TRACK: u32 = 0xFFEF_EFEF;

/// canvas と video の絵の、画像としての名前（ページを出す側が Painter に渡す）
pub fn live_image(node: NodeId) -> String {
    format!("\0{}", node.index())
}

// 属性の先頭の数（px）。% は使わない
fn attr_num(v: &str) -> Option<i32> {
    let v = v.trim();
    let digits = v.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 6 || v[digits..].trim_start().starts_with('%') {
        return None;
    }
    v[..digits].parse().ok()
}

// 比を保って、上限と下限に収める（CSS 2.1 10.4 の表）
fn shrink((w, h): (i32, i32), (min_w, max_w): (i32, i32), (min_h, max_h): (i32, i32)) -> (i32, i32) {
    let by = |v: i32, num: i32, den: i32| ((v as i64 * num as i64) / den.max(1) as i64).clamp(0, LIM as i64) as i32;
    let tall = |w2: i32| by(w2, h, w);
    let broad = |h2: i32| by(h2, w, h);
    if w <= 0 || h <= 0 {
        return (w, h);
    }
    match (w > max_w, w < min_w, h > max_h, h < min_h) {
        // どちらもはみ出していれば、よりきつい方に合わせる
        (true, _, true, _) if max_w as i64 * h as i64 <= max_h as i64 * w as i64 => (max_w, tall(max_w).max(min_h)),
        (true, _, true, _) => (broad(max_h).max(min_w), max_h),
        (_, true, _, true) if min_w as i64 * h as i64 <= min_h as i64 * w as i64 => (broad(min_h).min(max_w), min_h),
        (_, true, _, true) => (min_w, tall(min_w).min(max_h)),
        (_, true, true, _) => (min_w, max_h),
        (true, _, _, true) => (max_w, min_h),
        (true, ..) => (max_w, tall(max_w).max(min_h)),
        (_, true, ..) => (min_w, tall(min_w).min(max_h)),
        (_, _, true, _) => (broad(max_h).max(min_w), max_h),
        (_, _, _, true) => (broad(min_h).min(max_w), min_h),
        _ => (w, h),
    }
}

impl<'a> Lay<'a> {
    pub(crate) fn replaced_kind(&self, node: NodeId) -> Option<Repl> {
        let doc = self.doc;
        if crate::tree::is_generated(node) {
            return doc.generated_image(node).map(|_| Repl::Img);
        }
        let tag = doc.tag(node);
        match doc.namespace(node) {
            Namespace::Svg => (tag == names::SVG).then_some(Repl::Svg),
            Namespace::Html => match tag {
                names::IMG => Some(Repl::Img),
                // appearance: none のチェックボックスは、ふつうの箱（::before と ::after も持つ）
                names::INPUT if ["checkbox", "radio"].iter().any(|t| self.input_type(node).eq_ignore_ascii_case(t)) && self.styles.get(node).is_some_and(|st| st.boxs.appearance == engine::css::Appearance::None) => None,
                names::INPUT => Some(Repl::Input),
                names::TEXTAREA => Some(Repl::Textarea),
                names::SELECT => doc.listbox_rows(node).is_none().then_some(Repl::Select),
                names::PROGRESS | names::METER => Some(Repl::Gauge),
                names::VIDEO | names::CANVAS | names::IFRAME | names::OBJECT | names::EMBED | names::AUDIO => Some(Repl::Media),
                _ => None,
            },
            _ => None,
        }
    }

    fn attr_len(&self, node: NodeId, name: engine::Atom) -> Option<i32> {
        self.doc.attr(node, name).and_then(attr_num).map(|v| (v as i64 * self.node_one(node) as i64).min(LIM as i64) as i32)
    }

    /// 要素の 1 CSS px（zoom の分も掛ける）
    pub(crate) fn node_one(&self, node: NodeId) -> i32 {
        self.zoomed(self.styles.zoom(node))
    }

    pub(crate) fn one(&self, st: Style<'_>) -> i32 {
        self.zoomed(st.zoom)
    }

    fn zoomed(&self, zoom: i32) -> i32 {
        ((self.scale as i64 * zoom as i64) >> 16).clamp(1, LIM as i64) as i32
    }

    // 画像を、object-fit と object-position に合わせて箱 r の中に置く
    fn fitted(&mut self, st: Style<'a>, src: Cow<'a, str>, natural: Option<(i32, i32)>, r: [i32; 4]) {
        use engine::css::ObjectFit as F;
        let pixelated = crate::image::pixelated(st);
        let [x, y, w, h] = r;
        let natural = natural.filter(|n| st.border.object_fit != F::Fill && n.0 > 0 && n.1 > 0);
        let Some((nw, nh)) = natural else {
            return self.picture(src, x, y, w, h, pixelated);
        };
        // 縦横比を保って、箱に収める（cover なら覆う）
        let scaled = |cover: bool| {
            let wide = (nw as i64 * h as i64 > nh as i64 * w as i64) != cover;
            if wide { (w, (nh as i64 * w as i64 / nw as i64) as i32) } else { ((nw as i64 * h as i64 / nh as i64) as i32, h) }
        };
        let (iw, ih) = match st.border.object_fit {
            F::Contain => scaled(false),
            F::Cover => scaled(true),
            F::ScaleDown if nw > w || nh > h => scaled(false),
            _ => (nw, nh),
        };
        let [px, py] = st.border.object_position;
        let ix = x + self.len(px, w - iw).unwrap_or(0);
        let iy = y + self.len(py, h - ih).unwrap_or(0);
        let clip = ix < x || iy < y || ix + iw > x + w || iy + ih > y + h;
        let c = Self::px_rect(x, y, w, h);
        if clip {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PushClip { rect: c } });
        }
        self.picture(src, ix, iy, iw.max(1), ih.max(1), pixelated);
        if clip {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PopClip });
        }
    }

    /// 大きさの手がかりがない画像は、代わりの文字として行に流す
    /// 画像の場所。src がなければ srcset の最初の候補
    pub(crate) fn img_src(&self, node: NodeId) -> &'a str {
        let doc = self.doc;
        let first = |n: NodeId| {
            doc.attr(n, names::SRCSET).and_then(|s| s.split(',').next()).and_then(|c| c.split_ascii_whitespace().next()).unwrap_or("")
        };
        if let Some(url) = doc.generated_image(node) {
            return url;
        }
        if let Some(url) = doc.doc.image_pick(node).and_then(|p| p.url.as_deref()) {
            return url;
        }
        let src = doc.attr(node, names::SRC).unwrap_or("").trim();
        if !src.is_empty() {
            return src;
        }
        let set = first(node);
        if !set.is_empty() {
            return set;
        }
        // <picture> の中なら、先に書かれた <source> から
        match doc.parent(node).filter(|&p| doc.is_html(p, names::PICTURE)) {
            Some(p) => doc.children(p).filter(|&c| doc.is_html(c, names::SOURCE)).map(first).find(|s| !s.is_empty()).unwrap_or(""),
            None => "",
        }
    }

    // 画像そのものの大きさの手がかり（読めていれば）。幅・高さは決まっていなければ None
    fn img_intrinsic(&mut self, node: NodeId) -> Option<(Option<i32>, Option<i32>, Option<(i32, i32)>)> {
        let src = self.img_src(node);
        if src.is_empty() {
            return None;
        }
        let known = self.m.image_intrinsic(src);
        if known.is_none() {
            self.waits(node, src);
        }
        let pick = self.doc.image_pick(node);
        let i = match known {
            Some(i) => i,
            // 描く画素はまだなくても、大きさは分かっている
            None => pick.and_then(|p| p.natural).map(|(w, h)| crate::Intrinsic { width: Some(w), height: Some(h), ratio: Some((w, h)) })?,
        };
        let unit = self.node_one(node);
        let lim = (LIM / unit) as u32;
        // 1 CSS px に何画素入れるか（srcset の 2x や、幅の指定と sizes から）
        let density = pick.map_or(1.0, |p| p.density);
        let dim = |v: Option<u32>| v.map(|v| if density == 1.0 { v.min(lim) as i32 * unit } else { (v as f64 / density * unit as f64).min(LIM as f64) as i32 });
        let ratio = i.ratio.filter(|r| r.0 > 0 && r.1 > 0).map(|r| (r.0.min(1 << 24) as i32, r.1.min(1 << 24) as i32));
        Some((dim(i.width), dim(i.height), ratio))
    }

    // 画像そのものの大きさ（読めていれば）。決まっていない所は、比から、なければ 300x150 の側から
    /// 縦横比（aspect-ratio の指定、画像そのもの）。画像でなければ aspect-ratio の指定だけ
    pub(crate) fn box_ratio(&mut self, node: NodeId, st: Style<'a>) -> Option<(i32, i32)> {
        let css = st.boxs.aspect_ratio.ratio.filter(|r| r.0 > 0 && r.1 > 0);
        let Some(k) = self.replaced_kind(node) else { return css };
        let own = match k {
            Repl::Img => self.img_natural(node).filter(|n| n.0 > 0 && n.1 > 0),
            Repl::Svg => self.svg_ratio(node, st),
            Repl::Media => self.media_size(node).filter(|n| n.0 > 0 && n.1 > 0),
            _ => return None,
        };
        let own = if self.styles.1.vertical() { own.map(|(w, h)| (h, w)) } else { own };
        match css {
            Some(r) if !st.boxs.aspect_ratio.auto => Some(r),
            _ => own.or(css),
        }
    }

    // canvas と video の中身の大きさ（video は、フレームか poster が届くまで分からない）
    fn media_size(&mut self, node: NodeId) -> Option<(i32, i32)> {
        match self.doc.tag(node) {
            names::CANVAS => {
                let len = |name, v: i32| self.attr_len(node, name).unwrap_or(v * self.node_one(node));
                Some((len(names::WIDTH, 300), len(names::HEIGHT, 150)))
            }
            names::OBJECT | names::EMBED => {
                let src = self.object_src(node)?;
                let size = self.sized(node, src)?;
                Some(self.pixels(node, size))
            }
            names::VIDEO => match self.m.image_size(&live_image(node)) {
                Some(size) => Some(self.pixels(node, size)),
                None => self.poster_size(node),
            },
            _ => None,
        }
    }

    // object の data と embed の src のうち、画像として読むもの（type が画像でないもの、画像らしくない名前は読まない）
    fn object_src(&self, node: NodeId) -> Option<&'a str> {
        let doc = self.doc;
        let src = doc.attr(node, if doc.tag(node) == names::OBJECT { names::DATA } else { names::SRC })?.trim();
        if let Some(ty) = doc.attr(node, names::TYPE).map(str::trim).filter(|t| !t.is_empty()) {
            return ty.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("image/")).then_some(src);
        }
        let name = src.split(['?', '#']).next().unwrap_or("");
        let image = src.get(..11).is_some_and(|p| p.eq_ignore_ascii_case("data:image/"))
            || ["png", "jpg", "jpeg", "gif", "webp", "svg"].iter().any(|e| name.rsplit_once('.').is_some_and(|(_, x)| x.eq_ignore_ascii_case(e)));
        image.then_some(src)
    }

    fn poster_size(&mut self, node: NodeId) -> Option<(i32, i32)> {
        let src = self.doc.attr(node, names::POSTER)?.trim();
        let size = self.sized(node, src)?;
        Some(self.pixels(node, size))
    }

    // node が使う画像の大きさ。まだ読めていなければ、読めたときに並べ直す
    fn sized(&mut self, node: NodeId, src: &str) -> Option<(u32, u32)> {
        let size = self.m.image_size(src);
        if size.is_none() {
            self.waits(node, src);
        }
        size
    }

    fn waits(&mut self, node: NodeId, src: &str) {
        self.waiting.insert((image_key(src), crate::tree::host_of(node.index() as u32)));
    }

    fn pixels(&self, node: NodeId, (w, h): (u32, u32)) -> (i32, i32) {
        let one = self.node_one(node);
        let lim = (LIM / one) as u32;
        (w.min(lim) as i32 * one, h.min(lim) as i32 * one)
    }

    fn svg_ratio(&self, node: NodeId, st: Style<'a>) -> Option<(i32, i32)> {
        match (self.svg_len(node, names::WIDTH, st), self.svg_len(node, names::HEIGHT, st)) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => self.view_box(node),
        }
    }

    /// 比だけが分かる画像か（幅が決まらないので、いくらでも縮められる）
    pub(crate) fn ratio_only(&mut self, node: NodeId, st: Style<'a>, k: Repl) -> bool {
        match k {
            Repl::Img => matches!(self.img_intrinsic(node), Some((None, None, Some(_)))),
            Repl::Svg => {
                self.svg_len(node, names::WIDTH, st).is_none() && self.svg_len(node, names::HEIGHT, st).is_none() && self.view_box(node).is_some()
            }
            _ => false,
        }
    }

    fn img_natural(&mut self, node: NodeId) -> Option<(i32, i32)> {
        let (w, h, ratio) = self.img_intrinsic(node)?;
        let one = self.node_one(node);
        let by = |v: i32, num: i32, den: i32| ((v as i64 * num as i64) / den.max(1) as i64).clamp(0, LIM as i64) as i32;
        Some(match (w, h, ratio) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some((rw, rh))) => (w, by(w, rh, rw)),
            (None, Some(h), Some((rw, rh))) => (by(h, rw, rh), h),
            (Some(w), None, None) => (w, 150 * one),
            (None, Some(h), None) => (300 * one, h),
            (None, None, Some((rw, rh))) => (300 * one, by(300 * one, rh, rw)),
            (None, None, None) => (300 * one, 150 * one),
        })
    }

    /// 大きさの手がかりがない画像は、代わりの文字として行に流す
    pub(crate) fn replaced_as_text(&mut self, node: NodeId, st: Style<'a>, k: Repl) -> Option<&'a str> {
        if k != Repl::Img {
            return None;
        }
        let sized = !matches!(st.size.width, Len::Auto)
            || !matches!(st.size.height, Len::Auto)
            || self.img_natural(node).is_some();
        if sized {
            return None;
        }
        // 記号だけの alt は出さない。出す文字がなければ、大きさ 0 の画像として置く
        let alt = self.doc.attr(node, names::ALT).filter(|alt| alt.chars().any(|c| c.is_alphanumeric()))?;
        // 読めたら次のレイアウトで大きさが決まるので、場所は伝えておく
        let src = self.img_src(node);
        if !src.is_empty() {
            self.image_id(src);
        }
        Some(alt)
    }

    fn input_type(&self, node: NodeId) -> &'a str {
        self.doc.attr(node, names::TYPE).unwrap_or("text")
    }

    fn input_label(&self, node: NodeId) -> &'a str {
        let ty = self.input_type(node);
        let v = self.doc.attr(node, names::VALUE);
        if ty.eq_ignore_ascii_case("submit") {
            v.unwrap_or("Submit")
        } else if ty.eq_ignore_ascii_case("reset") {
            v.unwrap_or("Reset")
        } else {
            v.unwrap_or("")
        }
    }

    // 利用者が選んだ option の文字
    fn chosen_label(&self, node: NodeId) -> Option<&'a str> {
        let doc = self.doc;
        let i = doc.user_value(node)?.parse::<usize>().ok().filter(|&i| i < doc.len())?;
        let text = doc.first_child(NodeId::from_index(i)).filter(|&c| doc.kind(c) == NodeKind::Text)?;
        Some(doc.text(text).trim())
    }

    /// UA のままの枠の部品か（枠を 1px の線で描く）。作者が枠や背景を決めていれば、CSS のとおりに描く
    pub(crate) fn native_frame(&self, node: NodeId, st: Style<'a>) -> bool {
        st.boxs.appearance != engine::css::Appearance::None
            && !st.border.authored
            && self.doc.namespace(node) == Namespace::Html
            && matches!(self.doc.tag(node), names::INPUT | names::BUTTON)
    }

    fn enabled(&self, node: NodeId) -> bool {
        self.doc.attr(node, names::DISABLED).is_none()
    }

    fn checked(&self, node: NodeId) -> bool {
        match self.doc.user_value(node) {
            Some(v) => !v.is_empty(),
            None => self.doc.attr(node, names::CHECKED).is_some(),
        }
    }

    fn select_label(&self, node: NodeId) -> &'a str {
        let doc = self.doc;
        if let Some(label) = self.chosen_label(node) {
            return label;
        }
        let mut first = "";
        for (i, n) in doc.descendants(node).enumerate() {
            if i > 400 {
                break;
            }
            if doc.kind(n) == NodeKind::Text && doc.parent(n).is_some_and(|p| doc.is_html(p, names::OPTION)) {
                let t = doc.text(n).trim();
                if first.is_empty() {
                    first = t;
                }
                if doc.parent(n).is_some_and(|p| doc.attr(p, names::SELECTED).is_some()) {
                    return t;
                }
            }
        }
        first
    }

    // いちばん長い選択肢の幅
    fn select_width(&mut self, node: NodeId, font: u16) -> i32 {
        let doc = self.doc;
        let mut w = self.str_width(font, self.select_label(node));
        for n in doc.descendants(node).take(2000) {
            if doc.is_html(n, names::OPTION)
                && let Some(t) = doc.first_child(n).filter(|&c| doc.kind(c) == NodeKind::Text)
            {
                w = w.max(self.str_width(font, doc.text(t).trim()));
            }
        }
        w
    }

    // select の字の左右の空き（右は矢印の分を含む）
    fn select_room(&self, st: Style<'a>) -> (i32, i32) {
        if st.boxs.appearance == engine::css::Appearance::None { (0, 0) } else { (4 * self.one(st), 20 * self.one(st)) }
    }

    /// 中身の大きさ（幅, 高さ）。base と cb_h は包含ブロックの幅と高さ、avail は使える幅
    /// intr は、中身から幅を決めるための問い合わせ（割合の指定は効かないものとする）
    pub(crate) fn replaced_size(&mut self, node: NodeId, st: Style<'a>, k: Repl, (base, cb_h): (i32, i32), avail: i32, intr: bool, no_w: bool) -> (i32, i32) {
        let axes = self.styles.1;
        if axes.vertical() {
            // 置換要素の中身は、いつも画面の向き
            self.styles.1 = Axes::Down;
            let st = self.styles.get(node).unwrap_or(st);
            let room = if cb_h == UNSET { LIM } else { cb_h };
            let (w, h) = self.replaced_size(node, st, k, (cb_h.max(0), if intr { UNSET } else { base }), room, cb_h == UNSET, false);
            self.styles.1 = axes;
            return (h, w);
        }
        let doc = self.doc;
        let sz = st.size;
        let bb = st.boxs.box_sizing == BoxSizing::BorderBox;
        let p = |s: &Self, i: usize| s.len(sz.padding[i], base).unwrap_or(0).max(0) + s.px(st.border.width[i]);
        let (hx, vx) = (p(self, 1) + p(self, 3), p(self, 0) + p(self, 2));
        let fix = |v: i32, x: i32| if bb { (v - x).max(0) } else { v.max(0) };
        let rel = |s: &Self, l: Len| if intr { s.abs_len(l) } else { s.len(l, base) };
        let css_w = if no_w { None } else { rel(self, sz.width).map(|v| fix(v, hx)) };
        let vertical = |s: &Self, l: Len| if cb_h == UNSET { s.abs_len(l) } else { s.len(l, cb_h) };
        let css_h = vertical(self, sz.height).map(|v| fix(v, vx));
        let one = self.node_one(node);
        let font = self.font(st.text);
        let (fasc, fdesc) = self.fonts.get(font as usize).map(|f| (f.asc, f.desc)).unwrap_or((0, 0));
        // 行の高さ。入力欄と select は、字の高さより縮まない
        let lh = self.tst(st, 0).lh;
        let natural_line = fasc + fdesc;
        let button = k == Repl::Input && ["submit", "button", "reset"].iter().any(|s| self.input_type(node).eq_ignore_ascii_case(s));
        let line = match st.text.line_height {
            engine::css::LineHeight::Normal => natural_line,
            _ if k == Repl::Textarea || button => lh,
            _ if k == Repl::Select => natural_line,
            _ => lh.max(natural_line),
        };
        // 画像などの、そのものの大きさと縦横比
        let mut ratio: Option<(i32, i32)> = None;
        let mut natural: Option<(i32, i32)> = None;
        let css_ratio = st.boxs.aspect_ratio.ratio.filter(|r| r.0 > 0 && r.1 > 0 && doc.tag(node) != names::AUDIO);
        // 比だけのものは、使える幅いっぱい（CSS 2.1 10.3.2）
        let wide = if intr || avail <= 0 { 300 * one } else { avail.min(LIM) };
        let scale_by = |v: i32, num: i32, den: i32| ((v as i64 * num as i64) / den.max(1) as i64).clamp(0, LIM as i64) as i32;
        let (dw, dh);
        match k {
            Repl::Img => {
                natural = self.img_natural(node);
                ratio = natural.filter(|n| n.0 > 0 && n.1 > 0);
                if let Some((None, None, Some(r))) = self.img_intrinsic(node) {
                    natural = Some((wide, scale_by(wide, r.1, r.0)));
                    ratio = Some(r);
                }
                (dw, dh) = (0, 0);
            }
            Repl::Svg => {
                let (w, h) = (self.svg_len(node, names::WIDTH, st), self.svg_len(node, names::HEIGHT, st));
                ratio = self.svg_ratio(node, st);
                (dw, dh) = match (w, h, ratio) {
                    (Some(w), None, Some(r)) => (w, scale_by(w, r.1, r.0)),
                    (None, Some(h), Some(r)) => (scale_by(h, r.0, r.1), h),
                    (None, None, Some(r)) => (wide, scale_by(wide, r.1, r.0)),
                    _ => (w.unwrap_or(300 * one), h.unwrap_or(150 * one)),
                };
            }
            Repl::Media => {
                (dw, dh) = (300 * one, 150 * one);
                natural = self.media_size(node);
                ratio = natural.filter(|n| n.0 > 0 && n.1 > 0);
            }
            Repl::Input => {
                let ty = self.input_type(node);
                let is = |s: &str| ty.eq_ignore_ascii_case(s);
                if is("checkbox") || is("radio") {
                    (dw, dh) = (13 * one, 13 * one);
                } else if is("submit") || is("button") || is("reset") {
                    (dw, dh) = (self.str_width(font, self.input_label(node)), line);
                } else if is("image") {
                    (dw, dh) = (24 * one, 24 * one);
                } else if is("hidden") {
                    (dw, dh) = (0, 0);
                } else if is("range") {
                    (dw, dh) = (129 * one, 16 * one);
                } else if is("file") {
                    (dw, dh) = (238 * one, line + 6 * one);
                } else {
                    let cols = doc.attr(node, names::SIZE).and_then(attr_num).unwrap_or(20).clamp(1, 200);
                    (dw, dh) = (self.adv(font, '0') * cols, line);
                }
            }
            Repl::Textarea => {
                let cols = doc.attr(node, names::COLS).and_then(attr_num).unwrap_or(20).clamp(1, 500);
                let rows = doc.attr(node, names::ROWS).and_then(attr_num).unwrap_or(2).clamp(1, 500);
                (dw, dh) = (self.adv(font, '0') * cols, line * rows);
            }
            Repl::Select => {
                let w = self.select_width(node, font);
                let (l, r) = self.select_room(st);
                (dw, dh) = (w + l + r, line + if l > 0 { 2 * one } else { 0 });
            }
            Repl::Gauge => (dw, dh) = (160 * one, 16 * one),
        }
        // size containment のそのものの大きさは contain-intrinsic-size（比はなくなる）
        if Self::size_contained(st).1 {
            natural = Some((self.intrinsic_len(st, 0), self.intrinsic_len(st, 1)));
            ratio = None;
        }
        // aspect-ratio は、auto つきでなければ、そのものの比より強い
        let forced = css_ratio.filter(|_| !st.boxs.aspect_ratio.auto);
        let ratio = forced.or(ratio).or(css_ratio);
        // aspect-ratio の比は、box-sizing の箱のもの
        let (ex, ey) = if bb && forced.is_some() { (hx, vx) } else { (0, 0) };
        let tall = |w: i32| ratio.map(|r| (scale_by(w + ex, r.1, r.0) - ey).max(0));
        let broad = |h: i32| ratio.map(|r| (scale_by(h + ey, r.0, r.1) - ex).max(0));
        // 上限と下限
        let max_w = match rel(self, sz.max_width).map(|v| fix(v, hx)) {
            None if matches!(k, Repl::Input | Repl::Textarea | Repl::Select) => avail.max(64),
            m => m.unwrap_or(LIM),
        };
        let min_w = rel(self, sz.min_width).map_or(0, |m| fix(m, hx));
        let max_h = vertical(self, sz.max_height).map_or(LIM, |m| fix(m, vx));
        let min_h = vertical(self, sz.min_height).map_or(0, |m| fix(m, vx));
        let (max_w, max_h) = (max_w.max(min_w), max_h.max(min_h));
        let pending = k == Repl::Img && !self.img_src(node).is_empty();
        let (w, h) = match (css_w, css_h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => {
                let w = w.clamp(min_w, max_w);
                // 比が分からない画像は、読めるまで正方形としておく
                (w, tall(w).unwrap_or(if pending { w } else { natural.map_or(dh, |n| n.1) }))
            }
            (None, Some(h)) => {
                let h = h.clamp(min_h, max_h);
                (broad(h).unwrap_or(if pending { h } else { natural.map_or(dw, |n| n.0) }), h)
            }
            (None, None) => {
                let (w, mut h) = natural.unwrap_or((dw, dh));
                if forced.is_some() {
                    h = tall(w).unwrap_or(h);
                }
                if ratio.is_some() { shrink((w, h), (min_w, max_w), (min_h, max_h)) } else { (w, h) }
            }
        };
        (w.clamp(min_w, max_w).clamp(0, LIM), h.clamp(min_h, max_h).clamp(0, LIM))
    }

    // svg の width・height 属性のうち、割合でないもの
    fn svg_len(&self, node: NodeId, name: engine::Atom, st: Style<'a>) -> Option<i32> {
        let v = self.doc.attr(node, name)?.trim();
        let end = v.bytes().take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+')).count();
        let n: f32 = v[..end].parse().ok()?;
        let px = match v[end..].trim() {
            "" | "px" => n * self.node_one(node) as f32,
            "em" => n * self.px(st.text.font_size) as f32,
            "pt" => n * self.node_one(node) as f32 * 4.0 / 3.0,
            _ => return None,
        };
        (n >= 0.0).then_some(px.min(LIM as f32) as i32)
    }

    // viewBox の縦横比
    fn view_box(&self, node: NodeId) -> Option<(i32, i32)> {
        let doc = self.doc;
        let vb = doc.attrs(node).iter().find(|a| doc.atoms().name(a.name).eq_ignore_ascii_case("viewbox"))?;
        let mut it = doc.attr_value(vb).split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|s| !s.is_empty());
        let mut num = || it.next()?.parse::<f32>().ok();
        let (_, _, w, h) = (num()?, num()?, num()?, num()?);
        // 小数を落とさないように、大きめの整数の比にする
        let unit = (1 << 20) as f32 / w.max(h);
        (w > 0.0 && h > 0.0).then(|| (((w * unit) as i32).max(1), ((h * unit) as i32).max(1)))
    }

    // 入力欄の字の場所を残す（カーソルを出す側が使う）
    fn note_field(&mut self, node: NodeId, st: Style<'a>, [x, y, w, h]: [i32; 4], multi: bool) {
        let t = self.tst(st, 0);
        let rect = Self::px_rect(x, y, w, h);
        let pitch = t.lh.max(64);
        let top = if multi { (pitch - t.asc - t.desc) / 2 } else { (h - t.asc - t.desc) / 2 };
        let short = |v: i32| v.clamp(0, 0xFFFF) as u16;
        let place = FieldPlace {
            top: (px_of(y + top) - rect.y).clamp(-30000, 30000) as i16,
            ascent: short(px_of(t.asc)),
            height: short(px_of(t.asc + t.desc)),
            pitch: short(pitch / 4),
        };
        let item = Item::Field { rect, node: node.index() as u32, color: argb(st.text.color), place };
        self.out.entries.push(Entry { top: rect.y, bottom: rect.y, item });
    }

    // 1 行の字を、範囲（x, y, w, h）の縦の中央に描く。基線の位置を返す。
    // src は字の出どころの要素（入力欄の値のとき）。shift は左へ送っている幅
    #[allow(clippy::too_many_arguments)]
    fn line_text(&mut self, st: Style<'a>, s: &str, [x, y, w, h]: [i32; 4], align: engine::css::TextAlign, src: Option<NodeId>, shift: i32) -> i32 {
        use engine::css::TextAlign;
        let prev = (self.cur_link, self.cur_deco);
        self.cur_deco = NO_DECO;
        self.cur_link = NONE;
        let t = self.tst(st, 0);
        (self.cur_link, self.cur_deco) = prev;
        let base = y + (h - t.asc - t.desc) / 2 + t.asc;
        if s.is_empty() || w <= 0 || h <= 0 {
            return base;
        }
        let tw = self.str_width(t.font, s);
        let room = (w - tw).max(0);
        let at = x + match align {
            TextAlign::Center | TextAlign::WebkitCenter => room / 2,
            TextAlign::Right | TextAlign::WebkitRight | TextAlign::End => room,
            _ => 0,
        };
        let r = Self::px_rect(x, y.min(base - t.asc), w, h.max(t.asc + t.desc));
        self.out.entries.push(Entry { top: r.y, bottom: r.y + r.h, item: Item::PushClip { rect: r } });
        if let Some(node) = src {
            let out = self.out.text.len() as u32;
            self.out.sources.push(Source { out, len: s.len() as u32, node: node.index() as u32, src: 0 });
        }
        self.text_str(at - shift, base, &t, s);
        self.out.entries.push(Entry { top: r.y, bottom: r.y + r.h, item: Item::PopClip });
        base
    }

    // 部品の枠（1px の線の角丸）
    pub(crate) fn outline(&mut self, [x, y, w, h]: [i32; 4], radius: i32, face: u32, line: u32) {
        let rect = Self::px_rect(x, y, w, h);
        let unit = |v: i32| (v * crate::RADIUS_UNIT / 64).clamp(0, 0xFFFF) as u16;
        let shape = Shape { radii: [unit(radius); 8], width: [unit(self.scale.max(64)); 4], color: [line; 4], ..Shape::default() };
        let shape = crate::push_shape(&mut self.out.shapes, shape);
        for item in [Item::RRect { rect, color: face, shape, thumb: false }, Item::RBorder { rect, shape, over: false }] {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item });
        }
    }

    // 角丸の塗りつぶし
    pub(crate) fn pill(&mut self, [x, y, w, h]: [i32; 4], radius: i32, color: u32) {
        let rect = Self::px_rect(x, y, w, h);
        let unit = (radius * crate::RADIUS_UNIT / 64).clamp(0, 0xFFFF) as u16;
        let shape = crate::push_shape(&mut self.out.shapes, Shape { radii: [unit; 8], ..Shape::default() });
        self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::RRect { rect, color, shape, thumb: false } });
    }

    // 下向きの矢印（中心が x, y）
    fn chevron(&mut self, x: i32, y: i32, one: i32, color: u32) {
        let px = (one / 64).max(1) * 64;
        let n = (4 * one / px).max(2);
        let (x, top) = (snap(x), snap(y) - n * px / 2);
        for i in 0..n {
            let (y, d) = (top + i * px, (n - 1 - i) * px);
            for left in [x - d - px, x + d] {
                self.rect(left, y, px, px * 3 / 2, color);
            }
        }
    }

    fn check_box(&mut self, node: NodeId, [x, y, w, h]: [i32; 4], radio: bool) {
        let one = self.node_one(node);
        let (on, off) = (self.checked(node), !self.enabled(node));
        let side = w.min(h);
        let r = [x + (w - side) / 2, y + (h - side) / 2, side, side];
        let radius = if radio { side / 2 } else { 5 * one / 2 };
        let color = if off { OFF } else { ACCENT };
        if radio {
            self.outline(r, radius, 0xFFFF_FFFF, if on { color } else if off { OFF } else { LINE });
            if on {
                let gap = side * 3 / 13;
                self.pill([r[0] + gap, r[1] + gap, side - 2 * gap, side - 2 * gap], side / 2, color);
            }
        } else if on {
            self.pill(r, radius, color);
            // チェックの線を、点を並べて描く（13 分の 1 を単位にした 3 点）
            let at = |v: i32| v * side / 130;
            let pts = [(30i32, 68i32), (55, 92), (102, 42)];
            let dot = (side * 2 / 13).max(64);
            for pair in pts.windows(2) {
                let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
                let n = ((x1 - x0).abs().max((y1 - y0).abs()) * side / 130 / 32).max(1);
                for i in 0..=n {
                    let (px, py) = (at(x0 * (n - i) + x1 * i) / n, at(y0 * (n - i) + y1 * i) / n);
                    self.rect(r[0] + px - dot / 2, r[1] + py - dot / 2, dot, dot, 0xFFFF_FFFF);
                }
            }
        } else {
            self.outline(r, radius, 0xFFFF_FFFF, if off { OFF } else { LINE });
        }
    }

    // つまみの位置（0〜65536）。input range、progress、meter
    fn fraction(&self, node: NodeId, value: Option<&str>, middle: bool) -> Option<i64> {
        let num = |v: Option<&str>| v.and_then(|v| v.trim().parse::<f64>().ok());
        let doc = self.doc;
        let (min, max) = if middle { (num(doc.attr(node, names::MIN)).unwrap_or(0.0), num(doc.attr(node, names::MAX)).unwrap_or(100.0)) } else { (num(doc.attr(node, names::MIN)).unwrap_or(0.0), num(doc.attr(node, names::MAX)).unwrap_or(1.0)) };
        let v = match num(value) {
            Some(v) => v,
            None if middle => min + (max - min) / 2.0,
            None => return None,
        };
        Some(if max > min { (((v - min) / (max - min)).clamp(0.0, 1.0) * 65536.0) as i64 } else { 0 })
    }

    /// 中身の範囲（x, y, w, h）に、画像や部品を描く。字の基線（ページの座標。なければ UNSET）を返す
    #[inline(never)]
    pub(crate) fn replaced_draw(&mut self, node: NodeId, st: Style<'a>, k: Repl, x: i32, y: i32, w: i32, h: i32) -> i32 {
        if w <= 0 || h <= 0 {
            // 大きさがまだ分からない画像は、読めたら並べ直す
            if k == Repl::Img && self.img_natural(node).is_none() {
                let src = self.img_src(node);
                self.image_size_needed(src, y, h.max(0));
            }
            return UNSET;
        }
        let doc = self.doc;
        let one = self.node_one(node);
        // 部品は、リンクと同じように選べる（href は空）
        if matches!(k, Repl::Input | Repl::Textarea | Repl::Select) && self.mute == 0 && self.enabled(node) {
            let link = self.new_link(node);
            self.link_rect(link, x, y, w, h);
        }
        match k {
            Repl::Img => {
                // 場所だけ取る。読めていれば、描く側がここに画像を描く
                let src = self.img_src(node);
                let width_set = !matches!(st.size.width, Len::Auto);
                let height_set = !matches!(st.size.height, Len::Auto);
                let sized = width_set && height_set && st.border.object_fit == engine::css::ObjectFit::Fill;
                if !sized && self.img_natural(node).is_none() {
                    self.image_size_needed(src, y, h);
                }
                let natural = self.img_natural(node);
                self.fitted(st, Cow::Borrowed(src), natural, [x, y, w, h]);
                self.link_rect(self.cur_link, x, y, w, h);
            }
            Repl::Svg => {
                // 部分木を画像にして描く。作れなければ何も描かない
                if self.mute == 0 && w > 0 && h > 0 {
                    let s = one as f32;
                    if let Some(image) = self.svg_image(node, w as f32 / s, h as f32 / s) {
                        self.place_image(image, x, y, w, h, false);
                    }
                }
                self.link_rect(self.cur_link, x, y, w, h);
            }
            Repl::Media => {
                let tag = self.doc.tag(node);
                if tag == names::IFRAME && self.mute == 0 {
                    self.image_owned(live_image(node), x, y, w, h);
                }
                if matches!(tag, names::OBJECT | names::EMBED) && self.mute == 0 {
                    if let Some(src) = self.object_src(node) {
                        let natural = self.media_size(node);
                        if natural.is_none() {
                            self.image_size_needed(src, y, h);
                        }
                        self.fitted(st, Cow::Borrowed(src), natural, [x, y, w, h]);
                    }
                }
                if matches!(tag, names::CANVAS | names::VIDEO) {
                    if self.mute == 0 {
                        let name = live_image(node);
                        match doc.attr(node, names::POSTER).filter(|s| tag == names::VIDEO && !s.trim().is_empty() && self.m.image_size(&name).is_none()) {
                            Some(poster) => {
                                let natural = self.poster_size(node);
                                // 大きさが分からないと object-fit が効かないので、読んでもらう
                                if natural.is_none() {
                                    self.image_size_needed(poster.trim(), y, h);
                                }
                                self.fitted(st, Cow::Borrowed(poster.trim()), natural, [x, y, w, h]);
                            }
                            None => {
                                let natural = self.media_size(node);
                                self.fitted(st, Cow::Owned(name), natural, [x, y, w, h]);
                            }
                        }
                    }
                }
                self.link_rect(self.cur_link, x, y, w, h);
            }
            Repl::Input => {
                let ty = self.input_type(node);
                let is = |s: &str| ty.eq_ignore_ascii_case(s);
                let native = st.boxs.appearance != engine::css::Appearance::None;
                if is("checkbox") || is("radio") {
                    self.check_box(node, [x, y, w, h], is("radio"));
                    return y + h;
                }
                if is("image") {
                    let src = self.img_src(node);
                    let natural = self.img_natural(node);
                    self.fitted(st, Cow::Borrowed(src), natural, [x, y, w, h]);
                    return UNSET;
                }
                if is("color") {
                    let color = doc.user_value(node).or_else(|| doc.attr(node, names::VALUE)).and_then(|v| u32::from_str_radix(v.strip_prefix('#')?, 16).ok()).unwrap_or(0);
                    self.rect(x + 2 * one, y + 3 * one, w - 4 * one, h - 6 * one, 0xFF00_0000 | color & 0xFF_FFFF);
                    return UNSET;
                }
                if is("range") {
                    if native {
                        let at = self.fraction(node, doc.user_value(node).or_else(|| doc.attr(node, names::VALUE)), true).unwrap_or(0);
                        let color = if self.enabled(node) { ACCENT } else { OFF };
                        let knob = 16 * one;
                        let cx = ((w - knob).max(0) as i64 * at >> 16) as i32;
                        let (ty, th) = (y + h / 2 - 4 * one, 8 * one);
                        self.outline([x, ty, w, th], 4 * one, TRACK, 0xFFB2_B2B2);
                        self.pill([x, ty, cx + knob / 2, th], 4 * one, color);
                        self.pill([x + cx, y + h / 2 - knob / 2, knob, knob], knob / 2, color);
                    }
                    return UNSET;
                }
                if is("file") {
                    let ja = doc.children(doc.root()).find(|&n| doc.kind(n) == NodeKind::Element).and_then(|e| doc.attr(e, names::LANG)).is_some_and(|l| l.starts_with("ja"));
                    let (choose, none) = if ja { ("ファイルを選択", "選択されていません") } else { ("Choose File", "No file chosen") };
                    let font = self.font(st.text);
                    let bw = (self.str_width(font, choose) + 16 * one).min(w);
                    self.outline([x, y, bw, h], 3 * one, TRACK, LINE);
                    let base = self.line_text(st, choose, [x, y, bw, h], engine::css::TextAlign::Center, None, 0);
                    let name = doc.user_value(node).filter(|v| !v.is_empty()).unwrap_or(none);
                    self.line_text(st, name, [x + bw + 4 * one, y, w - bw - 4 * one, h], engine::css::TextAlign::Left, None, 0);
                    return base;
                }
                if is("submit") || is("button") || is("reset") {
                    return self.line_text(st, self.input_label(node), [x, y, w, h], st.text.text_align, None, 0);
                }
                let value = doc.user_value(node).or_else(|| doc.attr(node, names::VALUE)).filter(|v| !v.is_empty());
                let hidden = value.filter(|_| is("password")).map(|v| "•".repeat(v.chars().count()));
                let Some(v) = value else {
                    let hint = doc.attr(node, names::PLACEHOLDER).unwrap_or("");
                    // 行の高さは入力欄のもの、色や字は ::placeholder のもの
                    let pst = self.styles.pseudo(node, Pseudo::Placeholder).unwrap_or(st);
                    let align = pst.text.text_align;
                    if pst.boxs.opacity > 0 && pst.boxs.display != Display::None && pst.text.visibility == Visibility::Visible {
                        self.faded_text(pst, hint, [x, y, w, h], align);
                    }
                    self.note_field(node, st, [x, y, w, h], false);
                    return self.line_text(st, "", [x, y, w, h], align, None, 0);
                };
                self.note_field(node, st, [x, y, w, h], false);
                let shift = self.px(doc.scroll_offset(node).0);
                return self.line_text(st, hidden.as_deref().unwrap_or(v), [x, y, w, h], st.text.text_align, Some(node), shift);
            }
            Repl::Textarea => {
                let own = doc.first_child(node).filter(|&c| doc.kind(c) == NodeKind::Text).map(|c| doc.text(c)).unwrap_or("");
                let value = doc.user_value(node).unwrap_or(own);
                let hint = value.is_empty().then(|| doc.attr(node, names::PLACEHOLDER)).flatten();
                let own = st;
                let (st, s) = match hint {
                    Some(hint) => (self.styles.pseudo(node, Pseudo::Placeholder).unwrap_or(st), hint),
                    None => (st, value),
                };
                let r = Self::px_rect(x, y, w, h);
                self.out.entries.push(Entry { top: r.y, bottom: r.y + r.h, item: Item::PushClip { rect: r } });
                let prev = (self.cur_link, self.cur_deco, self.src);
                (self.cur_link, self.cur_deco) = (NONE, NO_DECO);
                if hint.is_none() {
                    self.note_field(node, own, [x, y, w, h], true);
                    self.src = (node.index() as u32, 0);
                }
                let mut fl = Flow::new(x, w, y - self.px(doc.scroll_offset(node).1), false);
                // 字は切り抜きの中に続けて置く（印を置かない）
                let flat = core::mem::replace(&mut self.flat, true);
                self.flow_str(st, s, &mut fl);
                self.flat = flat;
                (self.cur_link, self.cur_deco, self.src) = prev;
                self.out.entries.push(Entry { top: r.y, bottom: r.y + r.h, item: Item::PopClip });
                if hint.is_some() {
                    self.note_field(node, own, [x, y, w, h], true);
                }
            }
            Repl::Select => {
                let (l, r) = self.select_room(st);
                let base = self.line_text(st, self.select_label(node), [x + l, y, w - l - r, h], st.text.text_align, None, 0);
                if r > 0 {
                    self.chevron(x + w - 10 * one, y + h / 2, one, argb(st.text.color));
                }
                return base;
            }
            Repl::Gauge => {
                if st.boxs.appearance != engine::css::Appearance::None && !st.border.authored {
                    let bar = (h / 2).max(one);
                    let r = [x, y + (h - bar) / 2, w, bar];
                    self.outline(r, bar / 2, TRACK, 0xFFB2_B2B2);
                    let at = self.fraction(node, doc.attr(node, names::VALUE), false);
                    let at = if at.is_none() && doc.tag(node) == names::METER { Some(0) } else { at };
                    if let Some(at) = at.filter(|&at| at > 0) {
                        let color = if doc.tag(node) == names::METER { 0xFF10_7C10 } else { ACCENT };
                        self.pill([r[0], r[1], ((w as i64 * at) >> 16) as i32, bar], bar / 2, color);
                    }
                }
            }
        }
        UNSET
    }

    // 不透明度つきの 1 行の字（::placeholder）
    fn faded_text(&mut self, st: Style<'a>, s: &str, r: [i32; 4], align: engine::css::TextAlign) {
        let alpha = (st.boxs.opacity.clamp(0, 65536) as i64 * 255 >> 16) as u32;
        let rect = Self::px_rect(r[0], r[1], r[2], r[3]);
        let fade = alpha < 255 && !s.is_empty();
        if fade {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PushOpacity { rect, alpha, transform: NONE } });
        }
        self.line_text(st, s, r, align, None, 0);
        if fade {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PopClip });
        }
    }
}
