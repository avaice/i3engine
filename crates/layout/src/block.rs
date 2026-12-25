// 箱 1 つ: 幅と余白を決め、背景と枠線を出し、中身を種類ごとに並べる
use alloc::string::String;

use engine::css::{Align, Axes, BorderCollapse, BoxSizing, Display, Float, ListStylePosition, ListStyleType, Overflow, Position, Pseudo, Style, TextWrapStyle, Visibility};
use engine::{NodeId, names};

mod multicol;
pub(crate) use multicol::BreakSt;

use crate::inline::Flow;
use crate::replaced::Repl;
use crate::scroll::scrolls;
use crate::turn::sides;
use crate::*;

const D_BG: u8 = 1;
/// 不透明度の印（PushOpacity）が from.e にある
const D_FADE: u8 = 32;
/// 箱の影の項目の場所を取ってある（背景の前と後ろ）
const D_SHADOW: u8 = 64;
/// outline の項目がある
const D_OUTLINE: u8 = 128;

/// 箱の寸法と、中身を並べる前後で受け渡すもの
struct Geo {
    /// 上の枠線の切れ目（legend）
    gap: [u16; 2],
    bx: i32,
    y0: i32,
    cw: i32,
    pad: [i32; 4],
    bw: [i32; 4],
    ml: i32,
    mr: i32,
    mt: Margin,
    own_mb: i32,
    /// 高さの指定・下限・上限（中身の高さ。なければ UNSET）
    spec_h: i32,
    /// 縦横比から決まった高さ（なければ UNSET）。中身が高ければ伸びるが、子には決まった高さとして渡す
    ratio_h: i32,
    min_h: i32,
    max_h: i32,
    repl: Option<Repl>,
    repl_h: i32,
    bfc: bool,
    is_table: bool,
    visible: bool,
    muted: bool,
    dmask: u8,
    /// Body の印の場所（積み重ね文脈を作る箱だけ。なければ NONE）
    body_at: u32,
    clip_at: u32,
    prev_link: u32,
    prev_deco: Deco,
    prev_esc: usize,
    abs_mark: u32,
    fbase: u32,
    fmark: u32,
}

/// 中身を並べた結果
struct Inner {
    h: i32,
    baseline: i32,
    esc_top: Margin,
    esc_bottom: Margin,
}

/// 描く順（CSS 2.1 Appendix E）での、箱の扱い
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stack {
    /// 流れの中の順で描く
    Flow,
    /// z-index: auto の positioned の箱。積み重ね文脈の中で、流れの後に木の順で描く
    Pos,
    /// flex / grid の子。行内の箱のように、自分の分をまとめて描く
    Atom,
    /// 積み重ね文脈を作る。z-index の値で並ぶ
    Ctx(i32),
}

impl<'a> Lay<'a> {
    pub(crate) fn stack_kind(&self, node: NodeId, st: Style<'a>) -> Stack {
        let b = st.boxs;
        // flex / grid の子は position: static でも z-index が効き、inline-block と同じく原子的に描く
        let item = || {
            let p = self.doc.flat_parent(node).and_then(|p| self.styles.get(p));
            p.is_some_and(|p| p.boxs.display.is_flex() || p.boxs.display.is_grid())
        };
        // 変換した箱も積み重ね文脈を作る
        let fade = b.opacity < engine::css::ONE || Self::holds_fixed(st) || self.faced(node, st) || b.isolation == engine::css::Isolation::Isolate || b.mix_blend_mode != engine::css::Blend::Normal || st.border.clip_path != 0 || st.border.mask_image != 0;
        if b.position != Position::Static && let Some(z) = self.top_z(node) {
            return Stack::Ctx(z);
        }
        match (b.position, b.z_index.map(|z| z.min(TOP - 1))) {
            (Position::Static, Some(z)) if item() => Stack::Ctx(z),
            (Position::Static, None) if !fade && item() => Stack::Atom,
            (Position::Static, _) if !fade => Stack::Flow,
            (Position::Static, _) => Stack::Ctx(0),
            (_, Some(z)) => Stack::Ctx(z),
            (_, None) if fade => Stack::Ctx(0),
            (Position::Absolute, None) if st.border.clip != 0 => Stack::Ctx(0), // 中身ごと切り抜くため
            (Position::Fixed | Position::Sticky, None) => Stack::Ctx(0),
            (_, None) => Stack::Pos,
        }
    }

    /// 親の並べ終わりに置く箱か（木の順と並べる順が違う）
    pub(crate) fn late(st: Style<'a>) -> bool {
        matches!(st.boxs.position, Position::Absolute | Position::Fixed)
    }

    /// min-width / max-width の値（キーワードは中身の幅から）を、中身の幅にして返す
    fn limit_w(&mut self, node: NodeId, st: Style<'a>, l: Len, base: i32, hx: i32, border_box: bool, avail: i32) -> Option<i32> {
        if let Some(v) = self.width_of(l, base, hx, border_box) {
            return Some(v);
        }
        let (mn, mx) = match l {
            Len::Stretch => return Some(avail),
            Len::MinContent | Len::MaxContent | Len::FitContent | Len::FitPx(_) | Len::FitPct(_) => self.intrinsic_content(node, st),
            _ => return None,
        };
        let (mn, mx) = (mn - hx, mx - hx);
        Some(match l {
            Len::MinContent => mn,
            Len::MaxContent => mx,
            Len::FitContent => mx.min(avail.max(mn)),
            _ => {
                let a = self.fit_arg(l, base);
                mx.min(mn.max(if border_box { a - hx } else { a }.max(0)))
            }
        })
    }

    /// fit-content(長さか割合) の引数（箱の大きさ。割合は base が基準）
    pub(crate) fn fit_arg(&self, l: Len, base: i32) -> i32 {
        match l {
            Len::FitPx(v) => self.px(v),
            Len::FitPct(p) => self.len(Len::Percent(p), base).unwrap_or(0),
            _ => 0,
        }
    }

    /// 指定の幅（width / min-width / max-width）を、中身の幅にして返す
    pub(crate) fn width_of(&self, l: Len, base: i32, hx: i32, border_box: bool) -> Option<i32> {
        let v = self.len(l, base)?;
        Some(if border_box { v - hx } else { v }.max(0))
    }

