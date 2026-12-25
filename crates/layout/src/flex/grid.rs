// Grid は flex と子の収集・order・匿名ボックスの処理を共有する。
mod lanes;
pub(crate) use lanes::{MAX_LOOKS, MAX_SPREAD};

use super::*;
use engine::css::{Breadth, GridAutoFlow, GridLine, RepeatCount, Track, TrackSize};

const MAX_GRID_COLS: usize = 64;

// トラックの大きさの指定の種類
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sz {
    Fixed,
    Fr,
    Auto,
    Min,
    Max,
    Fit,
}

#[derive(Clone, Copy)]
struct Band {
    min_k: Sz,
    max_k: Sz,
    // Fixed の下限と上限（Fit は引数）
    min_len: i32,
    max_len: i32,
    fr: i32,
    // 基準サイズと成長限界（LIM は無限）
    base: i32,
    limit: i32,
    collapsed: bool,
}

impl Band {
    const AUTO: Self = Self { min_k: Sz::Auto, max_k: Sz::Auto, min_len: 0, max_len: 0, fr: 0, base: 0, limit: 0, collapsed: false };
    fn intrinsic_min(&self) -> bool {
        matches!(self.min_k, Sz::Auto | Sz::Min | Sz::Max)
    }
}

// サイズ決定に渡す子（またぐ範囲と、余白まで含めた寄与）
#[derive(Clone, Copy)]
pub(crate) struct SzItem {
    start: usize,
    span: usize,
    // 最小寄与（min-width: auto の自動最小）と、flex トラックをまたぐときの最小寄与
    min: i32,
    smin: i32,
    minc: i32,
    maxc: i32,
    // 0 でなければ、置く場所が並べるまで決まらない。start からこの数のトラックの、どこにでも置かれうる
    room: usize,
}

impl SzItem {
    const ZERO: Self = Self { start: 0, span: 1, min: 0, smin: 0, minc: 0, maxc: 0, room: 0 };

    // 大きい方の寄与
    fn max(self, o: &SzItem) -> SzItem {
        SzItem { min: self.min.max(o.min), smin: self.smin.max(o.smin), minc: self.minc.max(o.minc), maxc: self.maxc.max(o.maxc), ..self }
    }


