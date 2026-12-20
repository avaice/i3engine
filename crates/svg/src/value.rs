//! 属性の値を読む: 数、長さ、色、変換、viewBox

use tiny_skia::Transform;

pub struct Scanner<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}

const POW10: [f32; 11] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10];

impl<'a> Scanner<'a> {
    pub fn new(text: &'a str) -> Scanner<'a> {
        Scanner { bytes: text.as_bytes(), pos: 0 }
    }

    pub fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    pub fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0C)) {
            self.pos += 1;
        }
    }

    /// 空白と、あればコンマ 1 つ
    pub fn skip_separator(&mut self) {
        self.skip_space();
        if self.peek() == Some(b',') {
            self.pos += 1;
            self.skip_space();
        }
    }

    pub fn eat(&mut self, byte: u8) -> bool {
        let hit = self.peek() == Some(byte);
        self.pos += hit as usize;
        hit
    }

    /// 英字とハイフンの並び
    pub fn ident(&mut self) -> &'a str {
        let start = self.pos;
        while matches!(self.peek(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_' | b'%')) {
            self.pos += 1;
        }
        core::str::from_utf8(&self.bytes[start..self.pos]).unwrap_or("")
    }

    /// 数。読めなければ位置を動かさない
    pub fn number(&mut self) -> Option<f32> {
        let start = self.pos;
        let mut pos = self.pos;
        let bytes = self.bytes;
        let negative = match bytes.get(pos) {
            Some(b'-') => {
                pos += 1;
                true
            }
            Some(b'+') => {
                pos += 1;
                false
            }
            _ => false,
        };
        // 有効数字 9 桁までを整数で持ち、残りは指数に回す
        let (mut mantissa, mut exponent, mut digits) = (0u32, 0i32, 0u32);
        let mut any = false;
        while let Some(digit @ b'0'..=b'9') = bytes.get(pos) {
            any = true;
            if digits < 9 {
                mantissa = mantissa * 10 + (digit - b'0') as u32;
                digits += (mantissa != 0) as u32;
            } else {
                exponent = exponent.saturating_add(1);
            }
            pos += 1;
        }
        if bytes.get(pos) == Some(&b'.') && (any || matches!(bytes.get(pos + 1), Some(b'0'..=b'9'))) {
            pos += 1;
            while let Some(digit @ b'0'..=b'9') = bytes.get(pos) {
                any = true;
                if digits < 9 {
                    mantissa = mantissa * 10 + (digit - b'0') as u32;
                    digits += (mantissa != 0) as u32;
                    exponent = exponent.saturating_sub(1);
                }
                pos += 1;
            }
        }
        if !any {
            self.pos = start;
            return None;
        }
        // 指数。1em の e を指数と読まないように、数字が続くときだけ
        if let Some(b'e' | b'E') = bytes.get(pos) {
            let mut at = pos + 1;
            let exp_negative = match bytes.get(at) {
                Some(b'-') => {
                    at += 1;
                    true
                }
                Some(b'+') => {
                    at += 1;
                    false
                }
                _ => false,
            };
            if let Some(b'0'..=b'9') = bytes.get(at) {
                let mut value = 0i32;
                while let Some(digit @ b'0'..=b'9') = bytes.get(at) {
                    value = (value * 10 + (digit - b'0') as i32).min(10_000);
                    at += 1;
                }
                exponent = exponent.saturating_add(if exp_negative { -value } else { value });
                pos = at;
            }
        }
        self.pos = pos;
        let mut value = mantissa as f32;
        let mut exponent = exponent.clamp(-60, 60);
        while exponent > 0 {
            let step = exponent.min(10);
            value *= POW10[step as usize];
            exponent -= step;
        }
        while exponent < 0 {
            let step = (-exponent).min(10);
            value /= POW10[step as usize];
            exponent += step;
        }
        Some(if negative { -value } else { value })
    }

    /// 区切りを飛ばしてから数
    pub fn next_number(&mut self) -> Option<f32> {
        self.skip_separator();
        self.number()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unit {
    Px,
    Percent,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Length {
    pub value: f32, // Px なら px、Percent なら %
    pub unit: Unit,
}

impl Length {
    pub const ZERO: Length = Length { value: 0.0, unit: Unit::Px };

    pub const fn px(value: f32) -> Length {
        Length { value, unit: Unit::Px }
    }

    pub const fn percent(value: f32) -> Length {
        Length { value, unit: Unit::Percent }
    }

    /// % は base に対する割合
    pub fn resolve(self, base: f32) -> f32 {
        match self.unit {
            Unit::Px => self.value,
            Unit::Percent => self.value * base / 100.0,
        }
    }
}

const EM: f32 = 16.0; // 字の大きさは固定

pub fn scan_length(scanner: &mut Scanner) -> Option<Length> {
    let value = scanner.number()?;
    let start = scanner.pos;
    let unit = scanner.ident();
    let scale = match unit {
        "" | "px" => 1.0,
        "%" => return Some(Length::percent(value)),
        "em" | "rem" => EM,
        "ex" | "ch" => EM / 2.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "Q" => 96.0 / 101.6,
        _ => {
            scanner.pos = start;
            1.0
        }
    };
    Some(Length::px(value * scale))
}

pub fn length(text: &str) -> Option<Length> {
    let mut scanner = Scanner::new(text);
    scanner.skip_space();
    let length = scan_length(&mut scanner)?;
    scanner.skip_space();
    scanner.at_end().then_some(length)
}

/// 数だけ、または % （0〜1 にする）。不透明度と stop の offset
pub fn ratio(text: &str) -> Option<f32> {
    let mut scanner = Scanner::new(text);
    scanner.skip_space();
    let value = scanner.number()?;
    let value = if scanner.eat(b'%') { value / 100.0 } else { value };
    scanner.skip_space();
    (scanner.at_end() && !value.is_nan()).then_some(value.clamp(0.0, 1.0))
}

pub fn number(text: &str) -> Option<f32> {
    let mut scanner = Scanner::new(text);
    scanner.skip_space();
    let value = scanner.number()?;
    scanner.skip_space();
    scanner.at_end().then_some(value)
}

/// 数の並び（points、viewBox）
pub fn numbers(text: &str, out: &mut [f32]) -> usize {
    let mut scanner = Scanner::new(text);
    let mut count = 0;
    while count < out.len() {
        let Some(value) = scanner.next_number() else { break };
        out[count] = value;
        count += 1;
    }
    count
}

pub fn view_box(text: &str) -> Option<[f32; 4]> {
    let mut values = [0.0; 4];
    (numbers(text, &mut values) == 4 && values.iter().all(|v| v.is_finite())).then_some(values)
}

/// preserveAspectRatio
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aspect {
    pub align: Option<(f32, f32)>, // 余りを左・上に置く割合。None は縦横を別々に伸ばす
    pub slice: bool,
}

impl Default for Aspect {
    fn default() -> Aspect {
        Aspect { align: Some((0.5, 0.5)), slice: false }
    }
}

pub fn aspect(text: &str) -> Aspect {
    let mut out = Aspect::default();
    for word in text.split_ascii_whitespace() {
        match word {
            "none" => out.align = None,
            "slice" => out.slice = true,
            "meet" => out.slice = false,
            _ if word.len() == 8 && word.is_ascii() => {
                let part = |name: &str| match &name[1..] {
                    "Min" => Some(0.0),
                    "Mid" => Some(0.5),
                    "Max" => Some(1.0),
                    _ => None,
                };
                if let (Some(x), Some(y)) = (part(&word[..4]), part(&word[4..])) {
                    out.align = Some((x, y));
                }
            }
            _ => {}
        }
    }
    out
}

/// viewBox を幅 width・高さ height の枠に合わせる変換
pub fn fit(view_box: [f32; 4], aspect: Aspect, width: f32, height: f32) -> Option<Transform> {
    let [x, y, w, h] = view_box;
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let (sx, sy) = (width / w, height / h);
    let ts = match aspect.align {
        None => Transform::from_row(sx, 0.0, 0.0, sy, -x * sx, -y * sy),
        Some((ax, ay)) => {
            let scale = if aspect.slice { sx.max(sy) } else { sx.min(sy) };
            let tx = -x * scale + (width - w * scale) * ax;
            let ty = -y * scale + (height - h * scale) * ay;
            Transform::from_row(scale, 0.0, 0.0, scale, tx, ty)
        }
    };
    ts.is_finite().then_some(ts)
}

/// transform 属性（SVG の書き方: 単位なし）。読めなければ None
pub fn transform(text: &str) -> Option<Transform> {
    let mut scanner = Scanner::new(text);
    let mut ts = Transform::identity();
    loop {
        scanner.skip_separator();
        if scanner.at_end() {
            break;
        }
        let name = scanner.ident();
        scanner.skip_space();
        if name.is_empty() || !scanner.eat(b'(') {
            return None;
        }
        let mut args = [0.0f32; 6];
        let mut count = 0;
        scanner.skip_space();
        // 引数の区切りは空白かコンマ 1 つ。コンマのあとには数が続く
        if !scanner.eat(b')') {
            loop {
                let value = scanner.number()?;
                if count == 6 || !scanner.ident().is_empty() {
                    return None;
                }
                args[count] = value;
                count += 1;
                scanner.skip_space();
                if scanner.eat(b',') {
                    scanner.skip_space();
                } else if scanner.eat(b')') {
                    break;
                }
            }
        }
        let [a, b, c, d, e, f] = args;
        let step = match (name, count) {
            ("matrix", 6) => Transform::from_row(a, b, c, d, e, f),
            ("translate", 1 | 2) => Transform::from_translate(a, b),
            ("scale", 1) => Transform::from_scale(a, a),
            ("scale", 2) => Transform::from_scale(a, b),
            ("rotate", 1) => rotate(a),
            ("rotate", 3) => Transform::from_translate(b, c).pre_concat(rotate(a)).pre_translate(-b, -c),
            ("skewX", 1) => Transform::from_row(1.0, 0.0, tan(a), 1.0, 0.0, 0.0),
            ("skewY", 1) => Transform::from_row(1.0, tan(a), 0.0, 1.0, 0.0, 0.0),
            _ => return None,
        };
        ts = ts.pre_concat(step);
    }
    ts.is_finite().then_some(ts)
}

/// 単位つきの数の単位。長さは px に直す倍率
fn length_unit(unit: &str) -> Option<f32> {
    Some(match unit {
        "px" => 1.0,
        "em" | "rem" => EM,
        "ex" | "ch" => EM / 2.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "Q" => 96.0 / 101.6,
        _ => return None,
    })
}

/// CSS の transform プロパティ（単位つき、引数はコンマ区切り）。% は width / height に対して解く。読めなければ None
pub fn css_transform(text: &str, width: f32, height: f32) -> Option<Transform> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") {
        return Some(Transform::identity());
    }
    let mut scanner = Scanner::new(text);
    let mut ts = Transform::identity();
    loop {
        scanner.skip_space();
        if scanner.at_end() {
            break;
        }
        let name = scanner.ident();
        if name.is_empty() || !scanner.eat(b'(') {
            return None;
        }
        let mut args = [(0.0f32, ""); 6];
        let mut count = 0;
        scanner.skip_space();
        if !scanner.eat(b')') {
            loop {
                scanner.skip_space();
                let value = scanner.number()?;
                let unit = scanner.ident();
                if count == 6 {
                    return None;
                }
                args[count] = (value, unit);
                count += 1;
                scanner.skip_space();
                if scanner.eat(b',') {
                    continue;
                }
                if scanner.eat(b')') {
                    break;
                }
                return None;
            }
        }
        let args = &args[..count];
        let number = |i: usize| (args[i].1.is_empty()).then_some(args[i].0);
        // 0 だけは単位を省ける
        let angle = |i: usize| {
            let (v, unit) = args[i];
            Some(match unit {
                "deg" => v,
                "rad" => v * (180.0 / core::f32::consts::PI),
                "turn" => v * 360.0,
                "grad" => v * 0.9,
                "" if v == 0.0 => 0.0,
                _ => return None,
            })
        };
        let lp = |i: usize, base: f32| {
            let (v, unit) = args[i];
            match unit {
                "%" => Some(v * base / 100.0),
                "" if v == 0.0 => Some(0.0),
                _ => length_unit(unit).map(|scale| v * scale),
            }
        };
        let lower = name.to_ascii_lowercase();
        let step = match (lower.as_str(), count) {
            ("matrix", 6) => Transform::from_row(number(0)?, number(1)?, number(2)?, number(3)?, number(4)?, number(5)?),
            ("translate", 1) => Transform::from_translate(lp(0, width)?, 0.0),
            ("translate", 2) => Transform::from_translate(lp(0, width)?, lp(1, height)?),
            ("translatex", 1) => Transform::from_translate(lp(0, width)?, 0.0),
            ("translatey", 1) => Transform::from_translate(0.0, lp(0, height)?),
            ("scale", 1) => Transform::from_scale(number(0)?, number(0)?),
            ("scale", 2) => Transform::from_scale(number(0)?, number(1)?),
            ("scalex", 1) => Transform::from_scale(number(0)?, 1.0),
            ("scaley", 1) => Transform::from_scale(1.0, number(0)?),
            ("rotate" | "rotatez", 1) => rotate(angle(0)?),
            ("skew", 1) => Transform::from_row(1.0, 0.0, tan(angle(0)?), 1.0, 0.0, 0.0),
            ("skew", 2) => Transform::from_row(1.0, tan(angle(1)?), tan(angle(0)?), 1.0, 0.0, 0.0),
            ("skewx", 1) => Transform::from_row(1.0, 0.0, tan(angle(0)?), 1.0, 0.0, 0.0),
            ("skewy", 1) => Transform::from_row(1.0, tan(angle(0)?), 0.0, 1.0, 0.0, 0.0),
            _ => return None,
        };
        ts = ts.pre_concat(step);
    }
    ts.is_finite().then_some(ts)
}

