// 表: セルを格子に割り当て、列の幅を中身から決めて、行ごとに並べる
use alloc::vec::Vec;

use engine::css::{BorderCollapse, BoxSizing, CaptionSide, Display, EmptyCells, Len, LineStyle, Position, Style, TableLayout, VerticalAlign, Visibility};
use engine::{NodeId, NodeKind, names};

use crate::inline::Flow;
use crate::*;

#[derive(Clone, Copy)]
struct Cell {
    node: NodeId,
    /// 無名のセル: node から stop の手前までの兄弟を中身にする
    anon: bool,
    stop: Option<NodeId>,
    row: u32,
    col: u32,
    cs: u32,
    rs: u32,
}

/// 行グループ（r0 から r1 の手前までの行）
struct Group {
    node: NodeId,
    r0: u32,
    r1: u32,
}

/// 列ごとの、列の要素と、それを含む列グループ
#[derive(Clone, Copy)]
struct Col {
    node: Option<NodeId>,
    grp: Option<NodeId>,
}

struct Grid {
    cells: Vec<Cell>,
    /// 行の要素（無名の行は None）
    rows: Vec<Option<NodeId>>,
    groups: Vec<Group>,
    cols: Vec<Col>,
    ncols: usize,
    captions: Vec<NodeId>,
    /// 流れから外した子と、それまでに並んだ行の数
    abs: Vec<(NodeId, u32)>,
}

const MAX_COLS: u32 = 1000;

/// 並べたセル。行の高さが決まってから、高さと縦の位置を直す
#[derive(Clone, Copy)]
struct Placed {
    cell: usize,
    out: BoxOut,
    to: Mark,
    end_row: u32,
    /// 行の基線にそろえるときの、セルの基線（y から）
    base: i32,
    /// 高さが決まっていない割合の高さを使っていた（行の高さが決まってから並べ直す）
    pct: bool,
}

/// 表の子の並びの 1 区切り
enum Part {
    Node(NodeId, Display),
    /// 表の部品でない子の並び（先頭, 次の兄弟）。無名のセルになる
    Run(NodeId, Option<NodeId>),
}

/// 格子を作る途中の状態
struct Build {
    g: Grid,
    /// 列ごとの、上の行のセルが占めている行の終わり
    occ: Vec<u32>,
    maxc: usize,
    anon: Option<(u32, u32)>,
}

impl Build {
    fn put_cell(&mut self, n: NodeId, anon: Option<Option<NodeId>>, cs: u32, rs: u32, col: &mut u32, row: u32) {
        while self.occ.get(*col as usize).is_some_and(|&e| e > row) {
            *col += 1;
        }
        if *col >= MAX_COLS {
            return;
        }
        let cs = cs.clamp(1, MAX_COLS - *col);
        let rs = rs.clamp(1, 65534);
        let end = (*col + cs) as usize;
        if self.occ.len() < end {
            self.occ.resize(end, 0);
        }
        for o in &mut self.occ[*col as usize..end] {
            *o = row + rs;
        }
        self.maxc = self.maxc.max(end);
        self.g.cells.push(Cell { node: n, anon: anon.is_some(), stop: anon.flatten(), row, col: *col, cs, rs });
        *col += cs;
    }
}

// ---- 枠線を重ねる表 ----

/// 重ねた枠線の 1 区間
#[derive(Clone, Copy, Default)]
struct Bd {
    w: i32,
    hidden: bool,
    style: u8,
    /// 要素の優先順位（表 0、列グループ 1、列 2、行グループ 3、行 4、セル 5）
    rank: u8,
    color: u32,
    /// 要素が見えている（visibility: hidden の線は、衝突には加わるが描かない）
    vis: bool,
}

impl Bd {
    // 重なったとき、self が o に勝つか。hidden が最優先で、次に幅、線の種類、要素の順
    fn beats(&self, o: &Bd) -> bool {
        if o.hidden {
            false
        } else if self.hidden {
            true
        } else {
            (self.w, self.style, self.rank) > (o.w, o.style, o.rank)
        }
    }
}

/// 格子線ごとの重ねた枠線。h は行の上の線（nr + 1 本 × 列）、v は列の左の線（行 × nc + 1 本）
struct Edges {
    h: Vec<Bd>,
    v: Vec<Bd>,
    nr: usize,
    nc: usize,
    rtl: bool,
}

impl Edges {
    fn new(nr: usize, nc: usize, rtl: bool) -> Edges {
        Edges { rtl, h: alloc::vec![Bd::default(); (nr + 1) * nc], v: alloc::vec![Bd::default(); nr * (nc + 1)], nr, nc }
    }

    fn put_h(&mut self, r: usize, c0: usize, c1: usize, b: Bd) {
        if r > self.nr {
            return;
        }
        for c in c0..c1.min(self.nc) {
            let e = &mut self.h[r * self.nc + c];
            if b.beats(e) {
                *e = b;
            }
        }
    }

    fn put_v(&mut self, r0: usize, r1: usize, c: usize, b: Bd) {
        if c > self.nc {
            return;
        }
        for r in r0..r1.min(self.nr) {
            let e = &mut self.v[r * (self.nc + 1) + c];
            if b.beats(e) {
                *e = b;
            }
        }
    }

    fn hw(&self, r: usize, c0: usize, c1: usize) -> i32 {
        (c0..c1.min(self.nc)).map(|c| self.h[r * self.nc + c].w).max().unwrap_or(0)
    }

    fn vw(&self, r0: usize, r1: usize, c: usize) -> i32 {
        (r0..r1.min(self.nr)).map(|r| self.v[r * (self.nc + 1) + c].w).max().unwrap_or(0)
    }

    /// 列の並びを左右逆にする（direction: rtl の表で、論理の列順から見た目の列順へ）
    fn mirrored(&self) -> Edges {
        let (nr, nc) = (self.nr, self.nc);
        let mut e = Edges::new(nr, nc, self.rtl);
        for r in 0..=nr {
            for c in 0..nc {
                e.h[r * nc + c] = self.h[r * nc + nc - 1 - c];
            }
        }
        for r in 0..nr {
            for c in 0..=nc {
                e.v[r * (nc + 1) + c] = self.v[r * (nc + 1) + nc - c];
            }
        }
        e
    }

    /// セルの枠の幅。線の太さを半分に分けて、線の後ろ側（下・右）のセルに端数を渡す
    fn cell(&self, c: &Cell) -> [i32; 4] {
        let (r0, c0) = (c.row as usize, c.col as usize);
        let (r1, c1) = ((r0 + c.rs as usize).min(self.nr), (c0 + c.cs as usize).min(self.nc));
        [halves(self.hw(r0, c0, c1)).1, halves(self.vw(r0, r1, c1)).0, halves(self.hw(r1, c0, c1)).0, halves(self.vw(r0, r1, c0)).1]
    }

