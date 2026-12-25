// 2 つの計算値の途中の値（CSS Values 4 の combining values と、各仕様の補間の決まり）

use alloc::vec::Vec;

use super::super::math;
use super::*;

// 引数はこの順: プロパティ、書き込む先、始まり、終わり、進み具合（0〜1 の外のこともある）
pub(super) fn lerp(p: Prop, w: &mut Work, a: &Work, b: &Work, t: f64, ar: &mut Arena) -> bool {
    use Prop::*;
    macro_rules! put {
        ($g:ident.$f:ident $([$i:expr])?, $e:expr) => {{
            let f: fn(_, _, f64, &mut Arena) -> Option<_> = $e;
            match f(a.$g.$f$([$i])?, b.$g.$f$([$i])?, t, ar) {
                Some(v) => {
                    w.$g.$f$([$i])? = v;
                    true
                }
                None => false,
            }
        }};
    }
    let side = |p: Prop, first: Prop| (p as u16 - first as u16) as usize;
    match p {
        Color => put!(text.color, color),
        FontSize => put!(text.font_size, positive),
        FontWeight => put!(text.font_weight, |a, b, t, _| Some(num(a as i32, b as i32, t).clamp(1, 1000) as u16)),
        LineHeight => put!(text.line_height, |a, b, t, _| match (a, b) {
            (super::LineHeight::Number(a), super::LineHeight::Number(b)) => Some(super::LineHeight::Number(num(a, b, t).max(0))),
            (super::LineHeight::Length(a), super::LineHeight::Length(b)) => Some(super::LineHeight::Length(num(a, b, t).max(0))),
            _ => None,
        }),
        FontVariationSettings => put!(text.font_variations, variations),
        LetterSpacing => put!(text.letter_spacing, int),
        WordSpacing => put!(text.word_spacing, int),
        TextIndent => put!(text.text_indent, len),
        Visibility => put!(text.visibility, |a, b, t, _| {
            use super::Visibility::Visible;
            match (a, b) {
                _ if t <= 0.0 => Some(a),
                _ if t >= 1.0 => Some(b),
                (Visible, _) | (_, Visible) => Some(Visible),
                _ => None,
            }
        }),
        BorderSpacingX => put!(text.border_spacing[0], positive),
        BorderSpacingY => put!(text.border_spacing[1], positive),
        Fill => put!(text.fill, paint),
        Stroke => put!(text.stroke, paint),
        StrokeWidth => put!(text.stroke_width, positive),
        FillOpacity => put!(text.fill_opacity, unit),
        StrokeOpacity => put!(text.stroke_opacity, unit),
        StrokeMiterlimit => put!(text.stroke_miterlimit, positive),
        StrokeDasharray => put!(text.stroke_dasharray, dashes),
        StrokeDashoffset => put!(text.stroke_dashoffset, len),
        StopColor => put!(boxs.stop_color, color),
        StopOpacity => put!(boxs.stop_opacity, unit),
        WebkitTextFillColor => {
            let (x, y) = (a.text.text_fill.unwrap_or(a.text.color), b.text.text_fill.unwrap_or(b.text.color));
            w.text.text_fill = color(x, y, t, ar);
            true
        }
        TextShadow => shadow_list(&mut w.text.text_shadow, (a, a.text.text_shadow), (b, b.text.text_shadow), t, ar),
        ZIndex => put!(boxs.z_index, |a, b, t, _| Some(Some(num(a?, b?, t)))),
        Opacity => put!(boxs.opacity, unit),
        VerticalAlign => put!(boxs.vertical_align, |a, b, t, ar| match (a, b) {
            (super::VerticalAlign::Length(a), super::VerticalAlign::Length(b)) => len(a, b, t, ar).map(super::VerticalAlign::Length),
            _ => None,
        }),
        TextDecorationColor => put!(boxs.text_decoration_color, color),
        Width => put!(size.width, positive_len),
        Height => put!(size.height, positive_len),
        MinWidth => put!(size.min_width, positive_len),
        MinHeight => put!(size.min_height, positive_len),
        MaxWidth => put!(size.max_width, positive_len),
        MaxHeight => put!(size.max_height, positive_len),
        MarginTop | MarginRight | MarginBottom | MarginLeft => put!(size.margin[side(p, MarginTop)], len),
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => put!(size.padding[side(p, PaddingTop)], positive_len),
        Top | Right | Bottom | Left => put!(size.inset[side(p, Top)], len),
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => put!(border.width[side(p, BorderTopWidth)], positive),
        BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor => put!(border.color[side(p, BorderTopColor)], color),
        BorderTopLeftRadius | BorderTopRightRadius | BorderBottomRightRadius | BorderBottomLeftRadius => {
            put!(border.radius[side(p, BorderTopLeftRadius)], |a: [Len; 2], b: [Len; 2], t, ar| Some([
                positive_len(a[0], b[0], t, ar)?,
                positive_len(a[1], b[1], t, ar)?
            ]))
        }
        BackgroundColor => put!(border.background_color, color),
        BackgroundPositionX => put!(border.background_position[0], positions),
        BackgroundPositionY => put!(border.background_position[1], positions),
        BackgroundSize => put!(border.background_size, sizes),
        MaskPosition => put!(border.mask_position, positions),
        MaskSize => put!(border.mask_size, sizes),
        BoxShadow => shadow_list(&mut w.border.box_shadow, (a, a.border.box_shadow), (b, b.border.box_shadow), t, ar),
        Transform => put!(border.transform, transforms),
        Translate => put!(border.translate, transforms),
        Rotate => put!(border.rotate, transforms),
        Scale => put!(border.scale, transforms),
        TransformOrigin => {
            let ok = put!(border.transform_origin, pair);
            w.border.origin_z = num(a.border.origin_z, b.border.origin_z, t);
            ok
        }
        Perspective => put!(border.perspective, |a, b, t, _| (a != 0 && b != 0).then(|| num(a, b, t).max(1))),
        PerspectiveOrigin => put!(border.perspective_origin, pair),
        ObjectPosition => put!(border.object_position, pair),
        Filter => filter_list(&mut w.border.filter, (a, a.border.filter), (b, b.border.filter), t, ar),
        BackdropFilter => filter_list(&mut w.border.backdrop_filter, (a, a.border.backdrop_filter), (b, b.border.backdrop_filter), t, ar),
        ClipPath => put!(border.clip_path, clip_path),
        Clip => put!(border.clip, clip_path),
        OutlineWidth => put!(border.outline_width, positive),
        OutlineColor => put!(border.outline_color, color),
        OutlineOffset => put!(border.outline_offset, int),
        FlexGrow => put!(flex.grow, positive),
        FlexShrink => put!(flex.shrink, positive),
        FlexBasis => put!(flex.basis, positive_len),
        Order => put!(flex.order, int),
        RowGap => put!(flex.row_gap, positive_len),
        ColumnGap => put!(flex.column_gap, positive_len),
        GridTemplateColumns => put!(grid.template_columns, tracks),
        GridTemplateRows => put!(grid.template_rows, tracks),
        FitTolerance => put!(grid.tolerance, positive_len),
        _ => false,
    }
}

