// multicol: 中身を列の幅で 1 本に並べてから、行や箱の切れ目で列に分ける
use alloc::boxed::Box;
use alloc::vec::Vec;

use engine::NodeKind;
use engine::css::{Len, LineStyle};

use super::*;
use crate::incr::move_entry;

/// 切れ目の候補の数の上限
const MAX_UNITS: usize = 1 << 17;
/// 列の数の上限（高さを決めたときにあふれる列を含む）
const MAX_COLS: usize = 200;
/// 範囲の端（画素）
const FAR: i32 = 1 << 24;
/// 切り抜きの左右に足す余裕（影やぼかしのため）
const PAD: i32 = 4096;
/// 1 つのブロックの先頭と末尾に残す行の数の下限（orphans / widows の初期値）
const KEEP: u32 = 2;

/// 段に分けるときの、ひとかたまり
pub(crate) struct Unit {
    top: i32,
    bottom: i32,
    /// 同じブロックの行は同じ番号
    blk: u32,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 行。中では分けない
    Line,
    /// 中で分けない箱
    Atomic,
    /// 箱の、中身のない所。どこでも分けられる
    Room,
    /// 回り込みの箱の中の、分けない所。段の分け方には数えず、空いた所をここで分けないためだけに使う
    Solid,
}

/// 段の始まり
struct Start {
    /// 始まりの y（1 本に並べたときの）
    top: i32,
    /// 前の段の終わりの y
    end: i32,
}

/// multicol の中身を 1 本に並べている間の、切れ目の候補
#[derive(Default)]
pub(crate) struct BreakSt {
    units: Vec<Unit>,
    /// 奥に column-span: all の箱がある
    spanned: bool,
    pub(crate) blk: u32,
    next: u32,
}

impl BreakSt {
    /// 新しいブロックの行を数え始める。前の番号を返す
    pub(crate) fn enter_block(&mut self) -> u32 {
        self.next += 1;
        core::mem::replace(&mut self.blk, self.next)
    }

    pub(crate) fn line(&mut self, top: i32, bottom: i32) {
        if self.units.len() < MAX_UNITS {
            self.units.push(Unit { top, bottom, blk: self.blk, kind: Kind::Line });
        }
    }

    pub(crate) fn boxed(&mut self, top: i32, bottom: i32) {
        if self.units.len() < MAX_UNITS {
            self.next += 1;
            self.units.push(Unit { top, bottom, blk: self.next, kind: Kind::Atomic });
        }
    }

    /// 奥の column-span: all は、段をまたがせずに並べる。そのまわりの空いた所では分けない
    pub(crate) fn spanned(&mut self) {
        self.spanned = true;
    }

    /// 回り込みの箱の中の切れ目を加える。中身のない箱だけが、段に分かれる
    pub(crate) fn floated(&mut self, inner: BreakSt) {
        let empty = inner.units.iter().all(|u| matches!(u.kind, Kind::Room | Kind::Solid));
        for u in inner.units {
            match u.kind {
                Kind::Room if empty => self.room(u.top, u.bottom),
                Kind::Room => {}
                _ => self.solid(u.top, u.bottom),
            }
        }
    }

    /// 回り込みの、分けない所
    pub(crate) fn solid(&mut self, top: i32, bottom: i32) {
        if self.units.len() < MAX_UNITS && bottom > top {
            self.units.push(Unit { top, bottom, blk: 0, kind: Kind::Solid });
        }
    }

    /// 箱の、中身のない所
    pub(crate) fn room(&mut self, top: i32, bottom: i32) {
        if self.units.len() < MAX_UNITS && bottom > top {
            self.next += 1;
            self.units.push(Unit { top, bottom, blk: self.next, kind: Kind::Room });
        }
    }

    pub(crate) fn len(&self) -> u32 {
        self.units.len() as u32
    }

