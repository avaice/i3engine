// flexbox
mod grid;
pub(crate) use grid::{MAX_LOOKS, MAX_SPREAD, SubGrid, SzItem};
use alloc::vec::Vec;

use engine::css::{Align, BoxSizing, Display, FlexDirection, FlexWrap, Overflow, Position, Style, Visibility};
use engine::{NodeId, NodeKind};

use crate::inline::Flow;
use crate::*;

struct FItem<'a> {
    /// 要素。None なら、要素に包まれていない文字（node から次の兄弟の手前まで）
    el: bool,
    node: NodeId,
    st: Style<'a>,
    order: i32,
    /// 主軸の大きさ（枠まで含む）。flex-basis・下限・上限・伸び縮みの後の値
    base: i32,
    min: i32,
    max: i32,
    main: i32,
    /// 主軸の前後の余白（auto は 0。配るときに足す）
    m0: i32,
    m1: i32,
    auto0: bool,
    auto1: bool,
    frozen: bool,
    violation: i8,
    pos: i32,
    /// 交差軸の前後の余白
    c0: i32,
    c1: i32,
    cauto0: bool,
    cauto1: bool,
    /// 列のとき、枠まで含めた幅（UNSET なら中身まかせ）
    cross: i32,
    /// 並べたときの交差軸の大きさ（余白まで）と、基線の位置（行の頭から）
    nat: i32,
    asc: i32,
    /// 並べた後に動かした量
    dy: i32,
    out: Option<(BoxOut, Mark)>,
}

fn gap(l: Len) -> Len {
    if matches!(l, Len::Normal) { Len::ZERO } else { l }
}

/// flex-grow / flex-shrink の係数
fn factor(it: &FItem, grow: bool) -> i64 {
    if it.collapsed() {
        0
    } else if !it.el {
        if grow { 0 } else { ONE_F as i64 }
    } else if grow {
        it.st.flex.grow.max(0) as i64
    } else {
        it.st.flex.shrink.max(0) as i64
    }
}

impl FItem<'_> {
    /// visibility: collapse の項目（主軸の大きさは 0 で、交差軸の大きさだけ残る）
    fn collapsed(&self) -> bool {
        self.el && self.st.text.visibility == Visibility::Collapse
    }

    /// 上限と下限に収めた、仮の主軸の大きさ
    fn hyp(&self) -> i32 {
        self.base.max(self.min).min(self.max.max(self.min))
    }
}

/// 柔軟な長さを決める（仕様 9.7）。avail は、すき間を除いた主軸の大きさ
fn resolve_flex(line: &mut [FItem], avail: i64) {
    let hyp: i64 = line.iter().map(|i| (i.hyp() + i.m0 + i.m1) as i64).sum();
    let grow = hyp < avail;
    for it in line.iter_mut() {
        let hy = it.hyp();
        it.main = hy;
        it.frozen = factor(it, grow) == 0 || (grow && it.base > hy) || (!grow && it.base < hy);
    }
    let sum_used = |line: &[FItem]| -> i64 { line.iter().map(|i| (if i.frozen { i.main } else { i.base } + i.m0 + i.m1) as i64).sum() };
    let init_free = avail - sum_used(line);
    for _ in 0..line.len() + 1 {
        if line.iter().all(|i| i.frozen) {
            break;
        }
        let mut free = avail - sum_used(line);
        let sum_f: i64 = line.iter().filter(|i| !i.frozen).map(|i| factor(i, grow)).sum();
        if sum_f < ONE_F as i64 {
            let s = init_free * sum_f / ONE_F as i64;
            if s.abs() < free.abs() {
                free = s;
            }
        }
        let scaled: i128 = line.iter().filter(|i| !i.frozen).map(|i| factor(i, grow) as i128 * i.base.max(0) as i128).sum();
        let mut total = 0i64;
        for it in line.iter_mut() {
            if it.frozen {
                continue;
            }
            let f = factor(it, grow) as i128;
            let target = if free == 0 {
                it.base as i128
            } else if grow {
                if sum_f == 0 { it.base as i128 } else { it.base as i128 + free as i128 * f / sum_f as i128 }
            } else if scaled == 0 {
                it.base as i128
            } else {
                it.base as i128 + free as i128 * (f * it.base.max(0) as i128) / scaled
            };
            let target = target.clamp(-(POS as i128), POS as i128) as i64;
            let clamped = target.max(it.min as i64).min(it.max.max(it.min) as i64);
            // 凍結の判定には符号だけを残す。合計には差分そのものを使う。
            let violation = clamped - target;
            it.violation = violation.signum() as i8;
            total += violation;
            it.main = clamped.clamp(0, LIM as i64) as i32;
        }
        let sign = total.signum() as i8;
        for it in line.iter_mut() {
            if !it.frozen && (sign == 0 || it.violation == sign) {
                it.frozen = true;
            }
        }
    }
}

/// justify-content: （先頭の空き, 項目の間の空き）。free は余り（負もある）
// rev は主軸が書く向きと逆か、left は主軸の始まりが左か
fn justify_off(j: Align, free: i32, n: i32, row: bool, rev: bool, left: bool, safe: bool) -> (i32, i32) {
    // safe は、はみ出すなら start に倒す
    let j = if safe && free < 0 && !matches!(j, Align::SpaceBetween | Align::SpaceAround | Align::SpaceEvenly) { Align::Start } else { j };
    // 先頭 0・末尾 1・中央 2
    let side = match j {
        Align::FlexEnd => 1,
        Align::Center => 2,
        Align::Start => rev as i32,
        Align::End => !rev as i32,
        Align::Left if row => !left as i32,
        Align::Right if row => left as i32,
        // 主軸が横でなければ start と同じ
        Align::Left | Align::Right => rev as i32,
        Align::SpaceBetween if n > 1 && free > 0 => return (0, free / (n - 1)),
        Align::SpaceAround if free > 0 => return (free / n / 2, free / n),
        Align::SpaceEvenly if free > 0 => return (free / (n + 1), free / (n + 1)),
        _ => 0,
    };
    match side {
        1 => (free, 0),
        2 => (free / 2, 0),
        _ => (0, 0),
    }
}