fn num(a: i32, b: i32, t: f64) -> i32 {
    libm::round(a as f64 + (b as f64 - a as f64) * t) as i32
}

fn int(a: i32, b: i32, t: f64, _: &mut Arena) -> Option<i32> {
    Some(num(a, b, t))
}

fn positive(a: i32, b: i32, t: f64, _: &mut Arena) -> Option<i32> {
    Some(num(a, b, t).max(0))
}

fn unit(a: i32, b: i32, t: f64, _: &mut Arena) -> Option<i32> {
    Some(num(a, b, t).clamp(0, ONE))
}

// 不透明度を掛けた値で混ぜる
fn color(a: Color, b: Color, t: f64, _: &mut Arena) -> Option<Color> {
    let (x, y) = (a.rgba(), b.rgba());
    let alpha = (x.3 as f64 + (y.3 as f64 - x.3 as f64) * t).clamp(0.0, 255.0);
    if alpha <= 0.0 {
        return Some(Color::TRANSPARENT);
    }
    let mix = |p: u8, q: u8| {
        let (p, q) = (p as f64 * x.3 as f64, q as f64 * y.3 as f64);
        libm::round((p + (q - p) * t) / alpha).clamp(0.0, 255.0) as u8
    };
    Some(Color::from_rgba(mix(x.0, y.0), mix(x.1, y.1), mix(x.2, y.2), libm::round(alpha) as u8))
}

