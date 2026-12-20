//! ドメイン名の ASCII 化（UTS #46 の Processing と ToASCII。WHATWG URL の domain to ASCII）
//!
//! CheckHyphens=false・CheckBidi・CheckJoiners・UseSTD3ASCIIRules=false・Nontransitional・VerifyDnsLength=false。
//! 表は `idna_data.rs`（範囲の表。先頭の位置で二分探索する）。

use alloc::string::String;
use alloc::vec::Vec;

use crate::idna_data::*;

/// 範囲の表の値（先頭が cp 以下で最後のもの）
fn run(table: &[u32], shift: u32, cp: u32) -> u32 {
    let i = table.partition_point(|&e| (e >> shift) <= cp);
    table[i - 1] & ((1 << shift) - 1)
}

fn status_index(cp: u32) -> usize {
    STATUS.partition_point(|&e| (e >> 3) <= cp) - 1
}

enum Status {
    Valid,
    Ignored,
    Disallowed,
    Mapped(Option<char>, &'static str),
}

fn status(cp: u32) -> Status {
    let i = status_index(cp);
    let e = STATUS[i];
    let (kind, start, arg) = (e & 7, e >> 3, STATUS_ARG[i]);
    match kind {
        0 => Status::Valid,
        1 => Status::Ignored,
        2 => Status::Disallowed,
        3 => Status::Mapped(char::from_u32((cp as i64 + arg as i32 as i64) as u32), ""),
        5 => {
            if (cp - start) % 2 == 0 {
                Status::Mapped(char::from_u32((cp as i64 + arg as i32 as i64) as u32), "")
            } else {
                Status::Valid
            }
        }
        _ => {
            let (off, len) = ((arg >> 8) as usize, (arg & 255) as usize);
            Status::Mapped(None, &MAP_POOL[off..off + len])
        }
    }
}

fn is_valid(c: char) -> bool {
    matches!(status(c as u32), Status::Valid)
}

fn ccc(c: char) -> u32 {
    run(&CCC, 8, c as u32)
}

// ---- 正規化（NFC） ----

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

fn decompose(c: char, out: &mut Vec<char>) {
    let cp = c as u32;
    if (S_BASE..S_BASE + S_COUNT).contains(&cp) {
        let s = cp - S_BASE;
        out.push(char::from_u32(L_BASE + s / N_COUNT).unwrap());
        out.push(char::from_u32(V_BASE + (s % N_COUNT) / T_COUNT).unwrap());
        if s % T_COUNT != 0 {
            out.push(char::from_u32(T_BASE + s % T_COUNT).unwrap());
        }
        return;
    }
    match DECOMP.binary_search(&cp) {
        Ok(i) => {
            let a = DECOMP_ARG[i];
            let (off, len) = ((a >> 8) as usize, (a & 255) as usize);
            out.extend(DECOMP_POOL[off..off + len].chars());
        }
        Err(_) => out.push(c),
    }
}

fn compose_pair(a: char, b: char) -> Option<char> {
    let (a, b) = (a as u32, b as u32);
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return char::from_u32(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE) % T_COUNT == 0 && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return char::from_u32(a + (b - T_BASE));
    }
    COMPOSE.binary_search_by(|&(x, y, _)| (x, y).cmp(&(a, b))).ok().and_then(|i| char::from_u32(COMPOSE[i].2))
}

fn nfc(s: &[char]) -> Vec<char> {
    let mut d: Vec<char> = Vec::with_capacity(s.len());
    for &c in s {
        decompose(c, &mut d);
    }
    // 結合クラスの順に並べ替える（0 の前後では動かさない）
    let mut i = 0;
    while i < d.len() {
        if ccc(d[i]) == 0 {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < d.len() && ccc(d[j]) != 0 {
            j += 1;
        }
        d[i..j].sort_by_key(|&c| ccc(c));
        i = j;
    }
    let mut out: Vec<char> = Vec::with_capacity(d.len());
    let mut starter: Option<usize> = None;
    let mut last: i32 = -1;
    for &c in &d {
        let cc = ccc(c) as i32;
        if let Some(sp) = starter {
            let blocked = last != -1 && (last >= cc || last == 0);
            if !blocked {
                if let Some(x) = compose_pair(out[sp], c) {
                    out[sp] = x;
                    continue;
                }
            }
        }
        out.push(c);
        if cc == 0 {
            starter = Some(out.len() - 1);
            last = -1;
        } else {
            last = cc;
        }
    }
    out
}

// ---- Punycode ----

fn punycode_decode(input: &str) -> Option<Vec<char>> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    let (basic, rest) = match input.rfind('-') {
        Some(p) => (&input[..p], &input[p + 1..]),
        None => ("", input),
    };
    if !basic.is_ascii() {
        return None;
    }
    let mut out: Vec<char> = basic.chars().collect();
    let (mut n, mut i, mut bias) = (128u32, 0u32, 72u32);
    let mut it = rest.bytes().peekable();
    while it.peek().is_some() {
        let oldi = i;
        let mut w = 1u32;
        let mut k = BASE;
        loop {
            let b = it.next()?;
            let digit = match b {
                b'a'..=b'z' => b - b'a',
                b'A'..=b'Z' => b - b'A',
                b'0'..=b'9' => b - b'0' + 26,
                _ => return None,
            } as u32;
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = if k <= bias { TMIN } else if k >= bias + TMAX { TMAX } else { k - bias };
            if digit < t {
                break;
            }
            w = w.checked_mul(BASE - t)?;
            k += BASE;
        }
        let len = out.len() as u32 + 1;
        let mut delta = if oldi == 0 { (i - oldi) / 700 } else { (i - oldi) / 2 };
        delta += delta / len;
        let mut kk = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            kk += BASE;
        }
        bias = kk + (BASE - TMIN + 1) * delta / (delta + 38);
        n = n.checked_add(i / len)?;
        i %= len;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out)
}

