// スクロールする箱の範囲と、スクロールに追従する箱（position: fixed / sticky）
//
// 要素の中のスクロールは、並べるときに中身をずらす。ページのスクロールに追従する箱は、
// スクロールしていない位置に並べておき、出来上がった表示リストの中で動かす（並べ直さない）。
use alloc::vec::Vec;

use engine::css::{Axes, CONTAIN_PAINT, Overflow, Position, ScrollbarWidth};

use crate::incr::move_entry;
use crate::turn::{Turn, sides};
use crate::*;

/// スクロールする箱（画素）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scroller {
    /// 今の位置（横, 縦）
    pub at: (i32, i32),
    /// 動ける範囲
    pub min: (i32, i32),
    pub max: (i32, i32),
    /// 内側の余白の箱の大きさ
    pub view: (i32, i32),
    /// 枠の左と上の太さ
    pub border: (i32, i32),
    /// 利用者が動かせる向き（overflow が auto か scroll）
    pub user: (bool, bool),
    /// スクロールバーを出さない向き
    pub bare: (bool, bool),
}

const THUMB: u32 = 0x8080_8080;

impl Scroller {
    /// スクロールバーのつまみ（横, 縦。内側の余白の箱の左上から）。scale は 1 CSS px の画素数（1/64）
    pub fn thumbs(&self, scale: i32) -> [Option<Rect>; 2] {
        let px = |v: i32| (v * scale / 64).max(1);
        let (gap, thick, least) = (px(2), px(6), px(24));
        let (w, h) = self.view;
        let thumb = |len: i32, range: i32, at: i32| {
            if range <= 0 || len <= 0 {
                return None;
            }
            let track = len - gap * 2;
            let size = ((track as i64 * len as i64 / (len as i64 + range as i64)) as i32).max(least);
            (size < track).then(|| (gap + ((track - size) as i64 * at as i64 / range as i64) as i32, size))
        };
        let x = thumb(w, self.max.0 - self.min.0, self.at.0 - self.min.0).filter(|_| self.user.0 && !self.bare.0);
        let y = thumb(h, self.max.1 - self.min.1, self.at.1 - self.min.1).filter(|_| self.user.1 && !self.bare.1);
        [
            x.map(|(at, size)| Rect { x: at, y: h - gap - thick, w: size, h: thick }),
            y.map(|(at, size)| Rect { x: w - gap - thick, y: at, w: thick, h: size }),
        ]
    }
}

/// 表示リストの中で動かす範囲
#[derive(Clone, Debug, Default)]
pub struct Shifts {
    /// entries の (始まり, 終わり, 横, 縦)
    pub entries: Vec<(u32, u32, i32, i32)>,
    /// links の (番号, 横, 縦)
    pub links: Vec<(u32, i32, i32)>,
}

impl Shifts {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.links.is_empty()
    }
}

impl DisplayList {
    /// 項目 at の画像が出る縦の範囲 (top, bottom)。たくさん並べる画像は、1 枚目だけでなく、並べる範囲の全体
    pub fn image_range(&self, at: usize) -> (i32, i32) {
        let before = at.checked_sub(1).and_then(|before| self.entries.get(before));
        let tiled = before.filter(|e| matches!(e.item, crate::Item::Repeat { .. }));
        tiled.or(self.entries.get(at)).map_or((0, 0), |e| (e.top, e.bottom))
    }

    pub fn shift(&mut self, shifts: &Shifts) {
        for &(a, b, dx, dy) in &shifts.entries {
            for e in self.entries.get_mut(a as usize..b as usize).unwrap_or_default() {
                move_entry(e, dx, dy);
            }
        }
        for &(i, dx, dy) in &shifts.links {
            for r in self.links.get_mut(i as usize).map_or(&mut [][..], |l| &mut l.rects) {
                r.x += dx;
                r.y += dy;
            }
        }
    }
}