fn paint(a: SvgPaint, b: SvgPaint, t: f64, ar: &mut Arena) -> Option<SvgPaint> {
    match (a, b) {
        (SvgPaint::Color(a), SvgPaint::Color(b)) => color(a, b, t, ar).map(SvgPaint::Color),
        _ if a == b => Some(a),
        _ => None,
    }
}

fn len(a: Len, b: Len, t: f64, ar: &mut Arena) -> Option<Len> {
    if a == b {
        return Some(a);
    }
    match (a, b) {
        (Len::Px(a), Len::Px(b)) => return Some(Len::Px(num(a, b, t))),
        (Len::Percent(a), Len::Percent(b)) => return Some(Len::Percent(num(a, b, t))),
        (Len::Px(0), Len::Percent(b)) => return Some(Len::Percent(num(0, b, t))),
        (Len::Percent(a), Len::Px(0)) => return Some(Len::Percent(num(a, 0, t))),
        _ => {}
    }
    if let (Some(a), Some(b)) = (linear(a, ar), linear(b, ar)) {
        let mix = |a: f64, b: f64| libm::round(a + (b - a) * t) as i32;
        return Some(match (mix(a.0, b.0), mix(a.1, b.1)) {
            (px, 0) if a.1 == b.1 => Len::Px(px),
            (px, pct) => Len::Calc(ar.calcs.intern(&[CalcOp::Px(px), CalcOp::Pct(pct), CalcOp::Add])),
        });
    }
    let mut ops: Vec<CalcOp> = Vec::new();
    for (l, k) in [(a, 1.0 - t), (b, t)] {
        match l {
            Len::Px(v) => ops.push(CalcOp::Px(v)),
            Len::Percent(v) => ops.push(CalcOp::Pct(v)),
            Len::Calc(id) => ops.extend_from_slice(ar.calcs.get(id)),
            _ => return None,
        }
        ops.extend([CalcOp::Num(math::fixed(k)), CalcOp::Mul]);
    }
    ops.push(CalcOp::Add);
    // 途中の値から次の途中の値へ、と続くうちに式が伸びていくのを止める
    (ops.len() <= 96).then(|| Len::Calc(ar.calcs.intern(&ops)))
}

// 長さと割合の足し算だけの値を、(長さ, 割合) にする
fn linear(l: Len, ar: &Arena) -> Option<(f64, f64)> {
    let id = match l {
        Len::Px(v) => return Some((v as f64, 0.0)),
        Len::Percent(v) => return Some((0.0, v as f64)),
        Len::Calc(id) => id,
        _ => return None,
    };
    // 長さ、割合、ただの数
    let mut stack: Vec<[f64; 3]> = Vec::new();
    for op in ar.calcs.get(id) {
        let v = match *op {
            CalcOp::Px(v) => [v as f64, 0.0, 0.0],
            CalcOp::Pct(v) => [0.0, v as f64, 0.0],
            CalcOp::Num(v) => [0.0, 0.0, v as f64 / ONE as f64],
            CalcOp::Add | CalcOp::Sub | CalcOp::Mul => {
                let (b, a) = (stack.pop()?, stack.pop()?);
                match op {
                    CalcOp::Add => [a[0] + b[0], a[1] + b[1], a[2] + b[2]],
                    CalcOp::Sub => [a[0] - b[0], a[1] - b[1], a[2] - b[2]],
                    _ if a[0] == 0.0 && a[1] == 0.0 => b.map(|v| v * a[2]),
                    _ if b[0] == 0.0 && b[1] == 0.0 => a.map(|v| v * b[2]),
                    _ => return None,
                }
            }
            _ => return None,
        };
        stack.push(v);
    }
    match stack[..] {
        [[px, pct, _]] => Some((px, pct)),
        _ => None,
    }
}

fn positive_len(a: Len, b: Len, t: f64, ar: &mut Arena) -> Option<Len> {
    Some(match len(a, b, t, ar)? {
        Len::Px(v) => Len::Px(v.max(0)),
        Len::Percent(v) => Len::Percent(v.max(0)),
        l => l,
    })
}

fn pair(a: [Len; 2], b: [Len; 2], t: f64, ar: &mut Arena) -> Option<[Len; 2]> {
    Some([len(a[0], b[0], t, ar)?, len(a[1], b[1], t, ar)?])
}

