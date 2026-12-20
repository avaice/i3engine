//! スライスヘッダの解析
use crate::Error;
use crate::bits::BitReader;
use crate::ps::{Pps, Sps};

pub const P: u8 = 0;
pub const B: u8 = 1;
pub const I: u8 = 2;

#[derive(Clone)]
pub struct PredWeights {
    /// 輝度・色差の log2 分母
    pub log2: [u32; 2],
    /// [リスト][参照][Y,Cb,Cr]
    pub w: [[[i32; 3]; 32]; 2],
    pub o: [[[i32; 3]; 32]; 2],
    /// 明示的な重みが指定されたか（[リスト][参照]）。両方 false なら既定の重み
    pub flag: [[bool; 32]; 2],
}

#[derive(Clone, Copy, Default)]
pub struct Mmco {
    pub op: u8,
    pub a: u32,
    pub b: u32,
}

#[derive(Clone)]
pub struct SliceHeader {
    pub nal_ref_idc: u8,
    pub idr: bool,
    pub first_mb: u32,
    pub slice_type: u8,
    pub pps_id: u8,
    pub frame_num: u32,
    pub idr_pic_id: u32,
    pub poc_lsb: u32,
    pub delta_poc_bottom: i32,
    pub delta_poc: [i32; 2],
    pub redundant_pic_cnt: u32,
    pub direct_spatial: bool,
    pub num_ref_idx: [u32; 2],
    pub reorder: [[(u8, u32); 34]; 2],
    pub n_reorder: [usize; 2],
    pub wp: Option<PredWeights>,
    pub no_output_of_prior_pics: bool,
    pub long_term_reference: bool,
    pub adaptive_marking: bool,
    pub mmco: [Mmco; 68],
    pub n_mmco: usize,
    pub cabac_init_idc: u32,
    pub qp: i32,
    pub deblock_idc: u32,
    pub alpha_off: i32,
    pub beta_off: i32,
    /// ヘッダの終わりのビット位置
    pub data_pos: usize,
}

fn parse_pred_weights(r: &mut BitReader, h: &SliceHeader) -> PredWeights {
    let mut p = PredWeights {
        log2: [0; 2],
        w: [[[0; 3]; 32]; 2],
        o: [[[0; 3]; 32]; 2],
        flag: [[false; 32]; 2],
    };
    p.log2[0] = r.ue().min(7);
    p.log2[1] = r.ue().min(7);
    let nl = if h.slice_type == B { 2 } else { 1 };
    for l in 0..nl {
        for i in 0..h.num_ref_idx[l] as usize {
            p.w[l][i] = [1 << p.log2[0], 1 << p.log2[1], 1 << p.log2[1]];
            if r.bit() {
                p.flag[l][i] = true;
                p.w[l][i][0] = r.se().clamp(-128, 127);
                p.o[l][i][0] = r.se().clamp(-128, 127);
            }
            if r.bit() {
                p.flag[l][i] = true;
                for c in 1..3 {
                    p.w[l][i][c] = r.se().clamp(-128, 127);
                    p.o[l][i][c] = r.se().clamp(-128, 127);
                }
            }
        }
    }
    p
}

