// 縦書き: 箱の中は、行が上から下へ並ぶ論理の座標で並べ、並べ終えてから外の座標に移す。
// 角丸・影・グラデーションなどの表の中身は、どの座標で並べている間も、画面の向きのまま持つ。
use engine::css::{Align, Axes, Direction, Display, Style, TextOrientation, WritingMode};
use engine::NodeId;

use crate::display::Glyphs;
use crate::*;

/// 90 度単位の向きの変更と、画素の移動。x' = a x + b y + dx、y' = c x + d y + dy
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Turn {
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub dx: i32,
    pub dy: i32,
}

impl Turn {
    /// axes の論理の座標を、画面の座標にする
    pub fn of(axes: Axes) -> Turn {
        let (a, b, c, d) = match axes {
            Axes::Down => (1, 0, 0, 1),
            Axes::Left => (0, -1, 1, 0),
            Axes::Right => (0, 1, 1, 0),
            Axes::RightUp => (0, 1, -1, 0),
        };
        Turn { a, b, c, d, dx: 0, dy: 0 }
    }

    /// from の座標を to の座標にする
    pub fn between(from: Axes, to: Axes) -> Turn {
        let (f, t) = (Turn::of(from), Turn::of(to));
        // 向きだけなら、逆は転置
        Turn { a: t.a * f.a + t.c * f.c, b: t.a * f.b + t.c * f.d, c: t.b * f.a + t.d * f.c, d: t.b * f.b + t.d * f.d, dx: 0, dy: 0 }
    }

    /// 横と縦が入れ替わるか
    pub fn crosses(&self) -> bool {
        self.a == 0
    }

    pub fn way(&self, (x, y): (i32, i32)) -> (i32, i32) {
        (self.a * x + self.b * y, self.c * x + self.d * y)
    }

    pub fn point(&self, p: (i32, i32)) -> (i32, i32) {
        let (x, y) = self.way(p);
        (x.saturating_add(self.dx), y.saturating_add(self.dy))
    }

    pub fn size<T>(&self, (w, h): (T, T)) -> (T, T) {
        if self.crosses() { (h, w) } else { (w, h) }
    }

    /// 始まりと終わりの角（x0, y0, x1, y1）。空なら空のまま
    pub fn span(&self, r: [i32; 4]) -> [i32; 4] {
        if r[0] > r[2] || r[1] > r[3] {
            return incr::NO_OVER;
        }
        let (p, q) = (self.point((r[0], r[1])), self.point((r[2], r[3])));
        [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]
    }

    pub fn rect(&self, r: Rect) -> Rect {
        let (x, y) = self.point((r.x, r.y));
        let (w, h) = self.way((r.w, r.h));
        Rect { x: x.min(x.saturating_add(w)), y: y.min(y.saturating_add(h)), w: w.abs(), h: h.abs() }
    }

    /// 移動のない向きで、1/64 画素の箱（x, y, w, h）を写す
    pub fn quad(&self, [x, y, w, h]: [i32; 4]) -> [i32; 4] {
        let r = self.rect(Rect { x, y, w, h });
        [r.x, r.y, r.w, r.h]
    }

    /// 記録に入れる番号（1〜8）
    pub fn code(&self) -> u8 {
        let (s, t) = if self.crosses() { (self.b, self.c) } else { (self.a, self.d) };
        1 + (self.crosses() as u8) * 4 + (s < 0) as u8 * 2 + (t < 0) as u8
    }

    pub fn from_code(code: u8, dx: i32, dy: i32) -> Turn {
        let v = code.wrapping_sub(1);
        let (s, t) = (if v & 2 != 0 { -1 } else { 1 }, if v & 1 != 0 { -1 } else { 1 });
        if v & 4 != 0 { Turn { a: 0, b: s, c: t, d: 0, dx, dy } } else { Turn { a: s, b: 0, c: 0, d: t, dx, dy } }
    }
}

/// from の論理の辺の値（上・右・下・左）を、to の論理の辺の順にする
pub(crate) fn sides<T: Copy + Default>(from: Axes, to: Axes, v: [T; 4]) -> [T; 4] {
    let mut screen = [T::default(); 4];
    for (i, s) in from.sides().into_iter().enumerate() {
        screen[s] = v[i];
    }
    to.turn(screen)
}

