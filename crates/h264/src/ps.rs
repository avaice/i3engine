//! SPS・PPS の解析と量子化行列
use crate::Error;
use crate::bits::BitReader;
use alloc::vec::Vec;

pub const ZZ4: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
pub const ZZ8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const DEF4_INTRA: [u8; 16] = [6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42];
const DEF4_INTER: [u8; 16] = [10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34];
const DEF8_INTRA: [u8; 64] = [
    6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25, 25,
    25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31,
    31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
];
const DEF8_INTER: [u8; 64] = [
    9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22, 22,
    22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27,
    27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
];

/// 量子化行列（ジグザグ順）。4x4 が 6 個（Y/Cb/Cr のイントラ・インター）、8x8 が 2 個（Y のイントラ・インター）
#[derive(Clone)]
pub struct Scaling {
    pub l4: [[u8; 16]; 6],
    pub l8: [[u8; 64]; 2],
}

impl Scaling {
    pub fn flat() -> Scaling {
        Scaling { l4: [[16; 16]; 6], l8: [[16; 64]; 2] }
    }
}

/// 行列の個別の指定。0: なし、1: 明示、2: 既定値
#[derive(Clone)]
pub struct ScalingSyntax {
    kind: [u8; 12],
    l4: [[u8; 16]; 6],
    l8: [[u8; 64]; 6],
}

fn parse_list(r: &mut BitReader, out: &mut [u8]) -> bool {
    let mut last = 8i32;
    let mut next = 8i32;
    for j in 0..out.len() {
        if next != 0 {
            let d = r.se();
            next = (last + d + 256).rem_euclid(256);
            if j == 0 && next == 0 {
                return true; // 既定値を使う
            }
        }
        out[j] = if next == 0 { last as u8 } else { next as u8 };
        last = out[j] as i32;
    }
    false
}

fn parse_scaling_syntax(r: &mut BitReader, n: usize) -> ScalingSyntax {
    let mut s = ScalingSyntax { kind: [0; 12], l4: [[16; 16]; 6], l8: [[16; 64]; 6] };
    for i in 0..n {
        if r.bit() {
            let def = if i < 6 {
                parse_list(r, &mut s.l4[i])
            } else {
                parse_list(r, &mut s.l8[i - 6])
            };
            s.kind[i] = if def { 2 } else { 1 };
        }
    }
    s
}

/// フォールバック規則 A（`base` なし）か B（`base` あり）で補う
fn resolve(s: &ScalingSyntax, base: Option<&Scaling>) -> Scaling {
    let mut o = Scaling::flat();
    for i in 0..6 {
        let intra = i < 3;
        o.l4[i] = match s.kind[i] {
            1 => s.l4[i],
            2 => if intra { DEF4_INTRA } else { DEF4_INTER },
            _ => {
                if i == 0 || i == 3 {
                    match base {
                        Some(b) => b.l4[i],
                        None => if intra { DEF4_INTRA } else { DEF4_INTER },
                    }
                } else {
                    o.l4[i - 1]
                }
            }
        };
    }
    for i in 0..2 {
        o.l8[i] = match s.kind[6 + i] {
            1 => s.l8[i],
            2 => if i == 0 { DEF8_INTRA } else { DEF8_INTER },
            _ => match base {
                Some(b) => b.l8[i],
                None => if i == 0 { DEF8_INTRA } else { DEF8_INTER },
            },
        };
    }
    o
}

#[derive(Clone)]
pub struct Sps {
    #[allow(dead_code)]
    pub profile_idc: u8,
    pub level_idc: u8,
    pub id: u8,
    pub log2_max_frame_num: u32,
    pub poc_type: u32,
    pub log2_max_poc_lsb: u32,
    pub delta_pic_order_always_zero: bool,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom: i32,
    pub offset_for_ref_frame: Vec<i32>,
    pub max_num_ref_frames: u32,
    #[allow(dead_code)]
    pub gaps_allowed: bool,
    pub mb_w: u32,
    pub mb_h: u32,
    pub frame_mbs_only: bool,
    pub direct_8x8_inference: bool,
    /// 左・右・上・下の切り取り（輝度の画素数）
    pub crop: [u32; 4],
    pub scaling: Option<Scaling>,
    pub matrix_coeffs: u8,
    pub full_range: bool,
    pub num_reorder_frames: Option<u32>,
    pub max_dec_frame_buffering: Option<u32>,
}

impl Sps {
    /// レベルから決まる DPB のフレーム数（最大 16）
    pub fn max_dpb_frames(&self) -> u32 {
        let mbs: u32 = match self.level_idc {
            9 | 10 => 396,
            11 => 900,
            12 | 13 | 20 => 2376,
            21 => 4752,
            22 | 30 => 8100,
            31 => 18000,
            32 => 20480,
            40 | 41 => 32768,
            42 => 34816,
            50 => 110400,
            _ => 184320,
        };
        (mbs / (self.mb_w * self.mb_h).max(1)).clamp(1, 16)
    }
}

fn skip_hrd(r: &mut BitReader) {
    let n = r.ue().min(31) + 1;
    r.skip(8);
    for _ in 0..n {
        r.ue();
        r.ue();
        r.skip(1);
    }
    r.skip(20);
}