fn positions(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let initial = [[Len::Percent(0); 2]];
    let list = |ar: &Arena, id: u32| if id == 0 { initial.to_vec() } else { ar.positions.get(id).to_vec() };
    let (a, b) = (list(ar, a), list(ar, b));
    let out: Option<Vec<_>> = (0..common(&a, &b)?).map(|i| pair(a[i % a.len()], b[i % b.len()], t, ar)).collect();
    Some(ar.positions.intern(&out?))
}

fn sizes(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let list = |ar: &Arena, id: u32| if id == 0 { [ImageSize::Size([Len::Auto; 2])].to_vec() } else { ar.image_sizes.get(id).to_vec() };
    let (a, b) = (list(ar, a), list(ar, b));
    let mut out = Vec::new();
    for i in 0..common(&a, &b)? {
        let (a, b) = (&a[i % a.len()], &b[i % b.len()]);
        out.push(match (a, b) {
            (ImageSize::Size(a), ImageSize::Size(b)) => ImageSize::Size([positive_len(a[0], b[0], t, ar)?, positive_len(a[1], b[1], t, ar)?]),
            _ if a == b => *a,
            _ => return None,
        });
    }
    Some(ar.image_sizes.intern(&out))
}

// 数の違う並びは、両方の数の公倍数まで繰り返してから混ぜる
fn common<T, U>(a: &[T], b: &[U]) -> Option<usize> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let (mut x, mut y) = (a.len(), b.len());
    while y != 0 {
        (x, y) = (y, x % y);
    }
    Some(a.len() / x * b.len()).filter(|&n| n <= 256)
}

fn dashes(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let (a, b) = (ar.counters.get(a).to_vec(), ar.counters.get(b).to_vec());
    let n = common(&a, &b)?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (x, y) = (a[i % a.len()], b[i % b.len()]);
        if x.0 != y.0 {
            return None;
        }
        out.push((x.0, num(x.1, y.1, t).max(0)));
    }
    Some(ar.counters.intern(&out))
}

fn variations(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let (a, b) = (ar.counters.get(a).to_vec(), ar.counters.get(b).to_vec());
    if a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| a.0 != b.0) {
        return None;
    }
    let out: Vec<_> = a.iter().zip(&b).map(|(a, b)| (a.0, num(a.1, b.1, t))).collect();
    Some(ar.counters.intern(&out))
}

fn breadth(a: Breadth, b: Breadth, t: f64, ar: &mut Arena) -> Option<Breadth> {
    Some(match (a, b) {
        (Breadth::Fr(a), Breadth::Fr(b)) => Breadth::Fr(num(a, b, t).max(0)),
        (Breadth::Length(a), Breadth::Length(b)) => Breadth::Length(positive_len(a, b, t, ar)?),
        (Breadth::FitContent(a), Breadth::FitContent(b)) => Breadth::FitContent(positive_len(a, b, t, ar)?),
        _ if a == b => a,
        _ => return None,
    })
}

fn tracks(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let (a, b) = (ar.tracks.get(a).to_vec(), ar.tracks.get(b).to_vec());
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for (a, b) in a.iter().zip(&b) {
        out.push(match (a, b) {
            (Track::Size(a), Track::Size(b)) => Track::Size(TrackSize { min: breadth(a.min, b.min, t, ar)?, max: breadth(a.max, b.max, t, ar)? }),
            _ if a == b => *a,
            _ => return None,
        });
    }
    Some(ar.tracks.intern(&out))
}

fn shadow(a: &Shadow, b: &Shadow, t: f64, ar: &mut Arena) -> Option<Shadow> {
    (a.inset == b.inset).then_some(())?;
    Some(Shadow {
        color: color(a.color, b.color, t, ar)?,
        current: false,
        inset: a.inset,
        offset: pair(a.offset, b.offset, t, ar)?,
        blur: positive_len(a.blur, b.blur, t, ar)?,
        spread: len(a.spread, b.spread, t, ar)?,
    })
}

fn faded(s: &Shadow) -> Shadow {
    let zero = Len::Px(0);
    Shadow { color: Color::TRANSPARENT, current: false, inset: s.inset, offset: [zero; 2], blur: zero, spread: zero }
}

