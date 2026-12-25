// 字の種類。どのファイルから引くか、前後の字とまとめて形を決めるか、右から書くか
use alloc::vec::Vec;

/// 内蔵のフォントのうち、sans.ttf にない字を引くもの。字が出てきたときに読む
pub(crate) const EXTRAS: [&str; 6] = ["emoji.ttf", "hangul.ttf", "arabic.ttf", "hebrew.ttf", "thai.ttf", "symbols.ttf"];
pub(crate) const EMOJI: usize = 0;

/// c を引く EXTRAS の番号
pub(crate) fn extra(c: char) -> Option<usize> {
    Some(match c as u32 {
        0x1100..=0x11FF | 0x3131..=0x318E | 0xAC00..=0xD7A3 => 1,
        0x600..=0x6FF | 0x750..=0x77F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFC => 2,
        0x591..=0x5F4 | 0x20AA | 0xFB1D..=0xFB4F => 3,
        0xE01..=0xE5B => 4,
        0x1F000..=0x1FAFF => EMOJI,
        _ if emoji_look(c) => EMOJI,
        0x2190..=0x23FF | 0x2460..=0x27BF | 0x2900..=0x297F | 0x2B00..=0x2BFF => 5,
        _ => return None,
    })
}

/// 何もつけなくても絵文字として出す字（Emoji_Presentation）
#[rustfmt::skip]
pub(crate) fn emoji_look(c: char) -> bool {
    match c as u32 {
        0x1F170 | 0x1F171 | 0x1F17E | 0x1F17F | 0x1F202 | 0x1F237 => false,
        0x1F000..=0x1FAFF => true,
        c => matches!(c, 0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE | 0x2614 | 0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693
            | 0x26A1 | 0x26AA | 0x26AB | 0x26BD | 0x26BE | 0x26C4 | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2 | 0x26F3 | 0x26F5 | 0x26FA | 0x26FD
            | 0x2705 | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C
            | 0x2B50 | 0x2B55),
    }
}

/// 前後の字を見て形や位置を決める字（アラビア・ヘブライ・タイの字、絵文字の並び）を含みうるか
pub(crate) fn complex(text: &str) -> bool {
    let b = text.as_bytes();
    // UTF-8 の先頭の byte だけで見分ける（U+0590〜07FF、U+0Exx、U+200C〜200F、U+20E3、U+FBxx〜FExx、U+1F000 から）
    b.iter().enumerate().any(|(i, &c)| match c {
        0xD6..=0xDF | 0xF0 => true,
        0xE0 => matches!(b.get(i + 1), Some(0xB8 | 0xB9)),
        0xE2 => matches!((b.get(i + 1), b.get(i + 2)), (Some(0x80), Some(0x8C | 0x8D)) | (Some(0x83), Some(0xA3))),
        0xEF => matches!(b.get(i + 1), Some(0xAC..=0xBB)),
        _ => false,
    })
}

/// 右から左へ書く字
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x5BE | 0x5C0 | 0x5C3 | 0x5D0..=0x5F4 | 0x608 | 0x60B | 0x60D | 0x61B..=0x64A | 0x66D..=0x66F | 0x671..=0x6D5 | 0x6E5 | 0x6E6
        | 0x6EE | 0x6EF | 0x6FA..=0x710 | 0x712..=0x72F | 0x74D..=0x7A5 | 0x7B1..=0x7EA | 0x7F4 | 0x7F5 | 0x7FA..=0x815 | 0x81A | 0x824 | 0x828
        | 0x840..=0x858 | 0x85E..=0x88E | 0x8A0..=0x8C9 | 0xFB1D | 0xFB1F..=0xFB28 | 0xFB2A..=0xFD3D | 0xFD50..=0xFDFC | 0xFE70..=0xFEFC)
}

/// 右から左へ描く文字列か。layout は、向きの違う字を別の文字列に分けて渡す
pub fn rtl(text: &str) -> bool {
    text.bytes().any(|b| matches!(b, 0xD6..=0xDF | 0xE0 | 0xEF)) && text.chars().any(is_rtl)
}