impl<'a> Lay<'a> {
    fn flex_items(&mut self, node: NodeId, st: Style<'a>) -> Vec<FItem<'a>> {
        let doc = self.doc;
        let mut items = Vec::new();
        // display: contents の子は、その中身を直接の子として扱う
        let mut stack: [Option<NodeId>; 8] = [None; 8];
        let mut depth = 0;
        stack[0] = doc.flat_first_child(node);
        let mut inherit = [st; 8];
        loop {
            let Some(c) = stack[depth] else {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                continue;
            };
            stack[depth] = doc.flat_next_sibling(c);
            let (el, cst) = match doc.kind(c) {
                NodeKind::Text => {
                    // 続く文字の並びは、まとめて 1 つの無名の項目
                    let end = self.text_run_end(c);
                    stack[depth] = end;
                    let mut t = Some(c);
                    let mut blank = true;
                    while t != end {
                        let Some(n) = t else { break };
                        blank &= doc.kind(n) != NodeKind::Text || doc.text(n).bytes().all(|b| b.is_ascii_whitespace());
                        t = doc.flat_next_sibling(n);
                    }
                    if blank {
                        continue;
                    }
                    (false, inherit[depth])
                }
                NodeKind::Element => {
                    let Some(s) = self.styles.get(c) else { continue };
                    if s.boxs.display == Display::None || self.is_legend(c) {
                        continue;
                    }
                    if matches!(s.boxs.position, Position::Absolute | Position::Fixed) {
                        continue;
                    }
                    if s.boxs.display == Display::Contents && depth + 1 < stack.len() && self.replaced_kind(c).is_none() {
                        depth += 1;
                        stack[depth] = doc.flat_first_child(c);
                        // 文字の描き方は contents の要素から、箱の指定は親から
                        inherit[depth] = Style { text: s.text, ..st };
                        continue;
                    }
                    (true, s)
                }
                _ => continue,
            };
            items.push(FItem {
                el,
                node: c,
                st: cst,
                order: if el { cst.flex.order } else { 0 },
                base: 0,
                min: 0,
                max: LIM,
                main: 0,
                m0: 0,
                m1: 0,
                auto0: false,
                auto1: false,
                frozen: false,
                violation: 0,
                pos: 0,
                c0: 0,
                c1: 0,
                cauto0: false,
                cauto1: false,
                cross: UNSET,
                nat: 0,
                asc: UNSET,
                dy: 0,
                out: None,
            });
            if items.len() >= 50_000 {
                break;
            }
        }
        if items.iter().any(|i| i.order != 0) {
            items.sort_by_key(|i| i.order);
        }
        items
    }

    // 流れから外した子を、置き場所を覚えて登録する
    fn flex_abs(&mut self, node: NodeId, x: i32, y: i32) {
        let doc = self.doc;
        for c in doc.flat_children(node) {
            if doc.kind(c) != NodeKind::Element {
                continue;
            }
            if let Some(s) = self.styles.get(c) {
                if s.boxs.display != Display::None && matches!(s.boxs.position, Position::Absolute | Position::Fixed) {
                    self.abs.push(AbsItem { node: c, x, y, grid_size: None, flex_size: None, lean: None, fixed: s.boxs.position == Position::Fixed, mute: self.mute != 0, top: self.doc.top_layer(c).map_or(0, |i| i as u32 + 1), rtl: false, up: false, icb: u32::MAX });
                }
            }
        }
    }

    /// 絶対配置の箱 1 つを、余り free の中で揃える
    pub(crate) fn self_offset(a: Align, free: i32, safe: bool, rtl: bool) -> i32 {
        let end = match a {
            _ if safe && free < 0 => rtl,
            Align::Center => return free / 2,
            Align::Left => false,
            Align::Right => true,
            Align::End | Align::FlexEnd => !rtl,
            _ => rtl,
        };
        if end { free } else { 0 }
    }

    /// 両側の inset が決まった絶対配置の箱を、余り free の中で揃える。はみ出すときは、包含ブロックの中に収まるだけずらす（CSS Box Alignment 3 §4.4.1）
    pub(crate) fn abs_offset(a: Align, st: Style<'a>, bit: u8, free: i32, inset: [i32; 2], rtl: bool) -> i32 {
        let at = Self::self_offset(a, free, st.flex.safe & bit != 0, rtl);
        if free >= 0 || (st.flex.safe | st.flex.loose) & bit != 0 {
            return at;
        }
        // inset で狭めた範囲と包含ブロックを合わせた範囲で、箱を動かせる幅
        let (low, high) = (-inset[0].max(0), free + inset[1].max(0));
        if low <= high { at.clamp(low, high) } else if rtl { high } else { low }
    }

    /// flex の子の絶対配置の、静的位置。ただ 1 つの子として並べたときの位置（Flexbox 4.1）
    pub(crate) fn flex_offset(st: Style<'a>, s: Style<'a>, free_x: i32, free_y: i32) -> (i32, i32) {
        let f = st.flex;
        let row = matches!(f.direction, FlexDirection::Row | FlexDirection::RowReverse);
        let rev = matches!(f.direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
        let rtl = crate::turn::rtl(&st.text);
        let wrap_rev = f.wrap == FlexWrap::WrapReverse;
        let (free_main, free_cross) = if row { (free_x, free_y) } else { (free_y, free_x) };
        // 主軸の始まり（向きの反転を含む）と、書字方向の始まりが、右か下にあるか
        let (flip, back) = (rev != (row && rtl), row && rtl);
        let at_end = match f.justify_content {
            _ if f.safe & 1 != 0 && free_main < 0 => Some(back),
            Align::Center => None,
            Align::SpaceAround | Align::SpaceEvenly if free_main > 0 => None,
            Align::FlexEnd => Some(!flip),
            Align::Start => Some(back),
            Align::End => Some(!back),
            Align::Left if row => Some(false),
            Align::Right if row => Some(true),
            Align::Left | Align::Right => Some(back),
            _ => Some(flip),
        };
        let main = match at_end {
            None => free_main / 2,
            Some(true) => free_main,
            Some(false) => 0,
        };
        // 交差軸の始まりが、右か下にあるか
        let far = wrap_rev != (!row && rtl);
        let cross = match Self::lone_align(st, s) {
            _ if free_cross < 0 && Self::safe_of(st, s, true) => Align::Start,
            a => a,
        };
        let cross = match cross {
            Align::Center => free_cross / 2,
            Align::FlexEnd if !far => free_cross,
            Align::FlexEnd => 0,
            Align::End if row || !rtl => free_cross,
            Align::End => 0,
            Align::Start if row || !rtl => 0,
            Align::Start => free_cross,
            _ if far => free_cross,
            _ => 0,
        };
        if row { (main, cross) } else { (cross, main) }
    }

    /// first から続く文字の並びの、次の（文字でない）兄弟
    pub(crate) fn text_run_end(&self, first: NodeId) -> Option<NodeId> {
        let mut n = self.doc.flat_next_sibling(first);
        while let Some(x) = n {
            // コメントは文字の並びを切らない
            if self.doc.kind(x) == NodeKind::Element {
                break;
            }
            n = self.doc.flat_next_sibling(x);
        }
        n
    }

    fn item_intrinsic(&mut self, it: &FItem<'a>) -> (i32, i32) {
        if it.el {
            self.intrinsic(it.node, it.st)
        } else {
            self.flow_intrinsic(it.st, Some(it.node), self.text_run_end(it.node))
        }
    }

    /// 子の、width の指定を無視した中身の幅（最小, 最大）。枠まで含む
    fn item_content(&mut self, it: &FItem<'a>) -> (i32, i32) {
        if it.el {
            self.intrinsic_content(it.node, it.st)
        } else {
            self.item_intrinsic(it)
        }
    }

    pub(crate) fn flex_intrinsic(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        let items = self.flex_items(node, st);
        let row = matches!(st.flex.direction, FlexDirection::Row | FlexDirection::RowReverse);
        let g = if row { self.abs_len(gap(st.flex.column_gap)).unwrap_or(0) } else { 0 };
        let (mut mn, mut mx) = (0i32, 0i32);
        if !row && st.flex.wrap != FlexWrap::Nowrap {
            // 折り返す列: 高さの上限で行に分け、行の幅を足す
            let sz = st.size;
            let vx = self.side(st, 0, 0) + self.side(st, 0, 2);
            let bb = st.boxs.box_sizing == BoxSizing::BorderBox;
            let lim = |l: Len| self.abs_len(l).map(|v| if bb { (v - vx).max(0) } else { v });
            if let Some(h) = lim(sz.height).or_else(|| lim(sz.max_height)) {
                let gm = self.abs_len(gap(st.flex.row_gap)).unwrap_or(0);
                let gc = self.abs_len(gap(st.flex.column_gap)).unwrap_or(0);
                let (mut used, mut cross, mut lines) = (0i32, 0i32, 0i32);
                let mut n = 0;
                for it in items.iter() {
                    let (a, b) = self.item_intrinsic(it);
                    let _ = a;
                    let mut m = 0;
                    let mut main = 0;
                    if it.el {
                        let s = it.st;
                        m = self.abs_len(s.size.margin[1]).unwrap_or(0) + self.abs_len(s.size.margin[3]).unwrap_or(0);
                        let ivx = self.side(s, 0, 0) + self.side(s, 0, 2);
                        let ibb = s.boxs.box_sizing == BoxSizing::BorderBox;
                        let full = |v: i32| if ibb { v.max(ivx) } else { v.max(0) + ivx };
                        let spec = |l: Len| self.abs_len(l).map(full);
                        main = match s.flex.basis {
                            Len::Auto | Len::Content => spec(s.size.height).unwrap_or(0),
                            l => spec(l).unwrap_or(0),
                        };
                        if let Some(v) = spec(s.size.max_height) {
                            main = main.min(v);
                        }
                        if let Some(v) = spec(s.size.min_height) {
                            main = main.max(v);
                        }
                        main += self.abs_len(s.size.margin[0]).unwrap_or(0) + self.abs_len(s.size.margin[2]).unwrap_or(0);
                    }
                    if n > 0 && used + gm + main > h {
                        mx = mx.saturating_add(cross);
                        lines += 1;
                        used = 0;
                        cross = 0;
                        n = 0;
                    }
                    used = used.saturating_add(main + if n > 0 { gm } else { 0 });
                    cross = cross.max(b + m);
                    mn = mn.max(a + m);
                    n += 1;
                }
                mx = mx.saturating_add(cross).saturating_add(gc.saturating_mul(lines));
                return (mn, mx.max(mn));
            }
        }
        for (i, it) in items.iter().enumerate() {
            let (mut a, mut b) = self.item_intrinsic(it);
            if row && it.collapsed() {
                a = 0;
                b = 0;
            }
            if it.el && row && it.st.size.width == Len::Auto {
                // 縦横比があって高さが決まっていれば、幅は高さから
                if let Some((rw, rh)) = self.box_ratio(it.node, it.st) {
                    let s = it.st;
                    let vx = self.side(s, 0, 0) + self.side(s, 0, 2);
                    let hx = self.side(s, 0, 1) + self.side(s, 0, 3);
                    let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
                    let cvx = self.side(st, 0, 0) + self.side(st, 0, 2);
                    let cbb = st.boxs.box_sizing == BoxSizing::BorderBox;
                    let hb = match s.size.height {
                        Len::Px(_) => self.abs_len(s.size.height).map(|v| if bb { v } else { v + vx }),
                        Len::Auto if Self::align_of(st, s, true) == Align::Stretch => self.abs_len(st.size.height).map(|v| {
                            let c = if cbb { v - cvx } else { v };
                            c - self.abs_len(s.size.margin[0]).unwrap_or(0) - self.abs_len(s.size.margin[2]).unwrap_or(0)
                        }),
                        _ => None,
                    };
                    if let Some(hb) = hb {
                        let wv = if bb { hb as i64 * rw as i64 / rh as i64 } else { (hb - vx).max(0) as i64 * rw as i64 / rh as i64 + hx as i64 };
                        a = wv.clamp(0, LIM as i64) as i32;
                        b = a;
                    }
                }
            }
            if it.el {
                let m = self.abs_len(it.st.size.margin[1]).unwrap_or(0) + self.abs_len(it.st.size.margin[3]).unwrap_or(0);
                a += m;
                b += m;
            }
            if row {
                let gg = if i > 0 { g } else { 0 };
                mx = mx.saturating_add(b).saturating_add(gg);
                mn = if st.flex.wrap == FlexWrap::Nowrap { mn.saturating_add(a).saturating_add(gg) } else { mn.max(a) };
            } else {
                mn = mn.max(a);
                mx = mx.max(b);
            }
        }
        (mn, mx.max(mn))
    }

    /// スクロールコンテナか（片方の軸が visible でも clip でもなければ、もう片方も auto になる）
    fn scroller(s: Style<'a>) -> bool {
        let sc = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
        sc(s.boxs.overflow_x) || sc(s.boxs.overflow_y)
    }

    fn align_of(st: Style<'a>, item: Style<'a>, el: bool) -> Align {
        let a = if el { item.flex.align_self } else { Align::Auto };
        // 列の flex だけ、交差軸が行の向きになる
        let column = matches!(st.boxs.display, Display::Flex | Display::InlineFlex) && matches!(st.flex.direction, FlexDirection::Column | FlexDirection::ColumnReverse);
        match crate::turn::own_side(if a == Align::Auto { st.flex.align_items } else { a }, &st.text, &item.text, column) {
            Align::Normal | Align::Auto => Align::Stretch,
            v => v,
        }
    }

    /// 子が 1 つだけのときの align_of。last baseline は、代わりの揃え方（end）になる
    fn lone_align(st: Style<'a>, item: Style<'a>) -> Align {
        let last = if item.flex.align_self != Align::Auto { item.flex.last & 4 } else { st.flex.last & 2 };
        match Self::align_of(st, item, true) {
            Align::Baseline if last != 0 => Align::End,
            v => v,
        }
    }

    /// 子の justify-self（auto なら入れ物の justify-items）
    pub(crate) fn justify_of(st: Style<'a>, item: Style<'a>) -> Align {
        let a = if item.flex.justify_self == Align::Auto { st.flex.justify_items } else { item.flex.justify_self };
        crate::turn::own_side(a, &st.text, &item.text, true)
    }

    /// 子の justify-self（auto なら justify-items）に safe が付いているか
    pub(crate) fn justify_safe(st: Style<'a>, item: Style<'a>) -> bool {
        if item.flex.justify_self != Align::Auto { item.flex.safe & 32 != 0 } else { st.flex.safe & 16 != 0 }
    }

    /// 子の align-self（auto なら align-items）に safe が付いているか
    fn safe_of(st: Style<'a>, item: Style<'a>, el: bool) -> bool {
        if el && item.flex.align_self != Align::Auto { item.flex.safe & 4 != 0 } else { st.flex.safe & 2 != 0 }
    }

    /// 枠と余白の片側（padding の割合は幅 w が基準）
    fn side(&self, s: Style<'a>, w: i32, i: usize) -> i32 {
        self.len(s.size.padding[i], w).unwrap_or(0).max(0) + self.px(s.border.width[i])
    }

    /// 長さのキーワード（min-content など）を、中身の幅から決める。avail は fit-content が使う空き
    fn size_kw(l: Len, mn: i32, mx: i32, avail: i32) -> Option<i32> {
        match l {
            Len::MinContent => Some(mn),
            Len::MaxContent => Some(mx),
            Len::FitContent => Some(mx.min(avail.max(mn))),
            Len::Stretch => Some(avail),
            _ => None,
        }
    }

    /// 縦横比のある子の、内容に基づく最小の大きさの提案を、反対側の min / max を縦横比で移した値で挟む。row は主軸が横
    fn ratio_clamp(&mut self, node: NodeId, s: Style<'a>, c: i32, row: bool, w: i32) -> i32 {
        let Some((rw, rh)) = self.box_ratio(node, s) else { return c };
        let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
        let (hx, vx) = (self.side(s, w, 1) + self.side(s, w, 3), self.side(s, w, 0) + self.side(s, w, 2));
        // 反対側（row なら高さ）の指定の長さ（枠まで含む）を、主軸の大きさに移す
        let (cross_x, main_x) = if row { (vx, hx) } else { (hx, vx) };
        let (num, den) = if row { (rw as i64, rh as i64) } else { (rh as i64, rw as i64) };
        let tr = |v: i32| {
            let b = if bb { v.max(cross_x) } else { v.max(0) + cross_x };
            let m = if bb { b as i64 * num / den.max(1) } else { (b - cross_x).max(0) as i64 * num / den.max(1) + main_x as i64 };
            m.clamp(0, LIM as i64) as i32
        };
        let (max_l, min_l) = if row { (s.size.max_height, s.size.min_height) } else { (s.size.max_width, s.size.min_width) };
        let mut c = c;
        if let Some(v) = self.abs_len(max_l) {
            c = c.min(tr(v));
        }
        if let Some(v) = self.abs_len(min_l) {
            c = c.max(tr(v));
        }
        c
    }

    /// fit-content(長さか割合) を、中身の幅（枠まで含む）から決める。arg は引数の大きさ
    fn fit_kw(l: Len, mn: i32, mx: i32, arg: i32, hx: i32, bb: bool) -> Option<i32> {
        match l {
            Len::FitPx(_) | Len::FitPct(_) => Some(mx.min(mn.max(if bb { arg.max(hx) } else { arg.max(0) + hx }))),
            _ => None,
        }
    }

    /// 行の（先頭の位置, 間隔, 伸ばす量）を align-content から決める。free は余り、rev は wrap-reverse
    fn content_off(ac: Align, free: i32, n: i32, rev: bool, safe: bool) -> (i32, i32, i32) {
        if safe && free < 0 {
            return (0, 0, 0);
        }
        let start = if rev { (free, 0, 0) } else { (0, 0, 0) };
        let end = if rev { (0, 0, 0) } else { (free, 0, 0) };
        match ac {
            Align::Normal | Align::Auto | Align::Stretch => (0, 0, if free > 0 { free / n } else { 0 }),
            Align::FlexEnd => end,
            Align::Start => (0, 0, 0),
            Align::End => (free, 0, 0),
            Align::Center => (free / 2, 0, 0),
            Align::SpaceBetween => {
                if n > 1 && free > 0 {
                    (0, free / (n - 1), 0)
                } else {
                    start
                }
            }
            Align::SpaceAround => {
                if free > 0 {
                    (free / n / 2, free / n, 0)
                } else {
                    start
                }
            }
            Align::SpaceEvenly => {
                if free > 0 {
                    (free / (n + 1), free / (n + 1), 0)
                } else {
                    start
                }
            }
            _ => start,
        }
    }

    /// (x, y) から幅 w に並べ、（高さ, 基線）を返す。height は高さの指定、min_h は下限
    #[inline(never)]
    pub(crate) fn flex(&mut self, node: NodeId, st: Style<'a>, x: i32, y: i32, w: i32, height: Option<i32>, min_h: i32, max_h: i32) -> (i32, i32) {
        let f = st.flex;
        let def_h = core::mem::replace(&mut self.flex_ratio_h, UNSET);
        let mut items = self.flex_items(node, st);
        self.flex_abs(node, x, y);
        if matches!(f.direction, FlexDirection::Column | FlexDirection::ColumnReverse) {
            // 縦横比から決まる高さは、折り返す列の行の長さの基準になる
            let height = height.or_else(|| (def_h != UNSET && f.wrap != FlexWrap::Nowrap).then(|| def_h.max(min_h)));
            return self.flex_column(node, st, items, x, y, w, height, min_h, max_h);
        }
        let reverse = f.direction == FlexDirection::RowReverse;
        let right = reverse != (crate::turn::rtl(&st.text)); // 主軸の始まりが右
        let wrap_rev = f.wrap == FlexWrap::WrapReverse;
        let gap_main = self.len(gap(f.column_gap), w).unwrap_or(0).max(0);
        let gap_cross = self.len(gap(f.row_gap), height.unwrap_or(0)).unwrap_or(0).max(0);

        // 伸び縮みの前の大きさ
        for i in 0..items.len() {
            // 直交する箱の行の長さは、決まっている高さから（CSS Writing Modes 4 §7.3）
            let outer = self.intr_h;
            if let Some(h) = height.filter(|_| self.vertical && items[i].el && self.crosses(items[i].node, items[i].st)) {
                let m = items[i].st.size.margin;
                self.intr_h = (h - self.len(m[0], w).unwrap_or(0) - self.len(m[2], w).unwrap_or(0)).max(0);
            }
            let (cmn, cmx) = self.item_content(&items[i]);
            self.intr_h = outer;
            let it = &mut items[i];
            if !it.el {
                it.base = cmx;
                it.min = cmn;
                it.main = cmx;
                continue;
            }
            let s = it.st;
            let sz = s.size;
            let hx = self.side(s, w, 1) + self.side(s, w, 3);
            let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
            let full = |v: i32| if bb { v.max(hx) } else { v.max(0) + hx };
            let ml = self.len(sz.margin[3], w);
            let mr = self.len(sz.margin[1], w);
            it.m0 = ml.unwrap_or(0);
            it.m1 = mr.unwrap_or(0);
            it.auto0 = sz.margin[3] == Len::Auto;
            it.auto1 = sz.margin[1] == Len::Auto;
            it.c0 = self.len(sz.margin[0], w).unwrap_or(0);
            it.c1 = self.len(sz.margin[2], w).unwrap_or(0);
            it.cauto0 = sz.margin[0] == Len::Auto;
            it.cauto1 = sz.margin[2] == Len::Auto;
            let room = w - it.m0 - it.m1;
            let fargs = [sz.width, sz.max_width, sz.min_width, s.flex.basis].map(|l| (l, self.fit_arg(l, w)));
            let fit = |l: Len| Self::fit_kw(l, cmn, cmx, fargs.iter().find(|a| a.0 == l).map_or(0, |a| a.1), hx, bb);
            let kw = |l: Len| Self::size_kw(l, cmn, cmx, room).or_else(|| fit(l));
            let spec_w = kw(sz.width).or_else(|| self.len(sz.width, w).map(full));
            let mut width = spec_w;
            let mut ratio_w = None;
            // 縦横比があって、交差軸（高さ）が決まっていれば、そこから幅を決める
            if width.is_none() || s.flex.basis == Len::Content || s.boxs.aspect_ratio.ratio.is_some() {
                if let Some((rw, rh)) = self.box_ratio(it.node, s) {
                    let vx = self.side(s, w, 0) + self.side(s, w, 2);
                    let vbb = bb;
                    let hb = match sz.height {
                        Len::Px(_) => self.abs_len(sz.height).map(|v| if vbb { v.max(vx) } else { v.max(0) + vx }),
                        Len::Percent(_) | Len::Calc(_) => height
                            .or(Some(def_h).filter(|&d| d != UNSET))
                            .and_then(|h| self.len(sz.height, h))
                            .map(|v| if vbb { v.max(vx) } else { v.max(0) + vx }),
                        Len::Auto if f.wrap == FlexWrap::Nowrap && !it.cauto0 && !it.cauto1 && Self::align_of(st, s, true) == Align::Stretch => {
                            height.or(Some(def_h).filter(|&d| d != UNSET)).map(|h| (h - it.c0 - it.c1).max(0))
                        }
                        _ => None,
                    };
                    if let Some(hb) = hb {
                        let wv = if bb { hb as i64 * rw as i64 / rh as i64 } else { (hb - vx).max(0) as i64 * rw as i64 / rh as i64 + hx as i64 };
                        ratio_w = Some(wv.clamp(0, LIM as i64) as i32);
                        width = width.or(ratio_w);
                    }
                }
            }
            it.base = match s.flex.basis {
                Len::Auto => width.unwrap_or(cmx),
                Len::Content => ratio_w.unwrap_or(cmx),
                l => kw(l).or_else(|| self.len(l, w).map(full)).unwrap_or(width.unwrap_or(cmx)),
            };
            it.max = kw(sz.max_width).or_else(|| self.len(sz.max_width, w).map(full)).unwrap_or(LIM);
            it.min = match sz.min_width {
                Len::Auto => {
                    if Self::scroller(s) {
                        hx
                    } else {
                        // 中身の最小の幅（高さから縦横比で決まるなら、その幅）。幅の指定があれば、それより大きくしない
                        let c = self.ratio_clamp(it.node, s, ratio_w.map_or(cmn, |v| v.max(cmn)), true, w);
                        let c = spec_w.map_or(c, |v| v.min(c));
                        c.min(it.max)
                    }
                }
                l => kw(l).or_else(|| self.len(l, w).map(full)).unwrap_or(hx),
            };
            it.max = it.max.max(it.min);
            if it.collapsed() {
                (it.base, it.min, it.max) = (0, 0, 0);
            }
        }

        // 行に分ける
        let mut lines: Vec<(usize, usize)> = Vec::new();
        if f.wrap == FlexWrap::Nowrap {
            lines.push((0, items.len()));
        } else {
            let (mut start, mut used) = (0, 0i32);
            for i in 0..items.len() {
                let o = items[i].hyp() + items[i].m0 + items[i].m1;
                // 割合の幅を 1/64 画素に丸めた分のはみ出しは見逃す
                if i > start && used.saturating_add(gap_main).saturating_add(o) > w.saturating_add((i - start) as i32 + 1) {
                    lines.push((start, i));
                    start = i;
                    used = 0;
                }
                used = used.saturating_add(o + if i > start { gap_main } else { 0 });
            }
            lines.push((start, items.len()));
        }
        lines.retain(|l| l.1 > l.0);
        let nl = lines.len();

        // 主軸: 伸び縮みと、余りの配り方
        for &(a, b) in &lines {
            let n = b - a;
            let gaps = gap_main.saturating_mul(n as i32 - 1).min(POS);
            let line = &mut items[a..b];
            resolve_flex(line, w as i64 - gaps as i64);
            let used: i64 = line.iter().map(|i| (i.main + i.m0 + i.m1) as i64).sum::<i64>() + gaps as i64;
            let mut free = (w as i64 - used).clamp(-(LIM as i64), LIM as i64) as i32;
            let autos = line.iter().map(|i| i.auto0 as i32 + i.auto1 as i32).sum::<i32>();
            if autos > 0 && free > 0 {
                let each = free / autos;
                for it in line.iter_mut() {
                    if it.auto0 {
                        it.m0 += each;
                    }
                    if it.auto1 {
                        it.m1 += each;
                    }
                }
                free = 0;
            }
            let (off, between) = justify_off(f.justify_content, free, n as i32, true, reverse, !right, f.safe & 1 != 0);
            let mut px = off;
            for it in line.iter_mut() {
                let outer = it.main + it.m0 + it.m1;
                it.pos = if right { w - px - outer } else { px };
                px = cl(px.saturating_add(outer + gap_main + between));
            }
        }

        // 交差軸: まず本来の高さで並べて、行の高さを決める。前に測ったときと同じ条件なら、並べるのは後の 1 度だけでよい
        // 子の割合の高さの基準。縦横比から決まる高さも含む
        let basis = height.or(Some(def_h).filter(|&d| d != UNSET));
        let known = self.row_known(&mut items, w, basis);
        let start_snap = self.snapshot();
        let mut cur = y;
        let mut ly_nat = Vec::with_capacity(nl);
        let mut partly = false;
        for &(a, b) in &lines {
            let ly = snap(cur);
            ly_nat.push(ly);
            if !known {
                partly |= self.row_measure(node, st, &mut items[a..b], x, w, ly, basis);
            }
            let lc = Self::line_cross(st, &items[a..b]);
            cur = cl(ly + cl(lc) + gap_cross);
        }
        let mut lcs: Vec<i32> = lines.iter().map(|&(a, b)| Self::line_cross(st, &items[a..b])).collect();
        let single = f.wrap == FlexWrap::Nowrap;
        if single && nl > 0 {
            if let Some(h) = height {
                lcs[0] = h;
            }
            lcs[0] = lcs[0].max(min_h);
        }
        // 行は 1 画素に丸めた位置に並ぶので、高さも同じ順に足す
        let mut c = y;
        for &l in &lcs {
            c = cl(snap(c) + l + gap_cross);
        }
        let sum = if nl > 0 { c - gap_cross - y } else { 0 };
        let total = match height {
            Some(h) => h.max(min_h),
            None => sum.max(min_h),
        };
        let (mut off, mut between) = (0, 0);
        if !single && nl > 0 {
            let (o, b, s) = Self::content_off(f.align_content, total - sum, nl as i32, wrap_rev, f.safe & 8 != 0);
            off = o;
            between = b;
            if s > 0 {
                for l in lcs.iter_mut() {
                    *l += s;
                }
            }
        }
        // 行の置き場所（wrap-reverse は後ろの行が上）
        let mut ly_fin = alloc::vec![0i32; nl];
        let mut c = y + off;
        for k in 0..nl {
            let li = if wrap_rev { nl - 1 - k } else { k };
            ly_fin[li] = snap(c);
            c = cl(c + lcs[li] + gap_cross + between);
        }
        // 伸ばす子の高さを指定して並べ直すか
        let mut redo = false;
        if self.may_redo() {
            'o: for (k, &(a, b)) in lines.iter().enumerate() {
                for it in &items[a..b] {
                    if it.el
                        && !it.cauto0
                        && !it.cauto1
                        && it.st.size.height == Len::Auto
                        && Self::align_of(st, it.st, true) == Align::Stretch
                        && (lcs[k] - it.nat >= 64 || it.nat - lcs[k] >= 64 && !matches!(it.st.boxs.display, Display::Table | Display::InlineTable))
                    {
                        redo = true;
                        break 'o;
                    }
                }
            }
        }
        if redo || known {
            if !known {
                self.rewind(&start_snap);
            }
            for (k, &(a, b)) in lines.iter().enumerate() {
                self.row_line(node, st, &mut items[a..b], x, w, ly_fin[k], basis, redo.then_some(lcs[k]));
            }
        } else if partly {
            // 測っただけで済むなら、そのとおりに並べる
            self.rewind(&start_snap);
            for (k, &(a, b)) in lines.iter().enumerate() {
                self.row_line(node, st, &mut items[a..b], x, w, ly_nat[k], basis, None);
            }
        }
        self.release(start_snap);
        let mut baseline = UNSET;
        for (k, &(a, b)) in lines.iter().enumerate() {
            let shift = if redo || known { 0 } else { ly_fin[k] - ly_nat[k] };
            self.row_align(st, &mut items[a..b], lcs[k], shift, redo, wrap_rev);
            if k == 0 {
                let first = items[a..b].iter().find(|i| i.el && Self::align_of(st, i.st, true) == Align::Baseline).or(items.get(a));
                if let Some(i) = first {
                    if let Some((o, _)) = i.out {
                        if o.baseline != UNSET {
                            baseline = o.y + o.baseline + i.dy;
                        }
                    }
                }
            }
        }
        let h = if nl > 0 { total } else { 0 };
        (h.max(0), baseline)
    }

    fn row_key(it: &FItem<'a>, w: i32, height: Option<i32>) -> NatKey {
        (it.node.index() as u32, if it.el { 0 } else { 4 }, it.main, w, height.unwrap_or(UNSET))
    }

    /// 子の本来の高さが全部分かっていれば、nat と asc に入れる
    fn row_known(&mut self, items: &mut [FItem<'a>], w: i32, height: Option<i32>) -> bool {
        for it in items {
            let Some(&(nat, asc)) = self.naturals.get(&Self::row_key(it, w, height)) else { return false };
            (it.nat, it.asc) = (nat, asc);
        }
        true
    }

    /// 行の頭 ly に並べて、子の本来の高さを測る。中身の変わっていない子は、並べずに前回測った高さを使う（あれば true）
    #[allow(clippy::too_many_arguments)]
    fn row_measure(&mut self, node: NodeId, st: Style<'a>, line: &mut [FItem<'a>], x: i32, w: i32, ly: i32, height: Option<i32>) -> bool {
        let mut partly = false;
        for it in line.iter_mut() {
            let key = it.el.then(|| self.row_input(st, it, x, w, ly, height, None)).and_then(|(cx, opt)| self.box_key(it.node, it.st, &cx, &opt));
            if let Some(kept) = self.kept(it.node, 0, key, ly) {
                partly = true;
                (it.nat, it.asc) = kept;
                self.naturals.insert(Self::row_key(it, w, height), kept);
                continue;
            }
            let pct = self.pct_miss.replace(false);
            self.row_line(node, st, core::slice::from_mut(it), x, w, ly, height, None);
            self.keep(it.node, 0, key, ly, (it.nat, it.asc), pct);
        }
        partly
    }

    // 子を行に並べるときの入力
    #[allow(clippy::too_many_arguments)]
    fn row_input(&self, st: Style<'a>, it: &FItem<'a>, x: i32, w: i32, ly: i32, height: Option<i32>, lc: Option<i32>) -> (Ctx, BoxOpt) {
        let auto_ml = it.m0 - self.len(it.st.size.margin[3], w).unwrap_or(0);
        let cx = Ctx { x: x + it.pos + auto_ml, w, y: ly, pending: Margin::ZERO, top_escape: false, h: height.unwrap_or(UNSET) };
        let mut opt = BoxOpt::fixed(it.main);
        let stretch = Self::align_of(st, it.st, true) == Align::Stretch && !it.cauto0 && !it.cauto1;
        // 縦横比のある子は、行の高さが決まっていれば、それに伸ばす（比より優先）
        let target = lc.or(height.filter(|_| st.flex.wrap == FlexWrap::Nowrap && it.st.boxs.aspect_ratio.ratio.is_some()));
        if let (true, Some(l)) = (stretch, target) {
            if it.st.size.height == Len::Auto {
                opt.force_h = (l - it.c0 - it.c1).max(0);
            }
        }
        (cx, opt)
    }

    /// 行の頭 ly に、子を主軸の位置 pos で並べる。lc があれば、伸ばす子の高さを指定する
    #[allow(clippy::too_many_arguments)]
    fn row_line(&mut self, node: NodeId, st: Style<'a>, line: &mut [FItem<'a>], x: i32, w: i32, ly: i32, height: Option<i32>, lc: Option<i32>) {
        for it in line.iter_mut() {
            let out = if it.el {
                let (cx, opt) = self.row_input(st, it, x, w, ly, height, lc);
                self.item_box(|s| s.layout_box(it.node, it.st, &cx, &opt))
            } else {
                self.item_box(|s| s.anon_box(node, it.node, it.st, x + it.pos, ly, it.main))
            };
            let to = self.mark();
            it.nat = out.y - ly + out.h + out.mb.value();
            // 基線が箱の外にあるときは、箱の縁に収める
            it.asc = if out.baseline != UNSET { out.y - ly + out.baseline.clamp(0, out.h) } else { out.y - ly + out.h };
            it.dy = 0;
            it.out = Some((out, to));
            if lc.is_none() {
                self.naturals.insert(Self::row_key(it, w, height), (it.nat, it.asc));
            }
        }
    }