pub fn parse_sps(r: &mut BitReader) -> Result<Sps, Error> {
    let profile_idc = r.read(8) as u8;
    let _constraints = r.read(8);
    let level_idc = r.read(8) as u8;
    let id = r.ue();
    if id > 31 {
        return Err(Error::Invalid);
    }
    let mut scaling = None;
    if matches!(profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let cf = r.ue();
        if cf != 1 {
            return Err(Error::Unsupported);
        }
        if r.ue() != 0 || r.ue() != 0 {
            return Err(Error::Unsupported);
        }
        if r.bit() {
            return Err(Error::Unsupported); // 無損失
        }
        if r.bit() {
            let s = parse_scaling_syntax(r, 8);
            scaling = Some(resolve(&s, None));
        }
    } else if !matches!(profile_idc, 66 | 77 | 88) {
        return Err(Error::Unsupported);
    }
    let log2_max_frame_num = r.ue().saturating_add(4);
    let poc_type = r.ue();
    let mut log2_max_poc_lsb = 0;
    let mut delta_pic_order_always_zero = false;
    let mut offset_for_non_ref_pic = 0;
    let mut offset_for_top_to_bottom = 0;
    let mut offset_for_ref_frame = Vec::new();
    if log2_max_frame_num > 16 || poc_type > 2 {
        return Err(Error::Invalid);
    }
    if poc_type == 0 {
        log2_max_poc_lsb = r.ue().saturating_add(4);
        if log2_max_poc_lsb > 16 {
            return Err(Error::Invalid);
        }
    } else if poc_type == 1 {
        delta_pic_order_always_zero = r.bit();
        offset_for_non_ref_pic = r.se();
        offset_for_top_to_bottom = r.se();
        let n = r.ue();
        if n > 255 {
            return Err(Error::Invalid);
        }
        for _ in 0..n {
            offset_for_ref_frame.push(r.se());
        }
    }
    let max_num_ref_frames = r.ue();
    let gaps_allowed = r.bit();
    let w = r.ue().wrapping_add(1);
    let hmap = r.ue().wrapping_add(1);
    let frame_mbs_only = r.bit();
    if !frame_mbs_only {
        let mbaff = r.bit();
        if mbaff {
            return Err(Error::Unsupported);
        }
    }
    let h = if frame_mbs_only { hmap } else { hmap.wrapping_mul(2) };
    if w == 0 || h == 0 || w > 120 || h > 68 || max_num_ref_frames > 16 {
        return Err(Error::TooLarge);
    }
    let direct_8x8_inference = r.bit();
    let mut crop = [0u32; 4];
    if r.bit() {
        let (cx, cy) = (2, 2 * (2 - frame_mbs_only as u32));
        crop = [r.ue().wrapping_mul(cx), r.ue().wrapping_mul(cx), r.ue().wrapping_mul(cy), r.ue().wrapping_mul(cy)];
        if crop[0].saturating_add(crop[1]) >= w * 16 || crop[2].saturating_add(crop[3]) >= h * 16 {
            return Err(Error::Invalid);
        }
    }
    let mut sps = Sps {
        profile_idc,
        level_idc,
        id: id as u8,
        log2_max_frame_num,
        poc_type,
        log2_max_poc_lsb,
        delta_pic_order_always_zero,
        offset_for_non_ref_pic,
        offset_for_top_to_bottom,
        offset_for_ref_frame,
        max_num_ref_frames,
        gaps_allowed,
        mb_w: w,
        mb_h: h,
        frame_mbs_only,
        direct_8x8_inference,
        crop,
        scaling,
        matrix_coeffs: 2,
        full_range: false,
        num_reorder_frames: None,
        max_dec_frame_buffering: None,
    };
    if r.bit() {
        parse_vui(r, &mut sps);
    }
    if r.overrun() {
        return Err(Error::Truncated);
    }
    Ok(sps)
}

fn parse_vui(r: &mut BitReader, s: &mut Sps) {
    if r.bit() && r.read(8) == 255 {
        r.skip(32);
    }
    if r.bit() {
        r.skip(1);
    }
    if r.bit() {
        r.skip(3);
        s.full_range = r.bit();
        if r.bit() {
            r.skip(16);
            s.matrix_coeffs = r.read(8) as u8;
        }
    }
    if r.bit() {
        r.ue();
        r.ue();
    }
    if r.bit() {
        r.skip(32);
        r.skip(32);
        r.skip(1);
    }
    let nal_hrd = r.bit();
    if nal_hrd {
        skip_hrd(r);
    }
    let vcl_hrd = r.bit();
    if vcl_hrd {
        skip_hrd(r);
    }
    if nal_hrd || vcl_hrd {
        r.skip(1);
    }
    r.skip(1); // pic_struct_present_flag
    if r.bit() {
        r.skip(1);
        for _ in 0..4 {
            r.ue();
        }
        let reorder = r.ue();
        let maxdec = r.ue();
        if !r.overrun() && reorder <= 16 && maxdec <= 16 {
            s.num_reorder_frames = Some(reorder);
            s.max_dec_frame_buffering = Some(maxdec);
        }
    }
}

