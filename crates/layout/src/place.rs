// 変換した箱の、置いた位置から見える位置への写し方。長さはページの左上からの CSS px
use engine::css::{Len, Position, Style, TransformBox, TransformFn};
use engine::{Document, NodeId, NodeKind};

use crate::resolved::Resolver;
use crate::xform::{self, I4};
use crate::{Layouter, Viewport};
use engine::css::Styles;

type M = [f64; 16];

const ONE: M = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn mul(a: &M, b: &M) -> M {
    core::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}

/// m を、点 o を原点にして掛ける
fn about(m: &M, o: [f64; 3]) -> M {
    let shift = |[x, y, z]: [f64; 3]| {
        let mut t = ONE;
        (t[12], t[13], t[14]) = (x, y, z);
        t
    };
    mul(&mul(&shift(o), m), &shift(o.map(|v| -v)))
}

// 平面に写したものにする
fn flat(m: &M) -> M {
    let mut m = *m;
    for i in [2, 6, 8, 9, 11, 14] {
        m[i] = 0.0;
    }
    m[10] = 1.0;
    m
}

/// 平面の射影（3x3、行ごと）。置いた位置の点を、見える位置の点に写す
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement(pub [f64; 9]);

impl Placement {
    fn of(m: &M) -> Placement {
        Placement([m[0], m[4], m[12], m[1], m[5], m[13], m[3], m[7], m[15]])
    }

    /// 置いた位置の点が見える所。視点の後ろなら None
    pub fn show(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let h = &self.0;
        let w = h[6] * x + h[7] * y + h[8];
        (w > 1e-9).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
    }

    /// 見える所の点の、置いた位置
    pub fn find(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let h = &self.0;
        let det = h[0] * (h[4] * h[8] - h[5] * h[7]) - h[1] * (h[3] * h[8] - h[5] * h[6]) + h[2] * (h[3] * h[7] - h[4] * h[6]);
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let back = Placement([
            (h[4] * h[8] - h[5] * h[7]) / det, (h[2] * h[7] - h[1] * h[8]) / det, (h[1] * h[5] - h[2] * h[4]) / det,
            (h[5] * h[6] - h[3] * h[8]) / det, (h[0] * h[8] - h[2] * h[6]) / det, (h[2] * h[3] - h[0] * h[5]) / det,
            (h[3] * h[7] - h[4] * h[6]) / det, (h[1] * h[6] - h[0] * h[7]) / det, (h[0] * h[4] - h[1] * h[3]) / det,
        ]);
        let (px, py) = back.show(x, y)?;
        self.show(px, py).is_some().then_some((px, py))
    }

    /// 原点が (x, y) にある座標のものにする
    pub fn seen_from(&self, x: f64, y: f64) -> Placement {
        let h = &self.0;
        let (c, f, i) = (h[0] * x + h[1] * y + h[2], h[3] * x + h[4] * y + h[5], h[6] * x + h[7] * y + h[8]);
        Placement([h[0] - x * h[6], h[1] - x * h[7], c - x * i, h[3] - y * h[6], h[4] - y * h[7], f - y * i, h[6], h[7], i])
    }
}

/// 変換の積み重ね
#[derive(Clone, Copy)]
pub(crate) struct Space {
    m: M,
    pub hidden: bool, // 裏返っていて、裏を見せない
}

impl Space {
    pub const ROOT: Space = Space { m: ONE, hidden: false };

    pub fn placement(&self) -> Placement {
        Placement::of(&self.m)
    }

    /// 置いた位置の点の、手前への距離
    pub fn depth(&self, (x, y): (f64, f64)) -> f64 {
        let m = &self.m;
        (m[2] * x + m[6] * y + m[14]) / (m[3] * x + m[7] * y + m[15])
    }
}

/// 中身が、外とは別の座標になりうる箱か
pub(crate) fn may_enter(st: Style<'_>) -> bool {
    let b = st.border;
    [b.translate, b.rotate, b.scale, b.transform] != [0; 4] || b.transform_style == engine::css::TransformStyle::Preserve3d || b.backface_visibility == engine::css::BackfaceVisibility::Hidden
}

