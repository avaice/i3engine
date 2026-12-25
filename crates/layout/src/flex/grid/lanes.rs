//! grid-lanes（CSS Grid 3）。片方の軸だけにトラックがあり、もう片方の軸には箱を詰めて積む
use alloc::collections::VecDeque;
use core::cell::Cell;

use super::*;

const MAX_LANES: usize = 1000;
const FAR: i32 = i32::MAX;

/// トラックを並べる軸。0 は列、1 は行
pub(super) fn axis_of(st: Style<'_>) -> usize {
    let g = st.grid;
    g.lanes.rows.unwrap_or(g.template_columns == 0 && g.template_rows != 0) as usize
}

/// 軸 axis（0 は横、1 は縦）の始まりが、反対の側か
pub(super) fn reversed(st: Style<'_>, axis: usize) -> bool {
    let l = st.grid.lanes;
    if axis_of(st) == axis { l.track_reverse } else { l.fill_reverse }
}

/// flow-start と flow-end を、並べる向き（rev は逆向き）の start と end にする
pub(super) fn flow_side(a: Align, rev: bool) -> Align {
    match a {
        Align::FlexStart if !rev => Align::Start,
        Align::FlexEnd if rev => Align::Start,
        Align::FlexStart | Align::FlexEnd => Align::End,
        _ => a,
    }
}

/// 置く場所の決まらない子の寄与にする。count はトラックの数
pub(super) fn everywhere(sizes: &mut [SzItem], count: usize) {
    for it in sizes {
        (it.start, it.room) = (0, count);
    }
}

/// 同じ範囲をまたぐ寄与を、大きい方にまとめる
pub(super) fn merge(sizes: &mut Vec<SzItem>) {
    sizes.sort_unstable_by_key(|s| (s.start, s.span, s.room));
    sizes.dedup_by(|b, a| {
        let same = (a.start, a.span, a.room) == (b.start, b.span, b.room);
        if same {
            *a = a.max(b);
        }
        same
    });
}

// つぶれていないトラックだけをまたぐ始まりを選ぶ。none[i] は、i 番目より前のつぶれたトラックの数
struct Open(Vec<usize>);

impl Open {
    fn new(collapsed: impl Iterator<Item = bool>) -> Open {
        let mut n = 0;
        Open(core::iter::once(0).chain(collapsed.map(|c| {
            n += usize::from(c);
            n
        })).collect())
    }

    // start から room 個の中で、span 個をまたげる始まり。どれもつぶれたトラックに掛かるなら、全部
    fn starts(&self, start: usize, room: usize, span: usize) -> Vec<usize> {
        let all = start..start + (room + 1).saturating_sub(span);
        let open: Vec<usize> = all.clone().filter(|&s| self.0[s + span] == self.0[s]).collect();
        if open.is_empty() { all.collect() } else { open }
    }
}

/// 置きうる所へ広げるときの、またぐトラックの延べ数の上限の目安。レイアウト全体で数え、超えるなら置く所を間引く
pub(crate) const MAX_SPREAD: usize = 1 << 23;
// 1 回の size_tracks での上限
const MAX_SPREAD_ONCE: usize = 1 << 21;

/// 置く場所の決まらない寄与を、置きうるすべての所に置いたものにする
pub(super) fn spread_out(items: &[SzItem], bands: &[Band], left: &Cell<usize>) -> Vec<SzItem> {
    if items.iter().all(|it| it.room == 0) {
        return items.to_vec();
    }
    let cost = items.iter().filter(|it| it.room > 0).fold(0u64, |sum, it| sum.saturating_add((it.room + 1).saturating_sub(it.span) as u64 * (it.span + 8) as u64));
    let most = left.get().min(MAX_SPREAD_ONCE);
    // 32 ビットでも、延べ数と間隔があふれないようにする
    let step = (cost / (most as u64 + 1)).saturating_add(1);
    left.set(left.get().saturating_sub((cost / step) as usize));
    let open = Open::new(bands.iter().map(|b| b.collapsed));
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        if it.room == 0 {
            out.push(*it);
            continue;
        }
        let starts = open.starts(it.start, it.room, it.span);
        let last = starts.len().saturating_sub(1);
        out.extend(starts.iter().enumerate().filter(|&(i, _)| i as u64 % step == 0 || i == last).map(|(_, &start)| SzItem { start, room: 0, ..*it }));
    }
    out
}

// 箱を積んだ所。位置は積む向きに測る
#[derive(Clone, Copy)]
struct Spot {
    start: usize,
    span: usize,
    pos: i32,
    // 余白まで含む大きさ。負の余白で負になりうる
    size: i32,
}

impl Spot {
    fn end(&self) -> i32 {
        cl(self.pos.saturating_add(self.size.max(0)))
    }
}

// 箱を積んでいく途中の、トラックごとの空き
struct Pile {
    // 空いている範囲（始まり, 終わり）。最後は末尾で、終わりがない
    free: Vec<Vec<(i32, i32)>>,
    open: Open,
    // トラックの端。dense で同じ広さの所を探すのに使う
    edges: Vec<(i32, i32)>,
    // 次に置く線。track-reverse では終わりから数える
    cursor: usize,
    gap: i32,
    // 同じ高さとみなす差。infinite は FAR
    tie: i32,
    dense: bool,
    reverse: bool,
    spots: Vec<Spot>,
    // fits で使い回す、トラックごとの調べている空き
    at: Vec<usize>,
}

