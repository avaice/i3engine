// 差分レイアウト: 箱ごとに「入力」と「出力の範囲」を覚えておき、DOM が変わっていない箱で入力が同じなら、
// 前回の出力を写して使う（中へは入らない）。
//
// 記録は親の箱からの相対で持つ（y は親の入力の y から、出力の範囲は親の範囲の始まりから）。
// こうしておくと、箱を写したとき、その中の子孫の記録は書き直さずに済む。
// 箱が返った後に親がずらした量（dx, dy）も記録に足していく。前回の出力からこれを引くと、箱が返った時点の出力になる。
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::OnceCell;

use engine::css::{Axes, Float, Overflow, Position, Pseudo, Style, Styles, Update};
use engine::{Changes, Document, NodeId, NodeKind, names};

use crate::scroll::{Follower, Followers, Mover, Shifts, Spec, inner};
use crate::turn::Turn;
use crate::*;

/// いちばん外の文脈（ルートの箱と position: fixed の箱の親）
const ROOT_CTX: u32 = u32::MAX - 1;

/// 使い回さない（親が背景を描き直した、流れの外へ出る子や回り込みがある、同じ回に 2 度並べた など）
const NOREUSE: u8 = 1;
/// ページのスクロールに追従する（`Layouter::movers` にある）
const MOVER: u8 = 2;
/// position: fixed（スクロールできる範囲に数えない）
const FIXED: u8 = 4;
/// 中に、親の高さが決まらないと解けない割合の高さがある（表のセルが、並べ直すかを決めるのに使う）
const PCT: u8 = 8;
/// 回り込みの箱
const FLOAT: u8 = 16;

/// 箱 1 つの記録
#[derive(Clone, Copy)]
pub(crate) struct Rec {
    /// 包む箱の要素（ROOT_CTX ならいちばん外）
    parent: u32,
    /// 書いた回と、子の記録を書いた回（並べ直した回）
    pass: u32,
    kpass: u32,
    flags: u8,
    deco: u32,
    empty: bool,
    /// y 以外の入力のハッシュ
    key: u64,
    /// 入力の y（親の入力の y から）
    y: i32,
    // 出力。oy は自分の入力の y から
    ox: i32,
    oy: i32,
    ow: i32,
    oh: i32,
    mt: Margin,
    mb: Margin,
    ml: i32,
    mr: i32,
    baseline: i32,
    /// 親が伸ばした高さ（なければ UNSET）
    sh: i32,
    /// position: relative でずらした量（画素）
    rx: i32,
    ry: i32,
    // 出力の範囲（親の始まりから, 数）: entries, text, link_rects, link_nodes, clips
    e: u32,
    ne: u32,
    t: u32,
    nt: u32,
    l: u32,
    nl: u32,
    n: u32,
    nn: u32,
    c: u32,
    nc: u32,
    /// 返った後に動かされた量（画素）
    dx: i32,
    dy: i32,
    /// はみ出した中身まで含めた範囲（箱の左上から。x0, y0, x1, y1）
    over: [i32; 4],
    /// over を、この箱の変換で写したもの
    reach: [i32; 4],
    /// 中の向きが違う箱の、子の座標からこの箱の外の座標への写し方（Turn::code, 横, 縦。縦は箱の上端から）。同じなら 0
    turn: (u8, i32, i32),
}

const BLANK: Rec = Rec {
    parent: NONE,
    pass: 0,
    kpass: 0,
    flags: NOREUSE,
    deco: 0,
    empty: false,
    key: 0,
    y: 0,
    ox: 0,
    oy: 0,
    ow: 0,
    oh: 0,
    mt: Margin::ZERO,
    mb: Margin::ZERO,
    ml: 0,
    mr: 0,
    baseline: UNSET,
    sh: UNSET,
    rx: 0,
    ry: 0,
    e: 0,
    ne: 0,
    t: 0,
    nt: 0,
    l: 0,
    nl: 0,
    n: 0,
    nn: 0,
    c: 0,
    nc: 0,
    dx: 0,
    dy: 0,
    over: [0; 4],
    reach: [0; 4],
    turn: (0, 0, 0),
};

fn cover(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// 空の範囲
pub(crate) const NO_OVER: [i32; 4] = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];

const EVERYWHERE: [i32; 4] = [i32::MIN, i32::MIN, i32::MAX, i32::MAX];

pub(crate) fn around(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// 並べ直している箱。前回の記録での絶対の位置（o..）と、今回の始まり（n..）
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub node: u32,
    /// 前回の記録がある（子の記録を使える）
    pub ok: bool,
    kpass: u32,
    oy: i32,
    otx: i32,
    oty: i32,
    oe: u32,
    ot: u32,
    ol: u32,
    on: u32,
    oc: u32,
    pub ny: i32,
    ne: u32,
    nt: u32,
    nl: u32,
    nn: u32,
    nc: u32,
    /// 入力のハッシュ（使い回せない文脈なら None）
    key: Option<u64>,
    /// この箱に入る前の `Lay::pct_miss`（中の分だけを記録するため）
    pct: bool,
    /// position: relative でずらした量（画素）
    pub rel: (i32, i32),
    /// 中の行の範囲（画素）
    over: [i32; 4],
    /// 箱の変換（並べている向きの、ページの座標での射影）
    moved: Option<[f32; 9]>,
    /// Rec::turn に入れるもの
    pub turn: (u8, i32, i32),
}

/// 前回の結果
pub(crate) struct Store {
    list: DisplayList,
    /// 重なり順を変える前の entries（変えていなければ list.entries と同じなので持たない）
    raw: Option<Vec<Entry>>,
    link_rects: Vec<(u32, Rect)>,
    link_nodes: Vec<u32>,
    clips: Vec<(u32, u32, Rect)>,
    /// 行内の要素の箱の (要素, link_rects の番号)。要素の順。聞かれたときに作る
    inlines: OnceCell<Vec<(u32, u32)>>,
    /// `Layouter::hulls` の答え
    hulls: OnceCell<Vec<[i32; 4]>>,
}

impl Store {
    fn inlines(&self) -> &[(u32, u32)] {
        self.inlines.get_or_init(|| {
            let mut v: Vec<(u32, u32)> =
                self.link_rects.iter().enumerate().filter(|(_, r)| r.0 & INLINE != 0).map(|(i, r)| (r.0 & !INLINE, i as u32)).collect();
            v.sort_unstable();
            v
        })
    }

    fn entries(&self) -> &[Entry] {
        self.raw.as_deref().unwrap_or(&self.list.entries)
    }

    fn bytes(&self) -> usize {
        use core::mem::size_of;
        let l = &self.list;
        let mut b = l.entries.capacity() * size_of::<Entry>() + l.text.capacity() + l.sources.capacity() * size_of::<Source>();
        b += l.links.iter().map(|k| size_of::<Link>() + k.href.capacity() + k.rects.capacity() * size_of::<Rect>()).sum::<usize>();
        b += l.images.iter().map(|s| size_of::<String>() + s.capacity()).sum::<usize>();
        b += self.raw.as_ref().map_or(0, |r| r.capacity() * size_of::<Entry>());
        b += self.link_rects.capacity() * size_of::<(u32, Rect)>() + self.link_nodes.capacity() * 4;
        b += self.clips.capacity() * size_of::<(u32, u32, Rect)>();
        b
    }
}

/// 前々回の結果の入れ物（確保し直さずに使う）
struct Spare {
    entries: Vec<Entry>,
    text: String,
    sources: Vec<Source>,
    link_rects: Vec<(u32, Rect)>,
    link_nodes: Vec<u32>,
}

/// 並べている間の、差分レイアウトの状態
pub(crate) struct Inc<'a> {
    recs: Vec<Rec>,
    /// 要素の番号 → recs の番号（なければ NONE）
    slots: Vec<u32>,
    free: Vec<u32>,
    /// 並べ終えた子の箱の recs の番号（並べている箱ごとに積む）
    pub kids: Vec<u32>,
    pub frames: Vec<Frame>,
    /// ルートの箱の座標から、ページの座標への写し方
    pub page: Turn,
    /// 巻き戻しのための、書き換える前の記録
    pub undo: Vec<(u32, Rec)>,
    /// 同じく、書き換える前の scrollers
    pub scroll_undo: Vec<(u32, Option<Scroller>)>,
    pub snaps: u32,
    dirty: Vec<u8>,
    old: Option<&'a Store>,
    /// 前回の画像の番号 → 今回の番号
    img_map: Vec<u32>,
    pass: u32,
    /// 入れ子の上限に当たった（次からは全体を並べる）
    pub deep: bool,
    scrollers: BTreeMap<u32, Scroller>,
    reused: u32,
    laid: u32,
}

/// 少しずつ広げる（倍々にすると、使わない場所が多くなる）
fn grow<T>(v: &mut Vec<T>, more: usize) {
    if v.len() + more > v.capacity() {
        v.reserve_exact(more.max(v.len() / 8 + 16));
    }
}