/// 論理の辺で作った形を、画面の辺のものにする
pub(crate) fn screen_shape(axes: Axes, s: Shape) -> Shape {
    if axes == Axes::Down {
        return s;
    }
    Shape {
        radii: screen_radii(axes, s.radii),
        width: sides(axes, Axes::Down, s.width),
        color: sides(axes, Axes::Down, s.color),
        style: sides(axes, Axes::Down, s.style),
        gap: s.gap,
    }
}

pub(crate) fn screen_radii(axes: Axes, v: [u16; 8]) -> [u16; 8] {
    if axes == Axes::Down {
        return v;
    }
    let side = axes.sides();
    // 左上・右上・右下・左下の角を作る（縦の辺, 横の辺）
    const CORNERS: [(usize, usize); 4] = [(0, 3), (0, 1), (2, 1), (2, 3)];
    let mut out = [0; 8];
    for (i, (block, inline)) in CORNERS.into_iter().enumerate() {
        let to = (side[block], side[inline]);
        let k = CORNERS.iter().position(|&c| c == to || c == (to.1, to.0)).unwrap_or(0);
        (out[k * 2], out[k * 2 + 1]) = (v[i * 2 + 1], v[i * 2]);
    }
    out
}

/// 字の進む向き（90 度時計回りが何回か）
fn heading((x, y): (i32, i32)) -> u8 {
    match (x, y) {
        (1, _) => 0,
        (_, 1) => 1,
        (-1, _) => 2,
        _ => 3,
    }
}

const HEADINGS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// 行の向きが右から左か。起こす字だけの縦書きは、いつも上から（CSS Writing Modes 4 §5.1）
pub(crate) fn rtl(t: &TextStyle) -> bool {
    t.direction == Direction::Rtl && !(t.text_orientation == TextOrientation::Upright && matches!(t.writing_mode, WritingMode::VerticalRl | WritingMode::VerticalLr))
}

/// self-start と self-end を、入れ物の向きの start と end にする（CSS Box Alignment 3 §4.1）
pub(crate) fn own_side(a: Align, outer: &TextStyle, own: &TextStyle, inline: bool) -> Align {
    if !matches!(a, Align::SelfStart | Align::SelfEnd) {
        return a;
    }
    // 行と段落の始まりの側（上 0、右 1、下 2、左 3）
    let starts = |t: &TextStyle| {
        let s = t.writing_mode.axes().sides();
        [s[0], s[if rtl(t) { 1 } else { 3 }]]
    };
    let side = starts(outer)[inline as usize];
    let same = starts(own).contains(&side);
    if same == (a == Align::SelfStart) { Align::Start } else { Align::End }
}

impl<'a> Lay<'a> {
    /// 中を並べる向き。表の部品と置換要素は、外と同じ向きに並べる
    pub(crate) fn axes_of(&self, node: NodeId, st: Style<'a>) -> Axes {
        let now = self.styles.1;
        if !self.vertical || node.index() as u32 == self.root {
            return now;
        }
        let axes = st.text.writing_mode.axes();
        let part = matches!(st.boxs.display, Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup);
        if axes == now || part || self.replaced_kind(node).is_some() { now } else { axes }
    }

    /// 行の、字の上側が、行の終わりの側にあるか（vertical-lr）
    #[inline]
    pub(crate) fn flipped(&self) -> bool {
        self.styles.1 == Axes::Right
    }

    /// 行の座標（字の上側が上）で y から h の範囲の、上端の y
    #[inline]
    pub(crate) fn over(&self, y: i32, h: i32) -> i32 {
        if self.mirror == UNSET { y } else { self.mirror - y - h }
    }

    /// 基準線が字の真ん中にあるフォントか
    pub(crate) fn central(&self, font: u16) -> bool {
        self.fonts.get(font as usize).is_some_and(|f| f.spec.glyphs != Glyphs::Along)
    }

    /// 字の並べ方と、進む向き
    pub(crate) fn glyphs(&self, st: &TextStyle) -> (Glyphs, u8) {
        let axes = self.styles.1;
        if axes == Axes::Down {
            return (Glyphs::Along, 0);
        }
        let glyphs = match (st.writing_mode, st.text_orientation) {
            (WritingMode::SidewaysRl | WritingMode::SidewaysLr, _) | (_, TextOrientation::Sideways) => Glyphs::Along,
            (_, TextOrientation::Upright) => Glyphs::Upright,
            (_, TextOrientation::Mixed) => Glyphs::Mixed,
        };
        (glyphs, heading(Turn::of(axes).way((1, 0))))
    }