/// fixed か sticky の箱。長さは画素
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub node: u32,
    pub fixed: bool,
    /// 上・右・下・左。auto は UNSET
    pub inset: [i32; 4],
    pub margin: [i32; 4],
    /// 包含ブロックの要素と、その枠と内側の余白
    pub cb: (u32, [i32; 4]),
    /// 中でスクロールする祖先と、その枠（なければページ）
    pub view: Option<(u32, [i32; 4])>,
    /// 文書の中の深さ
    pub depth: u32,
    /// この箱を含む、動く箱の要素
    pub parent: u32,
}

pub(crate) struct Mover {
    pub spec: Spec,
    /// 今ずらしている量
    pub at: (i32, i32),
}

/// 枠を edges（上・右・下・左）だけ縮める
pub(crate) fn inner(r: [i32; 4], edges: [i32; 4]) -> [i32; 4] {
    [r[0] + edges[3], r[1] + edges[0], r[2] - edges[1], r[3] - edges[2]]
}

fn moved(r: [i32; 4], by: (i32, i32)) -> [i32; 4] {
    [r[0] + by.0, r[1] + by.1, r[2] + by.0, r[3] + by.1]
}

/// Followers の箱 1 つ。長方形は x0, y0, x1, y1 で、追従して動く前の場所
#[derive(Clone)]
pub(crate) struct Follower {
    pub fixed: bool,
    pub inset: [i32; 4],
    pub margin: [i32; 4],
    /// この箱を含む箱の番号
    pub parent: Option<usize>,
    pub rect: Option<[i32; 4]>,
    /// 包含ブロックの中身の箱と、それを含む箱の番号
    pub holder: Option<([i32; 4], Option<usize>)>,
    /// 中でスクロールする祖先の中身の箱（いちばん外が None ならページ）
    pub view: Option<Option<([i32; 4], Option<usize>)>>,
    /// 今ずらしている量
    pub at: (i32, i32),
}

impl Follower {
    /// sticky の箱を動かす量
    fn stick(&self, rect: [i32; 4], cb: [i32; 4], view: [i32; 4]) -> (i32, i32) {
        let (ins, m) = (self.inset, self.margin);
        let axis = |lo: usize, hi: usize, a: usize, b: usize| {
            if ins[lo] != UNSET {
                let d = view[a] + ins[lo] - rect[a];
                if d > 0 {
                    return d.min((cb[b] - m[hi] - rect[b]).max(0));
                }
            }
            if ins[hi] != UNSET {
                let d = view[b] - ins[hi] - rect[b];
                if d < 0 {
                    return d.max((cb[a] + m[lo] - rect[a]).min(0));
                }
            }
            0
        };
        (axis(3, 1, 0, 2), axis(0, 2, 1, 3))
    }
}

/// ページのスクロールに追従する箱（fixed と sticky）の写し。もとの Layouter を並べ直した後でも、
/// 写したときの表示リストを動かせる
#[derive(Clone, Default)]
pub struct Followers {
    pub(crate) list: Vec<Follower>, // 祖先が先
    /// 動かす entries の (始まり, 終わり, 箱の番号) と、links の (番号, 箱の番号)
    pub(crate) moving: Vec<(u32, u32, u32)>,
    pub(crate) links: Vec<(u32, u32)>,
    pub(crate) size: (i32, i32),
}

