// 拡大して描く変換した絵: 組（PushOpacity から PopClip まで）を k 倍にした表示リストを作る。
// 絵を 1 倍で描いてから引き伸ばすと、字や線がぼける。k 倍の大きさで描いてから写す
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use layout::{BoxShadow, DisplayList, Entry, Filter, Gradient, GradientShape, Item, Rect, Shape, Transform};

const NONE: u32 = u32::MAX;

/// 拡大した組。list の entries[0] が元の PushOpacity（変換は外してある）、最後が PopClip
pub struct Zoomed {
    pub list: DisplayList,
    /// 元の変換の filter を拡大したもの（list.filters の (始まり, 数)）
    pub filter: (u32, u32),
    /// 選んでいる字（list.text の byte の範囲）を、拡大した list.text の上に写したもの
    pub selection: Vec<(u32, u32)>,
}

fn at(v: i32, k: f64) -> i32 {
    libm_round(v as f64 * k).clamp(i32::MIN as f64 / 2.0, i32::MAX as f64 / 2.0) as i32
}

fn libm_round(v: f64) -> f64 {
    if v < 0.0 { -((-v + 0.5) as i64 as f64) } else { (v + 0.5) as i64 as f64 }
}

fn rect(r: Rect, k: f64) -> Rect {
    let (x0, y0) = (at(r.x, k), at(r.y, k));
    let (x1, y1) = (at(r.x.saturating_add(r.w), k), at(r.y.saturating_add(r.h), k));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

fn u16s<const N: usize>(v: [u16; N], k: f64) -> [u16; N] {
    v.map(|v| (v as f64 * k + 0.5).min(u16::MAX as f64) as u16)
}

struct Builder<'a> {
    from: &'a DisplayList,
    to: DisplayList,
    k: f64,
    shapes: BTreeMap<u32, u32>,
    gradients: BTreeMap<u32, u32>,
    shadows: BTreeMap<u32, u32>,
    copies: Vec<(u32, u32, u32)>, // (元の start, len, 写した先の start)
}

