// ブロックの中身を上から並べる。文字と行内の箱は行に詰め、ブロックの箱が来たら行を切って縦に積む
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::{Clear, Display, Float, ListStylePosition, ListStyleType, Position, Pseudo, Style, TextAlign, VerticalAlign, Visibility};
use engine::{NodeId, NodeKind, names};

use crate::block::Stack;
use crate::text::{can_break, transform};
use crate::*;

/// 幅の計算の端数で折り返さないための遊び（1/64 画素）
const SLACK: i32 = 16;

const TEXT: u8 = 0;
const SPACE: u8 = 1;
const ATOM: u8 = 2;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const GAP: u8 = 5; // 両端揃えで足した間
const ABS: u8 = 6; // 絶対配置の箱の静的位置。a は Lay::abs の番号

/// 行に並べるもの。TEXT / SPACE は a から b byte の文字、ATOM は atoms[a]、OPEN / CLOSE は decos[a]
#[derive(Clone, Copy)]
struct Seg {
    kind: u8,
    st: u32,
    a: u32,
    b: u32,
    w: i32,
}

/// 行内に置く箱（inline-block、画像など）。仮の位置 (0, 0) に並べてあり、行が決まったら動かす
#[derive(Clone, Copy)]
struct AtomBox {
    from: Mark,
    to: Mark,
    asc: i32,
    desc: i32,
    /// 行の上端（1）か下端（-1）に合わせる箱か。ほかは 0
    edge: i8,
    link: u32,
}

/// 行内の要素の背景と枠線
#[derive(Clone, Copy)]
struct IDeco {
    bw: [i32; 4],
    pad: [i32; 2],
    /// 左右の内側の余白
    pad_x: [i32; 2],
    asc: i32,
    desc: i32,
    ml: i32,
    mr: i32,
    /// 右側の幅（余白・枠線・内側の余白）
    right: i32,
    /// 背景や枠を描く要素（描かないなら NONE）
    node: u32,
    /// この箱の要素
    id: u32,
    /// 基準線を上げた量（vertical-align）
    shift: i32,
    /// position: relative のずれ。own はこの要素の分、rel は先祖の分を足したもの
    own: [i32; 2],
    rel: [i32; 2],
    /// 包含ブロックになるなら Lay::inline_cbs の番号（なければ NONE）
    cb: u32,
    /// 自分か先祖のうち、まとめて描く最も内側の箱（decos の番号。なければ NONE）
    group: u32,
    /// 入ったときの Lay::abs の数
    abs: u32,
}

/// 行の中で開いている、まとめて描くか、ずらす箱
struct Open {
    deco: u32,
    /// ずらすときの、始まりの位置
    from: Option<Mark>,
    /// まとめて描くときの、積み重ねの印・不透明度の印・背景の範囲
    group: Option<(u32, u32, usize, usize)>,
}

struct IEnt {
    node: NodeId,
    tst: u32,
    deco: u32,
    /// 包含ブロックになるなら、入ったときの abs の数
    abs_mark: u32,
    prev_link: u32,
    prev_deco: Deco,
    muted: bool,
}

/// 行を組み立てる途中の状態。segs の committed より前が行に入った分、後ろがまだ切れ目の来ていない語
// 並べ終えて、置く場所が決まっていない回り込み
struct Late {
    from: Mark,
    to: Mark,
    w: i32,
    h: i32,
    left: bool,
    clear: Clear,
}

pub(crate) struct Line {
    segs: Vec<Seg>,
    committed: usize,
    tsts: Vec<TextSt>,
    atoms: Vec<AtomBox>,
    decos: Vec<IDeco>,
    /// 開いている行内の箱（decos の番号、行内での左端、左の枠を描くか、開いた順）
    open: Vec<(u32, i32, bool, u32)>,
    nopen: u32,
    /// 1 行ぶんの背景と枠線（開いた順、decos の番号、左端、右端、左の枠、右の枠）
    frags: Vec<(u32, u32, i32, i32, bool, bool)>,
    istack: Vec<IEnt>,
    line_w: i32,
    word_w: i32,
    space_w: i32,
    has_space: bool,
    content: bool,
    /// ABS があるか
    has_abs: bool,
    /// 行を並べ始めたときの floats の数。これ以降に置いた回り込みは、この行の幅を縮めない
    fmark: usize,
    word_content: bool,
    last_space: bool,
    prev: char,
    col: u32,
    first: bool,
    avail: i32,
    xoff: i32,
    indent: i32,
    align: TextAlign,
    /// text-align-last（最後の行・強制改行の行の寄せ方。auto は None）
    align_last: Option<TextAlign>,
    /// text-justify: none
    no_justify: bool,
    tab_end: usize, // 行の最後の tab の次の seg の番号（tab 揃えが吸うので、その前では両端揃えで間を足さない）
    rtl: bool,
    /// 溜めた語に、前後の字と合わせて幅が決まる字があるか
    complex: bool,
    /// 右から左の字があるか
    bidi: bool,
    /// 折り返しで行を出しているか（両端揃えにする行）
    soft: bool,
    /// text-overflow の右端（0 は clip、1 は ellipsis、2 以上は文字列）
    tov: u32,
    /// この行に収まらず、行の下に置く回り込み
    late: Vec<Late>,
    /// 次に進むノード（兄弟をまとめて並べたとき）
    pub skip: Option<Option<NodeId>>,
    /// 詰めた約物の描き方（元の番号, 開き, 閉じ）
    trims: Vec<[u32; 3]>,
    /// 直前に確かめた折れ目が &shy; なら、その字の描き方（折ったら行末にハイフンを足す）
    shy: Option<u32>,
    /// 溜めた語の終わりの、ぶら下がる空白（white-space: pre-wrap）の幅。折るかどうかの幅には数えない
    hang: i32,
    /// 小さい大文字にした字の描き方（元の番号, 小さい字の番号）
    smalls: Vec<[u32; 2]>,
    /// 両端揃えを使うときだけ確保する作業領域（折り返しごとに再利用）
    justify_scratch: Option<Box<JustifyScratch>>,
}

#[derive(Default)]
struct JustifyScratch {
    gaps: Vec<(usize, u32)>,
    segs: Vec<Seg>,
}

impl Line {
    fn new() -> Line {
        Line {
            segs: Vec::new(),
            committed: 0,
            tsts: Vec::new(),
            atoms: Vec::new(),
            decos: Vec::new(),
            open: Vec::new(),
            nopen: 0,
            frags: Vec::new(),
            istack: Vec::new(),
            line_w: 0,
            word_w: 0,
            space_w: 0,
            has_space: false,
            content: false,
            has_abs: false,
            fmark: 0,
            word_content: false,
            last_space: true,
            prev: '\0',
            col: 0,
            first: true,
            avail: 0,
            xoff: 0,
            indent: 0,
            align: TextAlign::Start,
            align_last: None,
            no_justify: false,
            tab_end: 0,
            rtl: false,
            complex: false,
            bidi: false,
            soft: false,
            tov: 0,
            late: Vec::new(),
            skip: None,
            trims: Vec::new(),
            shy: None,
            hang: 0,
            smalls: Vec::new(),
            justify_scratch: None,
        }
    }

    fn reset(&mut self) {
        self.segs.clear();
        self.committed = 0;
        self.tsts.clear();
        self.atoms.clear();
        self.decos.clear();
        self.open.clear();
        self.nopen = 0;
        self.istack.clear();
        self.line_w = 0;
        self.word_w = 0;
        self.space_w = 0;
        self.has_space = false;
        self.content = false;
        self.has_abs = false;
        self.word_content = false;
        self.last_space = true;
        self.prev = '\0';
        self.col = 0;
        self.first = true;
        self.xoff = 0;
        self.tov = 0;
        self.skip = None;
        self.trims.clear();
        self.shy = None;
        self.hang = 0;
        self.smalls.clear();
        self.complex = false;
        self.bidi = false;
    }

    fn cur_st(&self) -> u32 {
        self.istack.last().map(|e| e.tst).unwrap_or(0)
    }
}

/// ブロックの中身を積んでいく状態。x と w は中身の範囲、y は次に置く位置
#[derive(Clone, Copy)]
pub(crate) struct Flow {
    pub x: i32,
    pub w: i32,
    pub y: i32,
    pub pending: Margin,
    /// 親の外へ出す上の余白
    pub esc_top: Margin,
    pub at_top: bool,
    pub collapse_top: bool,
    pub last_base: i32,
    /// 最初の行の基線（表のセルの基線）
    pub first_base: i32,
    /// この箱の中身の高さ（決まっていれば）。子の高さの割合の基準
    pub cb_h: i32,
    /// text-wrap: balance で、折り返す幅を縮める分
    pub inset: i32,
    /// 出した行の数
    pub lines: u32,
    /// 縮めた幅に入らない行がある
    pub over: bool,
    /// 行のほかに、ブロックか回り込みの箱がある
    pub mixed: bool,
    /// text-align の代わりに使う寄せ方（ルビ）
    pub align: Option<TextAlign>,
    /// ブロックの箱がある（高さがなくても）
    pub blocks: bool,
}

impl Flow {
    pub fn new(x: i32, w: i32, y: i32, collapse_top: bool) -> Flow {
        Flow { x, w, y, pending: Margin::ZERO, esc_top: Margin::ZERO, at_top: true, collapse_top, last_base: UNSET, first_base: UNSET, cb_h: UNSET, inset: 0, lines: 0, over: false, mixed: false, align: None, blocks: false }
    }
}

impl<'a> Lay<'a> {
    /// parent の子のうち first から stop の手前までを並べる。whole なら内側の印も入れる
    pub(crate) fn flow(
        &mut self,
        parent: NodeId,
        pst: Style<'a>,
        first: Option<NodeId>,
        stop: Option<NodeId>,
        fl: &mut Flow,
        whole: bool,
    ) {
        let mut ln = self.lines.pop().unwrap_or_else(|| Box::new(Line::new()));
        ln.reset();
        let brk_blk = self.brk.as_deref_mut().map(|b| b.enter_block());
        let cb_mark = self.inline_cbs.len();
        let strut = self.tst(pst, 0);
        ln.tsts.push(strut);
        ln.align = pst.text.text_align;
        ln.align_last = align_last(pst.text.text_align_last);
        ln.no_justify = pst.text.text_justify == engine::css::TextJustify::None;
        if fl.align.is_some() {
            (ln.align, ln.align_last, ln.no_justify) = (fl.align.unwrap_or(ln.align), fl.align, false);
        }
        ln.rtl = crate::turn::rtl(&pst.text);
        // スクロールする箱は、スクロール位置で省略の場所が変わるので、並べるときには入れない
        if matches!(pst.boxs.overflow_x, engine::css::Overflow::Hidden | engine::css::Overflow::Clip) {
            ln.tov = pst.boxs.text_overflow[1];
        }
        ln.indent = if fl.align.is_some() { 0 } else { self.len(pst.text.text_indent, fl.w).unwrap_or(0) };
        ln.avail = fl.w - ln.indent + SLACK;
        let doc = self.doc;
        if whole {
            if pst.boxs.display == Display::ListItem && pst.text.list_style_position == ListStylePosition::Inside {
                // 内側の印は、1 行目の先頭の文字として並べる
                let mst = self.styles.pseudo(parent, Pseudo::Marker);
                let own = mst.is_some_and(|m| !self.styles.content(m.boxs.content).is_empty());
                let mst = mst.unwrap_or(pst);
                if own || mst.text.list_style_type != ListStyleType::None || mst.text.list_style_string != 0 {
                    let mut s = alloc::string::String::new();
                    let ordinal = self.counters.ordinals.get(&(parent.index() as u32)).copied().unwrap_or(0);
                    self.marker_str(parent, mst, own, ordinal, &mut s);
                    let mut t = self.tst(mst, 0);
                    if !own && mst.text.list_style_string == 0 && matches!(mst.text.list_style_type, ListStyleType::DisclosureOpen | ListStyleType::DisclosureClosed) {
                        // 全角の三角を、小さくして字の中ほどに置く
                        t.font = self.font_scaled(t.font, 7, 10);
                        t.shift += t.size / 16;
                    }
                    ln.tsts.push(t);
                    let sti = (ln.tsts.len() - 1) as u32;
                    self.text(&mut ln, fl, &s, sti);
                }
            }
        }
        let mut n = first;
        loop {
            let Some(node) = n.filter(|&x| !(ln.istack.is_empty() && Some(x) == stop)) else {
                // 兄弟の終わり。行内の要素を 1 つ閉じる
                let Some(top) = ln.istack.pop() else { break };
                n = doc.flat_next_sibling(top.node);
                self.inline_leave(&mut ln, top);
                continue;
            };
            let enter = self.flow_node(&mut ln, fl, node);
            n = match ln.skip.take() {
                Some(next) => next,
                None if enter => doc.flat_first_child(node),
                None => doc.flat_next_sibling(node),
            };
        }
        self.break_line(&mut ln, fl);
        // 編集できる要素は、空でもカーソルを置く 1 行を持つ（どのブラウザも同じ）
        if whole && fl.lines == 0 && !fl.mixed && !fl.blocks && self.editing_host(parent) {
            self.newline(&mut ln, fl);
        }
        self.lines.push(ln);
        if self.inline_cbs.len() > cb_mark {
            self.inline_cb_flush(cb_mark, fl.x, fl.y);
        }
        if let (Some(b), Some(prev)) = (self.brk.as_deref_mut(), brk_blk) {
            b.blk = prev;
        }
    }

    /// contenteditable で編集できるようになった、いちばん外側の要素か
    fn editing_host(&self, node: NodeId) -> bool {
        let edits = |n: NodeId| self.doc.attr(n, names::CONTENTEDITABLE).filter(|v| ["", "true", "plaintext-only", "false"].iter().any(|k| v.eq_ignore_ascii_case(k))).map(|v| !v.eq_ignore_ascii_case("false"));
        let outer = || core::iter::successors(self.doc.parent(node), |&n| self.doc.parent(n)).filter(|&n| self.doc.kind(n) == NodeKind::Element).find_map(edits);
        edits(node) == Some(true) && outer() != Some(true)
    }