    // n 個のトラックの subgrid の中の子に、subgrid の余白と枠線（始まり head、終わり tail）と、間隔の差 gap を足す
    fn pad(&mut self, n: usize, [head, tail, gap]: [i32; 3]) {
        let add = if self.room > 0 {
            // どこに置かれても足りるように、両方の端の分を足す
            head.max(gap) + tail.max(gap)
        } else {
            (if self.start == 0 { head } else { gap }) + if self.start + self.span == n { tail } else { gap }
        };
        for v in [&mut self.min, &mut self.smin, &mut self.minc, &mut self.maxc] {
            *v = (*v + add).max(0);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Definite(i32),
    Min,
    Max,
}

// 明示された格子の外では grid-auto-columns / rows の並びを繰り返す。
fn extend_tracks(bands: &mut Vec<Band>, count: usize, implicit: &[Band]) {
    let start = bands.len();
    for i in start..count {
        bands.push(implicit.get((i - start) % implicit.len().max(1)).copied().unwrap_or(Band::AUTO));
    }
}

/// subgrid に渡す、親のトラック（1 つの軸）
#[derive(Clone, PartialEq)]
pub(crate) struct SubAxis {
    /// 線の名前。トラックの数 + 1。空なら、親が箱を積む軸（grid-lanes）
    pub lines: Vec<Vec<alloc::string::String>>,
    /// トラックの端（中身の箱の始まりから）。大きさが決まる前は空
    pub edges: Vec<(i32, i32)>,
    /// 親のトラックの間隔
    pub gap: i32,
}

/// 列と行。subgrid でない軸は None
#[derive(Clone, Default, PartialEq)]
pub(crate) struct SubGrid(pub [Option<SubAxis>; 2]);

#[derive(Clone, Copy)]
struct GCell {
    item: usize,
    row: usize,
    col: usize,
    cs: usize,
    rs: usize,
    /// 置く場所が、並べるまで決まらない（grid-lanes の自動配置）
    free: bool,
}

struct GridPlan {
    cells: Vec<GCell>,
    cols: Vec<Band>,
    rows: Vec<Band>,
    gx: i32,
    gy: i32,
    col_lines: Vec<Vec<alloc::string::String>>,
    row_lines: Vec<Vec<alloc::string::String>>,
    explicit: (usize, usize),
    /// 箱を積む軸（grid-lanes）
    stack: Option<usize>,
}

// 固定の上限か下限
fn band_size(b: &Band) -> i32 {
    if b.max_k == Sz::Fixed { b.max_len.max(b.min_len) } else { b.min_len }
}

// auto repeat の数を決めるときのトラックの大きさ（固定の上限、固定の下限、中身から見積もった大きさの順。0 は 1px）
fn rep_size(b: Band, guess: Option<i32>) -> i32 {
    match guess {
        _ if b.max_k == Sz::Fixed => b.max_len,
        Some(v) if b.min_k != Sz::Fixed => v,
        _ => b.min_len,
    }
    .max(64)
}

impl<'a> Lay<'a> {
    // 並びを most 個まで展開して（トラック, 各線の名前）にする。auto-fill / auto-fit は 1 つだけ展開する。
    // guess は、その中のトラックの見積もり。fill は base が決まらないときの広さで、正なら超えない数、負なら満たす数にする
    fn grid_tracks(&self, id: u32, base: Option<i32>, gap: i32, fill: i32, guess: &[i32], most: usize) -> (Vec<Band>, Vec<Vec<u32>>) {
        let length = |l| {
            match base {
                Some(v) => self.len(l, v),
                None => self.abs_len(l),
            }
            .map(|v| v.max(0))
        };
        let band = |t: TrackSize| {
            let mut b = Band::AUTO;
            match t.min {
                Breadth::Length(l) => {
                    if let Some(v) = length(l) {
                        (b.min_k, b.min_len) = (Sz::Fixed, v);
                    }
                }
                Breadth::MinContent => b.min_k = Sz::Min,
                Breadth::MaxContent => b.min_k = Sz::Max,
                _ => {}
            }
            match t.max {
                Breadth::Fr(f) => (b.max_k, b.fr) = (Sz::Fr, f),
                Breadth::Length(l) => {
                    if let Some(v) = length(l) {
                        (b.max_k, b.max_len) = (Sz::Fixed, v);
                    }
                }
                Breadth::MinContent => b.max_k = Sz::Min,
                Breadth::MaxContent => b.max_k = Sz::Max,
                Breadth::FitContent(l) => match length(l) {
                    Some(v) => (b.max_k, b.max_len) = (Sz::Fit, v),
                    None => b.max_k = Sz::Max,
                },
                _ => {}
            }
            // 固定の上限より下限が大きければ、上限を下限に合わせる
            if b.max_k == Sz::Fixed {
                b.max_len = b.max_len.max(b.min_len);
            }
            b
        };
        // 回数つきの repeat は展開し、auto repeat は位置だけ覚える。
        let mut seq: Vec<Track> = Vec::new();
        let mut auto: Option<(usize, Vec<Track>, bool)> = None;
        let mut tracks = self.styles.tracks(id).iter();
        let mut sizes = 0usize;
        while let Some(t) = tracks.next() {
            match *t {
                Track::Size(_) => {
                    seq.push(*t);
                    sizes += 1;
                }
                Track::LineName(_) => seq.push(*t),
                Track::Subgrid | Track::Line => return (Vec::new(), alloc::vec![Vec::new()]),
                Track::Repeat(count, n) => {
                    let body: Vec<Track> = tracks.by_ref().take(n as usize).copied().collect();
                    let per = body.iter().filter(|t| matches!(t, Track::Size(_))).count();
                    if per == 0 {
                        continue;
                    }
                    match count {
                        RepeatCount::Count(n) => {
                            for _ in 0..n.min(most as u32) {
                                seq.extend_from_slice(&body);
                                sizes += per;
                                if sizes >= most {
                                    break;
                                }
                            }
                        }
                        _ => auto = Some((seq.len(), body, matches!(count, RepeatCount::AutoFit))),
                    }
                }
            }
            if sizes >= most {
                break;
            }
        }
        let mut fit_from = usize::MAX;
        let mut fit_len = 0;
        if let Some((at, body, fit)) = auto {
            let fixed: i64 = seq.iter().filter_map(|t| if let Track::Size(t) = t { Some(i64::from(band_size(&band(*t)) + gap)) } else { None }).sum();
            let mut room = base.unwrap_or(fill.abs()) as i64 + gap as i64 - fixed;
            let sizes = body.iter().filter_map(|t| if let Track::Size(t) = t { Some(band(*t)) } else { None });
            let one: i64 = sizes.enumerate().map(|(i, b)| i64::from(rep_size(b, guess.get(i).copied()) + gap)).sum();
            let per = body.iter().filter(|t| matches!(t, Track::Size(_))).count();
            if base.is_none() && fill < 0 {
                room += one - 1;
            }
            let times = (room / one.max(1)).clamp(1, (most / per.max(1)).max(1) as i64) as usize;
            let mut ins = Vec::with_capacity(body.len() * times);
            for _ in 0..times {
                ins.extend_from_slice(&body);
            }
            seq.splice(at..at, ins);
            if fit {
                fit_from = seq[..at].iter().filter(|t| matches!(t, Track::Size(_))).count();
                fit_len = per * times;
            }
        }
        let mut bands = Vec::new();
        let mut names: Vec<Vec<u32>> = Vec::new();
        let mut pending = Vec::new();
        for t in seq {
            match t {
                Track::Size(t) => {
                    let mut b = band(t);
                    b.collapsed = bands.len() >= fit_from && bands.len() < fit_from + fit_len;
                    bands.push(b);
                    names.push(core::mem::take(&mut pending));
                }
                Track::LineName(n) => pending.push(n),
                _ => {}
            }
            if bands.len() >= most {
                break;
            }
        }
        names.push(pending);
        (bands, names)
    }
    // subgrid が自分で付けた線の名前
    fn sub_names(&self, id: u32, count: usize) -> Vec<Vec<u32>> {
        let name = |t: &Track| if let Track::LineName(n) = *t { Some(n) } else { None };
        let lines = |part: &[Track]| part.split(|t| *t == Track::Line).skip(1).map(|line| line.iter().filter_map(name).collect()).collect::<Vec<Vec<u32>>>();
        let (head, body, tail) = engine::css::subgrid_parts(self.styles.tracks(id).get(1..).unwrap_or_default());
        let (mut out, body, tail) = (lines(head), lines(body), lines(tail));
        let times = count.saturating_sub(out.len() + tail.len()) / body.len().max(1);
        for _ in 0..times {
            out.extend_from_slice(&body);
        }
        out.extend(tail);
        out.truncate(count);
        out
    }

    // 子 it の、この軸が subgrid か
    fn wants_sub(&self, it: &FItem<'a>, axis: usize) -> bool {
        let id = [it.st.grid.template_columns, it.st.grid.template_rows][axis];
        let display = it.st.boxs.display;
        it.el && display.is_grid() && !Self::independent(it.st) && (!display.is_lanes() || lanes::axis_of(it.st) == axis) && self.styles.tracks(id).first() == Some(&Track::Subgrid)
    }

    // 子 it が、この軸で親の同じ軸のトラックを使うか
    fn is_sub(&self, it: &FItem<'a>, axis: usize) -> bool {
        self.wants_sub(it, axis) && self.axes_of(it.node, it.st) == self.styles.1
    }

    // 子の軸に重なる親の軸と、向きが逆か
    fn sub_axis(&self, st: Style<'a>, it: &FItem<'a>, axis: usize) -> (usize, bool) {
        let axes = self.axes_of(it.node, it.st);
        if axes == self.styles.1 {
            return (axis, false);
        }
        let sign = |s: Style<'a>| if crate::turn::rtl(&s.text) { -1 } else { 1 };
        let (x, y) = crate::turn::Turn::between(axes, self.styles.1).way(if axis == 0 { (sign(it.st), 0) } else { (0, 1) });
        if x != 0 { (0, x * sign(st) < 0) } else { (1, y < 0) }
    }

    // 余白と枠線（軸の始まりと終わり）。w は包含ブロックの幅
    fn sub_inset(&self, st: Style<'a>, axis: usize, w: i32) -> (i32, i32) {
        let rtl = axis == 0 && crate::turn::rtl(&st.text);
        let side = |i: usize| self.len(st.size.margin[i], w).unwrap_or(0) + self.len(st.size.padding[i], w).unwrap_or(0).max(0) + self.px(st.border.width[i]);
        let (a, b) = (side([3, 0][axis]), side([1, 2][axis]));
        if rtl { (b, a) } else { (a, b) }
    }

    // subgrid の子に渡すトラック。w は領域の幅、ends は親のトラックの端
    #[inline(never)]
    fn sub_grid(&self, st: Style<'a>, it: &FItem<'a>, plan: &GridPlan, c: &GCell, w: i32, ends: [Option<&Axis>; 2]) -> SubGrid {
        let mut out = SubGrid::default();
        for own_axis in 0..2 {
            if !self.wants_sub(it, own_axis) {
                continue;
            }
            // 直交する子の列は、親の行が決まるまで決まらない
            let (axis, back) = self.sub_axis(st, it, own_axis);
            if plan.stack == Some(axis) {
                out.0[own_axis] = Some(SubAxis { lines: Vec::new(), edges: Vec::new(), gap: [plan.gx, plan.gy][axis] });
                continue;
            }
            if axis != own_axis && ends[axis].is_none() {
                continue;
            }
            let (from, n) = [(c.col, c.cs), (c.row, c.rs)][axis];
            let lines = [&plan.col_lines, &plan.row_lines][axis];
            // 置く場所の決まらない子は、線の名前を受け継がない
            let mut lines: Vec<_> = (from..=from + n).map(|i| lines.get(i).filter(|_| !c.free).cloned().unwrap_or_default()).collect();
            let mut edges = Vec::new();
            if let Some(ends) = ends[axis] {
                let (start, size) = ends.span(from, n);
                let (head, tail) = self.sub_inset(it.st, axis, w);
                let own = [it.st.flex.column_gap, it.st.flex.row_gap][own_axis];
                let own = if own == Len::Normal { None } else { self.len(own, [size, 0][own_axis]) };
                for i in from..from + n {
                    edges.push((ends.edges[i].0 - start - head, ends.edges[i].1 - start - head));
                }
                // 間隔が親と違えば、線を中心に広げるか縮める
                for i in 1..n {
                    let (a, b) = (edges[i - 1].1, edges[i].0);
                    if let Some(own) = own.filter(|_| b > a || own != Some(0)) {
                        let d = (own.max(0) - (b - a)) / 2;
                        edges[i - 1].1 = a - d;
                        edges[i].0 = b + d;
                    }
                }
                edges[0].0 = 0;
                edges[n - 1].1 = size - head - tail;
                for e in &mut edges {
                    e.1 = e.1.max(e.0);
                }
                if back {
                    let end = edges[n - 1].1;
                    edges.reverse();
                    for e in &mut edges {
                        *e = (end - e.1, end - e.0);
                    }
                }
            }
            if back {
                lines.reverse();
            }
            out.0[own_axis] = Some(SubAxis { lines, edges, gap: [plan.gx, plan.gy][axis] });
        }
        out
    }

    // 線の名前の表。明示された格子の線ごとに、名前と領域から決まる名前を持つ。
    #[inline(never)]
    fn grid_line_names(&self, mut ids: Vec<Vec<u32>>, explicit: usize, areas: &[engine::css::GridArea], col: bool) -> Vec<Vec<alloc::string::String>> {
        use alloc::string::String;
        ids.resize(explicit + 1, Vec::new());
        let mut out: Vec<Vec<String>> = ids.iter().map(|v| v.iter().map(|&n| String::from(self.styles.string(n))).collect()).collect();
        for ar in areas.iter().skip(1) {
            let (a, b) = if col { ar.columns } else { ar.rows };
            let name = self.styles.string(ar.name);
            if (a as usize) <= explicit {
                out[a as usize].push(alloc::format!("{name}-start"));
            }
            // subgrid からはみ出す領域は、端の線で終わる
            if (a as usize) < explicit {
                out[(b as usize).min(explicit)].push(alloc::format!("{name}-end"));
            }
        }
        out
    }
    // 名前が name の線の番号。from 以降（または以前）で n 番目。足りない分は暗黙の線がその名前を持つとみなす。
    fn named_line(&self, lines: &[Vec<alloc::string::String>], name: &str, n: i32, explicit: usize, from: Option<i32>, forward: bool) -> i32 {
        let has = |i: usize| lines.get(i).is_some_and(|v| v.iter().any(|s| s == name));
        let mut found = 0;
        let mut at = None;
        if forward {
            let lo = from.map_or(0, |f| f + 1).max(0) as usize;
            for i in lo..=explicit {
                if has(i) {
                    found += 1;
                    if found == n {
                        at = Some(i as i32);
                        break;
                    }
                }
            }
            at.unwrap_or(explicit as i32 + (n - found))
        } else {
            let hi = from.map_or(explicit as i32 + 1, |f| f);
            for i in (0..hi.clamp(0, explicit as i32 + 1) as usize).rev() {
                if has(i) {
                    found += 1;
                    if found == n {
                        at = Some(i as i32);
                        break;
                    }
                }
            }
            at.unwrap_or(-(n - found))
        }
    }
    // 線の指定から（始まりの線, 終わりの線, またぐ数）。線の番号は 0 始まりで、負や範囲外もありうる。
    fn grid_lines(&self, a: GridLine, b: GridLine, explicit: usize, lines: &[Vec<alloc::string::String>]) -> (Option<i32>, Option<i32>, usize) {
        let line = |l: GridLine, end: bool| -> Option<i32> {
            match l {
                GridLine::Line(n, name) if name == u32::MAX => Some(if n > 0 { n - 1 } else { explicit as i32 + 1 + n }),
                GridLine::Line(n, name) => {
                    let name = self.styles.string(name);
                    Some(if n > 0 { self.named_line(lines, name, n, explicit, None, true) } else { self.named_line(lines, name, -n, explicit, None, false) })
                }
                GridLine::Named(name) => {
                    let name = self.styles.string(name);
                    let area = alloc::format!("{name}{}", if end { "-end" } else { "-start" });
                    let has = |s: &str| lines.iter().position(|v| v.iter().any(|x| x == s));
                    Some(match has(&area).or_else(|| has(name)) {
                        Some(i) => i as i32,
                        None => explicit as i32 + 1,
                    })
                }
                _ => None,
            }
        };
        let span = |l: GridLine| match l {
            GridLine::Span(n, name) => Some((n.clamp(1, 1000) as i32, name)),
            _ => None,
        };
        let (s0, e0) = (line(a, false), line(b, true));
        // span の長さ分だけ、反対側の線から数える
        let by = |n: i32, name: u32, from: i32, forward: bool| -> i32 {
            if name == u32::MAX {
                if forward { from + n } else { from - n }
            } else {
                let at = self.named_line(lines, self.styles.string(name), n, explicit, Some(from), forward);
                if forward { at.max(from + 1) } else { at.min(from - 1) }
            }
        };
        match (s0, e0) {
            (Some(s), Some(e)) => (Some(s), Some(e), (e - s).unsigned_abs().max(1) as usize),
            (Some(s), None) => match span(b) {
                Some((n, name)) => {
                    let e = by(n, name, s, true);
                    (Some(s), Some(e), (e - s) as usize)
                }
                None => (Some(s), None, 1),
            },
            (None, Some(e)) => match span(a) {
                Some((n, name)) => {
                    let s = by(n, name, e, false);
                    (Some(s), Some(e), (e - s) as usize)
                }
                None => (None, Some(e), 1),
            },
            (None, None) => (None, None, span(a).or(span(b)).map_or(1, |(n, _)| n as usize)),
        }
    }
    // 線の指定から（始まりの番号, またぐ数）。始まりが決まらなければ None。fenced（subgrid）なら、範囲の外の線は端の線にする
    fn grid_span(&self, a: GridLine, b: GridLine, explicit: usize, lines: &[Vec<alloc::string::String>], fenced: bool) -> (Option<usize>, usize) {
        let end = |v: i32| v.clamp(0, explicit as i32);
        match self.grid_lines(a, b, explicit, lines) {
            (Some(s), Some(e), _) if fenced => (Some(end(s.min(e)) as usize), (end(s.max(e)) - end(s.min(e))).max(1) as usize),
            (Some(s), Some(e), n) => (Some(s.min(e).max(0) as usize), n),
            (Some(s), None, n) => (Some(s.max(0) as usize), n),
            (None, Some(e), n) => (Some((e - 1).max(0) as usize), n),
            (None, None, n) => (None, n),
        }
    }

    #[inline(never)]
    fn grid_plan(&self, st: Style<'a>, items: &[FItem<'a>], w: Option<i32>, height: Option<i32>, sub: &SubGrid) -> GridPlan {
        let gx = match w {
            Some(w) => self.len(gap(st.flex.column_gap), w),
            None => self.len(gap(st.flex.column_gap), 0),
        }
        .unwrap_or(0)
        .max(0);
        let gy = self.len(gap(st.flex.row_gap), height.unwrap_or(0)).unwrap_or(0).max(0);
        let (mut cols, col_names) = self.grid_tracks(st.grid.template_columns, w, gx, self.fill, &[], MAX_GRID_COLS);
        let (mut rows, row_names) = self.grid_tracks(st.grid.template_rows, height, gy, 0, &[], MAX_GRID_COLS);
        let areas = self.styles.areas(st.grid.template_areas);
        let mut explicit_cols = cols.len().max(areas.first().map_or(0, |a| a.columns.1 as usize)).min(MAX_GRID_COLS);
        let mut explicit_rows = rows.len().max(areas.first().map_or(0, |a| a.rows.1 as usize)).min(10000);
        let (mut col_names, mut row_names) = (col_names, row_names);
        for (axis, bands, count, names, id) in [(0, &mut cols, &mut explicit_cols, &mut col_names, st.grid.template_columns), (1, &mut rows, &mut explicit_rows, &mut row_names, st.grid.template_rows)] {
            let Some(from) = &sub.0[axis] else { continue };
            *count = from.lines.len() - 1;
            *names = self.sub_names(id, from.lines.len());
            *bands = from.edges.iter().map(|e| Band { min_k: Sz::Fixed, max_k: Sz::Fixed, min_len: e.1 - e.0, max_len: e.1 - e.0, ..Band::AUTO }).collect();
        }
        let mut col_lines = self.grid_line_names(col_names.clone(), explicit_cols, areas, true);
        let mut row_lines = self.grid_line_names(row_names.clone(), explicit_rows, areas, false);
        for (lines, from) in [&mut col_lines, &mut row_lines].into_iter().zip(&sub.0) {
            for (line, names) in lines.iter_mut().zip(from.iter().flat_map(|from| &from.lines)) {
                line.extend(names.iter().cloned());
            }
        }
        // subgrid の軸には、暗黙のトラックはできない
        let fence = |axis: usize, count: usize| if sub.0[axis].is_some() { count } else { usize::MAX };
        let (max_cols, max_rows) = (fence(0, explicit_cols).min(MAX_GRID_COLS), fence(1, explicit_rows));
        let column = matches!(st.grid.auto_flow, GridAutoFlow::Column | GridAutoFlow::ColumnDense);
        let dense = matches!(st.grid.auto_flow, GridAutoFlow::RowDense | GridAutoFlow::ColumnDense);
        // column のときは探索する軸だけを入れ替える。使用中のマスは常に行ごとのビットで持つ。
        let mut limit = if column { explicit_rows } else { explicit_cols }.max(1);
        let mut want = Vec::with_capacity(items.len());
        for it in items {
            let (c, r) = if it.el {
                let g = it.st.grid;
                (self.grid_span(g.column_start, g.column_end, explicit_cols, &col_lines, sub.0[0].is_some()), self.grid_span(g.row_start, g.row_end, explicit_rows, &row_lines, sub.0[1].is_some()))
            } else {
                ((None, 1), (None, 1))
            };
            let c = (c.0.map(|v| v.min(MAX_GRID_COLS - 1)), c.1.clamp(1, max_cols));
            let r = (r.0.map(|v| v.min(10_000)), r.1.clamp(1, max_rows.min(1000)));
            let fit = |(at, n): (Option<usize>, usize), max: usize| (at.map(|v| if max == usize::MAX { v } else { v.min(max - n) }), n);
            let (c, r) = (fit(c, fence(0, explicit_cols)), fit(r, fence(1, explicit_rows)));
            let (a, b) = if column { (r, c) } else { (c, r) };
            limit = limit.max(a.0.unwrap_or(0) + a.1);
            want.push((a, b));
        }
        let max_minor = if column { max_rows.min(11000) } else { max_cols };
        limit = limit.min(max_minor);
        let mut occ = Vec::<u64>::new();
        let mut cells = Vec::new();
        let mut ncols = explicit_cols;
        let mut nrows = explicit_rows;
        // 同じ大きさの自動配置では、前回までに入らなかった所は再探索しない。
        let mut cursors = alloc::collections::BTreeMap::new();
        let fixed = want.iter().filter_map(|(_, (start, _))| *start).max().unwrap_or(0);
        let mut next = alloc::vec![0; fixed + 1];
        for pass in 0..3 {
            let (mut slow, mut fast) = (0, 0);
            for (item, &((a, sa), (b, sb))) in want.iter().enumerate() {
                if pass
                    != match (a, b) {
                        (Some(_), Some(_)) => 0,
                        (_, Some(_)) => 1,
                        _ => 2,
                    }
                {
                    continue;
                }
                if dense {
                    (slow, fast) = if a.is_none() && b.is_none() { cursors.get(&(sa, sb)).copied().unwrap_or_default() } else { (0, 0) };
                }
                if let Some(v) = b {
                    slow = v;
                    fast = if dense { 0 } else { next[v] };
                }
                let bound = if pass == 1 { max_minor } else { limit };
                if let Some(v) = a {
                    let v = v.min(bound - sa);
                    if v < fast && b.is_none() {
                        slow += 1;
                    }
                    fast = v;
                }
                loop {
                    if fast + sa > bound {
                        if b.is_some() {
                            fast = bound - sa;
                        } else {
                            fast = 0;
                            slow += 1;
                        }
                    }
                    if column {
                        slow = slow.min(max_cols - sb);
                    }
                    if !column && max_rows != usize::MAX {
                        slow = slow.min(max_rows - sb);
                    }
                    let (row, col, rs, cs) = if column { (fast, slow, sa, sb) } else { (slow, fast, sb, sa) };
                    let mask = (u64::MAX >> (64 - cs)) << col;
                    if pass == 0
                        || (b.is_some() && fast + sa == bound)
                        || (slow + sb == if column { max_cols } else { max_rows } && (a.is_some() || fast + sa == bound))
                        || (row..row + rs).all(|r| occ.get(r).is_none_or(|v| v & mask == 0))
                    {
                        nrows = nrows.max(row + rs);
                        ncols = ncols.max(col + cs);
                        if occ.len() < nrows {
                            occ.resize(nrows, 0);
                        }
                        for v in &mut occ[row..row + rs] {
                            *v |= mask;
                        }
                        cells.push(GCell { item, row, col, rs, cs, free: false });
                        if pass == 1 {
                            limit = limit.max(fast + sa);
                            next[slow] = fast + sa;
                        }
                        fast += sa;
                        if dense && a.is_none() && b.is_none() {
                            cursors.insert((sa, sb), (slow, fast));
                        }
                        break;
                    }
                    if a.is_some() {
                        slow += 1;
                    } else {
                        fast += 1;
                    }
                }
            }
        }
        cells.sort_by_key(|c| c.item);
        extend_tracks(&mut cols, ncols, &self.grid_tracks(st.grid.auto_columns, w, gx, 0, &[], MAX_GRID_COLS).0);
        extend_tracks(&mut rows, nrows, &self.grid_tracks(st.grid.auto_rows, height, gy, 0, &[], MAX_GRID_COLS).0);
        for c in &cells {
            for t in &mut cols[c.col..c.col + c.cs] {
                t.collapsed = false;
            }
            for t in &mut rows[c.row..c.row + c.rs] {
                t.collapsed = false;
            }
        }
        GridPlan { cells, cols, rows, gx, gy, col_lines, row_lines, explicit: (explicit_cols, explicit_rows), stack: None }
    }

    // 列の子の寄与（余白まで含む）
    // rows は、先に決まっている行
    #[inline(never)]
    fn grid_col_items(&mut self, st: Style<'a>, items: &[FItem<'a>], plan: &GridPlan, rows: Option<&Axis>) -> Vec<SzItem> {
        let mut out = Vec::with_capacity(plan.cells.len());
        for c in &plan.cells {
            let it = &items[c.item];
            let at = out.len();
            if self.is_sub(it, 0) && self.depth < MAX_DEPTH {
                self.depth += 1;
                // 中の子が、親のトラックに直に寄与する
                let sub = self.sub_grid(it.st, it, plan, c, 0, [None, rows]);
                let inner = self.flex_items(it.node, it.st);
                let lanes = it.st.boxs.display.is_lanes() || sub.0[1].as_ref().is_some_and(|s| s.lines.is_empty());
                let own = if lanes { self.lanes_plan(it.st, &inner, 0, (None, None), &sub, &[]) } else { self.grid_plan(it.st, &inner, None, None, &sub) };
                let (head, tail) = self.sub_inset(it.st, 0, 0);
                let edge = if it.st.flex.column_gap == Len::Normal { 0 } else { (own.gx - plan.gx) / 2 };
                let inner_rows = known_rows(&sub, &own);
                let mut sizes = self.grid_col_items(it.st, &inner, &own, inner_rows.as_ref());
                self.depth -= 1;
                sizes.push(SzItem { span: c.cs, ..SzItem::ZERO });
                for mut s in sizes {
                    s.pad(c.cs, [head, tail, edge]);
                    s.start += c.col;
                    out.push(s);
                }
                if c.free {
                    lanes::everywhere(&mut out[at..], plan.cols.len());
                }
                continue;
            }
            out.push(self.col_size(st, it, plan, c, rows));
            if c.free {
                lanes::everywhere(&mut out[at..], plan.cols.len());
            }
        }
        lanes::merge(&mut out);
        out
    }