impl Inc<'_> {
    fn write(&mut self, slot: u32, r: Rec) {
        if self.snaps > 0 {
            self.undo.push((slot, self.recs[slot as usize]));
        }
        self.recs[slot as usize] = r;
    }

    fn slot(&mut self, node: u32) -> u32 {
        let s = self.slots[node as usize];
        if s != NONE {
            return s;
        }
        let s = match self.free.pop() {
            Some(s) => {
                self.recs[s as usize] = BLANK;
                s
            }
            None => {
                grow(&mut self.recs, 1);
                self.recs.push(BLANK);
                self.recs.len() as u32 - 1
            }
        };
        if self.snaps > 0 {
            self.undo.push((s, BLANK));
        }
        self.slots[node as usize] = s;
        s
    }

    /// 子の箱 kids[a..b] を動かした
    pub fn shift(&mut self, a: usize, b: usize, dx: i32, dy: i32) {
        let n = self.kids.len();
        for &s in &self.kids[a.min(n)..b.min(n)] {
            let r = &mut self.recs[s as usize];
            r.dx = r.dx.saturating_add(dx);
            r.dy = r.dy.saturating_add(dy);
        }
    }

    /// 子の箱 kids[a..] の entries が k だけ後ろへ移った
    pub fn moved(&mut self, a: usize, k: u32) {
        let n = self.kids.len();
        for &s in &self.kids[a.min(n)..] {
            self.recs[s as usize].e += k;
        }
    }

    /// スクロールする箱の様子を書く。スクロールしない箱なら None
    pub fn set_scroller(&mut self, node: u32, s: Option<Scroller>) {
        let before = match s {
            Some(s) => self.scrollers.insert(node, s),
            None => self.scrollers.remove(&node),
        };
        if self.snaps > 0 && before != s {
            self.scroll_undo.push((node, before));
        }
    }

    pub fn rewind(&mut self, kids: usize, undo: usize, scrolls: usize) {
        self.kids.truncate(kids);
        while self.scroll_undo.len() > scrolls {
            let Some((node, s)) = self.scroll_undo.pop() else { break };
            match s {
                Some(s) => self.scrollers.insert(node, s),
                None => self.scrollers.remove(&node),
            };
        }
        while self.undo.len() > undo {
            let Some((s, r)) = self.undo.pop() else { break };
            self.recs[s as usize] = r;
        }
    }

    /// 並べている箱の中の行の範囲
    pub fn over(&self) -> [i32; 4] {
        self.frames.last().map_or(NO_OVER, |f| f.over)
    }

    pub fn set_over(&mut self, over: [i32; 4]) {
        if let Some(f) = self.frames.last_mut() {
            f.over = over;
        }
    }

    /// 子の箱 kids[a..] のうち回り込みの箱を、end（画素）より下では見えないものとする
    pub fn cut_floats(&mut self, a: usize, end: i32) {
        let ny = self.frames.last().map_or(0, |f| f.ny);
        for &s in &self.kids[a.min(self.kids.len())..] {
            let r = &mut self.recs[s as usize];
            if r.flags & FLOAT != 0 {
                let y = px_of(ny.saturating_add(r.y).saturating_add(r.oy)) + r.dy + r.ry;
                r.reach[3] = r.reach[3].min((end - y).max(0));
            }
        }
    }

    /// 並べている箱の変換を覚える
    pub fn transformed(&mut self, m: &crate::xform::M4) {
        if let Some(f) = self.frames.last_mut() {
            f.moved = Some(crate::xform::project(m));
        }
    }

    /// 行を置いた
    pub fn line(&mut self, r: [i32; 4]) {
        self.set_over(around(self.over(), r));
    }

    /// 行をずらした
    pub fn move_over(&mut self, dx: i32, dy: i32) {
        let o = self.over();
        if o != NO_OVER {
            self.set_over([o[0] + dx, o[1] + dy, o[2] + dx, o[3] + dy]);
        }
    }

    /// 並べている箱の、子の箱 kids[a..] と行の範囲（画素）
    pub fn extent(&self, a: usize) -> [i32; 4] {
        around(self.over(), self.kids_extent(a, |_| true))
    }

    /// 流れの中の子の箱 kids[a..]（外側の余白を含む）と行の、左端と右端
    pub fn flow_extent(&self, a: usize) -> (i32, i32) {
        let (mut x0, mut x1) = (self.over()[0], self.over()[2]);
        for &s in &self.kids[a.min(self.kids.len())..] {
            let r = &self.recs[s as usize];
            (x0, x1) = (x0.min(px_of(r.ox.saturating_sub(r.ml)) + r.dx), x1.max(px_of(r.ox.saturating_add(r.ow).saturating_add(r.mr)) + r.dx));
        }
        (x0, x1)
    }

    /// 流れの中の子の箱 kids[a..]（外側の余白を含む）の下端
    pub fn flow_bottom(&self, a: usize) -> i32 {
        let ny = self.frames.last().map_or(0, |f| f.ny);
        let bottoms = self.kids[a.min(self.kids.len())..].iter().map(|&s| {
            let r = &self.recs[s as usize];
            let h = if r.sh == UNSET { r.oh } else { r.sh };
            px_of(ny.saturating_add(r.y).saturating_add(r.oy).saturating_add(h).saturating_add(r.mb.value())) + r.dy
        });
        bottoms.max().unwrap_or(i32::MIN)
    }

    /// 子の箱 kids[a..] のうち、範囲が counts に合うものを囲む範囲
    pub fn kids_extent(&self, a: usize, counts: impl Fn(&[i32; 4]) -> bool) -> [i32; 4] {
        let ny = self.frames.last().map_or(0, |f| f.ny);
        let mut all = NO_OVER;
        for &s in &self.kids[a.min(self.kids.len())..] {
            let r = &self.recs[s as usize];
            if r.flags & FIXED != 0 {
                continue;
            }
            let x = px_of(r.ox) + r.dx + r.rx;
            let y = px_of(ny.saturating_add(r.y).saturating_add(r.oy)) + r.dy + r.ry;
            let o = r.reach;
            let o = [x + o[0], y + o[1], x + o[2], y + o[3]];
            if counts(&o) {
                all = around(all, o);
            }
        }
        all
    }

    pub fn relative(&mut self, dx: i32, dy: i32) {
        if let Some(f) = self.frames.last_mut() {
            f.rel = (dx, dy);
        }
    }

    /// 親が子を伸ばした（背景と枠線を描き直したなら、子だけを写すことはできない）
    pub fn stretched(&mut self, node: NodeId, h: i32, redrawn: bool) {
        let Some(&s) = self.slots.get(node.index()) else { return };
        if s == NONE {
            return;
        }
        let r = &mut self.recs[s as usize];
        r.sh = h;
        if redrawn {
            r.flags |= NOREUSE;
        }
    }
}

/// 入力のハッシュ
struct Hash(u64);

impl Hash {
    #[inline]
    fn add(&mut self, v: i64) {
        self.0 = (self.0.rotate_left(5) ^ v as u64).wrapping_mul(0x51_7C_C1_B7_27_22_0A_95);
    }