    /// 箱の入力のうち、向きの違う箱があるページだけで効くもの。中の直交する箱の行の長さは、祖先の max-height で決まる
    pub(crate) fn cross_key(&self, node: NodeId) -> i64 {
        let axes = if self.styles.1.vertical() { Axes::Down } else { Axes::Left };
        self.cross_room(node, axes) as i64 * 2 + self.in_grid(node) as i64
    }

    /// 向きの違う箱 1 つ。中を axes の座標で並べて、今の座標に移す
    #[inline(never)]
    pub(crate) fn turned_box(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt, axes: Axes, out: &mut BoxOut) {
        let now = self.styles.1;
        let mut turn = Turn::between(axes, now);
        let cross = turn.crosses();
        let bw = opt.bw.map(|v| sides(now, axes, v));
        let skip = sides(now, axes, [0, 1, 2, 3].map(|i| opt.skip >> i & 1));
        let mut inner = BoxOpt {
            bfc: true,
            auto_margin: false,
            center: 0,
            bw,
            skip: (0..4).fold(0, |v, i| v | skip[i] << i),
            ..*opt
        };
        let mut at = Ctx { x: 0, w: cx.w, y: 0, pending: Margin::ZERO, top_escape: false, h: cx.h };
        if cross {
            at.w = if cx.h != UNSET { cx.h } else { self.cross_room(node, axes) };
            at.h = cx.w;
            inner.wmode = if opt.force_h != UNSET { WMode::Fixed(self.held_h(st, cx, opt.force_h)) } else { WMode::Shrink };
            inner.force_h = if let WMode::Fixed(w) = opt.wmode { w } else { UNSET };
            inner.min_h = 0;
            inner.room = (opt.room.1, opt.room.0);
            inner.no_h = false;
        }
        let base = cx.w;
        self.loose = cross && cx.h == UNSET && opt.force_h == UNSET && self.in_grid(node);
        let before = self.inc.as_deref_mut().map(|i| {
            let ny = i.frames.last_mut().map_or(0, |f| {
                f.ok = f.ok && f.node != node.index() as u32;
                core::mem::replace(&mut f.ny, 0)
            });
            let over = i.over();
            i.set_over(incr::NO_OVER);
            (ny, over)
        });
        let from = out.from;
        self.turned_inner(node, axes, &at, &inner, base, out);

        // 置く所。余白は外の向きのもの
        let (w, h) = turn.size((out.w, out.h));
        let m = [0, 1, 2, 3].map(|i| self.len(st.size.margin[i], base));
        let (mut ml, mut mr) = (m[3].unwrap_or(0), m[1].unwrap_or(0));
        if opt.auto_margin {
            let free = if opt.room.0 == UNSET { base } else { opt.room.0 } - w - ml - mr;
            if m[3].is_some() && m[1].is_some() && let Some(d) = self.settle(node, st, opt.center, free) {
                ml += d;
            } else if free > 0 {
                match (m[3].is_none(), m[1].is_none()) {
                    (true, true) => {
                        ml = free / 2;
                        mr = free - ml;
                    }
                    (true, false) => ml = free,
                    (false, false) if opt.center == 1 => ml += free / 2,
                    (false, false) if opt.center == 2 => ml += free,
                    _ => {}
                }
            }
        }
        let mt = Margin::of(m[0].unwrap_or(0));
        let y = if cx.top_escape {
            snap(cx.y)
        } else {
            let mut total = cx.pending;
            total.merge(mt);
            snap(cx.y + total.value())
        };
        let x = snap(cl(cx.x + ml));
        let (x0, y0) = (px_of(out.x), px_of(out.y));
        let own = turn.rect(Rect { x: x0, y: y0, w: px_of(out.x.saturating_add(out.w)) - x0, h: px_of(out.y.saturating_add(out.h)) - y0 });
        (turn.dx, turn.dy) = (px_of(x) - own.x, px_of(y) - own.y);
        self.bake(from, &turn);
        if let (Some(i), Some((ny, over))) = (self.inc.as_deref_mut(), before) {
            let inside = turn.span(i.extent(from.r as usize));
            i.kids.truncate(from.r as usize);
            let own = i.frames.last().is_some_and(|f| f.node == node.index() as u32);
            i.set_over(if own { inside } else { incr::around(over, inside) });
            if let Some(f) = i.frames.last_mut() {
                f.ny = ny;
                if own {
                    f.rel = turn.way(f.rel);
                    f.turn = (turn.code(), turn.dx, turn.dy - px_of(y));
                }
            }
        }
        *out = BoxOut {
            x,
            y,
            w,
            h,
            mt: if cx.top_escape { mt } else { Margin::ZERO },
            mb: Margin::of(m[2].unwrap_or(0)),
            ml,
            mr,
            empty: false,
            baseline: UNSET,
            bw: sides(axes, now, out.bw),
            ..*out
        };
    }