fn resolved(mut s: Shadow, w: &Work) -> Shadow {
    if s.current {
        s.color = w.text.color;
        s.current = false;
    }
    s
}

fn shadow_list(out: &mut u32, a: (&Work, u32), b: (&Work, u32), t: f64, ar: &mut Arena) -> bool {
    let list = |ar: &Arena, (w, id): (&Work, u32)| ar.shadows.get(id).iter().map(|s| resolved(*s, w)).collect::<Vec<_>>();
    let (a, b) = (list(ar, a), list(ar, b));
    let mut mixed = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let one = match (a.get(i), b.get(i)) {
            (Some(a), Some(b)) => shadow(a, b, t, ar),
            (Some(a), None) => shadow(a, &faded(a), t, ar),
            (None, Some(b)) => shadow(&faded(b), b, t, ar),
            _ => None,
        };
        match one {
            Some(s) => mixed.push(s),
            None => return false,
        }
    }
    *out = ar.shadows.intern(&mixed);
    true
}

// 何もしないフィルタ
fn neutral(f: &FilterFn) -> FilterFn {
    use FilterFn::*;
    match f {
        Blur(_) => Blur(0),
        Brightness(_) => Brightness(ONE),
        Contrast(_) => Contrast(ONE),
        Grayscale(_) => Grayscale(0),
        HueRotate(_) => HueRotate(0),
        Invert(_) => Invert(0),
        Opacity(_) => Opacity(ONE),
        Saturate(_) => Saturate(ONE),
        Sepia(_) => Sepia(0),
        DropShadow(s) => DropShadow(faded(s)),
        Url(u) => Url(*u),
    }
}

fn filter_list(out: &mut u32, a: (&Work, u32), b: (&Work, u32), t: f64, ar: &mut Arena) -> bool {
    use FilterFn::*;
    let (x, y) = (ar.filters.get(a.1).to_vec(), ar.filters.get(b.1).to_vec());
    let mut mixed = Vec::new();
    for i in 0..x.len().max(y.len()) {
        let (p, q) = match (x.get(i), y.get(i)) {
            (Some(p), Some(q)) => (*p, *q),
            (Some(p), None) => (*p, neutral(p)),
            (None, Some(q)) => (neutral(q), *q),
            _ => return false,
        };
        mixed.push(match (p, q) {
            (Blur(p), Blur(q)) => Blur(num(p, q, t).max(0)),
            (Brightness(p), Brightness(q)) => Brightness(num(p, q, t).max(0)),
            (Contrast(p), Contrast(q)) => Contrast(num(p, q, t).max(0)),
            (Grayscale(p), Grayscale(q)) => Grayscale(num(p, q, t).clamp(0, ONE)),
            (HueRotate(p), HueRotate(q)) => HueRotate(num(p, q, t)),
            (Invert(p), Invert(q)) => Invert(num(p, q, t).clamp(0, ONE)),
            (Opacity(p), Opacity(q)) => Opacity(num(p, q, t).clamp(0, ONE)),
            (Saturate(p), Saturate(q)) => Saturate(num(p, q, t).max(0)),
            (Sepia(p), Sepia(q)) => Sepia(num(p, q, t).clamp(0, ONE)),
            (DropShadow(p), DropShadow(q)) => match shadow(&resolved(p, a.0), &resolved(q, b.0), t, ar) {
                Some(s) => DropShadow(s),
                None => return false,
            },
            _ => return false,
        });
    }
    *out = ar.filters.intern(&mixed);
    true
}