impl Followers {
    /// ページのスクロール位置（画素）に合わせる。表示リストの動いた範囲を返す
    pub fn set_scroll(&mut self, (x, y): (i32, i32)) -> Shifts {
        let page = [x, y, x + self.size.0, y + self.size.1];
        let mut by: Vec<(i32, i32)> = Vec::with_capacity(self.list.len());
        for i in 0..self.list.len() {
            let f = &self.list[i];
            let base = |m: Option<usize>| m.filter(|&m| m < i).map_or((0, 0), |m| self.list[m].at);
            let at = if f.fixed {
                (x, y)
            } else {
                let from = base(f.parent);
                let view = match f.view {
                    Some(view) => view.map(|(r, m)| moved(r, base(m))),
                    None => Some(page),
                };
                match (f.rect, f.holder, view) {
                    (Some(rect), Some((cb, m)), Some(view)) => {
                        let d = f.stick(moved(rect, from), moved(cb, base(m)), view);
                        (from.0 + d.0, from.1 + d.1)
                    }
                    _ => from,
                }
            };
            by.push((at.0 - f.at.0, at.1 - f.at.1));
            self.list[i].at = at;
        }
        let by = |m: u32| by[m as usize];
        Shifts {
            entries: self.moving.iter().map(|&(a, b, m)| (a, b, by(m).0, by(m).1)).filter(|s| (s.2, s.3) != (0, 0)).collect(),
            links: self.links.iter().map(|&(i, m)| (i, by(m).0, by(m).1)).filter(|s| (s.1, s.2) != (0, 0)).collect(),
        }
    }
}

pub(crate) fn scrolls(o: Overflow) -> bool {
    !matches!(o, Overflow::Visible | Overflow::Clip)
}

impl<'a> Lay<'a> {
    /// 使う overflow（横, 縦）。html か body の指定はページに移り、箱には効かない（CSS Overflow 3 §3.3）
    pub(crate) fn overflow(&self, node: NodeId, st: Style<'a>) -> (Overflow, Overflow) {
        if node.index() as u32 == self.view_ov {
            return (Overflow::Visible, Overflow::Visible);
        }
        let b = st.boxs;
        match (b.overflow_x, b.overflow_y) {
            (Overflow::Visible, _) | (_, Overflow::Visible) if b.contained() & CONTAIN_PAINT != 0 => (Overflow::Clip, Overflow::Clip),
            v => v,
        }
    }

    /// 並べた中の fixed と sticky の箱。祖先が先
    pub(crate) fn specs(&self) -> Vec<Spec> {
        let mut v = Vec::new();
        for e in &self.out.entries {
            let Item::Layer { node, .. } = e.item else { continue };
            let n = NodeId::from_index(node as usize);
            if crate::tree::is_generated(n) {
                continue;
            }
            let Some(st) = self.styles.get(n) else { continue };
            if matches!(st.boxs.position, Position::Fixed | Position::Sticky) {
                v.extend(self.spec_of(n, st));
            }
        }
        v.sort_by_key(|s: &Spec| s.depth);
        v
    }

    fn spec_of(&self, n: NodeId, st: Style<'a>) -> Option<Spec> {
        use engine::css::Display;
        let fixed = st.boxs.position == Position::Fixed;
        let edges = |v: [Len; 4], auto: i32| [0, 1, 2, 3].map(|i| self.len(v[i], if i % 2 == 0 { self.vh } else { self.vw }).map_or(auto, px_of));
        let inset = edges(st.size.inset, UNSET);
        if !fixed && inset == [UNSET; 4] {
            return None;
        }
        let margin = [0, 1, 2, 3].map(|i| self.len(st.size.margin[i], self.vw).map_or(0, px_of));
        let mut s = Spec { node: n.index() as u32, fixed, inset, margin, cb: (NONE, [0; 4]), view: None, depth: 0, parent: NONE };
        let mut at = self.doc.flat_parent(n);
        let mut scroller = false;
        while let Some(a) = at {
            s.depth += 1;
            let Some(p) = self.styles.get(a) else { break };
            let border = p.border.width.map(|w| px_of(self.px(w)));
            if fixed && Self::holds_fixed(p) {
                return None; // 変換した祖先を基準に並べてある
            }
            if s.cb.0 == NONE
                && !matches!(p.boxs.display, Display::Inline | Display::Ruby | Display::RubyText | Display::Contents | Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup)
            {
                s.cb = (a.index() as u32, [0, 1, 2, 3].map(|i| border[i] + self.len(p.size.padding[i], self.vw).map_or(0, px_of)));
            }
            let (ox, oy) = self.overflow(a, p);
            if !scroller && (scrolls(ox) || scrolls(oy)) && p.boxs.display != Display::Contents {
                scroller = true;
                s.view = Some((a.index() as u32, border));
            }
            if s.parent == NONE && matches!(p.boxs.position, Position::Fixed | Position::Sticky) {
                s.parent = a.index() as u32;
            }
            at = self.doc.flat_parent(a);
        }
        Some(s)
    }