/// 右から左の字を含む text の字を、左から並べる順の番号。chars は書いてある順の字。
/// 左から右の字が混じっていれば左から右の文字列とし、向きの違う続きをまとめて逆に置く
pub(crate) fn visual(chars: &[char]) -> Vec<usize> {
    let dir = |c: char| if is_rtl(c) { Some(true) } else if c.is_alphanumeric() { Some(false) } else { None };
    let base = !chars.iter().any(|&c| c.is_alphabetic() && !is_rtl(c));
    let mut flows: Vec<bool> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        flows.push(dir(c).unwrap_or_else(|| {
            let before = flows.last().copied().unwrap_or(base);
            let after = chars[i..].iter().find_map(|&c| dir(c)).unwrap_or(base);
            if before == after || is_mark(c) { before } else { base }
        }));
    }
    let mut at: Vec<usize> = (0..chars.len()).collect();
    for run in at.chunk_by_mut(|&a, &b| flows[a] == flows[b]) {
        if flows[run[0]] != base {
            run.reverse();
        }
    }
    if base {
        at.reverse();
    }
    at
}

fn mirror(c: char) -> char {
    const PAIRS: [(char, char); 8] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»'), ('‹', '›'), ('≤', '≥'), ('（', '）')];
    PAIRS.iter().find_map(|&(a, b)| if c == a { Some(b) } else if c == b { Some(a) } else { None }).unwrap_or(c)
}

/// 前の字に重ねる印
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x591..=0x5BD | 0x5BF | 0x5C1 | 0x5C2 | 0x5C4 | 0x5C5 | 0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6DC
        | 0x6DF..=0x6E4 | 0x6E7 | 0x6E8 | 0x6EA..=0x6ED)
}

// アラビア文字の形の並び（単独の形, 後ろともつながるか）。続きは、終わり・始め・中の順
#[rustfmt::skip]
const FORMS: [(u16, u16, bool); 57] = [
    (0x621, 0xFE80, false), (0x622, 0xFE81, false), (0x623, 0xFE83, false), (0x624, 0xFE85, false), (0x625, 0xFE87, false), (0x626, 0xFE89, true),
    (0x627, 0xFE8D, false), (0x628, 0xFE8F, true), (0x629, 0xFE93, false), (0x62A, 0xFE95, true), (0x62B, 0xFE99, true), (0x62C, 0xFE9D, true),
    (0x62D, 0xFEA1, true), (0x62E, 0xFEA5, true), (0x62F, 0xFEA9, false), (0x630, 0xFEAB, false), (0x631, 0xFEAD, false), (0x632, 0xFEAF, false),
    (0x633, 0xFEB1, true), (0x634, 0xFEB5, true), (0x635, 0xFEB9, true), (0x636, 0xFEBD, true), (0x637, 0xFEC1, true), (0x638, 0xFEC5, true),
    (0x639, 0xFEC9, true), (0x63A, 0xFECD, true), (0x641, 0xFED1, true), (0x642, 0xFED5, true), (0x643, 0xFED9, true), (0x644, 0xFEDD, true),
    (0x645, 0xFEE1, true), (0x646, 0xFEE5, true), (0x647, 0xFEE9, true), (0x648, 0xFEED, false), (0x649, 0xFEEF, false), (0x64A, 0xFEF1, true),
    (0x671, 0xFB50, false), (0x679, 0xFB66, true), (0x67A, 0xFB5E, true), (0x67B, 0xFB52, true), (0x67E, 0xFB56, true), (0x67F, 0xFB62, true),
    (0x683, 0xFB76, true), (0x684, 0xFB72, true), (0x686, 0xFB7A, true), (0x688, 0xFB88, false), (0x691, 0xFB8C, false), (0x698, 0xFB8A, false),
    (0x6A4, 0xFB6A, true), (0x6A9, 0xFB8E, true), (0x6AF, 0xFB92, true), (0x6BA, 0xFB9E, false), (0x6BE, 0xFBAA, true), (0x6C1, 0xFBA6, true),
    (0x6C0, 0xFBA4, false), (0x6CC, 0xFBFC, true), (0x6D2, 0xFBAE, false),
];

fn form(c: char) -> Option<(u32, bool)> {
    FORMS.iter().find(|f| f.0 as u32 == c as u32).map(|f| (f.1 as u32, f.2))
}

