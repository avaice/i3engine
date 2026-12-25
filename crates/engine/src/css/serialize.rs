// 計算済みスタイルの値を、CSS の書き方の文字列にする（getComputedStyle）

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::cascade::{Style, Styles};
use super::motion::{INFINITE, NO_NAME};
use super::props::{Flow, property_code, sided};
use super::props_gen::{PROPS, Prop};
use super::sheet::StyleSheets;
use super::style::*;
use super::value::{CalcOp, Color, Len};

/// 小数 6 桁までの数。-0 は 0
pub fn number(v: f64) -> String {
    let a = if v < 0.0 { -v } else { v };
    let n = (a * 1_000_000.0 + 0.5) as u64;
    let sign = if v < 0.0 && n > 0 { "-" } else { "" };
    let (int, frac) = (n / 1_000_000, n % 1_000_000);
    if frac == 0 {
        return format!("{sign}{int}");
    }
    let frac = format!("{frac:06}");
    format!("{sign}{int}.{}", frac.trim_end_matches('0'))
}

fn fixed(v: i32) -> String {
    number(v as f64 / 65536.0)
}

/// 1/64 px の長さ
pub fn px(v: i32) -> String {
    format!("{}px", number(v as f64 / 64.0))
}

fn pct(v: i32) -> String {
    // 1% = 65536。16.16 の丸めが出ないように、小数 4 桁にそろえる
    let v = v as f64 / 65536.0;
    let r = (v * 10000.0 + if v < 0.0 { -0.5 } else { 0.5 }) as i64 as f64 / 10000.0;
    format!("{}%", number(r))
}

