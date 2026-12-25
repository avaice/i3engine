// 中身から決まる幅: 折り返せるだけ折り返したときの幅（最小）と、折り返さないときの幅（最大）
use alloc::vec::Vec;

use engine::css::{BorderCollapse, BoxSizing, Display, Position, Style};
use engine::{NodeId, NodeKind, names};

use crate::text::{can_break, transform};
use crate::*;

struct Acc {
    min: i32,
    max: i32,
    line: i32,
    word: i32,
    sp: i32,
    last_space: bool,
    prev: char,
}

impl Acc {
    fn end_word(&mut self) {
        self.min = self.min.max(self.word);
        self.word = 0;
    }

    fn end_line(&mut self) {
        self.end_word();
        self.max = self.max.max(self.line);
        self.line = 0;
        self.sp = 0;
        self.last_space = true;
        self.prev = '\0';
    }

    // 行内に置く箱
    fn atom(&mut self, mn: i32, mx: i32) {
        self.end_word();
        self.min = self.min.max(mn);
        self.line = self.line.saturating_add(self.sp).saturating_add(mx);
        self.sp = 0;
        self.last_space = false;
        self.prev = '\0';
    }
}

#[derive(Clone, Copy)]
struct Ts {
    font: u16,
    flags: u16,
    transform: engine::css::TextTransform,
    tab: u32,
    /// 縦中横なら 1em の幅、しないなら 0
    em: i32,
}

impl<'a> Lay<'a> {
    /// 箱の幅の（最小, 最大）。枠まで含み、外の余白は含まない
    pub(crate) fn intrinsic(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        let axes = self.axes_of(node, st);
        if axes != self.styles.1 {
            return self.turned_width(node, axes, false);
        }
        let i = node.index();
        if self.memo.is_empty() {
            self.memo.resize(self.doc.len(), (UNSET, 0));
        }
        if let Some(&(mn, mx)) = self.memo.get(i) {
            if mn != UNSET {
                return (mn, mx);
            }
        }
        if self.depth >= MAX_DEPTH {
            return (0, 0);
        }
        self.depth += 1;
        let r = self.intrinsic_inner(node, st, false, UNSET);
        self.depth -= 1;
        if let Some(m) = self.memo.get_mut(i) {
            *m = r;
        }
        r
    }

    /// 自分の内容の高さ h（決まらなければ UNSET）と、auto repeat の数を決める幅 room（fill と同じ）を使って測る。キャッシュしない
    pub(crate) fn intrinsic_known(&mut self, node: NodeId, st: Style<'a>, h: i32, room: i32) -> (i32, i32) {
        if self.depth >= MAX_DEPTH {
            return (0, 0);
        }
        self.depth += 1;
        self.fill = room;
        let r = self.intrinsic_inner(node, st, false, h);
        self.depth -= 1;
        r
    }