    /// 表の枠の幅（外側の線の、表の側の半分）
    fn outer(&self) -> [i32; 4] {
        if self.nr == 0 || self.nc == 0 {
            return [0; 4];
        }
        [
            halves(self.hw(0, 0, self.nc)).0,
            halves(self.vw(0, self.nr, self.nc)).1,
            halves(self.hw(self.nr, 0, self.nc)).1,
            halves(self.vw(0, self.nr, 0)).0,
        ]
    }
}

/// 線の太さを（前側, 後ろ側）に分ける。前側は整数の画素に切り捨てる
fn halves(w: i32) -> (i32, i32) {
    let lo = (w / 2) & !63;
    (lo, w - lo)
}

fn same_line(a: &Bd, b: &Bd) -> bool {
    a.w == b.w && a.color == b.color
}

/// 行・行グループ・列の背景の場所
struct Bg<'a> {
    st: Style<'a>,
    slots: Vec<usize>,
    /// 外側の影の場所
    shadow: Vec<usize>,
    /// 場所を取ったときの、子の箱の数（背景画像を後から差し込むとき、後ろへ動く箱を数える）
    kids: usize,
    color: u32,
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
}

/// 列の幅の材料
#[derive(Clone, Copy)]
struct ColW {
    min: i32,
    max: i32,
    /// 幅が長さで決められている
    fixed: bool,
    pct: Option<Len>,
}