// 同じ形どうし（CSS Shapes 1 §4.3）。角の丸みは、ない方を 0 とみる
fn clip_path(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    use ClipPart::*;
    let (mut x, mut y) = (ar.clips.get(a).to_vec(), ar.clips.get(b).to_vec());
    let plain = Radii([[Len::ZERO; 2]; 4]);
    if x.len() == 2 && matches!(y.get(2), Some(Radii(_))) {
        x.push(plain);
    } else if y.len() == 2 && matches!(x.get(2), Some(Radii(_))) {
        y.push(plain);
    }
    if x.len() != y.len() || x.is_empty() {
        return None;
    }
    let four = |p: [Len; 4], q: [Len; 4], ar: &mut Arena| Some([len(p[0], q[0], t, ar)?, len(p[1], q[1], t, ar)?, len(p[2], q[2], t, ar)?, len(p[3], q[3], t, ar)?]);
    let mut out = Vec::new();
    for (p, q) in x.into_iter().zip(y) {
        out.push(match (p, q) {
            (Inset(p), Inset(q)) => Inset(four(p, q, ar)?),
            (Rect(p), Rect(q)) => Rect(four(p, q, ar)?),
            (Xywh(p), Xywh(q)) => Xywh(four(p, q, ar)?),
            (Radii(p), Radii(q)) => {
                let mut r = p;
                for i in 0..4 {
                    r[i] = [positive_len(p[i][0], q[i][0], t, ar)?, positive_len(p[i][1], q[i][1], t, ar)?];
                }
                Radii(r)
            }
            (Circle(r, c), Circle(s, d)) => Circle(positive_len(r, s, t, ar)?, pair(c, d, t, ar)?),
            (Ellipse(r, c), Ellipse(s, d)) => Ellipse([positive_len(r[0], s[0], t, ar)?, positive_len(r[1], s[1], t, ar)?], pair(c, d, t, ar)?),
            (Point(p), Point(q)) => Point(pair(p, q, t, ar)?),
            (Box(_), Box(_)) | (Polygon(_), Polygon(_)) if p == q => p,
            _ => return None,
        });
    }
    Some(ar.clips.intern(&out))
}

// ---- 変換 ----

fn identity(f: &TransformFn) -> TransformFn {
    let zero = Len::Px(0);
    match *f {
        TransformFn::Matrix(_) => {
            let mut m = [0; 16];
            for i in [0, 5, 10, 15] {
                m[i] = ONE;
            }
            TransformFn::Matrix(m)
        }
        TransformFn::Translate { .. } => TransformFn::Translate { x: zero, y: zero, z: 0 },
        TransformFn::Scale { .. } => TransformFn::Scale { x: ONE, y: ONE, z: ONE },
        TransformFn::Rotate { x, y, z, .. } => TransformFn::Rotate { x, y, z, deg: 0 },
        TransformFn::Skew { .. } => TransformFn::Skew { x: 0, y: 0 },
        TransformFn::Perspective(_) => TransformFn::Perspective(0),
    }
}

// 同じ種類の関数どうし
fn function(a: &TransformFn, b: &TransformFn, t: f64, ar: &mut Arena) -> Option<TransformFn> {
    use TransformFn::*;
    Some(match (*a, *b) {
        (Translate { x, y, z }, Translate { x: x2, y: y2, z: z2 }) => Translate { x: len(x, x2, t, ar)?, y: len(y, y2, t, ar)?, z: num(z, z2, t) },
        (Scale { x, y, z }, Scale { x: x2, y: y2, z: z2 }) => Scale { x: num(x, x2, t), y: num(y, y2, t), z: num(z, z2, t) },
        (Rotate { x, y, z, deg }, Rotate { x: x2, y: y2, z: z2, deg: deg2 }) => {
            // 軸が同じか、片方が回っていなければ、角度だけを混ぜる
            let deg_at = num(deg, deg2, t);
            if (x, y, z) == (x2, y2, z2) || deg2 == 0 {
                Rotate { x, y, z, deg: deg_at }
            } else if deg == 0 {
                Rotate { x: x2, y: y2, z: z2, deg: deg_at }
            } else {
                return None;
            }
        }
        (Skew { x, y }, Skew { x: x2, y: y2 }) => Skew { x: num(x, x2, t), y: num(y, y2, t) },
        // 奥行きの逆数で混ぜる。0 は none（無限に遠い）
        (Perspective(a), Perspective(b)) => {
            let inv = |v: i32| if v == 0 { 0.0 } else { 1.0 / v as f64 };
            let v = inv(a) + (inv(b) - inv(a)) * t;
            Perspective(if v <= 0.0 { 0 } else { libm::round(1.0 / v).min(i32::MAX as f64) as i32 })
        }
        _ => return None,
    })
}

// 列の順に並べた 4×4 の行列
type Mat = [f64; 16];

const IDENTITY: Mat = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn multiply(a: &Mat, b: &Mat) -> Mat {
    core::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}