    // Quirks Mode Standard の percentage height calculation quirk
    pub(crate) fn quirk_height(&self, node: NodeId) -> i32 {
        let mut n = self.doc.flat_parent(node);
        while let Some(a) = n {
            let Some(st) = self.styles.get(a) else { return UNSET };
            if st.boxs.display == Display::TableCell || st.boxs.display.is_flex() || st.boxs.display.is_grid() {
                return UNSET;
            }
            if let Some(h) = self.abs_len(st.size.height) {
                return h;
            }
            if matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
                return UNSET;
            }
            if self.doc.is_html(a, names::BODY) || self.doc.is_html(a, names::HTML) {
                let edge = |i: usize| self.len(st.size.margin[i], self.vw).unwrap_or(0);
                return (self.vh - edge(0) - edge(2)).max(0);
            }
            n = self.doc.flat_parent(a);
        }
        UNSET
    }

    // 高さの指定を、中身の高さにして返す。割合は、包含ブロックの高さ（cb_h）が決まっているときだけ
    pub(crate) fn height_of(&self, l: Len, cb_h: i32, vx: i32, border_box: bool, mv: i32) -> Option<i32> {
        let v = match l {
            // stretch: 包含ブロックの高さが決まっていれば、余白を除いていっぱい
            Len::Stretch if cb_h != UNSET => return Some((cb_h - mv - vx).max(0)),
            Len::Px(_) => self.abs_len(l)?,
            Len::Percent(_) | Len::Calc(_) if cb_h != UNSET => self.len(l, cb_h)?,
            // 包含ブロックの高さが決まっていない割合は、表のセルなら高さが決まってから並べ直す
            Len::Percent(_) => {
                self.pct_miss.set(true);
                return None;
            }
            _ => return None,
        };
        Some(if border_box { v - vx } else { v }.max(0))
    }

    // 幅の割合の基準が決まらないときの大きさの指定
    #[inline(never)]
    fn unbased(sz: &engine::css::SizeStyle) -> engine::css::SizeStyle {
        let mut sz = sz.clone();
        let auto = |l: Len, to: Len| if matches!(l, Len::Percent(_) | Len::Calc(_) | Len::Stretch) { to } else { l };
        sz.width = auto(sz.width, Len::Auto);
        sz.min_width = auto(sz.min_width, Len::Auto);
        sz.max_width = auto(sz.max_width, Len::None);
        sz
    }

    /// 枠まで含む高さを、max-height と min-height に収める
    pub(crate) fn held_h(&self, st: Style<'a>, cx: &Ctx, h: i32) -> i32 {
        let sz = st.size;
        let side = |i: usize| self.len(sz.padding[i], cx.w).unwrap_or(0).max(0) + self.px(st.border.width[i]);
        let vx = side(0) + side(2);
        let limit = |l: Len| self.height_of(l, cx.h, vx, st.boxs.box_sizing == BoxSizing::BorderBox, 0).map(|v| v + vx);
        let h = limit(sz.max_height).map_or(h, |m| h.min(m));
        limit(sz.min_height).map_or(h, |m| h.max(m))
    }

    /// 左右の余白が決まっている箱の、余り free の中での位置。いつもどおり左に寄せるなら None
    pub(crate) fn settle(&self, node: NodeId, st: Style<'a>, center: u8, free: i32) -> Option<i32> {
        let just = match center {
            0..3 => self.in_rtl_flow(node, st).then_some(2),
            safe @ 6.. if free >= 0 => Some(safe - 6),
            6.. => Some(if self.in_rtl_flow(node, st) { 2 } else { 0 }),
            hard => Some(hard - 3),
        };
        just.map(|side| if side == 1 { free / 2 } else { free * (side == 2) as i32 })
    }

    /// 流れの中のブロックの justify-self を、BoxOpt::center の値にする。揃えないなら None
    pub(crate) fn block_justify(&self, node: NodeId, st: Style<'a>) -> Option<u8> {
        let outer = self.container(node)?;
        // justify-items は行内の箱に効かないので、その子の auto は normal になる
        if st.flex.justify_self == Align::Auto && (outer.flex.justify_items == Align::Normal || self.inline_parent(node)) {
            return None;
        }
        let side = match Self::justify_of(outer, st) {
            Align::Center => 1,
            Align::Left => 0,
            Align::Right => 2,
            Align::Start | Align::FlexStart | Align::Baseline => 2 * crate::turn::rtl(&outer.text) as u8,
            Align::End | Align::FlexEnd => 2 * !crate::turn::rtl(&outer.text) as u8,
            _ => return None,
        };
        Some(3 + side + 3 * Self::justify_safe(outer, st) as u8)
    }

    fn inline_parent(&self, node: NodeId) -> bool {
        let mut n = self.doc.flat_parent(node);
        while n.and_then(|a| self.styles.get(a)).is_some_and(|p| p.boxs.display == Display::Contents) {
            n = n.and_then(|a| self.doc.flat_parent(a));
        }
        n.and_then(|a| self.styles.get(a)).is_some_and(|p| p.boxs.display.is_inline())
    }

    // 包含ブロックになる、行内の祖先を飛ばした最も近い祖先
    fn container(&self, node: NodeId) -> Option<Style<'a>> {
        let mut n = self.doc.flat_parent(node);
        while let Some(a) = n {
            let p = self.styles.get(a)?;
            if !p.boxs.display.is_inline() && p.boxs.display != Display::Contents {
                return Some(p);
            }
            n = self.doc.flat_parent(a);
        }
        None
    }

    /// 流れの中にある箱で、親が右から左の向きか
    pub(crate) fn in_rtl_flow(&self, node: NodeId, st: Style<'a>) -> bool {
        if !matches!(st.boxs.position, Position::Static | Position::Relative) {
            return false;
        }
        self.container(node).is_some_and(|p| {
            crate::turn::rtl(&p.text) && !(p.boxs.display.is_flex() || p.boxs.display.is_grid())
        })
    }

    /// 大きさを中身から決めないか（contain: size と container-type）。(幅, 高さ)
    pub(crate) fn size_contained(st: Style<'_>) -> (bool, bool) {
        use engine::css::{CONTAIN_INLINE_SIZE, CONTAIN_SIZE, CONTAINER_INLINE, CONTAINER_SIZE};
        let b = st.boxs;
        // 表の中の箱には効かない
        if matches!(b.display, Display::TableCell | Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup) {
            return (false, false);
        }
        let size = b.contained() & CONTAIN_SIZE != 0 || b.container_type & CONTAINER_SIZE == CONTAINER_SIZE;
        (size || b.contained() & CONTAIN_INLINE_SIZE != 0 || b.container_type & CONTAINER_INLINE != 0, size)
    }

    /// 一覧で出す select の、見せる行の数
    pub(crate) fn listbox(&self, node: NodeId) -> Option<u32> {
        if self.doc.is_html(node, names::SELECT) { self.doc.listbox_rows(node) } else { None }
    }

    // 中身を並べずに決まる高さ（size containment と、一覧で出す select）
    fn natural_h(&self, node: NodeId, st: Style<'a>, g: &Geo) -> Option<i32> {
        if g.repl.is_some() || g.is_table {
            return None;
        }
        let sized = Self::size_contained(st).1;
        match self.listbox(node) {
            // 1 行は font-size の 1.275 倍
            Some(n) if !sized || st.size.intrinsic[1] == Len::None => Some(self.px((i64::from(st.text.font_size) * i64::from(n) * 51 / 40).min(i64::from(POS)) as i32)),
            _ => sized.then(|| self.intrinsic_len(st, 1)),
        }
    }

    /// 親の grid から切り離された箱か（subgrid にならない。CSS Grid 2 §9）
    pub(crate) fn independent(st: Style<'_>) -> bool {
        use engine::css::{CONTAIN_LAYOUT, CONTAIN_PAINT, CONTAINER_SIZE};
        st.boxs.contained() & (CONTAIN_LAYOUT | CONTAIN_PAINT) != 0 || st.boxs.container_type & CONTAINER_SIZE != 0
    }

    /// contain-intrinsic-width / height（size containment のとき、中身の代わりになる大きさ）
    pub(crate) fn intrinsic_len(&self, st: Style<'a>, axis: usize) -> i32 {
        match st.size.intrinsic[axis] {
            engine::css::Len::None => 0,
            l => self.styles.resolve(l, 0).map_or(0, |v| self.px(v).max(0)),
        }
    }

    /// 外の回り込みを避けて置く箱か（新しいブロック整形文脈を作るか）
    pub(crate) fn makes_bfc(&self, node: NodeId, st: Style<'a>) -> bool {
        self.axes_of(node, st) != self.styles.1
            || scrolls(self.overflow(node, st).0)
            || st.boxs.contained() & (engine::css::CONTAIN_LAYOUT | engine::css::CONTAIN_PAINT) != 0
            || st.boxs.container_type & engine::css::CONTAINER_SIZE != 0
            || st.boxs.cont != engine::css::Continue::Normal
            || !(st.boxs.display.is_inline() || matches!(st.boxs.display, Display::Block | Display::ListItem))
            || Self::is_multicol(st)
            || self.replaced_kind(node).is_some()
    }

    /// 箱が余白を外と相殺せず、外の回り込みを見ないか
    pub(crate) fn box_bfc(&self, node: NodeId, st: Style<'a>, opt: &BoxOpt, repl: bool) -> bool {
        let disp = st.boxs.display;
        // clip は文脈を作らない
        let (ox, oy) = self.overflow(node, st);
        let ov = scrolls(ox) || scrolls(oy);
        let flowlike = !repl
            && !matches!(
                disp,
                Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid | Display::GridLanes | Display::InlineGridLanes | Display::Table | Display::InlineTable
            );
        opt.bfc
            || (!repl && Self::is_multicol(st))
            || ov
            || st.boxs.contained() & (engine::css::CONTAIN_LAYOUT | engine::css::CONTAIN_PAINT) != 0
            || st.boxs.container_type & engine::css::CONTAINER_SIZE != 0
            || !flowlike
            || matches!(disp, Display::FlowRoot | Display::InlineBlock | Display::TableCell | Display::TableCaption)
            || st.boxs.float != Float::None
            || matches!(st.boxs.position, Position::Absolute | Position::Fixed)
    }

    pub(crate) fn layout_box(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt) -> BoxOut {
        // 積み重ね文脈を作る箱と z-index: auto の positioned の箱は、印を置いて、後で Appendix E の順に並べ直す。
        // 切り抜きの中の箱は、動かした先でも同じように切り抜く
        let sink_at = match self.stack_kind(node, st) {
            Stack::Flow => NONE,
            Stack::Atom => self.stack_begin(Item::Part { len: 0, inline: true }),
            Stack::Pos => self.stack_begin(Item::Pos { len: 0, node: node.index() as u32, late: Self::late(st) }),
            Stack::Ctx(z) => self.stack_begin(Item::Layer { len: 0, z, node: node.index() as u32, late: Self::late(st) }),
        };
        let from = self.mark();
        let mut out = BoxOut { x: cx.x, y: cx.y, ..BoxOut::blank(from) };
        if self.depth >= MAX_DEPTH {
            if let Some(i) = self.inc.as_mut() {
                i.deep = true;
            }
            self.mark_end(sink_at);
            return out;
        }
        // 前回のものを使えるなら写す
        // （擬似要素の箱は記録しない。元の要素と一緒に並べ直す）
        let tracked = self.inc.is_some() && !crate::tree::is_generated(node);
        if tracked
            && let Some(o) = self.reuse_or_enter(node, st, cx, opt, from)
        {
            self.mark_end(sink_at);
            return o;
        }
        self.depth += 1;
        self.work = self.work.saturating_add(1);
        // multicol の中では、中を分けない箱の切れ目は覚えない（箱ごと 1 つのかたまり）
        let atomic = self.brk.is_some() && self.mc_atomic(node, st);
        if st.flex.col_span_all && self.spans_all(node) && let Some(b) = self.brk.as_deref_mut() {
            b.spanned();
        }
        let floated = self.brk.is_some() && !atomic && Self::mc_float(st);
        let kept = if atomic || floated { self.brk.take() } else { None };
        if floated {
            self.brk = Some(Default::default());
        }
        let axes = self.axes_of(node, st);
        if axes == self.styles.1 {
            self.box_steps(node, st, cx, opt, &mut out);
        } else {
            self.turned_box(node, st, cx, opt, axes, &mut out);
        }
        if floated {
            let inner = core::mem::replace(&mut self.brk, kept).unwrap_or_default();
            if let Some(b) = self.brk.as_deref_mut() {
                b.floated(*inner);
            }
        } else if atomic {
            self.brk = kept;
            if Self::mc_in_flow_block(st) && let Some(b) = self.brk.as_deref_mut() {
                b.boxed(out.y, out.y.saturating_add(out.h));
            } else if Self::mc_float(st) && let Some(b) = self.brk.as_deref_mut() {
                b.solid(out.y, out.y.saturating_add(out.h));
            }
        }
        self.depth -= 1;
        // multicol の中の箱は、段に分けたあとの場所を覚える（段ごとに切られる）
        if self.in_mc > 0 && self.mute == 0 && !crate::tree::is_generated(node) {
            let (x, y) = (px_of(out.x), px_of(out.y));
            let r = Rect { x, y, w: px_of(out.x.saturating_add(out.w)) - x, h: px_of(out.y.saturating_add(out.h)) - y };
            self.link_rects.push((crate::INLINE | crate::FRAG | node.index() as u32, r));
        }
        if tracked {
            self.leave(node, cx, &out);
        }
        self.mark_end(sink_at);
        out
    }

    // スタックを節約するため、前準備・中身（ここで再帰する）・後始末を別の関数に分ける
    #[inline]
    pub(crate) fn box_steps(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt, out: &mut BoxOut) {
        let mut g = self.box_prep(node, st, cx, opt);
        if let Some(l) = self.legend(node) {
            self.legend_box(l, st, &mut g);
        }
        let inner = self.box_content(node, st, &g, opt);
        self.box_finish(node, st, cx, &mut g, &inner, out);
    }

    /// 親が子の背景と枠線を描き直す（伸ばしたとき）。r は枠の外側
    pub(crate) fn deco_child(&mut self, node: NodeId, out: &BoxOut, st: Style<'a>, r: [i32; 4]) {
        if let Some(i) = self.inc.as_mut() {
            i.stretched(node, r[3], out.deco & 0xFF != 0);
        }
        let (r, bw) = self.frame_of(node, st, r, out.bw);
        let at = out.from.e as usize;
        // legend の切れ目は、前に描いた枠線から引き継ぐ
        self.gap = self.out.entries[at..].iter().take(16).find_map(|e| if let Item::RBorder { shape, .. } = e.item { self.out.shapes.get(shape as usize).map(|s| s.gap) } else { None }).unwrap_or_default();
        self.deco_set(at, out.deco as u8, st, r, &bw, out.deco >> 8);
        self.gap = [0; 2];
    }

    // 幅・余白・位置を決め、背景と枠線の場所を取る
    #[inline(never)]
    fn box_prep(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt) -> Geo {
        let doc = self.doc;
        let base = cx.w;
        let open;
        let sz = if core::mem::take(&mut self.loose) {
            open = Self::unbased(st.size);
            &open
        } else {
            st.size
        };
        // 余白と詰め物の割合の基準（包含ブロックの行の長さ）
        let edge = match core::mem::replace(&mut self.edge_base, UNSET) {
            UNSET => base,
            v => v,
        };
        let pad_of = |s: &Self, i: usize| s.len(sz.padding[i], edge).unwrap_or(0).max(0);
        let pad = [pad_of(self, 0), pad_of(self, 1), pad_of(self, 2), pad_of(self, 3)];
        let b = st.border;
        let mut bw = [self.px(b.width[0]), self.px(b.width[1]), self.px(b.width[2]), self.px(b.width[3])];
        let mut skip = opt.skip;
        let repl = self.replaced_kind(node);
        let disp = st.boxs.display;
        let is_table = repl.is_none() && matches!(disp, Display::Table | Display::InlineTable);
        if let Some(o) = opt.bw {
            bw = o;
        } else if is_table && st.text.border_collapse == BorderCollapse::Collapse {
            // 枠線を重ねる表の枠は、外側の線の半分。線そのものは表が描く
            bw = self.table_outer(node, st);
            skip = 15;
        }
        let hx = pad[1] + pad[3] + bw[1] + bw[3];
        let vx = pad[0] + pad[2] + bw[0] + bw[2];
        let ml_a = self.len(sz.margin[3], edge);
        let mr_a = self.len(sz.margin[1], edge);
        let (mut ml, mut mr) = (ml_a.unwrap_or(0), mr_a.unwrap_or(0));
        let border_box = st.boxs.box_sizing == BoxSizing::BorderBox;

        // 幅
        let room = if opt.room.0 == UNSET || repl.is_some() { base } else { opt.room.0 };
        let avail = (room - ml - mr - hx).max(0);
        let mut repl_h = 0;
        let mut cw;
        if let Some(k) = repl {
            let (w, h) = self.replaced_size(node, st, k, (base, cx.h), avail, false, false);
            cw = w;
            repl_h = h;
            if let WMode::Fixed(fw) = opt.wmode {
                // flex などで幅が決まっている。画像は、高さの指定がなければ比を保つ
                cw = (fw - hx).max(0);
                if self.height_of(sz.height, cx.h, vx, border_box, 0).is_none() {
                    if let Some((rw, rh)) = self.box_ratio(node, st) {
                        let (ex, ey) = if border_box && !st.boxs.aspect_ratio.auto && st.boxs.aspect_ratio.ratio.is_some() { (hx, vx) } else { (0, 0) };
                        repl_h = ((cw + ex) as i64 * rh as i64 / rw.max(1) as i64 - ey as i64).clamp(0, LIM as i64) as i32;
                        if let Some(m) = self.height_of(sz.max_height, cx.h, vx, border_box, 0) {
                            repl_h = repl_h.min(m);
                        }
                        if let Some(m) = self.height_of(sz.min_height, cx.h, vx, border_box, 0) {
                            repl_h = repl_h.max(m);
                        }
                    } else if k == Repl::Img && w > 0 {
                        repl_h = ((h as i64 * cw as i64) / w as i64).clamp(0, LIM as i64) as i32;
                    }
                }
            }
            if opt.force_h != UNSET {
                repl_h = (opt.force_h - vx).max(0);
                if !matches!(opt.wmode, WMode::Fixed(_)) && h > 0 && sz.width == Len::Auto && self.box_ratio(node, st).is_some() {
                    cw = (i64::from(w) * i64::from(repl_h) / i64::from(h)).clamp(0, i64::from(LIM)) as i32;
                }
            }
        } else if let WMode::Fixed(w) = opt.wmode {
            cw = w - hx;
            if is_table {
                // 表は、中身の最小幅より狭くならない
                cw = cw.max(self.intrinsic_content(node, st).0 - hx);
            }
        } else {
            let spec = self.width_of(sz.width, base, hx, border_box);
            // 縦横比があって高さが決まっていれば、幅は高さから
            let ratio = st.boxs.aspect_ratio.ratio.filter(|r| r.0 > 0 && r.1 > 0 && matches!(sz.width, Len::Auto | Len::MinContent | Len::MaxContent | Len::FitContent) && !is_table);
            let mv = self.len(sz.margin[0], edge).unwrap_or(0) + self.len(sz.margin[2], edge).unwrap_or(0);
            let high = |s: &Self, l: Len| if opt.no_h { None } else { s.height_of(l, cx.h, vx, border_box, mv) };
            let across = |h: i32, (rw, rh): (i32, i32)| {
                let (ex, ey) = if border_box { (hx, vx) } else { (0, 0) };
                ((h + ey) as i64 * rw as i64 / rh as i64 - ex as i64).clamp(0, LIM as i64) as i32
            };
            let definite = if opt.force_h != UNSET { Some((opt.force_h - vx).max(0)) } else { high(self, sz.height) };
            let spec = spec.or_else(|| {
                let (r, mut h) = (ratio?, definite?);
                if opt.force_h == UNSET {
                    h = high(self, sz.max_height).map_or(h, |m| h.min(m));
                    h = high(self, sz.min_height).map_or(h, |m| h.max(m));
                }
                let mut w = across(h, r);
                // 自動の最小の幅（中身の最小）より小さくならない
                if self.overflow(node, st).0 == Overflow::Visible && repl.is_none() {
                    w = w.max(self.intrinsic_content(node, st).0 - hx);
                }
                Some(w)
            });
            let keyword = matches!(sz.width, Len::MinContent | Len::MaxContent | Len::FitContent | Len::FitPx(_) | Len::FitPct(_));
            cw = if sz.width == Len::Stretch {
                // stretch: 余白を除いた包含ブロックいっぱい
                avail
            } else if opt.wmode == WMode::Shrink || keyword || is_table {
                let pct = |l: Len| matches!(l, Len::Percent(_) | Len::Calc(_) | Len::Stretch);
                let tall = if pct(sz.height) || opt.force_h != UNSET { definite.unwrap_or(UNSET) } else { UNSET };
                let grid = disp.is_grid();
                let room = match (pct(sz.max_width), pct(sz.min_width)) {
                    (true, _) if grid => self.limit_w(node, st, sz.max_width, base, hx, border_box, avail).unwrap_or(0),
                    (_, true) if grid && sz.max_width == Len::None => -self.limit_w(node, st, sz.min_width, base, hx, border_box, avail).unwrap_or(0),
                    _ => 0,
                };
                let (mn, mx) = if tall == UNSET && room == 0 { self.intrinsic(node, st) } else { self.intrinsic_known(node, st, tall, room) };
                // 測った幅の余白に、割合の分は入っていない
                let own = [1, 3].iter().map(|&i| self.len(sz.padding[i], UNSET).unwrap_or(0).max(0) + bw[i]).sum::<i32>();
                let (mn, mx) = (mn - own, mx - own);
                match (spec, sz.width) {
                    // 表は、指定の幅より中身が広ければ広がる
                    (Some(w), _) => {
                        if is_table {
                            w.max(mn)
                        } else {
                            w
                        }
                    }
                    (None, Len::MinContent) => mn,
                    (None, Len::MaxContent) => mx,
                    (None, Len::FitPx(_) | Len::FitPct(_)) => {
                        let a = self.fit_arg(sz.width, base);
                        mx.min(mn.max(if border_box { a - hx } else { a }.max(0)))
                    }
                    _ => avail.max(mn).min(mx),
                }
            } else {
                spec.unwrap_or(avail)
            };
            if let Some(r) = ratio.filter(|_| definite.is_none()) {
                // 高さの上限と下限は、縦横比で幅にも効く
                cw = high(self, sz.max_height).map_or(cw, |m| cw.min(across(m, r)));
                cw = high(self, sz.min_height).map_or(cw, |m| cw.max(across(m, r)));
            }
            if let Some(m) = self.limit_w(node, st, sz.max_width, base, hx, border_box, avail) {
                cw = cw.min(m);
                if is_table {
                    cw = cw.max(self.intrinsic_content(node, st).0 - hx);
                }
            }
            if let Some(m) = self.limit_w(node, st, sz.min_width, base, hx, border_box, avail) {
                cw = cw.max(m);
            }
        }
        let cw = cw.max(0);
        if opt.auto_margin {
            let room = if opt.room.0 == UNSET { base } else { opt.room.0 };
            let mut free = room - cw - hx - ml - mr;
            // 10.3.3: 幅と左右の余白が全部決まっていて合わないとき、包含ブロックが右から左なら左の余白で合わせる
            if ml_a.is_some() && mr_a.is_some() && let Some(d) = self.settle(node, st, opt.center, free) {
                ml += d;
                free = 0;
            }
            if free > 0 {
                match (ml_a.is_none(), mr_a.is_none()) {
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

        // 縦の位置
        let own_mt = self.len(sz.margin[0], edge).unwrap_or(0);
        let own_mb = self.len(sz.margin[2], edge).unwrap_or(0);
        let ov = self.overflow(node, st) != (Overflow::Visible, Overflow::Visible);
        let bfc = self.box_bfc(node, st, opt, repl.is_some());
        let mt = Margin::of(own_mt);
        let y0 = if cx.top_escape {
            snap(cx.y)
        } else {
            let mut m = cx.pending;
            m.merge(mt);
            snap(cx.y + m.value())
        };
        let bx = snap(cl(cx.x + ml));

        // 高さの指定
        let no_h = opt.no_h && repl.is_none();
        let mut spec_h = if opt.force_h != UNSET {
            (opt.force_h - vx).max(0)
        } else if no_h {
            UNSET
        } else if repl.is_some() {
            repl_h
        } else {
            let mut cb_h = cx.h;
            let mut border_box = border_box;
            if self.quirks {
                // quirks: セルの高さは枠と余白を含む。割合の高さは、高さの決まった祖先か画面まで見に行く
                if st.boxs.display == Display::TableCell {
                    border_box = true;
                } else if cb_h == UNSET && matches!(sz.height, Len::Percent(_)) {
                    cb_h = self.quirk_height(node);
                }
            }
            self.height_of(sz.height, cb_h, vx, border_box, own_mt + own_mb).unwrap_or(UNSET)
        };
        let mut min_h = if no_h { 0 } else { self.height_of(sz.min_height, cx.h, vx, border_box, own_mt + own_mb).unwrap_or(0) }.max(opt.min_h - vx);
        let max_h = if no_h { UNSET } else { self.height_of(sz.max_height, cx.h, vx, border_box, own_mt + own_mb).unwrap_or(UNSET) };
        let mut ratio_h = UNSET;
        // 縦横比があって高さが auto なら、幅から高さを決める（中身が高ければ伸びる）
        if repl.is_none() && spec_h == UNSET && opt.force_h == UNSET {
            if let Some((rw, rh)) = st.boxs.aspect_ratio.ratio.filter(|r| r.0 > 0 && r.1 > 0) {
                let bwid = if border_box { cw + hx } else { cw };
                let h = (bwid as i64 * rh as i64 / rw as i64).clamp(0, LIM as i64) as i32 - if border_box { vx } else { 0 };
                if ov {
                    spec_h = h.max(0);
                } else {
                    let h = if max_h != UNSET { h.min(max_h) } else { h };
                    min_h = min_h.max(h);
                    ratio_h = h.max(0);
                }
            }
        }
        if spec_h != UNSET && max_h != UNSET {
            spec_h = spec_h.min(max_h);
        }

        // 背景と枠線（高さは後で入れる）
        let muted = st.boxs.opacity == 0;
        if muted {
            self.mute += 1;
        }
        let visible = st.text.visibility == Visibility::Visible && self.mute == 0;
        // 不透明度が 1 未満なら、背景から中身までを 1 つの絵にする。印は先頭に置いて、終わりで範囲を入れる
        let fade = self.mute == 0 && (Self::blended(st) || self.faced(node, st) || self.masked(node, st) || self.blends && matches!(self.stack_kind(node, st), Stack::Ctx(_)));
        if fade {
            self.out.entries.push(Entry { top: 0, bottom: 0, item: Item::PushOpacity { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, alpha: 0, transform: NONE } });
        }
        let (n_out, n_in) = if visible { self.shadow_counts(st) } else { (0, 0) };
        let empty = Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } };
        for _ in 0..n_out {
            self.out.entries.push(empty);
        }
        let dmask = if visible {
            self.deco_push(st, skip, node, &bw, n_in) | if fade { D_FADE } else { 0 } | if n_out + n_in > 0 { D_SHADOW } else { 0 }
        } else {
            if fade { D_FADE } else { 0 }
        };
        // 積み重ね文脈なら、背景と枠線の後ろに印を置く（z が負の子はここへ入る）
        let mut body_at = NONE;
        if matches!(self.stack_kind(node, st), Stack::Ctx(_)) {
            body_at = self.stack_begin(Item::Body);
        }
        let clip_at = if (ov && repl.is_none()) || (repl.is_some() && Self::rounded(st)) {
            self.out.entries.push(Entry { top: 0, bottom: 0, item: Item::PushClip { rect: Rect { x: 0, y: 0, w: 0, h: 0 } } });
            (self.out.entries.len() - 1) as u32
        } else {
            NONE
        };
        let prev_link = self.cur_link;
        let prev_deco = self.cur_deco;
        let prev_esc = self.esc_fmark;
        if !cx.top_escape {
            self.esc_fmark = self.floats.len();
        }
        if doc.is_html(node, names::A) {
            if doc.attr(node, names::HREF).is_some() {
                self.cur_link = self.new_link(node);
            }
        } else if doc.is_html(node, names::BUTTON) && doc.attr(node, names::DISABLED).is_none() && self.mute == 0 {
            // ボタンも、リンクと同じように選べる（href は空）
            self.cur_link = self.new_link(node);
        }
        // 文字の飾りは、流れの中のブロックへだけ伝わる
        let apart = st.boxs.float != Float::None
            || matches!(st.boxs.position, Position::Absolute | Position::Fixed)
            || disp.is_inline_level_box();
        if apart {
            self.cur_deco = NO_DECO;
        }
        if st.boxs.text_decoration_line != 0 {
            self.cur_deco = self.deco_of(st);
        }
        let (fbase, fmark) = (self.float_base as u32, self.floats.len() as u32);
        if bfc {
            self.float_base = fmark as usize;
        }
        Geo {
            bx,
            y0,
            cw,
            pad,
            bw,
            ml,
            mr,
            mt,
            own_mb,
            spec_h,
            ratio_h,
            min_h,
            max_h,
            repl,
            repl_h,
            bfc,
            is_table,
            visible,
            muted,
            dmask,
            body_at,
            clip_at,
            prev_link,
            prev_deco,
            prev_esc,
            abs_mark: self.abs.len() as u32,
            fbase,
            fmark,
            gap: [0; 2],
        }
    }

    /// fieldset の枠に載せる legend（流れの中の、最初の legend の子）
    fn legend(&self, node: NodeId) -> Option<NodeId> {
        if !self.doc.is_html(node, names::FIELDSET) {
            return None;
        }
        self.first_legend(node, 0)
    }

    // display: contents の子は、その中も見る
    fn first_legend(&self, node: NodeId, depth: u32) -> Option<NodeId> {
        self.doc.flat_children(node).find_map(|n| {
            let s = self.styles.get(n)?;
            match s.boxs.display {
                Display::None => None,
                Display::Contents if depth < 64 => self.first_legend(n, depth + 1),
                _ if !self.doc.is_html(n, names::LEGEND) => None,
                _ => (s.boxs.float == engine::css::Float::None && !matches!(s.boxs.position, Position::Absolute | Position::Fixed)).then_some(n),
            }
        })
    }

    /// 枠に載せる legend か（流れには並べない）
    pub(crate) fn is_legend(&self, node: NodeId) -> bool {
        if !self.doc.is_html(node, names::LEGEND) {
            return false;
        }
        let mut up = self.doc.flat_parent(node);
        while let Some(p) = up.filter(|&p| self.styles.get(p).is_some_and(|s| s.boxs.display == Display::Contents)) {
            up = self.doc.flat_parent(p);
        }
        up.is_some_and(|p| self.legend(p) == Some(node))
    }

    // legend を上の枠線の所に置く。枠線は legend の高さの中央に来て、中身はその下から始まる
    fn legend_box(&mut self, legend: NodeId, st: Style<'a>, g: &mut Geo) {
        let Some(s) = self.styles.get(legend) else { return };
        let cx = Ctx { x: g.bx + g.bw[3] + g.pad[3], w: g.cw, y: g.y0, pending: Margin::ZERO, top_escape: false, h: UNSET };
        let out = self.layout_box(legend, s, &cx, &BoxOpt { auto_margin: true, ..BoxOpt::SHRINK });
        let mut h = out.y - g.y0 + out.h + out.mb.value();
        if Self::size_contained(st).1 {
            h = h.min(if g.spec_h == UNSET { 0 } else { g.bw[0] + g.spec_h });
        }
        if h > g.bw[0] {
            let more = h - g.bw[0];
            g.bw[0] = h;
            for v in [&mut g.spec_h, &mut g.max_h].into_iter().filter(|v| **v != UNSET) {
                *v = (*v - more).max(0);
            }
            g.min_h = (g.min_h - more).max(0);
        } else {
            let dy = snap((g.bw[0] - h) / 2);
            self.shift(out.from, self.mark(), 0, dy);
        }
        g.gap = [crate::round::unit(out.x - g.bx), crate::round::unit(out.w)];
    }

    // legend の分だけ下げた、枠線の箱と太さ
    fn frame_of(&self, node: NodeId, st: Style<'a>, r: [i32; 4], mut bw: [i32; 4]) -> ([i32; 4], [i32; 4]) {
        let own = self.px(st.border.width[0]);
        if bw[0] <= own || self.legend(node).is_none() {
            return (r, bw);
        }
        let dy = snap((bw[0] - own) / 2);
        bw[0] = own;
        ([r[0], r[1] + dy, r[2], r[3] - dy], bw)
    }

    // 中身を種類ごとに並べる
    #[inline(never)]
    fn box_content(&mut self, node: NodeId, st: Style<'a>, g: &Geo, opt: &BoxOpt) -> Inner {
        let disp = st.boxs.display;
        let (cx0, cy0) = (g.bx + g.bw[3] + g.pad[3], g.y0 + g.bw[0] + g.pad[0]);
        let mut r = Inner { h: 0, baseline: UNSET, esc_top: Margin::ZERO, esc_bottom: Margin::ZERO };
        let natural = self.natural_h(node, st, g);
        // content-visibility: hidden は中身を並べない
        if st.boxs.content_visibility == engine::css::ContentVisibility::Hidden && g.repl.is_none() {
            return r;
        }
        // 独立した整形文脈の中の行は、外の line-clamp の行に数えない
        let outer = if g.bfc || self.clamp_of(node, st, g).is_some() { Some(self.clamp.take()) } else { None };
        if let Some(k) = g.repl {
            r.h = g.repl_h;
            if g.visible {
                r.baseline = if self.styles.1 == Axes::Down {
                    self.replaced_draw(node, st, k, cx0, cy0, g.cw, g.repl_h)
                } else {
                    self.upright(|s, turn| {
                        let [x, y, w, h] = turn.quad([cx0, cy0, g.cw, g.repl_h]);
                        let st = s.styles.get(node).unwrap_or(st);
                        s.replaced_draw(node, st, k, x, y, w, h);
                    });
                    UNSET
                };
            }
        } else if g.is_table {
            (r.h, r.baseline) = self.table(node, st, cx0, cy0, g.cw, if g.spec_h != UNSET { g.spec_h.max(g.min_h) } else { g.min_h });
        } else if matches!(disp, Display::Flex | Display::InlineFlex) {
            let height = if g.spec_h != UNSET { Some(g.spec_h) } else { natural };
            self.flex_ratio_h = g.ratio_h;
            (r.h, r.baseline) = self.flex(node, st, cx0, cy0, g.cw, height, g.min_h, g.max_h);
        } else if disp.is_grid() {
            let height = if g.spec_h != UNSET { Some(g.spec_h.max(g.min_h)) } else { natural.map(|h| h.max(g.min_h)) };
            r.h = self.grid(node, st, cx0, cy0, g.cw, height, g.min_h);
        } else if Self::is_multicol(st) {
            r = self.multicol_flow(node, st, g, opt, cx0, cy0);
        } else {
            let from = self.mark();
            r = match self.clamp_of(node, st, g) {
                Some(c) => self.clamped_flow(node, st, g, opt, cx0, cy0, c),
                None => self.block_flow(node, st, g, opt, cx0, cy0),
            };
            // button の中身は、高さに余りがあれば縦の中央に置く（HTML 15.5.x）
            let room = if g.spec_h != UNSET { g.spec_h.max(g.min_h) } else { g.min_h };
            if self.doc.is_html(node, names::BUTTON) && r.h < room {
                let dy = snap((room - r.h) / 2);
                let to = self.mark();
                self.shift(from, to, 0, dy);
                if let Some(i) = self.inc.as_mut() {
                    i.move_over(0, px_of(dy));
                }
                if r.baseline != UNSET {
                    r.baseline += dy;
                }
            }
        }
        if let Some(o) = outer {
            self.clamp = o;
        }
        r
    }

    // ブロックの中身を並べる（子のブロックと行）
    fn block_flow(&mut self, node: NodeId, st: Style<'a>, g: &Geo, opt: &BoxOpt, cx0: i32, cy0: i32) -> Inner {
        let disp = st.boxs.display;
        // 上下に枠も内側の余白もなければ、子の余白が外へ出る
        let collapse_top = !g.bfc && g.bw[0] == 0 && g.pad[0] == 0;
        let can_collapse_bottom = !g.bfc && g.bw[2] == 0 && g.pad[2] == 0 && g.spec_h == UNSET;
        let mut fl = Flow::new(cx0, g.cw, cy0, collapse_top);
        // 縦横比から決まった高さも、子の割合の基準になる（min_h はその高さを含む）
        fl.cb_h = if g.spec_h == UNSET && g.ratio_h != UNSET { g.min_h } else { g.spec_h };
        if disp == Display::ListItem && g.visible && st.text.list_style_position == ListStylePosition::Outside {
            let rtl = crate::turn::rtl(&st.text);
            self.marker(node, st, if rtl { cx0 + g.cw } else { cx0 }, cy0, opt.ordinal, rtl);
        }
        if !g.bfc && let Some(c) = self.clamp.as_deref_mut() {
            c.extra += g.pad[2] + g.bw[2];
        }
        if st.text.text_wrap_style == TextWrapStyle::Balance {
            self.flow_balanced(node, st, &mut fl);
        } else {
            self.flow(node, st, self.doc.flat_first_child(node), None, &mut fl, true);
        }
        if !g.bfc && let Some(c) = self.clamp.as_deref_mut() {
            c.extra -= g.pad[2] + g.bw[2];
        }
        let mut r = Inner { h: 0, baseline: UNSET, esc_top: Margin::ZERO, esc_bottom: Margin::ZERO };
        // min-height / max-height で高さが変わるときは、最後の子の下の余白は外へ出ず、高さにも数えない
        let ch = cl(fl.y) - cy0;
        let clamped = (g.min_h > 0 && ch < g.min_h) || (g.max_h != UNSET && ch > g.max_h);
        if can_collapse_bottom {
            if !clamped {
                r.esc_bottom = fl.pending;
            }
        } else {
            fl.y += fl.pending.value();
        }
        r.h = cl(fl.y) - cy0;
        r.esc_top = fl.esc_top;
        r.baseline = if st.boxs.display == Display::TableCell { fl.first_base } else { fl.last_base };
        r
    }

    /// line-clamp が効く箱なら、(行数、高さの上限)。行数 0 は指定なし
    fn clamp_of(&self, node: NodeId, st: Style<'a>, g: &Geo) -> Option<(u32, Option<i32>)> {
        let b = &st.boxs;
        let block = matches!(
            b.display,
            Display::Block | Display::FlowRoot | Display::InlineBlock | Display::ListItem | Display::TableCaption | Display::TableCell
        );
        // fieldset の中身は独立した整形文脈なので、行を数えない
        if b.cont == engine::css::Continue::Normal || !block || g.repl.is_some() || g.is_table || self.doc.is_html(node, names::FIELDSET) {
            return None;
        }
        if b.cont == engine::css::Continue::WebkitLegacy && b.webkit_box == 0 {
            return None;
        }
        let limit = if b.max_lines.auto {
            let c = match (g.spec_h, g.max_h) {
                (UNSET, UNSET) => UNSET,
                (a, UNSET) => a,
                (UNSET, m) => m,
                (a, m) => a.min(m),
            };
            (c != UNSET).then(|| if g.min_h > 0 { c.max(g.min_h) } else { c })
        } else {
            None
        };
        if b.max_lines.lines == 0 && limit.is_none() {
            return None;
        }
        Some((b.max_lines.lines, limit))
    }

    // line-clamp: 行数で切る。高さで切るなら、まず全部並べて、収まる最後の行を探す。
    // 切ったあとに中身が残るなら、最後の行に省略記号を入れるため、並べ直す
    #[inline(never)]
    fn clamped_flow(&mut self, node: NodeId, st: Style<'a>, g: &Geo, opt: &BoxOpt, cx0: i32, cy0: i32, c: (u32, Option<i32>)) -> Inner {
        let (lines, limit) = c;
        let ellipsis = match st.text.block_ellipsis {
            0 => None,
            1 => Some(String::from("…")),
            n => Some(String::from(self.styles.string(n - 2))),
        }
        .filter(|s| !s.is_empty());
        let snap = self.snapshot();
        let new = |limit: u32, ellipsis: Option<String>| ClampSt {
            limit,
            count: 0,
            done: limit == 0,
            more: false,
            ellipsis,
            bottoms: Vec::new(),
            top: cy0,
            // block_flow が足す、この箱自身の下の余白と枠は数えない
            extra: if g.bfc { 0 } else { -(g.pad[2] + g.bw[2]) },
        };
        let kids = self.mark().r;
        let mut max = if lines > 0 { lines } else { u32::MAX };
        let mut r;
        if let Some(l) = limit {
            self.clamp = Some(Box::new(new(u32::MAX, None)));
            r = self.block_flow(node, st, g, opt, cx0, cy0);
            let probe = self.clamp.take().map(|c| c.bottoms).unwrap_or_default();
            let fit = probe.iter().take_while(|&&b| b <= l).count() as u32;
            max = max.min(fit);
            if max as usize >= probe.len() {
                self.release(snap);
                return r;
            }
            self.rewind(&snap);
        }
        self.clamp = Some(Box::new(new(max, None)));
        r = self.block_flow(node, st, g, opt, cx0, cy0);
        let more = self.clamp.take().is_some_and(|c| c.more);
        if more && max > 0 && ellipsis.is_some() {
            self.rewind(&snap);
            self.clamp = Some(Box::new(new(max, ellipsis)));
            r = self.block_flow(node, st, g, opt, cx0, cy0);
            self.clamp = None;
        }
        if more {
            // 切った所より下は、回り込みの箱も見えない
            let end = cy0.saturating_add(r.h).saturating_add(g.pad[2]);
            for f in self.floats.get_mut(g.fmark as usize..).unwrap_or(&mut []) {
                f.y1 = f.y1.min(end.max(f.y0));
            }
            if let Some(i) = self.inc.as_deref_mut() {
                i.cut_floats(kids as usize, px_of(end));
            }
        }
        self.release(snap);
        r
    }

    // 高さを決めて背景と枠線を入れ、流れから外した子を置き、余白を相殺する
    #[inline(never)]
    fn box_finish(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, g: &mut Geo, inner: &Inner, out: &mut BoxOut) {
        let from = out.from;
        let (bx, y0, cw) = (g.bx, g.y0, g.cw);
        let (pad, bw) = (g.pad, g.bw);
        let hx = pad[1] + pad[3] + bw[1] + bw[3];
        let vx = pad[0] + pad[2] + bw[0] + bw[2];
        let cy0 = y0 + bw[0] + pad[0];
        let mut content_h = inner.h;
        if g.bfc {
            // 回り込みを包む
            for f in self.floats.get(g.fmark as usize..).unwrap_or(&[]) {
                content_h = content_h.max(f.y1 - cy0);
            }
            self.floats.truncate(g.fmark as usize);
            self.float_base = g.fbase as usize;
        }
        let natural = self.natural_h(node, st, g);
        let mut h = if g.spec_h != UNSET { g.spec_h } else { natural.unwrap_or(content_h) };
        if g.max_h != UNSET {
            h = h.min(g.max_h);
        }
        if g.is_table {
            h = h.max(content_h);
        }
        let h = h.max(g.min_h).clamp(0, POS);
        let (bwid, bh) = (cw + hx, h + vx);

        if matches!(st.boxs.display, Display::Flex | Display::InlineFlex) {
            for i in g.abs_mark as usize..self.abs.len() {
                if self.abs[i].flex_size.is_none() && self.doc.flat_parent(self.abs[i].node) == Some(node) {
                    self.abs[i].flex_size = Some((cw, h));
                }
            }
        }

        // 中でスクロールする箱の、はみ出した中身まで含めた範囲
        let (ox, oy) = self.overflow(node, st);
        let scroller = g.clip_at != NONE && g.repl.is_none() && !g.is_table && (scrolls(ox) || scrolls(oy)) && !crate::tree::is_generated(node);
        let mut over = crate::incr::NO_OVER;
        // スクロールしても届かない側だけにある箱は、数えない
        let (left, right, top) = (px_of(bx + bw[3]), px_of(bx + bwid - bw[1]), px_of(y0 + bw[0]));
        let rtl = crate::turn::rtl(&st.text);
        let reachable = |o: &[i32; 4]| !(o[1] < top && o[3] <= top || !rtl && o[0] < left && o[2] <= left || rtl && o[2] > right && o[0] >= right);
        let r0 = self.mark().r;
        if scroller && let Some(i) = self.inc.as_ref() {
            over = crate::incr::around(i.over(), i.kids_extent(from.r as usize, reachable));
            // 流れの中の中身の後ろには、内側の余白が付く。内容の箱に収まる中身は、画素に丸めた端に余白を足すと枠を越えることがあるので、内側の余白の端までにする。
            // 子の箱の位置は画素に丸める（幅は丸めない）ので、半画素までのずれは収まっているとみなす
            let (l, r, b) = (bx + bw[3] + pad[3], bx + bw[3] + pad[3] + cw, cy0 + content_h);
            let (x0, x1) = i.flow_extent(from.r as usize);
            if x0 <= x1 {
                let x0 = if x0 >= px_of(l - 32) { px_of(l - pad[3]) } else { x0 - px_of(pad[3]) };
                let x1 = if x1 <= px_of(r + 32) { px_of(r + pad[1]) } else { x1 + px_of(pad[1]) };
                over = crate::incr::around(over, [x0, i32::MAX, x1, i32::MIN]);
            }
            if st.boxs.display.is_flex() || st.boxs.display.is_grid() {
                let y1 = i.flow_bottom(from.r as usize).max(i.over()[3]);
                let y1 = if y1 <= px_of(b + 32) { px_of(b + pad[2]) } else { y1.saturating_add(px_of(pad[2])) };
                over = crate::incr::around(over, [i32::MAX, i32::MAX, i32::MIN, y1]);
            }
            over = crate::incr::around(over, [px_of(bx + bw[3]), px_of(y0 + bw[0]), px_of(bx + bw[3]), px_of(b + pad[2])]);
        }

        // 流れから外した子
        if (st.boxs.position != Position::Static || Self::holds_fixed(st)) && self.abs.len() > g.abs_mark as usize {
            // 変換した箱は、fixed の子の包含ブロックにもなる
            self.abs_flush(g.abs_mark as usize, [bx + bw[3], y0 + bw[0], cw + pad[1] + pad[3], h + pad[0] + pad[2]], Self::holds_fixed(st), node);
        }
        if scroller && self.inc.is_some() {
            if let Some(i) = self.inc.as_ref() {
                over = crate::incr::around(over, i.kids_extent(r0 as usize, reachable));
            }
            let view = [bx + bw[3], y0 + bw[0], bx + bwid - bw[1], y0 + bh - bw[2]].map(px_of);
            self.scroll_box(node, st, Mark { e: g.clip_at + 1, ..from }, view, (px_of(bw[3]), px_of(bw[0])), over);
        } else if let Some(i) = self.inc.as_mut().filter(|i| !i.scrollers.is_empty()) {
            i.scrollers.remove(&(node.index() as u32));
        }
        let (frame, fbw) = self.frame_of(node, st, [bx, y0, bwid, bh], bw);
        if g.dmask >> 1 & 15 == 15 && self.native_frame(node, st) {
            self.deco_native(from.e as usize, g.dmask, st, [bx, y0, bwid, bh]);
        } else {
            self.gap = g.gap;
            self.deco_set(from.e as usize, g.dmask, st, frame, &fbw, 0);
            self.gap = [0; 2];
        }
        let gap = self.box_images(node, st, g, from, frame, &fbw, &pad);
        if h > content_h && let Some(b) = self.brk.as_deref_mut() {
            // 中身より高い箱は、中身の後ろの空いた所で段に分けられる（中身がなければ、箱のどこでも）
            b.room(if content_h > 0 { cy0 + content_h } else { y0 }, y0 + bh);
        }
        if g.clip_at == NONE && g.repl.is_none() && content_h > h + 64 {
            // 中身が箱からはみ出している。ページの高さに数えるため、下端に見えない印を置く
            let bottom = px_of(cy0.saturating_add(content_h));
            self.out.entries.push(Entry { top: bottom, bottom, item: Item::Rect { rect: Rect { x: px_of(bx), y: bottom, w: 0, h: 0 }, color: 0 } });
        }
        if g.clip_at != NONE {
            self.box_clip_end(node, st, g, from, [bx, y0, bwid, bh], &bw);
        }
        if g.dmask & D_FADE != 0 {
            let axes = self.styles.1;
            let k = self.regrouped(from.e as usize, |s, turn| {
                let st = s.styles.get(node).unwrap_or(st);
                let (r, bw, pad) = (turn.quad([bx, y0, bwid, bh]), sides(axes, Axes::Down, bw), sides(axes, Axes::Down, pad));
                let tf = s.box_transform(node, st, r, &bw, &pad);
                if axes == Axes::Down && let (Some((m, ..)), Some(i)) = (&tf, s.inc.as_deref_mut()) {
                    i.transformed(m);
                }
                s.fade_end(from.e as usize, node, st, (px_of(r[0]), px_of(r[1])), Some(r), tf);
                if s.masked(node, st) { s.mask_end(from.e as usize, node, st, &BgBoxes::new(r, bw, pad)) } else { 0 }
            });
            if k > 0 {
                if let Some(i) = self.inc.as_mut() {
                    i.moved(from.r as usize, k);
                }
            }
        }
        self.cur_link = g.prev_link;
        self.cur_deco = g.prev_deco;
        self.esc_fmark = g.prev_esc;
        if g.muted {
            self.mute -= 1;
        }

        // position: relative はずらすだけ
        if st.boxs.position == Position::Relative {
            let sz = st.size;
            let (left, right) = (self.len(sz.inset[3], cx.w), self.len(sz.inset[1], cx.w).map(|v| -v));
            // 両方あるとき、包含ブロックが右から左なら right を使う（CSS 2.2 §9.4.3）
            let dx = if self.in_rtl_flow(node, st) { right.or(left) } else { left.or(right) }.unwrap_or(0);
            let dy = self.abs_len(sz.inset[0]).or_else(|| self.abs_len(sz.inset[2]).map(|v| -v)).unwrap_or(0);
            if dx != 0 || dy != 0 {
                let to = self.mark();
                self.shift(from, to, snap(dx), snap(dy));
                if let Some(i) = self.inc.as_mut().filter(|_| !crate::tree::is_generated(node)) {
                    i.move_over(px_of(snap(dx)), px_of(snap(dy)));
                    i.relative(px_of(snap(dx)), px_of(snap(dy)));
                }
            }
        }

        // 余白の相殺
        let mut mt = g.mt;
        mt.merge(inner.esc_top);
        let mut mb = Margin::of(g.own_mb);
        mb.merge(inner.esc_bottom);
        // 中身が高さを持てば、箱の高さが 0 でも、上下の余白は 1 つにならない
        let empty = !g.bfc && bh == 0 && inner.h == 0;
        let mut y = y0;
        if cx.top_escape {
            out.mt = mt;
        } else {
            let mut total = cx.pending;
            total.merge(mt);
            if empty {
                y = cx.y;
                mb.merge(total);
            } else {
                let y1 = snap(cx.y + total.value());
                if y1 != y0 {
                    let to = self.mark();
                    self.shift(from, to, 0, y1 - y0);
                    if let Some(i) = self.inc.as_mut().filter(|_| !crate::tree::is_generated(node)) {
                        i.move_over(0, px_of(y1 - y0));
                    }
                    y = y1;
                }
            }
        }
        out.x = bx;
        out.y = y;
        out.w = bwid;
        out.h = bh;
        out.mb = mb;
        out.ml = g.ml;
        out.mr = g.mr;
        out.empty = empty;
        out.baseline = if inner.baseline != UNSET { inner.baseline - y0 } else { UNSET };
        out.deco = g.dmask as u32 | gap << 8;
        out.bw = bw;
    }

    // 背景画像とマスクを並べる。背景の項目と枠線の項目の間に入れた数を返す
    #[inline(never)]
    fn box_images(&mut self, node: NodeId, st: Style<'a>, g: &mut Geo, from: Mark, r: [i32; 4], bw: &[i32; 4], pad: &[i32; 4]) -> u32 {
        let mut gap = 0u32;
        let axes = self.styles.1;
        let [bx, y0, bwid, bh] = r;
        let color = !self.has_mask(node, st) && self.color_clipped(st);
        // ルートか body の背景は、キャンバスに描く
        let propagated = node.index() as u32 == self.no_bg[0] && !self.has_mask(node, st);
        if g.visible && !propagated && (st.border.background_image != 0 || st.border.mask_image != 0 || st.border.border_image_source != 0 || color) {
            // 背景画像とマスクは、背景色と枠線の後、中身の前に入れる。末尾に出してから、その位置へ回す
            let start = self.out.entries.len();
            if self.has_mask(node, st) {
                self.upright(|s, turn| s.mask(st, turn.quad([bx, y0, bwid, bh])));
            } else {
                self.upright(|s, turn| {
                    let st = s.styles.get(node).unwrap_or(st);
                    let (r, bw, pad) = (turn.quad([bx, y0, bwid, bh]), sides(axes, Axes::Down, *bw), sides(axes, Axes::Down, *pad));
                    s.background_images(st, &BgBoxes::new(r, bw, pad), color, None);
                    s.border_image(st, r, &bw);
                });
            }
            // 文字で切り抜く背景は、中身の文字の形を使う
            self.text_masks(start, self.out.entries.len(), from.e as usize..start);
            let k = (self.out.entries.len() - start) as u32;
            // 背景と枠線の項目は続けて並べておく（後から高さを直すため）
            // 背景画像は、背景色の上で枠線の下（枠線の項目は k 個後ろへ動く）
            let at = from.e + (g.dmask & D_BG) as u32 + (g.dmask & D_FADE != 0) as u32 + self.shadow_counts(st).0 as u32;
            if k > 0 && (at as usize) < start {
                gap = k;
                self.out.entries[at as usize..].rotate_right(k as usize);
                if let Some(i) = self.inc.as_mut() {
                    i.moved(from.r as usize, k);
                }
                if g.clip_at != NONE {
                    g.clip_at += k;
                }
                if g.body_at != NONE {
                    g.body_at += k;
                }
            }
        }
        gap
    }

    // 切り抜きの終わり。印を埋めて PopClip を置く
    #[inline(never)]
    fn box_clip_end(&mut self, node: NodeId, st: Style<'a>, g: &mut Geo, from: Mark, r: [i32; 4], bw: &[i32; 4]) {
        let [bx, y0, bwid, bh] = r;
        let mut c = Self::px_rect(bx + bw[3], y0 + bw[0], bwid - bw[1] - bw[3], bh - bw[0] - bw[2]);
        // 片方の軸だけの clip は、もう片方を切らない
        let (ox, oy) = self.overflow(node, st);
        if (ox, oy) == (Overflow::Visible, Overflow::Clip) {
            (c.x, c.w) = (c.x - (1 << 20), c.w + (2 << 20));
        } else if (ox, oy) == (Overflow::Clip, Overflow::Visible) {
            (c.y, c.h) = (c.y - (1 << 20), c.h + (2 << 20));
        }
        // overflow: clip は、overflow-clip-margin のぶん広げて切る
        let m = px_of(self.px(st.flex.clip_margin));
        if m > 0 {
            if ox == Overflow::Clip {
                (c.x, c.w) = (c.x - m, c.w + 2 * m);
            }
            if oy == Overflow::Clip {
                (c.y, c.h) = (c.y - m, c.h + 2 * m);
            }
        }
        // 角丸なら、枠の内側（余白の外側）の角で切り抜く
        let item = match self.shape_of(st, r, bw, true) {
            Some(shape) => Item::PushRound { rect: c, shape },
            None => Item::PushClip { rect: c },
        };
        if let Some(e) = self.out.entries.get_mut(g.clip_at as usize) {
            *e = Entry { top: c.y, bottom: c.y + c.h, item };
        }
        self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PopClip });
        if self.link_rects.len() > from.l as usize {
            self.clips.push((from.l, self.link_rects.len() as u32, c));
        }
    }

    // 背景と枠線の項目を、場所だけ取っておく。並びは 背景, 内側の影, 枠線（外側の影は、呼ぶ前に置く）
    fn deco_push(&mut self, st: Style<'a>, skip: u8, node: NodeId, bw: &[i32; 4], inner_shadows: usize) -> u8 {
        let mut mask = 0u8;
        let b = st.border;
        if b.background_color.0 & 0xFF != 0 && node.index() as u32 != self.no_bg[0] && !self.has_mask(node, st) && !self.color_clipped(st) {
            mask |= D_BG;
        }
        for i in 0..4 {
            if bw[i] > 0 && b.color[i].0 & 0xFF != 0 && skip & (1 << i) == 0 {
                mask |= 2 << i;
            }
        }
        let empty = Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } };
        if mask & D_BG != 0 {
            self.out.entries.push(empty);
        }
        for _ in 0..inner_shadows {
            self.out.entries.push(empty);
        }
        for _ in 0..(mask >> 1 & 15).count_ones() {
            self.out.entries.push(empty);
        }
        if match b.outline_style {
            engine::css::OutlineStyle::None => false,
            engine::css::OutlineStyle::Auto => true,
            _ => b.outline_width > 0,
        } && b.outline_color.0 & 0xFF != 0 {
            mask |= D_OUTLINE;
            self.out.entries.push(empty);
        }
        mask
    }

    /// 行内の箱の 1 行ぶん（r は枠の外側）。背景と枠線と影。left・right は、その側の端がこの行にあるか
    #[inline(never)]
    pub(crate) fn inline_deco(&mut self, node: NodeId, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], pad: &[i32; 4], [left, right]: [bool; 2]) {
        let (n_out, n_in) = self.shadow_counts(st);
        let from = self.out.entries.len();
        let empty = Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } };
        for _ in 0..n_out {
            self.out.entries.push(empty);
        }
        let skip = if right { 0 } else { 2 } | if left { 0 } else { 8 };
        let mask = self.deco_push(st, skip, node, bw, n_in) | if n_out + n_in > 0 { D_SHADOW } else { 0 };
        self.slice = [left, right];
        self.deco_set(from, mask, st, r, bw, 0);
        let clipped = self.color_clipped(st);
        if st.border.background_image != 0 || clipped {
            let start = self.out.entries.len();
            let axes = self.styles.1;
            self.upright(|s, turn| {
                let st = s.styles.get(node).unwrap_or(st);
                let b = BgBoxes::new(turn.quad(r), sides(axes, Axes::Down, *bw), sides(axes, Axes::Down, *pad));
                s.background_images(st, &b, clipped, None);
            });
            let k = self.out.entries.len() - start;
            self.out.entries[from + n_out + (mask & D_BG) as usize..].rotate_right(k);
        }
        self.slice = [true; 2];
    }

    // 背景と枠線の前にある、組の始まりの項目の数
    fn lead(&self, at: usize, mask: u8) -> usize {
        if mask & D_FADE == 0 {
            return 0;
        }
        match self.out.entries.get(at + 1).map(|e| e.item) {
            Some(Item::Masked { layers, .. }) => 2 + layers as usize,
            _ => 1,
        }
    }

    // UA のままの部品の背景と枠。枠は 1px の角丸の線にする
    #[inline(never)]
    fn deco_native(&mut self, mut at: usize, mask: u8, st: Style<'a>, r: [i32; 4]) {
        if mask & (D_SHADOW | D_OUTLINE) != 0 {
            let bw = st.border.width.map(|w| self.px(w));
            return self.deco_set(at, mask, st, r, &bw, 0);
        }
        at += self.lead(at, mask);
        let unit = |v: i32| (v * RADIUS_UNIT / 64).clamp(0, 0xFFFF) as u16;
        let radius = if st.border.style[0] == engine::css::LineStyle::Outset { 3 * self.scale } else { 2 * self.scale };
        let shape = Shape { radii: [unit(radius); 8], width: [unit(self.scale.max(64)); 4], color: [argb(st.border.color[0]); 4], ..Shape::default() };
        let shape = crate::push_shape(&mut self.out.shapes, shape);
        let rect = Self::px_rect(r[0], r[1], r[2], r[3]);
        let empty = Item::Rect { rect: Rect { w: 0, h: 0, ..rect }, color: 0 };
        // 予約済みの枠に直接書き込み、コントロールごとの一時配列を省く。
        let mut emit = |item| {
            if let Some(slot) = self.out.entries.get_mut(at) {
                *slot = Entry { top: rect.y, bottom: rect.y + rect.h, item };
            }
            at += 1;
        };
        if mask & D_BG != 0 {
            emit(Item::RRect { rect, color: argb(st.border.background_color), shape, thumb: false });
        }
        emit(Item::RBorder { rect, shape, over: false });
        for _ in 0..3 {
            emit(empty);
        }
    }

    /// 背景と枠線と影の項目を入れる。r は枠の外側（x, y, w, h）。
    /// gap は、背景の項目と、その後ろの項目の間にある背景画像の数
    #[inline(never)]
    pub(crate) fn deco_set(&mut self, mut at: usize, mask: u8, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], gap: u32) {
        at += self.lead(at, mask);
        if mask & !D_FADE == 0 {
            return;
        }
        let b = st.border;
        let (n_out, n_in) = if mask & D_SHADOW != 0 { self.shadow_counts(st) } else { (0, 0) };
        let sides = mask >> 1;
        // border-image が使えるなら、枠線は描かない
        let image = self.border_image_ready(st);
        let colors = [0, 1, 2, 3].map(|i| if sides & (1 << i) != 0 && !image { argb(b.color[i]) } else { 0 });
        // 描かない辺（行で分かれた箱の切れ目）は、太さもない
        let cut = [0, 1, 2, 3].map(|i| if sides & (1 << i) == 0 && b.color[i].0 & 0xFF != 0 { 0 } else { bw[i] });
        let round = self.border_shape(st, r, &cut, colors);
        let [x, y, w, h] = r;
        let rect = if w > 0 && h > 0 { Self::px_rect(x, y, w, h) } else { Rect { x: px_of(x), y: px_of(y), w: 0, h: 0 } };
        let put = |s: &mut Self, at: &mut usize, e: Entry| {
            if let Some(slot) = s.out.entries.get_mut(*at) {
                *slot = e;
            }
            *at += 1;
        };
        let item = |rect: Rect, item: Item| Entry { top: rect.y, bottom: rect.y + rect.h, item };
        let line = |x: i32, y: i32, w: i32, h: i32, color: u32| {
            let rect = if w > 0 && h > 0 { Self::px_rect(x, y, w, h) } else { Rect { x: px_of(x), y: px_of(y), w: 0, h: 0 } };
            item(rect, Item::Rect { rect, color })
        };
        // 外側の影
        let shadows = if n_out > 0 { self.shadow_items(st, r, bw, false) } else { Vec::new() };
        for i in 0..n_out {
            if let Some(&e) = shadows.get(i) {
                put(self, &mut at, e);
            } else {
                at += 1;
            }
        }
        if mask & D_BG != 0 {
            let e = match round {
                Some(shape) => item(rect, Item::RRect { rect, color: argb(b.background_color), shape, thumb: false }),
                None => line(x, y, w, h, argb(b.background_color)),
            };
            put(self, &mut at, e);
        }
        at += gap as usize;
        // 内側の影
        let shadows = if n_in > 0 { self.shadow_items(st, r, bw, true) } else { Vec::new() };
        for i in 0..n_in {
            if let Some(&e) = shadows.get(i) {
                put(self, &mut at, e);
            } else {
                at += 1;
            }
        }
        if let Some(shape) = round {
            // 角丸: 枠線は 4 辺まとめて 1 つ（余った場所は空にする）
            let empty = Item::Rect { rect: Rect { x: rect.x, y: rect.y, w: 0, h: 0 }, color: 0 };
            for k in 0..(sides & 15).count_ones() {
                put(self, &mut at, item(rect, if k == 0 { Item::RBorder { rect, shape, over: false } } else { empty }));
            }
            if mask & D_OUTLINE != 0 {
                let e = self.outline_item(st, r);
                put(self, &mut at, e);
            }
            return;
        }
        if mask & 2 != 0 {
            put(self, &mut at, line(x, y, w, bw[0], if image { 0 } else { argb(b.color[0]) }));
        }
        if mask & 4 != 0 {
            put(self, &mut at, line(x + w - bw[1], y, bw[1], h, if image { 0 } else { argb(b.color[1]) }));
        }
        if mask & 8 != 0 {
            put(self, &mut at, line(x, y + h - bw[2], w, bw[2], if image { 0 } else { argb(b.color[2]) }));
        }
        if mask & 16 != 0 {
            put(self, &mut at, line(x, y, bw[3], h, if image { 0 } else { argb(b.color[3]) }));
        }
        if mask & D_OUTLINE != 0 {
            let e = self.outline_item(st, r);
            put(self, &mut at, e);
        }
    }

    /// 背景から中身までを 1 つの絵にしてから、下に重ねる箱か
    pub(crate) fn blended(st: Style<'_>) -> bool {
        st.boxs.opacity < engine::css::ONE || st.border.filter != 0 || st.boxs.mix_blend_mode != engine::css::Blend::Normal
    }

    /// 変換か遠近を持つ箱か（持てば、背景から中身までを 1 つの絵にする）
    pub(crate) fn transformed(st: Style<'_>) -> bool {
        let b = st.border;
        b.transform != 0 || b.translate != 0 || b.rotate != 0 || b.scale != 0 || b.perspective != 0 || b.transform_style == engine::css::TransformStyle::Preserve3d
    }

    /// 変換した絵として描くか。3D の空間の中で裏を見せない箱も、向きで出し分けるので含む
    pub(crate) fn faced(&self, node: NodeId, st: Style<'a>) -> bool {
        Self::transformed(st) || st.border.backface_visibility == engine::css::BackfaceVisibility::Hidden && self.in_space(node)
    }

    // 親が、子を同じ 3D の空間に置くか
    fn in_space(&self, node: NodeId) -> bool {
        let Some(p) = self.doc.flat_parent(node) else { return false };
        let Some(st) = self.styles.get(p).filter(|st| crate::place::deep(*st)) else { return false };
        // 表の行と行グループは、自分の絵を作らない
        let bare = matches!(st.boxs.display, Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup);
        !bare || self.in_space(p)
    }

    /// fixed の子孫の包含ブロックになり、積み重ね文脈も作るか（変換か filter か contain）
    pub(crate) fn holds_fixed(st: Style<'_>) -> bool {
        Self::transformed(st) || st.border.filter != 0 || st.border.backdrop_filter != 0 || st.boxs.contained() & (engine::css::CONTAIN_LAYOUT | engine::css::CONTAIN_PAINT) != 0
    }

    /// 箱の変換（ページの座標での射影）と、子にかける遠近 (d, 消失点 x, y)。r は枠の外側（x, y, w, h）
    #[inline(never)]
    fn box_transform(&self, node: NodeId, st: Style<'a>, r: [i32; 4], bw: &[i32; 4], pad: &[i32; 4]) -> Option<(crate::xform::M4, [f32; 3], crate::xform::Flags)> {
        use crate::xform::*;
        use engine::css::{Len, TransformBox, TransformFn};
        if !self.faced(node, st) {
            return None;
        }
        let b = st.border;
        // 基準の箱。SVG でない箱では、view-box と stroke-box は枠、fill-box は中身
        let inner = matches!(b.transform_box, TransformBox::ContentBox | TransformBox::FillBox);
        let [x, y, w, h] = r;
        let (rx, ry, rw, rh) = if inner {
            (x + bw[3] + pad[3], y + bw[0] + pad[0], w - bw[1] - bw[3] - pad[1] - pad[3], h - bw[0] - bw[2] - pad[0] - pad[2])
        } else {
            (x, y, w, h)
        };
        let half = Len::Percent(50 << 16);
        let pick = |l: Len| if l == Len::Auto { half } else { l };
        let at = |l: Len, base: i32| self.len(pick(l), base).unwrap_or(0) as f32 / 64.0;
        let (ox, oy) = (rx as f32 / 64.0 + at(b.transform_origin[0], rw), ry as f32 / 64.0 + at(b.transform_origin[1], rh));
        let oz = self.px(b.origin_z) as f32 / 64.0;
        let scale = self.scale as f32 / 64.0;
        let mut m = I4;
        for id in [b.translate, b.rotate, b.scale, b.transform] {
            for f in self.styles.transform_list(id) {
                let (tx, ty, tz) = match *f {
                    TransformFn::Translate { x, y, z } => (at(x, rw), at(y, rh), self.px(z) as f32 / 64.0),
                    _ => (0.0, 0.0, 0.0),
                };
                m = mul(&m, &of(f, tx, ty, tz, scale));
            }
        }
        let m = mul(&mul(&translate(ox, oy, oz), &m), &translate(-ox, -oy, -oz));
        let in_persp = self.doc.flat_parent(node).and_then(|p| self.styles.get(p)).is_some_and(|s| s.border.perspective != 0);
        let persp = if b.perspective != 0 {
            let d = self.px(b.perspective) as f32 / 64.0;
            // 消失点は枠の外側が基準
            let pox = x as f32 / 64.0 + at(b.perspective_origin[0], w);
            let poy = y as f32 / 64.0 + at(b.perspective_origin[1], h);
            [d, pox, poy]
        } else {
            [0.0; 3]
        };
        let hidden = b.backface_visibility == engine::css::BackfaceVisibility::Hidden;
        Some((m, persp, Flags { deep: crate::place::deep(st), hidden, in_persp, in_space: self.in_space(node) }))
    }

    /// 項目が描く範囲（x0, y0, x1, y1。何もなければ x0 > x1）
    pub(crate) fn extent(&mut self, range: core::ops::Range<usize>, parent_persp: [f32; 3]) -> [i32; 4] {
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let mut grow = |a: i32, b: i32, c: i32, d: i32| {
            (x0, y0, x1, y1) = (x0.min(a), y0.min(b), x1.max(c), y1.max(d));
        };
        for i in range {
            match self.out.entries[i].item {
                Item::Rect { rect, .. }
                | Item::Underline { rect, .. }
                | Item::RRect { rect, .. }
                | Item::RBorder { rect, .. }
                | Item::Backdrop { rect, .. }
                | Item::Repeat { rect, .. }
                | Item::Image { rect, .. }
                | Item::Mask { rect, .. }
                | Item::Gradient { rect, .. } => {
                    if rect.w > 0 && rect.h > 0 {
                        grow(rect.x, rect.y, rect.x.saturating_add(rect.w), rect.y.saturating_add(rect.h))
                    }
                }
                Item::Text { x, y, font, start, len, .. } | Item::TextShadow { x, y, font, start, len, .. } if self.vertical => {
                    let r = self.text_extent(x, y, font, start, len);
                    grow(r[0], r[1], r[2], r[3]);
                }
                Item::TextShadow { x, y, font, start, len, blur, .. } => {
                    let Some(s) = self.out.text.get(start as usize..(start + len) as usize) else { continue };
                    let wide = px_of(self.m.width(font, s));
                    let px = font.px.max(12) as i32 + blur as i32 * 3 / 2 / RADIUS_UNIT + 1;
                    grow(x - px, y - px * 3 / 2, x.saturating_add(wide + px), y + px * 3 / 4 + 1);
                }
                Item::Text { x, y, font, start, len, .. } => {
                    let Some(s) = self.out.text.get(start as usize..(start + len) as usize) else { continue };
                    let wide = px_of(self.m.width(font, s));
                    let px = font.px.max(12) as i32;
                    grow(x - px, y - px * 3 / 2, x.saturating_add(wide + px), y + px * 3 / 4 + 1);
                }
                Item::BoxShadow { rect, shadow } => {
                    let Some(s) = self.out.shadows.get(shadow as usize).filter(|s| !s.inset) else { continue };
                    let m = (s.blur as i32 * 3 / 2 + s.spread + RADIUS_UNIT - 1) / RADIUS_UNIT + 2;
                    let (x, y) = (rect.x + s.dx / RADIUS_UNIT - m, rect.y + s.dy / RADIUS_UNIT - m);
                    grow(x, y, x + rect.w + 2 * m, y + rect.h + 2 * m);
                }
                // 中の変換した絵は、写した後の範囲
                Item::PushOpacity { rect, transform, .. } if transform != NONE => {
                    if let Some(t) = self.out.transforms.get(transform as usize) {
                        let lens = parent_persp[0] > 0.0 && t.in_persp;
                        if lens || t.preserve {
                            let [x0, y0, x1, y1] = self.reach(i, &crate::xform::I4, parent_persp);
                            grow(x0, y0, x1, y1);
                        } else {
                            grow(rect.x + t.bounds[0], rect.y + t.bounds[1], rect.x + t.bounds[2], rect.y + t.bounds[3]);
                        }
                    }
                }
                _ => {}
            }
        }
        [x0, y0, x1, y1]
    }

    // 変換した絵 at を、base と親の遠近 persp を通して写した範囲（x0, y0, x1, y1）。同じ空間の子も含む
    fn reach(&self, at: usize, base: &crate::xform::M4, persp: [f32; 3]) -> [i32; 4] {
        use crate::xform::*;
        let empty = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
        let Item::PushOpacity { rect, transform, .. } = self.out.entries[at].item else { return empty };
        let Some(t) = self.out.transforms.get(transform as usize) else { return empty };
        let (rx, ry) = (rect.x as f32, rect.y as f32);
        let mut m = relative(&t.m, -rx, -ry);
        if persp[0] > 0.0 && t.in_persp {
            m = mul(&perspective(persp[0], persp[1], persp[2]), &m);
        }
        let m = mul(base, &m);
        let b = bounds_of(&relative(&m, rx, ry), rect.w as f32, rect.h as f32);
        let own = [rect.x.saturating_add(b[0]), rect.y.saturating_add(b[1]), rect.x.saturating_add(b[2]), rect.y.saturating_add(b[3])];
        if t.preserve { self.spread(at + 1, &m, [t.persp[0], t.persp[1] + rx, t.persp[2] + ry], own) } else { own }
    }

    // from から組の終わりまでにある、同じ空間の子を写した範囲を own に足す
    fn spread(&self, from: usize, m: &crate::xform::M4, persp: [f32; 3], mut own: [i32; 4]) -> [i32; 4] {
        let mut depth = 0;
        for i in from..self.out.entries.len() {
            match self.out.entries[i].item {
                Item::PushClip { .. } | Item::PushRound { .. } | Item::PushText { .. } => depth += 1,
                Item::PushOpacity { transform, .. } => {
                    if depth == 0 && self.out.transforms.get(transform as usize).is_some_and(|t| t.in_space) {
                        let b = self.reach(i, m, persp);
                        own = [own[0].min(b[0]), own[1].min(b[1]), own[2].max(b[2]), own[3].max(b[3])];
                    }
                    depth += 1;
                }
                Item::PopClip if depth == 0 => break,
                Item::PopClip => depth -= 1,
                _ => {}
            }
        }
        own
    }

    /// 後から入った箱 back（範囲, ページのスクロールに追従するか）を囲む組の範囲を、広げ直す
    pub(crate) fn regroup(&mut self, back: &[(u32, u32, bool)]) {
        let mut open: Vec<usize> = Vec::new();
        for i in 0..self.out.entries.len() {
            match self.out.entries[i].item {
                Item::PushClip { .. } | Item::PushRound { .. } | Item::PushText { .. } | Item::PushOpacity { .. } => open.push(i),
                Item::PopClip => {
                    let Some(at) = open.pop() else { continue };
                    let Item::PushOpacity { mut rect, alpha, transform: NONE } = self.out.entries[at].item else { continue };
                    let inside = |b: &&(u32, u32, bool)| b.0 as usize > at && b.1 as usize <= i;
                    if !back.iter().any(|b| inside(&b)) {
                        continue;
                    }
                    if back.iter().filter(inside).any(|b| b.2) {
                        rect = Rect { x: -LIM, y: -LIM, w: 2 * LIM, h: 2 * LIM };
                    } else {
                        let [x0, y0, x1, y1] = self.extent(at + 1..i, [0.0; 3]);
                        if x0 < x1 && y0 < y1 {
                            rect = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
                        }
                    }
                    let (top, bottom) = (rect.y, rect.y.saturating_add(rect.h));
                    self.out.entries[at] = Entry { top, bottom, item: Item::PushOpacity { rect, alpha, transform: NONE } };
                    (self.out.entries[i].top, self.out.entries[i].bottom) = (top, bottom);
                    if let e @ Entry { item: Item::Masked { .. }, .. } = &mut self.out.entries[at + 1] {
                        (e.top, e.bottom) = (top, bottom);
                    }
                }
                _ => {}
            }
        }
    }

    // from より後ろに、下の絵と混ぜる組があるか（あれば、外の組は下の絵から切り離す）
    fn mixes(&self, from: usize) -> bool {
        if !self.blends {
            return false;
        }
        let mut apart = 0; // 切り離した組の中の深さ
        for e in &self.out.entries[from..] {
            match e.item {
                Item::PushOpacity { .. } | Item::PushClip { .. } | Item::PushRound { .. } | Item::PushText { .. } if apart > 0 => apart += 1,
                Item::PopClip if apart > 0 => apart -= 1,
                Item::PushOpacity { transform, .. } => match self.out.transforms.get(transform as usize) {
                    Some(t) if t.blend != engine::css::Blend::Normal => return true,
                    Some(t) if t.isolate => apart = 1,
                    _ => {}
                },
                _ => {}
            }
        }
        false
    }

    /// 不透明度（と変換）の組を閉じる。at の印に、そこから後ろが描く範囲を入れる
    #[inline(never)]
    pub(crate) fn fade_end(&mut self, at: usize, node: NodeId, st: Style<'a>, (x, y): (i32, i32), reference: Option<[i32; 4]>, tf: Option<(crate::xform::M4, [f32; 3], crate::xform::Flags)>) {
        let [mut x0, mut y0, mut x1, mut y1] = self.extent(at + 1..self.out.entries.len(), tf.map_or([0.0; 3], |t| t.1));
        let mut filter = (0, 0);
        if st.border.filter != 0 && x0 < x1 && y0 < y1 {
            let mut list = core::mem::take(&mut self.out.filters);
            let scale = self.scale as f32 / 64.0;
            let refs = self.filter_refs(node, st, [x0, y0, x1, y1], reference, scale);
            let len = |l: Len| self.len(l, 0).unwrap_or(0);
            let grow;
            (filter, grow) = crate::xform::filters(self.styles.filters(st.border.filter), st.text.color, scale, len, &refs, &mut list);
            self.out.filters = list;
            (x0, y0, x1, y1) = (x0 - grow[0], y0 - grow[1], x1 + grow[2], y1 + grow[3]);
        }
        let mixes = self.mixes(at + 1);
        let tf = tf.or_else(|| (filter.1 > 0 || st.boxs.mix_blend_mode != engine::css::Blend::Normal || mixes).then_some((crate::xform::I4, [0.0; 3], Default::default())));
        let rect = if x0 < x1 && y0 < y1 { Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } } else { Rect { x, y, w: 0, h: 0 } };
        let alpha = ((st.boxs.opacity.clamp(0, engine::css::ONE) as i64 * 255 + 32768) >> 16) as u32;
        let (mut top, mut bottom) = (rect.y, rect.y.saturating_add(rect.h));
        let mut transform = NONE;
        if let Some((m, persp, flags)) = tf {
            let (rx, ry) = (rect.x as f32, rect.y as f32);
            let mut out = crate::xform::finish(
                crate::xform::relative(&m, rx, ry),
                if persp[0] > 0.0 { [persp[0], persp[1] - rx, persp[2] - ry] } else { [0.0; 3] },
                flags,
                (0, 0, rect.w, rect.h),
            );
            if flags.deep {
                let b = out.bounds;
                let own = [rect.x + b[0], rect.y + b[1], rect.x + b[2], rect.y + b[3]];
                let [x0, y0, x1, y1] = self.spread(at + 1, &m, persp, own);
                out.bounds = [x0 - rect.x, y0 - rect.y, x1 - rect.x, y1 - rect.y];
            }
            out.filter = filter;
            out.blend = st.boxs.mix_blend_mode;
            out.isolate = mixes;
            top = rect.y.saturating_add(out.bounds[1]);
            bottom = rect.y.saturating_add(out.bounds[3]);
            transform = self.out.transforms.len() as u32;
            self.out.transforms.push(out);
        }
        self.out.entries[at] = Entry { top, bottom, item: Item::PushOpacity { rect, alpha, transform } };
        self.out.entries.push(Entry { top, bottom, item: Item::PopClip });
    }

    // 印の字。own は ::marker に content がある
    pub(crate) fn marker_str(&self, node: NodeId, st: Style<'a>, own: bool, ordinal: i32, out: &mut String) {
        use ListStyleType::*;
        if own {
            for run in self.counters.runs(node, Pseudo::Marker) {
                if let crate::counter::Run::Text(s) = run {
                    out.push_str(s);
                }
            }
            return;
        }
        match st.text.list_style_string {
            // 標準のフォントに ▸ と ▾ がないので、大きい三角を使う
            0 if st.text.list_style_type == DisclosureOpen => out.push_str("\u{25BC} "),
            0 if st.text.list_style_type == DisclosureClosed => out.push_str("\u{25B6} "),
            0 => {
                crate::text::counter_str(st.text.list_style_type, ordinal, out);
                if !matches!(st.text.list_style_type, None | Disc | Circle | Square) {
                    out.push('.');
                }
                out.push(' ');
            }
            id => out.push_str(self.styles.string(id - 1)),
        }
    }

    // リストの印。中身の外（x は中身の行頭の端）、1 行目の高さに置く
    #[inline(never)]
    fn marker(&mut self, node: NodeId, st: Style<'a>, x: i32, y: i32, ordinal: i32, rtl: bool) {
        let ty = st.text.list_style_type;
        // 行の高さは項目のもの、色や字は ::marker のもの
        let line = self.tst(st, 0);
        let mst = self.styles.pseudo(node, Pseudo::Marker);
        let own = mst.map(|m| !self.styles.content(m.boxs.content).is_empty()).unwrap_or(false);
        let st = mst.unwrap_or(st);
        let image = if own { None } else { self.styles.images(st.text.list_style_image).first().cloned() };
        if ty == ListStyleType::None && !own && st.text.list_style_string == 0 && image.is_none() {
            return;
        }
        let prev = (self.cur_link, self.cur_deco);
        self.cur_link = NONE;
        self.cur_deco = NO_DECO;
        let t = self.tst(st, 0);
        (self.cur_link, self.cur_deco) = prev;
        let base = y + (line.lh - line.asc - line.desc) / 2 + line.asc;
        let fs = t.size;
        let one = self.one(st);
        if let Some(engine::css::Image::Url(id)) = image {
            let src = self.styles.string(id).trim();
            let dim = |v: Option<u32>| v.map(|v| v.min((LIM / one) as u32) as i32 * one);
            match self.m.image_intrinsic(src).map(|i| (dim(i.width), dim(i.height))) {
                Some((Some(w), Some(h))) if w > 0 && h > 0 => {
                    let gap = 7 * one;
                    return self.image_owned(String::from(src), if rtl { x + gap } else { x - gap - w }, base - h, w, h);
                }
                // 読めるまでは、ふつうの印を出す
                None => self.image_size_needed(src, y, line.lh),
                _ => {}
            }
        }
        match ty {
            _ if own || st.text.list_style_string != 0 => {
                let mut s = String::new();
                self.marker_str(node, st, own, 0, &mut s);
                self.marker_text(x, base, t, s, rtl);
            }
            ListStyleType::Disc | ListStyleType::Circle | ListStyleType::Square => {
                // 字の上の端からの高さの 3 分の 1 の丸
                let up = fs * 7 / 8;
                let s = snap(up / 3 + 32).max(3 * 64);
                let mx = snap(if rtl { x + 7 * one } else { x - up * 2 / 3 - 7 * one });
                let my = snap(base - up / 2 + up / 6 - s / 2);
                match ty {
                    ListStyleType::Disc => self.pill([mx, my, s, s], s / 2, t.color),
                    ListStyleType::Circle => self.outline([mx, my, s, s], s / 2, 0, t.color),
                    _ => self.rect(mx, my, s, s, t.color),
                }
            }
            ListStyleType::DisclosureOpen | ListStyleType::DisclosureClosed => {
                // 三角を横線の重ねで描く
                let s = snap(fs / 2).max(4 * 64);
                let rows = (s / 64).max(1);
                let mx = snap(if rtl { x + fs / 3 } else { x - fs / 3 - s });
                let my = snap(base - fs * 5 / 16 - s / 2);
                for r in 0..rows {
                    if ty == ListStyleType::DisclosureOpen {
                        let inset = r * 32;
                        self.rect(mx + inset, my + r * 64, s - 2 * inset, 64, t.color);
                    } else {
                        let d = (r - rows / 2).abs() * 2;
                        self.rect(mx, my + r * 64, (s - d * 64).max(64), 64, t.color);
                    }
                }
            }
            _ => {
                let mut s = String::new();
                self.marker_str(node, st, false, ordinal, &mut s);
                self.marker_text(x, base, t, s, rtl);
            }
        }
    }

    // 外側の印の文字。x は印の終わり（右から左なら始まり）
    fn marker_text(&mut self, x: i32, base: i32, mut t: TextSt, mut s: String, rtl: bool) {
        let mut base = base;
        if t.combine != 0 {
            s = crate::text::combined(core::iter::once(&*s), t.flags & F_COLLAPSE != 0, t.flags & F_NL != 0, t.transform).into_iter().map(|c| c.ch).collect();
            if !self.central(t.font) {
                base -= (t.asc - t.desc) / 2;
            }
            t.font = self.combined_font(t.combine, &s);
        }
        let w = if rtl { 0 } else { self.str_width(t.font, &s) };
        self.text_str(x - w, base, &t, &s);
    }

    /// mark 以降に溜まった position: absolute / fixed の箱を、cb（x, y, w, h）を基準に置く。
    /// fixed はページ全体（root）で置く
    pub(crate) fn abs_flush(&mut self, mark: usize, cb: [i32; 4], root: bool, host: NodeId) {
        let mut i = mark;
        let mut keep = mark;
        while i < self.abs.len() {
            let it = self.abs[i];
            i += 1;
            if it.fixed && !root || it.top != 0 {
                self.abs[keep] = it;
                keep += 1;
                continue;
            }
            if i > mark + 20000 {
                break;
            }
            self.abs_box(it, cb, host);
        }
        self.abs.truncate(keep);
    }

    /// トップレイヤーの箱と ::backdrop の、重なりの順
    fn top_z(&self, node: NodeId) -> Option<i32> {
        let host = NodeId::from_index(crate::tree::host_of(node.index() as u32) as usize);
        let backdrop = host != node;
        if backdrop && crate::tree::box_of(host, Pseudo::Backdrop) != node {
            return None;
        }
        let i = self.doc.doc.top_layer(host)?.min(1 << 14) as i32;
        Some(TOP + 2 * i + !backdrop as i32)
    }

    /// 残っているトップレイヤーの箱を、ビューポートを包含ブロックにして置く
    pub(crate) fn top_flush(&mut self, view: [i32; 4], html: NodeId) {
        for _ in 0..1000 {
            let Some(i) = (0..self.abs.len()).filter(|&i| self.abs[i].top != 0).min_by_key(|&i| self.abs[i].top) else { break };
            let it = AbsItem { mute: false, icb: u32::MAX, ..self.abs.remove(i) };
            let node = crate::tree::box_of(it.node, Pseudo::Backdrop);
            if self.styles.get(node).is_some_and(|s| s.boxs.display != Display::None) {
                self.abs_box(AbsItem { node, ..it }, view, html);
            }
            self.abs_box(it, view, html);
            // 中の fixed の箱
            self.abs_flush(0, view, true, html);
        }
    }

    /// grid か flex の子だった絶対配置の箱を、静的位置からずらす量。grid と flex は、それぞれの余り
    pub(crate) fn static_offset(&self, it: &AbsItem, grid: (i32, i32), flex: (i32, i32)) -> Option<(i32, i32)> {
        let st = self.styles.get(it.node)?;
        let parent = self.doc.flat_parent(it.node).and_then(|p| self.styles.get(p))?;
        if it.flex_size.is_some() {
            return Some(Self::flex_offset(parent, st, flex.0, flex.1));
        }
        it.grid_size.is_some().then(|| (Self::grid_offset(parent, st, grid.0, true, true), Self::grid_offset(parent, st, grid.1, false, true)))
    }

    pub(crate) fn abs_box(&mut self, it: AbsItem, cb: [i32; 4], host: NodeId) {
        let Some(st) = self.styles.get(it.node) else { return };
        self.mute += it.mute as u32;
        let [mut cbx, mut cby, mut cbw, mut cbh] = cb;
        // Grid が包含ブロックなら、置かれた領域が包含ブロックになり、静的位置もその領域の左上から
        let (mut sx, mut sy) = (it.x, it.y);
        let (mut gw, mut gh) = it.grid_size.map_or((0, 0), |g| (g.w, g.h));
        if let Some(g) = it.grid_size.filter(|g| g.host == host) {
            if let Some((l, r)) = g.x {
                let (l, r) = (l.map_or(cbx, snap), r.map_or(cbx + cbw, snap));
                (cbx, cbw, sx, gw) = (l, (r - l).max(0), l, (r - l).max(0));
            }
            if let Some((t, b)) = g.y {
                let (t, b) = (t.map_or(cby, snap), b.map_or(cby + cbh, snap));
                (cby, cbh, sy, gh) = (t, (b - t).max(0), t, (b - t).max(0));
            }
        }
        let ins = st.size.inset;
        let top = self.len(ins[0], cbh);
        let right = self.len(ins[1], cbw);
        let bottom = self.len(ins[2], cbh);
        let left = self.len(ins[3], cbw);
        // 両側の inset が決まった軸の、自分の揃え方（normal は、大きさが auto なら伸ばす）
        let outer = self.styles.get(host);
        let own = |a: Align, inline| match a {
            Align::Auto | Align::Normal | Align::Stretch => None,
            _ => Some(outer.map_or(a, |o| crate::turn::own_side(a, &o.text, &st.text, inline))),
        };
        let js = own(st.flex.justify_self, true).filter(|_| left.is_some() && right.is_some());
        let aself = own(st.flex.align_self, false).filter(|_| top.is_some() && bottom.is_some());
        let mut opt = BoxOpt::SHRINK;
        let mut cx = Ctx { x: cbx, w: cbw, y: cby, pending: Margin::ZERO, top_escape: false, h: cbh };
        if let (Some(l), Some(r)) = (left, right) {
            cx.x = cbx + l;
            opt.room.0 = (cbw - l - r).max(0);
            opt.auto_margin = true;
            if st.size.width == Len::Auto && js.is_none() && self.replaced_kind(it.node).is_none() {
                // 表は中身の幅のまま
                if !matches!(st.boxs.display, Display::Table | Display::InlineTable) {
                    let turned = self.axes_of(it.node, st).vertical() != self.styles.1.vertical();
                    let m = |i: usize| self.len(st.size.margin[i], cbw).unwrap_or(0);
                    opt.wmode = if turned { WMode::Fixed((opt.room.0 - m(1) - m(3)).max(0)) } else { WMode::Fill };
                }
            }
        } else if let Some(l) = left {
            cx.x = cbx + l;
            opt.room.0 = (cbw - l).max(0);
        } else if let Some(r) = right {
            opt.room.0 = (cbw - r).max(0);
        } else {
            cx.x = sx;
            // 静的位置から、行が進む側の端まで
            if it.grid_size.is_none() && it.flex_size.is_none() && it.lean.is_none() {
                opt.room.0 = if it.rtl { sx - cbx } else { cbx + cbw - sx }.clamp(0, cbw);
            }
        }
        if matches!(st.boxs.display, Display::Table | Display::InlineTable) {
            // 表は、負の inset でも、包含ブロックより広くはしない（Chrome などと同じ）
            opt.room.0 = opt.room.0.min(cbw);
        }
        if st.size.width == Len::Stretch && self.replaced_kind(it.node).is_none() {
            // stretch: inset と余白を除いた、包含ブロックいっぱい
            let m = self.len(st.size.margin[3], cbw).unwrap_or(0) + self.len(st.size.margin[1], cbw).unwrap_or(0);
            opt.wmode = WMode::Fixed((cbw - left.unwrap_or(0) - right.unwrap_or(0) - m).max(0));
        }
        if let (Some(t), Some(b)) = (top, bottom) {
            cx.y = cby + t;
            opt.room.1 = (cbh - t - b).max(0);
            // 幅と縦横比から高さが決まる箱は伸ばさない
            let shaped = st.size.width != Len::Auto && st.boxs.aspect_ratio.ratio.is_some_and(|r| r.0 > 0 && r.1 > 0);
            if st.size.height == Len::Auto && aself.is_none() && !shaped && self.replaced_kind(it.node).is_none() {
                let mt = self.len(st.size.margin[0], cbw).unwrap_or(0);
                let mb = self.len(st.size.margin[2], cbw).unwrap_or(0);
                opt.force_h = (cbh - t - b - mt - mb).max(0);
            }
        } else if let Some(t) = top {
            cx.y = cby + t;
            opt.room.1 = (cbh - t).max(0);
        } else if let Some(b) = bottom {
            opt.room.1 = (cbh - b).max(0);
        } else {
            cx.y = sy;
            if it.grid_size.is_none() && it.flex_size.is_none() && it.lean.is_none() {
                opt.room.1 = if it.up { sy - cby } else { cby + cbh - sy }.clamp(0, cbh);
            }
        }
        if st.size.height == Len::Stretch && self.replaced_kind(it.node).is_none() {
            let m = self.len(st.size.margin[0], cbw).unwrap_or(0) + self.len(st.size.margin[2], cbw).unwrap_or(0);
            opt.force_h = (cbh - top.unwrap_or(0) - bottom.unwrap_or(0) - m).max(0);
        }
        let from = self.mark();
        let out = self.layout_box(it.node, st, &cx, &opt);
        let mut dx = 0;
        let mut dy = 0;
        // 上の余白は、箱の位置に含まれている
        let mt = out.y - cx.y;
        let free = |(w, h): (i32, i32)| (w - out.ml - out.w - out.mr, h - mt - out.h - out.mb.value());
        let lean = match it.lean {
            Some(v) => {
                let (fx, fy) = free(v.size);
                Some((fx * v.x[(fx < 0) as usize] / 2, fy * v.y[(fy < 0) as usize] / 2))
            }
            // 両側が auto の軸だけ、親の内容領域を静的位置の基準にする。
            None => self.static_offset(&it, free((gw, gh)), free(it.flex_size.unwrap_or_default())),
        };
        if let Some((fx, fy)) = lean {
            if left.is_none() && right.is_none() {
                dx = fx;
            }
            if top.is_none() && bottom.is_none() {
                dy = fy;
            }
        }
        if let (Some(t), Some(b)) = (top, bottom) {
            // 10.6.4: 余りは auto の余白が受け取る
            let free = cbh - t - b - mt - out.h - out.mb.value();
            dy = match (st.size.margin[0] == Len::Auto, st.size.margin[2] == Len::Auto) {
                (true, true) => free / 2,
                (true, false) => free,
                (false, true) => 0,
                _ => aself.map_or(0, |a| Self::abs_offset(a, st, 4, free, [t, b], false)),
            };
        }
        if let (Some(l), Some(r)) = (left, right)
            && st.size.margin[3] != Len::Auto
            && st.size.margin[1] != Len::Auto
        {
            let free = cbw - l - r - out.ml - out.w - out.mr;
            let rtl = outer.is_some_and(|s| crate::turn::rtl(&s.text));
            dx = match js {
                Some(a) => Self::abs_offset(a, st, 32, free, [l, r], rtl),
                None if rtl => free,
                None => 0,
            };
        }
        if left.is_none() && right.is_none() && it.rtl {
            dx = -(out.ml + out.w + out.mr);
        }
        if top.is_none() && bottom.is_none() && it.up {
            dy = -(mt + out.h + out.mb.value());
        }
        if let (None, Some(r)) = (left, right) {
            dx = cbx + cbw - r - out.mr - out.w - out.x;
        }
        if let (None, Some(b)) = (top, bottom) {
            dy = cby + cbh - b - out.mb.value() - out.h - out.y;
        }
        if dx != 0 || dy != 0 {
            let to = self.mark();
            self.shift(from, to, snap(dx), snap(dy));
        }
        self.mute -= it.mute as u32;
    }
}
