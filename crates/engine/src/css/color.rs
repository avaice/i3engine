// 色空間をまたぐ色（CSS Color 4 と 5）: lab() lch() oklab() oklch() color() color-mix() と相対色。
// 結果は sRGB の 8 ビットに丸める

use alloc::{format, string::String};
use core::f64::consts::PI;

use super::math::{Math, Type};
use super::syntax::{next, skip_ws};
use super::token::{Tk, Tokens};
use super::value::{self, Color, ColorValue, Units, lower_atom};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Space {
    Srgb,
    SrgbLinear,
    P3,
    A98,
    ProPhoto,
    Rec2020,
    Xyz50,
    Xyz65,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

/// 色。書かれていない成分（none）は NaN
#[derive(Clone, Copy, Debug)]
struct Col {
    space: Space,
    c: [f64; 3],
    a: f64,
}

type Matrix = [[f64; 3]; 3];

const SRGB_XYZ: Matrix = [
    [0.41239079926595934, 0.357584339383878, 0.1804807884018343],
    [0.21263900587151027, 0.715168678767756, 0.07219231536073371],
    [0.01933081871559182, 0.11919477979462598, 0.9505321522496607],
];
const XYZ_SRGB: Matrix = [
    [3.2409699419045226, -1.537383177570094, -0.4986107602930034],
    [-0.9692436362808796, 1.8759675015077202, 0.04155505740717559],
    [0.05563007969699366, -0.20397695888897652, 1.0569715142428786],
];
const P3_XYZ: Matrix = [
    [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
    [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
    [0.0, 0.04511338185890264, 1.043944368900976],
];
const XYZ_P3: Matrix = [
    [2.493496911941425, -0.9313836179191239, -0.40271078445071684],
    [-0.8294889695615747, 1.7626640603183463, 0.023624685841943577],
    [0.03584583024378447, -0.07617238926804182, 0.9568845240076872],
];
const A98_XYZ: Matrix = [
    [0.5766690429101305, 0.1855582379065463, 0.1882286462349947],
    [0.29734497525053605, 0.6273635662554661, 0.07529145849399788],
    [0.02703136138641234, 0.07068885253582723, 0.9913375368376388],
];
const XYZ_A98: Matrix = [
    [2.0415879038107465, -0.5650069742788596, -0.34473135077832956],
    [-0.9692436362808795, 1.8759675015077202, 0.04155505740717557],
    [0.013444280632031142, -0.11836239223101838, 1.0151749943912054],
];
const PROPHOTO_XYZ50: Matrix = [
    [0.7977666449006423, 0.13518129740053308, 0.0313477341283922],
    [0.2880748288194013, 0.711835234241873, 0.00008993693872564],
    [0.0, 0.0, 0.8251046025104602],
];
const XYZ50_PROPHOTO: Matrix = [
    [1.3457868816471583, -0.25557208737979464, -0.05110186497554526],
    [-0.5446307051249019, 1.5082477428451468, 0.02052744743642139],
    [0.0, 0.0, 1.2119675456389452],
];
const REC2020_XYZ: Matrix = [
    [0.6369580483012914, 0.14461690358620832, 0.1688809751641721],
    [0.2627002120112671, 0.6779980715188708, 0.05930171646986196],
    [0.0, 0.028072693049087428, 1.060985057710791],
];
const XYZ_REC2020: Matrix = [
    [1.716651187971268, -0.355670783776392, -0.25336628137366],
    [-0.666684351832489, 1.616481236634939, 0.0157685458139111],
    [0.017639857445311, -0.042770613257809, 0.942103121235474],
];
// 白色点を変える（Bradford）
const D65_D50: Matrix = [
    [1.0479297925449969, 0.022946870601609652, -0.05019226628920524],
    [0.02962780877005599, 0.9904344267538799, -0.017073799063418826],
    [-0.009243040646204504, 0.015055191490298152, 0.7518742814281371],
];
const D50_D65: Matrix = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [-0.0283697093338637, 1.0099953980813041, 0.021041441191917323],
    [0.012314014864481998, -0.020507649298898964, 1.330365926242124],
];
const XYZ_LMS: Matrix = [
    [0.819022437996703, 0.3619062600528904, -0.1288737815209879],
    [0.0329836539323885, 0.9292868615863434, 0.0361446663506424],
    [0.0481771893596242, 0.2642395317527308, 0.6335478284694309],
];
const LMS_OKLAB: Matrix = [
    [0.210454268309314, 0.7936177747023054, -0.0040720430116193],
    [1.9779985324311684, -2.42859224204858, 0.450593709617411],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const LMS_XYZ: Matrix = [
    [1.2268798758459243, -0.5578149944602171, 0.2813910456659647],
    [-0.0405757452148008, 1.112286803280317, -0.0717110580655164],
    [-0.0763729366746601, -0.4214933324022432, 1.5869240198367816],
];
const OKLAB_LMS: Matrix = [
    [1.0, 0.3963377773761749, 0.2158037573099136],
    [1.0, -0.1055613458156586, -0.0638541728258133],
    [1.0, -0.0894841775298119, -1.2914855480194092],
];
const D50: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];

fn mul(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

// 符号を保ったまま、絶対値に f を当てる
fn signed(v: f64, f: impl Fn(f64) -> f64) -> f64 {
    if v < 0.0 { -f(-v) } else { f(v) }
}

fn srgb_linear(v: f64) -> f64 {
    signed(v, |v| if v <= 0.04045 { v / 12.92 } else { libm::pow((v + 0.055) / 1.055, 2.4) })
}

fn srgb_gamma(v: f64) -> f64 {
    signed(v, |v| if v <= 0.0031308 { v * 12.92 } else { 1.055 * libm::pow(v, 1.0 / 2.4) - 0.055 })
}

const REC_A: f64 = 1.09929682680944;
const REC_B: f64 = 0.018053968510807;

impl Space {
    fn polar(self) -> Option<usize> {
        match self {
            Space::Hsl | Space::Hwb => Some(0),
            Space::Lch | Space::Oklch => Some(2),
            _ => None,
        }
    }

    // color() と color-mix() の色空間の名前
    fn named(name: Atom, mix: bool) -> Option<Space> {
        Some(match name {
            k::SRGB => Space::Srgb,
            k::SRGB_LINEAR => Space::SrgbLinear,
            k::DISPLAY_P3 => Space::P3,
            k::A98_RGB => Space::A98,
            k::PROPHOTO_RGB => Space::ProPhoto,
            k::REC2020 => Space::Rec2020,
            k::XYZ_D50 => Space::Xyz50,
            k::XYZ | k::XYZ_D65 => Space::Xyz65,
            k::LAB if mix => Space::Lab,
            k::LCH if mix => Space::Lch,
            k::OKLAB if mix => Space::Oklab,
            k::OKLCH if mix => Space::Oklch,
            k::HSL if mix => Space::Hsl,
            k::HWB if mix => Space::Hwb,
            _ => return None,
        })
    }

    // 成分の名前（相対色で使う）
    fn channels(self) -> [Atom; 3] {
        match self {
            Space::Xyz50 | Space::Xyz65 => [k::X, k::Y, k::Z],
            Space::Lab | Space::Oklab => [k::L, k::A, k::B],
            Space::Lch | Space::Oklch => [k::L, k::C, k::H],
            Space::Hsl => [k::H, k::S, k::L],
            Space::Hwb => [k::H, k::W, k::B],
            _ => [k::R, k::G, k::B],
        }
    }

    // 各成分の 100% にあたる値
    fn full(self) -> [f64; 3] {
        match self {
            Space::Lab => [100.0, 125.0, 125.0],
            Space::Lch => [100.0, 150.0, 1.0],
            Space::Oklab => [1.0, 0.4, 0.4],
            Space::Oklch => [1.0, 0.4, 1.0],
            Space::Hsl | Space::Hwb => [1.0, 100.0, 100.0],
            _ => [1.0; 3],
        }
    }
}

fn polar(v: [f64; 3]) -> [f64; 3] {
    let h = libm::atan2(v[2], v[1]) * 180.0 / PI;
    [v[0], libm::hypot(v[1], v[2]), if h < 0.0 { h + 360.0 } else { h }]
}

fn rectangular(v: [f64; 3]) -> [f64; 3] {
    let h = v[2] * PI / 180.0;
    [v[0], v[1] * libm::cos(h), v[1] * libm::sin(h)]
}

fn hsl_srgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let (s, l) = (s / 100.0, l / 100.0);
    let a = s * l.min(1.0 - l);
    [0.0, 8.0, 4.0].map(|n| {
        let k = modulo(n + h / 30.0, 12.0);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

fn modulo(v: f64, m: f64) -> f64 {
    v - m * libm::floor(v / m)
}

// (色相, 最小, 最大)。無彩色なら色相は NaN
fn hue(c: [f64; 3]) -> (f64, f64, f64) {
    let [r, g, b] = c;
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d < 1e-6 {
        f64::NAN
    } else if max == r {
        modulo((g - b) / d, 6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, min, max)
}

impl Col {
    fn rgba(c: Color) -> Col {
        let (r, g, b, a) = c.rgba();
        Col { space: Space::Srgb, c: [r, g, b].map(|v| v as f64 / 255.0), a: a as f64 / 255.0 }
    }

    fn xyz(self) -> [f64; 3] {
        let c = self.c.map(|v| if v.is_nan() { 0.0 } else { v });
        match self.space {
            Space::Srgb => mul(&SRGB_XYZ, c.map(srgb_linear)),
            Space::SrgbLinear => mul(&SRGB_XYZ, c),
            Space::P3 => mul(&P3_XYZ, c.map(srgb_linear)),
            Space::A98 => mul(&A98_XYZ, c.map(|v| signed(v, |v| libm::pow(v, 563.0 / 256.0)))),
            Space::ProPhoto => {
                let l = c.map(|v| signed(v, |v| if v <= 16.0 / 512.0 { v / 16.0 } else { libm::pow(v, 1.8) }));
                mul(&D50_D65, mul(&PROPHOTO_XYZ50, l))
            }
            Space::Rec2020 => {
                let l = |v| signed(v, |v| if v < REC_B * 4.5 { v / 4.5 } else { libm::pow((v + REC_A - 1.0) / REC_A, 1.0 / 0.45) });
                mul(&REC2020_XYZ, c.map(l))
            }
            Space::Xyz50 => mul(&D50_D65, c),
            Space::Xyz65 => c,
            Space::Lab => {
                let (kappa, eps) = (24389.0 / 27.0, 216.0 / 24389.0);
                let y = (c[0] + 16.0) / 116.0;
                let (x, z) = (c[1] / 500.0 + y, y - c[2] / 200.0);
                let cube = |f: f64| if f * f * f > eps { f * f * f } else { (116.0 * f - 16.0) / kappa };
                let y = if c[0] > 8.0 { y * y * y } else { c[0] / kappa };
                mul(&D50_D65, [cube(x) * D50[0], y, cube(z) * D50[2]])
            }
            Space::Oklab => mul(&LMS_XYZ, mul(&OKLAB_LMS, c).map(|v| v * v * v)),
            Space::Lch => Col { space: Space::Lab, c: rectangular(c), ..self }.xyz(),
            Space::Oklch => Col { space: Space::Oklab, c: rectangular(c), ..self }.xyz(),
            Space::Hsl => Col { space: Space::Srgb, c: hsl_srgb(c), ..self }.xyz(),
            Space::Hwb => {
                let (w, b) = (c[1] / 100.0, c[2] / 100.0);
                let rgb = if w + b >= 1.0 { [w / (w + b); 3] } else { hsl_srgb([c[0], 100.0, 50.0]).map(|v| v * (1.0 - w - b) + w) };
                Col { space: Space::Srgb, c: rgb, ..self }.xyz()
            }
        }
    }

    fn to(self, space: Space) -> Col {
        if self.space == space {
            return self;
        }
        let xyz = self.xyz();
        let srgb = || mul(&XYZ_SRGB, xyz).map(srgb_gamma);
        let lab = || {
            let (kappa, eps) = (24389.0 / 27.0, 216.0 / 24389.0);
            let v = mul(&D65_D50, xyz);
            let f = [v[0] / D50[0], v[1], v[2] / D50[2]].map(|v| if v > eps { libm::cbrt(v) } else { (kappa * v + 16.0) / 116.0 });
            [116.0 * f[1] - 16.0, 500.0 * (f[0] - f[1]), 200.0 * (f[1] - f[2])]
        };
        let oklab = || mul(&LMS_OKLAB, mul(&XYZ_LMS, xyz).map(libm::cbrt));
        // 彩度がなければ、色相は決まらない
        let gray = |mut v: [f64; 3], least: f64| {
            if v[1] < least {
                v[2] = f64::NAN;
            }
            v
        };
        let c = match space {
            Space::Srgb => srgb(),
            Space::SrgbLinear => mul(&XYZ_SRGB, xyz),
            Space::P3 => mul(&XYZ_P3, xyz).map(srgb_gamma),
            Space::A98 => mul(&XYZ_A98, xyz).map(|v| signed(v, |v| libm::pow(v, 256.0 / 563.0))),
            Space::ProPhoto => mul(&XYZ50_PROPHOTO, mul(&D65_D50, xyz))
                .map(|v| signed(v, |v| if v < 1.0 / 512.0 { v * 16.0 } else { libm::pow(v, 1.0 / 1.8) })),
            Space::Rec2020 => mul(&XYZ_REC2020, xyz)
                .map(|v| signed(v, |v| if v < REC_B { v * 4.5 } else { REC_A * libm::pow(v, 0.45) - (REC_A - 1.0) })),
            Space::Xyz50 => mul(&D65_D50, xyz),
            Space::Xyz65 => xyz,
            Space::Lab => lab(),
            Space::Lch => gray(polar(lab()), 0.0015),
            Space::Oklab => oklab(),
            Space::Oklch => gray(polar(oklab()), 0.000004),
            Space::Hsl => {
                let (h, min, max) = hue(srgb());
                let l = (max + min) / 2.0;
                let s = if h.is_nan() || l <= 0.0 || l >= 1.0 { 0.0 } else { (max - l) / l.min(1.0 - l) };
                [h, s * 100.0, l * 100.0]
            }
            Space::Hwb => {
                let (h, min, max) = hue(srgb());
                [h, min * 100.0, (1.0 - max) * 100.0]
            }
        };
        Col { space, c, a: self.a }
    }

    fn color(self) -> Color {
        let byte = |v: f64| if v.is_nan() { 0 } else { libm::round(v.clamp(0.0, 1.0) * 255.0) as u8 };
        let [r, g, b] = self.to(Space::Srgb).c.map(byte);
        Color::from_rgba(r, g, b, byte(self.a))
    }
}

/// 色の混ぜ方（グラデーションと color-mix() の `in <色空間> [<向き> hue]?`）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Interpolation {
    space: Space,
    way: Atom,
}

impl Interpolation {
    pub(crate) const OKLAB: Interpolation = Interpolation { space: Space::Oklab, way: k::SHORTER };

    /// a と b を t（0〜1）の割合で混ぜる
    pub fn mix(self, a: Color, b: Color, t: f32) -> Color {
        blend(Col::rgba(a).to(self.space), Col::rgba(b).to(self.space), t as f64, self.way, 1.0).color()
    }

    /// 色相を持つ色空間か
    pub fn polar(self) -> bool {
        matches!(self.space, Space::Lch | Space::Oklch | Space::Hsl | Space::Hwb)
    }

    pub(crate) fn text(self) -> String {
        let space = match self.space {
            Space::Srgb => "srgb",
            Space::SrgbLinear => "srgb-linear",
            Space::P3 => "display-p3",
            Space::A98 => "a98-rgb",
            Space::ProPhoto => "prophoto-rgb",
            Space::Rec2020 => "rec2020",
            Space::Xyz50 => "xyz-d50",
            Space::Xyz65 => "xyz-d65",
            Space::Lab => "lab",
            Space::Lch => "lch",
            Space::Oklab => "oklab",
            Space::Oklch => "oklch",
            Space::Hsl => "hsl",
            Space::Hwb => "hwb",
        };
        let way = match self.way {
            k::LONGER => " longer hue",
            k::INCREASING => " increasing hue",
            k::DECREASING => " decreasing hue",
            _ => "",
        };
        format!("in {space}{way}")
    }
}

pub(crate) struct Reader<'a> {
    pub src: &'a str,
    pub tk: &'a Tokens,
    /// currentcolor の色。None なら、まだ決まっていない
    pub current: Option<Color>,
    /// まだ決まっていない currentcolor を使った
    pub deferred: bool,
}

pub(crate) fn is_function(name: Atom) -> bool {
    matches!(name, k::LAB | k::LCH | k::OKLAB | k::OKLCH | k::COLOR | k::COLOR_MIX)
}

/// i のトークンが、rgb() hsl() hwb() 以外の色の関数か、相対色か
pub(crate) fn is_modern(src: &str, tk: &Tokens, i: usize) -> bool {
    let t = &tk.toks[i];
    if t.kind != Tk::Function {
        return false;
    }
    let first = skip_ws(&tk.toks, i + 1, tk.toks.len());
    let from = tk.toks.get(first).is_some_and(|t| t.kind == Tk::Ident && lower_atom(tk.text(src, t)) == k::FROM);
    from || is_function(lower_atom(tk.text(src, t)))
}

impl Reader<'_> {
    /// i の位置にある関数（相対色、または `is_function`）を色にする
    pub fn function(&mut self, i: usize, hi: usize) -> Option<Color> {
        self.read(i, hi, 0).map(Col::color)
    }

    fn atom(&self, i: usize, hi: usize) -> Atom {
        match self.tk.toks.get(i).filter(|_| i < hi) {
            Some(t) if matches!(t.kind, Tk::Ident | Tk::Function) => lower_atom(self.tk.text(self.src, t)),
            _ => Atom::EMPTY,
        }
    }

    fn col(&mut self, i: usize, hi: usize, depth: u32) -> Option<Col> {
        let t = self.tk.toks.get(i).filter(|_| i < hi)?;
        let end = next(&self.tk.toks, i, hi);
        if t.kind == Tk::Function {
            if is_modern(self.src, self.tk, i) {
                return self.read(i, hi, depth + 1);
            }
        }
        match value::resolve_color(self.src, self.tk, i, end, self.current)? {
            ColorValue::Rgba(c) => Some(Col::rgba(c)),
            ColorValue::Current | ColorValue::Deferred => {
                self.deferred |= self.current.is_none();
                Some(Col::rgba(self.current.unwrap_or(Color::BLACK)))
            }
        }
    }

    fn read(&mut self, i: usize, hi: usize, depth: u32) -> Option<Col> {
        if depth > 8 {
            return None;
        }
        let name = self.atom(i, hi);
        let toks = &self.tk.toks;
        let close = (toks[i].c as usize).min(hi);
        if name == k::COLOR_MIX {
            return self.mix(i + 1, close, depth);
        }
        let mut at = skip_ws(toks, i + 1, close);
        let mut base = None;
        if self.atom(at, close) == k::FROM {
            at = skip_ws(toks, at + 1, close);
            base = Some(self.col(at, close, depth)?);
            at = skip_ws(toks, next(toks, at, close), close);
        }
        let space = match name {
            k::RGB | k::RGBA => Space::Srgb,
            k::HSL | k::HSLA => Space::Hsl,
            k::HWB => Space::Hwb,
            k::LAB => Space::Lab,
            k::LCH => Space::Lch,
            k::OKLAB => Space::Oklab,
            k::OKLCH => Space::Oklch,
            k::COLOR => {
                let s = Space::named(self.atom(at, close), false)?;
                at = skip_ws(toks, at + 1, close);
                s
            }
            _ => return None,
        };
        // rgb() の成分は 0〜255
        let unit = if matches!(name, k::RGB | k::RGBA) { 255.0 } else { 1.0 };
        let base = base.map(|b| b.to(space));
        let names = space.channels();
        let known = |n: Atom| {
            let b = base?;
            let v = match names.iter().position(|&c| c == n) {
                Some(i) => b.c[i] * unit,
                None if n == k::ALPHA => b.a,
                None => return None,
            };
            Some(if v.is_nan() { 0.0 } else { v })
        };
        let math = Math { src: self.src, tk: self.tk, units: &Units::DEFAULT, names: &known };
        let mut c = [0.0; 3];
        let full = space.full();
        for (n, slot) in c.iter_mut().enumerate() {
            let end = if at < close { next(toks, at, close) } else { return None };
            *slot = if self.atom(at, close) == k::NONE {
                f64::NAN
            } else {
                let v = math.value(at, end, 0)?;
                match v.ty {
                    Type::Deg if space.polar() == Some(n) => v.v,
                    Type::Num => v.v / unit,
                    Type::Pct if space.polar() != Some(n) => v.v / 100.0 * full[n],
                    _ => return None,
                }
            };
            at = skip_ws(toks, end, close);
        }
        let mut a = base.map_or(1.0, |b| b.a);
        if at < close && toks[at].is_delim(b'/') {
            at = skip_ws(toks, at + 1, close);
            let end = if at < close { next(toks, at, close) } else { return None };
            a = if self.atom(at, close) == k::NONE {
                f64::NAN
            } else {
                let v = math.value(at, end, 0)?;
                match v.ty {
                    Type::Num => v.v,
                    Type::Pct => v.v / 100.0,
                    _ => return None,
                }
                .clamp(0.0, 1.0)
            };
            at = skip_ws(toks, end, close);
        }
        if at < close {
            return None;
        }
        // 明るさは範囲に収め、彩度は負にしない
        match space {
            Space::Lab | Space::Lch | Space::Oklab | Space::Oklch => {
                c[0] = if c[0].is_nan() { c[0] } else { c[0].clamp(0.0, full[0]) };
                if space.polar().is_some() && c[1] < 0.0 {
                    c[1] = 0.0;
                }
            }
            _ => {}
        }
        Some(Col { space, c, a })
    }

    /// i の位置の in から。混ぜ方と、その次の位置
    pub fn interpolation(&self, i: usize, hi: usize) -> Option<(Interpolation, usize)> {
        let toks = &self.tk.toks;
        let mut at = skip_ws(toks, i + 1, hi);
        let space = Space::named(self.atom(at, hi), true)?;
        at = skip_ws(toks, at + 1, hi);
        let mut way = self.atom(at, hi);
        if matches!(way, k::SHORTER | k::LONGER | k::INCREASING | k::DECREASING) {
            space.polar()?;
            at = skip_ws(toks, at + 1, hi);
            if self.atom(at, hi) != k::HUE {
                return None;
            }
            at = skip_ws(toks, at + 1, hi);
        } else {
            way = k::SHORTER;
        }
        Some((Interpolation { space, way }, at))
    }

    // color-mix(in <色空間> [<色相の向き> hue]?, <色> <割合>?, <色> <割合>?)
    fn mix(&mut self, lo: usize, hi: usize, depth: u32) -> Option<Col> {
        let toks = &self.tk.toks;
        let mut at = skip_ws(toks, lo, hi);
        let mut how = Interpolation::OKLAB;
        if self.atom(at, hi) == k::IN {
            (how, at) = self.interpolation(at, hi)?;
            if at >= hi || toks[at].kind != Tk::Comma {
                return None;
            }
            at += 1;
        }
        let mut sides = [(None, None); 2];
        for (n, side) in sides.iter_mut().enumerate() {
            at = skip_ws(toks, at, hi);
            while at < hi && toks[at].kind != Tk::Comma {
                let end = next(toks, at, hi);
                let names = |_| None;
                let pct = Math { src: self.src, tk: self.tk, units: &Units::DEFAULT, names: &names }.value(at, end, 0);
                match pct {
                    Some(p) if p.ty == Type::Pct && side.1.is_none() && (0.0..=100.0).contains(&p.v) => side.1 = Some(p.v / 100.0),
                    Some(_) => return None,
                    None if side.0.is_none() => side.0 = Some(self.col(at, hi, depth)?),
                    None => return None,
                }
                at = skip_ws(toks, end, hi);
            }
            if n == 0 {
                if at >= hi {
                    return None;
                }
                at += 1;
            }
        }
        if at < hi {
            return None;
        }
        let (a, b) = (sides[0].0?.to(how.space), sides[1].0?.to(how.space));
        let (p, q) = match (sides[0].1, sides[1].1) {
            (None, None) => (0.5, 0.5),
            (Some(p), None) => (p, 1.0 - p),
            (None, Some(q)) => (1.0 - q, q),
            (Some(p), Some(q)) => (p, q),
        };
        let sum: f64 = p + q;
        if sum <= 0.0 {
            return None;
        }
        Some(blend(a, b, q / sum, how.way, sum.min(1.0)))
    }
}

// a と b を t（0〜1）の割合で混ぜる。alpha は最後に掛ける不透明度
fn blend(mut a: Col, mut b: Col, t: f64, way: Atom, alpha: f64) -> Col {
    // 片方にしかない成分は、ある方の値を使う
    for i in 0..3 {
        if a.c[i].is_nan() {
            a.c[i] = b.c[i];
        } else if b.c[i].is_nan() {
            b.c[i] = a.c[i];
        }
    }
    if a.a.is_nan() {
        a.a = b.a;
    } else if b.a.is_nan() {
        b.a = a.a;
    }
    let hue = a.space.polar();
    if let Some(h) = hue {
        let (x, y) = (modulo(a.c[h], 360.0), modulo(b.c[h], 360.0));
        let d = y - x;
        let turn = match way {
            k::LONGER if d > 0.0 && d < 180.0 => -360.0,
            k::LONGER if d > -180.0 && d <= 0.0 => 360.0,
            k::INCREASING if d < 0.0 => 360.0,
            k::DECREASING if d > 0.0 => -360.0,
            k::SHORTER if d > 180.0 => -360.0,
            k::SHORTER if d < -180.0 => 360.0,
            _ => 0.0,
        };
        (a.c[h], b.c[h]) = (x, y + turn);
    }
    let sum = a.a * (1.0 - t) + b.a * t;
    let mut c = [0.0; 3];
    for i in 0..3 {
        c[i] = if hue == Some(i) {
            modulo(a.c[i] * (1.0 - t) + b.c[i] * t, 360.0)
        } else if sum > 0.0 {
            (a.c[i] * a.a * (1.0 - t) + b.c[i] * b.a * t) / sum
        } else {
            a.c[i] * (1.0 - t) + b.c[i] * t
        };
    }
    Col { space: a.space, c, a: sum * alpha }
}