    fn intrinsic_inner(&mut self, node: NodeId, st: Style<'a>, ignore_w: bool, known_h: i32) -> (i32, i32) {
        let sz = st.size;
        let outer = (matches!(st.boxs.display, Display::Table | Display::InlineTable) && st.text.border_collapse == BorderCollapse::Collapse)
            .then(|| self.table_outer(node, st));
        let p = |s: &Self, i: usize| s.abs_len(sz.padding[i]).unwrap_or(0).max(0) + outer.map_or_else(|| s.px(st.border.width[i]), |o| o[i]);
        let hx = p(self, 1) + p(self, 3);
        let bb = st.boxs.box_sizing == BoxSizing::BorderBox;
        let fix = |v: i32| if bb { (v - hx).max(0) } else { v.max(0) };
        if let Some(k) = self.replaced_kind(node) {
            let (w, _) = self.replaced_size(node, st, k, (0, self.intr_h), LIM, true, ignore_w);
            // 幅が割合の画像は、いくらでも縮む
            let ratio_only = (ignore_w || matches!(sz.width, Len::Auto)) && self.ratio_only(node, st, k);
            // 割合で縮むのは、その要素の行の向きだけ
            let along = st.text.writing_mode.axes().vertical() == self.styles.1.vertical();
            let mn = if ratio_only || along && (matches!(sz.width, Len::Percent(_)) || matches!(sz.max_width, Len::Percent(_))) { self.abs_len(sz.min_width).map_or(0, fix).min(w) } else { w };
            return (mn + hx, w + hx);
        }
        let d = st.boxs.display;
        let spec = if ignore_w { None } else { self.abs_len(sz.width).map(fix) };
        let is_table = matches!(d, Display::Table | Display::InlineTable);
        // 表は、max-width があっても、中身の最小幅より狭くならない
        let mut table_min = 0;
        let (mut mn, mut mx) = match spec {
            Some(w) if !is_table => (w, w),
            _ => {
                // 高さが決まっている箱の中の、割合の高さの置換要素は、その高さで幅を決める
                let vx = p(self, 0) + p(self, 2);
                let own_h = self.abs_len(sz.height).map(|v| if bb { (v - vx).max(0) } else { v.max(0) }).unwrap_or(known_h);
                let outer_h = core::mem::replace(&mut self.intr_h, own_h);
                let (a, b) = match d {
                    Display::Table | Display::InlineTable => self.table_intrinsic(node, st),
                    _ if Self::size_contained(st).0 => {
                        let w = self.intrinsic_len(st, 0);
                        (w, w)
                    }
                    Display::Flex | Display::InlineFlex => self.flex_intrinsic(node, st),
                    _ if d.is_grid() => {
                        if let Some(v) = self.abs_len(sz.max_width) {
                            self.fill = fix(v);
                        } else if let Some(v) = self.abs_len(sz.min_width).filter(|_| sz.max_width == Len::None) {
                            self.fill = -fix(v);
                        }
                        self.grid_intrinsic(node, st)
                    }
                    _ => self.flow_intrinsic(st, self.doc.flat_first_child(node), None),
                };
                self.intr_h = outer_h;
                if is_table {
                    table_min = a;
                }
                match spec {
                    Some(w) => (w.max(a), w.max(a)),
                    // fit-content(長さ): 中身の幅で挟む（割合は決まらないので中身のまま）
                    None if matches!(sz.width, Len::FitPx(_)) => {
                        let w = fix(self.fit_arg(sz.width, 0));
                        let w = b.min(a.max(w));
                        (w, w)
                    }
                    None => (a, b),
                }
            }
        };
        if let Some(v) = self.abs_len(sz.max_width).map(fix) {
            let v = v.max(table_min);
            mn = mn.min(v);
            mx = mx.min(v);
        }
        if let Some(v) = self.abs_len(sz.min_width).map(fix) {
            mn = mn.max(v);
            mx = mx.max(v);
        }
        (mn.saturating_add(hx).min(LIM), mx.max(mn).saturating_add(hx).min(LIM))
    }

    /// width の指定を無視した、中身だけの幅（枠まで含む）。キャッシュしない
    pub(crate) fn intrinsic_content(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        let axes = self.axes_of(node, st);
        if axes != self.styles.1 {
            return self.turned_width(node, axes, true);
        }
        if self.depth >= MAX_DEPTH {
            return (0, 0);
        }
        self.depth += 1;
        let r = self.intrinsic_inner(node, st, true, UNSET);
        self.depth -= 1;
        r
    }

    /// 余白まで含めた幅
    pub(crate) fn intrinsic_outer(&mut self, node: NodeId, st: Style<'a>) -> (i32, i32) {
        let (a, b) = self.intrinsic(node, st);
        let m = self.abs_len(st.size.margin[1]).unwrap_or(0) + self.abs_len(st.size.margin[3]).unwrap_or(0);
        ((a + m).max(0), (b + m).max(0))
    }

    fn ts(&mut self, st: Style<'a>) -> Ts {
        let t = self.tst(st, 0);
        Ts { font: t.font, flags: t.flags, transform: t.transform, tab: t.tab, em: if t.combine != 0 { t.size } else { 0 } }
    }