impl Builder<'_> {
    // list.text の start から len byte を、拡大した表示リストの text へ写す
    fn text(&mut self, start: u32, len: u32) -> Option<u32> {
        let part = self.from.text.get(start as usize..start.checked_add(len)? as usize)?;
        let at = self.to.text.len() as u32;
        self.to.text.push_str(part);
        self.copies.push((start, len, at));
        Some(at)
    }

    fn filters(&mut self, (start, len): (u32, u32)) -> Option<(u32, u32)> {
        let list = self.from.filters.get(start as usize..start.checked_add(len)? as usize)?;
        let k = self.k;
        let first = self.to.filters.len() as u32;
        for f in list {
            let made = match *f {
                Filter::Color(m) => Filter::Color(m),
                Filter::Blur(s) => Filter::Blur((s as f64 * k + 0.5) as u32),
                Filter::Shadow { dx, dy, blur, color } => Filter::Shadow { dx: at(dx, k), dy: at(dy, k), blur: (blur as f64 * k + 0.5) as u32, color },
                Filter::Reference { start, len, bbox, k: kk } => Filter::Reference { start: self.text(start, len)?, len, bbox: bbox.map(|v| v * k as f32), k: kk * k as f32 },
            };
            self.to.filters.push(made);
        }
        Some((first, len))
    }

    fn shape(&mut self, id: u32) -> Option<u32> {
        if id == NONE {
            return Some(NONE);
        }
        if let Some(&n) = self.shapes.get(&id) {
            return Some(n);
        }
        let s = *self.from.shapes.get(id as usize)?;
        let n = self.to.shapes.len() as u32;
        self.to.shapes.push(Shape { radii: u16s(s.radii, self.k), width: u16s(s.width, self.k), gap: u16s(s.gap, self.k), ..s });
        self.shapes.insert(id, n);
        Some(n)
    }

    fn gradient(&mut self, id: u32) -> Option<u32> {
        if let Some(&n) = self.gradients.get(&id) {
            return Some(n);
        }
        let g = self.from.gradients.get(id as usize)?;
        let k = self.k;
        let shape = match g.shape {
            GradientShape::Linear { x, y, dx, dy } => GradientShape::Linear { x: at(x, k), y: at(y, k), dx: at(dx, k), dy: at(dy, k) },
            GradientShape::Radial { x, y, rx, ry } => GradientShape::Radial { x: at(x, k), y: at(y, k), rx: at(rx, k), ry: at(ry, k) },
            GradientShape::Conic { x, y, from } => GradientShape::Conic { x: at(x, k), y: at(y, k), from },
        };
        let n = self.to.gradients.len() as u32;
        self.to.gradients.push(Gradient { shape, repeating: g.repeating, stops: g.stops.clone() });
        self.gradients.insert(id, n);
        Some(n)
    }

    fn shadow(&mut self, id: u32) -> Option<u32> {
        if let Some(&n) = self.shadows.get(&id) {
            return Some(n);
        }
        let s = *self.from.shadows.get(id as usize)?;
        let k = self.k;
        let n = self.to.shadows.len() as u32;
        self.to.shadows.push(BoxShadow { radii: u16s(s.radii, k), dx: at(s.dx, k), dy: at(s.dy, k), blur: (s.blur as f64 * k + 0.5) as u32, spread: at(s.spread, k), ..s });
        self.shadows.insert(id, n);
        Some(n)
    }

    fn transform(&mut self, id: u32) -> Option<u32> {
        if id == NONE {
            return Some(NONE);
        }
        let t = *self.from.transforms.get(id as usize)?;
        let k = self.k as f32;
        let mut m = t.m;
        for v in &mut m[12..15] {
            *v *= k;
        }
        let filter = self.filters(t.filter)?;
        let n = self.to.transforms.len() as u32;
        self.to.transforms.push(Transform { m, persp: [t.persp[0] * k, t.persp[1] * k, t.persp[2] * k], filter, bounds: t.bounds.map(|v| at(v, self.k)), ..t });
        Some(n)
    }

    fn item(&mut self, item: Item) -> Option<Item> {
        let k = self.k;
        Some(match item {
            Item::Rect { rect: r, color } => Item::Rect { rect: rect(r, k), color },
            Item::Underline { rect: r, color, all } => Item::Underline { rect: rect(r, k), color, all },
            Item::Text { x, y, font, color, start, len } => Item::Text { x: at(x, k), y: at(y, k), font: self.font(font), color, start: self.text(start, len)?, len },
            Item::TextShadow { x, y, font, color, start, len, blur } => {
                Item::TextShadow { x: at(x, k), y: at(y, k), font: self.font(font), color, start: self.text(start, len)?, len, blur: (blur as f64 * k + 0.5) as u32 }
            }
            Item::Image { rect: r, image, pixelated } => Item::Image { rect: rect(r, k), image, pixelated },
            Item::ImageSize { image } => Item::ImageSize { image },
            Item::Field { rect: r, node, color, place } => Item::Field { rect: rect(r, k), node, color, place },
            Item::Mask { rect: r, image, color } => Item::Mask { rect: rect(r, k), image, color },
            Item::Gradient { rect: r, gradient } => Item::Gradient { rect: rect(r, k), gradient: self.gradient(gradient)? },
            Item::Repeat { rect: r, step, count } => Item::Repeat { rect: rect(r, k), step: step.map(|v| at(v, k)), count },
            Item::PushClip { rect: r } => Item::PushClip { rect: rect(r, k) },
            Item::PopClip => Item::PopClip,
            Item::RRect { rect: r, color, shape, thumb } => Item::RRect { rect: rect(r, k), color, shape: self.shape(shape)?, thumb },
            Item::BoxShadow { rect: r, shadow } => Item::BoxShadow { rect: rect(r, k), shadow: self.shadow(shadow)? },
            Item::RBorder { rect: r, shape, over } => Item::RBorder { rect: rect(r, k), shape: self.shape(shape)?, over },
            Item::PushText { rect: r, n } => Item::PushText { rect: rect(r, k), n },
            Item::PushRound { rect: r, shape } => Item::PushRound { rect: rect(r, k), shape: self.shape(shape)? },
            Item::Backdrop { rect: r, shape, filter } => Item::Backdrop { rect: rect(r, k), shape: self.shape(shape)?, filter: self.filters(filter)? },
            Item::PushOpacity { rect: r, alpha, transform } => Item::PushOpacity { rect: rect(r, k), alpha, transform: self.transform(transform)? },
            // 切り抜く形の文字は、拡大に対応していない
            Item::Masked { .. } | Item::MaskLayer { .. } => return None,
            Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => item,
        })
    }

    fn font(&self, mut f: layout::FontSpec) -> layout::FontSpec {
        f.px = (f.px as f64 * self.k + 0.5).min(u16::MAX as f64) as u16;
        f.letter = (f.letter as f64 * self.k).clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        f.word = (f.word as f64 * self.k).clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        f
    }
}