    /// 番号 from..to の候補を縦に動かした
    pub(crate) fn shift(&mut self, from: u32, to: u32, dy: i32) {
        let n = self.units.len();
        for u in &mut self.units[(from as usize).min(n)..(to as usize).min(n)] {
            u.top = u.top.saturating_add(dy);
            u.bottom = u.bottom.saturating_add(dy);
        }
    }

    pub(crate) fn rewind(&mut self, len: u32) {
        self.units.truncate(len as usize);
    }
}

/// 列に分けるときの寸法
struct Cols {
    n: usize,
    w: i32,
    gap: i32,
}

impl<'a> Lay<'a> {
    pub(crate) fn is_multicol(st: Style<'a>) -> bool {
        matches!(st.boxs.display, Display::Block | Display::FlowRoot | Display::InlineBlock | Display::ListItem)
            && (st.flex.col_count > 0 || st.flex.col_width != Len::Auto)
    }

    /// 切れ目を数える中で、中を 1 つのかたまりとして扱う箱か
    pub(crate) fn mc_atomic(&self, node: NodeId, st: Style<'a>) -> bool {
        let b = &st.boxs;
        matches!(b.position, Position::Absolute | Position::Fixed)
            || !matches!(b.display, Display::Block | Display::ListItem | Display::FlowRoot)
            || st.flex.avoid_inside
            || Self::is_multicol(st)
            || Self::size_contained(st).1
            || scrolls(self.overflow(node, st).0)
            || scrolls(self.overflow(node, st).1)
            || self.replaced_kind(node).is_some()
    }

    /// 段に分かれるかもしれない、回り込みの箱か
    pub(crate) fn mc_float(st: Style<'a>) -> bool {
        st.boxs.float != Float::None
    }

    /// 流れの中の、ブロックレベルの箱か（行の中に置かれる箱は行が数える）
    pub(crate) fn mc_in_flow_block(st: Style<'a>) -> bool {
        st.boxs.float == Float::None
            && !matches!(st.boxs.position, Position::Absolute | Position::Fixed)
            && !matches!(st.boxs.display, Display::Inline | Display::Ruby | Display::RubyText | Display::None | Display::Contents)
            && !st.boxs.display.is_inline_level_box()
    }

    fn mc_cols(&self, st: Style<'a>, cw: i32) -> Cols {
        let f = &st.flex;
        let em = self.px(st.text.font_size);
        let gap = match f.column_gap {
            Len::Normal => em,
            l => self.len(l, cw).unwrap_or(em),
        }
        .max(0) as i64;
        let cw = cw.max(0) as i64;
        let want = if f.col_width == Len::Auto { None } else { self.len(f.col_width, cw as i32).map(|v| (v as i64).max(1)) };
        let fit = |w: i64| ((cw + gap) / (w + gap)).clamp(1, 1000);
        let n = match (f.col_count as i64, want) {
            (0, Some(w)) => fit(w),
            (c, None) => c.clamp(1, 1000),
            (c, Some(w)) => c.min(fit(w)).clamp(1, 1000),
        };
        let w = ((cw - (n - 1) * gap) / n).max(0);
        Cols { n: n as usize, w: w as i32, gap: gap as i32 }
    }

    pub(crate) fn spans_all(&self, node: NodeId) -> bool {
        if self.doc.kind(node) != NodeKind::Element {
            return false;
        }
        let Some(st) = self.styles.get(node) else { return false };
        st.flex.col_span_all && Self::mc_in_flow_block(st) && !matches!(st.boxs.display, Display::TableCell | Display::TableRow)
    }