    fn finish(self) -> u64 {
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// flex か grid の子を、本来の大きさで並べて測った結果。入力と中身が同じなら、並べずに使える
#[derive(Clone, Copy)]
pub(crate) struct Kept {
    /// y 以外の入力のハッシュと、入力の y の端数（丸めが変わる）
    key: u64,
    part: i32,
    value: (i32, i32),
    /// 測ったときに `Lay::pct_miss` が立った
    pct: bool,
}

/// 大きさを待つ画像の名前（data: は長いので、ハッシュで持つ）
pub(crate) fn image_key(src: &str) -> u64 {
    let mut h = Hash(src.len() as i64 as u64);
    for c in src.as_bytes().chunks(8) {
        h.add(c.iter().fold(0, |v, &b| v << 8 | b as i64));
    }
    h.finish()
}

/// 回り込みの要約に入れる数の上限。超えたら使い回さない
const MAX_FLOATS: usize = 32;

#[inline]
pub(crate) fn move_entry(e: &mut Entry, dx: i32, dy: i32) {
    if matches!(e.item, Item::Body | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. }) {
        return;
    }
    e.top = e.top.saturating_add(dy);
    e.bottom = e.bottom.saturating_add(dy);
    match &mut e.item {
        Item::Rect { rect, .. }
        | Item::Underline { rect, .. }
                | Item::RRect { rect, .. }
                | Item::RBorder { rect, .. }
                | Item::PushRound { rect, .. }
                | Item::PushText { rect, .. }
                | Item::PushOpacity { rect, .. }
                | Item::Masked { rect, .. }
                | Item::BoxShadow { rect, .. }
                | Item::Repeat { rect, .. }
                | Item::Backdrop { rect, .. }
                | Item::Field { rect, .. }
                | Item::Image { rect, .. }
                | Item::Mask { rect, .. }
                | Item::Gradient { rect, .. }
                | Item::PushClip { rect } => {
            rect.x = rect.x.saturating_add(dx);
            rect.y = rect.y.saturating_add(dy);
        }
        Item::Text { x, y, .. } | Item::TextShadow { x, y, .. } => {
            *x = x.saturating_add(dx);
            *y = y.saturating_add(dy);
        }
        Item::ImageSize { .. } | Item::PopClip | Item::MaskLayer { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => {}
    }
}

// 角丸の形と影を、前回の表から今回の表へ移して番号を直す（スタックを使うので別の関数にする）
#[inline(never)]
fn carry_shape(item: &mut Item, old: &DisplayList, shapes: &mut Vec<Shape>, shadows: &mut Vec<BoxShadow>) {
    match item {
        Item::RRect { shape, .. } | Item::RBorder { shape, .. } | Item::PushRound { shape, .. } | Item::Backdrop { shape, .. } => {
            if let Some(&s) = old.shapes.get(*shape as usize) {
                *shape = push_shape(shapes, s);
            }
        }
        Item::BoxShadow { shadow, .. } => {
            if let Some(&s) = old.shadows.get(*shadow as usize) {
                *shadow = push_shadow(shadows, s);
            }
        }
        _ => {}
    }
}

// filter の段を移して、その範囲を返す
fn carry_filter((start, n): (u32, u32), old: &DisplayList, out: &mut Vec<Filter>, td: u32) -> (u32, u32) {
    let at = out.len() as u32;
    out.extend_from_slice(old.filters.get(start as usize..(start + n) as usize).unwrap_or(&[]));
    // 文書の filter の文章は、表示項目の文字といっしょに動く
    for f in &mut out[at as usize..] {
        if let Filter::Reference { start, .. } = f {
            *start = start.wrapping_add(td);
        }
    }
    (at, out.len() as u32 - at)
}

#[inline]
fn move_rect(r: &mut Rect, dx: i32, dy: i32) {
    r.x = r.x.saturating_add(dx);
    r.y = r.y.saturating_add(dy);
}

impl<'a> Lay<'a> {
    /// 箱の入力（y を除く）のハッシュ。使い回せない文脈なら None
    #[inline(never)]
    pub(crate) fn box_key(&self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt) -> Option<u64> {
        let mut h = Hash(0);
        for v in [cx.x, cx.w, cx.h, cx.pending.pos, cx.pending.neg, cx.top_escape as i32] {
            h.add(v as i64);
        }
        // 幅の決まった箱を寄せる側は、囲む箱の向きで決まる
        h.add(self.in_rtl_flow(node, st) as i64);
        if self.vertical {
            h.add(self.styles.1 as i64);
            h.add(self.cross_key(node));
            h.add(self.intr_h as i64);
        }
        if self.quirks && cx.h == UNSET {
            // quirks では、割合の高さが祖先の高さまで届く
            h.add(self.quirk_height(node) as i64);
        }
        let (wt, wv) = match opt.wmode {
            WMode::Fill => (0, 0),
            WMode::Shrink => (1, 0),
            WMode::Fixed(w) => (2, w),
        };
        for v in [wt, wv, opt.bfc as i32, opt.auto_margin as i32, opt.skip as i32, opt.ordinal, opt.force_h, opt.min_h, opt.center as i32, opt.no_h as i32, opt.room.0, opt.room.1] {
            h.add(v as i64);
        }
        for v in opt.bw.unwrap_or([UNSET; 4]) {
            h.add(v as i64);
        }
        for v in [
            self.cur_link,
            self.cur_deco.0 as u32,
            self.cur_deco.1,
            self.cur_deco.2[0] as u32,
            self.cur_deco.2[1] as u32,
            (self.mute != 0) as u32,
            self.flat as u32,
            self.depth,
            !self.may_redo() as u32,
            (node.index() as u32 == self.no_bg[0]) as u32,
        ] {
            h.add(v as i64);
        }
        if let Some(sub) = self.subs.get(&(node.index() as u32)) {
            for axis in &sub.0 {
                h.add(axis.is_some() as i64);
                let Some(axis) = axis else { continue };
                if axis.edges.is_empty() {
                    return None;
                }
                for &(a, b) in &axis.edges {
                    h.add(a as i64);
                    h.add(b as i64);
                }
                h.add(axis.gap as i64);
                for (i, name) in axis.lines.iter().enumerate().flat_map(|(i, names)| names.iter().map(move |n| (i, n))) {
                    h.add(i as i64);
                    h.add(name.bytes().fold(7, |h, b| i64::wrapping_add(i64::wrapping_mul(h, 31), b as i64)));
                }
            }
        }
        if !self.box_bfc(node, st, opt, self.replaced_kind(node).is_some()) {
            // 外の回り込みを見る箱。入力の y から見た回り込みが同じときだけ使い回す
            let fl = self.floats.get(self.float_base..).unwrap_or(&[]);
            if fl.len() > MAX_FLOATS {
                return None;
            }
            h.add(fl.len() as i64);
            for f in fl {
                for v in [f.x0, f.x1, f.y0.wrapping_sub(cx.y), f.y1.wrapping_sub(cx.y), f.left as i32] {
                    h.add(v as i64);
                }
            }
        }
        Some(h.finish())
    }

    /// 前回の出力を使えるなら写して返す。使えなければ、並べ始める用意をする
    #[inline(never)]
    pub(crate) fn reuse_or_enter(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, opt: &BoxOpt, from: Mark) -> Option<BoxOut> {
        let key = self.box_key(node, st, cx, opt);
        if let Some(o) = key.and_then(|k| self.reuse(node, st, cx, k, from)) {
            return Some(o);
        }
        self.enter(node, cx, from, key);
        None
    }

    /// flex と grid の子を並べる。無名の項目と擬似要素の行の範囲は、場所が決まってから `settle_lines` で足す
    pub(crate) fn item_box(&mut self, lay: impl FnOnce(&mut Self) -> BoxOut) -> BoxOut {
        let before = self.inc.as_deref_mut().map(|i| (i.over(), i.set_over(NO_OVER)).0);
        let mut out = lay(self);
        if let (Some(i), Some(before)) = (self.inc.as_deref_mut(), before) {
            out.lines = i.over();
            i.set_over(before);
        }
        out
    }

    /// `item_box` で並べた子を (dx, dy) だけ動かした所に置いた。行の範囲を、並べている箱に足す
    pub(crate) fn settle_lines(&mut self, out: &BoxOut, dx: i32, dy: i32) {
        let (o, dx, dy) = (out.lines, px_of(dx), px_of(dy));
        if let Some(inc) = self.inc.as_deref_mut().filter(|_| o != NO_OVER) {
            inc.line([o[0] + dx, o[1] + dy, o[2] + dx, o[3] + dy]);
        }
    }

    /// 前回までに測った結果があれば返す。kind は測り方の種類
    pub(crate) fn kept(&mut self, node: NodeId, kind: u8, key: Option<u64>, y: i32) -> Option<(i32, i32)> {
        let k = *self.kept.get(&(node.index() as u32, kind))?;
        let host = crate::tree::host_of(node.index() as u32);
        let clean = self.inc.as_deref()?.dirty.get(host as usize) == Some(&0);
        if !clean || Some(k.key) != key || k.part != y & 63 {
            return None;
        }
        if k.pct {
            self.pct_miss.set(true);
        }
        Some(k.value)
    }

    /// 測った結果を、次の回のために覚える。pct は測る前の `pct_miss`
    pub(crate) fn keep(&mut self, node: NodeId, kind: u8, key: Option<u64>, y: i32, value: (i32, i32), pct: bool) {
        let miss = self.pct_miss.get();
        if let (Some(key), Some(_)) = (key, &self.inc) {
            self.kept.insert((node.index() as u32, kind), Kept { key, part: y & 63, value, pct: miss });
        }
        self.pct_miss.set(miss || pct);
    }

    /// 前回の出力を使えるなら、写して返す
    pub(crate) fn reuse(&mut self, node: NodeId, st: Style<'a>, cx: &Ctx, key: u64, from: Mark) -> Option<BoxOut> {
        // line-clamp の中と、line-clamp の箱は、行の数え方が変わるので使い回さない
        if self.clamp.is_some() || self.in_mc > 0 || Self::is_multicol(st) || st.boxs.cont != engine::css::Continue::Normal {
            return None;
        }
        let inc = self.inc.as_deref()?;
        let old = inc.old?;
        let f = *inc.frames.last()?;
        if !f.ok {
            return None;
        }
        let i = node.index();
        if inc.dirty.get(i).copied().unwrap_or(1) != 0 {
            return None;
        }
        let slot = *inc.slots.get(i)?;
        if slot == NONE {
            return None;
        }
        let r = inc.recs[slot as usize];
        if r.parent != f.node || r.pass != f.kpass || r.flags & NOREUSE != 0 || r.key != key {
            return None;
        }
        // 前回の入力の y。差が画素の整数倍でなければ、丸めが変わるので並べ直す
        let oy = f.oy.saturating_add(r.y);
        let dy = cx.y as i64 - oy as i64;
        if dy & 63 != 0 || cx.y.abs() > POS / 4 || oy.abs() > POS / 4 {
            return None;
        }
        let ents = old.entries();
        let at = |base: u32, off: u32, n: u32, len: usize| -> Option<usize> {
            let s = base.checked_add(off)? as usize;
            (s.checked_add(n as usize)? <= len).then_some(s)
        };
        let oe = at(f.oe, r.e, r.ne, ents.len())?;
        let ot = at(f.ot, r.t, r.nt, old.list.text.len())?;
        let ol = at(f.ol, r.l, r.nl, old.link_rects.len())?;
        let on = at(f.on, r.n, r.nn, old.link_nodes.len())?;
        let oc = at(f.oc, r.c, r.nc, old.clips.len())?;
        let text = old.list.text.get(ot..ot + r.nt as usize)?;

        // 写す。前回の出力から、返った後に動かされた分を引き、y の差を足す
        let ddx = 0i32.saturating_sub(f.otx.saturating_add(r.dx));
        let ddy = ((dy >> 6) as i32).saturating_sub(f.oty.saturating_add(r.dy));
        let ne0 = self.out.entries.len() as u32;
        let nt0 = self.out.text.len() as u32;
        let nl0 = self.link_rects.len() as u32;
        let td = nt0.wrapping_sub(ot as u32);
        self.out.text.push_str(text);
        // 字の出どころも写す
        let (o0, o1) = (ot as u32, (ot + r.nt as usize) as u32);
        let os = &old.list.sources;
        let (a, b) = (os.partition_point(|s| s.out < o0), os.partition_point(|s| s.out < o1));
        self.out.sources.extend(os[a..b].iter().map(|s| Source { out: s.out.wrapping_add(td), len: s.len.min(o1 - s.out), ..*s }));
        self.src_next = NONE;
        // entries は丸ごと写してから、直す所だけ直す
        let base = self.out.entries.len();
        self.out.entries.extend_from_slice(&ents[oe..oe + r.ne as usize]);
        {
            let Lay { out, image_ids, inc, marks, .. } = self;
            let inc = inc.as_deref_mut()?;
            let moved = ddx != 0 || ddy != 0;
            for e in &mut out.entries[base..] {
                if moved {
                    move_entry(e, ddx, ddy);
                }
                match &mut e.item {
                    Item::Text { start, .. } | Item::TextShadow { start, .. } | Item::Masked { start, .. } => *start = start.wrapping_add(td),
                    Item::Image { image, .. } | Item::Mask { image, .. } | Item::ImageSize { image } => {
                        // 画像の番号を今回のものにする
                        let Some(m) = inc.img_map.get_mut(*image as usize) else { continue };
                        if *m == NONE {
                            let src = old.list.images[*image as usize].as_str();
                            let next = out.images.len() as u32;
                            *m = *image_ids.entry(alloc::borrow::Cow::Borrowed(src)).or_insert(next);
                            if *m == next {
                                out.images.push(String::from(src));
                            }
                        }
                        *image = *m;
                    }
                    Item::RRect { .. } | Item::RBorder { .. } | Item::PushRound { .. } | Item::BoxShadow { .. } | Item::Backdrop { .. } => {
                        if let Item::Backdrop { filter, .. } = &mut e.item {
                            *filter = carry_filter(*filter, &old.list, &mut out.filters, td);
                        }
                        carry_shape(&mut e.item, &old.list, &mut out.shapes, &mut out.shadows)
                    }
                    Item::Gradient { gradient, .. } => {
                        if let Some(g) = old.list.gradients.get(*gradient as usize) {
                            *gradient = push_gradient(&mut out.gradients, g);
                        }
                    }
                    Item::PushOpacity { transform, .. } if *transform != NONE => {
                        if let Some(&t) = old.list.transforms.get(*transform as usize) {
                            *transform = out.transforms.len() as u32;
                            let filter = carry_filter(t.filter, &old.list, &mut out.filters, td);
                            out.transforms.push(Transform { filter, ..t });
                        }
                    }
                    Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => *marks = true,
                    _ => {}
                }
            }
        }
        for &(n, mut rc) in &old.link_rects[ol..ol + r.nl as usize] {
            move_rect(&mut rc, ddx, ddy);
            self.link_rects.push((n, rc));
        }
        self.link_nodes.extend_from_slice(&old.link_nodes[on..on + r.nn as usize]);
        let ld = nl0.wrapping_sub(ol as u32);
        for &(a, b, mut rc) in &old.clips[oc..oc + r.nc as usize] {
            move_rect(&mut rc, ddx, ddy);
            self.clips.push((a.wrapping_add(ld), b.wrapping_add(ld), rc));
        }

        // 記録を今回の位置に直す（子孫の記録はこの箱からの相対なので、そのまま使える）
        let (links, clips) = (self.link_nodes.len() as u32, self.clips.len() as u32);
        let inc = self.inc.as_deref_mut()?;
        let mut nr = r;
        nr.pass = inc.pass;
        nr.y = cx.y.wrapping_sub(f.ny);
        nr.e = ne0 - f.ne;
        nr.t = nt0 - f.nt;
        nr.l = nl0 - f.nl;
        nr.n = links - r.nn - f.nn;
        nr.c = clips - r.nc - f.nc;
        nr.dx = 0;
        nr.dy = 0;
        nr.sh = UNSET;
        inc.write(slot, nr);
        inc.kids.push(slot);
        inc.reused += 1;
        if r.flags & PCT != 0 {
            self.pct_miss.set(true);
        }
        let b = st.border.width;
        Some(BoxOut {
            x: r.ox,
            y: cx.y + r.oy,
            w: r.ow,
            h: r.oh,
            mt: r.mt,
            mb: r.mb,
            ml: r.ml,
            mr: r.mr,
            empty: r.empty,
            baseline: r.baseline,
            from,
            deco: r.deco,
            bw: [self.px(b[0]), self.px(b[1]), self.px(b[2]), self.px(b[3])],
            lines: NO_OVER,
        })
    }

    /// 箱を並べ始める。前回の記録があれば、子の記録を引けるようにする
    #[inline(never)]
    fn enter(&mut self, node: NodeId, cx: &Ctx, from: Mark, key: Option<u64>) {
        let (nt, nn) = (self.out.text.len() as u32, self.link_nodes.len() as u32);
        let Some(inc) = self.inc.as_deref_mut() else { return };
        let Some(&pf) = inc.frames.last() else { return };
        let pct = self.pct_miss.replace(false);
        let mut f = Frame {
            node: node.index() as u32,
            ok: false,
            kpass: 0,
            oy: 0,
            otx: 0,
            oty: 0,
            oe: 0,
            ot: 0,
            ol: 0,
            on: 0,
            oc: 0,
            ny: cx.y,
            ne: from.e,
            nt,
            nl: from.l,
            nn,
            nc: from.c,
            key,
            pct,
            rel: (0, 0),
            over: NO_OVER,
            moved: None,
            turn: (0, 0, 0),
        };
        let s = inc.slots.get(node.index()).copied().unwrap_or(NONE);
        if pf.ok && s != NONE {
            let r = inc.recs[s as usize];
            // 中の向きが違った箱の子は、座標が別なので使えない
            if r.parent == pf.node && r.pass == pf.kpass && r.turn.0 == 0 {
                f.ok = true;
                f.kpass = r.kpass;
                f.oy = pf.oy.saturating_add(r.y);
                f.otx = pf.otx.saturating_add(r.dx);
                f.oty = pf.oty.saturating_add(r.dy);
                f.oe = pf.oe.wrapping_add(r.e);
                f.ot = pf.ot.wrapping_add(r.t);
                f.ol = pf.ol.wrapping_add(r.l);
                f.on = pf.on.wrapping_add(r.n);
                f.oc = pf.oc.wrapping_add(r.c);
            }
        }
        inc.frames.push(f);
    }

    /// 箱を並べ終えた。記録を書く
    #[inline(never)]
    pub(crate) fn leave(&mut self, node: NodeId, cx: &Ctx, out: &BoxOut) {
        let to = self.mark();
        let (text, links) = (self.out.text.len() as u32, self.link_nodes.len() as u32);
        // line-clamp の中の箱は、省略記号や切る位置が入るので、写さない
        let in_clamp = self.clamp.is_some() || self.in_mc > 0;
        let (ox, oy) = self.styles.get(node).map_or((Overflow::Visible, Overflow::Visible), |st| self.overflow(node, st));
        let fixed = self.styles.get(node).is_some_and(|st| st.boxs.position == Position::Fixed);
        let float = self.styles.get(node).is_some_and(|st| st.boxs.float != Float::None);
        let Some(inc) = self.inc.as_deref_mut() else { return };
        // はみ出した中身まで含めた範囲。切り抜く向きは箱まで
        let (x0, y0) = (px_of(out.x), px_of(out.y));
        let mut over = [0, 0, px_of(out.x.saturating_add(out.w)) - x0, px_of(out.y.saturating_add(out.h)) - y0];
        if ox == Overflow::Visible || oy == Overflow::Visible {
            let e = inc.extent(out.from.r as usize);
            if e != NO_OVER {
                let rel = inc.frames.last().map_or((0, 0), |f| f.rel);
                let (x0, y0) = (x0 + rel.0, y0 + rel.1);
                if ox == Overflow::Visible {
                    (over[0], over[2]) = (over[0].min(e[0] - x0), over[2].max(e[2] - x0));
                }
                if oy == Overflow::Visible {
                    (over[1], over[3]) = (over[1].min(e[1] - y0), over[3].max(e[3] - y0));
                }
            }
        }
        let Some(f) = inc.frames.pop() else { return };
        let mut reach = over;
        if let Some(m) = f.moved {
            let at = |x: i32, y: i32| crate::xform::map(&m, (x0 + x) as f32, (y0 + y) as f32);
            if let [Some(a), Some(b), Some(c), Some(d)] = [at(over[0], over[1]), at(over[2], over[1]), at(over[0], over[3]), at(over[2], over[3])] {
                let (xs, ys) = ([a.0, b.0, c.0, d.0], [a.1, b.1, c.1, d.1]);
                let (lo, hi) = (|v: [f32; 4]| crate::xform::round(v.into_iter().fold(f32::MAX, f32::min)), |v: [f32; 4]| crate::xform::round(v.into_iter().fold(f32::MIN, f32::max)));
                reach = [lo(xs) - x0, lo(ys) - y0, hi(xs) - x0, hi(ys) - y0];
            }
        }
        let Some(&pf) = inc.frames.last() else { return };
        let (from, key, rel) = (out.from, f.key, f.rel);
        let mut flags = if fixed { FIXED } else { 0 } | if float { FLOAT } else { 0 };
        // 流れの外へ出る子（親が置く）・外へ出る回り込みがあると、写すだけでは足りない
        if key.is_none() || to.a > from.a || to.f > from.f || in_clamp {
            flags |= NOREUSE;
        }
        if self.pct_miss.get() {
            flags |= PCT;
        }
        self.pct_miss.set(self.pct_miss.get() || f.pct);
        let slot = inc.slot(node.index() as u32);
        if inc.recs[slot as usize].pass == inc.pass {
            flags |= NOREUSE;
        }
        let r = Rec {
            parent: pf.node,
            pass: inc.pass,
            kpass: inc.pass,
            flags,
            deco: out.deco,
            empty: out.empty,
            key: key.unwrap_or(0),
            y: cx.y.wrapping_sub(pf.ny),
            ox: out.x,
            oy: out.y.wrapping_sub(cx.y),
            ow: out.w,
            oh: out.h,
            mt: out.mt,
            mb: out.mb,
            ml: out.ml,
            mr: out.mr,
            baseline: out.baseline,
            sh: UNSET,
            rx: rel.0,
            ry: rel.1,
            e: from.e - pf.ne,
            ne: to.e - from.e,
            t: f.nt - pf.nt,
            nt: text - f.nt,
            l: from.l - pf.nl,
            nl: to.l - from.l,
            n: f.nn - pf.nn,
            nn: links - f.nn,
            c: from.c - pf.nc,
            nc: to.c - from.c,
            dx: 0,
            dy: 0,
            over,
            reach,
            turn: f.turn,
        };
        inc.write(slot, r);
        inc.kids.truncate(from.r as usize);
        inc.kids.push(slot);
        inc.laid += 1;
    }
}

/// 最後の更新の様子
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// 全体を並べ直した
    pub full: bool,
    /// 写して使った箱と、並べ直した箱の数
    pub reused: u32,
    pub laid: u32,
}

/// 前回のレイアウトを覚えておき、DOM が変わった所だけ並べ直す。
/// `mark_changes` / `mark_update` / `mark` で変わった要素を伝えてから `layout` を呼ぶ（`update` は全部をまとめたもの）。
/// 結果は、同じ文書を `layout::layout` で並べたものと同じになる
pub struct Layouter {
    store: Option<Store>,
    /// store を作った回（いちばん外の文脈の子の記録の pass）
    store_gen: u32,
    recs: Vec<Rec>,
    slots: Vec<u32>,
    /// 空いている recs
    free: Vec<u32>,
    memo: Vec<(i32, i32)>,
    kept: BTreeMap<(u32, u8), Kept>,
    waiting: BTreeSet<(u64, u32)>,
    /// 大きさが分かったばかりの画像
    arrived: Vec<u64>,
    fonts: Vec<Box<FontInfo>>,
    dirty: Vec<u8>,
    touched: Vec<u32>,
    seeds: Vec<u32>,
    /// 前回のカウンタの値
    counters: Counters,
    fresh: Vec<u32>,
    all: bool,
    deep: bool,
    pass: u32,
    pub(crate) viewport: Option<(i32, i32, i32)>,
    blends: bool,
    doc_len: usize,
    stats: Stats,
    scrollers: BTreeMap<u32, Scroller>,
    /// 中でスクロールした箱の位置（画素）
    offsets: BTreeMap<u32, (i32, i32)>,
    /// 格子のトラックの大きさ（列、行）
    pub(crate) grids: BTreeMap<u32, [Vec<i32>; 2]>,
    view_ov: u32,
    /// ページのスクロールに追従する箱（祖先が先）と、動かす entries・links の範囲
    movers: Vec<Mover>,
    // Node IDs sorted separately: movers themselves must remain in ancestor-first order.
    mover_nodes: Vec<(u32, u32)>,
    moving: Vec<(u32, u32, u32)>,
    moving_links: Vec<(u32, u32)>,
    /// ルートの箱の座標から、ページの座標への写し方
    page: Turn,
    /// はみ出した中身まで含めたページの幅（画素）
    sides: (i32, i32),
    /// ページのスクロール（画素）
    scroll: (i32, i32),
    /// スクロールする箱に、つまみを描く
    pub bars: bool,
    // 使い回す入れ物
    spare: Option<Spare>,
    kids: Vec<u32>,
    frames: Vec<Frame>,
    undo: Vec<(u32, Rec)>,
}

impl Default for Layouter {
    fn default() -> Self {
        Self::new()
    }
}

impl Layouter {
    pub fn new() -> Layouter {
        Layouter {
            store: None,
            store_gen: 0,
            recs: Vec::new(),
            slots: Vec::new(),
            free: Vec::new(),
            memo: Vec::new(),
            kept: BTreeMap::new(),
            waiting: BTreeSet::new(),
            arrived: Vec::new(),
            fonts: Vec::new(),
            dirty: Vec::new(),
            touched: Vec::new(),
            seeds: Vec::new(),
            counters: Counters::default(),
            fresh: Vec::new(),
            all: true,
            deep: false,
            pass: 0,
            viewport: None,
            blends: false,
            doc_len: 0,
            stats: Stats::default(),
            scrollers: BTreeMap::new(),
            offsets: BTreeMap::new(),
            grids: BTreeMap::new(),
            view_ov: NONE,
            movers: Vec::new(),
            mover_nodes: Vec::new(),
            moving: Vec::new(),
            moving_links: Vec::new(),
            page: Turn::of(Axes::Down),
            sides: (0, 0),
            scroll: (0, 0),
            bars: false,
            spare: None,
            kids: Vec::new(),
            frames: Vec::new(),
            undo: Vec::new(),
        }
    }

