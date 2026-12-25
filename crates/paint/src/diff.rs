// 前のページと比べて、描き直す範囲を求める
use alloc::vec::Vec;

use layout::{BoxShadow, DisplayList, Filter, FontSpec, GradientShape, Item, Rect};

use crate::index::{Index, range};
use crate::raster::Bounds;

const NONE: u32 = u32::MAX;
const MOST: usize = 16; // 範囲をこの数までまとめる

/// まとめて比べる単位（項目 1 つか、1 つの絵として描く組）。中身の要約と、描く範囲（ページの座標）
#[derive(Clone, Copy)]
pub struct Unit {
    sum: u64,
    area: Bounds,
}

#[derive(Clone, Copy)]
struct Sum(u64);

impl Sum {
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn all(&mut self, vs: impl IntoIterator<Item = i32>) {
        vs.into_iter().for_each(|v| self.add(v as u32 as u64));
    }

    fn rect(&mut self, r: Rect) {
        self.all([r.x, r.y, r.w, r.h]);
    }

    fn bytes(&mut self, s: &[u8]) {
        self.add(s.len() as u64);
        for c in s.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            self.add(u64::from_le_bytes(b));
        }
    }

    fn font(&mut self, f: FontSpec) {
        let FontSpec { mono, bold, italic, px, weight, family, vary, features, synth, letter, word, turn, glyphs } = f;
        self.all([mono as i32 | (bold as i32) << 1 | (italic as i32) << 2 | (synth as i32) << 8 | (turn as i32) << 16 | (glyphs as i32) << 18, px as i32, weight as i32, family as i32, vary as i32, features as i32, letter as i32, word as i32]);
    }

    fn filters(&mut self, list: &DisplayList, (start, n): (u32, u32)) {
        for f in list.filters.get(start as usize..start as usize + n as usize).unwrap_or_default() {
            match *f {
                Filter::Color(m) => m.iter().for_each(|v| self.add(v.to_bits() as u64)),
                Filter::Blur(s) => self.all([1, s as i32]),
                Filter::Shadow { dx, dy, blur, color } => self.all([2, dx, dy, blur as i32, color as i32]),
                Filter::Reference { start, len, bbox, k } => {
                    self.all([3, len as i32, k.to_bits() as i32]);
                    bbox.iter().for_each(|v| self.add(v.to_bits() as u64));
                    for chunk in list.text.as_bytes().get(start as usize..(start + len) as usize).unwrap_or_default().chunks(8) {
                        let mut b = [0u8; 8];
                        b[..chunk.len()].copy_from_slice(chunk);
                        self.add(u64::from_le_bytes(b));
                    }
                }
            }
        }
    }

    fn shape(&mut self, list: &DisplayList, shape: u32) {
        let Some(s) = list.shapes.get(shape as usize) else { return };
        self.all(s.radii.iter().chain(&s.width).chain(&s.gap).map(|&v| v as i32));
        self.all(s.color.iter().zip(s.style).flat_map(|(&c, k)| [c as i32, k as i32]));
    }

    fn text(&mut self, list: &DisplayList, start: u32, len: u32) {
        self.bytes(list.text.as_bytes().get(start as usize..start as usize + len as usize).unwrap_or_default());
    }

    fn image(&mut self, list: &DisplayList, image: u32) {
        self.bytes(list.images.get(image as usize).map_or(&[], |s| s.as_bytes()));
    }

    fn item(&mut self, list: &DisplayList, at: usize) {
        let entry = &list.entries[at];
        self.all([entry.top, entry.bottom]);
        match entry.item {
            Item::Rect { rect, color } => {
                self.add(1);
                self.rect(rect);
                self.add(color as u64);
            }
            Item::Underline { rect, color, all } => {
                self.add(if all { 102 } else { 101 });
                self.rect(rect);
                self.add(color as u64);
            }
            Item::Text { x, y, font, color, start, len } => {
                self.all([2, x, y, color as i32]);
                self.font(font);
                self.text(list, start, len);
            }
            Item::TextShadow { x, y, font, color, start, len, blur } => {
                self.all([3, x, y, color as i32, blur as i32]);
                self.font(font);
                self.text(list, start, len);
            }
            Item::Image { rect, image, pixelated } => {
                self.all([4, pixelated as i32]);
                self.rect(rect);
                self.image(list, image);
            }
            Item::Mask { rect, image, color } => {
                self.all([5, color as i32]);
                self.rect(rect);
                self.image(list, image);
            }
            Item::Gradient { rect, gradient } => {
                self.add(6);
                self.rect(rect);
                let Some(g) = list.gradients.get(gradient as usize) else { return };
                match g.shape {
                    GradientShape::Linear { x, y, dx, dy } => self.all([1, x, y, dx, dy]),
                    GradientShape::Radial { x, y, rx, ry } => self.all([2, x, y, rx, ry]),
                    GradientShape::Conic { x, y, from } => self.all([3, x, y, from]),
                }
                self.add(g.repeating as u64);
                self.all(g.stops.iter().flat_map(|&(at, color)| [at, color as i32]));
            }
            Item::Repeat { rect, step, count } => {
                self.all([7, step[0], step[1], count[0] as i32, count[1] as i32]);
                self.rect(rect);
            }
            Item::PushClip { rect } => {
                self.add(8);
                self.rect(rect);
            }
            Item::PopClip => self.add(9),
            Item::RRect { rect, color, shape, .. } => {
                self.all([10, color as i32]);
                self.rect(rect);
                self.shape(list, shape);
            }
            Item::BoxShadow { rect, shadow } => {
                self.add(11);
                self.rect(rect);
                let Some(s) = list.shadows.get(shadow as usize) else { return };
                let BoxShadow { radii, color, dx, dy, blur, spread, inset } = *s;
                self.all(radii.map(|v| v as i32));
                self.all([color as i32, dx, dy, blur as i32, spread, inset as i32]);
            }
            Item::RBorder { rect, shape, over } => {
                self.all([12, over as i32]);
                self.rect(rect);
                self.shape(list, shape);
            }
            Item::PushText { rect, n } => {
                self.all([13, n as i32]);
                self.rect(rect);
            }
            Item::PushRound { rect, shape } => {
                self.add(14);
                self.rect(rect);
                self.shape(list, shape);
            }
            Item::Backdrop { rect, shape, filter } => {
                self.add(15);
                self.rect(rect);
                self.shape(list, shape);
                self.filters(list, filter);
            }
            Item::PushOpacity { rect, alpha, transform } => {
                self.all([16, alpha as i32]);
                self.rect(rect);
                let Some(t) = list.transforms.get(transform as usize) else { return };
                t.m.iter().chain(&t.persp).for_each(|v| self.add(v.to_bits() as u64));
                self.all([t.preserve as i32 | (t.hidden_back as i32) << 1 | (t.in_space as i32) << 2 | (t.in_persp as i32) << 3, t.blend as i32]);
                self.filters(list, t.filter);
            }
            Item::Masked { rect, start, len, even, layers } => {
                self.all([17, even as i32, layers as i32]);
                self.rect(rect);
                self.text(list, start, len);
            }
            Item::MaskLayer { len, op } => self.all([18, len as i32, op as i32]),
            Item::ImageSize { .. } | Item::Field { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => {}
        }
    }
}

