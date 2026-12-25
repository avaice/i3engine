//! ルビ（CSS Ruby）: 注釈（display: ruby-text）と、その手前の兄弟を、行内の 1 つの箱として上下に並べる
use engine::css::{Display, Style, TextAlign};
use engine::{NodeId, NodeKind};

use crate::inline::{Flow, Line};
use crate::text::is_cjk;
use crate::*;

/// 注釈 1 つ分。first から text の手前までが、下に置く字
#[derive(Clone, Copy)]
pub(crate) struct Ruby<'a> {
    st: Style<'a>,
    parent: NodeId,
    first: NodeId,
    pub text: NodeId,
    text_st: Style<'a>,
}

/// 中の字。端の字と、字の間を空けられる所の数
#[derive(Default)]
struct Chars {
    first: Option<char>,
    last: Option<char>,
    gaps: i32,
    space: bool,
}

impl Chars {
    fn push(&mut self, c: char) {
        if c.is_ascii_whitespace() {
            self.space = self.last.is_some();
            return;
        }
        if let Some(p) = self.last {
            self.gaps += (self.space || is_cjk(p) || is_cjk(c)) as i32;
        }
        self.first.get_or_insert(c);
        self.last = Some(c);
        self.space = false;
    }
}

impl<'a> Lay<'a> {
    /// parent の子 node から始まる、注釈つきの組。注釈がなければ None
    pub(crate) fn ruby_at(&self, parent: NodeId, node: NodeId) -> Option<Ruby<'a>> {
        let st = self.styles.get(parent).filter(|s| s.boxs.display == Display::Ruby)?;
        let mut n = Some(node);
        while let Some(x) = n {
            if self.doc.kind(x) == NodeKind::Element
                && let Some(text_st) = self.styles.get(x).filter(|s| s.boxs.display == Display::RubyText)
            {
                return Some(Ruby { st, parent, first: node, text: x, text_st });
            }
            n = self.doc.flat_next_sibling(x);
        }
        None
    }

    fn ruby_chars(&self, first: Option<NodeId>, stop: Option<NodeId>, depth: u32, out: &mut Chars) {
        let mut n = first;
        while let Some(x) = n.filter(|&x| Some(x) != stop) {
            match self.doc.kind(x) {
                NodeKind::Text => self.doc.text(x).chars().for_each(|c| out.push(c)),
                NodeKind::Element if depth < MAX_DEPTH && self.styles.get(x).is_some_and(|s| s.boxs.display != Display::None) => {
                    self.ruby_chars(self.doc.flat_first_child(x), None, depth + 1, out)
                }
                _ => {}
            }
            n = self.doc.flat_next_sibling(x);
        }
    }

    /// 下の字と注釈の、折り返さない幅
    fn ruby_widths(&mut self, r: &Ruby<'a>) -> [i32; 2] {
        if self.depth >= MAX_DEPTH {
            return [0; 2];
        }
        self.depth += 1;
        let base = self.flow_intrinsic(r.st, Some(r.first), Some(r.text)).1;
        let text = self.flow_intrinsic(r.text_st, self.doc.flat_first_child(r.text), None).1;
        self.depth -= 1;
        [base, text]
    }

    pub(crate) fn ruby_width(&mut self, r: &Ruby<'a>) -> i32 {
        let [a, b] = self.ruby_widths(r);
        a.max(b)
    }

    /// 幅 w の中に、余りを字の間と両端に分けて並べる（ruby-align: space-around）
    fn ruby_flow(&mut self, parent: NodeId, st: Style<'a>, range: [Option<NodeId>; 2], own: i32, w: i32, gaps: i32) -> Flow {
        let free = (w - own).max(0);
        let edge = if gaps > 0 { free / (gaps + 1) / 2 } else { 0 };
        let mut fl = Flow::new(edge, w - edge * 2, 0, false);
        fl.align = Some(if gaps > 0 && free > 0 { TextAlign::Justify } else { TextAlign::Center });
        self.flow(parent, st, range[0], range[1], &mut fl, false);
        fl
    }

    #[inline(never)]
    pub(crate) fn ruby(&mut self, ln: &mut Line, fl: &mut Flow, r: Ruby<'a>, wrap: bool) {
        let doc = self.doc;
        let (kid, next) = (doc.flat_first_child(r.text), Some(r.text));
        let (mut base, mut text) = (Chars::default(), Chars::default());
        self.ruby_chars(Some(r.first), next, 0, &mut base);
        self.ruby_chars(kid, None, 0, &mut text);
        self.break_before(ln, fl, base.first, wrap);
        let [bw, tw] = self.ruby_widths(&r);
        let bw = bw.min(fl.w.max(0));
        let w = bw.max(tw);

        let part = self.part_begin(true);
        let from = self.mark();
        // 外の回り込み、行の数、段の切れ目とは関わらない
        let (floats, clamp, brk) = (self.floats.len(), self.clamp.take(), self.brk.take());
        let float_base = core::mem::replace(&mut self.float_base, floats);
        let over = self.inc.as_ref().map(|i| i.over());
        self.depth += 1;
        let (mut asc, mut desc) = (0, 0);
        if self.depth < MAX_DEPTH {
            let b = self.ruby_flow(r.parent, r.st, [Some(r.first), next], bw, w, base.gaps);
            let t = self.tst(r.st, 0);
            let at = self.mark();
            let f = self.ruby_flow(r.text, r.text_st, [kid, None], tw, w, text.gaps);
            // 注釈の下端を、最初の行の字の上端につける
            let ink = if self.central(t.font) { t.size / 2 } else { t.asc.min(t.size * 9 / 10) };
            let (top, own) = if self.flipped() {
                let base = if b.last_base == UNSET { 0 } else { b.last_base };
                (base + ink, (base - t.desc).max(0))
            } else {
                let top = if b.first_base == UNSET { 0 } else { b.first_base - ink } - f.y;
                (top, top)
            };
            let to = self.mark();
            self.shift(at, to, 0, snap(top));
            let rect = Rect { x: px_of((w - tw) / 2), y: px_of(snap(top)), w: px_of(tw), h: px_of(f.y) };
            self.link_rects.push((INLINE | r.text.index() as u32, rect));
            // 箱の上端を 0 にそろえる
            let to = self.mark();
            self.shift(from, to, 0, snap(-own));
            let line = if b.last_base == UNSET { 0 } else { b.last_base };
            (asc, desc) = if self.flipped() {
                ((top + f.y - line).max(0), line - own)
            } else {
                ((line - top).max(0), if b.last_base == UNSET { 0 } else { t.desc })
            };
        }
        self.depth -= 1;
        if let (Some(i), Some(o)) = (self.inc.as_mut(), over) {
            i.set_over(o);
        }
        self.floats.truncate(floats);
        (self.float_base, self.clamp, self.brk) = (float_base, clamp, brk);
        self.mark_end(part);
        let to = self.mark();
        self.atom_push(ln, from, to, w, asc, desc, base.last);
        ln.skip = Some(doc.flat_next_sibling(r.text));
    }
}