/// 途中の空きを探すのに調べる回数の上限。レイアウト全体で数え、使いきったら、残りの箱は末尾に積む
pub(crate) const MAX_LOOKS: usize = 1 << 25;

impl Pile {
    fn new(st: Style<'_>, bands: &[Band], edges: Vec<(i32, i32)>, gap: i32, tie: i32) -> Pile {
        Pile {
            free: alloc::vec![alloc::vec![(0, FAR)]; bands.len()],
            open: Open::new(bands.iter().map(|b| b.collapsed)),
            edges,
            cursor: 0,
            gap,
            tie,
            dense: st.grid.lanes_dense,
            reverse: st.grid.lanes.track_reverse,
            spots: Vec::new(),
            at: Vec::new(),
        }
    }

    // トラックの末尾
    fn tail(&self, track: usize) -> i32 {
        self.free[track].last().map_or(0, |f| f.0)
    }

    fn top(&self, start: usize, span: usize) -> i32 {
        (start..start + span).map(|t| self.tail(t)).max().unwrap_or(0)
    }

    // span 個のトラックをまたげる始まりの番号を、置く順に
    fn starts(&self, span: usize) -> Vec<usize> {
        let mut list = self.open.starts(0, self.free.len(), span);
        if self.reverse {
            list.reverse();
        }
        list
    }

    // 始まりごとの、span 個のトラックの末尾の最大
    fn tops(&self, span: usize) -> Vec<i32> {
        let tails: Vec<i32> = (0..self.free.len()).map(|t| self.tail(t)).collect();
        // 最大になりうるトラックを、末尾の大きい順に持つ
        let mut high: VecDeque<usize> = VecDeque::new();
        let mut out = Vec::with_capacity(tails.len());
        for t in 0..tails.len() {
            while high.back().is_some_and(|&b| tails[b] <= tails[t]) {
                high.pop_back();
            }
            high.push_back(t);
            if t + 1 >= span {
                let start = t + 1 - span;
                while high.front().is_some_and(|&f| f < start) {
                    high.pop_front();
                }
                out.push(high.front().map_or(0, |&f| tails[f]));
            }
        }
        out
    }

    // 始まりの番号を、置く順に数えた線の番号にする
    fn line(&self, start: usize, span: usize) -> usize {
        if self.reverse { self.free.len() - start - span } else { start }
    }

    // 自動配置の箱を置くトラック
    fn pick(&self, span: usize) -> usize {
        let list: Vec<(usize, i32)> = {
            let tops = self.tops(span);
            self.starts(span).into_iter().map(|s| (s, tops[s])).collect()
        };
        let least = list.iter().map(|l| l.1).min().unwrap_or(0);
        let mut tied = list.iter().filter(|l| l.1 <= least.saturating_add(self.tie)).map(|l| l.0);
        let first = tied.clone().next().unwrap_or(0);
        tied.find(|&s| self.line(s, span) >= self.cursor).unwrap_or(first)
    }

    // start から span 個のトラックのどれにも、大きさ size の空きがある、いちばん手前の位置。most まで探す
    fn fits(&mut self, start: usize, span: usize, size: i32, most: i32, looks: &mut usize) -> Option<i32> {
        let tracks = &self.free[start..start + span];
        *looks = looks.checked_sub(span)?;
        self.at.clear();
        self.at.resize(span, 0);
        let at = &mut self.at;
        let mut pos = 0;
        // 続けて入ったトラックの数。空きは手前から順に並んでいるので、戻らずにたどる
        let (mut good, mut t) = (0, 0);
        while good < span {
            let (from, end) = loop {
                *looks = looks.checked_sub(1)?;
                match tracks[t].get(at[t]) {
                    Some(f) if f.0.max(pos).saturating_add(size) <= f.1 => break *f,
                    Some(_) => at[t] += 1,
                    None => return None,
                }
            };
            debug_assert!(from <= end);
            if from > pos {
                (pos, good) = (from, 0);
            }
            if pos > most {
                return None;
            }
            good += 1;
            t = (t + 1) % span;
        }
        Some(pos)
    }

    // 大きさ size の箱が入る、途中の空き。limit より手前だけを探す
    fn hole(&mut self, spot: &Spot, auto: bool, looks: &mut usize) -> Option<(usize, i32)> {
        // 始まりの一覧を作る分も数える
        *looks = looks.saturating_sub(self.free.len());
        if *looks == 0 {
            return None;
        }
        let wide = |p: &Pile, s: usize| p.edges.get(s + spot.span - 1).map(|e| e.1 - p.edges[s].0);
        let starts = if auto { self.starts(spot.span) } else { alloc::vec![spot.start] };
        let own = wide(self, spot.start);
        let mut list: Vec<(usize, i32)> = Vec::new();
        for s in starts {
            if wide(self, s) == own && let Some(pos) = self.fits(s, spot.span, spot.size.max(0), spot.pos, looks) {
                list.push((s, pos));
            }
        }
        let least = list.iter().map(|l| l.1).min()?;
        // いまの場所のままなら、動かさない
        list.into_iter().find(|l| l.1 <= least.saturating_add(self.tie)).filter(|&l| l != (spot.start, spot.pos))
    }