    /// スクロールする箱の中身を、今のスクロール位置にずらす。over は、はみ出した中身まで含めた範囲（x0, y0, x1, y1）
    pub(crate) fn scroll_box(&mut self, node: NodeId, st: Style<'a>, content: Mark, view: [i32; 4], border: (i32, i32), over: [i32; 4]) {
        let rtl = crate::turn::rtl(&st.text);
        let (ox, oy) = self.overflow(node, st);
        let mut s = Scroller { view: (view[2] - view[0], view[3] - view[1]), border, ..Scroller::default() };
        if rtl {
            s.min.0 = (over[0] - view[0]).min(0);
        } else {
            s.max.0 = (over[2] - view[2]).max(0);
        }
        s.max.1 = (over[3] - view[3]).max(0);
        let user = |o: Overflow| matches!(o, Overflow::Auto | Overflow::Scroll);
        s.user = (user(ox), user(oy));
        // scrollbar-width: none、::-webkit-scrollbar の display: none や幅・高さ 0 は、つまみを出さない
        let bar = self.styles.pseudo(node, engine::css::Pseudo::Scrollbar);
        let gone = |len: fn(Style<'a>) -> Len| {
            st.boxs.scrollbar_width == ScrollbarWidth::None
                || bar.is_some_and(|b| b.boxs.display == engine::css::Display::None || self.abs_len(len(b)) == Some(0))
        };
        s.bare = (gone(|b| b.size.height), gone(|b| b.size.width));
        // 覚えておく位置と範囲は、画面の向き
        let axes = self.styles.1;
        let (turn, back) = (Turn::of(axes), Turn::between(Axes::Down, axes));
        let (x, y) = back.way(self.offsets.get(&(node.index() as u32)).copied().unwrap_or_default());
        let at = (x.clamp(s.min.0, s.max.0), y.clamp(s.min.1, s.max.1));
        let to = self.mark();
        // 外の箱を基準に置く絶対配置の子の静的位置は、スクロールで動かない
        let at_abs = (content.a as usize).min(self.abs.len());
        let waiting = self.abs.split_off(at_abs);
        self.shift(content, to, -at.0 * 64, -at.1 * 64);
        self.abs.extend(waiting);
        let [x0, y0, x1, y1] = turn.span([s.min.0, s.min.1, s.max.0, s.max.1]);
        (s.at, s.min, s.max) = (turn.way(at), (x0, y0), (x1, y1));
        (s.view, s.user, s.bare) = (turn.size(s.view), turn.size(s.user), turn.size(s.bare));
        let [top, _, _, left] = sides(axes, Axes::Down, st.border.width);
        s.border = if axes == Axes::Down { border } else { (px_of(self.px(left)), px_of(self.px(top))) };
        let view = turn.span(view);
        if self.bars && st.text.visibility == Visibility::Visible && self.mute == 0 {
            for rect in s.thumbs(self.scale).into_iter().flatten() {
                let shape = push_shape(&mut self.out.shapes, Shape { radii: [(rect.w.min(rect.h) * RADIUS_UNIT / 2) as u16; 8], ..Shape::default() });
                let rect = back.rect(Rect { x: rect.x + view[0], y: rect.y + view[1], ..rect });
                self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::RRect { rect, color: st.flex.thumb.map_or(THUMB, |c| crate::argb(c)), shape, thumb: true } });
            }
        }
        if let Some(i) = self.inc.as_mut() {
            i.set_scroller(node.index() as u32, Some(s));
        }
    }
}