/// 描く字の 1 つ。c は形を選んだ後の字、plain はもとの字
#[derive(Clone, Copy)]
pub(crate) struct Letter {
    pub c: char,
    pub plain: char,
    /// 前の字にまとめた（描かない）
    pub joined: bool,
    /// 絵文字のフォントから先に引く
    pub emoji: bool,
}

/// text の字の形を、前後の字から選ぶ。並びはもとのまま
pub(crate) fn letters(text: &str) -> Vec<Letter> {
    let mut out: Vec<Letter> = text.chars().map(|c| Letter { c, plain: c, joined: false, emoji: emoji_look(c) }).collect();
    let rtl = rtl(text);
    for i in 0..out.len() {
        let c = out[i].plain;
        if rtl {
            out[i].c = mirror(c);
        }
        // 絵文字の並び（異体字セレクタ、囲み、つなぎの後）
        if matches!(c, '\u{fe0f}' | '\u{20e3}' | '\u{200d}') && i > 0 && !is_rtl(out[i - 1].plain) {
            out[i].emoji = c == '\u{fe0f}' || out[i - 1].emoji || c == '\u{20e3}';
            if c != '\u{200d}' {
                out[i - 1].emoji = true;
            } else if let Some(next) = out.get_mut(i + 1) {
                next.emoji = true;
            }
        }
        if matches!(c, '\u{fe0e}') && i > 0 {
            out[i - 1].emoji = false;
        }
        if !(0x621..=0x6D2).contains(&(c as u32)) || out[i].joined {
            continue;
        }
        let Some((base, dual)) = form(c) else { continue };
        let near = |mut k: usize, step: isize| -> Option<usize> {
            loop {
                k = k.checked_add_signed(step)?;
                if !is_mark(out.get(k)?.plain) {
                    return Some(k);
                }
            }
        };
        let glue = |c: char| c == '\u{640}' || c == '\u{200d}';
        // 前がつながる字か（ラムとアレフをまとめた字は、後ろにつながらない）
        let before = near(i, -1).is_some_and(|k| glue(out[k].plain) || !out[k].joined && form(out[k].plain).is_some_and(|f| f.1));
        let next = near(i, 1);
        if c == '\u{644}'
            && let Some(k) = next
            && let Some(lam) = match out[k].plain {
                '\u{622}' => Some(0xFEF5),
                '\u{623}' => Some(0xFEF7),
                '\u{625}' => Some(0xFEF9),
                '\u{627}' => Some(0xFEFB),
                _ => None,
            }
        {
            out[i].c = char::from_u32(lam + before as u32).unwrap_or(c);
            out[k].joined = true;
            continue;
        }
        let after = dual && next.is_some_and(|k| glue(out[k].plain) || form(out[k].plain).is_some_and(|f| f.0 != 0xFE80));
        let shape = before as u32 + 2 * after as u32;
        out[i].c = if c == '\u{621}' { c } else { char::from_u32(base + shape).unwrap_or(c) };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaped(s: &str) -> Vec<u32> {
        letters(s).iter().filter(|l| !l.joined).map(|l| l.c as u32).collect()
    }

    #[test]
    fn arabic_letters_join() {
        // سلام: 始めのシーン、中のラムとアレフの組、単独のミーム
        assert_eq!(shaped("سلام"), [0xFEB3, 0xFEFC, 0xFEE1]);
        assert_eq!(shaped("بيت"), [0xFE91, 0xFEF4, 0xFE96]);
        // 印は、つながりを切らない
        assert_eq!(shaped("بَت"), [0xFE91, 0x64E, 0xFE96]);
        assert_eq!(shaped("(ד"), [')' as u32, 0x5D3]);
        let seen = |s: &str| {
            let chars: Vec<char> = s.chars().collect();
            visual(&chars).into_iter().map(|i| chars[i]).collect::<String>()
        };
        assert_eq!(seen("אב 12 גד"), "דג 12 בא");
        assert_eq!(seen("ab אב cd"), "ab בא cd");
    }

    #[test]
    fn marks_and_sequences_are_complex() {
        assert!(["א", "ا", "ก", "👍", "❤\u{fe0f}", "1\u{fe0f}\u{20e3}"].iter().all(|s| complex(s)));
        assert!(!["日本語、（）", "abc é ½ “x”", "한글", "①★→"].iter().any(|s| complex(s)));
    }
}