    /// text-wrap: balance。行の数を変えずに、折り返す幅をできるだけ縮めて並べる
    #[inline(never)]
    pub(crate) fn flow_balanced(&mut self, parent: NodeId, pst: Style<'a>, fl: &mut Flow) {
        const MAX_LINES: u32 = 6;
        let first = self.doc.flat_first_child(parent);
        let start = *fl;
        let snap = self.snapshot();
        self.flow(parent, pst, first, None, fl, true);
        if fl.mixed || fl.lines < 2 || fl.lines > MAX_LINES || self.clamp.is_some() || !self.may_redo() {
            self.release(snap);
            return;
        }
        let lines = fl.lines;
        // 縮める分を 1 画素の刻みで二分探索する
        let (mut lo, mut hi) = (0, px_of(fl.w));
        let mut last = 0;
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            self.rewind(&snap);
            *fl = Flow { inset: mid * 64, ..start };
            self.flow(parent, pst, first, None, fl, true);
            last = mid;
            if fl.lines <= lines && !fl.over { lo = mid } else { hi = mid - 1 }
        }
        if last != lo {
            self.rewind(&snap);
            *fl = Flow { inset: lo * 64, ..start };
            self.flow(parent, pst, first, None, fl, true);
        }
        self.release(snap);
    }

    /// cb_mark 以降の、位置指定した行内の要素の中にある絶対配置の箱を置く
    #[inline(never)]
    fn inline_cb_flush(&mut self, cb_mark: usize, x: i32, end: i32) {
        let mut cbs: Vec<InlineCb> = self.inline_cbs.drain(cb_mark..).collect();
        // 行を置き終えたので、静的位置が決まっている。外の箱の Mark より後ろにしかないので、抜いてよい
        let mut k = 0;
        while k < self.abs.len() {
            let i = self.abs[k].icb;
            if i != u32::MAX && i as usize >= cb_mark {
                let it = self.abs.remove(k);
                if let Some(r) = cbs.get_mut(i as usize - cb_mark) {
                    r.items.push(it);
                }
            } else {
                k += 1;
            }
        }
        // filter を掛けた要素の、絵の範囲を持つ印の (要素, 表示リストの番号)
        let mut groups: Vec<(u32, u32)> = Vec::new();
        if let Some(at) = cbs.iter().filter(|r| r.fixed && !r.items.is_empty()).map(|r| r.at as usize).min() {
            groups.extend(self.out.entries.iter().enumerate().skip(at + 1).filter(|(_, e)| matches!(e.item, Item::PushOpacity { .. })).filter_map(|(i, _)| match self.out.entries[i - 1].item {
                Item::Layer { node, .. } => Some((node, i as u32)),
                _ => None,
            }));
            groups.sort_unstable();
        }
        for r in cbs {
            if r.items.is_empty() {
                continue;
            }
            // 行の向きの始まりは最初の断片、終わりは最後の断片
            let cb = if r.first[0] == UNSET {
                // 前後の空の断片は、どちらも行の始まりにある
                [x, r.top, 0, (end - r.top).max(0)]
            } else {
                let (x0, x1) = if r.rtl { (r.last[0], r.first[2]) } else { (r.first[0], r.last[2]) };
                [x0, r.first[1], (x1 - x0).max(0), (r.last[3] - r.first[1]).max(0)]
            };
            let start = self.out.entries.len();
            for &it in &r.items {
                self.abs_box(it, cb, r.node);
            }
            if r.fixed {
                let id = r.node.index() as u32;
                let from = groups.partition_point(|g| g.0 < id);
                let to = groups.partition_point(|g| g.0 <= id);
                self.widen_group(r.node, &groups[from..to], start);
            }
        }
    }

    /// filter を掛けた行内の要素 node の絵の範囲（groups の番号の印）を、start から後ろに置いたものまで広げる
    fn widen_group(&mut self, node: NodeId, groups: &[(u32, u32)], start: usize) {
        let [x0, y0, x1, y1] = self.extent(start..self.out.entries.len(), [0.0; 3]);
        let Some(st) = self.styles.get(node).filter(|_| x0 < x1 && y0 < y1 && self.styles.1 == Axes::Down) else { return };
        let scale = self.scale as f32 / 64.0;
        let (_, grow) = crate::xform::filters(self.styles.filters(st.border.filter), st.text.color, scale, |l| self.len(l, 0).unwrap_or(0), &[], &mut Vec::new());
        let more = [x0 - grow[0], y0 - grow[1], x1 + grow[2], y1 + grow[3]];
        for &(_, i) in groups {
            let i = i as usize;
            let Item::PushOpacity { rect, alpha, transform } = self.out.entries[i].item else { continue };
            let Some(t) = self.out.transforms.get_mut(transform as usize) else { continue };
            let [x0, y0, x1, y1] = crate::incr::around([rect.x, rect.y, rect.x + rect.w, rect.y + rect.h], more);
            // 行内の要素は変換しないので、行列は範囲によらない
            t.bounds = [0, 0, x1 - x0, y1 - y0];
            self.out.entries[i] = Entry { top: y0, bottom: y1, item: Item::PushOpacity { rect: Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, alpha, transform } };
        }
    }

    /// position: relative のずれ（CSS Position 3 §3.2）。left と top が right と bottom に勝つ
    pub(crate) fn relative_offset(&self, st: Style<'a>, cbw: i32, cbh: i32) -> [i32; 2] {
        let ins = st.size.inset;
        let h = if cbh == UNSET { None } else { Some(cbh) };
        let v = |l: Len, base: Option<i32>| match (l, base) {
            (Len::Px(_), _) => self.len(l, 0),
            (_, Some(b)) => self.len(l, b),
            _ => None,
        };
        let rtl = crate::turn::rtl(&st.text);
        let dx = match (v(ins[3], Some(cbw)), v(ins[1], Some(cbw))) {
            (Some(l), Some(r)) => if rtl { -r } else { l },
            (Some(l), None) => l,
            (None, Some(r)) => -r,
            (None, None) => 0,
        };
        let dy = match (v(ins[0], h), v(ins[2], h)) {
            (Some(t), _) => t,
            (None, Some(b)) => -b,
            (None, None) => 0,
        };
        [dx, dy]
    }

    // ノードを 1 つ並べる。子へ進むなら true
    fn flow_node(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId) -> bool {
        let doc = self.doc;
        let out_of_flow = |st: Style<'a>| matches!(st.boxs.position, Position::Absolute | Position::Fixed);
        if self.clamp.as_deref().is_some_and(|c| c.done)
            && !(doc.kind(node) == NodeKind::Element && self.styles.get(node).is_some_and(|st| out_of_flow(st) && st.boxs.display != Display::None))
        {
            // line-clamp の切る位置のあと。見える中身があったことだけ覚えて、並べない
            let seen = self.has_content(node);
            if seen && let Some(c) = self.clamp.as_deref_mut() {
                c.more = true;
            }
            return false;
        }
        if let Some(r) = ln.istack.last().and_then(|e| self.ruby_at(e.node, node)) {
            let wrap = ln.tsts[ln.cur_st() as usize].flags & F_WRAP != 0;
            self.ruby(ln, fl, r, wrap);
            return false;
        }
        match doc.kind(node) {
            NodeKind::Text => {
                let sti = ln.cur_st();
                if ln.tsts[sti as usize].combine != 0 {
                    if let Some(run) = self.text_run(node) {
                        self.combined(ln, fl, &run, sti);
                        self.src = (NONE, 0);
                    }
                    return false;
                }
                self.src = doc.source(node).map_or((NONE, 0), |(n, at)| (n.index() as u32, at));
                self.text(ln, fl, doc.text(node), sti);
                self.src = (NONE, 0);
                return false;
            }
            NodeKind::Element => {}
            _ => return false,
        }
        let Some(st) = self.styles.get(node) else { return false };
        let d = st.boxs.display;
        if d == Display::None || self.is_legend(node) {
            return false;
        }
        let wrap = ln.tsts[ln.cur_st() as usize].flags & F_WRAP != 0;
        if doc.is_html(node, names::BR) {
            self.trim_space(ln);
            self.commit(ln, fl, wrap);
            self.newline(ln, fl);
            if st.boxs.clear != Clear::None {
                // <br clear> は、次の行を回り込みの下へ送る
                let cy = self.clear_y(st.boxs.clear);
                if cy > fl.y + fl.pending.value() {
                    fl.y = cy;
                    fl.pending = Margin::ZERO;
                }
            }
            return false;
        }
        if doc.is_html(node, names::WBR) {
            self.commit(ln, fl, wrap);
            return false;
        }
        if matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
            let y = fl.y + fl.pending.value();
            if st.boxs.was_inline || !ln.segs.is_empty() || ln.content {
                // 行が決まったら、行の中の位置にする
                ln.segs.push(Seg { kind: ABS, st: ln.cur_st(), a: self.abs.len() as u32, b: st.boxs.was_inline as u32, w: 0 });
                ln.has_abs = true;
            }
            let x = fl.x + if ln.rtl { fl.w } else { 0 };
            self.abs.push(AbsItem { node, x, y, grid_size: None, flex_size: None, lean: None, fixed: st.boxs.position == Position::Fixed, mute: self.mute != 0, top: self.doc.top_layer(node).map_or(0, |i| i as u32 + 1), rtl: ln.rtl, up: false, icb: u32::MAX });
            return false;
        }
        let repl = self.replaced_kind(node);
        if let Some(k) = repl {
            // 大きさの分からない画像は、代わりの文字だけ
            if let Some(alt) = self.replaced_as_text(node, st, k) {
                self.image_size_needed(self.img_src(node), fl.y + fl.pending.value(), 64);
                if d.is_inline() && st.boxs.float == Float::None {
                    self.inline_enter(ln, fl, node, st);
                    let sti = ln.cur_st();
                    self.text(ln, fl, alt, sti);
                    return true;
                }
                let prev = self.cur_link;
                let mut t = self.tst(st, 0);
                t.flags |= ln.tsts[ln.cur_st() as usize].flags & F_MUTE;
                self.cur_link = prev;
                ln.tsts.push(t);
                let sti = (ln.tsts.len() - 1) as u32;
                self.text(ln, fl, alt, sti);
                return false;
            }
        }
        if st.boxs.float != Float::None {
            if !wrap && ln.tsts[0].flags & F_WRAP == 0 {
                // 折り返さない行では、手前の文字はもう行に入っている。回り込みの影響を受けない
                self.commit(ln, fl, wrap);
            }
            self.float_child(ln, fl, node, st);
            return false;
        }
        if repl.is_none() {
            if d == Display::Contents {
                let mut t = self.tst(st, 0);
                t.flags |= ln.tsts[ln.cur_st() as usize].flags & F_MUTE;
                ln.tsts.push(t);
                ln.istack.push(IEnt {
                    node,
                    tst: (ln.tsts.len() - 1) as u32,
                    deco: NONE,
                    abs_mark: 0,
                    prev_link: self.cur_link,
                    prev_deco: self.cur_deco,
                    muted: false,
                });
                return true;
            }
            if d.is_inline() {
                self.inline_enter(ln, fl, node, st);
                return true;
            }
        }
        if repl.is_none() && is_table_part(d) {
            self.table_part(ln, fl, node, st);
        } else if d.is_inline() || d.is_inline_level_box()
        {
            self.atomic(ln, fl, node, st, wrap);
        } else {
            self.block_child(ln, fl, node, st);
        }
        false
    }

    /// node（と中）に、行や箱になる見える中身があるか（空の行内の要素や空白だけは、ない）
    fn has_content(&self, node: NodeId) -> bool {
        let doc = self.doc;
        match doc.kind(node) {
            NodeKind::Text => doc.text(node).bytes().any(|b| !b.is_ascii_whitespace()),
            NodeKind::Element => match self.styles.get(node) {
                Some(st) if st.boxs.display.is_inline() || st.boxs.display == Display::Contents => {
                    doc.flat_children(node).any(|c| self.has_content(c))
                }
                Some(st) => st.boxs.display != Display::None,
                None => false,
            },
            _ => false,
        }
    }

    /// 表の外に置かれたセルや行の並びの終わり（続く兄弟のうち、表の部品と空白だけの間）
    pub(crate) fn table_stop(&self, node: NodeId) -> Option<NodeId> {
        let doc = self.doc;
        let mut stop = doc.flat_next_sibling(node);
        while let Some(n) = stop {
            let more = match doc.kind(n) {
                NodeKind::Element => self.styles.get(n).is_some_and(|s| is_table_part(s.boxs.display)),
                NodeKind::Text => doc.text(n).bytes().all(|b| b.is_ascii_whitespace()),
                _ => true,
            };
            if !more {
                break;
            }
            stop = doc.flat_next_sibling(n);
        }
        stop
    }

    // 表の外に置かれたセルや行。続く兄弟とまとめて、1 つの表として並べる
    #[inline(never)]
    fn table_part(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>) {
        // 親が行内の要素なら、無名の表は inline-table
        let inline = !ln.istack.is_empty();
        if !inline {
            self.break_line(ln, fl);
        }
        let stop = self.table_stop(node);
        if inline {
            let wrap = ln.tsts[ln.cur_st() as usize].flags & F_WRAP != 0;
            self.commit(ln, fl, wrap);
            let part = self.part_begin(true);
            let from = self.mark();
            let (w, h, base) = self.table_run(st, node, stop, 0, 0, fl.w);
            self.mark_end(part);
            let to = self.mark();
            self.atom_place(ln, fl, VerticalAlign::Baseline, from, to, w, h, if base != UNSET { base } else { h }, wrap);
            ln.skip = Some(stop);
            return;
        }
        fl.y += fl.pending.value();
        fl.pending = Margin::ZERO;
        fl.at_top = false;
        let (x, w) = self.bounds(fl.x, fl.w, fl.y);
        let y = snap(fl.y);
        let (_, h, _) = self.table_run(st, node, stop, x, y, w);
        fl.y = cl(y.saturating_add(h));
        ln.skip = Some(stop);
    }

    fn block_child(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>) {
        self.break_line(ln, fl);
        let around = self.around_begin(ln, (fl.x, fl.y));
        let from = self.mark();
        self.block_in(ln, fl, node, st);
        self.around_end(around);
        // position: relative の行内の要素の中なら、一緒にずれる
        let rel = ln.istack.iter().rev().find(|e| e.deco != NONE).map_or([0; 2], |e| ln.decos[e.deco as usize].rel);
        if rel != [0; 2] {
            let to = self.mark();
            self.shift(from, to, snap(rel[0]), snap(rel[1]));
        }
    }

    /// 行内の箱とブロックは、行とは別に並べる。まとめて描く行内の要素の中なら、それぞれを同じように囲む
    fn around_begin(&mut self, ln: &Line, at: (i32, i32)) -> Vec<(u32, u32, IDeco)> {
        let mut v = Vec::new();
        for e in ln.istack.iter().filter(|e| e.deco != NONE && ln.decos[e.deco as usize].group == e.deco) {
            let (mark, fade) = self.group_begin(e.node, at);
            v.push((mark, fade, ln.decos[e.deco as usize]));
        }
        v
    }

    fn around_end(&mut self, v: Vec<(u32, u32, IDeco)>) {
        for (mark, fade, d) in v.into_iter().rev() {
            self.group_end(&d, mark, fade);
        }
    }

    // 行内の要素の、積み重ねでの扱い。変換と contain は効かない
    fn inline_stack(st: Style<'a>) -> Stack {
        let b = st.boxs;
        let fade = b.opacity < engine::css::ONE || st.border.filter != 0 || b.isolation == engine::css::Isolation::Isolate || b.mix_blend_mode != engine::css::Blend::Normal || st.border.clip_path != 0 || st.border.mask_image != 0;
        match (b.position, b.z_index) {
            (Position::Static, _) if !fade => Stack::Flow,
            (Position::Static, _) => Stack::Ctx(0),
            (_, Some(z)) => Stack::Ctx(z.min(TOP - 1)),
            (Position::Sticky, None) => Stack::Ctx(0),
            (_, None) if fade => Stack::Ctx(0),
            (_, None) => Stack::Pos,
        }
    }

    // まとめて描く行内の要素を始める。積み重ねの印と、不透明度の印（なければ NONE）を返す
    fn group_begin(&mut self, node: NodeId, (x, y): (i32, i32)) -> (u32, u32) {
        let Some(st) = self.styles.get(node) else { return (NONE, NONE) };
        let id = node.index() as u32;
        let mark = match Self::inline_stack(st) {
            Stack::Ctx(z) => self.stack_begin(Item::Layer { len: 0, z, node: id, late: Self::late(st) }),
            _ => self.stack_begin(Item::Pos { len: 0, node: id, late: Self::late(st) }),
        };
        let mut fade = NONE;
        if self.mute == 0 && st.boxs.opacity != 0 && (Self::blended(st) || self.blends && matches!(Self::inline_stack(st), Stack::Ctx(_))) {
            fade = self.out.entries.len() as u32;
            self.out.entries.push(Entry { top: 0, bottom: 0, item: Item::PushOpacity { rect: Rect { x: px_of(x), y: px_of(y), w: 0, h: 0 }, alpha: 0, transform: NONE } });
        }
        (mark, fade)
    }

    fn group_end(&mut self, d: &IDeco, mark: u32, fade: u32) {
        if fade != NONE && let Some(st) = self.styles.get(NodeId::from_index(d.id as usize)) {
            let at = fade as usize;
            let [x0, _, x1, _] = self.extent(at + 1..self.out.entries.len(), [0.0; 3]);
            if x0 < x1 || self.abs.len() > d.abs as usize {
                self.regrouped(at, |s, _| {
                    let Item::PushOpacity { rect, .. } = s.out.entries[at].item else { return };
                    s.fade_end(at, NodeId::from_index(d.id as usize), st, (rect.x, rect.y), None, None);
                });
            } else {
                // 何も描かなかった
                self.out.entries[at].item = Item::Body;
            }
        }
        self.mark_end(mark);
    }

    fn block_in(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>) {
        let mut opt = BoxOpt::BLOCK;
        if self.doc.is_html(node, names::BUTTON) || self.listbox(node).is_some() {
            // ボタンと一覧で出す select の width: auto は、中身に合わせる（HTML 15.5.2）
            opt.wmode = WMode::Shrink;
        }
        if st.boxs.display == Display::ListItem {
            opt.ordinal = self.counters.ordinals.get(&(node.index() as u32)).copied().unwrap_or(0);
        }
        let mut cleared = None;
        if st.boxs.clear != Clear::None {
            // 上の余白を含めた位置が回り込みの下端より上なら、クリアランスで下端に合わせる（余白は使わない）
            let own = self.len(st.size.margin[0], fl.w).unwrap_or(0);
            // 上の余白が親の外へ出るとき、親と一緒に動く回り込みは余白を除いた位置で比べる
            let esc = fl.at_top && fl.collapse_top;
            let split = if esc { self.esc_fmark } else { 0 };
            let (cy_in, cy_out) = (self.clear_y_in(st.boxs.clear, split, usize::MAX), self.clear_y_in(st.boxs.clear, 0, split));
            let mut m = if esc { fl.esc_top } else { fl.pending };
            m.merge(Margin::of(own));
            let hyp = fl.y + m.value();
            let hyp_in = if esc { fl.y } else { hyp };
            let mut cy = UNSET;
            if cy_in > hyp_in {
                cy = cy_in;
            }
            if cy_out > hyp {
                cy = cy.max(cy_out);
            }
            if cy != UNSET {
                // 子の上の余白が相殺で出てくる箱は、それを含めた位置でもう一度確かめる
                let s = self.snapshot();
                let tcx = Ctx { x: fl.x, w: fl.w, y: fl.y, pending: Margin::ZERO, top_escape: true, h: fl.cb_h };
                let t = self.layout_box(node, st, &tcx, &opt);
                self.rewind(&s);
                self.release(s);
                let mut m2 = if esc { fl.esc_top } else { fl.pending };
                m2.merge(t.mt);
                let hyp2 = fl.y + m2.value();
                let hyp_in2 = if esc { fl.y } else { hyp2 };
                if cy_in <= hyp_in2 && cy_out <= hyp2 {
                    cy = UNSET;
                }
            }
            if cy != UNSET {
                fl.y = cy;
                fl.pending = Margin::ZERO;
                fl.at_top = false;
                // 子の余白が相殺で出てくる分は、そのまま使う
                if own != 0 {
                    cleared = Some(cy);
                }
            }
        }
        // <center> や align は、子の箱も寄せる
        opt.center = match ln.align {
            TextAlign::WebkitCenter => 1,
            TextAlign::WebkitRight => 2,
            _ => 0,
        };
        if let Some(v) = self.block_justify(node, st) {
            opt.center = v;
            if opt.wmode == WMode::Fill {
                opt.wmode = WMode::Shrink;
            }
        }
        let mut top_escape = fl.at_top && fl.collapse_top;
        let mut cx =
            Ctx { x: fl.x, w: fl.w, y: fl.y, pending: if top_escape { Margin::ZERO } else { fl.pending }, top_escape, h: fl.cb_h };
        let avoid = self.floats.len() > self.float_base && self.makes_bfc(node, st);
        let snap0 = if avoid { Some(self.snapshot()) } else { None };
        if avoid {
            // 回り込みの横に収める
            let (bx, bw) = self.bounds(fl.x, fl.w, fl.y + fl.pending.value());
            cx.x = bx;
            cx.w = bw;
        }
        let mut out = self.layout_box(node, st, &cx, &opt);
        if let Some(s) = snap0 {
            // 高さの範囲で回り込みを避ける。幅が auto なら狭めて並べ直し、入らなければ回り込みの下へ
            // （下へ動かすときは、クリアランスと同じく上の余白を使わない）
            let mut cur = cx;
            let mut moved = None;
            let mut shrunk = false;
            for _ in 0..16 {
                let y1 = out.y + out.h;
                // 上の余白が親の外へ出るときは、出た後の位置も見る
                let (est, split) = if top_escape {
                    let mut m = fl.esc_top;
                    m.merge(out.mt);
                    (m.value(), self.esc_fmark)
                } else {
                    (0, 0)
                };
                let (bx, bw) = self.bounds_range(fl.x, fl.w, out.y, y1, est, split, usize::MAX);
                // 終わり側の正の余白は、回り込みに重ならないので数えない
                if out.ml + out.w + out.mr.min(0) <= bw || bw >= fl.w {
                    break;
                }
                self.rewind(&s);
                if !shrunk && bw > 0 && (bx != cur.x || bw != cur.w) {
                    shrunk = true;
                    cur.x = bx;
                    cur.w = bw;
                } else {
                    let Some(b) = self.next_float_bottom_range(out.y, y1, if top_escape { self.esc_fmark } else { 0 }, usize::MAX) else {
                        // 動かせない。置き直して終わる
                        out = self.layout_box(node, st, &cur, &opt);
                        break;
                    };
                    let (bx, bw) = self.bounds(fl.x, fl.w, b);
                    cur = Ctx { x: bx, w: bw, y: b, pending: Margin::ZERO, top_escape: false, h: fl.cb_h };
                    moved = Some(b);
                    top_escape = false;
                    shrunk = false;
                }
                let from2 = self.mark();
                out = self.layout_box(node, st, &cur, &opt);
                if let Some(b) = moved {
                    let to2 = self.mark();
                    self.shift(from2, to2, 0, b - out.y);
                    out.y = b;
                }
            }
            self.release(s);
        }
        fl.mixed |= out.h != 0;
        fl.blocks = true;
        // 行内の要素の中のブロックは、その要素の箱にもなる
        for e in ln.istack.iter().filter(|e| e.deco != NONE) {
            self.link_rects.push((INLINE | e.node.index() as u32, Self::exact_rect(out.x, out.y, out.w, out.h)));
        }
        if let Some(cy) = cleared
            && !out.empty
            && out.y != cy
        {
            // クリアランスで置いた箱は、上の余白を使わず回り込みの下端に付ける
            let to = self.mark();
            self.shift(out.from, to, 0, cy - out.y);
            out.y = cy;
        }
        if top_escape {
            fl.esc_top.merge(out.mt);
            if out.empty {
                fl.esc_top.merge(out.mb);
                return;
            }
        }
        fl.at_top = false;
        fl.y = cl(out.y.saturating_add(out.h));
        fl.pending = out.mb;
        if out.baseline != UNSET {
            fl.last_base = out.y + out.baseline;
            if fl.first_base == UNSET {
                fl.first_base = fl.last_base;
            }
        }
    }

    #[inline(never)]
    fn float_child(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>) {
        fl.mixed = true;
        let part = self.part_begin(false);
        let from = self.mark();
        let around = self.around_begin(ln, (0, 0));
        let cx = Ctx { x: 0, w: fl.w, y: 0, pending: Margin::ZERO, top_escape: false, h: fl.cb_h };
        let out = self.layout_box(node, st, &cx, &BoxOpt::SHRINK);
        self.around_end(around);
        self.mark_end(part);
        let to = self.mark();
        let ow = out.ml + out.w + out.mr;
        let oh = out.y + out.h + out.mb.value();
        let late = Late { from, to, w: ow, h: oh, left: st.boxs.float == Float::Left, clear: st.boxs.clear };
        let used = ln.line_w + if ln.word_w > 0 { ln.space_w + ln.word_w } else { 0 };
        let (_, room) = self.bounds_raw(fl.x, fl.w, fl.y + fl.pending.value());
        if !ln.late.is_empty() || (used > 0 && used + ow > room - if ln.first { ln.indent } else { 0 } + SLACK) {
            ln.late.push(late);
            return;
        }
        self.place_float(ln, fl, late);
    }

    fn place_float(&mut self, ln: &mut Line, fl: &Flow, Late { from, to, w: ow, h: oh, left, clear }: Late) {
        let mut y = fl.y + fl.pending.value();
        if clear != Clear::None {
            y = y.max(self.clear_y(clear));
        }
        if let Some(last) = self.floats.get(self.float_base..).and_then(|f| f.last()) {
            y = y.max(last.y0);
        }
        let mut tries = 0;
        let x = loop {
            let (bx, bw) = self.bounds_raw(fl.x, fl.w, y);
            tries += 1;
            // 割合の幅を 1/64 画素に丸めた分のはみ出しは見逃す
            if ow <= bw + 4 || bw >= fl.w || tries > 64 {
                break if left { bx } else { bx + bw - ow };
            }
            match self.next_float_bottom(y) {
                Some(b) => y = b,
                None => break if left { bx } else { bx + bw - ow },
            }
        };
        // 画素にそろえるのは描く位置だけ。隣の回り込みが入るかは、そろえる前の幅で決まる
        let y = snap(y);
        self.shift(from, to, snap(x), y);
        if oh > 0 {
            // 幅が 0 や負の回り込みも、下の回り込みや clear の基準になる
            self.floats.push(FloatBox { x0: x, x1: x + ow.max(0), y0: y, y1: y + oh, left });
        }
        if ln.content {
            // 行の途中なら、残りの幅を狭める
            let (bx, bw) = self.bounds(fl.x, fl.w, fl.y + fl.pending.value());
            ln.xoff = bx - fl.x;
            ln.avail = bw - if ln.first { ln.indent } else { 0 } + SLACK;
        }
    }

    /// bounds と同じだが、回り込みが外側の箱からはみ出していても、その端を使う（float を置くとき用）
    fn bounds_raw(&self, x: i32, w: i32, y: i32) -> (i32, i32) {
        let (mut l, mut r) = (x, x + w);
        for f in self.floats.get(self.float_base..).unwrap_or(&[]) {
            if f.x1 > f.x0 && f.y0 <= y && y < f.y1 {
                if f.left {
                    l = l.max(f.x1);
                } else {
                    r = r.min(f.x0);
                }
            }
        }
        (l, r - l)
    }

    /// 回り込みを避けた、高さ y での横の範囲
    pub(crate) fn bounds(&self, x: i32, w: i32, y: i32) -> (i32, i32) {
        let (mut l, mut r) = (x, x + w);
        for f in self.floats.get(self.float_base..).unwrap_or(&[]) {
            if f.x1 > f.x0 && f.y0 <= y && y < f.y1 {
                if f.left {
                    l = l.max(f.x1.min(r));
                } else {
                    r = r.min(f.x0.max(l));
                }
            }
        }
        (l, (r - l).max(0))
    }

    /// 高さ y0 から y1 までのどこかで回り込みを避けた、横の範囲。
    /// split より前の回り込みは、親の外にあって動かないので、余白 est が決まった後の位置で見る
    fn bounds_range(&self, x: i32, w: i32, y0: i32, y1: i32, est: i32, split: usize, upto: usize) -> (i32, i32) {
        let (mut l, mut r) = (x, x + w);
        let base = self.float_base;
        for (i, f) in self.floats.iter().enumerate().skip(base).take_while(|(i, _)| *i < upto) {
            let d = if i < split { est } else { 0 };
            let (a, b) = (y0 + d, y1 + d);
            if f.x1 > f.x0 && f.y0 < b.max(a + 1) && snap(f.y1) > a {
                if f.left {
                    l = l.max(f.x1.min(r));
                } else {
                    r = r.min(f.x0.max(l));
                }
            }
        }
        (l, (r - l).max(0))
    }

    /// 親と一緒に動く回り込み（split 以降）の下端のうち、y0 から y1 に重なる一番上のもの
    fn next_float_bottom_range(&self, y0: i32, y1: i32, split: usize, upto: usize) -> Option<i32> {
        let from = self.float_base.max(split);
        let fl = self.floats.get(from..upto.min(self.floats.len()).max(from)).unwrap_or(&[]);
        fl.iter().filter(|f| f.x1 > f.x0 && f.y0 < y1.max(y0 + 1) && snap(f.y1) > y0).map(|f| f.y1).min()
    }

    fn next_float_bottom(&self, y: i32) -> Option<i32> {
        self.floats.get(self.float_base..).unwrap_or(&[]).iter().filter(|f| f.x1 > f.x0 && f.y0 <= y && y < f.y1).map(|f| f.y1).min()
    }

    pub(crate) fn clear_y(&self, c: Clear) -> i32 {
        self.clear_y_in(c, 0, usize::MAX)
    }

    /// floats の番号が from 以上 to 未満の回り込みの下端のうち、c が避けるもの
    fn clear_y_in(&self, c: Clear, from: usize, to: usize) -> i32 {
        let mut y = UNSET;
        let base = self.float_base;
        for f in self.floats.iter().enumerate().skip(base.max(from)).take_while(|(i, _)| *i < to).map(|(_, f)| f) {
            if c == Clear::Both || (c == Clear::Left) == f.left {
                y = y.max(f.y1);
            }
        }
        y
    }

    #[inline(never)]
    fn inline_enter(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>) {
        let doc = self.doc;
        let prev_link = self.cur_link;
        let prev_deco = self.cur_deco;
        if doc.is_html(node, names::A) {
            if doc.attr(node, names::HREF).is_some() {
                self.cur_link = self.new_link(node);
            }
        } else if doc.is_html(node, names::BUTTON) && doc.attr(node, names::DISABLED).is_none() && self.mute == 0 {
            // ボタンも、リンクと同じように選べる（href は空）
            self.cur_link = self.new_link(node);
        }
        if st.boxs.text_decoration_line != 0 {
            self.cur_deco = self.deco_of(st);
        }
        let muted = st.boxs.opacity == 0;
        if muted {
            self.mute += 1;
        }
        let outer = ln.tsts[ln.cur_st() as usize];
        let up = outer.shift;
        let hide = muted || ln.istack.iter().any(|e| e.muted);
        let mut t = self.tst(st, up);
        // 親の字と、この箱の行の高さの範囲をそろえる
        let above = t.asc + (t.lh - t.asc - t.desc) / 2;
        t.shift += match st.boxs.vertical_align {
            VerticalAlign::Middle => self.half_x(&outer) + t.lh / 2 - above,
            VerticalAlign::TextTop => outer.asc - above,
            VerticalAlign::TextBottom => t.lh - above - outer.desc,
            _ => 0,
        };
        if hide {
            t.flags |= F_MUTE;
        }
        ln.tsts.push(t);
        let tst = (ln.tsts.len() - 1) as u32;
        let mut group = ln.istack.iter().rev().find(|e| e.deco != NONE).map_or(NONE, |e| ln.decos[e.deco as usize].group);
        if Self::inline_stack(st) != Stack::Flow {
            group = ln.decos.len() as u32;
        }
        // 背景・枠線・左右の余白があれば、行内の箱として印を置く
        let b = st.border;
        let sz = st.size;
        let deco;
        let positioned = st.boxs.position != Position::Static;
        // filter は、行内の要素でも、中の fixed と absolute の包含ブロックを作る
        let filtered = b.filter != 0 || b.backdrop_filter != 0;
        let plain = !positioned
            && !filtered
            && b.background_color.0 & 0xFF == 0
            && b.background_image == 0
            && b.box_shadow == 0
            && b.outline_style == engine::css::OutlineStyle::None
            && !self.color_clipped(st)
            && b.width == [0; 4]
            && sz.padding[1] == Len::ZERO
            && sz.padding[3] == Len::ZERO
            && sz.margin[1] == Len::ZERO
            && sz.margin[3] == Len::ZERO;
        if plain {
            ln.decos.push(IDeco {
                bw: [0; 4],
                pad: [0; 2],
                pad_x: [0; 2],
                asc: t.asc,
                desc: t.desc,
                ml: 0,
                mr: 0,
                right: 0,
                node: NONE,
                id: node.index() as u32,
                shift: t.shift,
                own: [0; 2],
                rel: ln.istack.iter().rev().find(|e| e.deco != NONE).map_or([0; 2], |e| ln.decos[e.deco as usize].rel),
                cb: NONE,
                group,
                abs: self.abs.len() as u32,
            });
            deco = (ln.decos.len() - 1) as u32;
            ln.segs.push(Seg { kind: OPEN, st: tst, a: deco, b: 0, w: 0 });
        } else {
            let show = st.text.visibility == Visibility::Visible && !hide;
            let pad = |s: &Self, i: usize| s.len(sz.padding[i], fl.w).unwrap_or(0).max(0);
            let bw = [self.px(b.width[0]), self.px(b.width[1]), self.px(b.width[2]), self.px(b.width[3])];
            let d = IDeco {
                bw,
                pad: [pad(self, 0), pad(self, 2)],
                pad_x: [pad(self, 3), pad(self, 1)],
                asc: t.asc,
                desc: t.desc,
                ml: self.len(sz.margin[3], fl.w).unwrap_or(0),
                mr: self.len(sz.margin[1], fl.w).unwrap_or(0),
                right: 0,
                node: if show { node.index() as u32 } else { NONE },
                id: node.index() as u32,
                shift: t.shift,
                own: [0; 2],
                rel: [0; 2],
                cb: NONE,
                group,
                abs: self.abs.len() as u32,
            };
            let left = d.ml + bw[3] + pad(self, 3);
            let mut d = IDeco { right: d.mr + bw[1] + pad(self, 1), ..d };
            let outer = ln.istack.iter().rev().find(|e| e.deco != NONE).map_or([0; 2], |e| ln.decos[e.deco as usize].rel);
            if st.boxs.position == Position::Relative {
                d.own = self.relative_offset(st, fl.w, fl.cb_h);
            }
            d.rel = [outer[0] + d.own[0], outer[1] + d.own[1]];
            if positioned || filtered {
                d.cb = self.inline_cbs.len() as u32;
                self.inline_cbs.push(InlineCb { node, fixed: filtered, at: self.out.entries.len() as u32, items: Vec::new(), first: [UNSET; 4], last: [UNSET; 4], top: fl.y + fl.pending.value(), rtl: crate::turn::rtl(&st.text) });
            }
            ln.decos.push(d);
            deco = (ln.decos.len() - 1) as u32;
            ln.segs.push(Seg { kind: OPEN, st: tst, a: deco, b: 0, w: left });
            ln.word_w += left;
            if left != 0 {
                ln.word_content = true;
            }
        }
        let abs_mark = self.abs.len() as u32;
        ln.istack.push(IEnt { node, tst, deco, abs_mark, prev_link, prev_deco, muted });
    }

    fn inline_leave(&mut self, ln: &mut Line, e: IEnt) {
        if e.deco != NONE {
            // 中の絶対配置の箱（fixed は除く）は、この要素の断片が決まってから置く
            if let Some(cb) = ln.decos.get(e.deco as usize).map(|d| d.cb).filter(|&c| c != NONE) {
                let fixed = self.inline_cbs.get(cb as usize).is_some_and(|c| c.fixed);
                for a in self.abs.iter_mut().skip(e.abs_mark as usize) {
                    if (fixed || !a.fixed) && a.top == 0 && a.icb == u32::MAX {
                        a.icb = cb;
                    }
                }
            }
            let w = ln.decos.get(e.deco as usize).map(|d| d.right).unwrap_or(0);
            ln.segs.push(Seg { kind: CLOSE, st: e.tst, a: e.deco, b: 0, w });
            ln.word_w += w;
            if w != 0 {
                ln.word_content = true;
            }
        }
        self.cur_link = e.prev_link;
        self.cur_deco = e.prev_deco;
        if e.muted {
            self.mute -= 1;
        }
    }

    // 行内に置く箱
    #[inline(never)]
    fn atomic(&mut self, ln: &mut Line, fl: &mut Flow, node: NodeId, st: Style<'a>, wrap: bool) {
        self.commit(ln, fl, wrap);
        let part = self.part_begin(true);
        let from = self.mark();
        let around = self.around_begin(ln, (0, 0));
        let cx = Ctx { x: 0, w: fl.w, y: 0, pending: Margin::ZERO, top_escape: false, h: fl.cb_h };
        let out = self.layout_box(node, st, &cx, &BoxOpt::SHRINK);
        self.around_end(around);
        self.mark_end(part);
        let to = self.mark();
        let w = out.ml + out.w + out.mr;
        let h = (out.y + out.h + out.mb.value()).max(0);
        let base = match out.baseline {
            // 縦書きの字の基準線は、字の真ん中にある
            UNSET if self.central(ln.tsts[0].font) => h / 2,
            UNSET => h,
            v if self.flipped() => h - out.y - v,
            v => out.y + v,
        };
        self.atom_place(ln, fl, st.boxs.vertical_align, from, to, w, h, base, wrap);
    }

    // x-height の半分
    fn half_x(&mut self, t: &TextSt) -> i32 {
        match self.fonts.get(t.font as usize).map(|f| f.spec).map(|spec| self.m.heights(spec).0) {
            Some(x) if x > 0 => x / 2,
            _ => t.size / 4,
        }
    }

    // 行内の箱を行に置く。base は箱の上端から見た基準線
    fn atom_place(&mut self, ln: &mut Line, fl: &mut Flow, va: VerticalAlign, from: Mark, to: Mark, w: i32, h: i32, base: i32, wrap: bool) {
        let strut = ln.tsts[0];
        let cur = ln.tsts[ln.cur_st() as usize];
        let edge = match va {
            VerticalAlign::Top => 1,
            VerticalAlign::Bottom => -1,
            _ => 0,
        };
        let (asc, desc) = match va {
            VerticalAlign::Middle => {
                let a = h / 2 + self.half_x(&strut);
                (a, h - a)
            }
            // 行の高さが決まってから、flush_line が合わせる
            VerticalAlign::Top | VerticalAlign::Bottom => (0, h),
            VerticalAlign::TextTop => (strut.asc, h - strut.asc),
            VerticalAlign::TextBottom => (h - strut.desc, strut.desc),
            va => {
                let up = cur.shift
                    + match va {
                        VerticalAlign::Sub => -cur.size / 5,
                        VerticalAlign::Super => cur.size / 3,
                        VerticalAlign::Length(l) => self.len(l, cur.lh).unwrap_or(0),
                        _ => 0,
                    };
                (base + up, h - base - up)
            }
        };
        ln.atoms.push(AtomBox { from, to, asc, desc, edge, link: self.cur_link });
        ln.segs.push(Seg { kind: ATOM, st: ln.cur_st(), a: (ln.atoms.len() - 1) as u32, b: h as u32, w });
        ln.word_w += w;
        ln.word_content = true;
        ln.last_space = false;
        ln.prev = '\0';
        self.commit(ln, fl, wrap);
    }

    /// 次が c のとき、その前で折れるなら切れ目を入れる
    pub(crate) fn break_before(&mut self, ln: &mut Line, fl: &mut Flow, c: Option<char>, wrap: bool) {
        let flags = ln.tsts[ln.cur_st() as usize].flags;
        if wrap && ln.word_w > 0 && (flags & F_ANY != 0 && c.is_none_or(|c| !text::glued(ln.prev, c)) || c.is_some_and(|c| ln.prev != '\0' && can_break(ln.prev, c, flags))) {
            self.commit(ln, fl, true);
        }
    }

    /// 字と同じように折る箱を足す。last は中の最後の字
    pub(crate) fn atom_push(&mut self, ln: &mut Line, from: Mark, to: Mark, w: i32, asc: i32, desc: i32, last: Option<char>) {
        let up = ln.tsts[ln.cur_st() as usize].shift;
        ln.atoms.push(AtomBox { from, to, asc: asc + up, desc: desc - up, edge: 0, link: self.cur_link });
        ln.segs.push(Seg { kind: ATOM, st: ln.cur_st(), a: (ln.atoms.len() - 1) as u32, b: (asc + desc) as u32, w });
        ln.word_w += w;
        ln.word_content = true;
        ln.last_space = false;
        ln.prev = last.unwrap_or('\0');
    }

    // ---- 文字 ----

    pub(crate) fn text(&mut self, ln: &mut Line, fl: &mut Flow, s: &str, sti: u32) {
        let t = ln.tsts[sti as usize];
        if t.combine != 0 {
            return self.combined(ln, fl, &[(self.src, s)], sti);
        }
        let collapse = t.flags & F_COLLAPSE != 0;
        let wrap = t.flags & F_WRAP != 0;
        let nl = t.flags & F_NL != 0;
        let font = t.font;
        let mut at = self.src.1;
        let mut chars = s.chars().peekable();
        // 同じ文字列に省略記号がいくつあっても、和文の有無は一度だけ調べる。
        let mut japanese = None;
        while let Some(c) = chars.next() {
            // 字の出どころ（文書の字なら）
            if self.src.0 != NONE {
                self.src.1 = at;
                at += c.len_utf16() as u32;
            }
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                if c == '\n' && nl {
                    self.trim_space(ln);
                    self.commit(ln, fl, wrap);
                    self.newline(ln, fl);
                    continue;
                }
                if collapse {
                    if ln.last_space {
                        continue;
                    }
                    ln.last_space = true;
                    ln.prev = ' ';
                    if wrap {
                        self.commit(ln, fl, true);
                        let a = self.adv(font, ' ');
                        let start = self.out.text.len() as u32;
                        self.out.text.push(' ');
                        self.note_src(start, 1, c.len_utf16() as u32, ' ');
                        ln.segs.push(Seg { kind: SPACE, st: sti, a: start, b: 1, w: a });
                        ln.has_space = true;
                        ln.space_w = a;
                    } else {
                        self.push_char(ln, sti, font, ' ', c.len_utf16() as u32);
                    }
                    continue;
                }
                if c == '\r' {
                    continue;
                }
                let n = if c == '\t' { if t.tab == 0 { 0 } else { t.tab - ln.col % t.tab } } else { 1 };
                let w0 = ln.word_w;
                for _ in 0..n {
                    self.push_char(ln, sti, font, ' ', 1);
                }
                if c == '\t' {
                    ln.tab_end = ln.segs.len();
                }
                ln.prev = ' ';
                if wrap && t.flags & F_BSP == 0 {
                    ln.hang = ln.word_w - w0;
                }
                if wrap {
                    self.commit(ln, fl, true);
                }
                continue;
            }
            if c == '\u{ad}' && wrap && t.flags & F_NOHY == 0 && ln.segs.len() > ln.committed + ln.has_space as usize {
                // 折れ目。折ったときだけ、行末にハイフンが付く
                let hw = self.adv(font, '-');
                ln.word_w = ln.word_w.saturating_add(hw);
                self.commit(ln, fl, true);
                ln.line_w -= hw;
                ln.shy = Some(sti);
                continue;
            }
            if text::invisible(c) {
                if ln.word_w > 0 && text::shapes_neighbors(ln.prev, c) {
                    self.push_char(ln, sti, font, c, c.len_utf16() as u32);
                    ln.prev = c;
                    continue;
                }
                if matches!(c, '\u{2060}' | '\u{feff}') {
                    ln.prev = '\0'; // 前後で折らない
                }
                ln.last_space = false;
                continue;
            }
            if c == '\u{200b}' {
                if wrap {
                    self.commit(ln, fl, true);
                }
                continue;
            }
            let n16 = c.len_utf16() as u32;
            let dots = c == '…' && self.dots(font) && !*japanese.get_or_insert_with(|| text::japanese(s));
            let c = transform(c, t.transform, ln.prev);
            if wrap && ln.word_w > 0 {
                let a = if t.flags & F_OVERFLOW != 0 { self.adv(font, c) } else { 0 };
                self.fold(ln, fl, c, a, t.flags);
            }
            if dots {
                // 間を空けて、前の字とは別に描く（省略記号を足したときと同じ位置になる）
                self.out.text.push(' ');
                for n16 in [n16, 0, 0] {
                    self.push_char(ln, sti, font, '.', n16);
                }
            } else {
                let mut cls = if t.trim { text::trim_class(c) } else { 0 };
                // Web フォントの字は、halt や chws を持つか分からないので詰めない
                if cls != 0 && self.m.own_glyph(self.fonts[font as usize].spec, c) {
                    cls = 0;
                }
                // 開きは前が約物・全角空白のとき、閉じは次が閉じ・中点・全角空白のとき、半角幅にする
                let cut = match cls {
                    1 => text::trim_class(ln.prev) != 0,
                    2 => chars.peek().is_some_and(|&n| matches!(text::trim_class(n), 2..=4)),
                    _ => false,
                };
                if cut {
                    self.push_cut(ln, sti, font, c, n16, cls == 1);
                } else if t.flags & F_SMCP != 0 && self.small_cap(ln, sti, c, n16) {
                } else {
                    self.push_char(ln, sti, font, c, n16);
                }
            }
            ln.prev = c;
            ln.last_space = false;
        }
    }

    // 溜めた語と、次に来る幅 a の字 c の間で、折れるなら折る
    fn fold(&mut self, ln: &mut Line, fl: &mut Flow, c: char, a: i32, flags: u16) {
        if flags & F_ANY != 0 && !text::glued(ln.prev, c) || (ln.prev != '\0' && can_break(ln.prev, c, flags)) {
            self.commit(ln, fl, true);
        } else if flags & F_OVERFLOW != 0 && !text::glued(ln.prev, c) && self.overflows(ln, a) {
            // 1 行に収まらない語は途中で折る
            self.commit(ln, fl, true);
            ln.soft = true;
            self.flush(ln, fl, false);
            ln.soft = false;
        }
    }

    /// node から続く、間に要素のない文字列と、その出どころ。前の文字列から続いているなら None
    pub(crate) fn text_run(&self, node: NodeId) -> Option<Vec<((u32, u32), &'a str)>> {
        let doc = self.doc;
        if doc.follows_text(node) {
            return None;
        }
        let texts = core::iter::successors(Some(node), |&n| doc.next_text(n));
        Some(texts.map(|n| (doc.source(n).map_or((NONE, 0), |(n, at)| (n.index() as u32, at)), doc.text(n))).collect())
    }

    /// 縦中横の並び（出どころと文字列）。1em の 1 字として行に置く
    fn combined(&mut self, ln: &mut Line, fl: &mut Flow, run: &[((u32, u32), &str)], sti: u32) {
        let mut t = ln.tsts[sti as usize];
        let collapse = t.flags & F_COLLAPSE != 0;
        let list = text::combined(run.iter().map(|r| r.1), collapse, t.flags & F_NL != 0, t.transform);
        if list.is_empty() && (run.iter().all(|r| r.1.is_empty()) || collapse && ln.last_space) {
            return;
        }
        let shown: String = if list.is_empty() { String::from(" ") } else { list.iter().map(|c| c.ch).collect() };
        // 前後で折れるかは、中の字で決まる
        let first = shown.chars().next().filter(|&c| c != ' ').unwrap_or('\u{3000}');
        if t.flags & F_WRAP != 0 && ln.word_w > 0 {
            self.fold(ln, fl, first, t.size, t.flags);
        }
        // 枠の真ん中を、まわりの字の上端と下端の真ん中に合わせる
        if !self.central(t.font) {
            t.shift += (t.asc - t.desc) / 2;
            (t.asc, t.desc) = ((t.asc + t.desc) / 2, t.asc + t.desc - (t.asc + t.desc) / 2);
        }
        t.font = self.combined_font(t.combine, &shown);
        t.flags &= !(F_INK | F_INK_ALL);
        // 隣の字とはまとめずに描く
        (t.cut, t.orig) = (true, sti);
        ln.tsts.push(t);
        let start = self.out.text.len() as u32;
        for &text::Combined { ch: c, part, at } in &list {
            let (node, from) = run[part].0;
            let out = self.out.text.len() as u32;
            self.out.text.push(c);
            self.src = (node, from + at);
            self.note_src(out, c.len_utf8() as u32, c.len_utf16() as u32, c);
        }
        if list.is_empty() {
            self.out.text.push(' ');
        }
        let w = self.run_width(t.font, start, start + shown.len() as u32);
        ln.segs.push(Seg { kind: TEXT, st: (ln.tsts.len() - 1) as u32, a: start, b: shown.len() as u32, w });
        ln.word_w = ln.word_w.saturating_add(w);
        ln.word_content = true;
        ln.last_space = false;
        ln.col += 1;
        ln.prev = shown.chars().next_back().filter(|&c| c != ' ').unwrap_or('\u{3000}');
    }

    /// 標準のフォントの … は和文用で、字の中ほどに出る。和文のない字では、下に並ぶ点 3 つにする
    fn dots(&mut self, font: u16) -> bool {
        let spec = self.fonts[font as usize].spec;
        !spec.mono && !self.m.own_glyph(spec, '…')
    }

    // 溜めた語に幅 a の字を足すと、1 行に収まらないか
    fn overflows(&mut self, ln: &mut Line, a: i32) -> bool {
        let complex = ln.complex;
        if ln.word_w + a <= ln.avail {
            return false;
        }
        self.reshape(ln);
        ln.complex = complex;
        ln.word_w + a > ln.avail
    }

    // 溜めた語の幅を、合字とカーニングを入れたものにする
    fn reshape(&mut self, ln: &mut Line) {
        for i in ln.committed..ln.segs.len() {
            let s = ln.segs[i];
            let font = ln.tsts[s.st as usize].font;
            if s.kind == TEXT && (ln.complex || self.shaped(font)) && !ln.tsts[s.st as usize].cut {
                let w = self.run_width(font, s.a, s.a + s.b);
                ln.word_w = ln.word_w.saturating_add(w - s.w);
                ln.segs[i].w = w;
            }
        }
        ln.complex = false;
    }

    // 行の途中で切れ目をまたいで続く字の間のカーニング
    fn join(&mut self, ln: &mut Line) -> i32 {
        let Some(i) = ln.committed.checked_sub(1) else { return 0 };
        let (Some(&p), Some(&s)) = (ln.segs.get(i), ln.segs.get(i + 1)) else { return 0 };
        let font = ln.tsts[s.st as usize].font;
        if p.kind != TEXT || s.kind != TEXT || p.st != s.st || p.a + p.b != s.a || !self.shaped(font) {
            return 0;
        }
        let text = &self.out.text;
        let (Some(a), Some(b)) = (text[p.a as usize..s.a as usize].chars().next_back(), text[s.a as usize..].chars().next()) else { return 0 };
        let k = self.run_width(font, s.a - a.len_utf8() as u32, s.a + b.len_utf8() as u32) - self.adv(font, a) - self.adv(font, b);
        ln.segs[i + 1].w += k;
        k
    }

    /// 小さい大文字で c を足す。足したら true（大文字・小文字の別がない字や、Web フォントの字は false）
    fn small_cap(&mut self, ln: &mut Line, sti: u32, c: char, n16: u32) -> bool {
        let t = ln.tsts[sti as usize];
        let all = t.flags & F_SMCP_ALL != 0;
        if !(c.is_lowercase() || all && c.is_uppercase()) || self.m.own_glyph(self.fonts[t.font as usize].spec, c) {
            return false;
        }
        let mut up = c.to_uppercase();
        let (Some(u), None) = (up.next(), up.next()) else { return false };
        let i = match ln.smalls.iter().position(|e| e[0] == sti) {
            Some(i) => i,
            None => {
                let font = self.font_scaled(t.font, 7, 10);
                let mut s = t;
                s.font = font;
                s.size = s.size * 7 / 10;
                ln.tsts.push(s);
                ln.smalls.push([sti, (ln.tsts.len() - 1) as u32]);
                ln.smalls.len() - 1
            }
        };
        let st = ln.smalls[i][1];
        let font = ln.tsts[st as usize].font;
        self.push_char(ln, st, font, u, n16);
        true
    }

    /// 半角幅に詰めた全角約物。開きは字を左へずらして描く
    fn push_cut(&mut self, ln: &mut Line, sti: u32, font: u16, c: char, n16: u32, open: bool) {
        let full = self.adv(font, c);
        let half = full / 2;
        let k = if open { 1 } else { 2 };
        let i = match ln.trims.iter().position(|e| e[0] == sti) {
            Some(i) => i,
            None => {
                ln.trims.push([sti, NONE, NONE]);
                ln.trims.len() - 1
            }
        };
        if ln.trims[i][k] == NONE {
            let mut t = ln.tsts[sti as usize];
            (t.cut, t.dx, t.orig) = (true, if open { full - half } else { 0 }, sti);
            ln.tsts.push(t);
            ln.trims[i][k] = (ln.tsts.len() - 1) as u32;
        }
        let st = ln.trims[i][k];
        let start = self.out.text.len() as u32;
        self.out.text.push(c);
        let l = c.len_utf8() as u32;
        self.note_src(start, l, n16, c);
        ln.segs.push(Seg { kind: TEXT, st, a: start, b: l, w: half });
        ln.word_w = ln.word_w.saturating_add(half);
        ln.word_content = true;
        ln.col += 1;
    }

    /// 行頭に来た開きの約物は詰めない
    fn untrim_start(&mut self, ln: &mut Line) {
        let Some(s) = ln.segs.iter_mut().find(|s| s.kind <= ATOM) else { return };
        if s.kind != TEXT {
            return;
        }
        let t = ln.tsts[s.st as usize];
        if t.cut && t.dx > 0 {
            s.st = t.orig;
            s.w += t.dx;
            ln.word_w = ln.word_w.saturating_add(t.dx);
        }
    }

    #[inline]
    fn push_char(&mut self, ln: &mut Line, sti: u32, font: u16, c: char, n16: u32) {
        let a = self.adv(font, c);
        let start = self.out.text.len() as u32;
        self.out.text.push(c);
        let l = c.len_utf8() as u32;
        self.note_src(start, l, n16, c);
        if text::complex(c) {
            ln.complex = true;
            // 起こす字だけの縦書きでは、どの字も左から右として並べる
            ln.bidi |= bidi::rtl(c) && !self.fonts.get(font as usize).is_some_and(|f| f.spec.glyphs == crate::display::Glyphs::Upright);
        }
        let pending = ln.segs.len() > ln.committed;
        match ln.segs.last_mut() {
            Some(s) if pending && s.kind == TEXT && s.st == sti && s.a + s.b == start => {
                s.b += l;
                s.w = s.w.saturating_add(a);
            }
            _ => ln.segs.push(Seg { kind: TEXT, st: sti, a: start, b: l, w: a }),
        }
        ln.word_w = ln.word_w.saturating_add(a);
        ln.word_content = true;
        ln.col += 1;
    }

    // 行の左右の範囲を、いまの高さの回り込みに合わせる
    fn line_bounds(&mut self, ln: &mut Line, fl: &Flow) {
        let indent = if ln.first { ln.indent } else { 0 };
        ln.fmark = self.floats.len();
        if self.floats.len() > self.float_base {
            let (bx, bw) = self.bounds(fl.x, fl.w, fl.y + fl.pending.value());
            ln.xoff = bx - fl.x;
            ln.avail = bw - indent + SLACK;
        } else {
            ln.xoff = 0;
            ln.avail = fl.w - indent + SLACK;
        }
    }

    /// 切れ目が来たので、溜めた語を行に入れる。入らなければ先に行を出す
    fn commit(&mut self, ln: &mut Line, fl: &mut Flow, wrap: bool) {
        if ln.segs.len() == ln.committed + ln.has_space as usize {
            return;
        }
        self.reshape(ln);
        if !ln.content {
            self.line_bounds(ln, fl);
            if ln.word_content && ln.word_w > ln.avail && self.floats.len() > self.float_base {
                // 回り込みの横に入らなければ、その下へ
                for _ in 0..64 {
                    let y = fl.y + fl.pending.value();
                    let Some(b) = self.next_float_bottom(y) else { break };
                    fl.y = b;
                    fl.pending = Margin::ZERO;
                    fl.at_top = false;
                    self.line_bounds(ln, fl);
                    if ln.word_w <= ln.avail {
                        break;
                    }
                }
            }
        }
        let need = ln.line_w.saturating_add(ln.space_w).saturating_add(ln.word_w);
        let fit = if ln.hang > 0 && ln.word_w <= ln.hang { 0 } else { need - ln.hang };
        ln.hang = 0;
        if wrap && ln.content && fit > ln.avail - fl.inset {
            if let Some(st) = ln.shy {
                let hw = self.adv(ln.tsts[st as usize].font, '-');
                let start = self.out.text.len() as u32;
                self.out.text.push('-');
                self.note_src(start, 1, 0, '-');
                ln.segs.insert(ln.committed, Seg { kind: TEXT, st, a: start, b: 1, w: hw });
                ln.committed += 1;
                ln.line_w = ln.line_w.saturating_add(hw);
            }
            ln.soft = true;
            self.flush(ln, fl, false);
            ln.soft = false;
            if ln.has_space && !ln.segs.is_empty() {
                ln.segs.remove(0);
            }
            self.untrim_start(ln);
            self.line_bounds(ln, fl);
            ln.line_w = ln.word_w;
        } else {
            ln.line_w = need + if ln.has_space { 0 } else { self.join(ln) };
        }
        ln.has_space = false;
        ln.space_w = 0;
        ln.shy = None;
        ln.content |= ln.word_content;
        ln.word_content = false;
        ln.word_w = 0;
        ln.committed = ln.segs.len();
    }

    // 強制の改行
    fn newline(&mut self, ln: &mut Line, fl: &mut Flow) {
        self.flush(ln, fl, true);
        self.drop_space(ln);
        ln.last_space = true;
        ln.prev = '\0';
        ln.col = 0;
    }

    /// 行末の空白は、後ろに行内の箱の開閉しか続かなくても取り除く
    fn trim_space(&mut self, ln: &mut Line) {
        if ln.has_space && ln.segs.len() > ln.committed + 1 && ln.segs[ln.committed + 1..].iter().all(|s| s.kind >= OPEN) {
            self.drop_space(ln);
        }
    }

    fn drop_space(&mut self, ln: &mut Line) {
        if ln.has_space && ln.segs.len() > ln.committed {
            ln.segs.remove(ln.committed);
        }
        ln.has_space = false;
        ln.space_w = 0;
    }

    /// 行を終える（ブロックの箱の前、中身の終わり）
    fn break_line(&mut self, ln: &mut Line, fl: &mut Flow) {
        let wrap = ln.tsts[ln.cur_st() as usize].flags & F_WRAP != 0;
        self.trim_space(ln);
        self.commit(ln, fl, wrap);
        self.flush(ln, fl, false);
        self.drop_space(ln);
        ln.last_space = true;
        ln.prev = '\0';
        ln.col = 0;
    }

    /// 行に入った分を表示リストに出す。forced なら空でも 1 行ぶん進める
    fn flush(&mut self, ln: &mut Line, fl: &mut Flow, forced: bool) {
        self.flush_line(ln, fl, forced);
        if !ln.late.is_empty() && !ln.content {
            for late in core::mem::take(&mut ln.late) {
                self.place_float(ln, fl, late);
            }
        }
    }

    fn flush_line(&mut self, ln: &mut Line, fl: &mut Flow, forced: bool) {
        let n = ln.committed;
        if !ln.content && !forced {
            // 行にはならない。行内の箱の開閉だけ進める
            if ln.has_abs {
                self.line_bounds(ln, fl);
                let y = fl.y + fl.pending.value();
                self.place_abs(ln, n, fl.x + if ln.rtl { fl.w } else { 0 }, Self::line_start(ln, fl), y, 0);
            }
            for s in &ln.segs[..n] {
                match s.kind {
                    OPEN => {
                        ln.open.push((s.a, 0, false, ln.nopen));
                        ln.nopen += 1;
                    }
                    CLOSE => {
                        if let Some((d, ..)) = ln.open.pop() {
                            let (dc, at) = (ln.decos[d as usize], fl.y + fl.pending.value());
                            self.link_rects.push((INLINE | dc.id, Rect { x: px_of(fl.x + dc.rel[0]), y: px_of(at + dc.rel[1]), w: 0, h: 0 }));
                        }
                    }
                    _ => {}
                }
            }
            ln.segs.drain(..n);
            ln.committed = 0;
            ln.line_w = 0;
            return;
        }
        if !ln.content {
            self.line_bounds(ln, fl);
        }
        // line-clamp: 行を数える。切ったあとの行は並べない
        let mut n = n;
        let mut is_last = false;
        if let Some(c) = self.clamp.as_deref_mut() {
            if c.done {
                let seen = forced || ln.segs[..n].iter().any(|s| s.kind == TEXT || s.kind == ATOM);
                c.more |= seen;
                self.blank_atoms(ln, 0, n);
                ln.segs.drain(..n);
                if ln.segs.is_empty() {
                    ln.atoms.clear();
                }
                ln.committed = 0;
                ln.line_w = 0;
                ln.content = false;
                ln.first = false;
                return;
            }
            c.count += 1;
            is_last = c.count >= c.limit;
        }
        if is_last && let Some(ell) = self.clamp.as_deref_mut().and_then(|c| c.ellipsis.take()) {
            n = self.add_ellipsis(ln, n, &ell, false);
        }
        if ln.tov != 0 && ln.line_w > ln.avail - SLACK {
            // text-overflow: はみ出す字を、省略記号か文字列に置き換える
            let ell = match ln.tov {
                1 => String::from("…"),
                id => String::from(self.styles.string(id - 2)),
            };
            n = self.add_ellipsis(ln, n, &ell, true);
        }
        fl.lines += 1;
        fl.over |= ln.line_w > ln.avail - fl.inset;
        // 行の高さ
        let strut = ln.tsts[0];
        let half = (strut.lh - strut.asc - strut.desc) / 2;
        let (mut asc, mut desc) = (strut.asc + half, strut.lh - strut.asc - half);
        let mut last = 0u32;
        let mut edges = false;
        for s in &ln.segs[..n] {
            match s.kind {
                TEXT | SPACE => {
                    if s.st != last {
                        last = s.st;
                        let t = &ln.tsts[s.st as usize];
                        let half = (t.lh - t.asc - t.desc) / 2;
                        asc = asc.max(t.asc + half + t.shift);
                        desc = desc.max(t.lh - t.asc - half - t.shift);
                    }
                }
                ATOM => {
                    let a = &ln.atoms[s.a as usize];
                    if a.edge == 0 {
                        asc = asc.max(a.asc);
                        desc = desc.max(a.desc);
                    } else {
                        edges = true;
                    }
                }
                _ => {}
            }
        }
        if edges {
            // 上端か下端に合わせる箱は、はみ出す分だけ行を反対側へ広げる
            for s in ln.segs[..n].iter().filter(|s| s.kind == ATOM) {
                match ln.atoms[s.a as usize].edge {
                    0 => {}
                    v if v > 0 => desc = desc.max(s.b as i32 - asc),
                    _ => asc = asc.max(s.b as i32 - desc),
                }
            }
            for s in ln.segs[..n].iter().filter(|s| s.kind == ATOM) {
                let a = &mut ln.atoms[s.a as usize];
                let h = s.b as i32;
                match a.edge {
                    0 => {}
                    v => (a.asc, a.desc) = if v > 0 { (asc, h - asc) } else { (h - desc, desc) },
                }
            }
        }
        let h = (asc + desc).max(0);
        fl.y += fl.pending.value();
        fl.pending = Margin::ZERO;
        fl.at_top = false;
        if h > 0 && self.floats.len() > self.float_base {
            // 行の高さの間のどこかで回り込みに当たるなら、その範囲で幅を決める。入らなければ回り込みの下へ
            for _ in 0..16 {
                let (bx, bw) = self.bounds_range(fl.x, fl.w, fl.y, fl.y + h, 0, 0, ln.fmark);
                let avail = bw - if ln.first { ln.indent } else { 0 } + SLACK;
                if bw >= fl.w {
                    break;
                }
                if ln.line_w <= avail {
                    ln.xoff = bx - fl.x;
                    ln.avail = avail;
                    break;
                }
                let Some(b) = self.next_float_bottom_range(fl.y, fl.y + h, 0, ln.fmark) else { break };
                fl.y = b;
            }
        }
        let top = fl.y;
        fl.y = cl(fl.y.saturating_add(h));
        let base = top + asc;
        fl.last_base = if self.flipped() { top + desc } else { base };
        if fl.first_base == UNSET {
            fl.first_base = fl.last_base;
        }
        let free = (ln.avail - ln.line_w).max(0);
        let (align, last_justify) = match ln.align_last {
            Some(a) if !ln.soft => (a, a == TextAlign::Justify),
            _ => (ln.align, false),
        };
        // 右から左の行は、収まらない分を左へはみ出させる
        let over = if ln.rtl { (ln.line_w - (ln.avail - SLACK)).max(0) } else { 0 };
        let x0 = fl.x - over
            + ln.xoff
            + if ln.first && !ln.rtl { ln.indent } else { 0 }
            + match align {
                TextAlign::Center | TextAlign::WebkitCenter => free / 2,
                TextAlign::Right | TextAlign::WebkitRight => free,
                TextAlign::End if !ln.rtl => free,
                TextAlign::Start if ln.rtl => free,
                TextAlign::Justify => {
                    if (ln.soft || last_justify) && !ln.no_justify {
                        // 行末の空白は、はみ出して行の幅に入らない
                        let tail = match ln.segs[..n].last() {
                            Some(s) if s.kind == TEXT => {
                                let text = String::from(self.out.text.get(s.a as usize..(s.a + s.b) as usize).unwrap_or(""));
                                let spaces = text.len() - text.trim_end_matches(' ').len();
                                if spaces > 0 { self.str_width(ln.tsts[s.st as usize].font, &text[text.len() - spaces..]) } else { 0 }
                            }
                            _ => 0,
                        };
                        let free = free + tail;
                        if free > SLACK {
                            n = self.justify(ln, n, free);
                        }
                        0
                    } else if ln.rtl {
                        free
                    } else {
                        0
                    }
                }
                _ => 0,
            };
        if ln.has_abs {
            self.place_abs(ln, n, fl.x + if ln.rtl { fl.w } else { 0 }, x0, top, h);
        }
        // 右から左の字があるときの、segs ごとの (左端, 深さ)
        let mut seen: Vec<(i32, u8)> = Vec::new();
        if ln.rtl || ln.bidi {
            (n, seen) = self.reorder(ln, n, x0);
        }
        let part = self.part_begin(true);
        if self.flipped() {
            self.mirror = top + top + h;
        }
        // ずれは行の並ぶ向き。行の座標では、字の下側が正
        let under = if self.flipped() { -1 } else { 1 };
        let frags_at = self.out.entries.len();
        // 折り返しは opacity: 0 の要素の途中でも起きる。描くかどうかは字や箱ごとに見る
        let mute = self.mute;
        self.mute -= ln.istack.iter().filter(|e| e.muted).count() as u32;
        // 前の行から続く、まとめて描くかずらす箱
        let cont: Vec<u32> = ln.open.iter().map(|o| o.0).filter(|&d| ln.decos[d as usize].group == d || ln.decos[d as usize].own != [0; 2]).collect();
        let mut live: Vec<Open> = Vec::new();
        // 行内の箱の背景と枠線
        if !ln.open.is_empty() || !ln.decos.is_empty() {
            for o in ln.open.iter_mut() {
                o.1 = x0;
                o.2 = false;
            }
            // 枠は、開いた順（親が先）に描く
            let mut frags = core::mem::take(&mut ln.frags);
            frags.clear();
            let mut x = x0;
            if !seen.is_empty() {
                Self::seen_frags(ln, &seen, &mut frags);
            }
            for i in 0..if seen.is_empty() { n } else { 0 } {
                let s = ln.segs[i];
                match s.kind {
                    OPEN => {
                        let ml = ln.decos[s.a as usize].ml;
                        ln.open.push((s.a, x + ml, true, ln.nopen));
                        ln.nopen += 1;
                    }
                    CLOSE => {
                        if let Some((d, fx, started, q)) = ln.open.pop() {
                            let dc = ln.decos[d as usize];
                            frags.push((q, d, fx, x + s.w - dc.mr * (s.b == 0) as i32, started, s.b == 0));
                        }
                    }
                    _ => {}
                }
                x += s.w;
            }
            for &(d, fx, started, q) in ln.open.iter().filter(|_| seen.is_empty()) {
                frags.push((q, d, fx, x, started, false));
            }
            frags.sort_unstable_by_key(|f| f.0);
            for &(_, d, x0, x1, left, right) in &frags {
                let dc = ln.decos[d as usize];
                let (fx0, fx1, fbase) = (x0 + dc.rel[0], x1 + dc.rel[0], base - dc.shift + dc.rel[1] * under);
                self.inline_rect(&dc, fx0, fx1, fbase);
                if dc.group == NONE {
                    self.inline_frag(&dc, fx0, fx1, fbase, left, right);
                }
                if let Some(r) = self.inline_cbs.get_mut(dc.cb as usize) {
                    let (y0, y1) = (fbase - dc.asc - dc.pad[0], fbase + dc.desc + dc.pad[1]);
                    let y0 = if self.mirror == UNSET { y0 } else { self.mirror - fbase - dc.desc - dc.pad[0] };
                    let y1 = if self.mirror == UNSET { y1 } else { self.mirror - fbase + dc.asc + dc.pad[1] };
                    let pad = [fx0 + if left { dc.bw[3] } else { 0 }, y0, fx1 - if right { dc.bw[1] } else { 0 }, y1];
                    if r.first[0] == UNSET {
                        r.first = pad;
                    }
                    r.last = pad;
                }
            }
            ln.frags = frags;
        }
        let frags_end = self.out.entries.len();
        // 文字と箱。position: relative の要素の中身は、閉じたところでずらす
        for d in cont {
            self.open_inline(ln, d, base, &mut live);
        }
        let mut x = x0;
        let mut i = 0;
        while i < n {
            let s = ln.segs[i];
            if let Some(s) = seen.get(i) {
                x = s.0;
            }
            match s.kind {
                OPEN if ln.decos[s.a as usize].own != [0; 2] || ln.decos[s.a as usize].group == s.a => self.open_inline(ln, s.a, base, &mut live),
                CLOSE => {
                    if live.last().is_some_and(|o| o.deco == s.a) {
                        self.close_inline(ln, &mut live);
                    }
                }
                TEXT | SPACE => {
                    // 同じ描き方で続く文字は 1 つにまとめる
                    let (mut w, mut len, mut j) = (s.w, s.b, i + 1);
                    let mut ink = s.kind == TEXT;
                    let mut k = j;
                    while k < n {
                        let g = ln.segs[k];
                        k += 1;
                        match g.kind {
                            TEXT | SPACE if g.st == s.st && g.a == s.a + len && !ln.tsts[s.st as usize].cut => {
                                if let (Some(a), Some(b)) = (seen.get(i), seen.get(k - 1)) {
                                    // 見た目でも隣どうしの、同じ向きの字だけ
                                    let next = if a.1 % 2 == 0 { b.0 == x.saturating_add(w) } else { b.0.saturating_add(g.w) == x };
                                    if a.1 != b.1 || !next {
                                        break;
                                    }
                                    x = x.min(b.0);
                                }
                                len += g.b;
                                w = w.saturating_add(g.w);
                                ink |= g.kind == TEXT;
                                j = k;
                            }
                            // 間に空の行内の箱があっても、ひと続き
                            ABS => {}
                            OPEN | CLOSE if g.w == 0 && ln.decos[g.a as usize].own == [0; 2] && ln.decos[g.a as usize].group != g.a => {}
                            _ => break,
                        }
                    }
                    let mut t = ln.tsts[s.st as usize];
                    if !ink {
                        // 避ける字がない
                        t.flags &= !(F_INK | F_INK_ALL);
                    }
                    if t.flags & F_HIDDEN == 0 {
                        let b = base - t.shift;
                        let seen = t.flags & F_MUTE == 0;
                        // 下線と上線は字の下、打ち消し線は字の上
                        if t.deco != 0 && seen {
                            self.decoration(&t, x, b, w, false);
                        }
                        if ink && seen {
                            let y = self.over(b, 0);
                            self.text_shadows(x - t.dx, y, &t, s.a, len);
                            self.text_item(x - t.dx, y, t.font, t.color, s.a, len, top, top + h);
                        }
                        if t.deco != 0 && seen {
                            self.decoration(&t, x, b, w, true);
                        }
                        self.link_rect(t.link, x, self.over(b - t.asc, t.asc + t.desc), w, t.asc + t.desc);
                    }
                    x = x.saturating_add(w);
                    i = j;
                    continue;
                }
                ATOM => {
                    let a = ln.atoms[s.a as usize];
                    let ay = self.over(base - a.asc, s.b as i32);
                    let rel = live.iter().fold([0; 2], |r, o| [r[0] + ln.decos[o.deco as usize].own[0], r[1] + ln.decos[o.deco as usize].own[1]]);
                    self.shift(a.from, a.to, snap(x + rel[0]), snap(ay + rel[1]));
                    self.link_rect(a.link, x, ay, s.w, s.b as i32);
                }
                _ => {}
            }
            x = x.saturating_add(s.w);
            i += 1;
        }
        if !seen.is_empty() {
            x = ln.segs[..n].iter().fold(x0, |x, s| x.saturating_add(s.w));
        }
        while !live.is_empty() {
            self.close_inline(ln, &mut live);
        }
        self.mute = mute;
        self.mirror = UNSET;
        if let Some(i) = self.inc.as_mut() {
            i.line([px_of(x0), px_of(top), px_of(x), px_of(top + h)]);
        }
        if frags_end > frags_at {
            self.text_masks(frags_at, frags_end, frags_end..self.out.entries.len());
        }
        self.mark_end(part);
        if let Some(b) = self.brk.as_deref_mut() {
            b.line(top, top.saturating_add(h));
        }
        if let Some(c) = self.clamp.as_deref_mut() {
            c.bottoms.push(fl.y - c.top + c.extra);
            if is_last {
                c.done = true;
                // 同じ行の続きは見えない
                let rest = ln.segs.len() > n && ln.segs[n..].iter().any(|s| s.kind == TEXT || s.kind == ATOM);
                c.more |= rest;
                let len = ln.segs.len();
                self.blank_atoms(ln, n, len);
            }
        }
        ln.segs.drain(..n);
        if ln.segs.is_empty() {
            ln.atoms.clear();
        }
        ln.committed = 0;
        ln.line_w = 0;
        ln.content = false;
        ln.first = false;
        ln.tab_end = 0;
        ln.bidi = ln.segs.iter().any(|s| s.kind == TEXT && self.out.text.get(s.a as usize..(s.a + s.b) as usize).is_some_and(|t| t.chars().any(|c| text::complex(c) && bidi::rtl(c))));
    }

    // 行の中で、まとめて描くかずらす箱を始める。まとめて描く箱は、中の箱の背景も一緒に出す
    fn open_inline(&mut self, ln: &Line, d: u32, base: i32, live: &mut Vec<Open>) {
        let dc = ln.decos[d as usize];
        let from = (dc.own != [0; 2]).then(|| self.mark());
        let mut group = None;
        if dc.group == d {
            let (mark, fade) = self.group_begin(NodeId::from_index(dc.id as usize), (0, base));
            let at = self.out.entries.len();
            // ずらす箱の中のものは、閉じたときにまとめてずれる
            let inner = live.iter().fold(dc.own, |r, o| [r[0] + ln.decos[o.deco as usize].own[0], r[1] + ln.decos[o.deco as usize].own[1]]);
            for &(_, e, x0, x1, left, right) in &ln.frags {
                let dc = ln.decos[e as usize];
                if dc.group == d {
                    let (dx, dy) = (dc.rel[0] - inner[0], (dc.rel[1] - inner[1]) * if self.flipped() { -1 } else { 1 });
                    self.inline_frag(&dc, x0 + dx, x1 + dx, base - dc.shift + dy, left, right);
                }
            }
            group = Some((mark, fade, at, self.out.entries.len()));
        }
        live.push(Open { deco: d, from, group });
    }

    fn close_inline(&mut self, ln: &Line, live: &mut Vec<Open>) {
        let Some(o) = live.pop() else { return };
        let dc = ln.decos[o.deco as usize];
        if let Some((mark, fade, a, b)) = o.group {
            if b > a {
                self.text_masks(a, b, b..self.out.entries.len());
            }
            self.group_end(&dc, mark, fade);
        }
        if let Some(from) = o.from {
            let to = self.mark();
            self.shift(from, to, dc.own[0], dc.own[1]);
        }
    }

    // 中身のない行の、行内の箱が始まる位置
    fn line_start(ln: &Line, fl: &Flow) -> i32 {
        let free = (ln.avail - SLACK).max(0);
        let off = match ln.align {
            TextAlign::Center | TextAlign::WebkitCenter => free / 2,
            TextAlign::Right | TextAlign::WebkitRight => free,
            TextAlign::End if !ln.rtl => free,
            TextAlign::Start | TextAlign::Justify if ln.rtl => free,
            _ => 0,
        };
        fl.x + ln.xoff + if ln.first && !ln.rtl { ln.indent } else { 0 } + off
    }

    /// 行の中の絶対配置の箱の静的位置。もとが行内の箱なら行の中のその場所、ブロックなら手前に中身があれば行の下
    fn place_abs(&mut self, ln: &Line, n: usize, left: i32, x0: i32, top: i32, h: i32) {
        let rel = |d: u32| ln.decos[d as usize].rel;
        let mut open: Vec<[i32; 2]> = ln.open.iter().map(|o| rel(o.0)).collect();
        // 右から左の行は、行の右端から左へ数える
        let (x0, dir) = if ln.rtl { (ln.segs[..n].iter().fold(x0, |x, s| x.saturating_add(s.w)), -1) } else { (x0, 1) };
        let (mut x, mut seen) = (x0, false);
        for s in &ln.segs[..n] {
            match s.kind {
                OPEN => open.push(rel(s.a)),
                CLOSE => {
                    open.pop();
                }
                ABS => {
                    if let Some(it) = self.abs.get_mut(s.a as usize) {
                        let [dx, dy] = open.last().copied().unwrap_or([0; 2]);
                        (it.x, it.y) = if s.b != 0 { (x + dx, top + dy) } else { (left + dx, top + dy + if seen { h } else { 0 }) };
                    }
                }
                _ => seen = true,
            }
            x = x.saturating_add(s.w.saturating_mul(dir));
        }
    }

    // 余った幅 free を、語の間と CJK の字の間に分ける。増えた segs[..n] の数を返す
    fn justify(&mut self, ln: &mut Line, n: usize, free: i32) -> usize {
        // 間を足せる所（segs の番号と、その中の字の位置。この直前に足す）
        let scratch = ln.justify_scratch.get_or_insert_with(Box::default);
        let gaps = &mut scratch.gaps;
        gaps.clear();
        let mut prev = '\0';
        // 最後の tab より前と、tab の直後の間は足さない（tab 揃えに吸われる）
        let tab = ln.tab_end;
        let mut after = tab == 0;
        for (i, s) in ln.segs[..n].iter().enumerate() {
            let live = tab == 0 || i >= tab;
            match s.kind {
                // 縦中横は、和文の 1 字と同じ
                TEXT if ln.tsts[s.st as usize].combine != 0 => {
                    if prev != '\0' && live && after {
                        gaps.push((i, 0));
                    }
                    after |= live;
                    prev = '\u{3000}';
                }
                TEXT => {
                    let text = self.out.text.get(s.a as usize..(s.a + s.b) as usize).unwrap_or("");
                    for (at, c) in text.char_indices() {
                        if prev == ' ' || (prev != '\0' && (crate::text::is_cjk(prev) || crate::text::is_cjk(c)) && c != ' ' && !text::glued(prev, c)) {
                            if live && after {
                                gaps.push((i, at as u32));
                            }
                        }
                        after |= live;
                        prev = c;
                    }
                }
                SPACE => prev = ' ',
                ATOM => {
                    if (prev == ' ' || crate::text::is_cjk(prev)) && live && after {
                        gaps.push((i, 0));
                    }
                    after |= live;
                    prev = '\u{3000}';
                }
                _ => {}
            }
        }
        let Some(count) = core::num::NonZeroUsize::new(gaps.len()) else { return n };
        let count = count.get() as i64;
        let part = |k: i64| (free as i64 * k / count) as i32;
        let next = &mut scratch.segs;
        next.clear();
        next.reserve(ln.segs.len() + gaps.len());
        let mut k = 0;
        for (i, mut s) in ln.segs[..n].iter().copied().enumerate() {
            let from = s.a;
            while let Some(&(_, at)) = gaps.get(k).filter(|g| g.0 == i) {
                let cut = from + at - s.a;
                if cut > 0 && s.kind == TEXT {
                    // 字の並びを、間の所で分ける
                    let head = String::from(self.out.text.get(s.a as usize..(s.a + cut) as usize).unwrap_or(""));
                    let w = self.str_width(ln.tsts[s.st as usize].font, &head);
                    next.push(Seg { b: cut, w, ..s });
                    s = Seg { a: s.a + cut, b: s.b - cut, w: s.w - w, ..s };
                }
                next.push(Seg { kind: GAP, st: s.st, a: 0, b: 0, w: part(k as i64 + 1) - part(k as i64) });
                k += 1;
            }
            next.push(s);
        }
        let used = next.len();
        next.extend_from_slice(&ln.segs[n..]);
        core::mem::swap(&mut ln.segs, next);
        used
    }

    // 右から左の字のある行の、見た目の位置を決める。向きの変わる所で segs を分ける。(新しい n, segs ごとの (左端, 深さ)) を返す
    fn reorder(&mut self, ln: &mut Line, n: usize, x0: i32) -> (usize, Vec<(i32, u8)>) {
        let mut classes = Vec::new();
        for s in &ln.segs[..n] {
            match s.kind {
                TEXT if ln.tsts[s.st as usize].combine != 0 => classes.push(bidi::Class::L),
                TEXT => classes.extend(self.out.text.get(s.a as usize..(s.a + s.b) as usize).unwrap_or("").chars().map(bidi::class)),
                SPACE | GAP => classes.push(bidi::Class::Ws),
                ATOM => classes.push(bidi::Class::On),
                _ => {}
            }
        }
        let mut found = bidi::levels(classes, ln.rtl).into_iter();
        let base = ln.rtl as u8;
        let mut segs: Vec<Seg> = Vec::with_capacity(n);
        let mut levels: Vec<Option<u8>> = Vec::with_capacity(n);
        for i in 0..n {
            let s = ln.segs[i];
            if s.kind != TEXT || ln.tsts[s.st as usize].combine != 0 {
                levels.push(if matches!(s.kind, TEXT | SPACE | GAP | ATOM) { found.next() } else { None });
                segs.push(s);
                continue;
            }
            let text = String::from(self.out.text.get(s.a as usize..(s.a + s.b) as usize).unwrap_or(""));
            let (mut from, mut level, mut left) = (0, None, s.w);
            for (at, _) in text.char_indices() {
                let next = found.next();
                if level.is_some() && next != level {
                    let w = self.str_width(ln.tsts[s.st as usize].font, &text[from..at]);
                    segs.push(Seg { a: s.a + from as u32, b: (at - from) as u32, w, ..s });
                    levels.push(level);
                    (from, left) = (at, left - w);
                }
                level = next;
            }
            segs.push(Seg { a: s.a + from as u32, b: s.b - from as u32, w: left, ..s });
            levels.push(level);
        }
        // 行内の箱の始まりは次の中身、終わりは前の中身と同じ深さ
        let mut last = base;
        let ahead: Vec<u8> = levels.iter().rev().map(|l| { last = l.unwrap_or(last); last }).collect();
        let mut last = base;
        let mut depth = Vec::with_capacity(levels.len());
        for (i, l) in levels.iter().enumerate() {
            let level = l.unwrap_or(if segs[i].kind == OPEN { ahead[levels.len() - 1 - i] } else { last });
            last = level;
            depth.push(level);
            // 右から左の箱は、始まりが右の端
            if level % 2 == 1 && matches!(segs[i].kind, OPEN | CLOSE) {
                let d = &ln.decos[segs[i].a as usize];
                let left = d.ml + d.bw[3] + d.pad_x[0];
                let swapped = if segs[i].kind == OPEN { d.right } else { left };
                if segs[i].b == 0 || segs[i].kind == OPEN {
                    segs[i].w = swapped;
                }
            }
        }
        // 括弧だけの所は、描く側では向きが分からないので、ここで裏返す
        for (s, _) in segs.iter().zip(&depth).filter(|(s, d)| s.kind == TEXT && *d % 2 == 1) {
            let range = s.a as usize..(s.a + s.b) as usize;
            if let Some(text) = self.out.text.get(range.clone()).filter(|t| !t.chars().any(bidi::rtl)) {
                let flipped: String = text.chars().map(bidi::mirror).collect();
                self.out.text.replace_range(range, &flipped);
            }
        }
        let mut seen: Vec<(i32, u8)> = depth.iter().map(|&l| (0, l)).collect();
        let mut x = x0;
        for i in bidi::order(&depth) {
            seen[i].0 = x;
            x = x.saturating_add(segs[i].w);
        }
        let m = segs.len();
        ln.segs.splice(..n, segs);
        ln.committed = ln.committed + m - n;
        (m, seen)
    }

    // 並べ替えた行の、行内の箱の背景と枠線の範囲
    fn seen_frags(ln: &mut Line, seen: &[(i32, u8)], frags: &mut Vec<(u32, u32, i32, i32, bool, bool)>) {
        // 開いている箱の (左端, 右端, 右から左か)
        let mut spans: Vec<(i32, i32, bool)> = ln.open.iter().map(|_| (i32::MAX, i32::MIN, false)).collect();
        let frag = |ln: &Line, (d, _, started, q): (u32, i32, bool, u32), (x0, x1, rtl): (i32, i32, bool), ended: bool| {
            let dc = &ln.decos[d as usize];
            let (left, right) = if rtl { (ended, started) } else { (started, ended) };
            (q, d, x0 + if left { dc.ml } else { 0 }, x1 - if right { dc.mr } else { 0 }, left, right)
        };
        for (i, &(x, level)) in seen.iter().enumerate() {
            let s = ln.segs[i];
            if s.kind == OPEN {
                ln.open.push((s.a, x, true, ln.nopen));
                ln.nopen += 1;
                spans.push((i32::MAX, i32::MIN, false));
            }
            for span in &mut spans {
                if span.0 == i32::MAX {
                    span.2 = level % 2 == 1;
                }
                *span = (span.0.min(x), span.1.max(x.saturating_add(s.w)), span.2);
            }
            if s.kind == CLOSE
                && let (Some(o), Some(span)) = (ln.open.pop(), spans.pop())
            {
                frags.push(frag(ln, o, span, s.b == 0));
            }
        }
        for (&o, &span) in ln.open.iter().zip(&spans).filter(|(_, s)| s.0 != i32::MAX) {
            frags.push(frag(ln, o, span, false));
        }
    }

    /// segs[a..b] にある行内の箱の出力を空にする（行に入らなくなったとき）
    fn blank_atoms(&mut self, ln: &Line, a: usize, b: usize) {
        for s in &ln.segs[a..b] {
            if s.kind != ATOM {
                continue;
            }
            let at = ln.atoms[s.a as usize];
            let n = self.out.entries.len();
            for e in &mut self.out.entries[(at.from.e as usize).min(n)..(at.to.e as usize).min(n)] {
                *e = Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } };
            }
        }
    }

    /// 行の最後に block-ellipsis を入れる。入らなければ、折り返せる位置まで中身を削る。新しい n を返す
    fn add_ellipsis(&mut self, ln: &mut Line, n: usize, ell: &str, by_char: bool) -> usize {
        let japanese = |g: &Seg| g.kind == TEXT && self.out.text.get(g.a as usize..(g.a + g.b) as usize).is_some_and(text::japanese);
        let latin = ell == "…" && !ln.segs[..n].iter().any(japanese);
        let ell = if latin && self.dots(ln.tsts[0].font) { "..." } else { ell };
        let font = ln.tsts[0].font;
        let ew = self.str_width(font, ell);
        let limit = if by_char { ln.avail - SLACK } else { ln.avail };
        let total = ln.segs[..n].iter().fold(0i32, |a, s| a.saturating_add(s.w));
        // 切る位置（seg 番号, seg の中の byte, その手前までの幅, seg の手前までの幅）
        let mut cut = (n, 0u32, total, total);
        if total.saturating_add(ew) > limit {
            let (mut brk, mut any) = (None, None);
            let mut x = 0i32;
            let mut prev = '\0';
            for i in 0..n {
                let s = ln.segs[i];
                let flags = ln.tsts[s.st as usize].flags;
                let wrap = flags & F_WRAP != 0;
                let fits = |x: i32| x.saturating_add(ew) <= limit;
                match s.kind {
                    TEXT if ln.tsts[s.st as usize].combine == 0 => {
                        let text = String::from(self.out.text.get(s.a as usize..(s.a + s.b) as usize).unwrap_or(""));
                        let font = ln.tsts[s.st as usize].font;
                        let (mut off, x0) = (0u32, x);
                        for c in text.chars() {
                            if fits(x) && !text::glued(prev, c) {
                                any = Some((i, off, x, x0));
                                if wrap && prev != '\0' && (flags & F_ANY != 0 && !text::glued(prev, c) || can_break(prev, c, flags)) {
                                    brk = Some((i, off, x, x0));
                                }
                            }
                            x = x.saturating_add(self.adv(font, c));
                            off += c.len_utf8() as u32;
                            prev = c;
                        }
                    }
                    TEXT | SPACE | ATOM => {
                        if fits(x) {
                            any = Some((i, 0, x, x));
                            if wrap {
                                brk = Some((i, 0, x, x));
                            }
                        }
                        x = x.saturating_add(s.w);
                        prev = if s.kind == SPACE { ' ' } else { '\0' };
                        if s.kind == ATOM && wrap && fits(x) {
                            brk = Some((i + 1, 0, x, x));
                        }
                    }
                    _ => x = x.saturating_add(s.w),
                }
            }
            // 省略記号さえ入らないとき、text-overflow は先頭の字や箱を省略せず切り抜く
            match if by_char { any } else { brk.or(any) } {
                Some(c) => cut = c,
                None if by_char => return n,
                None => cut = (0, 0, 0, 0),
            }
        }
        let (ci, off, x, x0) = cut;
        // 行頭の行内の箱は、省略せず切り抜く
        if by_char && off == 0 && ln.segs[..ci].iter().all(|s| s.kind == OPEN) && ln.segs[..n].iter().find(|s| s.kind != OPEN).is_some_and(|s| s.kind == ATOM) {
            return n;
        }
        let mut new: Vec<Seg> = ln.segs[..ci].to_vec();
        if off > 0 && ci < n {
            let s = ln.segs[ci];
            new.push(Seg { b: off, w: x - x0, ..s });
        }
        let from = if off > 0 { ci + 1 } else { ci };
        self.blank_atoms(ln, ci.min(n), n);
        // 切った分の中の行内の箱の開閉は、開いたまま続く箱を閉じるものだけ残す（右の枠線は付けない）
        let mut opened = 0;
        for s in &ln.segs[from.min(n)..n] {
            match s.kind {
                OPEN => opened += 1,
                CLOSE if opened > 0 => opened -= 1,
                CLOSE => new.push(Seg { w: 0, b: 1, ..*s }),
                _ => {}
            }
        }
        if latin {
            self.out.text.push(' '); // 前の字とひと続きにしない（字として書いた … と同じ位置になる）
        }
        let start = self.out.text.len() as u32;
        self.out.text.push_str(ell);
        new.push(Seg { kind: TEXT, st: 0, a: start, b: ell.len() as u32, w: ew });
        let m = new.len();
        ln.line_w = new.iter().fold(0i32, |a, s| a.saturating_add(s.w));
        ln.segs.splice(..n, new);
        ln.committed = m;
        m
    }

    fn decoration(&mut self, t: &TextSt, x: i32, base: i32, w: i32, over: bool) {
        let central = self.central(t.font);
        // 太さは画素に切り下げる（0 でなければ 1 画素以上）
        let th = if t.deco_th == DECO_AUTO { (t.size / 14).max(64) } else { t.deco_th.max(0) };
        if th <= 0 {
            return;
        }
        let th = (th & !63).max(64);
        let style = t.deco >> 3 & 7;
        let ink = t.flags & (F_INK | F_INK_ALL);
        if !over && t.deco & engine::css::UNDERLINE != 0 {
            let y = if central { base + t.desc + if t.deco_off == DECO_AUTO { 0 } else { t.deco_off } } else if t.deco_off == DECO_AUTO { base + (t.size / 14).max(64) } else { base + t.deco_off };
            self.deco_line(x, y, w, th, style, t, ink);
        }
        if over && t.deco & engine::css::LINE_THROUGH != 0 {
            self.deco_line(x, if central { base - th / 2 } else { base - t.size * 9 / 32 }, w, th, style, t, 0);
        }
        if !over && t.deco & engine::css::OVERLINE != 0 {
            self.deco_line(x, base - t.asc, w, th, style, t, ink);
        }
    }

    /// 線 1 本。style は TextDecorationStyle の番号（実線、二重線、点線、破線、波線）。ink は字を避けるかの印
    #[allow(clippy::too_many_arguments)]
    fn deco_line(&mut self, x: i32, y: i32, w: i32, th: i32, style: u8, t: &TextSt, ink: u16) {
        let color = t.deco_color;
        // 点や波の数が増えすぎる幅は、実線にする
        let step = match style {
            2 => th * 2,
            3 => th * 5,
            4 => th,
            _ => 0,
        };
        let style = if step > 0 && w / step > 2048 { 0 } else { style };
        match style {
            1 => {
                self.solid(x, self.over(y, th), w, th, color, ink);
                self.solid(x, self.over(y + th * 2, th), w, th, color, ink);
            }
            // 模様は絶対位置の格子に合わせる（要素をまたいでも続く）
            2 | 3 => {
                let (on, period) = if style == 2 { (th, th * 2) } else { (th * 3, th * 5) };
                // 始まりがこの範囲に入る点・破線を、切らずに描く
                let mut p = (x + period - 1).div_euclid(period) * period;
                while p < x + w {
                    self.rect(p, self.over(y, th), on, th, color);
                    p += period;
                }
            }
            4 => {
                // 三角波に近い階段（山の高さは線の太さ）
                let mut p = x.div_euclid(th) * th;
                while p < x + w {
                    let h = [0, 1, 2, 1][(p.div_euclid(th) & 3) as usize];
                    let (a, b) = (p.max(x), (p + th).min(x + w));
                    self.rect(a, self.over(y + th * h, th), b - a, th, color);
                    p += th;
                }
            }
            _ => self.solid(x, self.over(y, th), w, th, color, ink),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn solid(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, ink: u16) {
        let n = self.out.entries.len();
        self.rect(x, y, w, h, color);
        if ink != 0 {
            for e in &mut self.out.entries[n..] {
                if let Item::Rect { rect, color } = e.item {
                    e.item = Item::Underline { rect, color, all: ink & F_INK_ALL != 0 };
                }
            }
        }
    }

    /// 行内の箱の 1 行ぶんの場所を覚える（リンクの場所と同じ列に入れる）
    fn inline_rect(&mut self, d: &IDeco, x0: i32, x1: i32, base: i32) {
        let [top, bottom] = self.frag_span(d, base);
        let (x, y) = (px_of(x0), px_of(top));
        let (w, h) = (px_of(x1) - x, px_of(bottom) - y);
        self.link_rects.push((INLINE | d.id, Rect { x, y, w: w.max(0), h: h.max(0) }));
    }

    // 行内の箱の、枠まで含めた上端と下端
    fn frag_span(&self, d: &IDeco, base: i32) -> [i32; 2] {
        let (before, after) = (d.pad[0] + d.bw[0], d.pad[1] + d.bw[2]);
        if self.mirror == UNSET {
            [base - d.asc - before, base + d.desc + after]
        } else {
            let base = self.mirror - base;
            [base - d.desc - before, base + d.asc + after]
        }
    }

    // 行内の箱の 1 行ぶん
    fn inline_frag(&mut self, d: &IDeco, x0: i32, x1: i32, base: i32, left: bool, right: bool) {
        let [top, bottom] = self.frag_span(d, base);
        let (w, h) = (x1 - x0, bottom - top);
        if w <= 0 || d.node == NONE || self.mute != 0 {
            return;
        }
        let node = NodeId::from_index(d.node as usize);
        if let Some(st) = self.styles.get(node) {
            // 分かれた行の端には、枠も余白もない
            let (l, r) = (left as i32, right as i32);
            let bw = [d.bw[0], d.bw[1] * r, d.bw[2], d.bw[3] * l];
            let pad = [d.pad[0], d.pad_x[1] * r, d.pad[1], d.pad_x[0] * l];
            self.inline_deco(node, st, [x0, top, w, h], &bw, &pad, [left, right]);
        }
    }

    /// 文字列を 1 つの箱の中に並べる（代わりの文字など）
    pub(crate) fn flow_str(&mut self, st: Style<'a>, s: &str, fl: &mut Flow) {
        let mut ln = self.lines.pop().unwrap_or_else(|| Box::new(Line::new()));
        ln.reset();
        let strut = self.tst(st, 0);
        ln.tsts.push(strut);
        ln.align = st.text.text_align;
        ln.align_last = align_last(st.text.text_align_last);
        ln.no_justify = st.text.text_justify == engine::css::TextJustify::None;
        ln.rtl = crate::turn::rtl(&st.text);
        ln.indent = 0;
        ln.avail = fl.w + SLACK;
        self.text(&mut ln, fl, s, 0);
        self.break_line(&mut ln, fl);
        self.lines.push(ln);
    }
}

fn align_last(a: engine::css::TextAlignLast) -> Option<TextAlign> {
    use engine::css::TextAlignLast as L;
    match a {
        L::Auto => None,
        L::Start => Some(TextAlign::Start),
        L::End => Some(TextAlign::End),
        L::Left => Some(TextAlign::Left),
        L::Right => Some(TextAlign::Right),
        L::Center => Some(TextAlign::Center),
        L::Justify => Some(TextAlign::Justify),
    }
}

pub(crate) fn is_table_part(d: Display) -> bool {
    matches!(
        d,
        Display::TableCell | Display::TableRow | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup
    )
}
