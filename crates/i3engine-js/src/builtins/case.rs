//! 大文字・小文字の変換（表は case_data.rs）

use super::case_data::*;
use alloc::vec::Vec;
use core::cmp::Ordering;

fn in_ranges(t: &[(u32, u32)], c: u32) -> bool {
    t.binary_search_by(|&(a, b)| if c < a { Ordering::Greater } else if c > b { Ordering::Less } else { Ordering::Equal })
        .is_ok()
}

pub fn is_cased(c: u32) -> bool {
    in_ranges(CASED, c)
}

pub fn is_case_ignorable(c: u32) -> bool {
    in_ranges(CASE_IGNORABLE, c)
}

/// c の変換結果（SpecialCasing の無条件の写像を含む）を out に足す
pub fn map(c: u32, upper: bool, out: &mut Vec<u32>) {
    let (runs, multi) = if upper { (UPPER_RUNS, UPPER_MULTI) } else { (LOWER_RUNS, LOWER_MULTI) };
    if let Ok(i) = multi.binary_search_by_key(&c, |e| e.0) {
        out.extend(multi[i].1.iter().copied().take_while(|&x| x != 0));
        return;
    }
    let i = runs.partition_point(|r| r.0 <= c);
    if i > 0 {
        let (s, d, n, st) = runs[i - 1];
        let k = c - s;
        if k % st as u32 == 0 && k / (st as u32) < n as u32 {
            out.push((c as i32 + d) as u32);
            return;
        }
    }
    out.push(c);
}

/// 語末の Σ か（Final_Sigma。cps[i] が U+03A3）
pub fn final_sigma(cps: &[u32], i: usize) -> bool {
    let before = cps[..i].iter().rev().find(|&&c| !is_case_ignorable(c)).is_some_and(|&c| is_cased(c));
    let after = cps[i + 1..].iter().find(|&&c| !is_case_ignorable(c)).is_some_and(|&c| is_cased(c));
    before && !after
}
