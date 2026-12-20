//! 復号済みピクチャと参照ピクチャの管理（参照リスト・マーキング）
use crate::Error;
use crate::slice::{B, SliceHeader};
use alloc::vec::Vec;

/// 参照リストの 1 つ。`None` は欠けている参照
pub type RefList = [Option<usize>; 33];

pub struct Pic {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// 動きベクトル（4x4 ブロックごと）。[リスト][MB][ブロック]
    pub mv: [Vec<[[i16; 2]; 16]>; 2],
    /// 参照インデックス（8x8 ごと）。-1 は未使用（イントラ含む）
    pub ref_idx: [Vec<[i8; 4]>; 2],
    /// 参照先ピクチャの識別子（8x8 ごと）。-1 は未使用
    pub ref_id: [Vec<[i32; 4]>; 2],
    pub mb_w: u32,
    pub mb_h: u32,
    pub id: i32,
    pub poc: i32,
    pub top_poc: i32,
    pub bot_poc: i32,
    pub frame_num: u32,
    pub frame_num_wrap: i32,
    pub short_ref: bool,
    pub long_ref: bool,
    pub long_idx: u32,
    pub need_output: bool,
    pub non_existing: bool,
    pub pts: i64,
}

impl Pic {
    pub fn new(mb_w: u32, mb_h: u32) -> Pic {
        let n = (mb_w * mb_h) as usize;
        let ys = n * 256;
        Pic {
            y: alloc::vec![0; ys],
            u: alloc::vec![128; ys / 4],
            v: alloc::vec![128; ys / 4],
            mv: [alloc::vec![[[0; 2]; 16]; n], alloc::vec![[[0; 2]; 16]; n]],
            ref_idx: [alloc::vec![[-1; 4]; n], alloc::vec![[-1; 4]; n]],
            ref_id: [alloc::vec![[-1; 4]; n], alloc::vec![[-1; 4]; n]],
            mb_w,
            mb_h,
            id: 0,
            poc: 0,
            top_poc: 0,
            bot_poc: 0,
            frame_num: 0,
            frame_num_wrap: 0,
            short_ref: false,
            long_ref: false,
            long_idx: 0,
            need_output: false,
            non_existing: false,
            pts: 0,
        }
    }
    pub fn is_ref(&self) -> bool {
        self.short_ref || self.long_ref
    }
    /// 使い回す前の初期化
    pub fn reset(&mut self) {
        self.short_ref = false;
        self.long_ref = false;
        self.need_output = false;
        self.non_existing = false;
        self.long_idx = 0;
    }
}

/// 参照リストの初期化と並べ替え。`cur_poc` は現在のピクチャの POC
pub fn build_ref_lists(
    dpb: &[Pic],
    h: &SliceHeader,
    cur_poc: i32,
    max_frame_num: u32,
) -> Result<([RefList; 2], [usize; 2]), Error> {
    let mut shorts: Vec<usize> = Vec::new();
    let mut longs: Vec<usize> = Vec::new();
    for (i, p) in dpb.iter().enumerate() {
        if p.short_ref {
            shorts.push(i);
        } else if p.long_ref {
            longs.push(i);
        }
    }
    longs.sort_by_key(|&i| dpb[i].long_idx);
    let mut lists: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    if h.slice_type == B {
        let mut before: Vec<usize> = shorts.iter().copied().filter(|&i| dpb[i].poc < cur_poc).collect();
        let mut after: Vec<usize> = shorts.iter().copied().filter(|&i| dpb[i].poc >= cur_poc).collect();
        before.sort_by_key(|&i| core::cmp::Reverse(dpb[i].poc));
        after.sort_by_key(|&i| dpb[i].poc);
        lists[0].extend(&before);
        lists[0].extend(&after);
        lists[0].extend(&longs);
        lists[1].extend(&after);
        lists[1].extend(&before);
        lists[1].extend(&longs);
        if lists[1].len() > 1 && lists[0] == lists[1] {
            lists[1].swap(0, 1);
        }
    } else {
        shorts.sort_by_key(|&i| core::cmp::Reverse(dpb[i].frame_num_wrap));
        lists[0].extend(&shorts);
        lists[0].extend(&longs);
    }
    let mut out: [RefList; 2] = [[None; 33]; 2];
    let mut counts = [0usize; 2];
    let nl = if h.slice_type == B { 2 } else { 1 };
    for l in 0..nl {
        let n = h.num_ref_idx[l] as usize;
        counts[l] = n;
        for i in 0..n {
            out[l][i] = lists[l].get(i).copied();
        }
        // 並べ替え
        let curr_pic_num = h.frame_num as i32;
        let max_pic_num = max_frame_num as i32;
        let mut pred = curr_pic_num;
        let mut ref_idx = 0usize;
        for k in 0..h.n_reorder[l] {
            let (idc, val) = h.reorder[l][k];
            let target: Option<usize>;
            if idc < 2 {
                let d = val as i32 + 1;
                let mut nowrap = if idc == 0 { pred - d } else { pred + d };
                if nowrap < 0 {
                    nowrap += max_pic_num;
                } else if nowrap >= max_pic_num {
                    nowrap -= max_pic_num;
                }
                pred = nowrap;
                let pn = if nowrap > curr_pic_num { nowrap - max_pic_num } else { nowrap };
                target = dpb.iter().position(|p| p.short_ref && p.frame_num_wrap == pn);
            } else {
                let ln = val;
                target = dpb.iter().position(|p| p.long_ref && p.long_idx == ln);
            }
            let Some(t) = target else { continue };
            if ref_idx >= n {
                break;
            }
            let mut c = n;
            while c > ref_idx {
                out[l][c] = out[l][c - 1];
                c -= 1;
            }
            out[l][ref_idx] = Some(t);
            ref_idx += 1;
            let mut nidx = ref_idx;
            for c in ref_idx..=n {
                let keep = out[l][c] != Some(t);
                if keep {
                    out[l][nidx] = out[l][c];
                    nidx += 1;
                }
            }
        }
        // 欠けた参照を、あるものでうめる
        let fill = out[l][..n].iter().flatten().next().copied().or_else(|| lists[0].first().copied());
        for i in 0..n {
            if out[l][i].is_none() {
                out[l][i] = fill;
            }
        }
        if n > 0 && out[l][0].is_none() {
            return Err(Error::NoReference);
        }
    }
    Ok((out, counts))
}