// ---- 検証 ----

const BIDI_L: u32 = 0;
const BIDI_R: u32 = 1;
const BIDI_AL: u32 = 2;
const BIDI_AN: u32 = 3;
const BIDI_EN: u32 = 4;
const BIDI_NSM: u32 = 10;

fn bidi_class(c: char) -> u32 {
    run(&BIDI, 4, c as u32)
}

fn is_mark(c: char) -> bool {
    run(&MARK, 1, c as u32) == 1
}

/// ContextJ（ZWNJ・ZWJ の規則）
fn check_joiners(l: &[char]) -> bool {
    for (i, &c) in l.iter().enumerate() {
        if c != '\u{200c}' && c != '\u{200d}' {
            continue;
        }
        if i > 0 && ccc(l[i - 1]) == 9 {
            continue;
        }
        if c == '\u{200d}' {
            return false;
        }
        // (L|D) T* ZWNJ T* (R|D)
        let jt = |c: char| run(&JOINING, 3, c as u32);
        let mut j = i;
        let before = loop {
            if j == 0 {
                break false;
            }
            j -= 1;
            match jt(l[j]) {
                4 => continue,
                1 | 2 => break true,
                _ => break false,
            }
        };
        let mut j = i + 1;
        let after = loop {
            let Some(&n) = l.get(j) else { break false };
            match jt(n) {
                4 => j += 1,
                2 | 3 => break true,
                _ => break false,
            }
        };
        if !(before && after) {
            return false;
        }
    }
    true
}

/// RFC 5893 の Bidi の規則（ラベル 1 つ）
fn check_bidi_label(l: &[char]) -> bool {
    let Some(&first) = l.first() else { return true };
    let rtl = match bidi_class(first) {
        BIDI_R | BIDI_AL => true,
        BIDI_L => false,
        _ => return false,
    };
    let (mut has_en, mut has_an) = (false, false);
    for &c in l {
        let b = bidi_class(c);
        let ok = if rtl { matches!(b, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10) } else { matches!(b, 0 | 4 | 5 | 6 | 7 | 8 | 9 | 10) };
        if !ok {
            return false;
        }
        has_en |= b == BIDI_EN;
        has_an |= b == BIDI_AN;
    }
    let last = l.iter().rev().map(|&c| bidi_class(c)).find(|&b| b != BIDI_NSM);
    let end_ok = if rtl { matches!(last, Some(BIDI_R | BIDI_AL | BIDI_EN | BIDI_AN)) } else { matches!(last, Some(BIDI_L | BIDI_EN)) };
    end_ok && !(rtl && has_en && has_an)
}

/// 空でないラベルの検証（Validity Criteria）。decoded は Punycode から戻したラベル
fn valid_label(l: &[char], decoded: bool) -> bool {
    if decoded && nfc(l) != l {
        return false;
    }
    if l.len() >= 4 && l[..4] == ['x', 'n', '-', '-'] {
        return false;
    }
    if l.first().is_some_and(|&c| is_mark(c)) {
        return false;
    }
    l.iter().all(|&c| is_valid(c)) && check_joiners(l)
}

/// ドメインを ASCII にする。失敗は None
pub fn domain_to_ascii(domain: &str) -> Option<String> {
    // ASCII だけのドメインは小文字にするだけ（xn-- のラベルも検証しない）
    if domain.is_ascii() {
        return Some(domain.to_ascii_lowercase());
    }
    // 対応表で変換
    let mut mapped: Vec<char> = Vec::with_capacity(domain.len());
    for c in domain.chars() {
        match status(c as u32) {
            Status::Valid => mapped.push(c),
            Status::Ignored => {}
            Status::Disallowed => return None,
            Status::Mapped(Some(x), _) => mapped.push(x),
            Status::Mapped(None, s) => mapped.extend(s.chars()),
        }
    }
    let mapped = nfc(&mapped);
    let mut labels: Vec<Vec<char>> = Vec::new();
    for l in mapped.split(|&c| c == '.') {
        if l.len() >= 4 && l[..4] == ['x', 'n', '-', '-'] {
            // 非 ASCII のラベル・壊れた Punycode・検証に通らないラベルは失敗
            if !l.iter().all(|c| c.is_ascii()) {
                return None;
            }
            let s: String = l[4..].iter().collect();
            match punycode_decode(&s) {
                Some(d) if !d.is_empty() && !d.iter().all(|c| c.is_ascii()) && valid_label(&d, true) => labels.push(d),
                _ => return None,
            }
        } else {
            if !valid_label(l, false) {
                return None;
            }
            labels.push(l.to_vec());
        }
    }
    // Bidi ドメイン（R・AL・AN を含む）のラベルは Bidi の規則に従う
    let bidi_domain = labels.iter().flatten().any(|&c| matches!(bidi_class(c), BIDI_R | BIDI_AL | BIDI_AN));
    if bidi_domain && !labels.iter().all(|l| check_bidi_label(l)) {
        return None;
    }
    let mut out = String::new();
    for (i, l) in labels.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        if l.iter().all(|c| c.is_ascii()) {
            out.extend(l.iter());
        } else {
            out.push_str("xn--");
            out.push_str(&crate::url::punycode_encode(l)?);
        }
    }
    Some(out)
}