    /// parent の子（first から stop の手前まで）を流し込んだときの、中身の幅
    pub(crate) fn flow_intrinsic(&mut self, pst: Style<'a>, first: Option<NodeId>, stop: Option<NodeId>) -> (i32, i32) {
        let doc = self.doc;
        let mut acc = Acc { min: 0, max: 0, line: 0, word: 0, sp: 0, last_space: true, prev: '\0' };
        let root = self.ts(pst);
        let mut stack: Vec<(NodeId, i32, Ts)> = Vec::new();
        let mut n = first;
        loop {
            let Some(node) = n.filter(|&x| !(stack.is_empty() && Some(x) == stop)) else {
                let Some((top, right, _)) = stack.pop() else { break };
                acc.line = acc.line.saturating_add(right);
                acc.word = acc.word.saturating_add(right);
                n = doc.flat_next_sibling(top);
                continue;
            };
            n = doc.flat_next_sibling(node);
            let cur = stack.last().map(|e| e.2).unwrap_or(root);
            if let Some(r) = stack.last().and_then(|e| self.ruby_at(e.0, node)) {
                let w = self.ruby_width(&r);
                acc.atom(w, w);
                n = doc.flat_next_sibling(r.text);
                continue;
            }
            match doc.kind(node) {
                NodeKind::Text => {
                    if cur.em == 0 {
                        self.measure_text(&mut acc, doc.text(node), cur);
                    } else if let Some(run) = self.text_run(node) {
                        measure_combined(&mut acc, run.iter().map(|r| r.1), cur);
                    }
                    continue;
                }
                NodeKind::Element => {}
                _ => continue,
            }
            let Some(st) = self.styles.get(node) else { continue };
            let d = st.boxs.display;
            if d == Display::None || matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            if doc.is_html(node, names::BR) {
                acc.end_line();
                continue;
            }
            let repl = self.replaced_kind(node);
            if let Some(k) = repl {
                if let Some(alt) = self.replaced_as_text(node, st, k) {
                    let ts = self.ts(st);
                    self.measure_text(&mut acc, alt, ts);
                    continue;
                }
            }
            let floated = st.boxs.float != engine::css::Float::None;
            if repl.is_none() && !floated && (d.is_inline() || d == Display::Contents) && !self.is_legend(node) {
                let sz = st.size;
                let side = |s: &Self, i: usize| {
                    s.abs_len(sz.padding[i]).unwrap_or(0).max(0) + s.px(st.border.width[i]) + s.abs_len(sz.margin[i]).unwrap_or(0)
                };
                let (left, right) = if d.is_inline() { (side(self, 3), side(self, 1)) } else { (0, 0) };
                acc.line = acc.line.saturating_add(left);
                acc.word = acc.word.saturating_add(left);
                let ts = self.ts(st);
                if stack.len() < 4096 {
                    stack.push((node, right, ts));
                    n = doc.flat_first_child(node);
                }
                continue;
            }
            if repl.is_none() && !floated && crate::inline::is_table_part(d) {
                // 表の外のセルや行は、続く兄弟とまとめて 1 つの表
                let stop = self.table_stop(node);
                let (a, b) = self.table_run_extent(st, node, stop);
                if stack.is_empty() {
                    acc.end_line();
                    acc.min = acc.min.max(a);
                    acc.max = acc.max.max(b);
                } else {
                    acc.atom(a, b);
                }
                n = stop;
                continue;
            }
            let (a, b) = self.intrinsic_outer(node, st);
            if floated
                || d.is_inline() || d.is_inline_level_box()
            {
                acc.atom(a, b);
            } else {
                acc.end_line();
                acc.min = acc.min.max(a);
                acc.max = acc.max.max(b);
            }
        }
        acc.end_line();
        (acc.min, acc.max)
    }

