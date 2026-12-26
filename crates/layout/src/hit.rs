// 点にある要素を、描く順（CSS 2.1 Appendix E）のいちばん手前から探す
use alloc::vec::Vec;

use engine::css::{ClipPart, Len, ONE, Overflow, PointerEvents, Position, Style, Styles, Visibility};
use engine::{Document, NodeId, NodeKind};
use crate::place::Space;
use crate::{Lay, Layouter, Rect, TOP};

const ALL: Rect = Rect { x: i32::MIN / 4, y: i32::MIN / 4, w: i32::MAX / 2, h: i32::MAX / 2 };
const NONE: u32 = u32::MAX;

// (3D の空間での奥行き（1/64 px）, 段, 木の順)。段は、z-index が負、流れの中、0 と auto、正の順に大きい
type Key = (i64, i64, u32);

// 描く順の中の位置。親の中での順
struct Step {
    parent: u32,
    depth: u32,
    key: Key,
}

#[derive(Clone, Copy)]
struct Walk {
    node: NodeId,
    space: usize, // 変換の積み重ね
    ctx: u32,  // いちばん内側の積み重ね文脈
    deep: u32, // 同じ 3D の空間に並べるときの、いちばん外の文脈
    flow: u32, // 流れの中の子が入る所
    // 切り抜き（ふつうの子、絶対配置の子、fixed の子）
    clip: Rect,
    abs: Rect,
    fixed: Rect,
}

fn and(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    Rect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) }
}

fn path(steps: &[Step], mut at: u32) -> Vec<Key> {
    let mut out = Vec::new();
    while let Some(step) = steps.get(at as usize) {
        out.reserve(step.depth as usize);
        out.push(step.key);
        at = step.parent;
    }
    out.reverse();
    out
}

fn floor(v: f64) -> i32 {
    let i = v.clamp(-1.0e9, 1.0e9) as i32;
    if (i as f64) > v { i - 1 } else { i }
}

impl Layouter {
    /// ページの (x, y)（画素）にある、いちばん手前の要素
    pub fn element_at(&self, doc: &Document, styles: &Styles, x: i32, y: i32) -> Option<NodeId> {
        self.hits(doc, styles, x, y).into_iter().max_by(|a, b| a.0.cmp(&b.0)).map(|(_, node)| node)
    }

    /// ページの (x, y)（画素）にある要素。手前から
    pub fn elements_at(&self, doc: &Document, styles: &Styles, x: i32, y: i32) -> Vec<NodeId> {
        let mut hits = self.hits(doc, styles, x, y);
        hits.sort_by(|a, b| b.0.cmp(&a.0));
        hits.into_iter().map(|(_, node)| node).collect()
    }

    fn hits(&self, doc: &Document, styles: &Styles, x: i32, y: i32) -> Vec<(Vec<Key>, NodeId)> {
        let hits = self.hits_within(doc, styles, self.hulls(doc, styles), x, y);
        let nodes = |hits: &[(Vec<Key>, NodeId)]| hits.iter().map(|hit| hit.1).collect::<Vec<_>>();
        debug_assert_eq!(nodes(&hits), nodes(&self.hits_within(doc, styles, &[], x, y)), "当たる部分木を飛ばした");
        hits
    }