    /// 次は全体を並べ直す（画像やフォントが読めて大きさが変わったときなど）
    pub fn reset(&mut self) {
        self.all = true;
        self.fonts.clear();
    }

    /// 要素が変わった（フォームの入力値など、DOM の変更として伝わらないもの）
    pub fn mark(&mut self, node: NodeId) {
        self.seeds.push(node.index() as u32);
    }

    /// 画像 src の大きさが分かった。それを使う要素だけを、次に並べ直す
    pub fn image_ready(&mut self, src: &str) {
        let key = image_key(src);
        let nodes: Vec<u32> = self.waiting.range((key, 0)..=(key, u32::MAX)).map(|w| w.1).collect();
        for &n in &nodes {
            self.waiting.remove(&(key, n));
        }
        self.seeds.extend(nodes);
        self.arrived.push(key);
    }

    // 大きさの分かった画像を、背景・マスク・枠・リストの印に使う要素を seeds に足す
    fn mark_arrived(&mut self, doc: &Document, styles: &Styles) {
        let keys = core::mem::take(&mut self.arrived);
        if keys.is_empty() {
            return;
        }
        // 同じ画像の並びは、1 度だけ調べる
        let mut known: BTreeMap<u32, bool> = BTreeMap::new();
        let mut uses = |st: Style<'_>| {
            [st.border.background_image, st.border.mask_image, st.border.border_image_source, st.text.list_style_image].into_iter().filter(|&id| id != 0).any(|id| {
                *known.entry(id).or_insert_with(|| {
                    let url = |i: &engine::css::Image| matches!(i, engine::css::Image::Url(u) if keys.contains(&image_key(styles.string(*u).trim())));
                    styles.images(id).iter().any(url)
                })
            })
        };
        for i in 0..doc.len() {
            let node = NodeId::from_index(i);
            let Some(st) = styles.used(node) else { continue };
            let pseudos = [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::Backdrop, Pseudo::FirstLetter];
            if uses(st) || pseudos.into_iter().any(|p| styles.used_pseudo(node, p).is_some_and(&mut uses)) {
                self.seeds.push(i as u32);
            }
        }
    }