    /// 箱を axes の座標で並べる。外の回り込み・行の数・段の切れ目とは関わらない
    fn turned_inner(&mut self, node: NodeId, axes: Axes, cx: &Ctx, opt: &BoxOpt, base: i32, out: &mut BoxOut) {
        let now = core::mem::replace(&mut self.styles.1, axes);
        let Some(st) = self.styles.get(node) else {
            self.styles.1 = now;
            return;
        };
        let floats = core::mem::take(&mut self.floats);
        let (float_base, esc) = (core::mem::take(&mut self.float_base), core::mem::take(&mut self.esc_fmark));
        let (clamp, brk) = (self.clamp.take(), self.brk.take());
        self.edge_base = base;
        self.box_steps(node, st, cx, opt, out);
        (self.floats, self.float_base, self.esc_fmark) = (floats, float_base, esc);
        (self.clamp, self.brk) = (clamp, brk);
        self.styles.1 = now;
    }

    /// 向きの違う箱の、今の向きでの幅（枠まで含む）。直交するなら、並べて測る
    /// bare なら、幅の指定を無視する
    pub(crate) fn turned_width(&mut self, node: NodeId, axes: Axes, bare: bool) -> (i32, i32) {
        let turn = Turn::between(axes, self.styles.1);
        if !turn.crosses() {
            let now = core::mem::replace(&mut self.styles.1, axes);
            let r = self.styles.get(node).map_or((0, 0), |st| if bare { self.intrinsic_content(node, st) } else { self.intrinsic(node, st) });
            self.styles.1 = now;
            return r;
        }
        let avail = if self.intr_h != UNSET { self.intr_h } else { self.cross_room(node, axes) };
        let key = (node.index() as u32, avail, bare);
        if let Some(&w) = self.crossed.get(&key) {
            return (w, w);
        }
        if self.depth >= MAX_DEPTH || !self.may_redo() {
            return (0, 0);
        }
        let s = self.snapshot();
        let from = self.mark();
        let mut out = BoxOut::blank(from);
        let cx = Ctx { x: 0, w: avail, y: 0, pending: Margin::ZERO, top_escape: false, h: UNSET };
        self.depth += 1;
        self.work = self.work.saturating_add(1);
        self.loose = self.intr_h == UNSET && self.in_grid(node);
        let outer = core::mem::replace(&mut self.intr_h, UNSET);
        // 測るだけなので、外の箱の記録には残さない
        let frame = self.inc.as_ref().and_then(|i| i.frames.last().copied());
        self.turned_inner(node, axes, &cx, &BoxOpt { no_h: bare, ..BoxOpt::SHRINK }, 0, &mut out);
        if let (Some(i), Some(frame)) = (self.inc.as_deref_mut(), frame) {
            i.frames.pop();
            i.frames.push(frame);
        }
        self.intr_h = outer;
        self.depth -= 1;
        self.rewind(&s);
        self.release(s);
        self.crossed.insert(key, out.h);
        (out.h, out.h)
    }

    /// 中の行の向きが、今の座標と直交するか
    pub(crate) fn crosses(&self, node: NodeId, st: Style<'a>) -> bool {
        self.axes_of(node, st).vertical() != self.styles.1.vertical()
    }

    /// 直交する箱の、行の長さの最小と最大（枠まで）
    pub(crate) fn along(&mut self, node: NodeId, st: Style<'a>) -> Option<(i32, i32)> {
        if !self.crosses(node, st) {
            return None;
        }
        let axes = self.axes_of(node, st);
        let now = core::mem::replace(&mut self.styles.1, axes);
        let st = self.styles.get(node);
        let r = st.map(|st| self.intrinsic_content(node, st));
        self.styles.1 = now;
        r
    }

