//! 右から左へ書く字のある行の並べ方（UAX #9）。段落ではなく行ごとに、行の向きを基にして決める。
//! 向きを指定する制御文字と unicode-bidi は見ない
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Class {
    L,
    R,
    /// アラビア文字
    Al,
    /// 算用数字
    En,
    /// アラビアの数字
    An,
    /// 数字の間の + と -
    Es,
    /// 数字に付く記号（% や通貨）
    Et,
    /// 数字の区切り
    Cs,
    /// 前の字に重ねる印
    Nsm,
    /// 空白
    Ws,
    /// ほかの記号
    On,
}

pub(crate) fn class(c: char) -> Class {
    use Class::*;
    match c {
        '0'..='9' | '\u{6f0}'..='\u{6f9}' | '\u{ff10}'..='\u{ff19}' => En,
        'A'..='Z' | 'a'..='z' => L,
        ' ' | '\t' | '\u{2000}'..='\u{200a}' | '\u{3000}' => Ws,
        '+' | '-' => Es,
        '#' | '$' | '%' | '\u{a2}'..='\u{a5}' | '\u{b0}' | '\u{b1}' | '\u{66a}' | '\u{20a0}'..='\u{20cf}' | '\u{2030}'..='\u{2034}' => Et,
        ',' | '.' | '/' | ':' | '\u{a0}' | '\u{60c}' | '\u{202f}' => Cs,
        '\u{aa}' | '\u{b5}' | '\u{ba}' => L,
        '!'..='~' | '\u{a1}'..='\u{bf}' | '\u{d7}' | '\u{f7}' => On,
        '\u{300}'..='\u{36f}' | '\u{591}'..='\u{5bd}' | '\u{5bf}' | '\u{5c1}' | '\u{5c2}' | '\u{5c4}' | '\u{5c5}' | '\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}'
        | '\u{670}' | '\u{6d6}'..='\u{6dc}' | '\u{6df}'..='\u{6e4}' | '\u{6e7}' | '\u{6e8}' | '\u{6ea}'..='\u{6ed}' | '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' => Nsm,
        '\u{660}'..='\u{669}' | '\u{66b}' | '\u{66c}' | '\u{6dd}' => An,
        '\u{590}'..='\u{5ff}' | '\u{7c0}'..='\u{85f}' | '\u{fb1d}'..='\u{fb4f}' => R,
        '\u{600}'..='\u{7bf}' | '\u{860}'..='\u{8ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' => Al,
        '\u{2010}'..='\u{2027}' | '\u{2035}'..='\u{205e}' | '\u{2190}'..='\u{2bff}' | '\u{3001}'..='\u{3004}' | '\u{3008}'..='\u{3020}' | '\u{30fb}' | '\u{ff01}'..='\u{ff0f}'
        | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' | '\u{ff5b}'..='\u{ff65}' | '\u{1f000}'..='\u{1faff}' => On,
        _ => L,
    }
}

/// 行を並べ替えることになる字
pub(crate) fn rtl(c: char) -> bool {
    matches!(class(c), Class::R | Class::Al | Class::An)
}

/// 字の並びの深さ。偶数は左から右、奇数は右から左。rtl は行の向き
pub(crate) fn levels(mut c: Vec<Class>, rtl: bool) -> Vec<u8> {
    use Class::*;
    let base = rtl as u8;
    let edge = if rtl { R } else { L };
    let n = c.len();
    let spaces: Vec<bool> = c.iter().map(|&c| c == Ws).collect();
    // W1〜W3: 印は前の字に、アラビア文字の後の数字はアラビアの数字にそろえる
    let (mut prev, mut strong) = (edge, edge);
    for v in c.iter_mut() {
        if *v == Nsm {
            *v = prev;
        }
        prev = *v;
        match *v {
            L | R | Al => strong = *v,
            En if strong == Al => *v = An,
            _ => {}
        }
        if *v == Al {
            *v = R;
        }
    }
    // W4〜W6: 数字の区切りと、数字に付く記号
    for i in 1..n.saturating_sub(1) {
        let (a, b) = (c[i - 1], c[i + 1]);
        if a == b && (c[i] == Es && a == En || c[i] == Cs && matches!(a, En | An)) {
            c[i] = a;
        }
    }
    let mut i = 0;
    while i < n {
        if c[i] != Et {
            i += 1;
            continue;
        }
        let end = (i..n).find(|&k| c[k] != Et).unwrap_or(n);
        let number = i > 0 && c[i - 1] == En || end < n && c[end] == En;
        c[i..end].fill(if number { En } else { On });
        i = end;
    }
    // W7: 左から右の字の後の数字は、その字と同じ向き
    let mut strong = edge;
    for v in c.iter_mut() {
        match *v {
            L | R => strong = *v,
            En if strong == L => *v = L,
            Es | Cs => *v = On,
            _ => {}
        }
    }
    // N1・N2: 記号は、両側が同じ向きならその向き、違えば行の向き
    let side = |c: Class| if c == L { L } else { R };
    let mut i = 0;
    while i < n {
        if !matches!(c[i], Ws | On) {
            i += 1;
            continue;
        }
        let end = (i..n).find(|&k| !matches!(c[k], Ws | On)).unwrap_or(n);
        let before = if i > 0 { side(c[i - 1]) } else { edge };
        let after = if end < n { side(c[end]) } else { edge };
        c[i..end].fill(if before == after { before } else { edge });
        i = end;
    }
    let mut out: Vec<u8> = c
        .iter()
        .map(|c| match (c, rtl) {
            (L, false) => 0,
            (L, true) | (En | An, _) => 2,
            _ => 1,
        })
        .collect();
    // L1: 行末の空白は行の向き
    for i in (0..n).rev() {
        if !spaces[i] {
            break;
        }
        out[i] = base;
    }
    out
}

/// 右から左の並びの中の括弧。UTF-8 の長さは変わらない
pub(crate) fn mirror(c: char) -> char {
    const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»'), ('‹', '›')];
    PAIRS.iter().find_map(|&(a, b)| if c == a { Some(b) } else if c == b { Some(a) } else { None }).unwrap_or(c)
}

/// 左から並べる順の番号
pub(crate) fn order(levels: &[u8]) -> Vec<usize> {
    let mut at: Vec<usize> = (0..levels.len()).collect();
    for level in (1..=levels.iter().copied().max().unwrap_or(0)).rev() {
        for run in at.chunk_by_mut(|&a, &b| (levels[a] >= level) == (levels[b] >= level)) {
            if levels[run[0]] >= level {
                run.reverse();
            }
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    fn seen(s: &str, rtl: bool) -> String {
        let chars: Vec<char> = s.chars().collect();
        order(&levels(chars.iter().map(|&c| class(c)).collect(), rtl)).into_iter().map(|i| chars[i]).collect()
    }

    #[test]
    fn mixed_directions() {
        assert_eq!(seen("abc אבג def", false), "abc גבא def");
        assert_eq!(seen("אבג abc דהו", true), "והד abc גבא");
        assert_eq!(seen("אבג 12.5% דהו!", true), "!והד 12.5% גבא");
        assert_eq!(seen("אבג, abc.", false), "גבא, abc.");
        assert_eq!(seen("abc.", true), ".abc");
        assert_eq!(seen("ابج 12 abc", true), "abc 12 جبا");
    }
}