impl<'a> Lay<'a> {
    /// セルのスタイル。無名のセルは、親から継承する値だけを持つ
    fn cell_style(&self, c: &Cell) -> Option<Style<'a>> {
        if !c.anon {
            return self.styles.get(c.node);
        }
        let parent = self.doc.flat_parent(c.node).and_then(|p| self.styles.get(p))?;
        Some(self.styles.0.anonymous(parent))
    }

    fn shown(&self, n: NodeId) -> Option<Style<'a>> {
        if self.doc.kind(n) != NodeKind::Element {
            return None;
        }
        let st = self.styles.get(n)?;
        if st.boxs.display == Display::None || matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
            return None;
        }
        Some(st)
    }

    fn span(&self, n: NodeId, name: engine::Atom) -> u32 {
        self.doc.attr(n, name).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1)
    }

    // 流れから外した子は、その場所を覚えておく
    fn note_abs(&self, b: &mut Build, n: NodeId) {
        if self.doc.kind(n) != NodeKind::Element {
            return;
        }
        if let Some(st) = self.styles.get(n) {
            if st.boxs.display != Display::None && matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
                b.g.abs.push((n, b.g.rows.len() as u32));
            }
        }
    }

    fn add_row(&self, b: &mut Build, n: NodeId) {
        b.anon = None;
        let row = b.g.rows.len() as u32;
        b.g.rows.push(Some(n));
        let mut col = 0;
        // セルでない子の並びは、1 つの無名のセルにまとめる
        let mut run: Option<(NodeId, bool)> = None;
        for c in self.doc.flat_children(n) {
            match self.doc.kind(c) {
                NodeKind::Text => {
                    let vis = !self.doc.text(c).bytes().all(|x| x.is_ascii_whitespace());
                    if let Some(r) = run.as_mut() {
                        r.1 |= vis;
                    } else if vis {
                        run = Some((c, true));
                    }
                    continue;
                }
                NodeKind::Element => {}
                _ => continue,
            }
            let Some(st) = self.shown(c) else {
                if run.is_none() {
                    self.note_abs(b, c);
                }
                continue;
            };
            // 空の表の部品（行など）は、無名の表の中で高さを持たないので、無名のセルにしない
            if st.boxs.display != Display::TableCell
                && matches!(
                    st.boxs.display,
                    Display::TableCaption | Display::TableColumnGroup | Display::TableColumn | Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup | Display::TableRow
                )
                && self.doc.flat_first_child(c).is_none()
            {
                continue;
            }
            if st.boxs.display == Display::TableCell {
                if let Some((f, true)) = run.take() {
                    b.put_cell(f, Some(Some(c)), 1, 1, &mut col, row);
                }
                run = None;
                b.put_cell(c, None, self.span(c, names::COLSPAN), self.span(c, names::ROWSPAN), &mut col, row);
            } else if let Some(r) = run.as_mut() {
                r.1 = true;
            } else {
                run = Some((c, true));
            }
        }
        if let Some((f, true)) = run {
            b.put_cell(f, Some(None), 1, 1, &mut col, row);
        }
    }

    // 行でないものが続く間は、無名の行にまとめる
    fn add_loose(&self, b: &mut Build, n: NodeId, anon: Option<Option<NodeId>>) {
        let (row, mut col) = match b.anon {
            Some(a) => a,
            None => {
                b.g.rows.push(None);
                (b.g.rows.len() as u32 - 1, 0)
            }
        };
        let (cs, rs) = if anon.is_some() { (1, 1) } else { (self.span(n, names::COLSPAN), self.span(n, names::ROWSPAN)) };
        b.put_cell(n, anon, cs, rs, &mut col, row);
        b.anon = Some((row, col));
    }

    // first から stop の手前までの兄弟を、表の部品と、表の部品でない並び（無名のセルになる）に分ける
    fn table_parts(&self, b: &mut Build, first: Option<NodeId>, stop: Option<NodeId>) -> Vec<Part> {
        let doc = self.doc;
        let mut out = Vec::new();
        // 表の部品でない子の並び（先頭, 見える中身がある）
        let mut run: Option<(NodeId, bool)> = None;
        let mut n = first;
        while let Some(x) = n.filter(|&x| Some(x) != stop) {
            n = doc.flat_next_sibling(x);
            match doc.kind(x) {
                NodeKind::Text => {
                    if let Some(r) = run.as_mut() {
                        r.1 |= !doc.text(x).bytes().all(|c| c.is_ascii_whitespace());
                    } else if !doc.text(x).bytes().all(|c| c.is_ascii_whitespace()) {
                        run = Some((x, true));
                    }
                    continue;
                }
                NodeKind::Element => {}
                _ => continue,
            }
            let Some(st) = self.shown(x) else {
                // 並びの途中なら、無名のセルの中で並べる
                if run.is_none() {
                    self.note_abs(b, x);
                }
                continue;
            };
            let d = st.boxs.display;
            if matches!(
                d,
                Display::TableCaption
                    | Display::TableColumnGroup
                    | Display::TableColumn
                    | Display::TableRowGroup
                    | Display::TableHeaderGroup
                    | Display::TableFooterGroup
                    | Display::TableRow
                    | Display::TableCell
            ) {
                if let Some((f, vis)) = run.take() {
                    if vis {
                        out.push(Part::Run(f, Some(x)));
                    }
                }
                out.push(Part::Node(x, d));
            } else if let Some(r) = run.as_mut() {
                r.1 = true;
            } else {
                run = Some((x, true));
            }
        }
        if let Some((f, true)) = run {
            out.push(Part::Run(f, stop));
        }
        out
    }

    fn add_cols(&self, b: &mut Build, n: NodeId, grp: Option<NodeId>, whole: bool) {
        let k = self.span(n, names::SPAN).clamp(1, MAX_COLS) as usize;
        for _ in 0..k {
            if b.g.cols.len() < MAX_COLS as usize {
                b.g.cols.push(if whole { Col { node: None, grp: Some(n) } } else { Col { node: Some(n), grp } });
            }
        }
    }

    // first から stop の手前までの兄弟を、表の中身として格子に割り当てる
    fn table_grid(&self, first: Option<NodeId>, stop: Option<NodeId>) -> Grid {
        let doc = self.doc;
        let g = Grid { cells: Vec::new(), rows: Vec::new(), groups: Vec::new(), cols: Vec::new(), ncols: 0, captions: Vec::new(), abs: Vec::new() };
        let mut b = Build { g, occ: Vec::new(), maxc: 0, anon: None };
        let items = self.table_parts(&mut b, first, stop);
        // ヘッダーは先頭、フッターは最後に置く
        let head = items.iter().position(|i| matches!(i, Part::Node(_, Display::TableHeaderGroup)));
        let foot = items.iter().position(|i| matches!(i, Part::Node(_, Display::TableFooterGroup)));
        let mut order: Vec<usize> = Vec::with_capacity(items.len());
        order.extend(head);
        order.extend((0..items.len()).filter(|&i| Some(i) != head && Some(i) != foot));
        order.extend(foot);
        for i in order {
            let (n, d) = match items[i] {
                Part::Node(n, d) => (n, d),
                Part::Run(f, stop) => {
                    self.add_loose(&mut b, f, Some(stop));
                    continue;
                }
            };
            match d {
                Display::TableCaption => b.g.captions.push(n),
                Display::TableColumnGroup => {
                    let kids: Vec<NodeId> =
                        doc.flat_children(n).filter(|&c| self.shown(c).is_some_and(|s| s.boxs.display == Display::TableColumn)).collect();
                    if kids.is_empty() {
                        self.add_cols(&mut b, n, None, true);
                    } else {
                        for k in kids {
                            self.add_cols(&mut b, k, Some(n), false);
                        }
                    }
                }
                Display::TableColumn => self.add_cols(&mut b, n, None, false),
                Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => {
                    b.anon = None;
                    let (r0, c0) = (b.g.rows.len() as u32, b.g.cells.len());
                    for part in self.table_parts(&mut b, doc.flat_first_child(n), None) {
                        match part {
                            Part::Node(c, Display::TableRow) => self.add_row(&mut b, c),
                            Part::Node(c, _) => self.add_loose(&mut b, c, None),
                            Part::Run(f, stop) => self.add_loose(&mut b, f, Some(stop)),
                        }
                    }
                    let r1 = b.g.rows.len() as u32;
                    // 行をまたぐセルは、行グループの終わりまで
                    for c in &mut b.g.cells[c0..] {
                        c.rs = c.rs.min(r1 - c.row);
                    }
                    b.occ.iter_mut().for_each(|o| *o = 0);
                    b.anon = None;
                    if r1 > r0 {
                        b.g.groups.push(Group { node: n, r0, r1 });
                    }
                }
                Display::TableRow => self.add_row(&mut b, n),
                _ => self.add_loose(&mut b, n, None),
            }
        }
        b.g.ncols = b.maxc.max(b.g.cols.len());
        if b.g.rows.is_empty() || b.g.ncols == 0 {
            // マスが 1 つもない表は、行と列の指定を見ない（CSS Tables 3 §3.1 の 3B）
            b.g.rows.clear();
            b.g.groups.clear();
            b.g.cols.clear();
            b.g.ncols = 0;
        }
        b.g
    }

    // 見える中身のないセル（空か、空白だけ）
    fn cell_empty(&self, n: NodeId) -> bool {
        self.doc.flat_children(n).all(|c| match self.doc.kind(c) {
            NodeKind::Element => false,
            NodeKind::Text => self.doc.text(c).bytes().all(|b| b.is_ascii_whitespace()),
            _ => true,
        })
    }

    fn spacing(&self, st: Style<'a>) -> (i32, i32) {
        if st.text.border_collapse == BorderCollapse::Collapse {
            (0, 0)
        } else {
            (self.px(st.text.border_spacing[0]).max(0), self.px(st.text.border_spacing[1]).max(0))
        }
    }

    fn bd(&self, st: Style<'a>, side: usize, rank: u8) -> Bd {
        let s = st.border.style[side];
        let hidden = matches!(s, LineStyle::Hidden);
        let w = if hidden || matches!(s, LineStyle::None) { 0 } else { self.px(st.border.width[side]) };
        let style = match s {
            LineStyle::Double => 8,
            LineStyle::Solid => 7,
            LineStyle::Dashed => 6,
            LineStyle::Dotted => 5,
            LineStyle::Ridge => 4,
            LineStyle::Outset => 3,
            LineStyle::Groove => 2,
            LineStyle::Inset => 1,
            _ => 0,
        };
        Bd { w, hidden, style, rank, color: argb(st.border.color[side]), vis: st.text.visibility == Visibility::Visible }
    }

    // 要素の 4 辺を、行 r0..r1・列 c0..c1 の外周に当てる
    fn put_box(&self, e: &mut Edges, st: Style<'a>, rank: u8, (r0, r1): (usize, usize), (c0, c1): (usize, usize)) {
        // rtl の表では、列の並びが逆なので、左の線は列の終わり側に付く
        let (end, start) = if e.rtl { (3, 1) } else { (1, 3) };
        e.put_h(r0, c0, c1, self.bd(st, 0, rank));
        e.put_v(r0, r1, c1, self.bd(st, end, rank));
        e.put_h(r1, c0, c1, self.bd(st, 2, rank));
        e.put_v(r0, r1, c0, self.bd(st, start, rank));
    }

    // 枠線の衝突を解く。幅、線の種類、要素の順に勝つ（hidden は最優先）
    fn collapse_edges(&self, g: &Grid, tbl: Option<Style<'a>>, rtl: bool) -> Edges {
        let (nr, nc) = (g.rows.len(), g.ncols);
        let mut e = Edges::new(nr, nc, rtl);
        if nr == 0 || nc == 0 {
            return e;
        }
        if let Some(st) = tbl {
            self.put_box(&mut e, st, 0, (0, nr), (0, nc));
        }
        // 列と列グループは、表の上下の端にも線を出せる
        let mut i = 0;
        while i < g.cols.len().min(nc) {
            if let Some(st) = g.cols[i].node.and_then(|n| self.styles.get(n)) {
                self.put_box(&mut e, st, 2, (0, nr), (i, i + 1));
            }
            if let Some(gn) = g.cols[i].grp.filter(|_| i == 0 || g.cols[i - 1].grp != g.cols[i].grp) {
                let mut j = i + 1;
                while j < g.cols.len().min(nc) && g.cols[j].grp == Some(gn) {
                    j += 1;
                }
                if let Some(st) = self.styles.get(gn) {
                    self.put_box(&mut e, st, 1, (0, nr), (i, j));
                }
                // 列グループの要素そのものが列のとき（中身の列がない）は、1 度だけ当てる
                if g.cols[i].node.is_none() {
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
        for gr in &g.groups {
            if let Some(st) = self.styles.get(gr.node) {
                self.put_box(&mut e, st, 3, (gr.r0 as usize, gr.r1 as usize), (0, nc));
            }
        }
        for (r, n) in g.rows.iter().enumerate() {
            if let Some(st) = n.and_then(|n| self.styles.get(n)) {
                self.put_box(&mut e, st, 4, (r, r + 1), (0, nc));
            }
        }
        for c in &g.cells {
            if let Some(st) = self.cell_style(&c) {
                let (r0, c0) = (c.row as usize, c.col as usize);
                self.put_box(&mut e, st, 5, (r0, (r0 + c.rs as usize).min(nr)), (c0, (c0 + c.cs as usize).min(nc)));
            }
        }
        e
    }

    /// 枠線を重ねる表の、表自身の枠の幅
    pub(crate) fn table_outer(&mut self, node: NodeId, st: Style<'a>) -> [i32; 4] {
        let g = self.table_grid(self.doc.flat_first_child(node), None);
        let rtl = crate::turn::rtl(&st.text);
        let e = self.collapse_edges(&g, Some(st), rtl);
        if rtl { e.mirrored().outer() } else { e.outer() }
    }

    // セルや列の幅の指定。割合と長さが混ざった calc() は auto と同じに扱う
    fn spec_len(&self, l: Len, total: i32) -> Option<i32> {
        match l {
            Len::Calc(_) => {
                let (a, b) = (self.len(l, 0)?, self.len(l, 64 * 1000)?);
                if a == b {
                    Some(a)
                } else if a == 0 {
                    self.len(l, total)
                } else {
                    None
                }
            }
            _ => self.len(l, total),
        }
    }

    // 列や列グループの幅。width を max-width と min-width で挟む
    fn col_px(&self, st: Style<'a>) -> Option<i32> {
        let sz = st.size;
        let w = self.abs_len(sz.width);
        let lo = self.abs_len(sz.min_width);
        if w.is_none() && lo.is_none() {
            return None;
        }
        let mut v = w.unwrap_or(0);
        if let Some(m) = self.abs_len(sz.max_width) {
            v = v.min(m);
        }
        if let Some(m) = lo {
            v = v.max(m);
        }
        Some(v.max(0))
    }

    fn cell_intrinsic(&mut self, c: &Cell, st: Style<'a>, e: Option<&Edges>) -> (i32, i32) {
        let (mut a, mut b) = if c.anon {
            match self.doc.flat_parent(c.node) {
                Some(_) => self.flow_intrinsic(st, Some(c.node), c.stop),
                None => (0, 0),
            }
        } else {
            self.intrinsic(c.node, st)
        };
        if let Some(e) = e {
            // 重ねた枠線では、セルの枠は線の半分
            let bw = e.cell(c);
            let d = bw[1] + bw[3] - self.px(st.border.width[1]) - self.px(st.border.width[3]);
            a = (a + d).max(0);
            b = (b + d).max(0);
        }
        (a, b)
    }

    fn columns(&mut self, g: &Grid, sp: i32, e: Option<&Edges>) -> Vec<ColW> {
        let mut cols = alloc::vec![ColW { min: 0, max: 0, fixed: false, pct: None }; g.ncols];
        for (i, c) in g.cols.iter().enumerate().take(g.ncols) {
            let Some(st) = c.node.or(c.grp).and_then(|n| self.styles.get(n)) else { continue };
            if let Some(w) = self.col_px(st) {
                cols[i] = ColW { min: w, max: w, fixed: true, pct: None };
            } else if let Len::Percent(_) = st.size.width {
                cols[i].pct = Some(st.size.width);
            }
        }
        for c in &g.cells {
            if c.cs == 1 {
                if let Some(st) = self.cell_style(&c) {
                    let (a, b) = self.cell_intrinsic(c, st, e);
                    let w = &mut cols[c.col as usize];
                    w.min = w.min.max(a);
                    w.max = w.max.max(b);
                    match st.size.width {
                        Len::Px(_) => w.fixed = true,
                        Len::Percent(_) => w.pct = Some(st.size.width),
                        _ => {}
                    }
                }
            }
        }
        // 複数の列にまたがるセルは、足りない分を等分する
        for c in &g.cells {
            if c.cs > 1 {
                let Some(st) = self.cell_style(&c) else { continue };
                let (a, b) = self.cell_intrinsic(c, st, e);
                let r = c.col as usize..(c.col + c.cs) as usize;
                let gaps = sp * (c.cs as i32 - 1);
                let (sa, sb) = cols[r.clone()].iter().fold((0i32, 0i32), |s, e| (s.0.saturating_add(e.min), s.1.saturating_add(e.max)));
                let (da, db) = ((a - gaps - sa).max(0) / c.cs as i32, (b - gaps - sb).max(0) / c.cs as i32);
                for w in &mut cols[r] {
                    w.min += da;
                    w.max += db;
                }
            }
        }
        for w in &mut cols {
            w.max = w.max.max(w.min);
        }
        cols
    }

    // 列の幅を total に配る。割合の列は割合で、あとは最小から最大の間で、さらに余れば幅が自動の列へ
    fn distribute(&self, cols: &[ColW], total: i32) -> Vec<i32> {
        let n = cols.len();
        let mut ws: Vec<i32> = cols.iter().map(|c| c.min).collect();
        let mut rest = total as i64;
        let mut pct = alloc::vec![false; n];
        for (i, c) in cols.iter().enumerate() {
            if let Some(l) = c.pct {
                if let Some(v) = self.len(l, total) {
                    pct[i] = true;
                    ws[i] = v.max(c.min);
                    rest -= ws[i] as i64;
                }
            }
        }
        let idx: Vec<usize> = (0..n).filter(|&i| !pct[i]).collect();
        let (smin, smax) = idx.iter().fold((0i64, 0i64), |s, &i| (s.0 + cols[i].min as i64, s.1 + cols[i].max as i64));
        // 割合の列は、ほかの列の最小幅を残した範囲に収める
        let over = (total as i64 - rest) + smin - total as i64;
        if over > 0 {
            let room: i64 = (0..n).filter(|&i| pct[i]).map(|i| (ws[i] - cols[i].min).max(0) as i64).sum();
            if room > 0 {
                let cut = over.min(room);
                for i in (0..n).filter(|&i| pct[i]) {
                    let r = (ws[i] - cols[i].min).max(0) as i64;
                    let d = (cut * r / room) as i32;
                    ws[i] -= d;
                    rest += d as i64;
                }
            }
        }
        if idx.is_empty() {
            // 割合だけの表: 余りは割合の幅に比例して配る
            let sum: i64 = ws.iter().map(|&w| w as i64).sum();
            if rest > 0 && sum > 0 {
                for w in &mut ws {
                    *w += (rest * *w as i64 / sum) as i32;
                }
            }
            return ws;
        }
        let rest = rest.max(smin);
        if rest >= smax {
            let extra = rest - smax;
            // 余りは、長さで決まっていない列の最大幅に比例して配る
            let (grow_n, gmax) = idx.iter().copied().filter(|&i| !cols[i].fixed)
                .fold((0usize, 0i64), |(n, w), i| (n + 1, w + cols[i].max as i64));
            let all = grow_n == 0;
            let (grow_n, gmax) = if all { (idx.len(), smax) } else { (grow_n, gmax) };
            for &i in &idx {
                ws[i] = cols[i].max;
                if !all && cols[i].fixed {
                    continue;
                }
                let share = if gmax > 0 { extra * cols[i].max as i64 / gmax } else { extra / grow_n as i64 };
                ws[i] = ws[i].saturating_add(share.clamp(0, LIM as i64) as i32);
            }
        } else if rest > smin {
            for &i in &idx {
                let c = &cols[i];
                ws[i] = c.min + ((c.max - c.min) as i64 * (rest - smin) / (smax - smin).max(1)) as i32;
            }
        }
        for w in &mut ws {
            *w = (*w).clamp(0, LIM);
        }
        ws
    }

    // table-layout: fixed。列の要素と 1 行目のセルの幅で決め、残りの列で等分する
    fn fixed_specs(&mut self, g: &Grid, e: Option<&Edges>, total: i32) -> Vec<Option<i32>> {
        let mut specs: Vec<Option<i32>> = alloc::vec![None; g.ncols];
        for (i, c) in g.cols.iter().enumerate().take(g.ncols) {
            if let Some(st) = c.node.or(c.grp).and_then(|n| self.styles.get(n)) {
                specs[i] = self.col_px(st).or_else(|| self.spec_len(st.size.width, total).map(|v| v.max(0)));
            }
        }
        for c in g.cells.iter().filter(|c| c.row == 0) {
            let Some(st) = self.cell_style(&c) else { continue };
            let Some(v) = self.spec_len(st.size.width, total) else { continue };
            let pad = |s: &Self, i: usize| s.len(st.size.padding[i], total).unwrap_or(0).max(0);
            let own = match e {
                Some(e) => {
                    let bw = e.cell(c);
                    bw[1] + bw[3]
                }
                None => self.px(st.border.width[1]) + self.px(st.border.width[3]),
            };
            let w = if st.boxs.box_sizing == BoxSizing::BorderBox { v } else { v + pad(self, 1) + pad(self, 3) + own };
            let (c0, c1) = (c.col as usize, ((c.col + c.cs) as usize).min(g.ncols));
            let k = (c1 - c0).max(1) as i32;
            for s in &mut specs[c0..c1] {
                if s.is_none() {
                    *s = Some((w / k).max(0));
                }
            }
        }
        specs
    }

    fn fixed_widths(&mut self, g: &Grid, e: Option<&Edges>, total: i32) -> Vec<i32> {
        let specs = self.fixed_specs(g, e, total);
        let sum: i64 = specs.iter().flatten().map(|&v| v as i64).sum();
        let unset = specs.iter().filter(|s| s.is_none()).count() as i64;
        let mut ws: Vec<i32> = specs.iter().map(|s| s.unwrap_or(0)).collect();
        if unset > 0 {
            let rest = (total as i64 - sum).max(0);
            let mut left = rest;
            let mut k = unset;
            for (w, s) in ws.iter_mut().zip(&specs) {
                if s.is_none() {
                    *w = (left / k) as i32;
                    left -= *w as i64;
                    k -= 1;
                }
            }
        } else if sum > 0 && sum < total as i64 {
            for w in &mut ws {
                *w = (*w as i64 * total as i64 / sum) as i32;
            }
        }
        ws
    }

    fn is_fixed(st: Style<'a>) -> bool {
        st.boxs.table_layout == TableLayout::Fixed && matches!(st.size.width, Len::Px(_) | Len::Percent(_) | Len::Calc(_))
    }

    // 表の（最小, 最大）の幅。own は、st が表そのものであること
    fn grid_extent(&mut self, g: &Grid, st: Style<'a>, own: bool) -> (i32, i32) {
        let (sp, _) = self.spacing(st);
        let collapse = st.text.border_collapse == BorderCollapse::Collapse;
        let e = collapse.then(|| self.collapse_edges(g, own.then_some(st), false));
        let gaps = sp.saturating_mul(g.ncols as i32 + 1).min(POS);
        if own && Self::is_fixed(st) {
            let specs = self.fixed_specs(g, e.as_ref(), 0);
            let sum = specs.iter().flatten().fold(gaps, |s, &v| s.saturating_add(v));
            return (sum, sum);
        }
        let cols = self.columns(g, sp, e.as_ref());
        cols.iter().fold((gaps, gaps), |s, c| (s.0.saturating_add(c.min), s.1.saturating_add(c.max)))
    }

    pub(crate) fn table_intrinsic(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        let g = self.table_grid(self.doc.flat_first_child(node), None);
        let (mut mn, mut mx) = self.grid_extent(&g, st, true);
        for &c in &g.captions {
            if let Some(cs) = self.styles.get(c) {
                let (a, _) = self.intrinsic_outer(c, cs);
                mn = mn.max(a);
                mx = mx.max(a);
            }
        }
        (mn, mx)
    }

    /// 表の中身を (x, y) から幅 w に並べ、高さを返す
    #[inline(never)]
    pub(crate) fn table(&mut self, node: NodeId, st: Style<'a>, x: i32, y: i32, w: i32, min_h: i32) -> (i32, i32) {
        let g = self.table_grid(self.doc.flat_first_child(node), None);
        self.table_lay(&g, st, true, x, y, w, min_h)
    }

    /// 表の外にあるセルや行の並びの中身の幅（最小, 最大）
    pub(crate) fn table_run_extent(&mut self, st: Style<'a>, first: NodeId, stop: Option<NodeId>) -> (i32, i32) {
        let g = self.table_grid(Some(first), stop);
        self.grid_extent(&g, st, false)
    }

    /// 表の外にあるセルや行（first から stop の手前まで）を、1 つの表として並べる。（幅, 高さ, 基準線）を返す
    pub(crate) fn table_run(&mut self, st: Style<'a>, first: NodeId, stop: Option<NodeId>, x: i32, y: i32, avail: i32) -> (i32, i32, i32) {
        let g = self.table_grid(Some(first), stop);
        let (mn, mx) = self.grid_extent(&g, st, false);
        let w = avail.max(mn).min(mx.max(mn)).min(POS);
        let (h, base) = self.table_lay(&g, st, false, x, y, w, 0);
        (w, h, base)
    }

    // 背景の場所を取る。tiles は、枠線の間隔があるときに区切る数
    fn bg_reserve(&mut self, st: Style<'a>, rows: (usize, usize), cols: (usize, usize), spaced: bool) -> Option<Bg<'a>> {
        if self.mute != 0 || st.text.visibility != Visibility::Visible {
            return None;
        }
        let color = argb(st.border.background_color);
        let shadows = self.shadow_counts(st).0;
        if color >> 24 == 0 && st.border.background_image == 0 && shadows == 0 {
            return None;
        }
        let mut shadow = Vec::with_capacity(shadows);
        for _ in 0..shadows {
            shadow.push(self.out.entries.len());
            self.out.entries.push(Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } });
        }
        let tiles = (rows.1 - rows.0) * (cols.1 - cols.0);
        let k = if spaced && tiles <= 4096 && color >> 24 != 0 { tiles.max(1) } else { 1 };
        let mut slots = Vec::with_capacity(k);
        for _ in 0..k {
            slots.push(self.out.entries.len());
            self.out.entries.push(Entry { top: 0, bottom: 0, item: Item::Rect { rect: Rect { x: 0, y: 0, w: 0, h: 0 }, color: 0 } });
        }
        let kids = self.inc.as_ref().map_or(0, |i| i.kids.len());
        Some(Bg { st, slots, shadow, kids, color, r0: rows.0, r1: rows.1, c0: cols.0, c1: cols.1 })
    }

    fn bg_fill(&mut self, b: &Bg<'a>, xs: &[i32], ys: &[i32], sp: i32, spv: i32) {
        let put = |s: &mut Self, slot: usize, x0: i32, y0: i32, x1: i32, y1: i32| {
            // 幅や高さが 0 のセルも、差分レイアウトで表と一緒に移動できるようにする。
            let (rect, color) = if x1 > x0 && y1 > y0 {
                (Self::px_rect(x0, y0, x1 - x0, y1 - y0), b.color)
            } else {
                (Rect { x: px_of(x0), y: px_of(y0), w: 0, h: 0 }, 0)
            };
            if let Some(e) = s.out.entries.get_mut(slot) {
                *e = Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Rect { rect, color } };
            }
        };
        if !b.shadow.is_empty() {
            let r = [xs[b.c0], ys[b.r0], xs[b.c1] - sp - xs[b.c0], ys[b.r1] - spv - ys[b.r0]];
            let items = self.shadow_items(b.st, r, &[0; 4], false);
            for (i, it) in items.into_iter().enumerate().take(b.shadow.len()) {
                self.out.entries[b.shadow[i]] = it;
            }
        }
        if b.slots.len() == 1 {
            put(self, b.slots[0], xs[b.c0], ys[b.r0], xs[b.c1] - sp, ys[b.r1] - spv);
            return;
        }
        let mut k = 0;
        for r in b.r0..b.r1 {
            for c in b.c0..b.c1 {
                put(self, b.slots[k], xs[c], ys[r], xs[c + 1] - sp, ys[r + 1] - spv);
                k += 1;
            }
        }
    }

    // 背景画像を、背景色の直後（セルの手前）へ差し込む
    fn bg_images(&mut self, b: &Bg<'a>, xs: &[i32], ys: &[i32], sp: i32, spv: i32) {
        if b.st.border.background_image == 0 || self.mute != 0 {
            return;
        }
        let (x0, y0) = (xs[b.c0], ys[b.r0]);
        let (w, h) = (xs[b.c1] - sp - x0, ys[b.r1] - spv - y0);
        if w <= 0 || h <= 0 {
            return;
        }
        let start = self.out.entries.len();
        self.upright(|s, turn| s.background_images(b.st, &BgBoxes::new(turn.quad([x0, y0, w, h]), [0; 4], [0; 4]), false, None));
        let at = b.slots.last().map_or(start, |s| s + 1);
        // 文字で切り抜く背景は、セルの文字の形を使う
        self.text_masks(start, self.out.entries.len(), at.min(start)..start);
        let k = self.out.entries.len() - start;
        if k == 0 || at >= start {
            return;
        }
        self.out.entries[at..].rotate_right(k);
        let k32 = k as u32;
        if let Some(i) = self.inc.as_mut() {
            i.moved(b.kids, k32);
        }
    }

    // 重ねた枠線を描く。縦の線を先に、横の線を交点まで伸ばして描く
    fn paint_edges(&mut self, e: &Edges, xs: &[i32], ys: &[i32]) {
        let (nr, nc) = (e.nr, e.nc);
        if nr == 0 || nc == 0 || ys.len() < nr + 1 {
            return;
        }
        let shown = |b: &Bd| b.w > 0 && !b.hidden && b.vis && b.color >> 24 != 0;
        for c in 0..=nc {
            let mut r = 0;
            while r < nr {
                let b = e.v[r * (nc + 1) + c];
                let mut r1 = r + 1;
                while r1 < nr && same_line(&e.v[r1 * (nc + 1) + c], &b) {
                    r1 += 1;
                }
                if shown(&b) {
                    let x = xs[c] - (b.w / 2);
                    self.rect(x, ys[r], b.w, ys[r1] - ys[r], b.color);
                }
                r = r1;
            }
        }
        // 交点の縦の線の太さ
        let vat = |r: usize, c: usize| -> i32 {
            let up = if r > 0 { e.v[(r - 1) * (nc + 1) + c].w } else { 0 };
            let down = if r < nr { e.v[r * (nc + 1) + c].w } else { 0 };
            up.max(down)
        };
        for r in 0..=nr {
            let mut c = 0;
            while c < nc {
                let b = e.h[r * nc + c];
                let mut c1 = c + 1;
                while c1 < nc && same_line(&e.h[r * nc + c1], &b) {
                    c1 += 1;
                }
                if shown(&b) {
                    let y = ys[r] - (b.w / 2);
                    let (l, rr) = (vat(r, c) / 2, vat(r, c1) / 2);
                    self.rect(xs[c] - l, y, xs[c1] - xs[c] + l + rr, b.w, b.color);
                }
                c = c1;
            }
        }
    }

    // 行 r の手前にあった、流れから外した子を、その場所に登録する
    fn table_abs(&mut self, g: &Grid, ai: &mut usize, r: u32, x: i32, y: i32) {
        while let Some(&(node, _)) = g.abs.get(*ai).filter(|a| a.1 <= r) {
            *ai += 1;
            if let Some(st) = self.styles.get(node) {
                self.abs.push(AbsItem { node, x, y, grid_size: None, flex_size: None, lean: None, fixed: st.boxs.position == Position::Fixed, mute: self.mute != 0, top: self.doc.top_layer(node).map_or(0, |i| i as u32 + 1), rtl: false, up: false, icb: u32::MAX });
            }
        }
    }

    // 表の高さの指定が中身より高いなら、行の高さが分かってから、足りない分を行に配って並べ直す
    fn table_lay(&mut self, g: &Grid, st: Style<'a>, own: bool, x: i32, y: i32, w: i32, min_h: i32) -> (i32, i32) {
        if min_h <= 0 || g.rows.is_empty() {
            let (h, _, b) = self.table_pass(g, st, own, x, y, w, None);
            return (h, b);
        }
        let start = self.snapshot();
        let (h, rows, base) = self.table_pass(g, st, own, x, y, w, None);
        if h >= min_h || !self.may_redo() {
            self.release(start);
            return (h, base);
        }
        let sum: i64 = rows.iter().map(|&r| r as i64).sum();
        let extra = (min_h - h) as i64;
        let mut left = extra;
        let mut grow: Vec<i32> = rows
            .iter()
            .map(|&r| {
                let v = if sum > 0 { extra * r as i64 / sum } else { extra / rows.len() as i64 };
                left -= v;
                v as i32
            })
            .collect();
        if let Some(l) = grow.last_mut() {
            *l += left as i32;
        }
        self.rewind(&start);
        let (h, _, base) = self.table_pass(g, st, own, x, y, w, Some(&grow));
        self.release(start);
        (h, base)
    }

    // 並べて（高さ, 行ごとの高さ）を返す。grow は行ごとに足す高さ
    #[inline(never)]
    fn table_pass(&mut self, g: &Grid, st: Style<'a>, own: bool, x: i32, y: i32, w: i32, grow: Option<&[i32]>) -> (i32, Vec<i32>, i32) {
        let (sp, spv) = self.spacing(st);
        let collapse = st.text.border_collapse == BorderCollapse::Collapse;
        let rtl = crate::turn::rtl(&st.text);
        let edges = if collapse { Some(self.collapse_edges(g, own.then_some(st), rtl)) } else { None };
        let n = g.ncols;
        // 列の幅
        let total = (w - sp.saturating_mul(n as i32 + 1).min(POS)).max(0);
        let mut widths = if own && Self::is_fixed(st) {
            self.fixed_widths(g, edges.as_ref(), total)
        } else {
            let cols = self.columns(g, sp, edges.as_ref());
            self.distribute(&cols, total)
        };
        // direction: rtl の表は、列を右から並べる。ここから先は見た目の列順
        let edges = if rtl { edges.map(|e| e.mirrored()) } else { edges };
        if rtl {
            widths.reverse();
        }
        // 論理の列の範囲を、見た目の列の範囲にする
        let mc = |a: usize, b: usize| if rtl { (n - b, n - a) } else { (a, b) };
        let mut xs: Vec<i32> = Vec::with_capacity(n + 1);
        let mut cx = x + sp;
        for &cw in &widths {
            xs.push(cx);
            cx = cl(cx.saturating_add(cw + sp));
        }
        xs.push(cx);

        let mut cur = y;
        let caption = |s: &mut Self, cur: &mut i32, side: CaptionSide| {
            for &c in &g.captions {
                let Some(cs) = s.styles.get(c) else { continue };
                if cs.text.caption_side != side {
                    continue;
                }
                let cx = Ctx { x, w, y: *cur, pending: Margin::ZERO, top_escape: false, h: UNSET };
                let out = s.layout_box(c, cs, &cx, &BoxOpt { bfc: true, ..BoxOpt::BLOCK });
                *cur = cl(out.y.saturating_add(out.h).saturating_add(out.mb.value()));
            }
        };
        caption(self, &mut cur, CaptionSide::Top);

        let nrows = g.rows.len() as u32;
        let spaced = sp > 0 || spv > 0;
        // 列と列グループの背景。高さは行を並べてから入れる
        let mut bgs: Vec<Bg> = Vec::new();
        let mut i = 0;
        while i < g.cols.len().min(n) {
            let Some(gn) = g.cols[i].grp else {
                i += 1;
                continue;
            };
            let mut j = i + 1;
            while j < g.cols.len().min(n) && g.cols[j].grp == Some(gn) {
                j += 1;
            }
            if let Some(b) = self.styles.get(gn).and_then(|s| self.bg_reserve(s, (0, nrows as usize), mc(i, j), spaced)) {
                bgs.push(b);
            }
            i = j;
        }

        let mut i = 0;
        while i < g.cols.len().min(n) {
            if let Some(b) = g.cols[i].node.and_then(|c| self.styles.get(c)).and_then(|s| self.bg_reserve(s, (0, nrows as usize), mc(i, i + 1), spaced)) {
                bgs.push(b);
            }
            i += 1;
        }
        let mut heights: Vec<i32> = Vec::new();
        // position されたセルや行があれば、重ねた枠線もその上に描く（枠線はセルと一緒に動くので）
        let mut positioned = false;
        let mut first_base = UNSET;
        let mut open: Vec<Placed> = Vec::new();
        let mut ys: Vec<i32> = Vec::with_capacity(nrows as usize + 1);
        let mut ci = 0;
        let mut gi = 0;
        let mut ai = 0;
        cur += spv;
        for r in 0..nrows {
            let row_st = g.rows[r as usize].and_then(|n| self.styles.get(n));
            let row_y = snap(cur);
            self.table_abs(g, &mut ai, r, x + sp, row_y);
            ys.push(row_y);
            if let Some(gr) = g.groups.get(gi).filter(|gr| gr.r0 == r) {
                gi += 1;
                if let Some(b) = self.styles.get(gr.node).and_then(|s| self.bg_reserve(s, (gr.r0 as usize, gr.r1 as usize), (0, n), spaced)) {
                    bgs.push(b);
                }
            }
            if let Some(b) = row_st.and_then(|s| self.bg_reserve(s, (r as usize, r as usize + 1), (0, n), spaced)) {
                bgs.push(b);
            }
            // visibility: collapse の行は、高さを持たない
            let hidden = row_st.is_some_and(|s| s.text.visibility == Visibility::Collapse);
            if hidden {
                self.mute += 1;
            }
            let row_h0 = row_st.and_then(|s| self.abs_len(s.size.height)).unwrap_or(0);
            let (snap0, ci0, open0) = (self.snapshot(), ci, open.len());
            let mut force: Option<i32> = None;
            let mut row_h;
            let mut rowbase;
            loop {
                row_h = row_h0;
            while ci < g.cells.len() && g.cells[ci].row == r {
                let c = g.cells[ci];
                ci += 1;
                let Some(cst) = self.cell_style(&c) else { continue };
                positioned |= cst.boxs.position != Position::Static || row_st.is_some_and(|s| s.boxs.position != Position::Static);
                if c.col as usize >= n {
                    continue;
                }
                let (c0, c1) = mc(c.col as usize, ((c.col + c.cs) as usize).min(n));
                let cw = xs[c1] - xs[c0] - sp;
                let mut opt = BoxOpt::fixed(cw);
                if let Some(f) = force {
                    if c.rs == 1 && !c.anon {
                        opt.force_h = f;
                    }
                }
                if let Some(e) = &edges {
                    // 重ねた枠線は、半分の幅をセルの枠にして、線そのものは表が描く
                    opt.bw = Some(e.cell(&Cell { col: c0 as u32, cs: (c1 - c0) as u32, ..c }));
                    opt.skip = 15;
                }
                let cx = Ctx { x: xs[c0], w: cw, y: row_y, pending: Margin::ZERO, top_escape: false, h: UNSET };
                // empty-cells: hide は、中身のないセルの背景と枠線を描かない（枠線を離す表だけ）
                let hide = !c.anon && !collapse && cst.text.empty_cells == EmptyCells::Hide && self.cell_empty(c.node);
                if hide {
                    self.mute += 1;
                }
                self.pct_miss.set(false);
                let out = if c.anon { self.anon_cell(&c, cst, &cx) } else { self.cell_box(c.node, cst, &cx, &opt) };
                // セル自身の高さが割合なら、決まっていない高さとして扱う
                let pct = self.pct_miss.get() && !c.anon && c.rs == 1 && !matches!(cst.size.height, Len::Percent(_));
                if hide {
                    self.mute -= 1;
                }
                let to = self.mark();
                let end_row = (r + c.rs - 1).min(nrows - 1);
                let aligned = c.rs == 1 && !matches!(cst.boxs.vertical_align, VerticalAlign::Middle | VerticalAlign::Top | VerticalAlign::Bottom);
                let base = if aligned && out.baseline != UNSET { out.baseline } else { UNSET };
                if c.rs == 1 {
                    row_h = row_h.max(out.h);
                }
                open.push(Placed { cell: ci - 1, out, to, end_row, base, pct });
            }
            // 基線にそろえるセルの、共通の基線
            rowbase = open.iter().filter(|p| p.end_row == r && p.base != UNSET).map(|p| p.base).max();
            if let Some(rb) = rowbase {
                for p in open.iter().filter(|p| p.end_row == r && p.base != UNSET) {
                    row_h = row_h.max(rb - p.base + p.out.h);
                }
            }
            // この行で終わるセルに合わせて行を広げてから、高さをそろえる
            for p in &open {
                if p.end_row == r {
                    row_h = row_h.max(p.out.h - (row_y - p.out.y));
                }
            }
                // 割合の高さを使うセルは、行の高さが決まってから、その高さで並べ直す
                let target = snap(row_h + grow.map_or(0, |g| g[r as usize]));
                if force.is_none() && !hidden && open[open0..].iter().any(|p| p.pct && p.out.h < target - (row_y - p.out.y)) && self.may_redo() {
                    self.rewind(&snap0);
                    ci = ci0;
                    open.truncate(open0);
                    force = Some(target);
                    continue;
                }
                break;
            }
            self.release(snap0);
            if r == 0 {
                // 表の基線は、1 行目の基線
                first_base = rowbase.map_or(UNSET, |b| row_y + b);
            }
            let row_h = if hidden { 0 } else { snap(row_h + grow.map_or(0, |g| g[r as usize])) };
            heights.push(row_h);
            // 1 行目に基線がなければ、いちばん下のセルの内容の下端（CSS 2 §17.5.3）
            let mut low = UNSET;
            let mut i = 0;
            while i < open.len() {
                let p = open[i];
                if p.end_row != r {
                    i += 1;
                    continue;
                }
                open.swap_remove(i);
                let c = g.cells[p.cell];
                let Some(cst) = self.cell_style(&c) else { continue };
                let full = row_y + row_h - p.out.y;
                let dy = match cst.boxs.vertical_align {
                    _ if p.base != UNSET => rowbase.unwrap_or(0) - p.base,
                    VerticalAlign::Middle => (full - p.out.h) / 2,
                    VerticalAlign::Bottom => full - p.out.h,
                    _ => 0,
                };
                if dy > 0 {
                    self.shift(p.out.from, p.to, 0, snap(dy));
                }
                if first_base == UNSET && r == 0 {
                    let edge = if c.anon { 0 } else { self.len(cst.size.padding[2], w).unwrap_or(0).max(0) + p.out.bw[2] };
                    low = low.max(row_y + row_h - edge);
                }
                if !c.anon {
                    self.deco_child(c.node, &p.out, cst, [p.out.x, p.out.y, p.out.w, full]);
                }
            }
            if low != UNSET {
                first_base = low;
            }
            if hidden {
                self.mute -= 1;
            }
            cur = cl(row_y + cl(row_h) + if hidden { 0 } else { spv });
        }
        self.table_abs(g, &mut ai, u32::MAX, x + sp, cur);
        ys.push(snap(cur));
        for b in &bgs {
            self.bg_fill(b, &xs, &ys, sp, spv);
        }
        // 背景画像は後ろの項目から差し込む（前の項目の場所を動かさない）
        for b in bgs.iter().rev() {
            self.bg_images(b, &xs, &ys, sp, spv);
        }
        if let Some(e) = &edges {
            let at = if positioned { Some(self.stack_begin(Item::Pos { len: 0, node: 0, late: false })) } else { None };
            self.paint_edges(e, &xs, &ys);
            if let Some(at) = at {
                self.mark_end(at);
            }
        }
        caption(self, &mut cur, CaptionSide::Bottom);
        ((cur - y).max(0), heights, first_base)
    }

    // 無名のセル。枠も余白もなく、中身の兄弟を並べる
    fn anon_cell(&mut self, c: &Cell, st: Style<'a>, cx: &Ctx) -> BoxOut {
        let from = self.mark();
        let (fbase, fmark) = (self.float_base, self.floats.len());
        self.float_base = fmark;
        let mut fl = Flow::new(cx.x, cx.w, cx.y, false);
        if let Some(p) = self.doc.flat_parent(c.node) {
            self.flow(p, st, Some(c.node), c.stop, &mut fl, false);
        }
        fl.y += fl.pending.value();
        let mut h = fl.y - cx.y;
        // 回り込みを包む
        for f in self.floats.get(fmark..).unwrap_or(&[]) {
            h = h.max(f.y1 - cx.y);
        }
        self.floats.truncate(fmark);
        self.float_base = fbase;
        let h = h.clamp(0, POS);
        BoxOut {
            x: cx.x,
            y: cx.y,
            w: cx.w,
            h,
            mt: Margin::ZERO,
            mb: Margin::ZERO,
            ml: 0,
            mr: 0,
            empty: false,
            baseline: if fl.first_base != UNSET { fl.first_base - cx.y } else { UNSET },
            from,
            deco: 0,
            bw: [0; 4],
            lines: incr::NO_OVER,
        }
    }

    // セル。余白は使わない
    fn cell_box(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt) -> BoxOut {
        let mut out = self.layout_box(node, st, cx, opt);
        if out.y != cx.y || out.x != cx.x {
            // margin の分を戻す
            let to = self.mark();
            self.shift(out.from, to, cx.x - out.x, cx.y - out.y);
            out.x = cx.x;
            out.y = cx.y;
        }
        out
    }
}