    // grid の行の高さが決まる前は、子の割合の大きさも決まらない（CSS Grid 2 §12.1）
    fn in_grid(&self, node: NodeId) -> bool {
        self.doc.flat_parent(node).and_then(|p| self.styles.get(p)).is_some_and(|s| matches!(s.boxs.display, Display::Grid | Display::InlineGrid))
    }

    // 直交する箱の、行の長さの上限。包含ブロックか、外のスクロールする箱の max-height があれば、それを超えない（CSS Writing Modes 4 §7.3.1）
    fn cross_room(&self, node: NodeId, axes: Axes) -> i32 {
        let screen = self.screen_len(axes);
        let mut at = self.doc.flat_parent(node);
        for depth in 0..MAX_DEPTH {
            let Some(p) = at else { break };
            let Some(st) = self.styles.get(p) else { break };
            if (depth == 0 || crate::scroll::scrolls(self.overflow(p, st).1)) && let Some(max) = self.len(st.size.max_height, UNSET) {
                let edges = if st.boxs.box_sizing == engine::css::BoxSizing::BorderBox {
                    [0, 2].iter().map(|&i| self.len(st.size.padding[i], UNSET).unwrap_or(0) + self.px(st.border.width[i])).sum()
                } else {
                    0
                };
                let min = self.len(st.size.min_height, UNSET).unwrap_or(0);
                return (max.max(min) - edges).clamp(0, screen);
            }
            at = self.doc.flat_parent(p);
        }
        screen
    }

    /// 包含ブロックの大きさが決まらないときの、axes の行の長さ
    fn screen_len(&self, axes: Axes) -> i32 {
        if axes.vertical() { self.vh.max(64) } else { self.vw }
    }

    /// from から後ろに出したものを、turn で写す。写した後の座標の向きは self.styles.1
    pub(crate) fn bake(&mut self, from: Mark, turn: &Turn) {
        self.bake_entries(from.e as usize, turn);
        for (_, r) in self.link_rects.iter_mut().skip(from.l as usize) {
            *r = turn.rect(*r);
        }
        for (_, _, r) in self.clips.iter_mut().skip(from.c as usize) {
            *r = turn.rect(*r);
        }
        let far = Turn { dx: turn.dx.saturating_mul(64), dy: turn.dy.saturating_mul(64), ..*turn };
        for i in from.a as usize..self.abs.len() {
            let lean = self.abs[i].lean.or_else(|| {
                let (plus, minus) = (self.static_offset(&self.abs[i], (2, 2), (2, 2))?, self.static_offset(&self.abs[i], (-2, -2), (-2, -2))?);
                let size = self.abs[i].flex_size.or(self.abs[i].grid_size.map(|g| (g.w, g.h)))?;
                Some(Lean { size, x: [plus.0, -minus.0], y: [plus.1, -minus.1] })
            });
            let a = &mut self.abs[i];
            if let Some(v) = lean {
                let r = far.quad([a.x, a.y, v.size.0, v.size.1]);
                let (sx, sy) = turn.way((1, 1));
                let side = |s: i32, v: [i32; 2]| if s < 0 { v.map(|v| 2 - v) } else { v };
                let (x, y) = turn.size((v.x, v.y));
                (a.x, a.y, a.rtl, a.up) = (cl(r[0]), cl(r[1]), false, false);
                a.lean = Some(Lean { size: (r[2], r[3]), x: side(sx, x), y: side(sy, y) });
                (a.grid_size, a.flex_size) = (None, None);
                continue;
            }
            let (x, y) = far.point((a.x, a.y));
            let (sx, sy) = turn.way((if a.rtl { -1 } else { 1 }, if a.up { -1 } else { 1 }));
            (a.x, a.y, a.rtl, a.up) = (cl(x), cl(y), sx < 0, sy < 0);
            (a.grid_size, a.flex_size) = (None, None);
        }
    }