    // 高さ area の領域に置く子の幅（最小, 最大）
    #[inline(never)]
    fn item_across(&mut self, st: Style<'a>, it: &FItem<'a>, area: i32) -> (i32, i32) {
        self.work = self.work.saturating_add(1);
        let (s, sz) = (it.st, it.st.size);
        let side = |i: usize| self.abs_len(sz.padding[i]).unwrap_or(0).max(0) + self.px(s.border.width[i]);
        let (hx, vx) = (side(1) + side(3), side(0) + side(2));
        let my = self.abs_len(sz.margin[0]).unwrap_or(0) + self.abs_len(sz.margin[2]).unwrap_or(0);
        // 縦横比があっても、揃えの指定がなければ領域の高さから幅を見積もる
        let fills = self.is_sub(it, 1) || stretch_y(st, s) || s.boxs.aspect_ratio.ratio.is_some() && fills_y(st, s);
        let h = if fills { Some((area - my - vx).max(0)) } else { self.height_of(sz.height, area, vx, s.boxs.box_sizing == engine::css::BoxSizing::BorderBox, my) };
        let replaced = self.replaced_kind(it.node).is_some();
        let turned = self.axes_of(it.node, s) != self.styles.1;
        let outer = core::mem::replace(&mut self.intr_h, if replaced { area } else { (area - my).max(0) });
        let r = match (s.boxs.aspect_ratio.ratio.filter(|r| r.0 > 0 && r.1 > 0), h) {
            _ if turned => self.item_intrinsic(it),
            (Some((rw, rh)), Some(h)) if !replaced && sz.width == Len::Auto => {
                let (ex, ey) = if s.boxs.box_sizing == engine::css::BoxSizing::BorderBox { (hx, vx) } else { (0, 0) };
                let w = (i64::from(h + ey) * i64::from(rw) / i64::from(rh) - i64::from(ex)).clamp(0, i64::from(LIM)) as i32 + hx;
                // 自動の最小の幅（中身の最小）より小さくならない
                let w = if self.overflow(it.node, s).0 == engine::css::Overflow::Visible && sz.min_width == Len::Auto { w.max(self.intrinsic_content(it.node, s).0) } else { w };
                (w, w)
            }
            (_, None) if !replaced => self.item_intrinsic(it),
            (_, h) => self.intrinsic_known(it.node, s, h.unwrap_or(UNSET), 0),
        };
        self.intr_h = outer;
        r
    }

