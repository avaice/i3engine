// mix-blend-mode: 下の色と上の色の混ぜ方（Compositing and Blending 1）。crates/paint/src/blend.rs と同じ式

/// mix-blend-mode の値
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    PlusLighter,
}

impl Blend {
    pub fn parse(text: &str) -> Option<Blend> {
        Some(match text.trim() {
            "normal" => Blend::Normal,
            "multiply" => Blend::Multiply,
            "screen" => Blend::Screen,
            "overlay" => Blend::Overlay,
            "darken" => Blend::Darken,
            "lighten" => Blend::Lighten,
            "color-dodge" => Blend::ColorDodge,
            "color-burn" => Blend::ColorBurn,
            "hard-light" => Blend::HardLight,
            "soft-light" => Blend::SoftLight,
            "difference" => Blend::Difference,
            "exclusion" => Blend::Exclusion,
            "hue" => Blend::Hue,
            "saturation" => Blend::Saturation,
            "color" => Blend::Color,
            "luminosity" => Blend::Luminosity,
            "plus-lighter" => Blend::PlusLighter,
            _ => return None,
        })
    }
}

// 0.25〜1 の平方根（ニュートン法）
fn sqrt(v: f32) -> f32 {
    (0..4).fold(0.5 + v * 0.5, |x, _| 0.5 * (x + v / x))
}

const fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

// 明るさを l にして、0〜1 に収める
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let mut c = c.map(|v| v + d);
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if n < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (n, d) = (c[0].min(c[1]).min(c[2]), sat(c));
    if d > 0.0 { c.map(|v| (v - n) * s / d) } else { [0.0; 3] }
}

/// 下の色 b と上の色 s（どちらも 0〜1 で、不透明度を掛ける前）を混ぜた色
pub fn mix(mode: Blend, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    let hard = |b: f32, s: f32| if s <= 0.5 { b * 2.0 * s } else { b + (2.0 * s - 1.0) - b * (2.0 * s - 1.0) };
    let each = |f: &dyn Fn(f32, f32) -> f32| [f(b[0], s[0]), f(b[1], s[1]), f(b[2], s[2])];
    match mode {
        Blend::Normal | Blend::PlusLighter => s,
        Blend::Multiply => each(&|b, s| b * s),
        Blend::Screen => each(&|b, s| b + s - b * s),
        Blend::Overlay => each(&|b, s| hard(s, b)),
        Blend::Darken => each(&|b, s| b.min(s)),
        Blend::Lighten => each(&|b, s| b.max(s)),
        Blend::ColorDodge => each(&|b, s| if b <= 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
        Blend::ColorBurn => each(&|b, s| if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
        Blend::HardLight => each(&hard),
        Blend::SoftLight => each(&|b, s| {
            if s <= 0.5 {
                return b - (1.0 - 2.0 * s) * b * (1.0 - b);
            }
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { sqrt(b) };
            b + (2.0 * s - 1.0) * (d - b)
        }),
        Blend::Difference => each(&|b, s| (b - s).abs()),
        Blend::Exclusion => each(&|b, s| b + s - 2.0 * b * s),
        Blend::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        Blend::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        Blend::Color => set_lum(s, lum(b)),
        Blend::Luminosity => set_lum(b, lum(s)),
    }
}

/// 下の画素（乗算済みの色と不透明度、0〜1）に、上の画素を重ねる
pub fn over(mode: Blend, b: [f32; 4], s: [f32; 4]) -> [f32; 4] {
    if mode == Blend::PlusLighter {
        return core::array::from_fn(|i| (b[i] + s[i]).min(1.0));
    }
    let plain = |c: [f32; 4]| [c[0], c[1], c[2]].map(|v| if c[3] > 0.0 { (v / c[3]).min(1.0) } else { 0.0 });
    let m = if b[3] > 0.0 { mix(mode, plain(b), plain(s)) } else { [0.0; 3] };
    core::array::from_fn(|i| {
        if i == 3 {
            return b[3] + s[3] - b[3] * s[3];
        }
        s[i] * (1.0 - b[3]) + b[i] * (1.0 - s[3]) + b[3] * s[3] * m[i]
    })
}