#[derive(Clone)]
pub struct Pps {
    pub id: u8,
    pub sps_id: u8,
    pub cabac: bool,
    pub bottom_field_pic_order: bool,
    pub num_ref_idx_default: [u32; 2],
    pub weighted_pred: bool,
    pub weighted_bipred: u32,
    pub init_qp: i32,
    pub chroma_qp_offset: [i32; 2],
    pub deblocking_control: bool,
    pub constrained_intra_pred: bool,
    pub redundant_pic_cnt_present: bool,
    pub transform_8x8: bool,
    scaling: Option<ScalingSyntax>,
}

pub fn parse_pps(r: &mut BitReader) -> Result<Pps, Error> {
    let id = r.ue();
    let sps_id = r.ue();
    if id > 255 || sps_id > 31 {
        return Err(Error::Invalid);
    }
    let cabac = r.bit();
    let bottom_field_pic_order = r.bit();
    if r.ue() != 0 {
        return Err(Error::Unsupported); // FMO
    }
    let n0 = r.ue().wrapping_add(1);
    let n1 = r.ue().wrapping_add(1);
    if n0 > 32 || n1 > 32 {
        return Err(Error::Invalid);
    }
    let weighted_pred = r.bit();
    let weighted_bipred = r.read(2);
    let init_qp = r.se().saturating_add(26);
    let _init_qs = r.se();
    let cq = r.se();
    let deblocking_control = r.bit();
    let constrained_intra_pred = r.bit();
    let redundant_pic_cnt_present = r.bit();
    let mut p = Pps {
        id: id as u8,
        sps_id: sps_id as u8,
        cabac,
        bottom_field_pic_order,
        num_ref_idx_default: [n0, n1],
        weighted_pred,
        weighted_bipred,
        init_qp,
        chroma_qp_offset: [cq, cq],
        deblocking_control,
        constrained_intra_pred,
        redundant_pic_cnt_present,
        transform_8x8: false,
        scaling: None,
    };
    if !(-26..=25).contains(&(init_qp - 26)) || !(-12..=12).contains(&cq) {
        return Err(Error::Invalid);
    }
    if r.more_rbsp_data() {
        p.transform_8x8 = r.bit();
        if r.bit() {
            let n = 6 + 2 * p.transform_8x8 as usize;
            p.scaling = Some(parse_scaling_syntax(r, n));
        }
        let c2 = r.se();
        if !(-12..=12).contains(&c2) {
            return Err(Error::Invalid);
        }
        p.chroma_qp_offset[1] = c2;
    }
    if r.overrun() {
        return Err(Error::Truncated);
    }
    Ok(p)
}

impl Pps {
    /// SPS と合わせた量子化行列
    pub fn scaling(&self, sps: &Sps) -> Scaling {
        match (&self.scaling, &sps.scaling) {
            (None, Some(s)) => s.clone(),
            (None, None) => Scaling::flat(),
            (Some(p), s) => resolve(p, s.as_ref()),
        }
    }
}

const V4: [[i32; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];
const V8: [[i32; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];

/// LevelScale（ラスタ順）。`d4[リスト][qp%6][位置]`、`d8[リスト][qp%6][位置]`
pub struct Dequant {
    pub d4: [[[i32; 16]; 6]; 6],
    pub d8: [[[i32; 64]; 6]; 2],
}

impl Dequant {
    pub fn new(s: &Scaling) -> Box<Dequant> {
        let mut d = Box::new(Dequant { d4: [[[0; 16]; 6]; 6], d8: [[[0; 64]; 6]; 2] });
        for l in 0..6 {
            for m in 0..6 {
                for k in 0..16 {
                    let p = ZZ4[k] as usize;
                    let (i, j) = (p / 4, p % 4);
                    let n = if i % 2 == 0 && j % 2 == 0 {
                        V4[m][0]
                    } else if i % 2 == 1 && j % 2 == 1 {
                        V4[m][1]
                    } else {
                        V4[m][2]
                    };
                    d.d4[l][m][p] = s.l4[l][k] as i32 * n;
                }
            }
        }
        for l in 0..2 {
            for m in 0..6 {
                for k in 0..64 {
                    let p = ZZ8[k] as usize;
                    let (i, j) = (p / 8, p % 8);
                    let n = if i % 4 == 0 && j % 4 == 0 {
                        V8[m][0]
                    } else if i % 2 == 1 && j % 2 == 1 {
                        V8[m][1]
                    } else if i % 4 == 2 && j % 4 == 2 {
                        V8[m][2]
                    } else if (i % 4 == 0 && j % 2 == 1) || (i % 2 == 1 && j % 4 == 0) {
                        V8[m][3]
                    } else if (i % 4 == 0 && j % 4 == 2) || (i % 4 == 2 && j % 4 == 0) {
                        V8[m][4]
                    } else {
                        V8[m][5]
                    };
                    d.d8[l][m][p] = s.l8[l][k] as i32 * n;
                }
            }
        }
        d
    }
}

use alloc::boxed::Box;