    // 子 1 つの、列への寄与
    #[inline(never)]
    fn col_size(&mut self, st: Style<'a>, it: &FItem<'a>, plan: &GridPlan, c: &GCell, rows: Option<&Axis>) -> SzItem {
        let (mut mn, mut mx) = match rows {
            Some(rows) if it.el => {
                self.pass_tracks(st, it, plan, c, 0, [None, Some(rows)]);
                self.item_across(st, it, rows.span(c.row, c.rs).1)
            }
            _ => {
                // 行を受け取る子は、行の数と線の名前で幅が変わる
                if self.wants_sub(it, 1) {
                    self.pass_tracks(st, it, plan, c, 0, [None; 2]);
                }
                self.item_intrinsic(it)
            }
        };
        // width: min-content / max-content の子は、どちらの寄与もその大きさ
        match it.el.then_some(it.st.size.width) {
            Some(Len::MaxContent) => mn = mx,
            Some(Len::MinContent) => mx = mn,
            _ => {}
        }
        let (mut m, mut spec_min, mut scroll, mut pb) = (0, 0, false, 0);
        // width が auto の子の最小寄与は、min-width（auto なら中身）で決まる
        let (mut auto_w, mut auto_min) = (true, true);
        if it.el {
            m = self.abs_len(it.st.size.margin[1]).unwrap_or(0) + self.abs_len(it.st.size.margin[3]).unwrap_or(0);
            spec_min = self.abs_len(it.st.size.min_width).unwrap_or(0).max(0);
            // 中身が 0 でも、内側の余白と枠線より小さくはならない
            pb = [1, 3].iter().map(|&i| self.abs_len(it.st.size.padding[i]).unwrap_or(0).max(0) + self.px(it.st.border.width[i])).sum::<i32>();
            scroll = it.st.boxs.overflow_x != engine::css::Overflow::Visible && self.replaced_kind(it.node).is_none();
            auto_w = behaves_auto(it.st.size.width);
            auto_min = it.st.size.min_width == Len::Auto;
            // 中身の大きさで決まる min-width は、中身のまま
            if matches!(it.st.size.min_width, Len::MinContent | Len::MaxContent | Len::FitContent | Len::FitPx(_) | Len::FitPct(_)) {
                spec_min = mn;
            }
        }
        let floor = spec_min.max(pb) + m;
        SzItem {
            start: c.col,
            span: c.cs,
            min: if auto_w && (scroll || !auto_min) { floor } else { mn + m },
            smin: if auto_w { floor } else { mn + m },
            minc: mn + m,
            maxc: mx + m,
            room: 0,
        }
    }

    // height が auto の子で、中身に関わらず決まる最小の高さ（余白まで含む）。min-height が auto なら、スクロールする箱だけ
    fn row_floor(&self, it: &FItem<'a>) -> Option<i32> {
        let z = &it.st.size;
        let scroll = it.st.boxs.overflow_y != engine::css::Overflow::Visible && self.replaced_kind(it.node).is_none() && !self.doc.is_html(it.node, engine::names::INPUT);
        if !it.el || !behaves_auto(z.height) {
            return None;
        }
        let min = match z.min_height {
            Len::Auto if scroll => 0,
            Len::Px(v) => self.px(v).max(0),
            Len::Percent(_) | Len::Calc(_) => 0,
            _ => return None,
        };
        let sum = |v: [Len; 2]| v.iter().map(|&l| self.abs_len(l).unwrap_or(0)).sum::<i32>();
        let pb = sum([z.padding[0], z.padding[2]]).max(0) + self.px(it.st.border.width[0]) + self.px(it.st.border.width[2]);
        Some(min.max(pb) + sum([z.margin[0], z.margin[2]]))
    }

    // 上下の余白と枠線
    fn row_edges(&self, it: &FItem<'a>) -> i32 {
        let z = &it.st.size;
        let sum = |v: [Len; 2]| v.iter().map(|&l| self.abs_len(l).unwrap_or(0)).sum::<i32>();
        sum([z.padding[0], z.padding[2]]).max(0) + self.px(it.st.border.width[0]) + self.px(it.st.border.width[2]) + sum([z.margin[0], z.margin[2]])
    }

    // 高さ h（余白まで含む）の子 1 つの、行への寄与
    #[inline(never)]
    fn row_sizes(&mut self, it: &FItem<'a>, c: &GCell, h: i32, out: &mut Vec<SzItem>) {
        if let Some(rows) = self.sub_rows.remove(&(it.node.index() as u32)) {
            out.extend(rows.into_iter().map(|s| SzItem { start: s.start + c.row, ..s }));
            return;
        }
        // 高さが割合の画像は、いくらでも縮む
        let pct = |l: Len| matches!(l, Len::Percent(_) | Len::Calc(_));
        let floor = matches!(it.st.size.min_height, Len::MinContent | Len::MaxContent | Len::FitContent);
        let shrinks = it.el && !floor && (pct(it.st.size.height) || pct(it.st.size.max_height)) && self.replaced_kind(it.node).is_some();
        let min = if shrinks { 0 } else { self.row_floor(it).map_or(h, |v| v.min(h)) };
        // flex の行をまたぐ子の自動の最小は 0 で、余白と枠線だけが残る（CSS Grid 2 §6.6）
        let smin = if it.el && it.st.size.min_height == Len::Auto && behaves_auto(it.st.size.height) { self.row_edges(it).min(min) } else { min };
        out.push(SzItem { start: c.row, span: c.rs, min, smin, minc: min, maxc: h, room: 0 });
    }