// 項目が描く範囲（ページの座標。字の幅は多めに見る）
pub fn area(list: &DisplayList, at: usize) -> Bounds {
    let entry = &list.entries[at];
    let (y0, y1) = range(entry);
    let of = |r: Rect, by: i32| (r.x.saturating_sub(by), r.x.saturating_add(r.w.max(0)).saturating_add(by));
    let chars = |x: i32, font: FontSpec, len: u32, by: i32| {
        let px = font.px.max(12) as i32;
        if font.turn != 0 {
            return (x.saturating_sub(px * 2 + by), x.saturating_add(px * 2 + by));
        }
        (x.saturating_sub(px + by), x.saturating_add((len as i32).saturating_add(2).saturating_mul(px * 2)).saturating_add(by))
    };
    let (x0, x1) = match entry.item {
        Item::Rect { rect, .. }
        | Item::Underline { rect, .. }
        | Item::RRect { rect, .. }
        | Item::RBorder { rect, .. }
        | Item::Repeat { rect, .. }
        | Item::Backdrop { rect, .. }
        | Item::PushText { rect, .. }
        | Item::Image { rect, .. }
        | Item::Mask { rect, .. }
        | Item::Gradient { rect, .. } => of(rect, 0),
        Item::Text { x, font, len, .. } => chars(x, font, len, 0),
        Item::TextShadow { x, font, len, blur, .. } => chars(x, font, len, (blur as i32).saturating_mul(3) / 32 + 2),
        Item::BoxShadow { rect, shadow } => {
            let dx = list.shadows.get(shadow as usize).map_or(0, |s| s.dx.abs() / 16 + 1);
            let out = rect.y.saturating_sub(entry.top).max(entry.bottom.saturating_sub(rect.y.saturating_add(rect.h))).max(0);
            of(rect, out.saturating_add(dx))
        }
        Item::PushOpacity { rect, transform, .. } => match list.transforms.get(transform as usize) {
            Some(t) => (rect.x.saturating_add(t.bounds[0]), rect.x.saturating_add(t.bounds[2])),
            None => of(rect, 0),
        },
        _ => (0, 0),
    };
    Bounds { x0, y0, x1, y1 }
}

// 組の始まり at の、対の PopClip の場所
pub fn close(list: &DisplayList, at: usize) -> usize {
    let mut depth = 0;
    for (i, e) in list.entries.iter().enumerate().skip(at) {
        match e.item {
            Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } | Item::PushText { .. } => depth += 1,
            Item::PopClip if depth <= 1 => return i,
            Item::PopClip => depth -= 1,
            _ => {}
        }
    }
    list.entries.len()
}