fn angle_of(value: f32, unit: &str) -> Option<f32> {
    Some(match unit {
        "deg" => value,
        "rad" => value * (180.0 / core::f32::consts::PI),
        "turn" => value * 360.0,
        "grad" => value * 0.9,
        "" if value == 0.0 => 0.0,
        _ => return None,
    })
}

/// 単位つきの数（空白区切りの 1 語）
fn dimension(word: &str) -> Option<(f32, &str)> {
    let mut scanner = Scanner::new(word);
    let value = scanner.number()?;
    let unit = scanner.ident();
    scanner.at_end().then_some((value, unit))
}

/// translate プロパティ: none | x [y [z]]。% は width / height に対して解く
pub fn translate_property(text: &str, width: f32, height: f32) -> Option<Transform> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") {
        return Some(Transform::identity());
    }
    let mut parts = [0.0f32; 3];
    let mut count = 0;
    for word in text.split_ascii_whitespace() {
        let (value, unit) = dimension(word)?;
        if count == 3 {
            return None;
        }
        parts[count] = match unit {
            "%" if count < 2 => value * if count == 0 { width } else { height } / 100.0,
            "" if value == 0.0 => 0.0,
            _ => value * length_unit(unit)?,
        };
        count += 1;
    }
    (count > 0).then_some(Transform::from_translate(parts[0], parts[1]))
}