    /// DOM の変更（`Document::take_changes`）を伝える
    pub fn mark_changes(&mut self, ch: &Changes) {
        if ch.overflow {
            self.all = true;
        }
        self.fresh.extend(ch.inserted.iter().map(|n| n.index() as u32));
        self.seeds.extend(ch.removed.iter().map(|p| p.0.index() as u32));
        self.seeds.extend(ch.attrs.iter().map(|a| a.0.index() as u32));
        self.seeds.extend(ch.text.iter().map(|n| n.index() as u32));
    }

    /// スタイルの変化（`Cascade::update` の結果）を伝える
    pub fn mark_update(&mut self, up: &Update) {
        if up.damage_all {
            self.all = true;
        }
        self.seeds.extend(up.layout.iter().map(|n| n.index() as u32));
        self.seeds.extend(up.paint.iter().map(|n| n.index() as u32));
    }

    /// 変更を伝えて並べる
    pub fn update(
        &mut self,
        doc: &Document,
        styles: &Styles,
        viewport: Viewport,
        measure: &mut dyn Measure,
        changes: &Changes,
        up: &Update,
    ) -> &DisplayList {
        self.mark_changes(changes);
        self.mark_update(up);
        self.layout(doc, styles, viewport, measure)
    }

    /// 前回の結果（まだ並べていなければ空）
    pub fn list(&self) -> Option<&DisplayList> {
        self.store.as_ref().map(|s| &s.list)
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// 覚えているものの大きさ（バイト）。(箱の記録など, 前回の結果)
    pub fn memory(&self) -> (usize, usize) {
        use core::mem::size_of;
        let rec = self.recs.capacity() * size_of::<Rec>()
            + (self.slots.capacity() + self.free.capacity()) * 4
            + self.memo.capacity() * 8
            + self.dirty.capacity()
            + self.fonts.len() * size_of::<FontInfo>()
            + (self.kids.capacity() + self.touched.capacity()) * 4
            + self.frames.capacity() * size_of::<Frame>()
            + self.undo.capacity() * size_of::<(u32, Rec)>();
        (rec, self.store.as_ref().map_or(0, |s| s.bytes()))
    }

    /// 記録している箱の数
    pub fn boxes(&self) -> usize {
        self.recs.len() - self.free.len()
    }

    /// 要素の枠の外側の長方形（ページの左上からの画素）。前回並べたときのもの。
    /// 箱を作らない要素（display: inline・none、並べていないもの）は None（inline は inline_rects）
    pub fn rect(&self, node: NodeId) -> Option<Rect> {
        let (r, mover) = self.place_of(node)?;
        let at = mover.map_or((0, 0), |m| self.movers[m].at);
        // multicol の中の箱は、段ごとの場所を囲む
        if let Some(f) = self.frag_rects(node).into_iter().reduce(cover) {
            return Some(Rect { x: f.x + at.0, y: f.y + at.1, ..f });
        }
        Some(Rect { x: r.x + at.0, y: r.y + at.1, ..r })
    }

    /// 段に分かれた箱の、分ける前の大きさ（画素）。分かれていなければ None
    pub fn unbroken(&self, node: NodeId) -> Option<(i32, i32)> {
        let r = self.place_of(node)?.0;
        (self.frag_rects(node).len() > 1).then_some((r.w, r.h))
    }

    /// multicol の中の箱が、段ごとに分かれた場所（ページの左上からの画素）。分かれていなければ空
    pub fn frag_rects(&self, node: NodeId) -> Vec<Rect> {
        let Some(store) = &self.store else { return Vec::new() };
        let (n, list) = (crate::FRAG | node.index() as u32, store.inlines());
        let from = list.partition_point(|e| e.0 < n);
        let at = self.place_of(node).and_then(|p| p.1).map_or((0, 0), |m| self.movers[m].at);
        list[from..].iter().take_while(|e| e.0 == n).map(|e| {
            let r = store.link_rects[e.1 as usize].1;
            Rect { x: r.x + at.0, y: r.y + at.1, ..r }
        }).filter(|r| r.w > 0 || r.h > 0).collect()
    }

    /// 行内の要素の箱。行ごとに 1 つ（ページの左上からの画素）
    pub fn inline_rects(&self, doc: &Document, node: NodeId) -> Vec<Rect> {
        let Some(store) = &self.store else { return Vec::new() };
        let (n, list) = (node.index() as u32, store.inlines());
        let from = list.partition_point(|e| e.0 < n);
        let mine = list[from..].iter().take_while(|e| e.0 == n);
        // multicol の中のブロックは、段ごとの箱
        if mine.clone().next().is_none() {
            return self.frag_rects(node);
        }
        let mut at = None;
        mine.map(|e| {
            let (x, y) = *at.get_or_insert_with(|| self.moved_by(doc, node));
            let r = store.link_rects[e.1 as usize].1;
            Rect { x: r.x + x, y: r.y + y, ..r }
        })
        .collect()
    }

    /// 要素の枠を囲む長方形。行内の要素は、行ごとの箱を全部囲む
    pub fn bounds(&self, doc: &Document, node: NodeId) -> Option<Rect> {
        if let Some(r) = self.rect(node) {
            return Some(r);
        }
        let rects = self.inline_rects(doc, node);
        let first = *rects.first()?;
        Some(rects.into_iter().filter(|r| r.w > 0 && r.h > 0).reduce(cover).unwrap_or(first))
    }

    /// 行内の要素の箱が、点 (x, y) にあるか
    pub(crate) fn on_line(&self, doc: &Document, node: NodeId, x: i32, y: i32) -> bool {
        let mut rects = self.lines_of(node).peekable();
        if rects.peek().is_none() {
            return false;
        }
        let (dx, dy) = self.moved_by(doc, node);
        rects.any(|r| x >= r.x + dx && y >= r.y + dy && x < r.x + r.w + dx && y < r.y + r.h + dy)
    }

    // 行内の要素の箱。追従して動く前の場所
    fn lines_of(&self, node: NodeId) -> impl Iterator<Item = Rect> {
        let n = node.index() as u32;
        self.store.iter().flat_map(move |store| {
            let list = store.inlines();
            list[list.partition_point(|e| e.0 < n)..].iter().take_while(move |e| e.0 == n).map(|e| store.link_rects[e.1 as usize].1)
        })
    }

    /// 要素とその子孫の箱を全部囲む範囲（x0, y0, x1, y1。要素の番号で引く）。並べ直すまで変わらない。
    /// 変換される箱、スクロールに追従する箱、トップレイヤーの箱を含むものは、どこにでもあることにする
    pub(crate) fn hulls(&self, doc: &Document, styles: &Styles) -> &[[i32; 4]] {
        let Some(store) = &self.store else { return &[] };
        store.hulls.get_or_init(|| {
            let mut out = alloc::vec![EVERYWHERE; self.slots.len()];
            let mut boxes: Vec<(NodeId, usize, [i32; 4])> = Vec::new(); // (要素, 親の番号, 範囲)
            let mut stack: Vec<(NodeId, usize, bool)> = doc.flat_children(doc.root()).map(|n| (n, usize::MAX, false)).collect();
            while let Some((node, parent, follows)) = stack.pop() {
                let Some(st) = styles.used(node).filter(|_| doc.kind(node) == engine::NodeKind::Element) else { continue };
                let follows = follows || self.mover_index(node.index() as u32).is_some();
                // トップレイヤーの箱は、祖先の変換から外れる
                let top = doc.top_layer(node).is_some() && st.boxs.position != Position::Static;
                let hull = if follows || top || crate::place::may_enter(st) {
                    EVERYWHERE
                } else {
                    let own = self.place_of(node).map(|p| p.0);
                    let all = own.into_iter().chain(self.frag_rects(node)).chain(self.lines_of(node));
                    all.fold(NO_OVER, |hull, r| around(hull, [r.x, r.y, r.x.saturating_add(r.w), r.y.saturating_add(r.h)]))
                };
                boxes.push((node, parent, hull));
                let at = boxes.len() - 1;
                stack.extend(doc.flat_children(node).map(|kid| (kid, at, follows)));
            }
            for i in (0..boxes.len()).rev() {
                let (node, parent, hull) = boxes[i];
                if let Some(slot) = out.get_mut(node.index()) {
                    *slot = hull;
                }
                if let Some(up) = boxes.get_mut(parent) {
                    up.2 = around(up.2, hull);
                }
            }
            out
        })
    }

    fn mover_index(&self, node: u32) -> Option<usize> {
        let i = self.mover_nodes.partition_point(|&(n, _)| n < node);
        self.mover_nodes.get(i).filter(|&&(n, _)| n == node).map(|&(_, m)| m as usize)
    }

    /// 行内の要素を含む、ページのスクロールに追従する箱の動いた量
    fn moved_by(&self, doc: &Document, node: NodeId) -> (i32, i32) {
        if self.movers.is_empty() {
            return (0, 0);
        }
        let mut up = core::iter::successors(doc.flat_parent(node), |&n| doc.flat_parent(n));
        up.find_map(|n| self.mover_index(n.index() as u32)).map_or((0, 0), |m| self.movers[m].at)
    }

    /// overflow の指定が、箱ではなくページのスクロールに使われる要素か
    pub fn is_viewport(&self, node: NodeId) -> bool {
        self.view_ov == node.index() as u32
    }

    /// 中でスクロールする箱の様子
    pub fn scroller(&self, node: NodeId) -> Option<Scroller> {
        self.scrollers.get(&(node.index() as u32)).copied()
    }

    /// 箱の中を at（画素）までスクロールする。動けば true（次の layout で中身がずれる）
    pub fn scroll_node(&mut self, node: NodeId, at: (i32, i32)) -> bool {
        let Some(s) = self.scroller(node) else { return false };
        let at = (at.0.clamp(s.min.0, s.max.0), at.1.clamp(s.min.1, s.max.1));
        if at == s.at {
            return false;
        }
        self.offsets.insert(node.index() as u32, at);
        self.mark(node);
        true
    }

    /// ページの左端と右端（画素）。行が右から左へ進むか積まれるページは、左（0 より小さい側）へはみ出す
    pub fn sides(&self) -> (i32, i32) {
        self.sides
    }

    /// ページ全体が縦書きか
    pub fn sideways(&self) -> bool {
        self.page.crosses()
    }

    /// 枠の外側の左上から、はみ出した中身の右端と下端まで（画素）。はみ出していなければ枠の外側の大きさ
    pub fn extent(&self, node: NodeId) -> Option<(i32, i32)> {
        self.place_of(node)?;
        let o = self.recs[self.slots[node.index()] as usize].over;
        Some((o[2], o[3]))
    }

    /// ページのスクロール位置（画素）
    pub fn scroll(&self) -> (i32, i32) {
        self.scroll
    }

    /// ページのスクロール位置（画素）を伝える。追従する箱が動いたら、表示リストの動いた範囲を返す
    pub fn set_scroll(&mut self, at: (i32, i32)) -> Shifts {
        if self.scroll == at {
            return Shifts::default();
        }
        self.scroll = at;
        self.place()
    }

    // 並べ終わった後に、追従する箱を集める
    fn gather(&mut self, doc: &Document, specs: Vec<Spec>, ranges: Vec<(u32, u32, u32)>) {
        for m in &self.movers {
            let slot = self.slots.get(m.spec.node as usize).copied().unwrap_or(NONE);
            if let Some(r) = self.recs.get_mut(slot as usize) {
                r.flags &= !MOVER;
            }
        }
        self.movers.clear();
        self.mover_nodes.clear();
        self.moving.clear();
        self.moving_links.clear();
        for spec in specs {
            let slot = self.slots.get(spec.node as usize).copied().unwrap_or(NONE);
            let Some(r) = self.recs.get_mut(slot as usize) else { continue };
            r.flags |= MOVER;
            self.mover_nodes.push((spec.node, self.movers.len() as u32));
            self.movers.push(Mover { spec, at: (0, 0) });
        }
        if self.movers.is_empty() {
            return;
        }
        self.mover_nodes.sort_unstable();
        // 入れ子の範囲は、いちばん内側の箱のもの
        let mut ranges: Vec<(u32, u32, u32)> = ranges.into_iter().filter_map(|(n, a, b)| Some((a, b, self.mover_index(n)? as u32))).filter(|r| r.0 < r.1).collect();
        ranges.sort_by_key(|&(a, b, _)| (a, core::cmp::Reverse(b)));
        let mut open: Vec<(u32, u32)> = Vec::new(); // (終わり, 番号)
        let mut at = 0;
        for (a, b, m) in ranges.into_iter().chain([(u32::MAX, u32::MAX, 0)]) {
            while let Some(&(end, inner)) = open.last() {
                let to = end.min(a);
                if at < to {
                    self.moving.push((at, to, inner));
                }
                at = at.max(to);
                if end > a {
                    break;
                }
                open.pop();
            }
            at = a;
            open.push((b, m));
        }
        let Some(store) = &self.store else { return };
        for (i, link) in store.list.links.iter().enumerate() {
            let mut n = Some(NodeId::from_index(link.node as usize));
            while let Some(a) = n {
                if let Some(m) = self.mover_index(a.index() as u32) {
                    self.moving_links.push((i as u32, m as u32));
                    break;
                }
                n = doc.flat_parent(a);
            }
        }
    }

    // 追従する箱を、今のスクロール位置に合わせる
    fn place(&mut self) -> Shifts {
        let mut followers = self.followers();
        let shifts = followers.set_scroll(self.scroll);
        for (mover, follower) in self.movers.iter_mut().zip(&followers.list) {
            mover.at = follower.at;
        }
        if let Some(store) = self.store.as_mut() {
            store.list.shift(&shifts);
        }
        shifts
    }

    /// ページのスクロールに追従する箱を、並べ直しても変わらない写しにする
    pub fn followers(&self) -> Followers {
        let Some((width, height, _)) = self.viewport.filter(|_| !self.movers.is_empty()) else { return Followers::default() };
        let corners = |n: u32| self.place_of(NodeId::from_index(n as usize)).map(|(r, mover)| ([r.x, r.y, r.x + r.w, r.y + r.h], mover));
        let list = self.movers.iter().map(|m| Follower {
            fixed: m.spec.fixed,
            inset: m.spec.inset,
            margin: m.spec.margin,
            parent: self.mover_index(m.spec.parent),
            rect: corners(m.spec.node).map(|(r, _)| r),
            holder: corners(m.spec.cb.0).map(|(r, mover)| (inner(r, m.spec.cb.1), mover)),
            view: m.spec.view.map(|(n, edges)| corners(n).map(|(r, mover)| (inner(r, edges), mover))),
            at: m.at,
        });
        Followers { list: list.collect(), moving: self.moving.clone(), links: self.moving_links.clone(), size: (width, height) }
    }

    // 並べた位置（ページのスクロールに追従する前）と、この要素を含む、追従する箱の番号
    fn place_of(&self, node: NodeId) -> Option<(Rect, Option<usize>)> {
        let s = *self.slots.get(node.index())?;
        if s == NONE || self.store.is_none() {
            return None;
        }
        let me = self.recs[s as usize];
        let (mut y, mut tx, mut ty) = (me.y as i64, me.dx as i64 + me.rx as i64, me.dy as i64 + me.ry as i64);
        let mut r = me;
        let (mut at, mut mover) = (node.index() as u32, None);
        // 向きの違う箱から出たら、その箱と、そこでの長方形（縦は、その箱の上端から）
        let mut out: Option<(Rec, Rect)> = None;
        let place = |y: i64, (tx, ty): (i64, i64), out: Option<(Rec, Rect)>| {
            let top = |r: &Rec| (y + r.oy as i64).clamp(-(POS as i64), POS as i64) as i32;
            if let Some((b, r)) = out {
                return Rect { x: r.x + tx as i32, y: r.y + px_of(top(&b)) + ty as i32, ..r };
            }
            let h = if me.sh != UNSET { me.sh } else { me.oh };
            let (x0, x1) = (px_of(me.ox), px_of(me.ox.saturating_add(me.ow)));
            let top = top(&me);
            let (y0, y1) = (px_of(top), px_of(top.saturating_add(h)));
            Rect { x: x0 + tx as i32, y: y0 + ty as i32, w: (x1 - x0).max(0), h: (y1 - y0).max(0) }
        };
        for _ in 0..=MAX_DEPTH * 4 {
            if mover.is_none() && r.flags & MOVER != 0 {
                mover = self.mover_index(at);
            }
            if r.parent == ROOT_CTX {
                if r.pass != self.store_gen {
                    return None;
                }
                return Some((self.page.rect(place(y, (tx, ty), out)), mover));
            }
            let ps = *self.slots.get(r.parent as usize)?;
            if ps == NONE {
                return None;
            }
            let p = self.recs[ps as usize];
            if r.pass != p.kpass {
                return None;
            }
            if p.turn.0 != 0 {
                let inside = place(y, (tx, ty), out);
                out = Some((p, Turn::from_code(p.turn.0, p.turn.1, p.turn.2).rect(inside)));
                (y, tx, ty) = (p.y as i64, p.dx as i64, p.dy as i64);
            } else {
                y += p.y as i64;
                tx += p.dx as i64;
                ty += p.dy as i64;
            }
            at = r.parent;
            r = p;
        }
        None
    }

    /// 並べる。変わった所がなければ前回の結果を返す
    pub fn layout(&mut self, doc: &Document, styles: &Styles, viewport: Viewport, measure: &mut dyn Measure) -> &DisplayList {
        let vp = (viewport.width, viewport.height, viewport.scale);
        let n = doc.len();
        let full = self.all || self.store.is_none() || self.viewport != Some(vp) || self.blends != styles.blends() || self.deep || n < self.doc_len;
        self.mark_arrived(doc, styles);
        if !full && self.seeds.is_empty() && self.fresh.is_empty() {
            self.stats = Stats::default();
            return &self.store.as_ref().unwrap_or_else(|| unreachable!()).list;
        }
        self.pass += 1;
        let more = n.saturating_sub(self.slots.len());
        grow(&mut self.slots, more);
        grow(&mut self.dirty, more);
        grow(&mut self.memo, more);
        self.slots.resize(n, NONE);
        self.dirty.resize(n, 0);
        self.memo.resize(n, (UNSET, 0));
        let counters = Counters::compute(doc, styles);
        if !self.offsets.is_empty() && !self.fresh.is_empty() {
            // 入れ直した要素のスクロールは、始めに戻る
            let fresh = &self.fresh;
            let kept = |n: u32| (n as usize) < doc.len() && core::iter::successors(Some(NodeId::from_index(n as usize)), |&a| doc.parent(a)).all(|a| !fresh.contains(&(a.index() as u32)));
            self.offsets.retain(|&n, _| kept(n));
        }
        if full {
            self.recs.clear();
            self.free.clear();
            self.slots.fill(NONE);
            self.memo.fill((UNSET, 0));
            self.waiting.clear();
            self.kept.clear();
            self.store = None;
            self.scrollers.clear();
            self.grids.clear();
        } else {
            counters.changed(&self.counters, &mut self.seeds);
            self.mark_dirty(doc);
        }
        self.seeds.clear();
        self.fresh.clear();
        let old = self.store.take();
        let mut l = Lay::new(doc, styles, viewport, measure, &counters);
        l.bars = self.bars;
        l.offsets = core::mem::take(&mut self.offsets);
        l.grids = core::mem::take(&mut self.grids);
        l.fonts = core::mem::take(&mut self.fonts);
        l.memo = core::mem::take(&mut self.memo);
        if l.vertical {
            // 直交する箱の幅は、祖先の指定でも変わる
            l.memo.fill((UNSET, 0));
            self.kept.clear();
        }
        l.waiting = core::mem::take(&mut self.waiting);
        l.kept = core::mem::take(&mut self.kept);
        let mut frames = core::mem::take(&mut self.frames);
        frames.clear();
        frames.push(Frame {
            node: ROOT_CTX,
            // 縦書きのページは、並べた後に向きを変えているので使えない
            ok: old.is_some() && self.page == Turn::of(Axes::Down),
            kpass: self.store_gen,
            oy: 0,
            otx: 0,
            oty: 0,
            oe: 0,
            ot: 0,
            ol: 0,
            on: 0,
            oc: 0,
            ny: 0,
            ne: 0,
            nt: 0,
            nl: 0,
            nn: 0,
            nc: 0,
            key: None,
            pct: false,
            rel: (0, 0),
            over: NO_OVER,
            moved: None,
            turn: (0, 0, 0),
        });
        let mut kids = core::mem::take(&mut self.kids);
        kids.clear();
        let mut undo = core::mem::take(&mut self.undo);
        undo.clear();
        if let Some(sp) = self.spare.take() {
            l.out.entries = sp.entries;
            l.out.text = sp.text;
            l.out.sources = sp.sources;
            l.link_rects = sp.link_rects;
            l.link_nodes = sp.link_nodes;
        }
        if let Some(o) = &old {
            l.out.entries.reserve(o.list.entries.len());
            l.out.text.reserve(o.list.text.len());
            l.out.sources.reserve(o.list.sources.len());
            l.link_rects.reserve(o.link_rects.len());
            l.link_nodes.reserve(o.link_nodes.len());
        }
        l.inc = Some(Box::new(Inc {
            recs: core::mem::take(&mut self.recs),
            slots: core::mem::take(&mut self.slots),
            free: core::mem::take(&mut self.free),
            kids,
            frames,
            page: Turn::of(Axes::Down),
            undo,
            scroll_undo: Vec::new(),
            snaps: 0,
            dirty: core::mem::take(&mut self.dirty),
            old: old.as_ref(),
            img_map: alloc::vec![NONE; old.as_ref().map_or(0, |o| o.list.images.len())],
            pass: self.pass,
            deep: false,
            scrollers: core::mem::take(&mut self.scrollers),
            reused: 0,
            laid: 0,
        }));
        l.run();
        self.offsets = core::mem::take(&mut l.offsets);
        self.grids = core::mem::take(&mut l.grids);
        let Some(inc) = l.inc.take() else { unreachable!() };
        self.page = inc.page;
        self.sides = l.sides;
        let inc = *inc;
        self.recs = inc.recs;
        self.slots = inc.slots;
        self.free = inc.free;
        if full && self.recs.capacity() > self.recs.len() + self.recs.len() / 4 + 64 {
            self.recs.shrink_to(self.recs.len() + self.recs.len() / 8);
        }
        self.kids = inc.kids;
        self.frames = inc.frames;
        self.undo = inc.undo;
        self.dirty = inc.dirty;
        self.deep = inc.deep;
        self.scrollers = inc.scrollers;
        self.stats = Stats { full, reused: inc.reused, laid: inc.laid };
        for &t in &self.touched {
            self.dirty[t as usize] = 0;
        }
        self.touched.clear();
        self.fonts = core::mem::take(&mut l.fonts);
        self.memo = core::mem::take(&mut l.memo);
        self.waiting = core::mem::take(&mut l.waiting);
        self.kept = core::mem::take(&mut l.kept);
        let specs = l.specs();
        self.view_ov = l.view_ov;
        let (mut list, extra) = l.finish(true);
        let mut links = Vec::new();
        if let Some(mut o) = old {
            links = core::mem::take(&mut o.list.links);
            let mut sp = Spare { entries: o.raw.take().unwrap_or(o.list.entries), text: o.list.text, sources: o.list.sources, link_rects: o.link_rects, link_nodes: o.link_nodes };
            sp.entries.clear();
            sp.text.clear();
            sp.sources.clear();
            sp.link_rects.clear();
            sp.link_nodes.clear();
            self.spare = Some(sp);
        }
        list.links = build_links(doc, &extra, links);
        self.store = Some(Store {
            list,
            raw: extra.raw,
            link_rects: extra.link_rects,
            link_nodes: extra.link_nodes,
            clips: extra.clips,
            inlines: OnceCell::new(),
            hulls: OnceCell::new(),
        });
        self.counters = counters;
        self.store_gen = self.pass;
        self.viewport = Some(vp);
        self.blends = styles.blends();
        self.doc_len = n;
        self.all = false;
        self.gather(doc, specs, extra.movers);
        self.place();
        &self.store.as_ref().unwrap_or_else(|| unreachable!()).list
    }

    // 変わった要素と、その祖先に印をつける。入れられた部分木は、記録を捨てる（番号が使い回されていることがある）
    fn mark_dirty(&mut self, doc: &Document) {
        let n = doc.len();
        let alive = |i: u32| (i as usize) < n && doc.is_alive(NodeId::from_index(i as usize));
        let mut gone = BTreeSet::new();
        for k in 0..self.fresh.len() {
            let r = self.fresh[k];
            if !alive(r) {
                continue;
            }
            let root = NodeId::from_index(r as usize);
            for x in doc.including_descendants(root) {
                let s = core::mem::replace(&mut self.slots[x.index()], NONE);
                if s != NONE {
                    self.free.push(s);
                }
                self.memo[x.index()] = (UNSET, 0);
                gone.insert(x.index() as u32);
            }
            self.seeds.push(r);
        }
        let mut k = 0;
        while k < self.seeds.len() {
            let s = self.seeds[k];
            k += 1;
            if !alive(s) {
                continue;
            }
            let node = NodeId::from_index(s as usize);
            // <picture> の <img> は、兄弟の <source> を見る
            let pic = if doc.is_html(node, names::PICTURE) { Some(node) } else { doc.parent(node).filter(|&p| doc.is_html(p, names::PICTURE)) };
            if let Some(p) = pic {
                for c in doc.children(p) {
                    if doc.kind(c) == NodeKind::Element && self.dirty[c.index()] == 0 && c != node {
                        self.seeds.push(c.index() as u32);
                    }
                }
            }
            let mut x = Some(node);
            while let Some(m) = x {
                let i = m.index();
                if self.dirty[i] != 0 {
                    break;
                }
                self.dirty[i] = 1;
                self.memo[i] = (UNSET, 0);
                self.touched.push(i as u32);
                x = doc.flat_parent(m);
            }
        }
        let dirty = &self.dirty;
        self.kept.retain(|&(n, _), _| {
            let host = crate::tree::host_of(n);
            dirty.get(host as usize) == Some(&0) && !gone.contains(&host)
        });
    }
}