    // 行の端の位置。sub は、親から受け取ったトラック
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn row_axis(&mut self, node: NodeId, st: Style<'a>, sub: Option<&SubAxis>, plan: &mut GridPlan, row_items: &[SzItem], height: Option<i32>, min_h: i32, w: i32) -> Axis {
        match sub {
            Some(from) if !from.edges.is_empty() => Axis { edges: from.edges.clone(), target: height.unwrap_or(0).max(from.edges.last().map_or(0, |e| e.1)).max(min_h) },
            Some(from) => {
                // 測っているだけ。行の大きさは親が決める
                let (head, tail) = self.sub_inset(st, 1, w);
                let own = if st.flex.row_gap == Len::Normal { 0 } else { (plan.gy - from.gap) / 2 };
                let mut sizes = row_items.to_vec();
                lanes::merge(&mut sizes);
                sizes.push(SzItem { span: plan.rows.len(), ..SzItem::ZERO });
                for s in &mut sizes {
                    s.pad(plan.rows.len(), [head, tail, own]);
                }
                self.sub_rows.insert(node.index() as u32, sizes);
                self.grid_rows(st, plan, row_items, height, min_h)
            }
            None => self.grid_rows(st, plan, row_items, height, min_h),
        }
    }

    #[inline(never)]
    pub(crate) fn grid_intrinsic(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        if let Some(axis) = self.lanes_axis(node, st) {
            self.depth += 1;
            let r = self.lanes_intrinsic(node, st, axis);
            self.depth -= 1;
            return r;
        }
        let items = self.flex_items(node, st);
        // 行が親のトラックを使うなら、線の名前と数で、置かれる列が変わる
        let sub = SubGrid([None, self.subs.get(&(node.index() as u32)).and_then(|s| s.0[1].clone())]);
        let plan = self.grid_plan(st, &items, None, None, &sub);
        self.fill = 0;
        let rows = known_rows(&sub, &plan);
        let sz = self.grid_col_items(st, &items, &plan, rows.as_ref());
        self.track_sums(&plan, &sz)
    }

    // 列の合計の幅（最小, 最大）
    #[inline(never)]
    fn track_sums(&self, plan: &GridPlan, sz: &[SzItem]) -> (i32, i32) {
        let run = |mode| {
            let mut cols = plan.cols.clone();
            size_tracks(&mut cols, sz, plan.gx, mode, false, &self.spread);
            let live = cols.iter().filter(|b| !b.collapsed).count().saturating_sub(1) as i64;
            (cols.iter().map(|b| i64::from(b.base)).sum::<i64>() + live * i64::from(plan.gx)).min(i64::from(POS)) as i32
        };
        let (mn, mx) = (run(Mode::Min), run(Mode::Max));
        (mn, mx.max(mn))
    }

    // トラックの端の位置。余白の分配は justify-content / align-content による。
    #[inline(never)]
    fn grid_edges(&self, bands: &[Band], gutter: Len, target: i32, align: Align, safe: bool) -> Axis {
        let count = bands.iter().filter(|b| !b.collapsed).count();
        let gap = self.len(gutter, target).unwrap_or(0).max(0);
        let total = bands.iter().map(|b| i64::from(b.base)).sum::<i64>() + count.saturating_sub(1) as i64 * i64::from(gap);
        let free = (i64::from(target) - total).clamp(-i64::from(POS), i64::from(POS)) as i32;
        let (mut pos, extra) = justify_off(align, free, count.max(1) as i32, true, false, true, safe);
        let mut edges = Vec::with_capacity(bands.len());
        let mut seen = false;
        for b in bands {
            if seen && !b.collapsed {
                pos = cl(pos + gap + extra);
            }
            let start = pos;
            pos = cl(pos + b.base);
            edges.push((start, pos));
            seen |= !b.collapsed;
        }
        Axis { edges, target }
    }

    // lone は、ほかの子と揃えない（絶対配置の箱の静的位置）
    pub(crate) fn grid_offset(st: Style<'a>, s: Style<'a>, free: i32, horizontal: bool, lone: bool) -> i32 {
        let align =
            if horizontal { Self::justify_of(st, s) } else if lone { Self::lone_align(st, s) } else { Self::align_of(st, s, true) };
        let last = if s.flex.justify_self == Align::Auto { st.flex.last & 16 } else { s.flex.last & 32 };
        let align = if lone && horizontal && align == Align::Baseline && last != 0 { Align::End } else { align };
        let safe = if horizontal { Self::justify_safe(st, s) } else { Self::safe_of(st, s, true) };
        // grid-lanes の逆向きの軸では、始まりが反対の側になる
        let align = match st.boxs.display.is_lanes() && lone && lanes::reversed(st, !horizontal as usize) {
            true if matches!(align, Align::Auto | Align::Normal | Align::Stretch | Align::Baseline) => Align::End,
            rev => lanes::flow_side(align, rev),
        };
        Self::side_offset(align, free, horizontal, safe, horizontal && crate::turn::rtl(&st.text))
    }

    // 余り free の中での位置。rtl は、行の向きが右から左
    fn side_offset(align: Align, free: i32, horizontal: bool, safe: bool, rtl: bool) -> i32 {
        if rtl {
            // safe ではみ出すときは、始まりの側（右）に揃える
            return match align {
                _ if safe && free < 0 => free,
                Align::Left | Align::End | Align::FlexEnd => 0,
                Align::Center => free / 2,
                _ => free,
            };
        }
        justify_off(align, free, 1, horizontal, false, true, safe).0
    }

    #[inline(never)]
    fn grid_item(&mut self, node: NodeId, st: Style<'a>, it: &FItem<'a>, x: i32, y: i32, w: i32, h: Option<i32>) -> BoxOut {
        if !it.el {
            return self.item_box(|s| s.anon_box(node, it.node, it.st, x, y, w));
        }
        let s = it.st;
        let (cx, opt, mx) = self.grid_input(st, it, x, y, w, h);
        let mut out = self.item_box(|l| l.layout_box(it.node, s, &cx, &opt));
        if !opt.auto_margin {
            let dx = snap(Self::grid_offset(st, s, w - out.w - mx, true, false));
            self.shift(out.from, self.mark(), dx, 0);
            out.x += dx;
            if out.lines != crate::incr::NO_OVER {
                (out.lines[0], out.lines[2]) = (out.lines[0] + px_of(dx), out.lines[2] + px_of(dx));
            }
        }
        out
    }

    // 子を並べるときの入力と、左右の余白の合計
    #[inline(never)]
    fn grid_input(&self, st: Style<'a>, it: &FItem<'a>, x: i32, y: i32, w: i32, h: Option<i32>) -> (Ctx, BoxOpt, i32) {
        let s = it.st;
        let m = s.size.margin;
        let margin = |i| self.len(m[i], w).unwrap_or(0);
        let mx = margin(1) + margin(3);
        let my = margin(0) + margin(2);
        let js = if s.flex.justify_self == Align::Auto { st.flex.justify_items } else { s.flex.justify_self };
        let mut opt = BoxOpt::SHRINK;
        // subgrid の軸では、いつも領域いっぱいに伸ばす
        let (sub_w, sub_h) = (self.is_sub(it, 0), self.is_sub(it, 1));
        opt.auto_margin = !sub_w && (m[1] == Len::Auto || m[3] == Len::Auto);
        let replaced = self.replaced_kind(it.node).is_some();
        if !opt.auto_margin {
            let table = matches!(s.boxs.display, Display::Table | Display::InlineTable);
            // 直交する箱は、流れの中では中身の幅になる
            let turned = s.boxs.aspect_ratio.ratio.is_none() && self.axes_of(it.node, s).vertical() != self.styles.1.vertical();
            if sub_w {
                opt.wmode = WMode::Fixed((w - mx).max(0));
            } else if s.size.width == Len::Auto
                && ((js == Align::Stretch && (replaced || s.boxs.aspect_ratio.ratio.is_some()))
                    || ((table || turned) && !replaced && matches!(js, Align::Stretch | Align::Normal | Align::Auto)))
            {
                opt.wmode = WMode::Fixed((w - mx).max(0));
            } else if !replaced && matches!(js, Align::Normal | Align::Auto | Align::Stretch) {
                opt.wmode = WMode::Fill;
            }
        }
        let cx = Ctx { x, w, y, pending: Margin::ZERO, top_escape: false, h: h.unwrap_or(UNSET) };
        if let Some(h) = h {
            let align = if s.flex.align_self == Align::Auto { st.flex.align_items } else { s.flex.align_self };
            if sub_h || (stretch_y(st, s) && (!replaced || align == Align::Stretch)) {
                opt.force_h = (h - my).max(0);
            }
        }
        (cx, opt, mx)
    }