/// rotate プロパティ: none | 角度 | z 角度（z 軸まわりだけ）
pub fn rotate_property(text: &str) -> Option<Transform> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") {
        return Some(Transform::identity());
    }
    let mut words = text.split_ascii_whitespace();
    let mut first = words.next()?;
    let mut last = words.next();
    if last.is_some() {
        // 軸は前でも後ろでもよい
        if first.eq_ignore_ascii_case("z") {
            first = last?;
            last = None;
        } else if last?.eq_ignore_ascii_case("z") {
            last = None;
        } else {
            return None;
        }
    }
    if last.is_some() || words.next().is_some() {
        return None;
    }
    let (value, unit) = dimension(first)?;
    Some(rotate(angle_of(value, unit)?))
}

/// scale プロパティ: none | 数か % を 1〜3 個
pub fn scale_property(text: &str) -> Option<Transform> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") {
        return Some(Transform::identity());
    }
    let mut parts = [1.0f32; 3];
    let mut count = 0;
    for word in text.split_ascii_whitespace() {
        let (value, unit) = dimension(word)?;
        if count == 3 {
            return None;
        }
        parts[count] = match unit {
            "" => value,
            "%" => value / 100.0,
            _ => return None,
        };
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let y = if count == 1 { parts[0] } else { parts[1] };
    Some(Transform::from_scale(parts[0], y))
}