/// 組 [from, end]（end は対の PopClip）を k 倍にする。対応しない項目があれば None
pub fn scaled(list: &DisplayList, from: usize, end: usize, k: f64, filter: (u32, u32), selection: &[(u32, u32)]) -> Option<Zoomed> {
    if !(k > 1.0 && k <= 16.0) || end >= list.entries.len() || end - from > 1 << 16 {
        return None;
    }
    let mut b = Builder {
        from: list,
        to: DisplayList { images: list.images.clone(), ..DisplayList::default() },
        k,
        shapes: BTreeMap::new(),
        gradients: BTreeMap::new(),
        shadows: BTreeMap::new(),
        copies: Vec::new(),
    };
    let mut entries: Vec<Entry> = Vec::with_capacity(end - from + 1);
    for (n, e) in list.entries[from..=end].iter().enumerate() {
        let item = match (n, e.item) {
            // 根の変換は外す（変換は呼び出し側が掛ける）
            (0, Item::PushOpacity { rect: r, alpha, .. }) => Item::PushOpacity { rect: rect(r, k), alpha, transform: NONE },
            (_, item) => b.item(item)?,
        };
        entries.push(Entry { top: at(e.top, k) - 1, bottom: at(e.bottom, k) + 1, item });
    }
    let filter = b.filters(filter)?;
    b.to.entries = entries;
    let mut chosen = Vec::new();
    for &(old, len, new) in &b.copies {
        let end = old.saturating_add(len);
        let first = selection.partition_point(|r| r.1 <= old);
        for r in selection[first..].iter().take_while(|r| r.0 < end) {
            chosen.push((new + r.0.max(old) - old, new + r.1.min(end) - old));
        }
    }
    Some(Zoomed { list: b.to, filter, selection: chosen })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_rects_and_text_sizes() {
        let r = Rect { x: 10, y: 20, w: 30, h: 40 };
        let font = layout::FontSpec { mono: false, bold: false, italic: false, px: 10, weight: 400, family: 0, vary: 0, features: 0, synth: 3, letter: 0, word: 0, turn: 0, glyphs: Default::default() };
        let mut list = DisplayList::default();
        list.text.push_str("xAb");
        let item = |item| Entry { top: 0, bottom: 100, item };
        list.entries = alloc::vec![
            item(Item::PushOpacity { rect: r, alpha: 255, transform: 0 }),
            item(Item::Rect { rect: r, color: 1 }),
            item(Item::Text { x: 10, y: 30, font, color: 0xFF00_0000, start: 1, len: 2 }),
            item(Item::PopClip),
        ];
        list.transforms.push(Transform { m: [0.0; 16], persp: [0.0; 3], preserve: false, hidden_back: false, in_persp: false, in_space: false, filter: (0, 0), blend: layout::Blend::Normal, isolate: false, bounds: [0; 4] });
        let z = scaled(&list, 0, 3, 2.0, (0, 0), &[(2, 3)]).expect("scaled");
        assert!(matches!(z.list.entries[1].item, Item::Rect { rect, .. } if rect == Rect { x: 20, y: 40, w: 60, h: 80 }));
        let Item::Text { x, font, start, len, .. } = z.list.entries[2].item else { panic!("text") };
        assert_eq!((x, font.px, &z.list.text[start as usize..(start + len) as usize]), (20, 20, "Ab"));
        // 拡大しない倍率は作らない
        assert_eq!(z.selection, [(1, 2)]);
        assert!(scaled(&list, 0, 3, 1.0, (0, 0), &[]).is_none());
    }
}