fn rotation(x: f64, y: f64, z: f64, angle: f64) -> Mat {
    let n = libm::sqrt(x * x + y * y + z * z);
    if n == 0.0 {
        return IDENTITY;
    }
    let (x, y, z) = (x / n, y / n, z / n);
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    let t = 1.0 - c;
    let mut m = IDENTITY;
    (m[0], m[1], m[2]) = (t * x * x + c, t * x * y + s * z, t * x * z - s * y);
    (m[4], m[5], m[6]) = (t * x * y - s * z, t * y * y + c, t * y * z + s * x);
    (m[8], m[9], m[10]) = (t * x * z + s * y, t * y * z - s * x, t * z * z + c);
    m
}

// 変換の並びを 1 つの行列にする。割合の長さは箱が決まるまで分からないので扱わない
fn flatten(list: &[TransformFn]) -> Option<Mat> {
    let f = |v: i32| v as f64 / ONE as f64;
    let px = |v: i32| v as f64 / PX as f64;
    let rad = |v: i32| f(v) * core::f64::consts::PI / 180.0;
    let mut m = IDENTITY;
    for x in list {
        let mut one = IDENTITY;
        match *x {
            TransformFn::Matrix(v) => one = v.map(f),
            TransformFn::Translate { x: Len::Px(x), y: Len::Px(y), z } => (one[12], one[13], one[14]) = (px(x), px(y), px(z)),
            TransformFn::Translate { .. } => return None,
            TransformFn::Scale { x, y, z } => (one[0], one[5], one[10]) = (f(x), f(y), f(z)),
            TransformFn::Rotate { x, y, z, deg } => one = rotation(f(x), f(y), f(z), rad(deg)),
            TransformFn::Skew { x, y } => (one[1], one[4]) = (libm::tan(rad(y)), libm::tan(rad(x))),
            TransformFn::Perspective(0) => {}
            TransformFn::Perspective(d) => one[11] = -1.0 / px(d).max(1.0),
        }
        m = multiply(&m, &one);
    }
    Some(m)
}

// 行列を分けたもの（CSS Transforms 2 の decomposing a 3D matrix）
struct Parts {
    translate: [f64; 3],
    scale: [f64; 3],
    /// XY, XZ, YZ
    skew: [f64; 3],
    perspective: [f64; 4],
    quaternion: [f64; 4],
}

fn dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn decompose(mut m: Mat) -> Option<Parts> {
    let w = m[15];
    if w == 0.0 {
        return None;
    }
    m = m.map(|v| v / w);
    let cofactor = |r: [usize; 3], c: [usize; 3]| {
        let at = |i: usize, j: usize| m[c[j] * 4 + r[i]];
        at(0, 0) * (at(1, 1) * at(2, 2) - at(1, 2) * at(2, 1)) - at(0, 1) * (at(1, 0) * at(2, 2) - at(1, 2) * at(2, 0)) + at(0, 2) * (at(1, 0) * at(2, 1) - at(1, 1) * at(2, 0))
    };
    let det = cofactor([0, 1, 2], [0, 1, 2]);
    if det.abs() < 1e-12 {
        return None;
    }
    let mut perspective = [0.0, 0.0, 0.0, 1.0];
    let last = [m[3], m[7], m[11]];
    let translate = [m[12], m[13], m[14]];
    if last != [0.0; 3] {
        // 最下段の行を p、上の 3×3 を A とすると、p = q A（q が求めるもの）
        let col = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let rows = [cross(col(1), col(2)), cross(col(2), col(0)), cross(col(0), col(1))];
        for i in 0..3 {
            perspective[i] = (0..3).map(|k| last[k] * rows[k][i]).sum::<f64>() / det;
        }
        perspective[3] = 1.0 - (0..3).map(|i| perspective[i] * translate[i]).sum::<f64>();
    }
    let mut row: [[f64; 3]; 3] = core::array::from_fn(|i| [m[i * 4], m[i * 4 + 1], m[i * 4 + 2]]);
    let length = |v: [f64; 3]| libm::sqrt(dot(v, v));
    let combine = |a: [f64; 3], b: [f64; 3], k: f64| [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
    let (mut scale, mut skew) = ([0.0; 3], [0.0; 3]);
    scale[0] = length(row[0]);
    row[0] = row[0].map(|v| v / scale[0]);
    skew[0] = dot(row[0], row[1]);
    row[1] = combine(row[1], row[0], -skew[0]);
    scale[1] = length(row[1]);
    row[1] = row[1].map(|v| v / scale[1]);
    skew[0] /= scale[1];
    skew[1] = dot(row[0], row[2]);
    row[2] = combine(row[2], row[0], -skew[1]);
    skew[2] = dot(row[1], row[2]);
    row[2] = combine(row[2], row[1], -skew[2]);
    scale[2] = length(row[2]);
    row[2] = row[2].map(|v| v / scale[2]);
    skew[1] /= scale[2];
    skew[2] /= scale[2];
    if det < 0.0 {
        scale = scale.map(|v| -v);
        row = row.map(|r| r.map(|v| -v));
    }
    let half = |v: f64| 0.5 * libm::sqrt(v.max(0.0));
    let mut q = [
        half(1.0 + row[0][0] - row[1][1] - row[2][2]),
        half(1.0 - row[0][0] + row[1][1] - row[2][2]),
        half(1.0 - row[0][0] - row[1][1] + row[2][2]),
        half(1.0 + row[0][0] + row[1][1] + row[2][2]),
    ];
    for (i, (a, b)) in [(row[2][1], row[1][2]), (row[0][2], row[2][0]), (row[1][0], row[0][1])].into_iter().enumerate() {
        // 行が列の向きなので、符号は逆になる
        if a > b {
            q[i] = -q[i];
        }
    }
    Some(Parts { translate, scale, skew, perspective, quaternion: q })
}

fn slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let mut product = dot(a, b).clamp(-1.0, 1.0);
    let mut sign = 1.0;
    if product < 0.0 {
        // 近い方へ回る
        (product, sign) = (-product, -1.0);
    }
    if product >= 1.0 {
        return a;
    }
    let theta = libm::acos(product);
    let w = libm::sin(t * theta) / libm::sqrt(1.0 - product * product);
    let k = libm::cos(t * theta) - product * w;
    core::array::from_fn(|i| a[i] * k + b[i] * w * sign)
}