/// transform-origin の x と y。キーワードは割合にする。z は読み捨てる
pub fn origin(text: &str) -> Option<[Length; 2]> {
    #[derive(Clone, Copy, PartialEq)]
    enum Part {
        Horizontal(Length),
        Vertical(Length),
        Center,
        Offset(Length),
    }
    let mut parts = [Part::Center; 3];
    let mut count = 0;
    for word in text.split_ascii_whitespace() {
        if count == 3 {
            return None;
        }
        parts[count] = match word.to_ascii_lowercase().as_str() {
            "left" => Part::Horizontal(Length::percent(0.0)),
            "right" => Part::Horizontal(Length::percent(100.0)),
            "top" => Part::Vertical(Length::percent(0.0)),
            "bottom" => Part::Vertical(Length::percent(100.0)),
            "center" => Part::Center,
            _ => {
                let length = length(word)?;
                Part::Offset(length)
            }
        };
        count += 1;
    }
    if count == 0 || (count == 3 && !matches!(parts[2], Part::Offset(_))) {
        return None;
    }
    let half = Length::percent(50.0);
    let (x, y) = match (parts[0], count) {
        (Part::Vertical(y), 1) => (half, y),
        (Part::Horizontal(x) | Part::Offset(x), 1) => (x, half),
        (Part::Center, 1) => (half, half),
        (first, _) => {
            let second = parts[1];
            match (first, second) {
                // キーワードどうしなら順序は自由
                (Part::Vertical(y), Part::Horizontal(x)) => (x, y),
                (Part::Vertical(y), Part::Center) => (half, y),
                (Part::Center, Part::Horizontal(x)) => (x, half),
                (Part::Vertical(_), _) | (_, Part::Horizontal(_)) => return None,
                (a, b) => {
                    let x = match a {
                        Part::Horizontal(l) | Part::Offset(l) => l,
                        _ => half,
                    };
                    let y = match b {
                        Part::Vertical(l) | Part::Offset(l) => l,
                        _ => half,
                    };
                    (x, y)
                }
            }
        }
    };
    Some([x, y])
}