    // 大きさの決まった箱を置く。auto は自動配置。戻り値は置いた所
    fn put(&mut self, start: usize, span: usize, size: i32, auto: bool, looks: &mut usize) -> Spot {
        let mut spot = Spot { start, span, pos: self.top(start, span), size };
        let hole = if self.dense { self.hole(&spot, auto, looks) } else { None };
        match hole {
            Some((start, pos)) => (spot.start, spot.pos) = (start, pos),
            None if auto => self.cursor = self.line(start, span) + span,
            None => {}
        }
        let (from, to) = (spot.pos, cl(spot.pos.saturating_add(spot.size.saturating_add(self.gap).max(0))));
        for t in &mut self.free[spot.start..spot.start + span] {
            // 空きは手前から順に並んでいる
            let Some(i) = t.partition_point(|f| f.0 <= from).checked_sub(1).filter(|&i| spot.end() <= t[i].1) else { continue };
            let (a, b) = t[i];
            // 前の空きの終わりには、間隔も要る
            let parts = [(a, from.saturating_sub(self.gap)), (to, b)];
            t.splice(i..=i, parts.into_iter().filter(|p| p.0 <= p.1 && (p.0 < from || p.1 == b)));
        }
        self.spots.push(spot);
        spot
    }

    // 積んだ範囲の大きさ
    fn extent(&self) -> i32 {
        self.spots.iter().map(Spot::end).max().unwrap_or(0)
    }

    // 箱ごとの、すぐ後ろの空き。最後の箱の後ろは end まで
    fn slack(&self, end: i32) -> Vec<i32> {
        let mut out = alloc::vec![FAR; self.spots.len()];
        let mut order: Vec<usize> = (0..self.spots.len()).collect();
        order.sort_unstable_by_key(|&i| (self.spots[i].pos, i));
        let mut next = alloc::vec![end; self.free.len()];
        for &i in order.iter().rev() {
            let s = self.spots[i];
            for n in &mut next[s.start..s.start + s.span] {
                out[i] = out[i].min((*n - s.end()).max(0));
                *n = s.pos - self.gap;
            }
        }
        out
    }
}

// 子を並べる枠
struct Lanes<'b> {
    node: NodeId,
    axis: usize,
    // 中身の箱の左上と幅
    at: [i32; 3],
    height: Option<i32>,
    plan: &'b GridPlan,
    tracks: &'b Axis,
}

impl<'a> Lay<'a> {
    /// grid-lanes として並べるなら、トラックを並べる軸。親の積む軸を使う subgrid も、その軸に箱を積む
    pub(super) fn lanes_axis(&self, node: NodeId, st: Style<'a>) -> Option<usize> {
        if st.boxs.display.is_lanes() {
            return Some(axis_of(st));
        }
        let sub = self.subs.get(&(node.index() as u32))?;
        sub.0.iter().position(|s| s.as_ref().is_some_and(|s| s.lines.is_empty())).map(|stack| 1 - stack)
    }

    fn lanes_sub(&self, node: NodeId, axis: usize) -> SubGrid {
        let mut out = SubGrid::default();
        out.0[axis] = self.subs.get(&(node.index() as u32)).and_then(|s| s.0[axis].clone()).filter(|s| !s.lines.is_empty());
        out
    }

