//! Unicode の表の参照 (表は tables.rs。生成: tools/gen_unicode.rs)

use crate::charset::CharSet;
use crate::tables::*;
use alloc::vec::Vec;

fn varint(p: &mut usize) -> u32 {
    let mut v = 0u32;
    let mut sh = 0;
    loop {
        let b = BLOB[*p];
        *p += 1;
        v |= ((b & 0x7F) as u32) << sh;
        if b < 0x80 {
            return v;
        }
        sh += 7;
    }
}

fn decode(off: u32, out: &mut Vec<(u32, u32)>) {
    let mut p = off as usize;
    let n = varint(&mut p);
    let mut prev = 0;
    for _ in 0..n {
        let a = prev + varint(&mut p);
        let b = a + varint(&mut p);
        out.push((a, b));
        prev = b + 1;
    }
}

fn decode_set(off: u32) -> CharSet {
    let mut v = Vec::new();
    decode(off, &mut v);
    CharSet { r: v }
}

/// 名前つき二値プロパティ内の包含判定 (ID_Start など。線形走査)
fn blob_contains(off: u32, c: u32) -> bool {
    let mut p = off as usize;
    let n = varint(&mut p);
    let mut prev = 0;
    for _ in 0..n {
        let a = prev + varint(&mut p);
        let b = a + varint(&mut p);
        if c < a {
            return false;
        }
        if c <= b {
            return true;
        }
        prev = b + 1;
    }
    false
}

fn binary_off(name: &str) -> u32 {
    BINARY_NAMES.iter().find(|e| e.0 == name).map(|e| e.1).unwrap_or(0)
}

pub fn is_id_start(c: u32) -> bool {
    c == b'$' as u32 || c == b'_' as u32 || blob_contains(binary_off("ID_Start"), c)
}

pub fn is_id_continue(c: u32) -> bool {
    c == b'$' as u32 || c == 0x200C || c == 0x200D || blob_contains(binary_off("ID_Continue"), c)
}

fn gc_set(mask: u32) -> CharSet {
    let mut v = Vec::new();
    for i in 0..30 {
        if mask >> i & 1 != 0 {
            decode(GC_BASE[i], &mut v);
        }
    }
    let mut s = CharSet { r: v };
    s.normalize();
    s
}

/// `\p{name}` / `\p{name=value}` の集合。未知なら None
pub fn property(name: &str, value: Option<&str>) -> Option<CharSet> {
    match value {
        Some(v) => match name {
            "General_Category" | "gc" => GC_NAMES.iter().find(|e| e.0 == v).map(|e| gc_set(e.1)),
            "Script" | "sc" => {
                let i = SCRIPT_NAMES.iter().find(|e| e.0 == v)?.1 as usize;
                Some(decode_set(SCRIPT_SETS[i].0))
            }
            "Script_Extensions" | "scx" => {
                let i = SCRIPT_NAMES.iter().find(|e| e.0 == v)?.1 as usize;
                Some(decode_set(SCRIPT_SETS[i].1))
            }
            _ => None,
        },
        None => {
            if let Some(e) = GC_NAMES.iter().find(|e| e.0 == name) {
                return Some(gc_set(e.1));
            }
            match name {
                "Any" => Some(CharSet::from_ranges(&[(0, crate::charset::MAX_CP)])),
                "ASCII" => Some(CharSet::from_ranges(&[(0, 0x7F)])),
                "Assigned" => Some(gc_set(1 << 29).invert()),
                _ => BINARY_NAMES.iter().find(|e| e.0 == name).map(|e| decode_set(e.1)),
            }
        }
    }
}

/// 文字列を含むプロパティ (v フラグの `\p{RGI_Emoji}` など)。各要素はコードポイント列
pub fn property_strings(name: &str) -> Option<Vec<Vec<u32>>> {
    use crate::emoji::{EMOJI, EMOJI_OFFS};
    let sets: &[usize] = match name {
        "Basic_Emoji" => &[0],
        "Emoji_Keycap_Sequence" => &[1],
        "RGI_Emoji_Flag_Sequence" => &[2],
        "RGI_Emoji_Modifier_Sequence" => &[3],
        "RGI_Emoji_Tag_Sequence" => &[4],
        "RGI_Emoji_ZWJ_Sequence" => &[5],
        "RGI_Emoji" => &[0, 1, 2, 3, 4, 5],
        _ => return None,
    };
    let mut out = Vec::new();
    for &i in sets {
        let mut p = EMOJI_OFFS[i] as usize;
        let n = emoji_varint(&EMOJI, &mut p);
        for _ in 0..n {
            let l = emoji_varint(&EMOJI, &mut p);
            let mut s = Vec::with_capacity(l as usize);
            for _ in 0..l {
                s.push(emoji_varint(&EMOJI, &mut p));
            }
            out.push(s);
        }
    }
    Some(out)
}

fn emoji_varint(b: &[u8], p: &mut usize) -> u32 {
    let mut v = 0u32;
    let mut sh = 0;
    loop {
        let x = b[*p];
        *p += 1;
        v |= ((x & 0x7F) as u32) << sh;
        if x < 0x80 {
            return v;
        }
        sh += 7;
    }
}

fn run_lookup(t: &[(u32, i32, u16, u16)], c: u32) -> u32 {
    let (mut lo, mut hi) = (0, t.len());
    while lo < hi {
        let m = (lo + hi) / 2;
        if t[m].0 <= c {
            lo = m + 1;
        } else {
            hi = m;
        }
    }
    if lo == 0 {
        return c;
    }
    let (s, d, n, st) = t[lo - 1];
    let k = c - s;
    if k % st as u32 == 0 && k / (st as u32) < n as u32 {
        (c as i32 + d) as u32
    } else {
        c
    }
}

/// Canonicalize (仕様 22.2.2.7.3)。u=true は simple case folding (同値類の代表), false は toUppercase
#[inline]
pub fn canon(c: u32, unicode: bool) -> u32 {
    if c < 128 {
        return if (b'a' as u32..=b'z' as u32).contains(&c) { c - 32 } else { c };
    }
    run_lookup(if unicode { CANON_U } else { CANON_N }, c)
}

/// 大文字小文字の対応表の全 (文字, 代表) を列挙する
fn entries(unicode: bool, mut f: impl FnMut(u32, u32)) {
    let t = if unicode { CANON_U } else { CANON_N };
    for &(s, d, n, st) in t {
        for k in 0..n as u32 {
            let c = s + k * st as u32;
            f(c, (c as i32 + d) as u32);
        }
    }
}

/// c と canon が等しい文字の全体 (c 自身を含む)。無ければ 1 要素
pub fn orbit(c: u32, unicode: bool) -> Vec<u32> {
    let r = canon(c, unicode);
    let mut v = Vec::new();
    v.push(r);
    entries(unicode, |x, rep| {
        if rep == r {
            v.push(x);
        }
    });
    v.sort_unstable();
    v.dedup();
    v
}

/// 「集合のどれかと canon が等しい文字」を全て加える
pub fn close_case(set: &mut CharSet, unicode: bool) {
    let mut hit: Vec<u32> = Vec::new();
    entries(unicode, |c, r| {
        if set.contains(c) || set.contains(r) {
            hit.push(r);
        }
    });
    if hit.is_empty() {
        return;
    }
    hit.sort_unstable();
    hit.dedup();
    let mut add: Vec<u32> = hit.clone();
    entries(unicode, |c, r| {
        if hit.binary_search(&r).is_ok() {
            add.push(c);
        }
    });
    for c in add {
        set.push(c, c);
    }
    set.normalize();
}