/// 比べる単位に分ける
pub fn units(list: &DisplayList, index: &Index) -> Vec<Unit> {
    let mut out = Vec::with_capacity(list.entries.len());
    // 今の組（角丸の切り抜きと不透明度）の要約。中身のそれぞれに混ぜる
    let mut around = alloc::vec![0x9E37_79B9_7F4A_7C15u64];
    let mut at = 0;
    while at < list.entries.len() {
        let item = list.entries[at].item;
        let outer = around.last().copied().unwrap_or(0);
        let mut sum = Sum(outer);
        let masked = || matches!(list.entries.get(at + 1).map(|e| e.item), Some(Item::Masked { .. }));
        let end = match item {
            Item::PopClip => {
                around.pop();
                at += 1;
                continue;
            }
            Item::PushClip { .. } => {
                around.push(outer);
                at += 1;
                continue;
            }
            Item::PushOpacity { transform, .. } if transform != NONE || masked() => close(list, at),
            Item::PushText { .. } => close(list, at),
            Item::PushRound { .. } | Item::PushOpacity { .. } => {
                sum.item(list, at);
                around.push(sum.0);
                at += 1;
                continue;
            }
            Item::Repeat { .. } => at + 1,
            Item::ImageSize { .. } | Item::Field { .. } => {
                at += 1;
                continue;
            }
            _ => at,
        };
        let clip = index.clip(at as u32);
        let area = area(list, at).and(clip);
        if !area.is_empty() {
            sum.all([clip.x0, clip.y0, clip.x1, clip.y1]);
            (at..=end.min(list.entries.len() - 1)).for_each(|i| sum.item(list, i));
            out.push(Unit { sum: sum.0, area });
        }
        at = end + 1;
    }
    out
}

/// old から new に変わったときに描き直す範囲。view の中だけ
pub fn changed(old: &[Unit], new: &[Unit], view: Bounds) -> Vec<Bounds> {
    let mut out = Vec::new();
    let head = old.iter().zip(new).take_while(|(a, b)| a.sum == b.sum).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a.sum == b.sum).count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let mut add = |u: &Unit| join(&mut out, u.area.and(view));
    // 同じものを、順を守って対にする。対にならないものを描き直す
    let mut places: Vec<(u64, u32)> = old.iter().enumerate().map(|(i, u)| (u.sum, i as u32)).collect();
    places.sort_unstable();
    let mut next = 0;
    for u in new {
        let at = places.partition_point(|p| *p < (u.sum, next as u32));
        match places.get(at).filter(|p| p.0 == u.sum) {
            Some(p) => {
                old[next..p.1 as usize].iter().for_each(&mut add);
                next = p.1 as usize + 1;
            }
            None => add(u),
        }
    }
    old[next..].iter().for_each(&mut add);
    out
}

fn size(b: Bounds) -> i64 {
    (b.x1 as i64 - b.x0 as i64) * (b.y1 as i64 - b.y0 as i64)
}

// 範囲を足す。囲んでもあまり広がらないものは 1 つにまとめる
fn join(out: &mut Vec<Bounds>, mut b: Bounds) {
    if b.is_empty() {
        return;
    }
    loop {
        let best = out.iter().enumerate().map(|(i, o)| (size(o.around(b)) - size(*o) - size(b), i)).min();
        match best {
            Some((more, i)) if more <= size(b).min(size(out[i])) / 2 + 1024 || out.len() >= MOST => b = b.around(out.swap_remove(i)),
            _ => break,
        }
    }
    out.push(b);
}

/// 下の画素を使うもの（backdrop-filter）の場所
pub fn backdrops(list: &DisplayList, index: &Index) -> Vec<Bounds> {
    if !list.entries.iter().any(|e| matches!(e.item, Item::Backdrop { .. })) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < list.entries.len() {
        let end = match list.entries[at].item {
            Item::PushOpacity { transform, .. } if transform != NONE => close(list, at).min(list.entries.len() - 1),
            _ => at,
        };
        if list.entries[at..=end].iter().any(|e| matches!(e.item, Item::Backdrop { .. })) {
            out.push(area(list, at).and(index.clip(at as u32)));
        }
        at = end + 1;
    }
    out
}

/// 重なる範囲のうち、別々に描くより、囲む 1 つの範囲を描く方が狭いものをまとめる
pub fn merge(regions: &mut Vec<Bounds>) {
    let size = |b: Bounds| (b.x1 - b.x0) as i64 * (b.y1 - b.y0) as i64;
    let mut at = 0;
    while at < regions.len() {
        let region = regions[at];
        let near = |other: &Bounds| size(region.around(*other)) <= size(region) + size(*other);
        match regions[at + 1..].iter().position(near) {
            Some(next) => {
                regions[at] = region.around(regions.swap_remove(at + 1 + next));
                at = 0; // 広がったので、前のものとも比べ直す
            }
            None => at += 1,
        }
    }
}

/// 範囲が下の画素を使うものに掛かるなら、その全体まで広げる
pub fn cover(mut b: Bounds, backdrops: &[Bounds]) -> Bounds {
    loop {
        let wider = backdrops.iter().filter(|d| !d.and(b).is_empty()).fold(b, |b, d| b.around(*d));
        if wider == b {
            return b;
        }
        b = wider;
    }
}