    /// multicol の箱の中身を並べる。列に分けない区間（column-span: all）をはさみながら進む
    #[inline(never)]
    pub(super) fn multicol_flow(&mut self, node: NodeId, st: Style<'a>, g: &Geo, opt: &BoxOpt, cx0: i32, cy0: i32) -> Inner {
        let cols = self.mc_cols(st, g.cw);
        if cols.n <= 1 {
            return self.block_flow(node, st, g, opt, cx0, cy0);
        }
        let doc = self.doc;
        let limit = if g.spec_h != UNSET {
            Some(g.spec_h.max(g.min_h))
        } else if g.max_h != UNSET {
            Some(g.max_h.max(g.min_h))
        } else {
            None
        };
        let mut y = cy0;
        let mut child = doc.flat_first_child(node);
        let mut first = true;
        loop {
            let mut stop = child;
            while let Some(c) = stop {
                if self.spans_all(c) {
                    break;
                }
                stop = doc.flat_next_sibling(c);
            }
            if child != stop || (first && child.is_none()) {
                let avail = limit.map(|l| (l - (y - cy0)).max(64));
                y = self.mc_segment(node, st, g, &cols, child, stop, first, (cx0, cy0), y, avail);
            }
            first = false;
            let Some(sp) = stop else { break };
            let next = doc.flat_next_sibling(sp);
            let mut fl = Flow::new(cx0, g.cw, y, false);
            self.flow(node, st, Some(sp), next, &mut fl, false);
            y = cl(fl.y.saturating_add(fl.pending.value()));
            child = next;
            if child.is_none() {
                break;
            }
        }
        Inner { h: y - cy0, baseline: UNSET, esc_top: Margin::ZERO, esc_bottom: Margin::ZERO }
    }

