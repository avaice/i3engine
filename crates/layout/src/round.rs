// 角丸（border-radius）: 半径を箱の大きさで決めて、表示リストの形（Shape）にする
use engine::css::{LineStyle, Style};

use crate::turn::{screen_radii, screen_shape};
use crate::*;

/// 1/64 px を、半径の単位（1/16 px）にして u16 に収める
pub(crate) fn unit(v: i32) -> u16 {
    (v.max(0) / (64 / RADIUS_UNIT)).min(u16::MAX as i32) as u16
}

fn line_kind(s: LineStyle) -> LineKind {
    match s {
        LineStyle::Dotted => LineKind::Dotted,
        LineStyle::Dashed => LineKind::Dashed,
        LineStyle::Double => LineKind::Double,
        LineStyle::Groove => LineKind::Groove,
        LineStyle::Ridge => LineKind::Ridge,
        LineStyle::Inset => LineKind::Inset,
        LineStyle::Outset => LineKind::Outset,
        LineStyle::None | LineStyle::Hidden | LineStyle::Solid => LineKind::Solid,
    }
}

impl<'a> Lay<'a> {
    // 形を、画面の向きにして表に入れる
    fn add_shape(&mut self, s: Shape) -> u32 {
        push_shape(&mut self.out.shapes, screen_shape(self.styles.1, s))
    }

    /// border-radius が 0 でないか
    pub(crate) fn rounded(st: Style<'a>) -> bool {
        st.border.radius != [[Len::ZERO; 2]; 4]
    }

    /// 箱 r（x, y, w, h。1/64 px）の角の半径（1/64 px）。行で分かれた箱（slice）の切れ目の角は丸めない。左上・右上・右下・左下の (横, 縦) を並べた 8 個。
    /// 隣の角と重なるときは、収まる割合までまとめて小さくする（CSS Backgrounds 3 の 5.5）。全部 0 なら None
    #[inline(never)]
    pub(crate) fn radii(&self, st: Style<'a>, r: [i32; 4]) -> Option<[i32; 8]> {
        if !Self::rounded(st) {
            return None;
        }
        let (w, h) = (r[2].max(0), r[3].max(0));
        let mut v = [0i32; 8];
        for c in 0..4 {
            v[c * 2] = self.len(st.border.radius[c][0], w).unwrap_or(0).max(0);
            v[c * 2 + 1] = self.len(st.border.radius[c][1], h).unwrap_or(0).max(0);
            if !self.slice[(c == 1 || c == 2) as usize] {
                (v[c * 2], v[c * 2 + 1]) = (0, 0);
            }
        }
        // 辺ごとの 長さ / 半径の和 の最小（分数で比べる）
        let mut f = (1i64, 1i64);
        for (len, sum) in [
            (w, v[0] as i64 + v[2] as i64),
            (h, v[3] as i64 + v[5] as i64),
            (w, v[6] as i64 + v[4] as i64),
            (h, v[1] as i64 + v[7] as i64),
        ] {
            if sum > len as i64 && (len as i64) * f.1 < f.0 * sum {
                f = (len as i64, sum);
            }
        }
        if f.0 < f.1 {
            for x in &mut v {
                *x = (*x as i64 * f.0 / f.1) as i32;
            }
        }
        // 縦と横のどちらかが 0 の角は角丸にならない
        for c in 0..4 {
            if v[c * 2] == 0 || v[c * 2 + 1] == 0 {
                v[c * 2] = 0;
                v[c * 2 + 1] = 0;
            }
        }
        v.iter().any(|&x| x > 0).then_some(v)
    }

    /// 枠の内側（余白の外側）の角の半径（1/64 px）。なければ全部 0
    #[inline(never)]
    fn radii_inner(&self, st: Style<'a>, r: [i32; 4], bw: &[i32; 4]) -> [i32; 8] {
        let mut v = self.radii(st, r).unwrap_or([0; 8]);
        let sides = [(3, 0), (1, 0), (1, 2), (3, 2)];
        for c in 0..4 {
            v[c * 2] = (v[c * 2] - bw[sides[c].0]).max(0);
            v[c * 2 + 1] = (v[c * 2 + 1] - bw[sides[c].1]).max(0);
            if v[c * 2] == 0 || v[c * 2 + 1] == 0 {
                v[c * 2] = 0;
                v[c * 2 + 1] = 0;
            }
        }
        v
    }