    pub(crate) fn bake_entries(&mut self, from: usize, turn: &Turn) {
        let to = Turn::of(self.styles.1);
        let back = Turn::between(Axes::Down, self.styles.1);
        let mut all = incr::NO_OVER;
        let mut open: Vec<(i32, i32)> = Vec::new();
        for i in from..self.out.entries.len() {
            let mut e = self.out.entries[i];
            match &mut e.item {
                Item::Rect { rect, .. }
                | Item::Underline { rect, .. }
                | Item::RRect { rect, .. }
                | Item::RBorder { rect, .. }
                | Item::PushRound { rect, .. }
                | Item::PushText { rect, .. }
                | Item::PushOpacity { rect, .. }
                | Item::Masked { rect, .. }
                | Item::BoxShadow { rect, .. }
                | Item::Repeat { rect, .. }
                | Item::Backdrop { rect, .. }
                | Item::Field { rect, .. }
                | Item::Image { rect, .. }
                | Item::Mask { rect, .. }
                | Item::Gradient { rect, .. }
                | Item::PushClip { rect } => *rect = turn.rect(*rect),
                Item::Text { x, y, .. } | Item::TextShadow { x, y, .. } => (*x, *y) = turn.point((*x, *y)),
                Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => continue,
                Item::ImageSize { .. } | Item::PopClip | Item::MaskLayer { .. } => {}
            }
            // 縦の範囲を求め直す
            let area = match e.item {
                Item::ImageSize { .. } => all,
                Item::PopClip => open.pop().map_or(all, |(a, b)| [0, a, 0, b]),
                Item::MaskLayer { .. } => open.last().map_or(all, |&(a, b)| [0, a, 0, b]),
                item => self.reach_of(item, &to, &back),
            };
            (e.top, e.bottom) = if area[1] <= area[3] {
                (area[1], area[3])
            } else {
                let y = turn.point((0, e.top)).1;
                (y, y)
            };
            if matches!(e.item, Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } | Item::PushText { .. }) {
                open.push((e.top, e.bottom));
            }
            if !matches!(e.item, Item::PopClip | Item::MaskLayer { .. } | Item::ImageSize { .. }) {
                all = incr::around(all, area);
            }
            self.out.entries[i] = e;
        }
    }

    // 項目が占める範囲（今の座標）。表の中身は画面の向きなので、画面の座標で求めて戻す
    fn reach_of(&mut self, item: Item, to: &Turn, back: &Turn) -> [i32; 4] {
        let span = |r: Rect| [r.x, r.y, r.x.saturating_add(r.w), r.y.saturating_add(r.h)];
        let grown = |r: [i32; 4], g: [i32; 4]| [0, 1, 2, 3].map(|i| r[i].saturating_add(g[i]));
        let seen = match item {
            Item::BoxShadow { rect, shadow } => {
                let r = span(to.rect(rect));
                match self.out.shadows.get(shadow as usize).filter(|s| !s.inset) {
                    Some(s) => {
                        let m = (s.blur as i32 * 3 / 2 + s.spread.abs() + RADIUS_UNIT - 1) / RADIUS_UNIT + 2;
                        let (dx, dy) = (s.dx / RADIUS_UNIT, s.dy / RADIUS_UNIT);
                        incr::around(r, grown(r, [dx - m, dy - m, dx + m, dy + m]))
                    }
                    None => r,
                }
            }
            Item::PushOpacity { rect, transform, .. } => {
                let r = to.rect(rect);
                match self.out.transforms.get(transform as usize) {
                    Some(t) => [r.x + t.bounds[0], r.y + t.bounds[1], r.x + t.bounds[2], r.y + t.bounds[3]],
                    None => span(r),
                }
            }
            Item::RBorder { rect, shape, over: true } => {
                // はみ出す分は、ページの大きさに数えない
                let r = to.rect(rect);
                let d = self.out.shapes.get(shape as usize).map_or(0, |s| s.width[0] as i32 / RADIUS_UNIT);
                if r.w > 2 * d && r.h > 2 * d { grown(span(r), [d, d, -d, -d]) } else { span(r) }
            }
            Item::Text { x, y, font, start, len, .. } => {
                let (x, y) = to.point((x, y));
                self.text_reach((x, y), font, start, len, [0; 2])
            }
            Item::TextShadow { x, y, font, start, len, blur, .. } => {
                let m = (blur as i32 * 3 / 2 + RADIUS_UNIT - 1) / RADIUS_UNIT + 1;
                self.text_reach(to.point((x, y)), font, start, len, [m, font.px.max(12) as i32 / 2 + m])
            }
            Item::Rect { rect, .. }
            | Item::Underline { rect, .. }
            | Item::RRect { rect, .. }
            | Item::RBorder { rect, .. }
            | Item::PushRound { rect, .. }
            | Item::PushText { rect, .. }
            | Item::Masked { rect, .. }
            | Item::Repeat { rect, .. }
            | Item::Backdrop { rect, .. }
            | Item::Field { rect, .. }
            | Item::Image { rect, .. }
            | Item::Mask { rect, .. }
            | Item::Gradient { rect, .. }
            | Item::PushClip { rect } => span(to.rect(rect)),
            _ => return incr::NO_OVER,
        };
        back.span(seen)
    }

    // 字の並びが占める範囲（画面の座標）。[along, across] は、進む向きと行の高さの向きに広げる量
    fn text_reach(&mut self, (x, y): (i32, i32), font: FontSpec, start: u32, len: u32, [along, across]: [i32; 2]) -> [i32; 4] {
        let wide = self.out.text.get(start as usize..(start + len) as usize).map_or(0, |s| self.m.width(font, s));
        let m = self.m.metrics(font);
        let (up, down) = (px_of(m.ascent).max(1) + across, px_of(m.descent) + across);
        let (a, b) = (-along, px_of(wide) + along);
        let (dx, dy) = HEADINGS[font.turn as usize & 3];
        // 進む向きが (dx, dy) なら、字の上側は (dy, -dx)
        let p = |s: i32, t: i32| (x + dx * s + dy * t, y + dy * s - dx * t);
        let (p, q) = (p(a, up), p(b, -down));
        [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]
    }

    /// 今の座標での、字の範囲（余裕を持たせる）
    pub(crate) fn text_extent(&mut self, x: i32, y: i32, font: FontSpec, start: u32, len: u32) -> [i32; 4] {
        let (to, back) = (Turn::of(self.styles.1), Turn::between(Axes::Down, self.styles.1));
        let px = font.px.max(12) as i32;
        let r = self.text_reach(to.point((x, y)), font, start, len, [px, px / 2]);
        back.span(r)
    }

    /// 後ろに足すものを、画面の座標で描く。f には、今の座標を画面の座標にする向きが渡る
    pub(crate) fn upright<R>(&mut self, f: impl FnOnce(&mut Self, &Turn) -> R) -> R {
        let axes = self.styles.1;
        let turn = Turn::of(axes);
        if axes == Axes::Down {
            return f(self, &turn);
        }
        let from = self.mark();
        self.styles.1 = Axes::Down;
        let r = f(self, &turn);
        self.styles.1 = axes;
        self.bake(from, &Turn::between(Axes::Down, axes));
        r
    }

    /// entries[at..] を画面の座標に直して f を呼び、元の座標に戻す
    pub(crate) fn regrouped<R>(&mut self, at: usize, f: impl FnOnce(&mut Self, &Turn) -> R) -> R {
        let axes = self.styles.1;
        let turn = Turn::of(axes);
        if axes == Axes::Down {
            return f(self, &turn);
        }
        self.styles.1 = Axes::Down;
        self.bake_entries(at, &turn);
        let r = f(self, &turn);
        self.styles.1 = axes;
        self.bake_entries(at, &Turn::between(Axes::Down, axes));
        r
    }
}

#[test]
fn turns() {
    let all = [Axes::Down, Axes::Left, Axes::Right, Axes::RightUp];
    let r = Rect { x: 3, y: 5, w: 7, h: 11 };
    for from in all {
        for to in all {
            let (t, back) = (Turn::between(from, to), Turn::between(to, from));
            assert_eq!(back.rect(t.rect(r)), r);
            assert_eq!(Turn::of(to).rect(t.rect(r)), Turn::of(from).rect(r));
            assert_eq!(Turn::from_code(t.code(), 0, 0), t);
            assert_eq!(sides(to, from, sides(from, to, [1, 2, 3, 4])), [1, 2, 3, 4]);
        }
        // 辺の読み替えは、箱の写し方と同じ向き
        let t = Turn::of(from);
        assert_eq!([(0, -1), (1, 0), (0, 1), (-1, 0)].map(|v| t.way(v)), from.sides().map(|s| [(0, -1), (1, 0), (0, 1), (-1, 0)][s]));
    }
    assert_eq!(Turn::of(Axes::Left).rect(r), Rect { x: -16, y: 3, w: 11, h: 7 });
}