/// スライスヘッダを読む。`sps`/`pps` は ID で引く
pub fn parse_slice_header(
    r: &mut BitReader,
    nal_type: u8,
    nal_ref_idc: u8,
    spss: &[Option<Sps>],
    ppss: &[Option<Pps>],
) -> Result<SliceHeader, Error> {
    let first_mb = r.ue();
    let st = r.ue();
    if st > 9 {
        return Err(Error::Invalid);
    }
    let slice_type = (st % 5) as u8;
    if slice_type > 2 {
        return Err(Error::Unsupported); // SP/SI
    }
    let pps_id = r.ue();
    let pps = ppss.get(pps_id as usize).and_then(|p| p.as_ref()).ok_or(Error::NoParams)?;
    let sps = spss.get(pps.sps_id as usize).and_then(|p| p.as_ref()).ok_or(Error::NoParams)?;
    let idr = nal_type == 5;
    let frame_num = r.read(sps.log2_max_frame_num);
    if !sps.frame_mbs_only && r.bit() {
        return Err(Error::Unsupported); // フィールド
    }
    let idr_pic_id = if idr { r.ue() } else { 0 };
    let mut poc_lsb = 0;
    let mut delta_poc_bottom = 0;
    let mut delta_poc = [0; 2];
    if sps.poc_type == 0 {
        poc_lsb = r.read(sps.log2_max_poc_lsb);
        if pps.bottom_field_pic_order {
            delta_poc_bottom = r.se();
        }
    } else if sps.poc_type == 1 && !sps.delta_pic_order_always_zero {
        delta_poc[0] = r.se();
        if pps.bottom_field_pic_order {
            delta_poc[1] = r.se();
        }
    }
    let redundant_pic_cnt = if pps.redundant_pic_cnt_present { r.ue() } else { 0 };
    let mut h = SliceHeader {
        nal_ref_idc,
        idr,
        first_mb,
        slice_type,
        pps_id: pps_id as u8,
        frame_num,
        idr_pic_id,
        poc_lsb,
        delta_poc_bottom,
        delta_poc,
        redundant_pic_cnt,
        direct_spatial: false,
        num_ref_idx: [0; 2],
        reorder: [[(0, 0); 34]; 2],
        n_reorder: [0; 2],
        wp: None,
        no_output_of_prior_pics: false,
        long_term_reference: false,
        adaptive_marking: false,
        mmco: [Mmco::default(); 68],
        n_mmco: 0,
        cabac_init_idc: 0,
        qp: 0,
        deblock_idc: 0,
        alpha_off: 0,
        beta_off: 0,
        data_pos: 0,
    };
    if slice_type == B {
        h.direct_spatial = r.bit();
    }
    if slice_type != I {
        h.num_ref_idx = [pps.num_ref_idx_default[0], if slice_type == B { pps.num_ref_idx_default[1] } else { 0 }];
        if r.bit() {
            h.num_ref_idx[0] = r.ue().wrapping_add(1);
            if slice_type == B {
                h.num_ref_idx[1] = r.ue().wrapping_add(1);
            }
        }
        if h.num_ref_idx[0] > 32 || h.num_ref_idx[1] > 32 {
            return Err(Error::Invalid);
        }
        let nl = if slice_type == B { 2 } else { 1 };
        for l in 0..nl {
            if r.bit() {
                let mut n = 0;
                loop {
                    let idc = r.ue();
                    if idc >= 3 {
                        break;
                    }
                    if n >= 33 || r.overrun() {
                        return Err(Error::Invalid);
                    }
                    h.reorder[l][n] = (idc as u8, r.ue());
                    n += 1;
                }
                h.n_reorder[l] = n;
            }
        }
        if (pps.weighted_pred && slice_type == P) || (pps.weighted_bipred == 1 && slice_type == B) {
            h.wp = Some(parse_pred_weights(r, &h));
        }
    }
    if nal_ref_idc != 0 {
        if idr {
            h.no_output_of_prior_pics = r.bit();
            h.long_term_reference = r.bit();
        } else if r.bit() {
            h.adaptive_marking = true;
            loop {
                let op = r.ue();
                if op == 0 {
                    break;
                }
                if op > 6 || h.n_mmco >= 66 || r.overrun() {
                    return Err(Error::Invalid);
                }
                let mut m = Mmco { op: op as u8, a: 0, b: 0 };
                if op == 1 || op == 3 {
                    m.a = r.ue();
                }
                if op == 2 {
                    m.a = r.ue();
                }
                if op == 3 || op == 6 {
                    m.b = r.ue();
                }
                if op == 4 {
                    m.a = r.ue();
                }
                h.mmco[h.n_mmco] = m;
                h.n_mmco += 1;
            }
        }
    }
    if pps.cabac && slice_type != I {
        h.cabac_init_idc = r.ue();
        if h.cabac_init_idc > 2 {
            return Err(Error::Invalid);
        }
    }
    h.qp = pps.init_qp.saturating_add(r.se());
    if !(0..=51).contains(&h.qp) {
        return Err(Error::Invalid);
    }
    if pps.deblocking_control {
        h.deblock_idc = r.ue();
        if h.deblock_idc > 2 {
            return Err(Error::Invalid);
        }
        if h.deblock_idc != 1 {
            h.alpha_off = r.se().clamp(-6, 6) * 2;
            h.beta_off = r.se().clamp(-6, 6) * 2;
        }
    }
    if r.overrun() {
        return Err(Error::Truncated);
    }
    h.data_pos = r.pos();
    Ok(h)
}