    /// 列に分ける区間 [first, stop) を並べて、終わりの y を返す。avail は列の高さの上限
    #[allow(clippy::too_many_arguments)]
    fn mc_segment(&mut self, node: NodeId, st: Style<'a>, g: &Geo, cols: &Cols, first: Option<NodeId>, stop: Option<NodeId>, whole: bool, (cx0, cy0): (i32, i32), y0: i32, avail: Option<i32>) -> i32 {
        let outer = self.brk.replace(Box::new(BreakSt::default()));
        let from = self.mark();
        let over0 = self.inc.as_deref().map(|i| i.over());
        let mut fl = Flow::new(cx0, cols.w, y0, false);
        self.in_mc += 1;
        self.flow(node, st, first, stop, &mut fl, whole);
        self.in_mc -= 1;
        let mut tall_end = cl(fl.y.saturating_add(fl.pending.value()));
        for f in self.floats.get(g.fmark as usize..).unwrap_or(&[]) {
            tall_end = tall_end.max(f.y1);
        }
        self.floats.truncate(g.fmark as usize);
        let done = self.brk.take().unwrap_or_default();
        let mut units = done.units;
        if done.spanned {
            units.retain(|u| u.kind != Kind::Room);
        }
        self.brk = outer;
        let to = self.mark();
        units.sort_by_key(|u| u.top);
        let solids = solids(&mut units);
        let info = run_info(&units);

        // 列の高さ
        let span = (tall_end - y0).max(0);
        let fill_auto = st.flex.col_fill_auto;
        let mut starts: Vec<Start> = Vec::new();
        let h = match (fill_auto, avail) {
            (true, Some(a)) => a,
            (true, None) => span + 64,
            (false, _) => {
                // 収まる最小の高さを、1 画素刻みで二分探索する
                let (mut lo, mut hi) = (0, span / 64 + 1);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if pack(&units, &info, &solids, mid * 64, MAX_COLS, &mut starts) <= cols.n {
                        hi = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                let bal = lo * 64;
                avail.map_or(bal, |a| bal.min(a))
            }
        };
        pack(&units, &info, &solids, h, MAX_COLS, &mut starts);
        let k = starts.len().max(1);
        // 各列の始まりの y（長い列での）と、描く範囲
        let mut tops: Vec<i32> = (0..k).map(|i| if i == 0 { y0 } else { starts[i].top }).collect();
        if units.is_empty() {
            tops = alloc::vec![y0];
        }
        let mut used = 0;
        for i in 0..k {
            let end = if i + 1 == k { tall_end } else { starts[i + 1].end };
            used = used.max(end - tops[i]);
        }
        let used = used.max(0);
        let pitch = cols.w + cols.gap;
        self.mc_slice(from, to, &tops, y0, pitch, over0, cx0, used);
        // 最後の段の線は、箱の下の端まで届く
        let floor = if g.spec_h != UNSET { g.spec_h.max(g.min_h) } else { g.min_h };
        let ruled = if stop.is_none() { used.max(cl(cy0.saturating_add(floor).saturating_sub(y0))) } else { used };
        self.mc_rules(st, cols, k, cx0, y0, ruled);
        y0 + used
    }

    /// from..to に出した中身を、列ごとに複製して並べ直す
    #[allow(clippy::too_many_arguments)]
    fn mc_slice(&mut self, from: Mark, to: Mark, tops: &[i32], y0: i32, pitch: i32, over0: Option<[i32; 4]>, cx0: i32, used: i32) {
        let k = tops.len();
        let (e0, e1) = (from.e as usize, (to.e as usize).min(self.out.entries.len()));
        let src: Vec<Entry> = self.out.entries.drain(e0..e1).collect();
        let lo_of = |i: usize| if i == 0 { -FAR } else { px_of(tops[i]) };
        let hi_of = |i: usize| if i + 1 == k { FAR } else { px_of(tops[i + 1]) };
        // 後ろ len 個を含む印の終わり
        let ends: Vec<u32> = src
            .iter()
            .enumerate()
            .map(|(i, e)| match e.item {
                Item::Layer { len, .. } | Item::Pos { len, .. } | Item::Part { len, .. } | Item::MaskLayer { len, .. } | Item::Masked { layers: len, .. } => (i as u32).saturating_add(1).saturating_add(len),
                _ => 0,
            })
            .collect();
        let mut out: Vec<Entry> = Vec::with_capacity(src.len() + src.len() / 2);
        let mut link_new: Vec<(u32, Rect)> = Vec::new();
        let old_links: Vec<(u32, Rect)> = self.link_rects.drain((from.l as usize).min(self.link_rects.len())..(to.l as usize).min(self.link_rects.len())).collect();
        let old_clips: Vec<(u32, u32, Rect)> = self.clips.drain((from.c as usize).min(self.clips.len())..(to.c as usize).min(self.clips.len())).collect();
        let mut clips_new: Vec<(u32, u32, Rect)> = Vec::new();
        let link_base = self.link_rects.len() as u32;
        for c in 0..k {
            let (lo, hi) = (lo_of(c), hi_of(c));
            let dy = px_of(y0) - px_of(if c == 0 { y0 } else { tops[c] });
            let dx = px_of(c as i32 * pitch);
            // 印の終わり（元の番号, 出力の番号）
            let mut marks: Vec<(u32, usize)> = Vec::new();
            // 開いている切り抜き・不透明度などの組（PushText なら true, 出力の番号, 中身があるか）
            let mut opens: Vec<(bool, usize, bool)> = Vec::new();
            let mut follow: Option<(u8, i32, i32)> = None;
            for (i, e) in src.iter().enumerate() {
                while let Some(&(end, at)) = marks.last() {
                    if end > i as u32 {
                        break;
                    }
                    let n = out.len() as u32;
                    set_len(&mut out[at], n - at as u32 - 1);
                    marks.pop();
                }
                let mut ent = *e;
                // Body は位置を持たない
                if matches!(e.item, Item::Body | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. }) {
                    ent.top = 0;
                    ent.bottom = 0;
                } else {
                    move_entry(&mut ent, dx, dy);
                }
                match e.item {
                    Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::MaskLayer { .. } | Item::Masked { .. } => {
                        marks.push((ends[i], out.len()));
                        out.push(ent);
                    }
                    Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } => {
                        opens.push((false, out.len(), false));
                        out.push(ent);
                    }
                    Item::PushText { .. } => {
                        opens.push((true, out.len(), false));
                        out.push(ent);
                    }
                    Item::PopClip => match opens.pop() {
                        Some((_, at, false)) => {
                            // 中身のない組は出さない
                            out.truncate(at);
                            while marks.last().is_some_and(|m| m.1 >= at) {
                                marks.pop();
                            }
                        }
                        Some((text, at, true)) => {
                            if text {
                                let tail = out[at + 1..].iter().rev().take_while(|e| matches!(e.item, Item::Text { .. })).count() as u32;
                                if let Item::PushText { n, .. } = &mut out[at].item {
                                    *n = (*n).min(tail);
                                }
                            }
                            if let Some(o) = opens.last_mut() {
                                o.2 = true;
                            }
                            out.push(ent);
                        }
                        None => out.push(ent),
                    },
                    Item::Body => out.push(ent),
                    Item::ImageSize { .. } => {
                        if c == 0 {
                            out.push(ent);
                        }
                    }
                    _ => {
                        // 葉。Repeat は次の項目と一緒に扱う
                        let tile = follow.take();
                        let class = tile.map_or_else(|| classify(e.top, e.bottom, lo, hi), |t| t.0);
                        let tiled = matches!(e.item, Item::Repeat { .. });
                        if tiled {
                            follow = Some((class, e.top.max(lo) + dy, e.bottom.min(hi) + dy));
                        }
                        if class == 0 {
                            continue;
                        }
                        if let Some(o) = opens.last_mut() {
                            o.2 = true;
                        }
                        if let Some((2, a, b)) = tile {
                            // Repeat の切り抜きに入れたまま、閉じる
                            out.push(ent);
                            out.push(Entry { top: a, bottom: b, item: Item::PopClip });
                        } else if class == 2 && let Some((x0, x1)) = leaf_x(&e.item) {
                            // 列の切れ目をまたぐ。列の範囲と重なる所に切り抜く
                            let (a, b) = (e.top.max(lo) + dy, e.bottom.min(hi) + dy);
                            let clip = Rect { x: x0 - PAD + dx, y: a, w: x1 - x0 + 2 * PAD, h: (b - a).max(0) };
                            out.push(Entry { top: a, bottom: b, item: Item::PushClip { rect: clip } });
                            out.push(ent);
                            if !tiled {
                                out.push(Entry { top: a, bottom: b, item: Item::PopClip });
                            }
                        } else {
                            out.push(ent);
                        }
                    }
                }
            }
            while let Some((_, at)) = marks.pop() {
                let n = out.len() as u32;
                set_len(&mut out[at], n - at as u32 - 1);
            }
            // リンクの場所
            let first_link = link_new.len();
            let mut pos: Vec<u32> = Vec::with_capacity(old_links.len() + 1);
            for &(n, r) in &old_links {
                pos.push(link_new.len() as u32);
                let (t, b) = (r.y, r.y + r.h);
                let class = if r.h == 0 { if t >= lo && t < hi { 1 } else { 0 } } else { classify(t, b, lo, hi) };
                if class == 0 {
                    continue;
                }
                let (mut rc, mut b) = (r, b);
                let mut t = t;
                if class == 2 {
                    t = t.max(lo);
                    b = b.min(hi);
                    rc.y = t;
                    rc.h = (b - t).max(0);
                }
                rc.x += dx;
                rc.y += dy;
                link_new.push((n, rc));
            }
            pos.push(link_new.len() as u32);
            let _ = first_link;
            for &(a, b, r) in &old_clips {
                let (a0, b0) = (a.saturating_sub(from.l) as usize, b.saturating_sub(from.l) as usize);
                if b0 >= pos.len() || a0 > b0 {
                    continue;
                }
                let (na, nb) = (pos[a0] + link_base, pos[b0] + link_base);
                if na < nb {
                    let mut r = r;
                    r.x += dx;
                    r.y += dy;
                    clips_new.push((na, nb, r));
                }
            }
            // 絶対配置の子の場所
            let _ = c;
        }
        // 絶対配置の子は、場所の y がある列へ寄せる
        let n = self.abs.len();
        for a in &mut self.abs[(from.a as usize).min(n)..] {
            let c = tops.partition_point(|&t| t <= a.y).saturating_sub(1);
            let base = if c == 0 { y0 } else { tops[c] };
            a.x = cl(a.x.saturating_add(c as i32 * pitch));
            a.y = cl(a.y.saturating_sub(base).saturating_add(y0));
        }
        self.out.entries.extend(out);
        self.link_rects.extend(link_new);
        self.clips.extend(clips_new);
        // 長い列の範囲は、列の範囲に置き換える
        if let Some(i) = self.inc.as_deref_mut() {
            i.kids.truncate(from.r as usize);
            if let Some(o) = over0 {
                let (x0, x1) = (px_of(cx0), px_of(cx0.saturating_add(pitch.saturating_mul(k as i32))));
                i.set_over(crate::incr::around(o, [x0, px_of(y0), x1, px_of(y0.saturating_add(used))]));
            }
        }
    }

    /// 列の間の線
    fn mc_rules(&mut self, st: Style<'a>, cols: &Cols, k: usize, cx0: i32, y0: i32, used: i32) {
        let f = &st.flex;
        if k < 2 || matches!(f.rule_style, LineStyle::None | LineStyle::Hidden) || f.rule_width <= 0 || used <= 0 || self.mute != 0 {
            return;
        }
        let rw = snap(self.px(f.rule_width)).max(64);
        let color = crate::argb(f.rule_color.unwrap_or(st.text.color));
        let pitch = cols.w + cols.gap;
        for i in 1..k {
            let x = cx0 + i as i32 * pitch - cols.gap / 2 - rw / 2;
            match f.rule_style {
                LineStyle::Dotted | LineStyle::Dashed => {
                    let (dash, hole) = if f.rule_style == LineStyle::Dotted { (rw, rw) } else { (rw * 3, rw * 2) };
                    let mut yy = y0;
                    let mut n = 0;
                    while yy < y0 + used && n < 4000 {
                        self.rect(x, yy, rw, dash.min(y0 + used - yy), color);
                        yy += dash + hole;
                        n += 1;
                    }
                }
                LineStyle::Double if rw >= 3 * 64 => {
                    let t = snap(rw / 3).max(64);
                    self.rect(x, y0, t, used, color);
                    self.rect(x + rw - t, y0, t, used, color);
                }
                _ => self.rect(x, y0, rw, used, color),
            }
        }
    }
}