    // subgrid の子を並べる前に、トラックを渡す
    #[inline(never)]
    fn pass_tracks(&mut self, st: Style<'a>, it: &FItem<'a>, plan: &GridPlan, c: &GCell, w: i32, ends: [Option<&Axis>; 2]) {
        if self.wants_sub(it, 0) || self.wants_sub(it, 1) {
            let sub = self.sub_grid(st, it, plan, c, w, ends);
            if self.subs.get(&(it.node.index() as u32)) == Some(&sub) {
                return;
            }
            self.subs.insert(it.node.index() as u32, sub);
            if let Some(m) = self.memo.get_mut(it.node.index()) {
                *m = (UNSET, 0);
            }
            let id = it.node.index() as u32;
            while let Some((&key, _)) = self.crossed.range((id, i32::MIN, false)..=(id, i32::MAX, true)).next() {
                self.crossed.remove(&key);
            }
        }
    }

    // 列の大きさを決めて、端の位置を返す
    #[inline(never)]
    fn grid_columns(&mut self, st: Style<'a>, items: &[FItem<'a>], plan: &mut GridPlan, w: i32, rows: Option<&Axis>) -> Axis {
        let f = st.flex;
        let justify = match (crate::turn::rtl(&st.text), f.justify_content) {
            (true, Align::Left) => Align::End,
            (true, Align::Right) => Align::Start,
            (_, v) => v,
        };
        let col_items = self.grid_col_items(st, items, plan, rows);
        size_tracks(&mut plan.cols, &col_items, plan.gx, Mode::Definite(w), stretchy(justify), &self.spread);
        let justify = lanes::flow_side(justify, plan.stack == Some(1) && st.grid.lanes.track_reverse);
        self.grid_edges(&plan.cols, gap(f.column_gap), w, justify, f.safe & 1 != 0)
    }

    // 行の大きさを決めて、端の位置を返す。row_items は子が行に寄与する高さ
    #[inline(never)]
    fn grid_rows(&self, st: Style<'a>, plan: &mut GridPlan, row_items: &[SzItem], height: Option<i32>, min_h: i32) -> Axis {
        let f = st.flex;
        let gy = plan.gy;
        let rows = &mut plan.rows;
        let stretch = stretchy(f.align_content);
        let target = match height {
            Some(h) => {
                size_tracks(rows, row_items, gy, Mode::Definite(h.max(min_h)), stretch, &self.spread);
                h.max(min_h)
            }
            None => {
                size_tracks(rows, row_items, gy, Mode::Max, stretch, &self.spread);
                let live = rows.iter().filter(|b| !b.collapsed).count().saturating_sub(1) as i64;
                let sum = rows.iter().map(|b| i64::from(b.base)).sum::<i64>() + live * i64::from(gy);
                let sum = sum.min(i64::from(POS)) as i32;
                // 高さが決まったので、flex トラックはその高さでやり直す。
                // 割合の行も、その高さに対する大きさにする
                let mut again = false;
                if rows.iter().any(|b| b.max_k != Sz::Fixed) {
                    let (auto, known) = (self.grid_tracks(st.grid.template_rows, None, gy, 0, &[], MAX_GRID_COLS).0, self.grid_tracks(st.grid.template_rows, Some(sum.max(min_h)), gy, 0, &[], MAX_GRID_COLS).0);
                    if auto.len() == known.len() {
                        for (row, (a, k)) in rows.iter_mut().zip(auto.iter().zip(&known)) {
                            if !row.collapsed && (a.min_k != k.min_k || a.max_k != k.max_k) {
                                *row = *k;
                                again = true;
                            }
                        }
                    }
                }
                if again || sum < min_h || rows.iter().any(|b| b.max_k == Sz::Fr) {
                    size_tracks(rows, row_items, gy, Mode::Definite(sum.max(min_h)), stretch, &self.spread);
                }
                sum.max(min_h)
            }
        };
        let align = lanes::flow_side(f.align_content, plan.stack == Some(0) && st.grid.lanes.track_reverse);
        self.grid_edges(rows, gap(f.row_gap), target, align, f.safe & 8 != 0)
    }

    // 絶対配置の子は、線で指定された領域が包含ブロックになる（範囲外や auto は縁）。
    #[inline(never)]
    fn grid_abs_areas(&mut self, node: NodeId, st: Style<'a>, plan: &GridPlan, xs: &Axis, ys: &Axis, at: (i32, i32, i32), abs: core::ops::Range<usize>) {
        let (x, y, w) = at;
        let rtl = crate::turn::rtl(&st.text);
        for i in abs {
            let Some(cs) = self.styles.get(self.abs[i].node) else { continue };
            let g = cs.grid;
            let range = |a, b, n: usize, ex, lines: &[Vec<alloc::string::String>], axis: &Axis, logical: i32| -> Option<(Option<i32>, Option<i32>)> {
                let (s, e, _) = self.grid_lines(a, b, ex, lines);
                let ok = |v: Option<i32>| v.filter(|&v| v >= 0 && v as usize <= n);
                let (s, e) = (ok(s), ok(e));
                if s.is_none() && e.is_none() {
                    return None;
                }
                let s = s.map(|s| if n == 0 { 0 } else if (s as usize) < n { axis.edges[s as usize].0 } else { axis.edges[n - 1].1 });
                let e = e.map(|e| if n == 0 { 0 } else if e > 0 { axis.edges[e as usize - 1].1 } else { axis.edges[0].0 });
                // 向きが逆なら、終わりの線の側が始まり
                let (s, e) = match (s, e) {
                    (Some(a), Some(b)) if b < a => (Some(b), Some(a)),
                    v => v,
                };
                Some(if logical < 0 { (e.map(|e| w - e), s.map(|s| w - s)) } else { (s, e) })
            };
            let hx = range(g.column_start, g.column_end, plan.cols.len(), plan.explicit.0, &plan.col_lines, xs, if rtl { -1 } else { 1 });
            let vy = range(g.row_start, g.row_end, plan.rows.len(), plan.explicit.1, &plan.row_lines, ys, 1);
            let hx = hx.map(|(l, r)| (l.map(|v| x + v), r.map(|v| x + v)));
            let vy = vy.map(|(t, b)| (t.map(|v| y + v), b.map(|v| y + v)));
            self.abs[i].grid_size = Some(GridCb { host: node, w, h: ys.target, x: hx, y: vy });
        }
    }

    #[inline(never)]
    pub(crate) fn grid(&mut self, node: NodeId, st: Style<'a>, x: i32, y: i32, w: i32, height: Option<i32>, min_h: i32) -> i32 {
        if let Some(axis) = self.lanes_axis(node, st) {
            // 1 段が使うスタックが多いので、入れ子は 2 段に数える
            self.depth += 1;
            let h = self.lanes(node, st, axis, [x, y, w], height, min_h);
            self.depth -= 1;
            return h;
        }
        let items = self.flex_items(node, st);
        let abs_start = self.abs.len();
        self.flex_abs(node, x, y);
        let abs_end = self.abs.len();
        let id = node.index() as u32;
        let sub = self.subs.get(&id).cloned().unwrap_or_default();
        let mut plan = self.grid_plan(st, &items, Some(w), height, &sub);
        let rtl = crate::turn::rtl(&st.text);
        let xs = match &sub.0[0] {
            Some(from) => Axis { edges: from.edges.clone(), target: w },
            None => {
                let rows = known_rows(&sub, &plan);
                self.grid_columns(st, &items, &mut plan, w, rows.as_ref())
            }
        };
        let horizontal = |c: &GCell| {
            let (dx, cw) = xs.span(c.col, c.cs);
            (x + if rtl { w - dx - cw } else { dx }, cw)
        };
        let start = self.snapshot();
        let mut measured = Vec::new();
        let mut row_items = Vec::new();
        let mut heights = Vec::new();
        let mut partly = false;
        let key = |it: &FItem<'a>, cw: i32| (it.node.index() as u32, if it.el { 2 } else { 6 }, cw, w, UNSET);
        // 行の大きさが中身で決まるなら、子を一度並べて測る。
        let natural = |t: &Band| !t.collapsed && (t.min_k != Sz::Fixed || matches!(t.max_k, Sz::Auto | Sz::Min | Sz::Max | Sz::Fit) || (height.is_none() && t.max_k == Sz::Fr));
        // 行が subgrid の子は、中の子がそれぞれの行に寄与する
        let sub_rows = plan.cells.iter().any(|c| self.is_sub(&items[c.item], 1));
        if plan.rows.iter().any(natural) {
            // 前に測ったときと同じ条件なら、並べるのは後の 1 度だけでよい
            heights.extend(plan.cells.iter().map_while(|c| self.naturals.get(&key(&items[c.item], horizontal(c).1)).map(|n| n.0)));
            if heights.len() < plan.cells.len() || sub_rows || sub.0[1].is_some() {
                heights.clear();
            }
            let known = !heights.is_empty();
            let simple = !sub_rows && sub.0[1].is_none();
            for (i, c) in plan.cells.iter().enumerate() {
                if !known {
                    let (left, cw) = horizontal(c);
                    self.pass_tracks(st, &items[c.item], &plan, c, cw, [Some(&xs), None]);
                    let it = &items[c.item];
                    // 中身の変わっていない子は、前回測った高さを使う
                    let input = (it.el && simple).then(|| self.grid_input(st, it, left, y, cw, None)).and_then(|(cx, opt, _)| self.box_key(it.node, it.st, &cx, &opt));
                    if let Some(kept) = self.kept(it.node, 2, input, y) {
                        partly = true;
                        heights.push(kept.0);
                    } else {
                        let pct = self.pct_miss.replace(false);
                        let out = self.grid_item(node, st, it, left, y, cw, None);
                        measured.push((out, self.mark()));
                        heights.push(out.y - y + out.h + out.mb.value());
                        self.keep(it.node, 2, input, y, (heights[i], 0), pct);
                    }
                    self.naturals.insert(key(&items[c.item], cw), (heights[i], 0));
                }
                self.row_sizes(&items[c.item], c, heights[i].max(0), &mut row_items);
            }
        }
        let ys = self.row_axis(node, st, sub.0[1].as_ref(), &mut plan, &row_items, height, min_h, w);
        drop(row_items);
        self.grids.insert(id, [&xs, &ys].map(|axis| axis.edges.iter().map(|e| e.1 - e.0).collect()));
        let redo = self.may_redo()
            && plan.cells.iter().zip(&heights).any(|(c, h)| {
                let it = &items[c.item];
                it.el
                    && (self.wants_sub(it, 1) || self.wants_sub(it, 0) && self.axes_of(it.node, it.st) != self.styles.1 || [it.st.size.height, it.st.size.min_height, it.st.size.max_height].iter().any(|l| matches!(l, Len::Percent(_) | Len::Calc(_)))
                        || (stretch_y(st, it.st) && ys.span(c.row, c.rs).1 != *h))
            });
        // 測ったままの高さで置くか、領域の高さを渡すか
        let plain = !heights.is_empty() && !redo;
        if (redo || partly) && !measured.is_empty() {
            self.rewind(&start);
            measured.clear();
        }
        if partly && !redo {
            // 測っただけで済むなら、そのとおりに並べる
            for c in &plan.cells {
                let (left, cw) = horizontal(c);
                let out = self.grid_item(node, st, &items[c.item], left, y, cw, None);
                measured.push((out, self.mark()));
            }
        }
        self.release(start);
        for (i, c) in plan.cells.iter().enumerate() {
            let it = &items[c.item];
            let (top, ch) = ys.span(c.row, c.rs);
            let (left, cw) = horizontal(c);
            let (out, to, origin) = if let Some(&(out, to)) = measured.get(i) {
                (out, to, y)
            } else {
                self.pass_tracks(st, it, &plan, c, cw, [Some(&xs), Some(&ys)]);
                let out = self.grid_item(node, st, it, left, y + top, cw, if plain { None } else { Some(ch) });
                (out, self.mark(), y + top)
            };
            let free = ch - (out.y - origin + out.h + out.mb.value());
            let mut dy = y + top - origin;
            if it.el {
                let m = it.st.size.margin;
                dy += match (m[0] == Len::Auto, m[2] == Len::Auto) {
                    (true, true) => free.max(0) / 2,
                    (true, false) => free.max(0),
                    (false, true) => 0,
                    _ => Self::grid_offset(st, it.st, free, false, false),
                };
                if plain && free > 0 && stretch_y(st, it.st) && self.replaced_kind(it.node).is_none() {
                    self.deco_child(it.node, &out, it.st, [out.x, out.y, out.w, out.h + free]);
                }
            }
            self.shift(out.from, to, 0, snap(dy));
            self.settle_lines(&out, 0, snap(dy));
        }
        self.grid_abs_areas(node, st, &plan, &xs, &ys, (x, y, w), abs_start..abs_end);
        self.grid_reach(node, st, &xs, &ys, (x, y, w));
        ys.target
    }

    // スクロールする箱では、トラックの範囲まで送れる
    #[inline(never)]
    fn grid_reach(&mut self, node: NodeId, st: Style<'a>, xs: &Axis, ys: &Axis, (x, y, w): (i32, i32, i32)) {
        let (ox, oy) = self.overflow(node, st);
        if (crate::scroll::scrolls(ox) || crate::scroll::scrolls(oy))
            && let (Some(i), Some(c), Some(r)) = (self.inc.as_deref_mut(), xs.edges.last(), ys.edges.last())
        {
            let (c0, c1) = (xs.edges[0].0, c.1);
            let (x0, x1) = if crate::turn::rtl(&st.text) { (x + w - c1, x + w - c0) } else { (x + c0, x + c1) };
            i.line([x0, y + ys.edges[0].0, x1, y + r.1].map(px_of));
        }
    }
}