    fn measure_text(&mut self, acc: &mut Acc, s: &str, t: Ts) {
        let collapse = t.flags & F_COLLAPSE != 0;
        let wrap = t.flags & F_WRAP != 0;
        let nl = t.flags & F_NL != 0;
        if t.em != 0 {
            return measure_combined(acc, core::iter::once(s), t);
        }
        let shaped = self.shaped(t.font) || s.chars().any(text::complex);
        // 切れ目からここまでの字の並び（合字とカーニングを入れるとき）
        let mut run = String::new();
        // 切れ目をまたぐカーニングのための、直前の字
        let mut tail = None;
        for c in s.chars() {
            if shaped && matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c' | '\u{ad}' | '\u{200b}') {
                self.measure_run(acc, t.font, &mut run, &mut tail);
                tail = None;
            }
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                if c == '\n' && nl {
                    acc.end_line();
                    continue;
                }
                let a = self.adv(t.font, ' ');
                if collapse {
                    if acc.last_space {
                        continue;
                    }
                    acc.last_space = true;
                    acc.prev = ' ';
                    if wrap {
                        acc.end_word();
                        acc.sp = a;
                    } else {
                        acc.word = acc.word.saturating_add(a);
                        acc.line = acc.line.saturating_add(a);
                    }
                    continue;
                }
                if c == '\r' {
                    continue;
                }
                let a = if c == '\t' { a.saturating_mul(t.tab as i32) } else { a };
                acc.word = acc.word.saturating_add(a);
                acc.line = acc.line.saturating_add(a);
                if wrap {
                    acc.end_word();
                }
                continue;
            }
            if text::invisible(c) {
                if acc.word > 0 && text::shapes_neighbors(acc.prev, c) {
                    run.push(c);
                    acc.prev = c;
                    continue;
                }
                if matches!(c, '\u{2060}' | '\u{feff}') {
                    acc.prev = '\0';
                }
                acc.last_space = false;
                continue;
            }
            if c == '\u{200b}' {
                if wrap {
                    acc.end_word();
                }
                continue;
            }
            let c = transform(c, t.transform, acc.prev);
            let a = self.adv(t.font, c);
            if wrap && acc.word > 0 && (t.flags & (F_ANY | F_ANYWHERE) != 0 && !text::glued(acc.prev, c) || (acc.prev != '\0' && can_break(acc.prev, c, t.flags))) {
                if shaped {
                    self.measure_run(acc, t.font, &mut run, &mut tail);
                }
                acc.end_word();
            }
            acc.line = acc.line.saturating_add(acc.sp).saturating_add(a);
            acc.sp = 0;
            acc.word = acc.word.saturating_add(a);
            acc.prev = c;
            acc.last_space = false;
            if shaped {
                run.push(c);
            }
        }
        if shaped {
            self.measure_run(acc, t.font, &mut run, &mut tail);
        }
    }

    // 字ごとに足した幅を、並びの幅に直す
    fn measure_run(&mut self, acc: &mut Acc, font: u16, run: &mut String, tail: &mut Option<char>) {
        let (Some(first), Some(last)) = (run.chars().next(), run.chars().next_back()) else { return };
        let sum = |s: &str, l: &mut Self| s.chars().fold(0i32, |w, c| w.saturating_add(l.adv(font, c)));
        let diff = self.str_width(font, run) - sum(run, self);
        acc.word += diff;
        acc.line += diff;
        if let Some(p) = tail.replace(last) {
            // 2 字ぶんの UTF-8 は最大 8 byte。折れ目ごとに String を確保しない。
            let mut bytes = [0u8; 8];
            let mid = p.encode_utf8(&mut bytes).len();
            let end = mid + first.encode_utf8(&mut bytes[mid..]).len();
            let pair = core::str::from_utf8(&bytes[..end]).expect("encoded UTF-8");
            acc.line += self.str_width(font, pair) - sum(pair, self);
        }
        run.clear();
    }
}

// 縦中横の並びは、1em の 1 字として数える
fn measure_combined<'s>(acc: &mut Acc, run: impl Iterator<Item = &'s str> + Clone, t: Ts) {
    let collapse = t.flags & F_COLLAPSE != 0;
    let list = text::combined(run.clone(), collapse, t.flags & F_NL != 0, t.transform);
    if list.is_empty() && (run.clone().all(str::is_empty) || collapse && acc.last_space) {
        return;
    }
    let of = |c: Option<&text::Combined>| c.map_or('\u{3000}', |c| if c.ch == ' ' { '\u{3000}' } else { c.ch });
    let (first, last) = (of(list.first()), of(list.last()));
    if t.flags & F_WRAP != 0 && acc.word > 0 && (t.flags & (F_ANY | F_ANYWHERE) != 0 && !text::glued(acc.prev, first) || acc.prev != '\0' && can_break(acc.prev, first, t.flags)) {
        acc.end_word();
    }
    acc.line = acc.line.saturating_add(acc.sp).saturating_add(t.em);
    acc.sp = 0;
    acc.word = acc.word.saturating_add(t.em);
    acc.prev = last;
    acc.last_space = false;
}