    // hulls（要素の番号で引く、子孫まで含めた範囲）に点がなければ、部分木ごと飛ばす
    fn hits_within(&self, doc: &Document, styles: &Styles, hulls: &[[i32; 4]], x: i32, y: i32) -> Vec<(Vec<Key>, NodeId)> {
        let Some(resolver) = self.resolver(doc, styles) else { return Vec::new() };
        let ratio = resolver.viewport.scale.max(1) as f64 / 64.0;
        // 変換の積み重ねと、その中での点の位置
        let mut spaces = alloc::vec![(Space::ROOT, (x, y))];
        let mut steps: Vec<Step> = Vec::new();
        let mut out: Vec<(Vec<Key>, NodeId)> = Vec::new();
        let mut order = 0u32;
        let start = Walk { node: doc.root(), space: 0, ctx: NONE, deep: NONE, flow: NONE, clip: ALL, abs: ALL, fixed: ALL };
        let mut kids: Vec<NodeId> = doc.flat_children(doc.root()).collect();
        let mut stack: Vec<Walk> = kids.drain(..).rev().map(|node| Walk { node, ..start }).collect();
        while let Some(w) = stack.pop() {
            if doc.kind(w.node) != NodeKind::Element {
                continue;
            }
            // この要素にも子孫にも、点に掛かる箱がない
            let (px, py) = spaces[w.space].1;
            if hulls.get(w.node.index()).is_some_and(|h| px < h[0] || py < h[1] || px >= h[2] || py >= h[3]) {
                continue;
            }
            let Some(st) = styles.used(w.node) else { continue };
            order += 1;
            let b = st.boxs;
            let top = doc.top_layer(w.node).filter(|_| b.position != Position::Static);
            // トップレイヤーの箱は、祖先の文脈と切り抜きから外れる
            let w = if top.is_some() { Walk { node: w.node, ..start } } else { w };
            let mut next = w;
            let entered = resolver.enter(&spaces[w.space].0, w.node, st).map(|space| {
                let at = space.placement().find((x as f64 + 0.5) / ratio, (y as f64 + 0.5) / ratio);
                (space, at)
            });
            let depth = entered.as_ref().and_then(|(space, at)| Some((space.depth((*at)?) * 64.0) as i64));
            let mut push = |parent: u32, z: i64, level: i64| {
                let depth = steps.get(parent as usize).map_or(1, |s: &Step| s.depth + 1);
                steps.push(Step { parent, depth, key: (z, level, order) });
                steps.len() as u32 - 1
            };
            let mut own = 0;
            match top.map(|i| TOP + i as i32).or_else(|| stacks(doc, styles, w.node, st)) {
                Some(z) => {
                    let level = if z < 0 { z as i64 } else { z as i64 + 1 };
                    next.ctx = match depth.filter(|_| w.deep != NONE) {
                        Some(z) => push(w.deep, z, level),
                        None => push(w.ctx, 0, level),
                    };
                    next.flow = next.ctx;
                    next.deep = match crate::place::deep(st) {
                        true if w.deep == NONE => next.ctx,
                        true => w.deep,
                        false => NONE,
                    };
                    own = i64::MIN; // 自分の背景は、負の z-index の子より奥
                }
                None if b.position != Position::Static => next.flow = push(w.ctx, 0, 1),
                None => {}
            }
            let outside = |r: Rect, (x, y): (i32, i32)| x < r.x || y < r.y || x >= r.x + r.w || y >= r.y + r.h;
            let mut clip = match b.position {
                Position::Fixed => w.fixed,
                Position::Absolute => w.abs,
                _ => w.clip,
            };
            let rect = self.rect(w.node);
            if let Some((space, at)) = entered {
                // 祖先の切り抜きは、変換の外で見る
                let cut = space.hidden || outside(clip, spaces[w.space].1);
                clip = if cut || at.is_none() { Rect { w: 0, h: 0, ..ALL } } else { ALL };
                let (px, py) = at.unwrap_or_default();
                let at = (floor(px * ratio), floor(py * ratio));
                next.space = spaces.len();
                spaces.push((space, at));
            }
            let (_, point) = &spaces[next.space];
            let inside = |r: Rect| !outside(r, *point);
            let clip = rect.and_then(|r| self.clip_rect(styles, st, r)).map_or(clip, |c| and(clip, c));
            let frags = if rect.is_some() { self.frag_rects(w.node) } else { Vec::new() };
            let hit = self.on_line(doc, w.node, point.0, point.1) || if frags.is_empty() { rect.is_some_and(inside) } else { frags.iter().any(|&f| inside(f)) };
            if hit && inside(clip) && st.text.visibility == Visibility::Visible && st.text.pointer_events != PointerEvents::None {
                let mut at = path(&steps, next.flow);
                at.push((0, own, order));
                out.push((at, w.node));
            }
            let cuts = (b.overflow_x, b.overflow_y) != (Overflow::Visible, Overflow::Visible) && !self.is_viewport(w.node);
            next.clip = if let Some(rect) = rect.filter(|_| cuts) { and(clip, rect) } else { clip };
            if b.position != Position::Static || Lay::holds_fixed(st) {
                next.abs = next.clip;
            }
            if Lay::holds_fixed(st) {
                next.fixed = next.clip;
            }
            kids.clear();
            kids.extend(doc.flat_children(w.node));
            stack.extend(kids.iter().rev().map(|&node| Walk { node, ..next }));
        }
        out
    }

    // clip-path・clip の形を囲む長方形（箱の端からの形だけ。ほかは箱のまま）
    fn clip_rect(&self, styles: &Styles, st: Style, r: Rect) -> Option<Rect> {
        let out = matches!(st.boxs.position, Position::Absolute | Position::Fixed);
        let id = if st.border.clip_path != 0 { st.border.clip_path } else if out { st.border.clip } else { 0 };
        let scale = self.viewport?.2.max(1) as i64;
        let len = |l: Len, base: i32| (styles.resolve(l, (base as i64 * 4096 / scale) as i32).unwrap_or(0) as i64 * scale / 4096) as i32;
        let or = |l: Len, base: i32, auto: i32| if l == Len::Auto { auto } else { len(l, base) };
        let (x0, y0, x1, y1) = match *styles.clip_shape(id).get(1)? {
            ClipPart::Inset([t, rt, b, l]) => (len(l, r.w), len(t, r.h), r.w - len(rt, r.w), r.h - len(b, r.h)),
            ClipPart::Rect([t, rt, b, l]) => (or(l, r.w, 0), or(t, r.h, 0), or(rt, r.w, r.w), or(b, r.h, r.h)),
            _ => return None,
        };
        Some(Rect { x: r.x + x0, y: r.y + y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) })
    }
}

// 積み重ね文脈を作るなら、その z-index
fn stacks(doc: &Document, styles: &Styles, node: NodeId, st: Style) -> Option<i32> {
    let b = st.boxs;
    let alone = || b.opacity < ONE || Lay::holds_fixed(st) || b.isolation == engine::css::Isolation::Isolate || b.mix_blend_mode != engine::css::Blend::Normal || st.border.clip_path != 0 || st.border.mask_image != 0;
    let item = || {
        let parent = doc.flat_parent(node).and_then(|p| styles.used(p));
        parent.is_some_and(|p| p.boxs.display.is_flex() || p.boxs.display.is_grid())
    };
    match (b.position, b.z_index.map(|z| z.min(TOP - 1))) {
        (Position::Static, Some(z)) if item() => Some(z),
        (Position::Static, _) => alone().then_some(0),
        (_, Some(z)) => Some(z),
        (Position::Fixed | Position::Sticky, None) => Some(0),
        (Position::Absolute, None) if st.border.clip != 0 => Some(0),
        (_, None) => alone().then_some(0),
    }
}