    /// トラックと、子が置かれる範囲。size は中身の箱の大きさ、guess は auto repeat のトラックの見積もり
    #[inline(never)]
    pub(super) fn lanes_plan(&self, st: Style<'a>, items: &[FItem<'a>], axis: usize, size: (Option<i32>, Option<i32>), sub: &SubGrid, guess: &[i32]) -> GridPlan {
        let g = st.grid;
        let gap_of = |l: Len, of: Option<i32>| self.len(gap(l), of.unwrap_or(0)).unwrap_or(0).max(0);
        let (gx, gy) = (gap_of(st.flex.column_gap, size.0), gap_of(st.flex.row_gap, size.1));
        let (template, auto, base, gap, fill) =
            if axis == 0 { (g.template_columns, g.auto_columns, size.0, gx, self.fill) } else { (g.template_rows, g.auto_rows, size.1, gy, 0) };
        let (mut bands, mut names) = self.grid_tracks(template, base, gap, fill, guess, MAX_LANES);
        let areas = self.styles.areas(g.template_areas);
        let mut explicit = bands.len().max(areas.first().map_or(0, |a| if axis == 0 { a.columns.1 } else { a.rows.1 }) as usize).min(MAX_LANES);
        let from = sub.0[axis].as_ref();
        if let Some(from) = from {
            explicit = from.lines.len() - 1;
            names = self.sub_names(template, from.lines.len());
            bands = from.edges.iter().map(|e| Band { min_k: Sz::Fixed, max_k: Sz::Fixed, min_len: e.1 - e.0, max_len: e.1 - e.0, ..Band::AUTO }).collect();
        }
        let mut lines = self.grid_line_names(names, explicit, areas, axis == 0);
        for (line, names) in lines.iter_mut().zip(from.iter().flat_map(|f| &f.lines)) {
            line.extend(names.iter().cloned());
        }
        let limit = if from.is_some() { explicit } else { MAX_LANES };
        let mut count = explicit.max(1);
        let mut wants = Vec::with_capacity(items.len());
        for it in items {
            let (start, span) = if !it.el {
                (None, 1)
            } else if axis == 0 {
                self.grid_span(it.st.grid.column_start, it.st.grid.column_end, explicit, &lines, from.is_some())
            } else {
                self.grid_span(it.st.grid.row_start, it.st.grid.row_end, explicit, &lines, from.is_some())
            };
            let span = span.clamp(1, limit);
            let start = start.map(|s| s.min(limit - span));
            count = count.max(start.unwrap_or(0) + span);
            wants.push((start, span));
        }
        extend_tracks(&mut bands, count, &self.grid_tracks(auto, base, gap, 0, &[], MAX_LANES).0);
        // auto-fit は、中身の入る見込みのないトラックをつぶす
        let mut used = alloc::vec![false; count];
        for (start, span) in &wants {
            if let Some(s) = start {
                used[*s..s + span].fill(true);
            }
        }
        let auto: usize = wants.iter().filter(|w| w.0.is_none()).map(|w| w.1).sum();
        used[..auto.min(count)].fill(true);
        for (b, used) in bands.iter_mut().zip(used) {
            b.collapsed &= !used;
        }
        let cells = wants.iter().enumerate().map(|(item, &(start, span))| {
            let (at, free) = (start.unwrap_or(0), start.is_none());
            if axis == 0 { GCell { item, row: 0, col: at, cs: span, rs: 1, free } } else { GCell { item, row: at, col: 0, cs: 1, rs: span, free } }
        });
        let (stack, ends) = (alloc::vec![Band::AUTO], alloc::vec![Vec::new(); 2]);
        let (cols, rows, col_lines, row_lines, explicit) =
            if axis == 0 { (bands, stack, lines, ends, (explicit, 1)) } else { (stack, bands, ends, lines, (1, explicit)) };
        GridPlan { cells: cells.collect(), cols, rows, gx, gy, col_lines, row_lines, explicit, stack: Some(1 - axis) }
    }

    // auto repeat の中に、大きさが中身で決まるトラックがあるときの、それぞれの見積もり（CSS Grid 3 §3.1.1）
    #[inline(never)]
    fn lanes_guess(&self, st: Style<'a>, axis: usize, base: Option<i32>, plan: &GridPlan, sizes: &[SzItem]) -> Option<Vec<i32>> {
        let list = self.styles.tracks([st.grid.template_columns, st.grid.template_rows][axis]);
        let at = list.iter().position(|t| matches!(t, Track::Repeat(RepeatCount::AutoFill | RepeatCount::AutoFit, _)))?;
        let Track::Repeat(_, n) = list[at] else { return None };
        // 繰り返す部分は、展開したトラックの並びから取り出す
        let tracks = |part: &[Track]| {
            let mut left = 0usize;
            let mut times = 1;
            let mut sum = 0;
            for t in part {
                match t {
                    Track::Repeat(RepeatCount::Count(n), len) => (times, left) = (*n as usize, *len as usize),
                    _ => {
                        sum += if matches!(t, Track::Size(_)) { times } else { 0 };
                        left = left.saturating_sub(1);
                        if left == 0 {
                            times = 1;
                        }
                    }
                }
            }
            sum
        };
        let before = tracks(&list[..at]);
        let per = tracks(&list[at + 1..at + 1 + n as usize]);
        let (bands, gap) = if axis == 0 { (&plan.cols, plan.gx) } else { (&plan.rows, plan.gy) };
        let body = bands.get(before..before + per)?;
        if base.is_none() && self.fill == 0 || body.iter().all(|b| b.min_k == Sz::Fixed || b.max_k == Sz::Fixed) {
            return None;
        }
        let most = sizes.iter().map(|s| s.span).max().unwrap_or(1);
        let times = ((2 * per + most).saturating_sub(2) / per.max(1)).max(1);
        let mut bands: Vec<Band> = (0..times).flat_map(|_| body.iter().map(|b| Band { collapsed: false, ..*b })).collect();
        // 置く場所の指定は見ない
        let mut all = sizes.iter().map(|s| SzItem { span: s.span.min(bands.len()), ..*s }).collect::<Vec<_>>();
        everywhere(&mut all, bands.len());
        merge(&mut all);
        size_tracks(&mut bands, &all, gap, Mode::Max, false, &self.spread);
        Some((0..per).map(|i| bands.iter().skip(i).step_by(per).map(|b| b.base).max().unwrap_or(0)).collect())
    }

    // 列を並べるときの計画。auto repeat の数は、中身の見積もりで決め直す
    #[inline(never)]
    fn lanes_cols(&mut self, st: Style<'a>, items: &[FItem<'a>], size: (Option<i32>, Option<i32>), sub: &SubGrid) -> GridPlan {
        let plan = self.lanes_plan(st, items, 0, size, sub, &[]);
        let repeats = |t: &Track| matches!(t, Track::Repeat(RepeatCount::AutoFill | RepeatCount::AutoFit, _));
        if sub.0[0].is_some() || !self.styles.tracks(st.grid.template_columns).iter().any(repeats) {
            return plan;
        }
        let sizes: Vec<SzItem> = plan.cells.iter().map(|c| self.col_size(st, &items[c.item], &plan, c, None)).collect();
        match self.lanes_guess(st, 0, size.0, &plan, &sizes) {
            Some(guess) => self.lanes_plan(st, items, 0, size, sub, &guess),
            None => plan,
        }
    }

    // fit-tolerance。割合は、トラックを並べる軸の大きさが基準
    fn tie(&self, st: Style<'a>, size: i32) -> i32 {
        match st.grid.tolerance {
            Len::None => FAR,
            Len::Normal => st.text.font_size,
            l => self.len(l, size).unwrap_or(0).max(0),
        }
    }

    #[inline(never)]
    pub(super) fn lanes_intrinsic(&mut self, node: NodeId, st: Style<'a>, axis: usize) -> (i32, i32) {
        let items = self.flex_items(node, st);
        let sub = if axis == 0 { SubGrid::default() } else { self.lanes_sub(node, axis) };
        if axis == 0 {
            let plan = self.lanes_cols(st, &items, (None, None), &sub);
            self.fill = 0;
            let sizes = self.grid_col_items(st, &items, &plan, None);
            return self.track_sums(&plan, &sizes);
        }
        self.fill = 0;
        let height = (self.intr_h != UNSET).then_some(self.intr_h);
        let plan = self.lanes_plan(st, &items, 1, (None, height), &sub, &[]);
        // 幅が行の高さで変わる子があれば、先に行の大きさを決める
        let tall = |it: &FItem<'a>| {
            let pct = matches!(it.st.size.height, Len::Percent(_) | Len::Calc(_) | Len::Stretch);
            it.el && (self.wants_sub(it, 0) || self.wants_sub(it, 1) || pct || it.st.boxs.aspect_ratio.ratio.is_some() || self.axes_of(it.node, it.st) != self.styles.1)
        };
        let (plan, rows) = if items.iter().any(tall) { self.known_lanes(node, st, &items, plan, height, &sub) } else { (plan, None) };
        let edges = rows.as_ref().map_or_else(|| fixed_edges(&plan), |r| r.edges.clone());
        let tie = self.tie(st, height.unwrap_or(0));
        // 前に測ったトラックと、その大きさ
        let mut seen: Vec<Option<(usize, SzItem)>> = alloc::vec![None; plan.cells.len()];
        let mut run = |pick: fn(&SzItem) -> i32| {
            let mut pile = Pile::new(st, &plan.rows, edges.clone(), plan.gx, tie);
            for (c, seen) in plan.cells.iter().zip(&mut seen) {
                let start = if c.free { pile.pick(c.rs) } else { c.row };
                let size = match *seen {
                    Some((at, size)) if at == start || rows.is_none() || !self.may_redo() => size,
                    _ => self.col_size(st, &items[c.item], &plan, &GCell { row: start, ..*c }, rows.as_ref()),
                };
                *seen = Some((start, size));
                pile.put(start, c.rs, pick(&size), c.free, &mut self.looks);
            }
            pile.extent()
        };
        let (mn, mx) = (run(|s| s.minc), run(|s| s.maxc));
        (mn, mx.max(mn))
    }

    // 幅を測るときの、行の大きさ。中身で決まるなら、子を並べて測る
    #[inline(never)]
    fn known_lanes(&mut self, node: NodeId, st: Style<'a>, items: &[FItem<'a>], plan: GridPlan, height: Option<i32>, sub: &SubGrid) -> (GridPlan, Option<Axis>) {
        if let Some(from) = &sub.0[1] {
            let edges = Some(&from.edges).filter(|e| !e.is_empty()).cloned();
            return (plan, edges.map(|edges| Axis { target: edges.last().map_or(0, |e| e.1), edges }));
        }
        if plan.rows.iter().all(|b| b.collapsed || b.min_k == Sz::Fixed && b.max_k == Sz::Fixed) {
            let edges = fixed_edges(&plan);
            return (plan, Some(Axis { target: edges.last().map_or(0, |e| e.1), edges }));
        }
        if self.depth >= MAX_DEPTH || !self.may_redo() {
            return (plan, None);
        }
        self.depth += 1;
        self.work = self.work.saturating_add(1);
        let outer = core::mem::replace(&mut self.intr_h, UNSET);
        // 測るだけなので、外の箱の記録には残さない
        let frame = self.inc.as_ref().and_then(|i| i.frames.last().copied());
        let (plan, rows) = self.lane_rows(node, st, items, [0, 0, LIM], height, 0, sub);
        if let (Some(i), Some(frame)) = (self.inc.as_deref_mut(), frame) {
            i.frames.pop();
            i.frames.push(frame);
        }
        self.intr_h = outer;
        self.depth -= 1;
        (plan, Some(rows))
    }

    // 子 1 つを並べる。at は左上と幅、h は領域の高さ、size は積む軸の大きさ（余白まで含む）
    #[inline(never)]
    fn lane_item(&mut self, node: NodeId, st: Style<'a>, it: &FItem<'a>, axis: usize, at: [i32; 3], h: Option<i32>, size: Option<i32>) -> BoxOut {
        let [x, y, w] = at;
        if !it.el {
            let w = if axis == 0 {
                w
            } else {
                let (mn, mx) = self.item_intrinsic(it);
                w.max(mn).min(mx)
            };
            return self.item_box(|s| s.anon_box(node, it.node, it.st, x, y, w));
        }
        let (mut cx, mut opt, margins) = self.grid_input(st, it, x, y, w, if axis == 0 { None } else { h });
        cx.h = h.unwrap_or(UNSET);
        if axis == 1 {
            // 縦横比があれば、行の高さから幅が決まる
            let ratio = h.filter(|_| size.is_none() && it.st.boxs.aspect_ratio.ratio.is_some() && it.st.size.width == Len::Auto && fills_y(st, it.st) && self.replaced_kind(it.node).is_none());
            let size = size.or(ratio.map(|h| self.item_across(st, it, h).1 + margins));
            // 積む軸では、中身の幅になる
            (opt.auto_margin, opt.wmode) = (false, size.map_or(WMode::Shrink, |v| WMode::Fixed((v - margins).max(0))));
        } else if let Some(v) = size {
            let my = [0, 2].iter().map(|&i| self.len(it.st.size.margin[i], w).unwrap_or(0)).sum::<i32>();
            opt.force_h = (v - my).max(0);
        }
        let mut out = self.item_box(|l| l.layout_box(it.node, it.st, &cx, &opt));
        if axis == 0 && !opt.auto_margin {
            let align = flow_side(Self::justify_of(st, it.st), st.grid.lanes.track_reverse);
            let dx = snap(Self::side_offset(align, w - out.w - margins, true, Self::justify_safe(st, it.st), crate::turn::rtl(&st.text)));
            self.shift(out.from, self.mark(), dx, 0);
            out.x += dx;
            if out.lines != crate::incr::NO_OVER {
                (out.lines[0], out.lines[2]) = (out.lines[0] + px_of(dx), out.lines[2] + px_of(dx));
            }
        }
        out
    }

    // i 番目の子を、start から始まるトラックに並べる。並べた領域（左上と幅）も返す
    #[inline(never)]
    fn lane_put(&mut self, st: Style<'a>, l: &Lanes, items: &[FItem<'a>], i: usize, start: usize, size: Option<i32>) -> (BoxOut, [i32; 3]) {
        let c = l.plan.cells[i];
        let it = &items[c.item];
        let [x, y, w] = l.at;
        let (cell, area, h, ends) = if l.axis == 0 {
            let (dx, cw) = l.tracks.span(start, c.cs);
            let left = x + if crate::turn::rtl(&st.text) { w - dx - cw } else { dx };
            (GCell { col: start, ..c }, [left, y, cw], l.height, [Some(l.tracks), None])
        } else {
            let (top, ch) = l.tracks.span(start, c.rs);
            (GCell { row: start, ..c }, [x, y + top, w], Some(ch), [None, Some(l.tracks)])
        };
        self.pass_tracks(st, it, l.plan, &cell, area[2], ends);
        (self.lane_item(l.node, st, it, l.axis, area, h, size), area)
    }

    // 積む軸で、後ろの空きいっぱいに伸ばすか。normal は伸ばさない
    fn lane_stretch(&self, st: Style<'a>, it: &FItem<'a>, axis: usize) -> bool {
        let (s, f) = (it.st, it.st.flex);
        let pick = |own: Align, all: Align| if own == Align::Auto { all } else { own };
        let (align, size, ends) =
            if axis == 0 { (pick(f.align_self, st.flex.align_items), s.size.height, [0, 2]) } else { (pick(f.justify_self, st.flex.justify_items), s.size.width, [1, 3]) };
        it.el && align == Align::Stretch && size == Len::Auto && ends.iter().all(|&i| s.size.margin[i] != Len::Auto)
    }

    // 並べた子の、積む軸の大きさ（余白まで含む）。at は並べた位置
    fn lane_size(&self, it: &FItem<'a>, axis: usize, out: &BoxOut, at: [i32; 3]) -> i32 {
        if axis == 0 {
            return out.y - at[1] + out.h + out.mb.value();
        }
        let margin = |i: usize| if it.el { self.len(it.st.size.margin[i], at[2]).unwrap_or(0) } else { 0 };
        out.w + margin(1) + margin(3)
    }

    // 積む軸での、余り free の中の位置（積む向きに測る）
    fn lane_offset(&self, st: Style<'a>, it: &FItem<'a>, axis: usize, free: i32) -> i32 {
        let rev = st.grid.lanes.fill_reverse;
        if !it.el {
            return 0;
        }
        let m = it.st.size.margin;
        let auto = if axis == 0 { [m[0], m[2]] } else if crate::turn::rtl(&st.text) { [m[1], m[3]] } else { [m[3], m[1]] }.map(|l| l == Len::Auto);
        let (align, safe) =
            if axis == 0 { (Self::align_of(st, it.st, true), Self::safe_of(st, it.st, true)) } else { (Self::justify_of(st, it.st), Self::justify_safe(st, it.st)) };
        let at = match auto {
            [true, true] => free.max(0) / 2,
            [true, false] => free.max(0),
            [false, true] => 0,
            _ => return self.stack_offset(st, align, axis, free, safe),
        };
        if rev { free - at } else { at }
    }

    // 積む軸で、余り free の中の揃え方 align の位置（積む向きに測る）
    fn stack_offset(&self, st: Style<'a>, align: Align, axis: usize, free: i32, safe: bool) -> i32 {
        let rev = st.grid.lanes.fill_reverse;
        let rtl = axis == 1 && crate::turn::rtl(&st.text);
        // 始まりの側か、終わりの側か
        let end = match flow_side(align, rev) {
            _ if safe && free < 0 => false,
            Align::Center | Align::SpaceAround | Align::SpaceEvenly if free > 0 || align == Align::Center => return free / 2,
            Align::Start | Align::SpaceAround | Align::SpaceEvenly => false,
            Align::End => true,
            Align::Left if axis == 1 => rtl,
            Align::Right if axis == 1 => !rtl,
            Align::Left | Align::Right => false,
            _ => return 0,
        };
        if end != rev { free } else { 0 }
    }

    #[inline(never)]
    pub(super) fn lanes(&mut self, node: NodeId, st: Style<'a>, axis: usize, at: [i32; 3], height: Option<i32>, min_h: i32) -> i32 {
        let [x, y, w] = at;
        let items = self.flex_items(node, st);
        let abs_start = self.abs.len();
        self.flex_abs(node, x, y);
        let abs_end = self.abs.len();
        let sub = self.lanes_sub(node, axis);
        let rtl = crate::turn::rtl(&st.text);
        let lanes = st.grid.lanes;
        let (plan, tracks) = if axis == 0 {
            let mut plan = self.lanes_cols(st, &items, (Some(w), height), &sub);
            let xs = match &sub.0[0] {
                Some(from) => Axis { edges: from.edges.clone(), target: w },
                None => self.grid_columns(st, &items, &mut plan, w, None),
            };
            (plan, xs)
        } else {
            self.lane_rows(node, st, &items, at, height, min_h, &sub)
        };
        let gap = if axis == 0 { plan.gy } else { plan.gx };
        let tie = self.tie(st, tracks.target);
        let mut pile = Pile::new(st, if axis == 0 { &plan.cols } else { &plan.rows }, tracks.edges.clone(), gap, tie);
        let l = Lanes { node, axis, at, height, plan: &plan, tracks: &tracks };
        let mut placed = Vec::with_capacity(items.len());
        let first = self.snapshot();
        for (i, c) in plan.cells.iter().enumerate() {
            let it = &items[c.item];
            let span = if axis == 0 { c.cs } else { c.rs };
            let start = if c.free { pile.pick(span) } else { c.col.max(c.row) };
            let before = self.snapshot();
            let (mut out, mut area) = self.lane_put(st, &l, &items, i, start, None);
            let size = self.lane_size(it, axis, &out, area);
            let spot = pile.put(start, span, size, c.free, &mut self.looks);
            // 前の空きに移った subgrid は、そこのトラックで並べ直す
            if spot.start != start && self.may_redo() && (self.wants_sub(it, 0) || self.wants_sub(it, 1)) {
                self.rewind(&before);
                (out, area) = self.lane_put(st, &l, &items, i, spot.start, None);
            }
            self.release(before);
            placed.push((out, self.mark(), area));
        }
        let extent = pile.extent();
        let target = if axis == 0 { height.unwrap_or(extent).max(min_h) } else { w };
        let (align, safe) = if axis == 0 { (st.flex.align_content, st.flex.safe & 8 != 0) } else { (st.flex.justify_content, st.flex.safe & 1 != 0) };
        // 積んだ範囲を動かさないなら、最後の箱の後ろの空きは、中身の箱の終わりまで
        let end = if stretchy(align) { extent.max(target) } else { extent };
        // 後ろの空きまで伸びる子があれば、大きさを決めて並べ直す
        let slack = pile.slack(end);
        let ends: Vec<i32> = pile.spots.iter().zip(&slack).map(|(s, slack)| s.end() + slack).collect();
        let sizes: Vec<Option<i32>> = (0..items.len())
            .map(|i| (slack[i] > 0 && self.lane_stretch(st, &items[plan.cells[i].item], axis)).then(|| pile.spots[i].size.max(0) + slack[i]))
            .collect();
        if sizes.iter().any(Option::is_some) && self.may_redo() {
            self.rewind(&first);
            for i in 0..items.len() {
                let (out, area) = self.lane_put(st, &l, &items, i, pile.spots[i].start, sizes[i]);
                pile.spots[i].size = self.lane_size(&items[plan.cells[i].item], axis, &out, area);
                placed[i] = (out, self.mark(), area);
            }
        }
        self.release(first);
        // 列の場所（右から左なら、右から数える）
        let column = |s: &Spot| {
            let (dx, cw) = tracks.span(s.start, s.span);
            x + if rtl { w - dx - cw } else { dx }
        };
        // 積んだ範囲を、中身の箱の中で揃える
        let align = if matches!(align, Align::SpaceBetween) { Align::FlexStart } else { align };
        let room = self.stack_offset(st, align, axis, target - extent, safe);
        let head = if lanes.fill_reverse { target - extent - room } else { room };
        for (i, (out, to, area)) in placed.into_iter().enumerate() {
            let it = &items[plan.cells[i].item];
            let spot = pile.spots[i];
            let free = ends[i] - spot.pos - spot.size;
            let pos = spot.pos + self.lane_offset(st, it, axis, free);
            // 中身の箱の始まりからの位置
            let from = head + if lanes.fill_reverse { extent - pos - spot.size } else { pos };
            let (dx, dy) = if axis == 0 {
                (column(&spot) - area[0], y + from - area[1])
            } else {
                let (top, ch) = tracks.span(spot.start, spot.span);
                let dy = y + top - area[1] + self.across(st, it, ch - (out.y - area[1] + out.h + out.mb.value()));
                (if rtl { w - from - spot.size } else { from }, dy)
            };
            self.shift(out.from, to, snap(dx), snap(dy));
            self.settle_lines(&out, snap(dx), snap(dy));
        }
        let along = Axis { edges: alloc::vec![(head, head + extent)], target };
        let (xs, ys) = if axis == 0 { (tracks, along) } else { (along, tracks) };
        let sizes = |a: &Axis| a.edges.iter().map(|e| e.1 - e.0).collect::<Vec<_>>();
        self.grids.insert(node.index() as u32, if axis == 0 { [sizes(&xs), Vec::new()] } else { [Vec::new(), sizes(&ys)] });
        self.grid_abs_areas(node, st, &plan, &xs, &ys, (x, y, w), abs_start..abs_end);
        self.grid_reach(node, st, &xs, &ys, (x, y, w));
        ys.target
    }

    // 行の中での縦の位置
    fn across(&self, st: Style<'a>, it: &FItem<'a>, free: i32) -> i32 {
        if !it.el {
            return 0;
        }
        let m = it.st.size.margin;
        match (m[0] == Len::Auto, m[2] == Len::Auto) {
            (true, true) => free.max(0) / 2,
            (true, false) => free.max(0),
            (false, true) => 0,
            _ => Self::side_offset(flow_side(Self::align_of(st, it.st, true), st.grid.lanes.track_reverse), free, false, Self::safe_of(st, it.st, true), false),
        }
    }

    // 行を並べるときの計画と、行の端の位置。子を一度並べて、高さを測る
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn lane_rows(&mut self, node: NodeId, st: Style<'a>, items: &[FItem<'a>], at: [i32; 3], height: Option<i32>, min_h: i32, sub: &SubGrid) -> (GridPlan, Axis) {
        let size = (Some(at[2]), height);
        let mut plan = self.lanes_plan(st, items, 1, size, sub, &[]);
        let mut sizes = Vec::new();
        if sub.0[1].as_ref().is_none_or(|s| s.edges.is_empty()) {
            let before = self.snapshot();
            let mut own = Vec::new();
            for c in &plan.cells {
                let it = &items[c.item];
                self.pass_tracks(st, it, &plan, c, at[2], [None, None]);
                // 深い入れ子で並べ直しが増えすぎたら、測らずに置く
                let h = if self.may_redo() {
                    let out = self.lane_item(node, st, it, 1, at, None, None);
                    (out.y - at[1] + out.h + out.mb.value()).max(0)
                } else {
                    0
                };
                let from = own.len();
                self.row_sizes(it, &GCell { row: 0, ..*c }, h, &mut own);
                sizes.push(from..own.len());
                self.rewind(&before);
            }
            self.release(before);
            let whole: Vec<SzItem> = plan.cells.iter().zip(&sizes).map(|(c, r)| own[r.clone()].iter().fold(SzItem { span: c.rs, ..SzItem::ZERO }, SzItem::max)).collect();
            if sub.0[1].is_none() && let Some(guess) = self.lanes_guess(st, 1, height, &plan, &whole) {
                plan = self.lanes_plan(st, items, 1, size, sub, &guess);
            }
            let mut all = Vec::new();
            for ((c, r), old) in plan.cells.iter().zip(sizes).zip(&whole) {
                let from = all.len();
                all.extend(own[r].iter().map(|s| {
                    // auto repeat の数を決め直して、またぐ数が変わっていれば、新しい範囲に収める
                    let span = if s.span == old.span { c.rs } else { s.span.min(c.rs) };
                    let start = s.start.min(c.rs - span);
                    SzItem { start: start + c.row, span, room: s.room.min(c.rs - start), ..*s }
                }));
                if c.free {
                    everywhere(&mut all[from..], plan.rows.len());
                }
            }
            merge(&mut all);
            let ys = self.row_axis(node, st, sub.0[1].as_ref(), &mut plan, &all, height, min_h, at[2]);
            return (plan, ys);
        }
        let ys = self.row_axis(node, st, sub.0[1].as_ref(), &mut plan, &[], height, min_h, at[2]);
        (plan, ys)
    }
}