impl Resolver<'_> {
    /// node の変換を up に重ねる。変換がなければ None
    pub(crate) fn enter(&self, up: &Space, node: NodeId, st: Style<'_>) -> Option<Space> {
        let parent = || self.doc.flat_parent(node).and_then(|p| Some((p, self.styles.used(p)?)));
        let own = self.matrix(node, st);
        let b = st.border;
        if own.is_none() && b.transform_style != engine::css::TransformStyle::Preserve3d && b.backface_visibility != engine::css::BackfaceVisibility::Hidden {
            return None;
        }
        self.rect(node)?;
        let mut m = own.unwrap_or(ONE);
        let mut base = up.m;
        if let Some((p, ps)) = parent() {
            if !deep(ps) {
                base = flat(&base);
            }
            if ps.border.perspective != 0
                && let Some([x, y, w, h]) = self.rect(p)
            {
                let at = |l: Len, from: i32, size: i32| (from + self.styles.resolve(l, size).unwrap_or(size / 2)) as f64 / 64.0;
                let o = ps.border.perspective_origin;
                let mut lens = ONE;
                lens[11] = -64.0 / ps.border.perspective.max(64) as f64;
                m = mul(&about(&lens, [at(o[0], x, w), at(o[1], y, h), 0.0]), &m);
            }
        }
        let m = mul(&base, &m);
        let h = Placement::of(&m).0;
        let det = h[0] * (h[4] * h[8] - h[5] * h[7]) - h[1] * (h[3] * h[8] - h[5] * h[6]) + h[2] * (h[3] * h[7] - h[4] * h[6]);
        Some(Space { m, hidden: b.backface_visibility == engine::css::BackfaceVisibility::Hidden && det < 0.0 })
    }

    // 箱の変換。原点を掛けたもの
    fn matrix(&self, node: NodeId, st: Style<'_>) -> Option<M> {
        let b = st.border;
        let lists = [b.translate, b.rotate, b.scale, b.transform];
        if lists == [0; 4] {
            return None;
        }
        let [x, y, w, h] = match b.transform_box {
            TransformBox::ContentBox | TransformBox::FillBox => self.inner(node, st, true)?,
            _ => self.rect(node)?,
        };
        let len = |l: Len, base: i32| self.styles.resolve(l, base);
        let mut m = I4;
        for f in lists.iter().flat_map(|&id| self.styles.transform_list(id)) {
            let (tx, ty, tz) = match *f {
                TransformFn::Translate { x, y, z } => (len(x, w).unwrap_or(0), len(y, h).unwrap_or(0), z),
                _ => (0, 0, 0),
            };
            let px = |v: i32| v as f32 / 64.0;
            m = xform::mul(&m, &xform::of(f, px(tx), px(ty), px(tz), 1.0));
        }
        let at = |i: usize, from: i32, size: i32| (from + len(b.transform_origin[i], size).unwrap_or(size / 2)) as f64 / 64.0;
        Some(about(&m.map(|v| v as f64), [at(0, x, w), at(1, y, h), b.origin_z as f64 / 64.0]))
    }
}

/// 変換などで、絶対配置と fixed の子孫の包含ブロックになるか
pub fn holds_fixed(st: Style<'_>) -> bool {
    crate::Lay::holds_fixed(st)
}

/// 子の変換を、平らにせず同じ空間に置くか（CSS Transforms 2 §4.2）
pub(crate) fn deep(st: Style<'_>) -> bool {
    use engine::css::{Blend, Isolation, Overflow, TransformStyle};
    let b = st.boxs;
    st.border.transform_style == TransformStyle::Preserve3d
        && matches!((b.overflow_x, b.overflow_y), (Overflow::Visible, Overflow::Visible))
        && b.opacity >= engine::css::ONE
        && b.isolation != Isolation::Isolate
        && b.mix_blend_mode == Blend::Normal
        && b.contained() & engine::css::CONTAIN_PAINT == 0
        && st.border.filter == 0
        && st.border.clip_path == 0
        && st.border.mask_image == 0
}

impl Layouter {
    pub(crate) fn resolver<'a>(&'a self, doc: &'a Document, styles: &'a Styles) -> Option<Resolver<'a>> {
        let (width, height, scale) = self.viewport?;
        Some(Resolver { layouter: self, doc, styles, viewport: Viewport { width, height, scale } })
    }

    /// node の箱の写し方。自分にも祖先にも変換がなければ None
    pub fn placement(&self, doc: &Document, styles: &Styles, node: NodeId) -> Option<Placement> {
        let r = self.resolver(doc, styles)?;
        let mut line: alloc::vec::Vec<(NodeId, Style)> = alloc::vec::Vec::new();
        let mut at = Some(node);
        let mut any = false;
        while let Some(n) = at.filter(|&n| doc.kind(n) == NodeKind::Element) {
            let Some(st) = styles.used(n) else { break };
            let b = st.border;
            any |= [b.translate, b.rotate, b.scale, b.transform] != [0; 4];
            line.push((n, st));
            // トップレイヤーの箱は、祖先の変換から外れる
            if doc.top_layer(n).is_some() && st.boxs.position != Position::Static {
                break;
            }
            at = doc.flat_parent(n);
        }
        if !any {
            return None;
        }
        let mut space = Space::ROOT;
        for (n, st) in line.into_iter().rev() {
            space = r.enter(&space, n, st).unwrap_or(space);
        }
        Some(space.placement())
    }
}