/// 葉の横の範囲（画素）。分からなければ None
fn leaf_x(item: &Item) -> Option<(i32, i32)> {
    match item {
        Item::Rect { rect, .. }
        | Item::Underline { rect, .. }
        | Item::RRect { rect, .. }
        | Item::RBorder { rect, .. }
        | Item::BoxShadow { rect, .. }
        | Item::Backdrop { rect, .. }
        | Item::Image { rect, .. }
        | Item::Mask { rect, .. }
        | Item::Gradient { rect, .. }
        | Item::Repeat { rect, .. } => Some((rect.x, rect.x + rect.w)),
        _ => None,
    }
}

fn set_len(e: &mut Entry, n: u32) {
    match &mut e.item {
        Item::Layer { len, .. } | Item::Pos { len, .. } | Item::Part { len, .. } | Item::MaskLayer { len, .. } | Item::Masked { layers: len, .. } => *len = n,
        _ => {}
    }
}

/// 範囲 [lo, hi)（画素）に対する、縦の範囲 [t, b] の関係。0: 外、1: 中、2: またぐ
fn classify(t: i32, b: i32, lo: i32, hi: i32) -> u8 {
    const TOL: i32 = 1;
    if b <= t {
        return (t >= lo && t < hi) as u8;
    }
    if t >= lo.saturating_sub(TOL) && b <= hi.saturating_add(TOL) {
        1
    } else if b > lo.saturating_add(TOL) && t < hi.saturating_sub(TOL) {
        2
    } else {
        0
    }
}