    /// 角丸の形を表に入れて番号を返す。r は枠の外側の箱。inner なら枠の内側（余白の外側）の角の形
    #[inline(never)]
    pub(crate) fn shape_of(&mut self, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], inner: bool) -> Option<u32> {
        let v = self.radii(st, r)?;
        let mut s = Shape::default();
        // 角ごとの、横の辺（左・右）と縦の辺（上・下）の枠線の太さ
        let sides = [(3, 0), (1, 0), (1, 2), (3, 2)];
        for c in 0..4 {
            let (mut rx, mut ry) = (v[c * 2], v[c * 2 + 1]);
            if inner {
                rx = (rx - bw[sides[c].0]).max(0);
                ry = (ry - bw[sides[c].1]).max(0);
                if rx == 0 || ry == 0 {
                    (rx, ry) = (0, 0);
                }
            }
            s.radii[c * 2] = unit(rx);
            s.radii[c * 2 + 1] = unit(ry);
        }
        if s.radii.iter().all(|&x| x == 0) {
            return None;
        }
        Some(self.add_shape(s))
    }

    /// 枠線を 4 辺まとめて 1 つの形で描くなら、その形（角丸、実線でない線、色の違う辺の継ぎ目）。
    /// colors は上右下左（描かない辺は 0）
    #[inline(never)]
    pub(crate) fn border_shape(&mut self, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], colors: [u32; 4]) -> Option<u32> {
        let style = [0, 1, 2, 3].map(|i| line_kind(st.border.style[i]));
        let colors = if st.border.pale { colors.map(|c| if c == 0 { 0 } else { 0xFFEE_EEEE }) } else { colors };
        let drawn = |i: usize| bw[i] > 0 && colors[i] != 0;
        let joint = |i: usize| {
            let k = (i + 1) % 4;
            (drawn(i) || drawn(k)) && bw[i] > 0 && bw[k] > 0 && (colors[i] != colors[k] || colors[i] >> 24 != 255)
        };
        let v = match self.radii(st, r) {
            Some(v) => v,
            None if (0..4).any(|i| drawn(i) && style[i] != LineKind::Solid || joint(i)) || self.gap[1] > 0 => [0; 8],
            None => return None,
        };
        let mut s = Shape::default();
        for (i, x) in v.iter().enumerate() {
            s.radii[i] = unit(*x);
        }
        for i in 0..4 {
            s.width[i] = unit(bw[i]);
        }
        s.color = colors;
        s.style = style;
        s.gap = self.gap;
        Some(self.add_shape(s))
    }

    /// outline の項目。r は枠の外側の箱
    #[inline(never)]
    pub(crate) fn outline_item(&mut self, st: Style<'a>, r: [i32; 4]) -> Entry {
        use engine::css::OutlineStyle as O;
        let b = st.border;
        let w = if b.outline_style == O::Auto { 2 * self.scale } else { self.px(b.outline_width) };
        // 箱より内側へは、箱の半分まで
        let d = (w + self.px(b.outline_offset)).max(-r[2] / 2).max(-r[3] / 2);
        let rect = Self::px_rect(r[0] - d, r[1] - d, r[2] + 2 * d, r[3] + 2 * d);
        let mut s = Shape::default();
        if let Some(v) = self.radii(st, r) {
            for (i, &x) in v.iter().enumerate() {
                s.radii[i] = if x > 0 { unit(x + d) } else { 0 };
            }
        }
        s.width = [unit(w); 4];
        s.color = [argb(b.outline_color); 4];
        s.style = [match b.outline_style {
            O::None | O::Auto | O::Solid => LineKind::Solid,
            O::Dashed => LineKind::Dashed,
            O::Dotted => LineKind::Dotted,
            O::Double => LineKind::Double,
            O::Groove => LineKind::Groove,
            O::Ridge => LineKind::Ridge,
            O::Inset => LineKind::Inset,
            O::Outset => LineKind::Outset,
        }; 4];
        let shape = self.add_shape(s);
        // はみ出す分は、ページの大きさに数えない
        let inner = Self::px_rect(r[0], r[1], r[2], r[3]);
        Entry { top: inner.y, bottom: inner.y + inner.h, item: Item::RBorder { rect, shape, over: true } }
    }

    /// 描く影（外側, 内側）。色が透明なものは除く。先頭がいちばん手前なので、描く順は逆
    fn shadows_of(&self, st: Style<'a>, inset: bool) -> impl Iterator<Item = engine::css::Shadow> + 'a {
        let color = st.text.color;
        let list = if st.border.box_shadow == 0 { &[][..] } else { self.styles.0.shadows(st.border.box_shadow) };
        list.iter().rev().copied().filter(move |s| s.inset == inset && (if s.current { color } else { s.color }).0 & 0xFF != 0)
    }

    /// 箱の影の項目の数 (外側, 内側)。backdrop-filter は、外側の影の前に 1 つ
    #[inline(never)]
    pub(crate) fn shadow_counts(&self, st: Style<'a>) -> (usize, usize) {
        let back = (st.border.backdrop_filter != 0) as usize;
        if st.border.box_shadow == 0 {
            return (back, 0);
        }
        (back + self.shadows_of(st, false).count(), self.shadows_of(st, true).count())
    }

    /// 影の項目。r は枠の外側の箱（1/64 px）、bw は枠線の太さ
    #[inline(never)]
    pub(crate) fn shadow_items(&mut self, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], inset: bool) -> Vec<Entry> {
        let mut out = Vec::new();
        let v = if inset { self.radii_inner(st, r, bw) } else { self.radii(st, r).unwrap_or([0; 8]) };
        let mut radii = [0u16; 8];
        for (i, x) in v.iter().enumerate() {
            radii[i] = unit(*x);
        }
        // 外側は枠の外側、内側は余白の外側
        let b = if inset { [r[0] + bw[3], r[1] + bw[0], r[2] - bw[1] - bw[3], r[3] - bw[0] - bw[2]] } else { r };
        let rect = Self::px_rect(b[0], b[1], b[2].max(0), b[3].max(0));
        let u = |l: Len, s: &Self| s.len(l, 0).unwrap_or(0) * RADIUS_UNIT / 64;
        if st.border.backdrop_filter != 0 && !inset {
            let shape = self.add_shape(Shape { radii, ..Shape::default() });
            let mut list = core::mem::take(&mut self.out.filters);
            let scale = self.scale as f32 / 64.0;
            let len = |l: Len| self.len(l, 0).unwrap_or(0);
            let (filter, _) = crate::xform::filters(self.styles.filters(st.border.backdrop_filter), st.text.color, scale, len, &[], &mut list);
            self.out.filters = list;
            out.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Backdrop { rect, shape, filter } });
        }
        let list: Vec<_> = self.shadows_of(st, inset).collect();
        for sh in list {
            let color = argb(if sh.current { st.text.color } else { sh.color });
            let s = BoxShadow {
                radii: screen_radii(self.styles.1, radii),
                color,
                dx: u(sh.offset[0], self),
                dy: u(sh.offset[1], self),
                blur: u(sh.blur, self).max(0) as u32,
                spread: u(sh.spread, self),
                inset,
            };
            // 描く範囲（画素）
            let m = (s.blur as i32 * 3 / 2 + s.spread.abs() + RADIUS_UNIT - 1) / RADIUS_UNIT + 2;
            let (top, bottom) = if inset {
                (rect.y, rect.y + rect.h)
            } else {
                let (dy, d) = ((s.dy / RADIUS_UNIT) as i32, m);
                ((rect.y + dy - d).min(rect.y), (rect.y + rect.h + dy + d).max(rect.y + rect.h))
            };
            let shadow = push_shadow(&mut self.out.shadows, s);
            out.push(Entry { top, bottom, item: Item::BoxShadow { rect, shadow } });
        }
        out
    }
}
