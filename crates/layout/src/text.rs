// 字の分類と、リストの番号
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::{ListStyleType, TextTransform};

use crate::{F_KEEP, F_STRICT};

/// 字の間で折り返せる字（漢字・かな・ハングル・全角の記号・絵文字など）
#[inline]
pub(crate) fn is_cjk(c: char) -> bool {
    let u = c as u32;
    u >= 0x2E80 && (u <= 0x9FFF || (0xAC00..=0xD7A3).contains(&u) || (0xF900..=0xFAFF).contains(&u) || (0xFF00..=0xFFEF).contains(&u) || (0x1F000..=0x1FAFF).contains(&u) || (0x20000..=0x3FFFF).contains(&u))
}

// 行頭に置かない字
fn no_start(c: char) -> bool {
    matches!(
        c,
        '、' | '。' | '，' | '．' | '・' | '：' | '；' | '？' | '！' | '）' | '〕' | '］' | '｝' | '〉' | '》' | '」' | '』' | '】'
            | 'ー' | '々' | '〜' | '…' | '‥' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ァ' | 'ィ'
            | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | ')' | ']' | '}' | ',' | '.' | '!' | '?' | ':' | ';' | '”' | '’'
            | '％' | '%'
    )
}

// strict でだけ行頭に置かない字（小さい仮名と長音）
fn small_kana(c: char) -> bool {
    matches!(c, 'ー' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ')
}

// 行末に置かない字
fn no_end(c: char) -> bool {
    matches!(c, '（' | '〔' | '［' | '｛' | '〈' | '《' | '「' | '『' | '【' | '(' | '[' | '{' | '“' | '‘')
}

/// 前の字 p とひとまとまりで、間を分けない字か（重ねる印、絵文字の続き、旗の 2 字め）
pub(crate) fn glued(p: char, c: char) -> bool {
    if (c as u32) < 0x300 && (p as u32) < 0x300 {
        return false;
    }
    let flag = |c: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    p == '\u{200d}' || flag(p) && flag(c)
        || matches!(c, '\u{300}'..='\u{36f}' | '\u{591}'..='\u{5bd}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{e31}' | '\u{e33}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}'
            | '\u{200c}' | '\u{200d}' | '\u{20e3}' | '\u{fe0e}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// 描かないが、前後の字の形を決めるので残す字
pub(crate) fn shapes_neighbors(p: char, c: char) -> bool {
    match c {
        '\u{fe0e}' | '\u{fe0f}' => !p.is_ascii_control() && p != ' ',
        '\u{200c}' | '\u{200d}' => ('\u{620}'..='\u{6ff}').contains(&p) || p as u32 >= 0x2600 || p == '\u{fe0f}',
        _ => false,
    }
}

// タイの字。語の切れ目は辞書がないと分からないので、字のまとまりの間で折る（CSS Text 3 の 5.1）
fn thai_break(p: char, c: char) -> bool {
    let thai = |c: char| ('\u{e01}'..='\u{e5b}').contains(&c);
    thai(p) && thai(c) && !('\u{e40}'..='\u{e44}').contains(&p) && !matches!(c, '\u{e2f}' | '\u{e30}' | '\u{e32}' | '\u{e45}' | '\u{e46}' | '\u{e4f}' | '\u{e5a}' | '\u{e5b}')
}

/// 前後の字とまとめて形と幅が決まる字（右から左の字、タイの字、絵文字とその続き）
#[inline]
pub(crate) fn complex(c: char) -> bool {
    c >= '\u{590}'
        && matches!(c, '\u{590}'..='\u{7ff}' | '\u{e01}'..='\u{e5b}' | '\u{200c}' | '\u{200d}' | '\u{20e3}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe0e}' | '\u{fe0f}'
            | '\u{fe70}'..='\u{fefc}' | '\u{1f000}'..='\u{1faff}')
}

/// p と c の間で折り返せるか（空白以外の字どうし）
#[inline]
pub(crate) fn can_break(p: char, c: char, flags: u16) -> bool {
    if (p as u32) < 0x2E80 && (c as u32) < 0x2E80 {
        // 語の途中のハイフンの後
        return p == '-' && c.is_ascii_alphabetic();
    }
    if flags & F_KEEP != 0 || glued(p, c) {
        return false;
    }
    if thai_break(p, c) {
        return true;
    }
    (is_cjk(p) || is_cjk(c)) && !(no_start(c) && (flags & F_STRICT != 0 || !small_kana(c))) && !no_end(p)
}

#[inline]
pub(crate) fn transform(c: char, t: TextTransform, prev: char) -> char {
    match t {
        TextTransform::None => c,
        TextTransform::Uppercase => upper(c),
        TextTransform::Lowercase => {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) => x,
                _ => c,
            }
        }
        TextTransform::Capitalize => {
            if prev == '\0' || prev == ' ' {
                upper(c)
            } else {
                c
            }
        }
    }
}

fn upper(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn push_num(out: &mut String, mut n: u32) {
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    for &b in &buf[i..] {
        out.push(b as char);
    }
}

/// counter() の文字（点なし）。記号の書式は記号の字
pub(crate) fn counter_str(ty: ListStyleType, n: i32, out: &mut String) {
    use ListStyleType::*;
    match ty {
        Disc => out.push('\u{2022}'),
        Circle => out.push('\u{25E6}'),
        Square => out.push('\u{25AA}'),
        DisclosureOpen => out.push('\u{25BE}'),
        DisclosureClosed => out.push('\u{25B8}'),
        None => {}
        LowerAlpha | UpperAlpha | LowerGreek if n >= 1 => {
            let base = if ty == UpperAlpha { b'A' } else { b'a' };
            let mut buf = [0u8; 8];
            let mut i = buf.len();
            let mut v = n as u32;
            while v > 0 && i > 0 {
                v -= 1;
                i -= 1;
                buf[i] = base + (v % 26) as u8;
                v /= 26;
            }
            for &b in &buf[i..] {
                out.push(b as char);
            }
        }
        LowerRoman | UpperRoman if (1..4000).contains(&n) => {
            const T: [(u32, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let mut v = n as u32;
            for (k, s) in T {
                while v >= k {
                    v -= k;
                    for ch in s.chars() {
                        out.push(if ty == UpperRoman { ch.to_ascii_uppercase() } else { ch });
                    }
                }
            }
        }
        _ => {
            if n < 0 {
                out.push('-');
            }
            if ty == DecimalLeadingZero && n.unsigned_abs() < 10 {
                out.push('0');
            }
            push_num(out, n.unsigned_abs());
        }
    }
}

/// 描かない文字（Default_Ignorable_Code_Point。折る所を作る U+200B は別に見る）
pub(crate) fn invisible(c: char) -> bool {
    c >= '\u{ad}'
        && matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200c}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// 縦中横の並びの、描く字
pub(crate) struct Combined {
    pub ch: char,
    /// もとの文字列の番号と、その中の位置（UTF-16）
    pub part: usize,
    pub at: u32,
}

/// 続く文字列 run から、縦中横の並びを作る。行の中で 1 字として扱うので、改行はなく、
/// まとめる空白は両端に残らない。空なら、空白だけの並び
pub(crate) fn combined<'s>(run: impl Iterator<Item = &'s str>, collapse: bool, breaks: bool, t: TextTransform) -> Vec<Combined> {
    let mut out: Vec<Combined> = Vec::new();
    let mut prev = '\0';
    let chars = run.enumerate().flat_map(|(part, s)| {
        s.chars().scan(0, move |next, c| {
            let at = *next;
            *next += c.len_utf16() as u32;
            Some((part, at, c))
        })
    });
    for (part, at, c) in chars {
        let c = match c {
            '\r' | '\x0c' | '\u{200b}' if !collapse => continue,
            '\n' if breaks => continue,
            ' ' | '\t' | '\n' | '\r' | '\x0c' if collapse && matches!(prev, '\0' | ' ') => continue,
            ' ' | '\t' | '\n' | '\r' | '\x0c' => ' ',
            '\u{200b}' => continue,
            c if invisible(c) && !shapes_neighbors(prev, c) => continue,
            c => transform(c, t, prev),
        };
        out.push(Combined { ch: c, part, at });
        prev = c;
    }
    if collapse && prev == ' ' {
        out.pop();
    }
    if out.len() > 1 {
        // 2 字以上なら、全角の字はもとの幅の字にする（CSS Writing Modes 4 §9.1.3.1）
        for Combined { ch, .. } in &mut out {
            if let '\u{ff01}'..='\u{ff5e}' = *ch {
                *ch = char::from_u32(*ch as u32 - 0xfee0).unwrap_or(*ch);
            }
        }
    }
    out
}

/// text-spacing-trim で詰める全角約物の種類（1 開き、2 閉じ、3 中点、4 全角空白、0 それ以外）
pub(crate) fn trim_class(c: char) -> u8 {
    match c {
        '\u{3008}' | '\u{300a}' | '\u{300c}' | '\u{300e}' | '\u{3010}' | '\u{3014}' | '\u{3016}' | '\u{3018}' | '\u{301a}' | '\u{301d}' | '\u{ff08}'
        | '\u{ff3b}' | '\u{ff5b}' | '\u{ff5f}' => 1,
        '\u{3001}' | '\u{3002}' | '\u{3009}' | '\u{300b}' | '\u{300d}' | '\u{300f}' | '\u{3011}' | '\u{3015}' | '\u{3017}' | '\u{3019}' | '\u{301b}'
        | '\u{301e}' | '\u{301f}' | '\u{ff09}' | '\u{ff0c}' | '\u{ff0e}' | '\u{ff3d}' | '\u{ff5d}' | '\u{ff60}' => 2,
        '\u{30fb}' => 3,
        '\u{3000}' => 4,
        _ => 0,
    }
}

/// 和文などの字を含むか
pub(crate) fn japanese(s: &str) -> bool {
    s.chars().any(|c| c >= '\u{2e80}')
}

/// Unicode の句読点（一般カテゴリが P* の字）の範囲
#[rustfmt::skip]
static PUNCT: [(u32, u32); 185] = [
    (0x21, 0x23), (0x25, 0x2A), (0x2C, 0x2F), (0x3A, 0x3B), (0x3F, 0x40), (0x5B, 0x5D), (0x5F, 0x5F), (0x7B, 0x7B), (0x7D, 0x7D), (0xA1, 0xA1),
    (0xA7, 0xA7), (0xAB, 0xAB), (0xB6, 0xB7), (0xBB, 0xBB), (0xBF, 0xBF), (0x37E, 0x37E), (0x387, 0x387), (0x55A, 0x55F), (0x589, 0x58A),
    (0x5BE, 0x5BE), (0x5C0, 0x5C0), (0x5C3, 0x5C3), (0x5C6, 0x5C6), (0x5F3, 0x5F4), (0x609, 0x60A), (0x60C, 0x60D), (0x61B, 0x61B), (0x61E, 0x61F),
    (0x66A, 0x66D), (0x6D4, 0x6D4), (0x700, 0x70D), (0x7F7, 0x7F9), (0x830, 0x83E), (0x85E, 0x85E), (0x964, 0x965), (0x970, 0x970), (0x9FD, 0x9FD),
    (0xA76, 0xA76), (0xAF0, 0xAF0), (0xC77, 0xC77), (0xC84, 0xC84), (0xDF4, 0xDF4), (0xE4F, 0xE4F), (0xE5A, 0xE5B), (0xF04, 0xF12), (0xF14, 0xF14),
    (0xF3A, 0xF3D), (0xF85, 0xF85), (0xFD0, 0xFD4), (0xFD9, 0xFDA), (0x104A, 0x104F), (0x10FB, 0x10FB), (0x1360, 0x1368), (0x1400, 0x1400),
    (0x166E, 0x166E), (0x169B, 0x169C), (0x16EB, 0x16ED), (0x1735, 0x1736), (0x17D4, 0x17D6), (0x17D8, 0x17DA), (0x1800, 0x180A), (0x1944, 0x1945),
    (0x1A1E, 0x1A1F), (0x1AA0, 0x1AA6), (0x1AA8, 0x1AAD), (0x1B5A, 0x1B60), (0x1BFC, 0x1BFF), (0x1C3B, 0x1C3F), (0x1C7E, 0x1C7F), (0x1CC0, 0x1CC7),
    (0x1CD3, 0x1CD3), (0x2010, 0x2027), (0x2030, 0x2043), (0x2045, 0x2051), (0x2053, 0x205E), (0x207D, 0x207E), (0x208D, 0x208E), (0x2308, 0x230B),
    (0x2329, 0x232A), (0x2768, 0x2775), (0x27C5, 0x27C6), (0x27E6, 0x27EF), (0x2983, 0x2998), (0x29D8, 0x29DB), (0x29FC, 0x29FD), (0x2CF9, 0x2CFC),
    (0x2CFE, 0x2CFF), (0x2D70, 0x2D70), (0x2E00, 0x2E2E), (0x2E30, 0x2E4F), (0x2E52, 0x2E52), (0x3001, 0x3003), (0x3008, 0x3011), (0x3014, 0x301F),
    (0x3030, 0x3030), (0x303D, 0x303D), (0x30A0, 0x30A0), (0x30FB, 0x30FB), (0xA4FE, 0xA4FF), (0xA60D, 0xA60F), (0xA673, 0xA673), (0xA67E, 0xA67E),
    (0xA6F2, 0xA6F7), (0xA874, 0xA877), (0xA8CE, 0xA8CF), (0xA8F8, 0xA8FA), (0xA8FC, 0xA8FC), (0xA92E, 0xA92F), (0xA95F, 0xA95F), (0xA9C1, 0xA9CD),
    (0xA9DE, 0xA9DF), (0xAA5C, 0xAA5F), (0xAADE, 0xAADF), (0xAAF0, 0xAAF1), (0xABEB, 0xABEB), (0xFD3E, 0xFD3F), (0xFE10, 0xFE19), (0xFE30, 0xFE52),
    (0xFE54, 0xFE61), (0xFE63, 0xFE63), (0xFE68, 0xFE68), (0xFE6A, 0xFE6B), (0xFF01, 0xFF03), (0xFF05, 0xFF0A), (0xFF0C, 0xFF0F), (0xFF1A, 0xFF1B),
    (0xFF1F, 0xFF20), (0xFF3B, 0xFF3D), (0xFF3F, 0xFF3F), (0xFF5B, 0xFF5B), (0xFF5D, 0xFF5D), (0xFF5F, 0xFF65), (0x10100, 0x10102),
    (0x1039F, 0x1039F), (0x103D0, 0x103D0), (0x1056F, 0x1056F), (0x10857, 0x10857), (0x1091F, 0x1091F), (0x1093F, 0x1093F), (0x10A50, 0x10A58),
    (0x10A7F, 0x10A7F), (0x10AF0, 0x10AF6), (0x10B39, 0x10B3F), (0x10B99, 0x10B9C), (0x10EAD, 0x10EAD), (0x10F55, 0x10F59), (0x11047, 0x1104D),
    (0x110BB, 0x110BC), (0x110BE, 0x110C1), (0x11140, 0x11143), (0x11174, 0x11175), (0x111C5, 0x111C8), (0x111CD, 0x111CD), (0x111DB, 0x111DB),
    (0x111DD, 0x111DF), (0x11238, 0x1123D), (0x112A9, 0x112A9), (0x1144B, 0x1144F), (0x1145A, 0x1145B), (0x1145D, 0x1145D), (0x114C6, 0x114C6),
    (0x115C1, 0x115D7), (0x11641, 0x11643), (0x11660, 0x1166C), (0x1173C, 0x1173E), (0x1183B, 0x1183B), (0x11944, 0x11946), (0x119E2, 0x119E2),
    (0x11A3F, 0x11A46), (0x11A9A, 0x11A9C), (0x11A9E, 0x11AA2), (0x11C41, 0x11C45), (0x11C70, 0x11C71), (0x11EF7, 0x11EF8), (0x11FFF, 0x11FFF),
    (0x12470, 0x12474), (0x16A6E, 0x16A6F), (0x16AF5, 0x16AF5), (0x16B37, 0x16B3B), (0x16B44, 0x16B44), (0x16E97, 0x16E9A), (0x16FE2, 0x16FE2),
    (0x1BC9F, 0x1BC9F), (0x1DA87, 0x1DA8B), (0x1E95E, 0x1E95F),
];

fn is_punct(c: char) -> bool {
    let c = c as u32;
    PUNCT.binary_search_by(|&(a, b)| if b < c { core::cmp::Ordering::Less } else if a > c { core::cmp::Ordering::Greater } else { core::cmp::Ordering::Equal }).is_ok()
}

/// ::first-letter に入る範囲（バイト）: 前の句読点・最初の文字・後ろの句読点（開き括弧とダッシュは除く）
pub(crate) fn first_letter(s: &str) -> Option<(usize, usize)> {
    let start = s.len() - s.trim_start_matches(|c: char| c.is_ascii_whitespace()).len();
    let rest = &s[start..];
    let head = rest.len() - rest.trim_start_matches(is_punct).len();
    let mut chars = rest[head..].char_indices();
    let (_, first) = chars.next()?;
    // 制御文字（U+000B など）は CSS の空白ではなく、見える字として扱う
    if first.is_whitespace() && !first.is_control() {
        return None;
    }
    let mut end = start + head + first.len_utf8();
    let mark = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{3099}' | '\u{309a}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}');
    let mut closing = false;
    for (_, c) in chars {
        if !closing && mark(c) {
        } else if is_punct(c) && !matches!(c, '(' | '[' | '{' | '-' | '‘' | '‚' | '“' | '„' | '\u{2010}'..='\u{2015}' | '「' | '『' | '（' | '【' | '〈' | '《' | '〔') {
            closing = true;
        } else {
            break;
        }
        end += c.len_utf8();
    }
    Some((start, end))
}
