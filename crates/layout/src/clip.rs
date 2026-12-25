// clip-path・clip と、要素全体にかける mask
use alloc::format;
use alloc::string::String;

use engine::css::{BoxArea, ClipPart, Image, Len, Position};

use crate::image::BgBoxes;
use crate::*;

const HALF_SQRT: f32 = 0.707_106_77;

impl<'a> Lay<'a> {
    /// 中身ごと切り抜くか、マスクをかける箱か
    pub(crate) fn masked(&self, node: NodeId, st: Style<'a>) -> bool {
        self.clip_parts(st).is_some() || self.clip_ref(st).is_some() || self.group_mask(node, st)
    }

    /// clip-path: url(#id) の id
    fn clip_ref(&self, st: Style<'a>) -> Option<&'a str> {
        let id = st.border.clip_path;
        match self.styles.0.clip_shape(id).get(1) {
            Some(&ClipPart::Url(u)) if id != 0 => self.styles.string(u).trim().strip_prefix('#'),
            _ => None,
        }
    }

    /// 効く形。参照先のある clipPath は扱わない
    fn clip_parts(&self, st: Style<'a>) -> Option<&'a [ClipPart]> {
        let b = st.border;
        let out = matches!(st.boxs.position, Position::Absolute | Position::Fixed);
        let id = if b.clip_path != 0 { b.clip_path } else if out { b.clip } else { 0 };
        let parts = self.styles.0.clip_shape(id);
        (id != 0 && !matches!(parts.get(1), Some(ClipPart::Url(_)))).then_some(parts)
    }

    /// マスクの i 番目の層。文書の <mask> を指すものも含む
    fn mask_layer(&self, st: Style<'a>, i: usize) -> Option<engine::css::ImageLayer> {
        let layer = self.styles.mask_layer(st.border, i)?;
        match layer.image {
            Image::None => None,
            _ => Some(layer),
        }
    }

    /// 中身ごとマスクをかけるか（背景色だけのアイコンは has_mask）
    fn group_mask(&self, node: NodeId, st: Style<'a>) -> bool {
        let n = self.styles.images(st.border.mask_image).len().min(16);
        n > 0 && !self.has_mask(node, st) && (0..n).any(|i| self.mask_layer(st, i).is_some())
    }

    /// 組の始まり（at の PushOpacity）の後ろに、切り抜く形とマスクの層を入れる。入れた数を返す
    #[inline(never)]
    pub(crate) fn mask_end(&mut self, at: usize, node: NodeId, st: Style<'a>, b: &BgBoxes) -> u32 {
        let [x, y, w, h] = b.border;
        let rect = Self::px_rect(x, y, w, h);
        let (start, mut len) = (self.out.text.len() as u32, 0);
        let mut even = false;
        if let Some(parts) = self.clip_parts(st) {
            let (d, e) = self.clip_text(st, parts, b, (rect.x as f32, rect.y as f32));
            even = e;
            // 空の形は、全部を切り抜く
            self.out.text.push_str(if d.is_empty() { "Z" } else { &d });
            len = self.out.text.len() as u32 - start;
            self.src_next = NONE;
        }
        let first = self.out.entries.len();
        let Some(&Entry { top, bottom, .. }) = self.out.entries.get(at) else { return 0 };
        self.out.entries.push(Entry { top, bottom, item: Item::Masked { rect, start, len, even, layers: 0 } });
        let clip_ref = self.clip_ref(st);
        if self.group_mask(node, st) {
            let styles = self.styles;
            let n = styles.images(st.border.mask_image).len().min(16);
            for i in (0..n).rev() {
                let Some(layer) = self.mask_layer(st, i) else { continue };
                let op = styles.mask_composite(st.border, i) as u8;
                let mark = self.out.entries.len();
                self.out.entries.push(Entry { top, bottom, item: Item::MaskLayer { len: 0, op } });
                let area = b.of(layer.origin);
                self.clipped(st, b, layer.clip, |s, clip| {
                    if let Image::Url(id) = layer.image
                        && let Some(id) = styles.string(id).trim().strip_prefix('#')
                    {
                        s.reference_layer(node, "mask", id, area);
                    } else if let Image::Gradient(id) = layer.image {
                        s.gradient_layer(id, layer, area, clip, st.text.color);
                    } else {
                        s.image_layer(layer, area, clip, None, st);
                    }
                });
                let len = (self.out.entries.len() - mark - 1) as u32;
                self.out.entries[mark].item = Item::MaskLayer { len, op };
            }
        }
        if let Some(id) = clip_ref {
            // 切り抜きの形は、最後に重ねる層（共通部分）にする
            let mark = self.out.entries.len();
            let op = if mark > first + 1 { 2 } else { 0 };
            self.out.entries.push(Entry { top, bottom, item: Item::MaskLayer { len: 0, op } });
            self.reference_layer(node, "clip-path", id, b.border);
            let len = (self.out.entries.len() - mark - 1) as u32;
            self.out.entries[mark].item = Item::MaskLayer { len, op };
        }
        let count = self.out.entries.len() - first;
        if let Item::Masked { layers, .. } = &mut self.out.entries[first].item {
            *layers = count as u32 - 1;
        }
        self.out.entries[at + 1..].rotate_right(count);
        count as u32
    }

    /// 文書の clipPath・mask を、area（箱）全体に掛けた絵として置く
    fn reference_layer(&mut self, node: NodeId, attr: &str, id: &str, area: [i32; 4]) {
        let one = self.node_one(node) as f32;
        if let Some(src) = self.svg_reference(node, attr, id, area[2].max(0) as f32 / one, area[3].max(0) as f32 / one) {
            self.image_owned(src, area[0], area[1], area[2], area[3]);
        }
    }

    /// 形を SVG のパスにする。座標は from から（画素）。(パス, 偶奇規則か)
    fn clip_text(&self, st: Style<'a>, parts: &[ClipPart], b: &BgBoxes, from: (f32, f32)) -> (String, bool) {
        let area = match parts.first() {
            Some(&ClipPart::Box(a)) => a,
            _ => BoxArea::BorderBox,
        };
        let [bx, by, bw, bh] = b.of(area);
        let px = |v: i32| v as f32 / 64.0;
        let (x0, y0, w, h) = (px(bx) - from.0, px(by) - from.1, px(bw), px(bh));
        let lx = |l: Len| px(self.len(l, bw).unwrap_or(0));
        let ly = |l: Len| px(self.len(l, bh).unwrap_or(0));
        let radii = match parts.get(2) {
            Some(ClipPart::Radii(r)) => r.map(|[h, v]| [lx(h), ly(v)]),
            _ => [[0.0; 2]; 4],
        };
        let boxed = |x: f32, y: f32, w: f32, h: f32| (round_rect(x0 + x, y0 + y, w, h, radii), false);
        match parts.get(1) {
            None => {
                // 箱だけ。枠の角の丸みに従う
                (round_rect(x0, y0, w, h, [[0.0; 2]; 4]), false)
            }
            Some(&ClipPart::Inset([t, r, b, l])) => {
                let (mut t, mut r, mut b, mut l) = (ly(t), lx(r), ly(b), lx(l));
                // 向かい合う辺が行き過ぎるときは、割合を保って縮める
                if t + b > h && t + b > 0.0 {
                    let k = h / (t + b);
                    (t, b) = (t * k, b * k);
                }
                if l + r > w && l + r > 0.0 {
                    let k = w / (l + r);
                    (l, r) = (l * k, r * k);
                }
                boxed(l, t, w - l - r, h - t - b)
            }
            Some(&ClipPart::Rect([t, r, b, l])) => {
                let or = |l: Len, auto: f32, v: f32| if l == Len::Auto { auto } else { v };
                let (t, r, b, l) = (or(t, 0.0, ly(t)), or(r, w, lx(r)), or(b, h, ly(b)), or(l, 0.0, lx(l)));
                boxed(l, t, r.max(l) - l, b.max(t) - t)
            }
            Some(&ClipPart::Xywh([x, y, w, h])) => boxed(lx(x), ly(y), lx(w), ly(h)),
            Some(&ClipPart::Circle(r, [cx, cy])) => {
                let (cx, cy) = (lx(cx), ly(cy));
                let sides = [cx, cy, w - cx, h - cy].map(f32::abs);
                let r = match r {
                    Len::Auto => sides.into_iter().fold(f32::MAX, f32::min),
                    Len::None => sides.into_iter().fold(0.0, f32::max),
                    r => {
                        let base = crate::xform::sqrt(w * w + h * h) * HALF_SQRT;
                        px(self.len(r, (base * 64.0) as i32).unwrap_or(0)).max(0.0)
                    }
                };
                (round_rect(x0 + cx - r, y0 + cy - r, 2.0 * r, 2.0 * r, [[r; 2]; 4]), false)
            }
            Some(&ClipPart::Ellipse([rx, ry], [cx, cy])) => {
                let (cx, cy) = (lx(cx), ly(cy));
                let side = |l: Len, at: f32, size: f32, len: &dyn Fn(Len) -> f32| match l {
                    Len::Auto => at.abs().min((size - at).abs()),
                    Len::None => at.abs().max((size - at).abs()),
                    l => len(l).max(0.0),
                };
                let (rx, ry) = (side(rx, cx, w, &lx), side(ry, cy, h, &ly));
                (round_rect(x0 + cx - rx, y0 + cy - ry, 2.0 * rx, 2.0 * ry, [[rx, ry]; 4]), false)
            }
            Some(&ClipPart::Polygon(even)) => {
                let mut d = String::new();
                for p in &parts[2..] {
                    if let ClipPart::Point([x, y]) = *p {
                        d.push_str(&format!("{}{:.2} {:.2}", if d.is_empty() { 'M' } else { 'L' }, x0 + lx(x), y0 + ly(y)));
                    }
                }
                d.push('Z');
                (d, even)
            }
            Some(&ClipPart::Path(even, d)) => {
                // 倍率と位置は、パスの前に書いて描く側に渡す
                (format!("*{} {x0:.2} {y0:.2}*{}", self.one(st) as f32 / 64.0, self.styles.string(d)), even)
            }
            _ => (String::new(), false),
        }
    }
}

// 角の丸い長方形のパス。大きさがなければ空
fn round_rect(x: f32, y: f32, w: f32, h: f32, mut r: [[f32; 2]; 4]) -> String {
    if w <= 0.0 || h <= 0.0 {
        return String::new();
    }
    let (x1, y1) = (x + w, y + h);
    // 隣り合う角が重なるときは、同じ割合で縮める
    let mut k = 1.0f32;
    for (a, b, axis, side) in [(0, 1, 0, w), (3, 2, 0, w), (0, 3, 1, h), (1, 2, 1, h)] {
        let sum: f32 = r[a][axis] + r[b][axis];
        if sum > side {
            k = k.min(side / sum);
        }
    }
    for c in &mut r {
        *c = if c[0] <= 0.0 || c[1] <= 0.0 { [0.0; 2] } else { [c[0] * k, c[1] * k] };
    }
    let [tl, tr, br, bl] = r;
    let arc = |c: [f32; 2], x: f32, y: f32| if c[0] > 0.0 { format!("A{:.2} {:.2} 0 0 1 {x:.2} {y:.2}", c[0], c[1]) } else { String::new() };
    format!(
        "M{:.2} {y:.2}H{:.2}{}V{:.2}{}H{:.2}{}V{:.2}{}Z",
        x + tl[0],
        x1 - tr[0],
        arc(tr, x1, y + tr[1]),
        y1 - br[1],
        arc(br, x1 - br[0], y1),
        x + bl[0],
        arc(bl, x, y1 - bl[1]),
        y + tl[1],
        arc(tl, x + tl[0], y)
    )
}
