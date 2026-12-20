//! Unicode 正規化（NFC・NFD・NFKC・NFKD）

use super::normalize_data::{CCC, COMP, DECOMP, POOL};
use alloc::vec::Vec;
use core::cmp::Ordering;

const S_BASE: u32 = 0xac00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11a7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

fn ccc(c: u32) -> u8 {
    if c < 0x300 {
        return 0;
    }
    let r = CCC.binary_search_by(|&(a, b, _)| {
        if c < a {
            Ordering::Greater
        } else if c > b {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    });
    match r {
        Ok(i) => CCC[i].2,
        Err(_) => 0,
    }
}

fn decompose(c: u32, compat: bool, out: &mut Vec<u32>) {
    if (S_BASE..S_BASE + S_COUNT).contains(&c) {
        let s = c - S_BASE;
        out.push(L_BASE + s / N_COUNT);
        out.push(V_BASE + (s % N_COUNT) / T_COUNT);
        if s % T_COUNT != 0 {
            out.push(T_BASE + s % T_COUNT);
        }
        return;
    }
    if c >= 0xa0 {
        if let Ok(i) = DECOMP.binary_search_by_key(&c, |e| e.0) {
            let (_, off, l) = DECOMP[i];
            if compat || l & 0x80 == 0 {
                for k in 0..(l & 0x7f) as usize {
                    decompose(POOL[off as usize + k], compat, out);
                }
                return;
            }
        }
    }
    out.push(c);
}

fn compose_pair(a: u32, b: u32) -> Option<u32> {
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return Some(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE) % T_COUNT == 0 && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return Some(a + (b - T_BASE));
    }
    COMP.binary_search_by(|e| (e.0, e.1).cmp(&(a, b))).ok().map(|i| COMP[i].2)
}

/// form: 0 NFC、1 NFD、2 NFKC、3 NFKD
pub fn normalize(cps: &[u32], form: u8) -> Vec<u32> {
    let compat = form >= 2;
    let mut d: Vec<u32> = Vec::with_capacity(cps.len());
    for &c in cps {
        decompose(c, compat, &mut d);
    }
    // 結合クラスの並べ替え（安定）
    let mut i = 0;
    while i < d.len() {
        if ccc(d[i]) == 0 {
            i += 1;
            continue;
        }
        let st = i;
        while i < d.len() && ccc(d[i]) != 0 {
            i += 1;
        }
        d[st..i].sort_by_key(|&c| ccc(c));
    }
    if form == 1 || form == 3 {
        return d;
    }
    let mut out: Vec<u32> = Vec::with_capacity(d.len());
    let mut starter: Option<usize> = None;
    let mut last_cc = 0u8;
    for &c in &d {
        let cc = ccc(c);
        if let Some(si) = starter {
            // starter の直後か、直前の結合クラスが c より小さければ遮られていない
            if out.len() - 1 == si || last_cc < cc {
                if let Some(p) = compose_pair(out[si], c) {
                    out[si] = p;
                    continue;
                }
            }
        }
        if cc == 0 {
            starter = Some(out.len());
        }
        last_cc = cc;
        out.push(c);
    }
    out
}