// 大きさの指定がないのと同じに扱う値
fn behaves_auto(l: Len) -> bool {
    matches!(l, Len::Auto | Len::Percent(_) | Len::Calc(_) | Len::Stretch)
}

fn stretchy(a: Align) -> bool {
    matches!(a, Align::Auto | Align::Normal | Align::Stretch)
}

// 指定だけで決まる、行の端
fn fixed_edges(plan: &GridPlan) -> Vec<(i32, i32)> {
    let mut at = 0i32;
    let edge = |b: &Band| {
        let (size, gap) = if b.collapsed { (0, 0) } else { (band_size(b), plan.gy) };
        let from = at;
        at = cl(from.saturating_add(size).saturating_add(gap));
        (from, from.saturating_add(size))
    };
    plan.rows.iter().map(edge).collect()
}

// 揃えの指定がないか stretch で、高さも決めていない
fn fills_y(st: Style<'_>, s: Style<'_>) -> bool {
    let align = if s.flex.align_self == Align::Auto { st.flex.align_items } else { s.flex.align_self };
    s.size.height == Len::Auto && s.size.margin[0] != Len::Auto && s.size.margin[2] != Len::Auto && stretchy(align)
}

fn stretch_y(st: Style<'_>, s: Style<'_>) -> bool {
    let align = if s.flex.align_self == Align::Auto { st.flex.align_items } else { s.flex.align_self };
    fills_y(st, s) && (align == Align::Stretch || s.boxs.aspect_ratio.ratio.is_none())
}

// 列を決める前に、大きさの決まっている行。親から受け取ったものか、どれも上限が固定のもの
fn known_rows(sub: &SubGrid, plan: &GridPlan) -> Option<Axis> {
    let edges = match &sub.0[1] {
        Some(from) => from.edges.clone(),
        None if plan.stack.is_none() && plan.rows.iter().all(|b| b.collapsed || b.max_k == Sz::Fixed) => fixed_edges(plan),
        None => return None,
    };
    let target = edges.last()?.1;
    Some(Axis { edges, target })
}

struct Axis {
    edges: Vec<(i32, i32)>,
    target: i32,
}
impl Axis {
    fn span(&self, start: usize, n: usize) -> (i32, i32) {
        let a = self.edges[start].0;
        (a, (self.edges[start + n - 1].1 - a).max(0))
    }
}

// extra を affected に等分する。cap は各トラックの増やせる上限で、全部が上限に達しても余れば上限を無視して配る。
fn spread(extra: i64, cap: &[i64], hard: &[bool]) -> Vec<i64> {
    let n = cap.len();
    let mut out = alloc::vec![0i64; n];
    let mut left = extra;
    let mut frozen = alloc::vec![false; n];
    while left > 0 {
        let act = frozen.iter().filter(|f| !**f).count() as i64;
        if act == 0 {
            break;
        }
        let (per, rem) = (left / act, left % act);
        let mut used = 0;
        let mut k = 0;
        for i in 0..n {
            if frozen[i] {
                continue;
            }
            let add = (per + i64::from(k < rem)).min(cap[i] - out[i]);
            k += 1;
            out[i] += add;
            used += add;
            if out[i] >= cap[i] {
                frozen[i] = true;
            }
        }
        left -= used;
        if used == 0 {
            break;
        }
    }
    // 上限を無視して配る。ただし固い上限の所には配らない
    let open: Vec<usize> = (0..n).filter(|&i| !hard[i]).collect();
    if left > 0 && !open.is_empty() {
        let (per, rem) = (left / open.len() as i64, left % open.len() as i64);
        for (k, &i) in open.iter().enumerate() {
            out[i] += per + i64::from((k as i64) < rem);
        }
    }
    out
}

// leftover に収まる 1fr の大きさ（ONE_F 倍）。基準サイズに満たないトラックは固定として除く。
fn find_fr(tracks: &[(i32, i32)], mut leftover: i64) -> i64 {
    let mut live: Vec<(i32, i32)> = tracks.to_vec();
    loop {
        let sum = live.iter().map(|t| i64::from(t.0)).sum::<i64>().max(i64::from(ONE_F));
        let unit = leftover.max(0) * i64::from(ONE_F) / sum;
        let n = live.len();
        live.retain(|&(fr, base)| {
            if unit * i64::from(fr) / i64::from(ONE_F) < i64::from(base) {
                leftover -= i64::from(base);
                false
            } else {
                true
            }
        });
        if live.len() == n || live.is_empty() {
            return unit;
        }
    }
}