fn rotate(degrees: f32) -> Transform {
    let radians = degrees * (core::f32::consts::PI / 180.0);
    let (sin, cos) = (libm::sinf(radians), libm::cosf(radians));
    Transform::from_row(cos, sin, -sin, cos, 0.0, 0.0)
}

fn tan(degrees: f32) -> f32 {
    libm::tanf(degrees * (core::f32::consts::PI / 180.0))
}

/// 色。r, g, b, a
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const BLACK: Rgba = Rgba(0, 0, 0, 255);

    pub fn from_argb(argb: u32) -> Rgba {
        Rgba((argb >> 16) as u8, (argb >> 8) as u8, argb as u8, (argb >> 24) as u8)
    }
}

fn to_u8(value: f32) -> u8 {
    (value + 0.5).clamp(0.0, 255.0) as u8
}

pub fn color(text: &str) -> Option<Rgba> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let digit = |at: usize| (hex.as_bytes()[at] as char).to_digit(16).map(|v| v as u8);
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            3 | 4 => {
                let alpha = if hex.len() == 4 { digit(3)? * 17 } else { 255 };
                Some(Rgba(digit(0)? * 17, digit(1)? * 17, digit(2)? * 17, alpha))
            }
            6 | 8 => {
                let pair = |at: usize| Some(digit(at)? * 16 + digit(at + 1)?);
                let alpha = if hex.len() == 8 { pair(6)? } else { 255 };
                Some(Rgba(pair(0)?, pair(2)?, pair(4)?, alpha))
            }
            _ => None,
        };
    }
    if let Some(open) = text.find('(') {
        let name = text[..open].trim_end();
        let mut scanner = Scanner::new(&text[open + 1..]);
        // 引数は 3 つか 4 つ。値と % かどうか
        let mut args = [(0.0f32, false); 4];
        let mut count = 0;
        loop {
            scanner.skip_separator();
            if scanner.eat(b'/') {
                continue;
            }
            if scanner.eat(b')') || scanner.at_end() {
                break;
            }
            let value = scanner.number()?;
            let unit = scanner.ident();
            if count == 4 || !matches!(unit, "" | "%" | "deg") {
                return None;
            }
            args[count] = (value, unit == "%");
            count += 1;
        }
        if count < 3 {
            return None;
        }
        let alpha = match args[3] {
            _ if count == 3 => 255,
            (value, true) => to_u8(value * 2.55),
            (value, false) => to_u8(value * 255.0),
        };
        let channel = |(value, percent): (f32, bool)| to_u8(if percent { value * 2.55 } else { value });
        if name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba") {
            return Some(Rgba(channel(args[0]), channel(args[1]), channel(args[2]), alpha));
        }
        if name.eq_ignore_ascii_case("hsl") || name.eq_ignore_ascii_case("hsla") {
            let (r, g, b) = hsl(args[0].0, args[1].0 / 100.0, args[2].0 / 100.0);
            return Some(Rgba(to_u8(r * 255.0), to_u8(g * 255.0), to_u8(b * 255.0), alpha));
        }
        return None;
    }
    if text.eq_ignore_ascii_case("transparent") {
        return Some(Rgba(0, 0, 0, 0));
    }
    let index = NAMES.binary_search_by(|(name, _)| compare_ignore_case(name, text)).ok()?;
    let rgb = NAMES[index].1;
    Some(Rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255))
}

fn compare_ignore_case(name: &str, text: &str) -> core::cmp::Ordering {
    name.bytes().cmp(text.bytes().map(|byte| byte.to_ascii_lowercase()))
}

fn hsl(hue: f32, saturation: f32, lightness: f32) -> (f32, f32, f32) {
    if !hue.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let hue = hue - 360.0 * libm::floorf(hue / 360.0);
    let (saturation, lightness) = (saturation.clamp(0.0, 1.0), lightness.clamp(0.0, 1.0));
    let amount = saturation * lightness.min(1.0 - lightness);
    let channel = |n: f32| {
        let k = libm::fmodf(n + hue / 30.0, 12.0);
        lightness - amount * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    (channel(0.0), channel(8.0), channel(4.0))
}

// CSS の色の名前（名前の順）
const NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sorted() {
        assert!(NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}

/// base64（空白は読み飛ばす）。壊れていれば None
pub fn base64(text: &str) -> Option<alloc::vec::Vec<u8>> {
    let mut out = alloc::vec::Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in text.bytes() {
        let v = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}