fn matrix(a: &[TransformFn], b: &[TransformFn], t: f64) -> Option<TransformFn> {
    let (a, b) = (decompose(flatten(a)?)?, decompose(flatten(b)?)?);
    fn mix<const N: usize>(a: [f64; N], b: [f64; N], t: f64) -> [f64; N] {
        core::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    }
    let mut m = IDENTITY;
    let p = mix(a.perspective, b.perspective, t);
    (m[3], m[7], m[11], m[15]) = (p[0], p[1], p[2], p[3]);
    let mut step = |f: &dyn Fn(&mut Mat)| {
        let mut one = IDENTITY;
        f(&mut one);
        m = multiply(&m, &one);
    };
    let v = mix(a.translate, b.translate, t);
    step(&|o| (o[12], o[13], o[14]) = (v[0], v[1], v[2]));
    let [x, y, z, w] = slerp(a.quaternion, b.quaternion, t);
    step(&|o| *o = rotation(x, y, z, 2.0 * libm::atan2(libm::sqrt(x * x + y * y + z * z), w)));
    let k = mix(a.skew, b.skew, t);
    step(&|o| o[9] = k[2]);
    step(&|o| o[8] = k[1]);
    step(&|o| o[4] = k[0]);
    let s = mix(a.scale, b.scale, t);
    step(&|o| (o[0], o[5], o[10]) = (s[0], s[1], s[2]));
    Some(TransformFn::Matrix(m.map(math::fixed)))
}

fn transforms(a: u32, b: u32, t: f64, ar: &mut Arena) -> Option<u32> {
    let (a, b) = (ar.transforms.get(a).to_vec(), ar.transforms.get(b).to_vec());
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let one = match (a.get(i), b.get(i)) {
            (Some(a), Some(b)) => function(a, b, t, ar),
            (Some(a), None) => function(a, &identity(a), t, ar),
            (None, Some(b)) => function(&identity(b), b, t, ar),
            _ => None,
        };
        match one {
            Some(f) => out.push(f),
            // ここから先は、まとめて 1 つの行列にして混ぜる
            None => {
                out.push(matrix(a.get(i..).unwrap_or_default(), b.get(i..).unwrap_or_default(), t)?);
                break;
            }
        }
    }
    Some(ar.transforms.intern(&out))
}