/// 行ごとの (ブロックの中での位置, ブロックの行数)。続く同じブロックの行を 1 まとまりとする（間の空いた所は数えない）
fn run_info(units: &[Unit]) -> Vec<(u32, u32)> {
    let mut v = alloc::vec![(0u32, 1u32); units.len()];
    let mut i = 0;
    while i < units.len() {
        if units[i].kind != Kind::Line {
            i += 1;
            continue;
        }
        let mut lines = alloc::vec![i];
        let mut j = i + 1;
        while j < units.len() && (units[j].kind == Kind::Room || units[j].blk == units[i].blk && units[j].kind == Kind::Line) {
            if units[j].kind == Kind::Line {
                lines.push(j);
            }
            j += 1;
        }
        for (k, &l) in lines.iter().enumerate() {
            v[l] = (k as u32, lines.len() as u32);
        }
        i = j;
    }
    v
}

/// 上から順に並んだ units から Solid を抜いて、重なるものをまとめた範囲にする
fn solids(units: &mut Vec<Unit>) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    units.retain(|u| {
        if u.kind != Kind::Solid {
            return true;
        }
        match out.last_mut() {
            Some(last) if u.top < last.1 => last.1 = last.1.max(u.bottom),
            _ => out.push((u.top, u.bottom)),
        }
        false
    });
    out
}