// CSS Grid 2 §12.5 トラックサイズ決定アルゴリズム。結果は各トラックの base。
fn size_tracks(bands: &mut [Band], items: &[SzItem], gap: i32, mode: Mode, stretch: bool, left: &core::cell::Cell<usize>) {
    let n = bands.len();
    for b in bands.iter_mut() {
        if b.collapsed {
            (b.base, b.limit, b.fr, b.min_k, b.max_k) = (0, 0, 0, Sz::Fixed, Sz::Fixed);
            continue;
        }
        b.base = if b.min_k == Sz::Fixed { b.min_len } else { 0 };
        b.limit = if b.max_k == Sz::Fixed { b.max_len } else { LIM };
        b.limit = b.limit.max(b.base);
    }
    let mut live = alloc::vec![0usize; n + 1];
    for i in 0..n {
        live[i + 1] = live[i] + usize::from(!bands[i].collapsed);
    }
    let gaps = |s: usize, k: usize| i64::from(gap) * (live[s + k] - live[s]).saturating_sub(1) as i64;
    // またぐ数の少ない順に並べて、flex トラックをまたぐものを分ける
    let mut items = lanes::spread_out(items, bands, left);
    items.sort_by_key(|it| it.span);
    let (flexed, items): (Vec<SzItem>, Vec<SzItem>) = items.into_iter().partition(|it| bands[it.start..it.start + it.span].iter().any(|b| b.max_k == Sz::Fr));
    let intrinsic_max = |b: &Band| matches!(b.max_k, Sz::Min | Sz::Max | Sz::Auto | Sz::Fit);
    // またぐ数の少ない子から順に、基準サイズ（pass 0）と成長限界（pass 1）を決める
    for items in items.chunk_by(|a, b| a.span == b.span) {
        for pass in 0..2 {
            let mut planned = alloc::vec![0i64; n];
            let mut touched = alloc::vec![false; n];
            for it in items {
                let r = it.start..it.start + it.span;
                // またぐ範囲の始まりから数える
                let mut local = alloc::vec![0i64; it.span];
                let subs: &[(fn(&Band) -> bool, i32)] = if pass == 0 {
                    &[(Band::intrinsic_min, it.min), (|b| b.min_k == Sz::Min, it.minc), (|b| b.min_k == Sz::Max, it.maxc)]
                } else {
                    &[(|b| matches!(b.max_k, Sz::Min | Sz::Max | Sz::Auto | Sz::Fit), it.minc), (|b| matches!(b.max_k, Sz::Max | Sz::Auto | Sz::Fit), it.maxc)]
                };
                for (k, &(pick, c)) in subs.iter().enumerate() {
                    let mut c = c;
                    // 上限がすべて固定のトラックだけをまたぐ子の自動最小は、その上限に収まるよう切り詰める
                    if pass == 0 && k == 0 && r.clone().all(|t| bands[t].collapsed || bands[t].max_k == Sz::Fixed) {
                        let cap = r.clone().map(|t| i64::from(bands[t].max_len)).sum::<i64>() + gaps(it.start, it.span);
                        c = c.min(cap.min(i64::from(POS)) as i32);
                    }
                    let aff: Vec<usize> = r.clone().filter(|&t| !bands[t].collapsed && pick(&bands[t])).collect();
                    if aff.is_empty() {
                        continue;
                    }
                    aff.iter().for_each(|&t| touched[t] = true);
                    let cur: i64 = r
                        .clone()
                        .map(|t| i64::from(if pass == 0 { bands[t].base } else if bands[t].limit >= LIM { bands[t].base } else { bands[t].limit }) + local[t - it.start])
                        .sum();
                    let extra = i64::from(c) - cur - gaps(it.start, it.span);
                    if extra <= 0 {
                        continue;
                    }
                    let cap: Vec<i64> = aff
                        .iter()
                        .map(|&t| if pass == 0 { i64::from(bands[t].limit.min(LIM - 1)) - i64::from(bands[t].base) - local[t - it.start] } else if bands[t].max_k == Sz::Fit { i64::from(bands[t].max_len) - i64::from(if bands[t].limit >= LIM { bands[t].base } else { bands[t].limit }) - local[t - it.start] } else if bands[t].limit >= LIM { i64::from(LIM) * 4 } else { 0 })
                        .map(|c| c.max(0))
                        .collect();
                    // 上限を超えて配るのは、上限が中身で決まるトラック（あれば）
                    let soft = pass == 0 && aff.iter().any(|&t| intrinsic_max(&bands[t]));
                    let hard: Vec<bool> = aff.iter().map(|&t| if pass == 1 { bands[t].max_k == Sz::Fit } else { soft && !intrinsic_max(&bands[t]) }).collect();
                    for (&t, d) in aff.iter().zip(spread(extra, &cap, &hard)) {
                        local[t - it.start] += d;
                    }
                }
                for t in r {
                    planned[t] = planned[t].max(local[t - it.start]);
                }
            }
            for (t, &p) in planned.iter().enumerate() {
                if p > 0 || pass == 1 && touched[t] {
                    let b = &mut bands[t];
                    if pass == 0 {
                        b.base = (i64::from(b.base) + p).min(i64::from(POS)) as i32;
                        b.limit = b.limit.max(b.base);
                    } else {
                        let l = if b.limit >= LIM { b.base } else { b.limit };
                        b.limit = ((i64::from(l) + p).min(i64::from(LIM - 1))) as i32;
                    }
                }
            }
        }
    }
    // flex トラックをまたぐ子は、flex トラックだけに配る
    let mut planned = alloc::vec![0i64; n];
    for it in &flexed {
        let r = it.start..it.start + it.span;
        // またぐ範囲の始まりから数える
                let mut local = alloc::vec![0i64; it.span];
        let subs: [(fn(&Band) -> bool, i32); 3] = [(Band::intrinsic_min, if it.span == 1 { it.min } else { it.smin }), (|b| b.min_k == Sz::Min, it.minc), (|b| b.min_k == Sz::Max, it.maxc)];
        for (pick, c) in subs {
            let aff: Vec<usize> = r.clone().filter(|&t| bands[t].max_k == Sz::Fr && pick(&bands[t])).collect();
            if aff.is_empty() {
                continue;
            }
            let cur: i64 = r.clone().map(|t| i64::from(bands[t].base) + local[t - it.start]).sum();
            let extra = i64::from(c) - cur - gaps(it.start, it.span);
            if extra > 0 {
                // fr の比で配る（合計が 0 なら等分）
                let sum: i64 = aff.iter().map(|&t| i64::from(bands[t].fr)).sum();
                let mut left = extra;
                for (k, &t) in aff.iter().enumerate() {
                    let d = if k + 1 == aff.len() { left } else if sum > 0 { extra * i64::from(bands[t].fr) / sum } else { extra / aff.len() as i64 };
                    local[t - it.start] += d;
                    left -= d;
                }
            }
        }
        for t in r {
            planned[t] = planned[t].max(local[t - it.start]);
        }
    }
    for (b, &p) in bands.iter_mut().zip(&planned) {
        b.base = (i64::from(b.base) + p).min(i64::from(POS)) as i32;
    }
    for b in bands.iter_mut() {
        if b.limit >= LIM || b.max_k == Sz::Fr {
            b.limit = b.base;
        }
        if b.max_k == Sz::Fit {
            b.limit = b.limit.min(b.max_len);
        }
        b.limit = b.limit.max(b.base);
    }
    let total_gaps = gaps(0, n);
    let sum = |bands: &[Band]| bands.iter().map(|b| i64::from(b.base)).sum::<i64>();
    // 空きを成長限界まで等分する
    match mode {
        Mode::Definite(space) => {
            let free = i64::from(space) - sum(bands) - total_gaps;
            if free > 0 {
                let aff: Vec<usize> = (0..n).filter(|&t| !bands[t].collapsed).collect();
                let cap: Vec<i64> = aff.iter().map(|&t| i64::from(bands[t].limit - bands[t].base)).collect();
                let room: i64 = cap.iter().sum();
                for (&t, d) in aff.iter().zip(spread(free.min(room), &cap, &alloc::vec![false; aff.len()])) {
                    bands[t].base += d as i32;
                }
            }
        }
        Mode::Max => {
            for b in bands.iter_mut() {
                b.base = b.limit;
            }
        }
        Mode::Min => {}
    }
    // flex トラックを広げる
    if bands.iter().any(|b| b.max_k == Sz::Fr) {
        let fl: Vec<usize> = (0..n).filter(|&t| bands[t].max_k == Sz::Fr && bands[t].fr > 0).collect();
        let unit = match mode {
            Mode::Definite(space) => {
                let fixed: i64 = bands.iter().filter(|b| !(b.max_k == Sz::Fr && b.fr > 0)).map(|b| i64::from(b.base)).sum();
                let tr: Vec<(i32, i32)> = fl.iter().map(|&t| (bands[t].fr, bands[t].base)).collect();
                find_fr(&tr, i64::from(space) - total_gaps - fixed)
            }
            _ => {
                let mut unit = 0i64;
                for &t in &fl {
                    let b = &bands[t];
                    unit = unit.max(if b.fr > ONE_F { i64::from(b.base) * i64::from(ONE_F) / i64::from(b.fr) } else { i64::from(b.base) });
                }
                for it in &flexed {
                    let r = it.start..it.start + it.span;
                    let c = i64::from(if mode == Mode::Min { it.minc } else { it.maxc });
                    let fixed: i64 = r.clone().filter(|&t| !(bands[t].max_k == Sz::Fr && bands[t].fr > 0)).map(|t| i64::from(bands[t].base)).sum();
                    let tr: Vec<(i32, i32)> = r.filter(|&t| bands[t].max_k == Sz::Fr && bands[t].fr > 0).map(|t| (bands[t].fr, bands[t].base)).collect();
                    if !tr.is_empty() {
                        unit = unit.max(find_fr(&tr, c - gaps(it.start, it.span) - fixed));
                    }
                }
                unit
            }
        };
        for &t in &fl {
            let b = &mut bands[t];
            let v = (unit * i64::from(b.fr) / i64::from(ONE_F)).min(i64::from(POS));
            b.base = b.base.max(v as i32);
        }
    }
    // auto の上限を持つトラックに、残りを等分する
    if let Mode::Definite(space) = mode {
        let free = i64::from(space) - sum(bands) - total_gaps;
        let k = bands.iter().filter(|b| b.max_k == Sz::Auto && !b.collapsed).count() as i64;
        if stretch && free > 0 && k > 0 {
            for b in bands.iter_mut().filter(|b| b.max_k == Sz::Auto && !b.collapsed) {
                b.base += (free / k) as i32;
            }
        }
    }
}