    /// 行の交差軸の大きさ（基線で揃える子は、基線の上と下を別に数える）
    fn line_cross(st: Style<'a>, line: &[FItem<'a>]) -> i32 {
        let (mut above, mut below, mut other) = (0, 0, 0);
        for it in line {
            if it.el && !it.cauto0 && !it.cauto1 && Self::align_of(st, it.st, true) == Align::Baseline {
                above = above.max(it.asc);
                below = below.max(it.nat - it.asc);
            } else {
                other = other.max(it.nat);
            }
        }
        other.max(above + below)
    }

    /// 行の中での交差軸の揃え。shift は行ごと動かす量
    fn row_align(&mut self, st: Style<'a>, line: &mut [FItem<'a>], lc: i32, shift: i32, relaid: bool, wrap_rev: bool) {
        let above = line
            .iter()
            .filter(|i| i.el && !i.cauto0 && !i.cauto1 && Self::align_of(st, i.st, true) == Align::Baseline)
            .map(|i| i.asc)
            .max()
            .unwrap_or(0);
        for it in line.iter_mut() {
            let Some((out, to)) = it.out else { continue };
            let room = lc - it.nat;
            let mut dy = 0;
            if it.cauto0 || it.cauto1 {
                if room > 0 {
                    dy = if it.cauto0 && it.cauto1 { room / 2 } else if it.cauto0 { room } else { 0 };
                }
            } else {
                let safe = room < 0 && Self::safe_of(st, it.st, it.el);
                match Self::align_of(st, it.st, it.el) {
                    _ if safe => {}
                    Align::Stretch => {
                        if it.el && it.st.size.height == Len::Auto && !relaid && room > 0 {
                            self.deco_child(it.node, &out, it.st, [out.x, out.y, out.w, out.h + room]);
                        }
                    }
                    Align::Center => dy = room / 2,
                    Align::FlexEnd if !wrap_rev => dy = room,
                    Align::FlexStart if wrap_rev => dy = room,
                    Align::End => dy = room,
                    Align::Baseline => dy = above - it.asc,
                    _ => {}
                }
            }
            let d = snap(dy) + shift;
            if d != 0 {
                self.shift(out.from, to, 0, d);
            }
            self.settle_lines(&out, 0, d);
            it.dy = d;
        }
    }

    // 要素に包まれていない文字の箱
    fn anon_box(&mut self, parent: NodeId, first: NodeId, st: Style<'a>, x: i32, y: i32, w: i32) -> BoxOut {
        let from = self.mark();
        let (x, y) = (snap(x), snap(y));
        let mut fl = Flow::new(x, w, y, false);
        let stop = self.text_run_end(first);
        self.flow(parent, st, Some(first), stop, &mut fl, false);
        BoxOut {
            x,
            y,
            w,
            h: fl.y - y,
            mt: Margin::ZERO,
            mb: Margin::ZERO,
            ml: 0,
            mr: 0,
            empty: false,
            baseline: if fl.last_base != UNSET { fl.last_base - y } else { UNSET },
            from,
            deco: 0,
            bw: [0; 4],
            lines: incr::NO_OVER,
        }
    }

    /// 列の子の幅（枠まで含む）を決める。stretch は、行いっぱいに伸ばしてよいか
    fn col_cross(&mut self, node: NodeId, it: &mut FItem<'a>, st: Style<'a>, w: i32, stretch_to: Option<i32>) {
        if !it.el {
            // 無名の項目も、stretch 以外なら中身の幅（fit-content）で並べる
            it.cross = if Self::align_of(st, it.st, false) == Align::Stretch {
                w
            } else {
                let (mn, mx) = self.item_intrinsic(it);
                mx.min(w.max(mn))
            };
            return;
        }
        let s = it.st;
        let sz = s.size;
        let hx = self.side(s, w, 1) + self.side(s, w, 3);
        let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
        let full = |v: i32| if bb { v.max(hx) } else { v.max(0) + hx };
        let (cmn, cmx) = self.intrinsic_content(it.node, s);
        let _ = node;
        let room = (w - it.c0 - it.c1).max(0);
        let fargs = [sz.width, sz.max_width, sz.min_width].map(|l| (l, self.fit_arg(l, w)));
        let fit = |l: Len| Self::fit_kw(l, cmn, cmx, fargs.iter().find(|a| a.0 == l).map_or(0, |a| a.1), hx, bb);
        let kw = |l: Len| Self::size_kw(l, cmn, cmx, room).or_else(|| fit(l));
        let width = kw(sz.width).or_else(|| self.len(sz.width, w).map(full));
        let mut v = match width {
            Some(v) => v,
            None => match stretch_to {
                Some(l) if Self::align_of(st, s, true) == Align::Stretch && !it.cauto0 && !it.cauto1 => (l - it.c0 - it.c1).max(0),
                _ => cmx.min(room.max(cmn)),
            },
        };
        if let Some(m) = kw(sz.max_width).or_else(|| self.len(sz.max_width, w).map(full)) {
            v = v.min(m);
        }
        if let Some(m) = kw(sz.min_width).or_else(|| self.len(sz.min_width, w).map(full)) {
            v = v.max(m);
        }
        it.cross = v.max(hx);
    }

    #[allow(clippy::too_many_arguments)]
    fn flex_column(
        &mut self,
        node: NodeId,
        st: Style<'a>,
        mut items: Vec<FItem<'a>>,
        x: i32,
        y: i32,
        w: i32,
        height: Option<i32>,
        min_h: i32,
        max_h: i32,
    ) -> (i32, i32) {
        let f = st.flex;
        let rev = f.direction == FlexDirection::ColumnReverse;
        let rtl = crate::turn::rtl(&st.text);
        let wrap = f.wrap != FlexWrap::Nowrap;
        let wrap_rev = f.wrap == FlexWrap::WrapReverse;
        let gap_main = self.len(gap(f.row_gap), height.unwrap_or(0)).unwrap_or(0).max(0);
        let gap_cross = self.len(gap(f.column_gap), w).unwrap_or(0).max(0);
        let n = items.len();
        if n == 0 {
            return (0, UNSET);
        }
        // 余白（上下が主軸、左右が交差軸）
        for it in items.iter_mut().filter(|i| i.el) {
            let sz = it.st.size;
            it.m0 = self.len(sz.margin[0], w).unwrap_or(0);
            it.m1 = self.len(sz.margin[2], w).unwrap_or(0);
            it.auto0 = sz.margin[0] == Len::Auto;
            it.auto1 = sz.margin[2] == Len::Auto;
            it.c0 = self.len(sz.margin[3], w).unwrap_or(0);
            it.c1 = self.len(sz.margin[1], w).unwrap_or(0);
            it.cauto0 = sz.margin[3] == Len::Auto;
            it.cauto1 = sz.margin[1] == Len::Auto;
        }
        let limited = max_h != UNSET && height.is_none();
        let flexing = (height.is_some() || min_h > 0 || limited) && self.may_redo();
        if !flexing {
            return self.column_stack(node, st, items, x, y, w, height, min_h, rev, gap_main);
        }

        // 本来の高さを測る（height などを無視）
        let snapshot = self.snapshot();
        let single = !wrap || (height.is_none() && !limited);
        for i in 0..n {
            let mut it = core::mem::replace(&mut items[i], Self::blank(node, st));
            self.col_cross(node, &mut it, st, w, if wrap { None } else { Some(w) });
            let key = (it.node.index() as u32, if it.el { 1 } else { 5 }, it.cross, w, UNSET);
            it.nat = match self.naturals.get(&key) {
                Some(n) => n.0,
                None => {
                    let nat = self.col_measure(node, &it, x, y, w);
                    self.naturals.insert(key, (nat, 0));
                    nat
                }
            };
            items[i] = it;
        }
        self.rewind(&snapshot);
        self.release(snapshot);

        // flex-basis・下限・上限
        for it in items.iter_mut() {
            if !it.el {
                it.base = it.nat;
                it.min = it.nat;
                it.max = LIM;
                continue;
            }
            let s = it.st;
            let sz = s.size;
            let vx = self.side(s, w, 0) + self.side(s, w, 2);
            let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
            let full = |v: i32| if bb { v.max(vx) } else { v.max(0) + vx };
            let hdef = height.unwrap_or(UNSET);
            let nat = it.nat;
            // 直交する箱の高さは、行の長さ
            let along = if self.vertical { self.along(it.node, s) } else { None };
            let ver = |l: Len| -> Option<i32> {
                match l {
                    Len::MinContent if let Some((mn, _)) = along => Some(mn),
                    Len::MaxContent if let Some((_, mx)) = along => Some(mx),
                    Len::FitContent if let (Some((mn, mx)), true) = (along, hdef != UNSET) => Some((hdef - it.m0 - it.m1).max(mn).min(mx)),
                    Len::MinContent | Len::MaxContent | Len::FitContent => Some(nat),
                    // stretch: 高さが決まっていれば、余白を除いていっぱい
                    Len::Stretch if hdef != UNSET => Some((hdef - it.m0 - it.m1).max(vx)),
                    Len::Px(_) => self.abs_len(l).map(full),
                    Len::Percent(_) | Len::Calc(_) if hdef != UNSET => self.len(l, hdef).map(full),
                    _ => None,
                }
            };
            let spec = ver(sz.height);
            it.base = match s.flex.basis {
                Len::Auto => spec.unwrap_or(it.nat),
                Len::Content => it.nat,
                l => ver(l).unwrap_or(spec.unwrap_or(it.nat)),
            };
            it.max = ver(sz.max_height).unwrap_or(LIM);
            it.min = match sz.min_height {
                Len::Auto => {
                    if Self::scroller(s) {
                        vx
                    } else {
                        let c = if spec.is_none() { self.ratio_clamp(it.node, s, it.nat, false, w) } else { it.nat };
                        spec.map_or(c, |v| v.min(c)).min(it.max)
                    }
                }
                l => ver(l).unwrap_or(vx),
            };
            it.max = it.max.max(it.min);
            if it.collapsed() {
                (it.base, it.min, it.max) = (0, 0, 0);
            }
        }

        // 行に分ける（高さが決まっているときだけ折り返す）
        let mut lines: Vec<(usize, usize)> = Vec::new();
        if single {
            lines.push((0, n));
        } else {
            let hh = height.unwrap_or(max_h);
            let (mut start, mut used) = (0, 0i32);
            for i in 0..n {
                let o = items[i].hyp() + items[i].m0 + items[i].m1;
                if i > start && used.saturating_add(gap_main).saturating_add(o) > hh.saturating_add((i - start) as i32 + 1) {
                    lines.push((start, i));
                    start = i;
                    used = 0;
                }
                used = used.saturating_add(o + if i > start { gap_main } else { 0 });
            }
            lines.push((start, n));
        }
        let nl = lines.len();

        // 主軸の大きさ。折り返す列で高さが自動なら、全項目を 1 列に並べた長さを max-height で抑える
        let all_hyp: i64 = items.iter().map(|i| (i.hyp() + i.m0 + i.m1) as i64).sum::<i64>() + gap_main as i64 * (n as i64 - 1);
        let mut total_main = 0;
        for &(a, b) in &lines {
            let cnt = (b - a) as i32;
            let gaps = gap_main.saturating_mul(cnt - 1).min(POS);
            let line = &mut items[a..b];
            let hyp: i64 = line.iter().map(|i| (i.hyp() + i.m0 + i.m1) as i64).sum::<i64>() + gaps as i64;
            let avail = match height {
                Some(h) => h.max(min_h) as i64,
                None if max_h != UNSET => (if nl > 1 { all_hyp } else { hyp }).min(max_h as i64).max(min_h as i64),
                None => hyp.max(min_h as i64),
            };
            resolve_flex(line, avail - gaps as i64);
            let used: i64 = line.iter().map(|i| (i.main + i.m0 + i.m1) as i64).sum::<i64>() + gaps as i64;
            total_main = total_main.max(used.min(POS as i64) as i32);
            let mut free = (avail - used).clamp(-(LIM as i64), LIM as i64) as i32;
            let autos = line.iter().map(|i| i.auto0 as i32 + i.auto1 as i32).sum::<i32>();
            if autos > 0 && free > 0 {
                let each = free / autos;
                for it in line.iter_mut() {
                    if it.auto0 {
                        it.m0 += each;
                    }
                    if it.auto1 {
                        it.m1 += each;
                    }
                }
                free = 0;
            }
            let (off, between) = justify_off(f.justify_content, free, cnt, false, rev, true, f.safe & 1 != 0);
            let mut py = off;
            for it in line.iter_mut() {
                let outer = it.main + it.m0 + it.m1;
                it.pos = if rev { avail as i32 - py - outer } else { py };
                py = cl(py.saturating_add(outer + gap_main + between));
            }
        }
        let container = match height {
            Some(h) => h.max(min_h),
            None => total_main.max(min_h),
        };
        let container = if height.is_none() && max_h != UNSET { container.min(max_h).max(min_h) } else { container };

        // 交差軸: 行の幅
        let mut lcs: Vec<i32> = alloc::vec![w; nl];
        if wrap {
            for (k, &(a, b)) in lines.iter().enumerate() {
                lcs[k] = items[a..b].iter().map(|i| i.cross + i.c0 + i.c1).max().unwrap_or(0);
            }
        }
        let gaps_c = gap_cross.saturating_mul(nl as i32 - 1).max(0);
        let sum: i32 = lcs.iter().sum::<i32>().saturating_add(gaps_c);
        let (mut off, mut between) = (0, 0);
        if wrap && nl > 0 {
            let (o, b, s) = Self::content_off(f.align_content, w - sum, nl as i32, wrap_rev, f.safe & 8 != 0);
            off = o;
            between = b;
            if s > 0 {
                for l in lcs.iter_mut() {
                    *l += s;
                }
            }
        }
        let mut lx = alloc::vec![0i32; nl];
        let mut c = off;
        for k in 0..nl {
            let li = if wrap_rev { nl - 1 - k } else { k };
            lx[li] = if rtl { w - c - lcs[li] } else { c };
            c = cl(c + lcs[li] + gap_cross + between);
        }

        // 並べる
        let mut baseline = UNSET;
        for (k, &(a, b)) in lines.iter().enumerate() {
            for i in a..b {
                let mut it = core::mem::replace(&mut items[i], Self::blank(node, st));
                let align = Self::align_of(st, it.st, it.el);
                // 伸ばす子は、行の幅いっぱいにする
                if it.el && it.st.size.width == Len::Auto && align == Align::Stretch && !it.cauto0 && !it.cauto1 {
                    self.col_cross(node, &mut it, st, w, Some(lcs[k]));
                }
                let room = lcs[k] - it.cross - it.c0 - it.c1;
                let mut dx = 0;
                if it.cauto0 || it.cauto1 {
                    if room > 0 {
                        dx = if it.cauto0 && it.cauto1 { room / 2 } else if it.cauto0 { room } else { 0 };
                    }
                } else {
                    let safe = room < 0 && Self::safe_of(st, it.st, it.el);
                    match align {
                        _ if safe => {}
                        Align::Center => dx = room / 2,
                        Align::FlexEnd if !wrap_rev => dx = room,
                        Align::FlexStart if wrap_rev => dx = room,
                        Align::End => dx = room,
                        _ => {}
                    }
                    if rtl && !matches!(align, Align::Left | Align::Right) {
                        dx = room - dx;
                    }
                }
                let top = y + it.pos + if it.auto0 { it.m0 - self.len(it.st.size.margin[0], w).unwrap_or(0) } else { 0 };
                let ix = x + lx[k] + dx;
                let out = if it.el {
                    let cx = Ctx { x: ix, w, y: snap(top), pending: Margin::ZERO, top_escape: false, h: height.unwrap_or(UNSET) };
                    let mut opt = BoxOpt::fixed(it.cross);
                    opt.force_h = it.main;
                    self.item_box(|s| s.layout_box(it.node, it.st, &cx, &opt))
                } else {
                    self.item_box(|s| s.anon_box(node, it.node, it.st, ix, top, it.cross))
                };
                let to = self.mark();
                self.settle_lines(&out, 0, 0);
                if baseline == UNSET && out.baseline != UNSET && a == 0 && i == 0 {
                    baseline = out.y + out.baseline;
                }
                it.out = Some((out, to));
                items[i] = it;
            }
        }
        (container.max(0), baseline)
    }

    fn blank(node: NodeId, st: Style<'a>) -> FItem<'a> {
        FItem {
            el: false,
            node,
            st,
            order: 0,
            base: 0,
            min: 0,
            max: LIM,
            main: 0,
            m0: 0,
            m1: 0,
            auto0: false,
            auto1: false,
            frozen: false,
            violation: 0,
            pos: 0,
            c0: 0,
            c1: 0,
            cauto0: false,
            cauto1: false,
            cross: UNSET,
            nat: 0,
            asc: UNSET,
            dy: 0,
            out: None,
        }
    }

    /// 列の子の本来の高さ（枠まで含む。height・min-height・max-height は無視）を測る
    fn col_measure(&mut self, node: NodeId, it: &FItem<'a>, x: i32, y: i32, w: i32) -> i32 {
        if !it.el {
            return self.anon_box(node, it.node, it.st, x, y, it.cross).h;
        }
        let cx = Ctx { x, w, y, pending: Margin::ZERO, top_escape: false, h: UNSET };
        let mut opt = BoxOpt::fixed(it.cross);
        opt.no_h = true;
        let key = self.box_key(it.node, it.st, &cx, &opt);
        if let Some(kept) = self.kept(it.node, 1, key, y) {
            return kept.0;
        }
        let pct = self.pct_miss.replace(false);
        let h = self.layout_box(it.node, it.st, &cx, &opt).h;
        self.keep(it.node, 1, key, y, (h, 0), pct);
        h
    }

    /// 高さが決まっていない列: 上から順に積む
    #[allow(clippy::too_many_arguments)]
    fn column_stack(
        &mut self,
        node: NodeId,
        st: Style<'a>,
        mut items: Vec<FItem<'a>>,
        x: i32,
        y: i32,
        w: i32,
        height: Option<i32>,
        _min_h: i32,
        rev: bool,
        g: i32,
    ) -> (i32, i32) {
        let rtl = crate::turn::rtl(&st.text);
        let mut cur = y;
        let mut baseline = UNSET;
        let n = items.len();
        for i in 0..n {
            if i > 0 {
                cur += g;
            }
            let it = &items[i];
            let out = if it.el {
                let s = it.st;
                let align = Self::align_of(st, s, true);
                let ml = self.len(s.size.margin[3], w);
                let mr = self.len(s.size.margin[1], w);
                let cx = Ctx { x, w, y: cur, pending: Margin::ZERO, top_escape: false, h: height.unwrap_or(UNSET) };
                let mut opt = BoxOpt::SHRINK;
                opt.auto_margin = true;
                if align == Align::Stretch && s.size.width == Len::Auto && ml.is_some() && mr.is_some() {
                    let mut v = (w - ml.unwrap_or(0) - mr.unwrap_or(0)).max(0);
                    let hx = self.side(s, w, 1) + self.side(s, w, 3);
                    let bb = s.boxs.box_sizing == BoxSizing::BorderBox;
                    let cw = |l: Len| self.len(l, w).map(|m| if bb { m.max(hx) } else { m.max(0) + hx });
                    if let Some(m) = cw(s.size.max_width) {
                        v = v.min(m);
                    }
                    if let Some(m) = cw(s.size.min_width) {
                        v = v.max(m);
                    }
                    opt.wmode = WMode::Fixed(v);
                }
                let from = self.mark();
                let out = self.item_box(|l| l.layout_box(it.node, s, &cx, &opt));
                // 交差軸（横）の揃え
                let room = w - (out.ml + out.w + out.mr);
                if room > 0 && ml.is_some() && mr.is_some() {
                    let dx = match align {
                        Align::Center => room / 2,
                        Align::FlexEnd | Align::End => room,
                        _ => 0,
                    };
                    let dx = if rtl { room - dx } else { dx };
                    if dx != 0 {
                        let to = self.mark();
                        self.shift(from, to, snap(dx), 0);
                    }
                }
                out
            } else {
                // 無名の項目も align-items で揃える（stretch 以外は中身の幅）
                let align = Self::align_of(st, it.st, false);
                let mut cw = w;
                let mut dx = 0;
                if align != Align::Stretch {
                    let (mn, mx) = self.item_intrinsic(it);
                    cw = mx.min(w.max(mn));
                    dx = match align {
                        Align::Center => (w - cw) / 2,
                        Align::FlexEnd | Align::End => w - cw,
                        _ => 0,
                    };
                    if rtl {
                        dx = w - cw - dx;
                    }
                }
                self.item_box(|s| s.anon_box(node, it.node, it.st, x + snap(dx.max(0)), cur, cw))
            };
            let to = self.mark();
            cur = cl(out.y.saturating_add(out.h).saturating_add(out.mb.value()));
            if i == 0 && out.baseline != UNSET {
                baseline = out.y + out.baseline;
            }
            items[i].out = Some((out, to));
        }
        let content = cur - y;
        if !rev || n < 2 {
            for it in &items {
                if let Some((o, _)) = it.out {
                    self.settle_lines(&o, 0, 0);
                }
            }
        }
        if rev && n > 1 {
            // 下から上へ積む。並べ終えた後に、上下を入れ替える
            for (k, it) in items.iter().enumerate() {
                let Some((o, to)) = it.out else { continue };
                let t = o.y - it.m0;
                let b = o.y + o.h + o.mb.value();
                let dy = snap(2 * y + content - b - t);
                if dy != 0 {
                    self.shift(o.from, to, 0, dy);
                }
                self.settle_lines(&o, 0, dy);
                if k == 0 && o.baseline != UNSET {
                    baseline = o.y + o.baseline + dy;
                }
            }
        }
        (content.max(0), baseline)
    }

}

/// flex-grow などの 1.0
const ONE_F: i32 = 1 << 16;