/// 高さ h の列に詰めたときの、各列の始まりを starts に入れて、列の数を返す
fn pack(units: &[Unit], info: &[(u32, u32)], solids: &[(i32, i32)], h: i32, cap: usize, starts: &mut Vec<Start>) -> usize {
    starts.clear();
    let k = units.len();
    if k == 0 {
        starts.push(Start { top: 0, end: 0 });
        return 1;
    }
    let ok = |c: usize| info[c].0 == 0 || (info[c].0 >= KEEP && info[c].1 - info[c].0 >= KEEP);
    // 次に置くものと、ここまでに置いた空いた所のいちばん下
    let (mut next, mut room) = (0, i32::MIN);
    let (mut top, mut end) = (units[0].top, units[0].top);
    loop {
        starts.push(Start { top, end });
        if starts.len() >= cap {
            return cap;
        }
        let mut limit = top.saturating_add(h);
        let before = room;
        let c = loop {
            room = before;
            let mut j = next;
            let empty = room <= top;
            while let Some(u) = units.get(j) {
                // 段の先頭にあるものは、収まらなくても置く
                let first = u.top <= top || j == next && empty;
                if u.kind == Kind::Room && limit > top && u.top < limit {
                    room = room.max(u.bottom);
                } else if u.bottom > limit && !first {
                    break;
                }
                j += 1;
            }
            if j == k && (room <= limit || limit <= top) {
                return starts.len();
            }
            let c = (next + 1..=j).rev().find(|&c| c == k || ok(c)).unwrap_or(j);
            // 空いた所を分ける位置が、重なりながら続く回り込みの行に掛かるなら、その上で分ける
            let over = solids.partition_point(|s| s.0 < limit).checked_sub(1).map(|i| solids[i]);
            match over {
                Some((from, to)) if to > limit && room > limit && units.get(c).is_none_or(|u| u.top > limit) => {
                    // 段の先頭から続いているなら、段に収まらなくても、終わりまで置く
                    limit = if from > top { from } else { to };
                }
                _ => break c,
            }
        };
        if room > limit && units.get(c).is_none_or(|u| u.top > limit) {
            // 空いた所を、段の終わりで分ける
            (next, top, end) = (c, limit, limit);
        } else {
            let Some(u) = units.get(c) else { return starts.len() };
            (next, top) = (c, u.top);
            end = if room > top || c == 0 { top } else { units[c - 1].bottom };
        }
    }
}