pub fn color(c: Color) -> String {
    let (r, g, b, a) = c.rgba();
    if a == 255 {
        return format!("rgb({r}, {g}, {b})");
    }
    // 2 桁で同じ値に戻るなら 2 桁、戻らなければ 3 桁
    let a = a as u32;
    let two = (a * 100 + 127) / 255;
    let alpha = if (two * 255 + 50) / 100 == a { two as f64 / 100.0 } else { ((a * 1000 + 127) / 255) as f64 / 1000.0 };
    format!("rgba({r}, {g}, {b}, {})", number(alpha))
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

// 16.16 の丸めが出ないように、小数 4 桁にそろえる
fn short(v: i32) -> String {
    number(libm::round(v as f64 / 65536.0 * 10000.0) / 10000.0)
}

fn seconds(v: i32) -> String {
    format!("{}s", number(libm::round(super::motion::ms(v) * 1000.0) / 1e6))
}

pub(super) fn join<T>(items: &[T], sep: &str, f: impl FnMut(&T) -> String) -> String {
    items.iter().map(f).collect::<Vec<_>>().join(sep)
}

// 上・右・下・左の 4 つを、省ける分を省いて書く
fn shortest(v: &[String; 4]) -> String {
    let n = if v[3] != v[1] {
        4
    } else if v[2] != v[0] {
        3
    } else if v[1] != v[0] {
        2
    } else {
        1
    };
    v[..n].join(" ")
}

fn area(a: BoxArea) -> String {
    match a {
        BoxArea::BorderBox => "border-box",
        BoxArea::PaddingBox => "padding-box",
        BoxArea::ContentBox => "content-box",
        BoxArea::Text => "text",
    }
    .into()
}

impl Styles {
    /// 長さ。割合と calc() はそのまま
    /// font-family の書き方
    pub fn font_family_text(&self, id: u32) -> String {
        let list = self.font_family(id);
        if list.is_empty() {
            return "serif".into();
        }
        join(list, ", ", |f| match *f {
            Family::Named(n) => {
                let name = self.string(n);
                let plain = !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
                if plain { name.into() } else { quote(name) }
            }
            Family::Serif => "serif".into(),
            Family::SansSerif => "sans-serif".into(),
            Family::Monospace => "monospace".into(),
            Family::Cursive => "cursive".into(),
            Family::Fantasy => "fantasy".into(),
            Family::SystemUi => "system-ui".into(),
            Family::Math => "math".into(),
            Family::Emoji => "emoji".into(),
            Family::Fangsong => "fangsong".into(),
        })
    }

    pub fn len_text(&self, l: Len) -> String {
        match l {
            Len::Auto => "auto".into(),
            Len::None => "none".into(),
            Len::Normal => "normal".into(),
            Len::Content => "content".into(),
            Len::MinContent => "min-content".into(),
            Len::MaxContent => "max-content".into(),
            Len::FitContent => "fit-content".into(),
            Len::FitPx(v) => format!("fit-content({})", px(v)),
            Len::FitPct(v) => format!("fit-content({})", pct(v)),
            Len::Stretch => "stretch".into(),
            Len::Px(v) => px(v),
            Len::Percent(v) => pct(v),
            Len::Calc(id) => self.calc_text(self.calc(id)),
        }
    }

    fn calc_text(&self, ops: &[CalcOp]) -> String {
        // (文字, 足し算か)
        let mut stack: Vec<(String, bool)> = Vec::new();
        let group = |(s, sum): (String, bool)| if sum { format!("({s})") } else { s };
        for op in ops {
            match *op {
                CalcOp::Num(v) => stack.push((fixed(v), false)),
                CalcOp::Px(v) => stack.push((px(v), false)),
                CalcOp::Pct(v) => stack.push((pct(v), false)),
                CalcOp::Add | CalcOp::Sub | CalcOp::Mul | CalcOp::Div => {
                    let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else { return String::new() };
                    stack.push(match op {
                        CalcOp::Add => (format!("{} + {}", a.0, b.0), true),
                        CalcOp::Sub => (format!("{} - {}", a.0, group(b)), true),
                        CalcOp::Mul => (format!("{} * {}", group(a), group(b)), false),
                        _ => (format!("{} / {}", group(a), group(b)), false),
                    });
                }
                CalcOp::Min(n) | CalcOp::Max(n) => {
                    let at = stack.len().saturating_sub(n as usize);
                    let args = join(&stack[at..], ", ", |e| e.0.clone());
                    stack.truncate(at);
                    stack.push((format!("{}({args})", if matches!(op, CalcOp::Min(_)) { "min" } else { "max" }), false));
                }
                CalcOp::Clamp => {
                    let at = stack.len().saturating_sub(3);
                    let args = join(&stack[at..], ", ", |e| e.0.clone());
                    stack.truncate(at);
                    stack.push((format!("clamp({args})"), false));
                }
            }
        }
        match stack.pop() {
            Some((s, false)) if s.ends_with(')') => s,
            Some((s, _)) => format!("calc({s})"),
            None => String::new(),
        }
    }

    /// カスタムプロパティの値（名前は -- から）。なければ空
    pub fn custom_property(&self, style: &TextStyle, sheets: &StyleSheets, name: &str) -> String {
        let id = match sheets.atoms.get(name) {
            Some(a) => a.as_u32(),
            None => match self.local_names.find(name) {
                Some(i) => 0x4000_0000 | i,
                None => return String::new(),
            },
        };
        let set = self.custom.get(style.custom);
        set.binary_search_by_key(&id, |e| e.0).map_or(String::new(), |i| self.string(set[i].1).replace("/**/", "").trim().to_string())
    }

    fn pair(&self, p: [Len; 2]) -> String {
        format!("{} {}", self.len_text(p[0]), self.len_text(p[1]))
    }

    fn image_text(&self, image: &Image, text: Color) -> String {
        let id = match *image {
            Image::None => return "none".into(),
            Image::Url(id) => return format!("url({})", quote(self.string(id))),
            Image::Gradient(id) => id,
        };
        let mut parts = self.gradient(id).iter();
        let Some(head) = parts.next() else { return "none".into() };
        let (name, repeating, mut line) = match *head {
            GradientPart::Linear { line, repeating } => {
                let line = match line {
                    GradientLine::Angle(a) if a == 180 << 16 => String::new(),
                    GradientLine::Angle(a) => format!("{}deg", fixed(a)),
                    GradientLine::Corner(x, y) => {
                        let mut s = String::from("to");
                        s.push_str(if x < 0 { " left" } else if x > 0 { " right" } else { "" });
                        s.push_str(if y < 0 { " top" } else if y > 0 { " bottom" } else { "" });
                        s
                    }
                };
                ("linear-gradient", repeating, line)
            }
            GradientPart::Radial { circle, size, at, repeating } => {
                let mut s = match size {
                    RadialSize::ClosestSide => String::from("closest-side"),
                    RadialSize::FarthestSide => "farthest-side".into(),
                    RadialSize::ClosestCorner => "closest-corner".into(),
                    RadialSize::FarthestCorner => String::new(),
                    RadialSize::Len(r) if circle => self.len_text(r[0]),
                    RadialSize::Len(r) => self.pair(r),
                };
                if circle && !matches!(size, RadialSize::Len(_)) {
                    s = format!("circle {s}").trim_end().into();
                }
                if at != [Len::Percent(50 << 16); 2] {
                    s = format!("{s} at {}", self.pair(at)).trim_start().into();
                }
                ("radial-gradient", repeating, s)
            }
            GradientPart::Conic { from, at, repeating } => {
                let mut s = if from == 0 { String::new() } else { format!("from {}deg", fixed(from)) };
                if at != [Len::Percent(50 << 16); 2] {
                    s = format!("{s} at {}", self.pair(at)).trim_start().into();
                }
                ("conic-gradient", repeating, s)
            }
            _ => return "none".into(),
        };
        if let Some(GradientPart::In(how)) = parts.as_slice().first() {
            line = format!("{line} {}", how.text()).trim_start().into();
        }
        let mut args: Vec<String> = Vec::new();
        if !line.is_empty() {
            args.push(line);
        }
        for part in parts {
            match *part {
                GradientPart::Stop { color: c, current, at } => {
                    let c = color(if current { text } else { c });
                    args.push(at.map_or(c.clone(), |at| format!("{c} {}", self.len_text(at))));
                }
                GradientPart::Hint(at) => args.push(self.len_text(at)),
                _ => {}
            }
        }
        format!("{}{name}({})", if repeating { "repeating-" } else { "" }, args.join(", "))
    }

    fn content_text(&self, id: u32) -> String {
        let items = self.content(id);
        if items.is_empty() {
            return "normal".into();
        }
        let kind = |ty: ListStyleType| if ty == ListStyleType::Decimal { String::new() } else { format!(", {}", ty.name()) };
        join(items, " ", |item| match *item {
            ContentItem::None => "none".into(),
            ContentItem::Text(s) => quote(self.string(s)),
            ContentItem::Attr(s, None) => format!("attr({})", self.string(s)),
            ContentItem::Attr(s, Some(or)) => format!("attr({}, {})", self.string(s), quote(self.string(or))),
            ContentItem::Url(s) => format!("url({})", quote(self.string(s))),
            ContentItem::OpenQuote => "open-quote".into(),
            ContentItem::CloseQuote => "close-quote".into(),
            ContentItem::NoOpenQuote => "no-open-quote".into(),
            ContentItem::NoCloseQuote => "no-close-quote".into(),
            ContentItem::Counter(n, ty) => format!("counter({}{})", self.string(n), kind(ty)),
            ContentItem::Counters(n, sep, ty) => format!("counters({}, {}{})", self.string(n), quote(self.string(sep)), kind(ty)),
        })
    }

    fn counters_text(&self, id: u32) -> String {
        let list = self.counters(id);
        if list.is_empty() { "none".into() } else { join(list, " ", |&(n, v)| format!("{} {v}", self.string(n))) }
    }

    fn tracks_text(&self, id: u32, none: &str) -> String {
        let list = self.tracks(id);
        if list.is_empty() {
            return none.into();
        }
        let breadth = |b: Breadth| match b {
            Breadth::Auto => "auto".into(),
            Breadth::MinContent => "min-content".into(),
            Breadth::MaxContent => "max-content".into(),
            Breadth::Fr(v) => format!("{}fr", fixed(v)),
            Breadth::Length(l) => self.len_text(l),
            Breadth::FitContent(l) => format!("fit-content({})", self.len_text(l)),
        };
        if list[0] == Track::Subgrid {
            let names = |line: &[Track]| line.iter().filter_map(|t| if let Track::LineName(n) = *t { Some(self.string(n)) } else { None }).collect::<Vec<_>>().join(" ");
            let lines = |part: &[Track]| part.split(|t| *t == Track::Line).skip(1).map(|line| format!(" [{}]", names(line))).collect::<String>();
            let (head, body, tail) = subgrid_parts(&list[1..]);
            let fill = if body.is_empty() { String::new() } else { format!(" repeat(auto-fill,{})", lines(body)) };
            return format!("subgrid{}{fill}{}", lines(head), lines(tail));
        }
        let mut out: Vec<String> = Vec::new();
        let mut closing: Vec<usize> = Vec::new(); // repeat() の残りの個数
        for track in list {
            let mut s = match *track {
                Track::Size(t) if t.min == t.max => breadth(t.min),
                Track::Size(TrackSize { min: Breadth::Auto, max: fr @ (Breadth::Fr(_) | Breadth::FitContent(_)) }) => breadth(fr),
                Track::Size(t) => format!("minmax({}, {})", breadth(t.min), breadth(t.max)),
                Track::LineName(n) => format!("[{}]", self.string(n)),
                Track::Subgrid | Track::Line => String::new(),
                Track::Repeat(count, n) => {
                    let count = match count {
                        RepeatCount::Count(n) => n.to_string(),
                        RepeatCount::AutoFill => "auto-fill".into(),
                        RepeatCount::AutoFit => "auto-fit".into(),
                    };
                    closing.push(n as usize + 1);
                    format!("repeat({count},")
                }
            };
            for left in &mut closing {
                *left -= 1;
            }
            while closing.last() == Some(&0) {
                closing.pop();
                s.push(')');
            }
            out.push(s);
        }
        out.join(" ").replace("] [", " ")
    }

    fn areas_text(&self, id: u32) -> String {
        let list = self.areas(id);
        let Some((whole, areas)) = list.split_first() else { return "none".into() };
        let rows: Vec<String> = (whole.rows.0..whole.rows.1)
            .map(|r| {
                let cells: Vec<&str> = (whole.columns.0..whole.columns.1)
                    .map(|c| {
                        let hit = areas.iter().find(|a| (a.rows.0..a.rows.1).contains(&r) && (a.columns.0..a.columns.1).contains(&c));
                        hit.map_or(".", |a| self.string(a.name))
                    })
                    .collect();
                quote(&cells.join(" "))
            })
            .collect();
        rows.join(" ")
    }

    fn line_text(&self, l: GridLine) -> String {
        let name = |n: u32| if n == u32::MAX { String::new() } else { format!(" {}", self.string(n)) };
        match l {
            GridLine::Auto => "auto".into(),
            GridLine::Line(n, s) => format!("{n}{}", name(s)),
            GridLine::Span(n, s) => format!("span {n}{}", name(s)),
            GridLine::Named(s) => self.string(s).into(),
        }
    }

    fn clip_text(&self, id: u32) -> String {
        let parts = self.clip_shape(id);
        let (Some(&ClipPart::Box(a)), shape) = (parts.first(), parts.get(1)) else { return "none".into() };
        let round = match parts.get(2) {
            Some(ClipPart::Radii(r)) => {
                let side = |i: usize| shortest(&r.map(|c| self.len_text(c[i])));
                let (h, v) = (side(0), side(1));
                if h == v { format!(" round {h}") } else { format!(" round {h} / {v}") }
            }
            _ => String::new(),
        };
        let four = |l: &[Len; 4]| l.map(|l| self.len_text(l));
        let radius = |l: Len| match l {
            Len::Auto => "closest-side".into(),
            Len::None => "farthest-side".into(),
            l => self.len_text(l),
        };
        let rule = |even: bool| if even { "evenodd, " } else { "" };
        let text = match shape {
            None => return area(a),
            Some(ClipPart::Inset(l)) => format!("inset({}{round})", shortest(&four(l))),
            Some(ClipPart::Rect(l)) if id == 0 || parts.len() == 2 && l.contains(&Len::Auto) => format!("rect({})", four(l).join(", ")),
            Some(ClipPart::Rect(l)) => format!("rect({}{round})", four(l).join(" ")),
            Some(ClipPart::Xywh(l)) => format!("xywh({}{round})", four(l).join(" ")),
            Some(&ClipPart::Circle(Len::Auto, at)) => format!("circle(at {})", self.pair(at)),
            Some(&ClipPart::Circle(r, at)) => format!("circle({} at {})", radius(r), self.pair(at)),
            Some(&ClipPart::Ellipse([Len::Auto, Len::Auto], at)) => format!("ellipse(at {})", self.pair(at)),
            Some(&ClipPart::Ellipse(r, at)) => format!("ellipse({} {} at {})", radius(r[0]), radius(r[1]), self.pair(at)),
            Some(&ClipPart::Polygon(even)) => {
                format!("polygon({}{})", rule(even), join(&parts[2..], ", ", |p| if let ClipPart::Point(p) = p { self.pair(*p) } else { String::new() }))
            }
            Some(&ClipPart::Path(even, d)) => format!("path({}{})", rule(even), quote(self.string(d))),
            Some(&ClipPart::Url(u)) => return format!("url({})", quote(self.string(u))),
            _ => return "none".into(),
        };
        if a == BoxArea::BorderBox { text } else { format!("{text} {}", area(a)) }
    }

    fn filter_text(&self, id: u32, current: Color) -> String {
        if id == 0 {
            return "none".into();
        }
        join(self.filters(id), " ", |f| match *f {
            FilterFn::Blur(v) => format!("blur({})", px(v)),
            FilterFn::Brightness(v) => format!("brightness({})", fixed(v)),
            FilterFn::Contrast(v) => format!("contrast({})", fixed(v)),
            FilterFn::Grayscale(v) => format!("grayscale({})", fixed(v)),
            FilterFn::HueRotate(v) => format!("hue-rotate({}deg)", fixed(v)),
            FilterFn::Invert(v) => format!("invert({})", fixed(v)),
            FilterFn::Opacity(v) => format!("opacity({})", fixed(v)),
            FilterFn::Saturate(v) => format!("saturate({})", fixed(v)),
            FilterFn::Sepia(v) => format!("sepia({})", fixed(v)),
            FilterFn::DropShadow(s) => {
                format!("drop-shadow({} {} {})", color(if s.current { current } else { s.color }), self.pair(s.offset), self.len_text(s.blur))
            }
            FilterFn::Url(s) => format!("url(\"{}\")", self.string(s)),
        })
    }

    fn one_transform(&self, id: u32, axes: bool) -> String {
        match self.transform_list(id).first() {
            Some(&TransformFn::Translate { x, y, z }) => {
                let mut s = self.len_text(x);
                if y != Len::ZERO || z != 0 {
                    s = format!("{s} {}", self.len_text(y));
                }
                if z != 0 { format!("{s} {}", px(z)) } else { s }
            }
            Some(&TransformFn::Scale { x, y, z }) => {
                let mut s = fixed(x);
                if y != x || z != 1 << 16 {
                    s = format!("{s} {}", fixed(y));
                }
                if z != 1 << 16 { format!("{s} {}", fixed(z)) } else { s }
            }
            Some(&TransformFn::Rotate { x, y, z, deg }) if axes && (x, y) != (0, 0) => format!("{} {} {} {}deg", fixed(x), fixed(y), fixed(z), fixed(deg)),
            Some(&TransformFn::Rotate { deg, .. }) => format!("{}deg", fixed(deg)),
            _ => "none".into(),
        }
    }

    fn names_text(&self, id: u32, initial: &str) -> String {
        match self.arena.words.get(id) {
            [] => initial.into(),
            list => join(list, ", ", |&n| if n == NO_NAME { "none".into() } else { self.string(n).into() }),
        }
    }

    fn nums_text(&self, id: u32, initial: &str, f: impl Fn(i32) -> String) -> String {
        match self.arena.nums.get(id) {
            [] => initial.into(),
            list => join(list, ", ", |&v| f(v)),
        }
    }

    fn easings_text(&self, id: u32) -> String {
        match self.arena.easings.get(id) {
            [] => "ease".into(),
            list => join(list, ", ", |&e| match e {
                Easing::EASE => "ease".into(),
                Easing::IN => "ease-in".into(),
                Easing::OUT => "ease-out".into(),
                Easing::IN_OUT => "ease-in-out".into(),
                Easing::Linear => "linear".into(),
                Easing::Cubic(v) => format!("cubic-bezier({})", join(&v, ", ", |&v| short(v))),
                Easing::Steps(n, StepPosition::JumpEnd) => format!("steps({n})"),
                Easing::Steps(n, StepPosition::JumpStart) => format!("steps({n}, start)"),
                Easing::Steps(n, p) => format!("steps({n}, {})", p.name()),
                Easing::Points(id) => {
                    let pairs: Vec<&[i32]> = self.arena.nums.get(id).chunks(2).collect();
                    format!("linear({})", join(&pairs, ", ", |p| format!("{} {}", short(p[1]), pct((p[0] as i64 * 100).min(i32::MAX as i64) as i32))))
                }
            }),
        }
    }

    /// 並べ方によらない値。知らないプロパティは None。transform は transform_text で書く側が作る
    pub fn serialize(&self, st: Style<'_>, name: &str) -> Option<String> {
        use Prop as P;
        let code = property_code(name);
        if code == 0 || code >= 0x8000 {
            return None;
        }
        let Style { text: t, boxs: x, size: s, border: b, flex: f, grid: g, motion: m, zoom: _ } = st;
        let flow = Flow { axes: t.writing_mode.axes(), rtl: t.direction == Direction::Rtl };
        let code = if !flow.plain() && sided(name) { flow.physical(code - 1).map_or(code, |p| p + 1) } else { code };
        let align = |a: Align, bit: u8| {
            // flex-start と flex-end は、計算すると flow-start と flow-end になる
            let name = match a {
                Align::FlexStart => "flow-start",
                Align::FlexEnd => "flow-end",
                _ => a.name(),
            };
            if f.safe & bit != 0 { format!("safe {name}") } else if f.loose & bit != 0 { format!("unsafe {name}") } else if f.last & bit != 0 { format!("last {name}") } else { name.into() }
        };
        let gap = |l: Len| self.len_text(l);
        let side = |first: Prop| (code - 1 - first as u16) as usize;
        fn kw<K: Keyword>(k: K) -> String {
            k.css().into()
        }
        let paint = |p: SvgPaint| match p {
            SvgPaint::None => "none".into(),
            SvgPaint::Color(c) => color(c),
            SvgPaint::Current => color(t.color),
            SvgPaint::Url(id) => self.string(id).into(),
        };
        let prop = PROPS[code as usize - 1];
        Some(match prop {
            P::Color => color(t.color),
            P::FontFamily => self.font_family_text(t.font_family),
            P::FontSize => px(t.font_size),
            P::FontWeight => t.font_weight.to_string(),
            P::FontStyle => kw(t.font_style),
            P::FontSynthesisWeight => kw(t.font_synthesis_weight),
            P::FontSynthesisStyle => kw(t.font_synthesis_style),
            P::LineHeight => match t.line_height {
                LineHeight::Normal => "normal".into(),
                LineHeight::Number(n) => format!("{}px", number((n as f64 / 65536.0 * (t.font_size as f64 / 64.0) * 1000.0 + 0.5) as i64 as f64 / 1000.0)),
                LineHeight::Length(v) => px(v),
            },
            P::TextAlign => kw(t.text_align),
            P::TextTransform => kw(t.text_transform),
            P::WhiteSpaceCollapse => kw(t.white_space_collapse),
            P::TextWrapMode => kw(t.text_wrap_mode),
            P::TextWrapStyle => kw(t.text_wrap_style),
            P::TextSpacingTrim => kw(t.text_spacing_trim),
            P::Hyphens => kw(t.hyphens),
            P::TextJustify => kw(t.text_justify),
            P::LineBreak => kw(t.line_break),
            P::TextAlignLast => kw(t.text_align_last),
            P::FontVariationSettings => {
                let list = self.font_variations(t.font_variations);
                if list.is_empty() {
                    return Some("normal".into());
                }
                join(list, ", ", |&(tag, v)| {
                    let tag: String = tag.to_be_bytes().iter().map(|&b| b as char).collect();
                    alloc::format!("{} {}", quote(&tag), number(v as f64 / 65536.0))
                })
            }
            P::FontFeatureSettings => {
                let list = self.font_variations(t.font_features);
                if list.is_empty() {
                    return Some("normal".into());
                }
                join(list, ", ", |&(tag, v)| {
                    let tag: String = tag.to_be_bytes().iter().map(|&b| b as char).collect();
                    if v == 1 { quote(&tag) } else { alloc::format!("{} {v}", quote(&tag)) }
                })
            }
            P::FontKerning => kw(t.font_kerning),
            P::FontVariantLigatures if t.font_ligatures == NO_LIGATURES => "none".into(),
            P::FontVariantLigatures => bits_text(&LIGATURES, t.font_ligatures),
            P::FontVariantNumeric => bits_text(&NUMERIC, t.font_numeric),
            P::FontVariantCaps => kw(t.font_caps),
            P::WordBreak => kw(t.word_break),
            P::OverflowWrap => kw(t.overflow_wrap),
            P::TextUnderlineOffset => self.len_text(t.text_underline_offset),
            P::LetterSpacing => if t.letter_spacing == 0 { "normal".into() } else { px(t.letter_spacing) },
            P::WordSpacing => px(t.word_spacing),
            P::TextIndent => self.len_text(t.text_indent),
            P::ListStyleType => match t.list_style_string {
                0 => kw(t.list_style_type),
                id => quote(self.string(id - 1)),
            },
            P::ListStyleImage => self.images(t.list_style_image).first().map_or("none".into(), |i| self.image_text(i, t.color)),
            P::Quotes => match self.content(t.quotes) {
                [] => "auto".into(),
                [ContentItem::None, ..] => "none".into(),
                _ => self.content_text(t.quotes),
            },
            P::TabSize => match t.tab_size {
                TabSize::Spaces(n) => fixed(n),
                TabSize::Length(v) => px(v),
            },
            P::TextShadow => {
                let list = self.shadows(t.text_shadow);
                if list.is_empty() {
                    return Some("none".into());
                }
                join(list, ", ", |s| format!("{} {} {}", color(if s.current { t.color } else { s.color }), self.pair(s.offset), self.len_text(s.blur)))
            }
            P::PointerEvents => kw(t.pointer_events),
            P::WebkitTextFillColor => color(t.text_fill.unwrap_or(t.color)),
            P::OutlineWidth => px(b.outline_width),
            P::OutlineStyle => kw(b.outline_style),
            P::OutlineColor => color(b.outline_color),
            P::OutlineOffset => px(b.outline_offset),
            P::ObjectFit => kw(b.object_fit),
            P::ScrollbarWidth => kw(x.scrollbar_width),
            P::ContentVisibility => kw(x.content_visibility),
            P::Isolation => kw(x.isolation),
            P::Zoom => fixed(x.zoom),
            P::MixBlendMode => kw(x.mix_blend_mode),
            P::ContainerName => self.names_text(x.container_name, "none").replace(", ", " "),
            P::ContainerType => ["normal", "inline-size", "", "size", "scroll-state", "inline-size scroll-state", "", "size scroll-state"][x.container_type as usize & 7].into(),
            P::Contain => match x.contain {
                0 => "none".into(),
                29 => "strict".into(),
                28 => "content".into(),
                bits => {
                    let names = ["size", "inline-size", "layout", "style", "paint"];
                    let on: Vec<&str> = (0..5).filter(|i| bits & 1 << i != 0).map(|i| names[i]).collect();
                    on.join(" ")
                }
            },
            P::ObjectPosition => self.pair(b.object_position),
            P::BorderImageSource => self.images(b.border_image_source).first().map_or("none".into(), |i| self.image_text(i, t.color)),
            P::BorderImageSlice | P::BorderImageWidth | P::BorderImageOutset => {
                let id = match prop {
                    P::BorderImageSlice => b.border_image_slice,
                    P::BorderImageWidth => b.border_image_width,
                    _ => b.border_image_outset,
                };
                let list = self.border_image_list(id);
                if list.is_empty() {
                    match prop {
                        P::BorderImageSlice => "100%".into(),
                        P::BorderImageWidth => "1".into(),
                        _ => "0".into(),
                    }
                } else {
                    let mut out = alloc::vec::Vec::new();
                    let mut fill = false;
                    for v in list {
                        match *v {
                            BiVal::Auto => out.push(String::from("auto")),
                            BiVal::Number(n) => out.push(format!("{}", n as f32 / 65536.0)),
                            BiVal::Length(l) => out.push(self.len_text(l)),
                            BiVal::Fill => fill = true,
                        }
                    }
                    if fill {
                        out.push(String::from("fill"));
                    }
                    out.join(" ")
                }
            }
            P::BorderImageRepeat => {
                let name = |r: BiRepeat| match r {
                    BiRepeat::Stretch => "stretch",
                    BiRepeat::Repeat => "repeat",
                    BiRepeat::Round => "round",
                    BiRepeat::Space => "space",
                };
                if b.border_image_repeat[0] == b.border_image_repeat[1] { name(b.border_image_repeat[0]).into() } else { format!("{} {}", name(b.border_image_repeat[0]), name(b.border_image_repeat[1])) }
            }
            P::ListStylePosition => kw(t.list_style_position),
            P::Visibility => kw(t.visibility),
            P::Direction => kw(t.direction),
            P::WritingMode => kw(t.writing_mode),
            P::TextOrientation => kw(t.text_orientation),
            P::TextCombineUpright => kw(t.text_combine),
            P::TextDecorationSkipInk => kw(t.text_decoration_skip_ink),
            P::Cursor => kw(t.cursor),
            P::BorderCollapse => kw(t.border_collapse),
            P::BorderSpacingX => px(t.border_spacing[0]),
            P::BorderSpacingY => px(t.border_spacing[1]),
            P::CaptionSide => kw(t.caption_side),
            P::EmptyCells => kw(t.empty_cells),
            P::Fill => paint(t.fill),
            P::Stroke => paint(t.stroke),
            P::FillOpacity => fixed(t.fill_opacity),
            P::StrokeOpacity => fixed(t.stroke_opacity),
            P::StrokeWidth => px(t.stroke_width),
            P::StrokeLinecap => kw(t.stroke_linecap),
            P::StrokeLinejoin => kw(t.stroke_linejoin),
            P::StrokeMiterlimit => fixed(t.stroke_miterlimit),
            P::StrokeDasharray => match self.dash_array(t.stroke_dasharray) {
                [] => "none".into(),
                list => list.iter().map(|&(p, v)| if p == 1 { pct(v) } else { px(v) }).collect::<Vec<_>>().join(", "),
            },
            P::StrokeDashoffset => gap(t.stroke_dashoffset),
            P::FillRule => kw(t.fill_rule),
            P::ClipRule => kw(t.clip_rule),
            P::TextAnchor => kw(t.text_anchor),
            P::DominantBaseline => kw(t.dominant_baseline),
            P::StopColor => color(x.stop_color),
            P::StopOpacity => fixed(x.stop_opacity),
            P::ImageRendering => kw(t.image_rendering),
            P::BlockEllipsis => match t.block_ellipsis {
                0 => "no-ellipsis".into(),
                1 => "ellipsis".into(),
                n => quote(self.string(n - 2)),
            },
            P::Display => kw(x.display),
            P::Position => kw(x.position),
            P::Float => kw(x.float),
            P::Clear => kw(x.clear),
            P::BoxSizing => kw(x.box_sizing),
            P::OverflowX => kw(x.overflow_x),
            P::OverflowY => kw(x.overflow_y),
            P::ZIndex => x.z_index.map_or("auto".into(), |z| z.to_string()),
            P::Opacity => fixed(x.opacity),
            P::VerticalAlign => match x.vertical_align {
                VerticalAlign::Length(l) => self.len_text(l),
                VerticalAlign::Baseline => "baseline".into(),
                VerticalAlign::Sub => "sub".into(),
                VerticalAlign::Super => "super".into(),
                VerticalAlign::TextTop => "text-top".into(),
                VerticalAlign::TextBottom => "text-bottom".into(),
                VerticalAlign::Middle => "middle".into(),
                VerticalAlign::Top => "top".into(),
                VerticalAlign::Bottom => "bottom".into(),
            },
            P::TextDecorationLine => {
                let mut v = Vec::new();
                for (bit, name) in [(UNDERLINE, "underline"), (OVERLINE, "overline"), (LINE_THROUGH, "line-through")] {
                    if x.text_decoration_line & bit != 0 {
                        v.push(name);
                    }
                }
                if v.is_empty() { "none".into() } else { v.join(" ") }
            }
            P::TextDecorationStyle => kw(x.text_decoration_style),
            P::TextDecorationColor => color(x.text_decoration_color),
            P::TextDecorationThickness => self.len_text(x.text_decoration_thickness),
            P::TableLayout => kw(x.table_layout),
            P::TextOverflow => {
                let one = |v: u32| match v {
                    0 => String::from("clip"),
                    1 => "ellipsis".into(),
                    n => quote(self.string(n - 2)),
                };
                // 値が 1 つなら終わりの側だけ
                if x.text_overflow[0] == 0 || x.text_overflow[0] == x.text_overflow[1] { one(x.text_overflow[1]) } else { format!("{} {}", one(x.text_overflow[0]), one(x.text_overflow[1])) }
            }
            P::Content => self.content_text(x.content),
            P::AspectRatio => {
                let ratio = x.aspect_ratio.ratio.map(|(w, h)| format!("{} / {}", fixed(w), fixed(h)));
                match (x.aspect_ratio.auto, ratio) {
                    (true, Some(r)) => format!("auto {r}"),
                    (false, Some(r)) => r,
                    _ => "auto".into(),
                }
            }
            P::CounterReset => self.counters_text(x.counter_reset),
            P::CounterIncrement => self.counters_text(x.counter_increment),
            P::CounterSet => self.counters_text(x.counter_set),
            P::UserSelect => kw(x.user_select),
            P::Appearance => kw(x.appearance),
            P::MaxLines => match (x.max_lines.auto, x.max_lines.lines) {
                (true, _) => "auto".into(),
                (_, 0) => "none".into(),
                (_, n) => n.to_string(),
            },
            P::Continue => kw(x.cont),
            P::WebkitBoxOrient => if x.box_orient_vertical { "vertical" } else { "horizontal" }.into(),
            P::Width => self.len_text(s.width),
            P::Height => self.len_text(s.height),
            P::MinWidth => self.len_text(s.min_width),
            P::MinHeight => self.len_text(s.min_height),
            P::MaxWidth => self.len_text(s.max_width),
            P::MaxHeight => self.len_text(s.max_height),
            P::ContainIntrinsicWidth => self.len_text(s.intrinsic[0]),
            P::ContainIntrinsicHeight => self.len_text(s.intrinsic[1]),
            P::MarginTop | P::MarginRight | P::MarginBottom | P::MarginLeft => self.len_text(s.margin[side(P::MarginTop)]),
            P::PaddingTop | P::PaddingRight | P::PaddingBottom | P::PaddingLeft => self.len_text(s.padding[side(P::PaddingTop)]),
            P::Top | P::Right | P::Bottom | P::Left => self.len_text(s.inset[side(P::Top)]),
            P::BorderTopWidth | P::BorderRightWidth | P::BorderBottomWidth | P::BorderLeftWidth => px(b.width[side(P::BorderTopWidth)]),
            P::BorderTopStyle | P::BorderRightStyle | P::BorderBottomStyle | P::BorderLeftStyle => kw(b.style[side(P::BorderTopStyle)]),
            P::BorderTopColor | P::BorderRightColor | P::BorderBottomColor | P::BorderLeftColor => color(b.color[side(P::BorderTopColor)]),
            P::BorderTopLeftRadius | P::BorderTopRightRadius | P::BorderBottomRightRadius | P::BorderBottomLeftRadius => {
                let r = b.radius[side(P::BorderTopLeftRadius)];
                if r[0] == r[1] { self.len_text(r[0]) } else { self.pair(r) }
            }
            P::BackgroundColor => color(b.background_color),
            P::BackgroundImage | P::MaskImage => {
                let list = self.images(if prop == P::MaskImage { b.mask_image } else { b.background_image });
                if list.is_empty() { "none".into() } else { join(list, ", ", |i| self.image_text(i, t.color)) }
            }
            P::BackgroundPositionX | P::BackgroundPositionY => {
                let y = (prop == P::BackgroundPositionY) as usize;
                let list = self.arena.positions.get(b.background_position[y]);
                if list.is_empty() { "0%".into() } else { join(list, ", ", |p| self.len_text(p[y])) }
            }
            P::BackgroundAttachment => kw(b.background_attachment),
            P::MaskPosition => {
                let list = self.arena.positions.get(b.mask_position);
                if list.is_empty() { "0% 0%".into() } else { join(list, ", ", |&p| self.pair(p)) }
            }
            P::BackgroundSize | P::MaskSize => {
                let list = self.arena.image_sizes.get(if prop == P::MaskSize { b.mask_size } else { b.background_size });
                if list.is_empty() {
                    return Some("auto".into());
                }
                join(list, ", ", |s| match *s {
                    ImageSize::Cover => "cover".into(),
                    ImageSize::Contain => "contain".into(),
                    ImageSize::Size([w, Len::Auto]) => self.len_text(w),
                    ImageSize::Size(p) => self.pair(p),
                })
            }
            P::BackgroundRepeat | P::MaskRepeat => {
                let list = self.arena.image_repeats.get(if prop == P::MaskRepeat { b.mask_repeat } else { b.background_repeat });
                if list.is_empty() {
                    return Some("repeat".into());
                }
                join(list, ", ", |&[h, v]| {
                    let one = |r: ImageRepeat| match r {
                        ImageRepeat::Repeat => "repeat",
                        ImageRepeat::Space => "space",
                        ImageRepeat::Round => "round",
                        ImageRepeat::NoRepeat => "no-repeat",
                    };
                    match (h, v) {
                        (ImageRepeat::Repeat, ImageRepeat::NoRepeat) => "repeat-x".into(),
                        (ImageRepeat::NoRepeat, ImageRepeat::Repeat) => "repeat-y".into(),
                        _ if h == v => one(h).into(),
                        _ => format!("{} {}", one(h), one(v)),
                    }
                })
            }
            P::BackgroundOrigin => {
                let list = self.arena.bg_boxes.get(b.background_origin);
                if list.is_empty() { "padding-box".into() } else { join(list, ", ", |&a| area(a)) }
            }
            P::BackgroundClip => {
                let list = self.arena.bg_boxes.get(b.background_clip);
                if list.is_empty() { "border-box".into() } else { join(list, ", ", |&a| area(a)) }
            }
            P::BoxShadow => {
                let list = self.shadows(b.box_shadow);
                if list.is_empty() {
                    return Some("none".into());
                }
                join(list, ", ", |s| {
                    let c = color(if s.current { t.color } else { s.color });
                    format!("{c} {} {} {}{}", self.pair(s.offset), self.len_text(s.blur), self.len_text(s.spread), if s.inset { " inset" } else { "" })
                })
            }
            P::Transform => return None,
            P::TransformOrigin => {
                let s = self.pair(b.transform_origin);
                if b.origin_z != 0 { format!("{s} {}", px(b.origin_z)) } else { s }
            }
            P::TransformBox => kw(b.transform_box),
            P::Translate => self.one_transform(b.translate, false),
            P::Rotate => self.one_transform(b.rotate, true),
            P::Scale => self.one_transform(b.scale, false),
            P::Perspective => if b.perspective == 0 { "none".into() } else { px(b.perspective) },
            P::PerspectiveOrigin => self.pair(b.perspective_origin),
            P::TransformStyle => kw(b.transform_style),
            P::BackfaceVisibility => kw(b.backface_visibility),
            P::MaskOrigin | P::MaskClip => {
                let list = self.arena.bg_boxes.get(if prop == P::MaskClip { b.mask_clip } else { b.mask_origin });
                if list.is_empty() { "border-box".into() } else { join(list, ", ", |&a| area(a)) }
            }
            P::MaskComposite => {
                let list = self.arena.words.get(b.mask_composite);
                if list.is_empty() { "add".into() } else { join(list, ", ", |&v| ["add", "subtract", "intersect", "exclude"][v as usize & 3].into()) }
            }
            P::ClipPath => self.clip_text(b.clip_path),
            P::Clip => if b.clip == 0 { "auto".into() } else { self.clip_text(b.clip) },
            P::Filter => self.filter_text(b.filter, t.color),
            P::BackdropFilter => self.filter_text(b.backdrop_filter, t.color),
            P::FlexDirection => kw(f.direction),
            P::FlexWrap => kw(f.wrap),
            P::FlexGrow => fixed(f.grow),
            P::FlexShrink => fixed(f.shrink),
            P::FlexBasis => self.len_text(f.basis),
            P::JustifyContent => align(f.justify_content, 1),
            P::AlignItems => align(f.align_items, 2),
            P::AlignSelf => align(f.align_self, 4),
            P::AlignContent => align(f.align_content, 8),
            P::JustifyItems => align(f.justify_items, 16),
            P::JustifySelf => align(f.justify_self, 32),
            P::Order => f.order.to_string(),
            P::RowGap => gap(f.row_gap),
            P::ColumnGap => gap(f.column_gap),
            P::ColumnCount => if f.col_count == 0 { "auto".into() } else { f.col_count.to_string() },
            P::ColumnWidth => gap(f.col_width),
            P::ColumnRuleWidth => px(f.rule_width),
            P::ColumnRuleStyle => kw(f.rule_style),
            P::ColumnRuleColor => color(f.rule_color.unwrap_or(t.color)),
            P::ColumnSpan => if f.col_span_all { "all" } else { "none" }.into(),
            P::ColumnFill => if f.col_fill_auto { "auto" } else { "balance" }.into(),
            P::ScrollbarColor => match f.thumb {
                None => "auto".into(),
                Some(c) => format!("{} {}", color(c), color(c)),
            },
            P::ScrollbarGutter => match f.gutter & 3 {
                0 => "auto",
                1 => "stable",
                _ => "stable both-edges",
            }
            .into(),
            P::OverflowClipMargin => px(f.clip_margin),
            P::BreakInside => if f.avoid_inside { "avoid" } else { "auto" }.into(),
            P::GridTemplateColumns => self.tracks_text(g.template_columns, "none"),
            P::GridTemplateRows => self.tracks_text(g.template_rows, "none"),
            P::GridTemplateAreas => self.areas_text(g.template_areas),
            P::GridAutoColumns => self.tracks_text(g.auto_columns, "auto"),
            P::GridAutoRows => self.tracks_text(g.auto_rows, "auto"),
            P::GridAutoFlow => match g.auto_flow {
                GridAutoFlow::Row => "row",
                GridAutoFlow::Column => "column",
                GridAutoFlow::RowDense => "dense",
                GridAutoFlow::ColumnDense => "column dense",
            }
            .into(),
            P::GridLanesDirection => {
                let mut out = String::from(match g.lanes.rows {
                    None => "normal",
                    Some(true) => "row",
                    Some(false) => "column",
                });
                if g.lanes.fill_reverse {
                    out.push_str(" fill-reverse");
                }
                if g.lanes.track_reverse {
                    out.push_str(" track-reverse");
                }
                out
            }
            P::GridLanesPack => if g.lanes_dense { "dense" } else { "normal" }.into(),
            P::FitTolerance => if g.tolerance == Len::None { "infinite".into() } else { self.len_text(g.tolerance) },
            P::GridRowStart => self.line_text(g.row_start),
            P::GridRowEnd => self.line_text(g.row_end),
            P::GridColumnStart => self.line_text(g.column_start),
            P::GridColumnEnd => self.line_text(g.column_end),
            P::AnimationName => self.names_text(m.names, "none"),
            P::TransitionProperty => self.names_text(m.props, "all"),
            P::AnimationDuration => self.nums_text(m.durations, "0s", seconds),
            P::AnimationDelay => self.nums_text(m.delays, "0s", seconds),
            P::TransitionDuration => self.nums_text(m.prop_durations, "0s", seconds),
            P::TransitionDelay => self.nums_text(m.prop_delays, "0s", seconds),
            P::AnimationIterationCount => self.nums_text(m.counts, "1", |v| if v == INFINITE { "infinite".into() } else { short(v) }),
            P::AnimationDirection => self.nums_text(m.directions, "normal", |v| kw(AnimationDirection::from_u8(v as u8))),
            P::AnimationFillMode => self.nums_text(m.fills, "none", |v| kw(FillMode::from_u8(v as u8))),
            P::AnimationPlayState => self.nums_text(m.plays, "running", |v| kw(PlayState::from_u8(v as u8))),
            P::AnimationTimeline => self.timelines_text(m.timelines),
            P::AnimationRangeStart => self.ranges_text(m.range_starts, 0),
            P::AnimationRangeEnd => self.ranges_text(m.range_ends, 100),
            P::TransitionBehavior => self.nums_text(m.behaviors, "normal", |v| kw(TransitionBehavior::from_u8(v as u8))),
            P::AnimationTimingFunction => self.easings_text(m.easings),
            P::TransitionTimingFunction => self.easings_text(m.prop_easings),
        })
    }
}

// ビットで持つ値の並び
fn bits_text(names: &[crate::atom::Atom; 8], bits: u8) -> String {
    if bits == 0 {
        return "normal".into();
    }
    let on: Vec<&str> = (0..8).filter(|i| bits & 1 << i != 0).map(|i| names[i].builtin()).collect();
    on.join(" ")
}

/// まだ計算していないプロパティの、初期値
pub fn initial_text(name: &str) -> &'static str {
    match name {
        "animation-delay" | "animation-duration" | "transition-delay" | "transition-duration" | "outline-offset" | "scroll-margin-top"
        | "scroll-margin-right" | "scroll-margin-bottom" | "scroll-margin-left" => {
            if name.contains("delay") || name.contains("duration") { "0s" } else { "0px" }
        }
        "animation-timing-function" | "transition-timing-function" => "ease",
        "transition-property" => "all",
        "animation-iteration-count" => "1",
        "animation-direction" | "animation-composition" | "mix-blend-mode" | "background-blend-mode" | "isolation" | "font-stretch" | "font-variant"
        | "font-feature-settings" | "unicode-bidi" | "transition-behavior" | "font-variant-caps" | "font-variant-ligatures" => match name {
            "isolation" => "auto",
            "font-stretch" => "100%",
            "animation-composition" => "replace",
            _ => "normal",
        },
        "animation-play-state" => "running",
        "animation-name" | "animation-fill-mode" | "filter" | "backdrop-filter" | "clip-path" | "resize" | "outline-style" | "text-shadow"
        | "list-style-image" | "border-image-source" | "shape-outside" | "scroll-snap-type" | "scroll-snap-align" | "contain"
        | "max-inline-size" | "max-block-size" | "offset-path" | "float-reference" | "font-size-adjust" | "hanging-punctuation" => "none",
        "border-image-slice" => "100%",
        "border-image-width" => "1",
        "border-image-outset" => "0",
        "border-image-repeat" => "stretch",
        "outline-width" => "0px",
        "pointer-events" | "will-change" | "touch-action" | "scroll-behavior" | "caret-color" | "accent-color" | "clip" | "quotes"
        | "scrollbar-width" | "scrollbar-color" | "scrollbar-gutter" | "overscroll-behavior-x" | "overscroll-behavior-y" | "break-before" | "break-after"
        | "break-inside" | "column-width" | "column-count" | "page" | "font-kerning"
        | "font-optical-sizing" | "text-decoration-skip-ink" | "text-underline-position" | "overflow-anchor"
        | "scroll-padding-top" | "scroll-padding-right" | "scroll-padding-bottom" | "scroll-padding-left" | "text-rendering" => {
            if name == "hyphens" { "manual" } else { "auto" }
        }
        "color-scheme" | "content-visibility" | "zoom" | "tab-size" | "orphans" | "widows"
        | "object-fit" | "object-position" | "column-fill" | "column-span" | "mask-mode" | "mask-clip" | "mask-origin" | "mask-composite" | "forced-color-adjust"
        | "print-color-adjust" | "clip-rule" | "fill-rule" | "stroke-linecap" | "stroke-linejoin" | "stroke-miterlimit" | "stroke-dasharray" | "stroke-dashoffset"
        | "text-anchor" | "vector-effect" | "stop-opacity" | "paint-order" => match name {
            "content-visibility" => "visible",
            "zoom" | "stop-opacity" => "1",
            "tab-size" => "8",
            "orphans" | "widows" => "2",
            "object-fit" => "fill",
            "object-position" => "50% 50%",
            "column-fill" => "balance",
            "column-span" | "vector-effect" | "stroke-dasharray" => "none",
            "mask-mode" => "match-source",
            "mask-clip" | "mask-origin" => "border-box",
            "mask-composite" => "add",
            "forced-color-adjust" => "auto",
            "print-color-adjust" => "economy",
            "clip-rule" | "fill-rule" => "nonzero",
            "stroke-linecap" => "butt",
            "stroke-linejoin" => "miter",
            "stroke-miterlimit" => "4",
            "stroke-dashoffset" => "0px",
            "text-anchor" => "start",
            _ => "normal",
        },
        _ => "",
    }
}
