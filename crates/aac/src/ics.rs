//! individual_channel_stream の読み取りと逆量子化、PNS・M/S・インテンシティ・TNS
use crate::bits::Bits;
use crate::huff::Huff;
use crate::tables::{SWB_LONG, SWB_SHORT, TNS_MAX_BANDS_LONG, TNS_MAX_BANDS_SHORT};
use crate::{Error, Result};

pub const LONG_START: u8 = 1;
pub const EIGHT_SHORT: u8 = 2;
pub const LONG_STOP: u8 = 3;

const ZERO_HCB: u8 = 0;
const ESC_HCB: u8 = 11;
const NOISE_HCB: u8 = 13;
const INTENSITY_HCB2: u8 = 14;
const INTENSITY_HCB: u8 = 15;

/// 帯域の添字（グループ × max_sfb）の上限
pub const BANDS: usize = 128;
const MAX_BANDS: usize = BANDS;

#[derive(Clone, Copy, Default)]
pub struct IcsInfo {
    pub seq: u8,
    pub shape: u8,
    pub max_sfb: u8,
    pub num_groups: u8,
    pub group_len: [u8; 8],
}

impl IcsInfo {
    pub fn short(&self) -> bool {
        self.seq == EIGHT_SHORT
    }
}

#[derive(Clone, Copy, Default)]
struct TnsFilt {
    start_band: u8,
    end_band: u8,
    order: u8,
    down: bool,
    lpc: [f32; 12],
}

/// 復号中の 1 チャンネル分
pub struct Ics {
    pub info: IcsInfo,
    /// 帯域ごとの符号表の番号（添字は g * max_sfb + sfb）
    pub band_type: [u8; MAX_BANDS],
    /// 通常の帯域は倍率、雑音は 2^(nrg/4)、インテンシティは 2^(-pos/4)
    pub gain: [f32; MAX_BANDS],
    tns: [[TnsFilt; 3]; 8],
    tns_n: [u8; 8],
    pub coef: [f32; 1024],
    q: [i32; 1024],
    pub pulse_used: bool,
}

impl Ics {
    pub fn new() -> Ics {
        Ics {
            info: IcsInfo::default(),
            band_type: [0; MAX_BANDS],
            gain: [0.0; MAX_BANDS],
            tns: [[TnsFilt::default(); 3]; 8],
            tns_n: [0; 8],
            coef: [0.0; 1024],
            q: [0; 1024],
            pulse_used: false,
        }
    }
    pub fn tns_used(&self) -> bool {
        self.tns_n.iter().any(|&n| n > 0)
    }
}

/// 復号に使う表
pub struct Ctx {
    pub huff: Huff,
    pub sr_index: usize,
    /// |q|^(4/3)
    pub pow43: [f32; 8192],
    /// 2^((sf - 100)/4)
    pub sf_gain: [f32; 256],
    /// TNS 係数（[coef_res][compress][値 + 8]）
    pub tns_coef: [[[f32; 16]; 2]; 2],
}

impl Ctx {
    pub fn swb(&self, short: bool) -> &'static [u16] {
        if short { SWB_SHORT[self.sr_index] } else { SWB_LONG[self.sr_index] }
    }
}

pub fn read_ics_info(br: &mut Bits, ctx: &Ctx) -> Result<IcsInfo> {
    let mut info = IcsInfo::default();
    br.skip(1); // ics_reserved_bit
    info.seq = br.read(2) as u8;
    info.shape = br.read(1) as u8;
    if info.short() {
        info.max_sfb = br.read(4) as u8;
        let grouping = br.read(7);
        info.num_groups = 1;
        info.group_len[0] = 1;
        for i in 0..7 {
            if grouping & (0x40 >> i) != 0 {
                info.group_len[info.num_groups as usize - 1] += 1;
            } else {
                info.num_groups += 1;
                info.group_len[info.num_groups as usize - 1] = 1;
            }
        }
    } else {
        info.max_sfb = br.read(6) as u8;
        info.num_groups = 1;
        info.group_len[0] = 1;
        if br.bit() {
            return Err(Error::Unsupported("prediction"));
        }
    }
    if info.max_sfb as usize > ctx.swb(info.short()).len() - 1 {
        return Err(Error::Malformed("max_sfb"));
    }
    Ok(info)
}

/// individual_channel_stream。`info` は common_window のとき読み済み
pub fn read_ics(br: &mut Bits, ctx: &Ctx, ics: &mut Ics, common_window: bool) -> Result<()> {
    let global_gain = br.read(8) as i32;
    if !common_window {
        ics.info = read_ics_info(br, ctx)?;
    }
    let info = ics.info;
    let short = info.short();
    let swb = ctx.swb(short);
    let max_sfb = info.max_sfb as usize;
    let ng = info.num_groups as usize;

    // section_data
    let (sbits, sesc) = if short { (3, 7) } else { (5, 31) };
    for g in 0..ng {
        let mut k = 0;
        while k < max_sfb {
            let cb = br.read(4) as u8;
            if cb == 12 {
                return Err(Error::Malformed("codebook 12"));
            }
            let mut len = 0;
            loop {
                let inc = br.read(sbits) as usize;
                len += inc;
                if inc != sesc {
                    break;
                }
                if br.overrun() {
                    return Err(Error::Malformed("section"));
                }
            }
            if k + len > max_sfb || br.overrun() {
                return Err(Error::Malformed("section"));
            }
            ics.band_type[g * max_sfb + k..g * max_sfb + k + len].fill(cb);
            k += len;
        }
    }

    // scale_factor_data
    let mut sf = global_gain;
    let mut nrg = global_gain - 90;
    let mut is_pos = 0i32;
    let mut noise_first = true;
    for idx in 0..ng * max_sfb {
        match ics.band_type[idx] {
            ZERO_HCB => ics.gain[idx] = 0.0,
            INTENSITY_HCB | INTENSITY_HCB2 => {
                is_pos += ctx.huff.scalefactor(br).ok_or(Error::Malformed("sf code"))?;
                ics.gain[idx] = crate::math::exp2_quarter(-is_pos.clamp(-155, 100));
            }
            NOISE_HCB => {
                if noise_first {
                    noise_first = false;
                    nrg += br.read(9) as i32 - 256;
                } else {
                    nrg += ctx.huff.scalefactor(br).ok_or(Error::Malformed("sf code"))?;
                }
                ics.gain[idx] = crate::math::exp2_quarter(nrg.clamp(-100, 155));
            }
            _ => {
                sf += ctx.huff.scalefactor(br).ok_or(Error::Malformed("sf code"))?;
                if !(0..=255).contains(&sf) {
                    return Err(Error::Malformed("scalefactor"));
                }
                ics.gain[idx] = ctx.sf_gain[sf as usize];
            }
        }
    }

    // pulse_data
    let mut pulses = [(0usize, 0i32); 4];
    let mut n_pulse = 0;
    ics.pulse_used = br.bit();
    if ics.pulse_used {
        if short {
            return Err(Error::Malformed("pulse in short window"));
        }
        n_pulse = br.read(2) as usize + 1;
        let start = br.read(6) as usize;
        if start >= swb.len() - 1 {
            return Err(Error::Malformed("pulse start"));
        }
        let mut k = swb[start] as usize;
        for p in pulses.iter_mut().take(n_pulse) {
            k += br.read(5) as usize;
            if k >= 1024 {
                return Err(Error::Malformed("pulse offset"));
            }
            *p = (k, br.read(4) as i32);
        }
    }

    // tns_data
    ics.tns_n = [0; 8];
    if br.bit() {
        read_tns(br, ctx, ics, short)?;
    }

    if br.bit() {
        return Err(Error::Unsupported("gain control"));
    }

    // spectral_data
    ics.q.fill(0);
    let mut win = 0usize;
    for (g, &glen) in info.group_len[..ng].iter().enumerate() {
        let glen = glen as usize;
        for sfb in 0..max_sfb {
            let cb = ics.band_type[g * max_sfb + sfb];
            if cb == ZERO_HCB || cb >= NOISE_HCB {
                continue;
            }
            let (s, e) = (swb[sfb] as usize, swb[sfb + 1] as usize);
            for w in win..win + glen {
                let base = w * 128;
                read_band(br, ctx, cb, &mut ics.q[base + s..base + e])?;
            }
        }
        win += glen;
    }
    if br.overrun() {
        return Err(Error::Malformed("truncated ics"));
    }
    for &(k, amp) in &pulses[..n_pulse] {
        let v = &mut ics.q[k];
        if *v > 0 { *v += amp } else { *v -= amp }
    }

    // 逆量子化
    ics.coef.fill(0.0);
    let mut win = 0usize;
    for (g, &glen) in info.group_len[..ng].iter().enumerate() {
        let glen = glen as usize;
        for sfb in 0..max_sfb {
            let idx = g * max_sfb + sfb;
            let cb = ics.band_type[idx];
            if cb == ZERO_HCB || cb >= NOISE_HCB {
                continue;
            }
            let gain = ics.gain[idx];
            let (s, e) = (swb[sfb] as usize, swb[sfb + 1] as usize);
            for w in win..win + glen {
                let base = w * 128;
                for i in base + s..base + e {
                    let q = ics.q[i];
                    let a = q.unsigned_abs() as usize;
                    let v = if a < 8192 { ctx.pow43[a] } else { 0.0 } * gain;
                    ics.coef[i] = if q < 0 { -v } else { v };
                }
            }
        }
        win += glen;
    }
    Ok(())
}

/// 1 つの帯域のスペクトル（量子化値）
#[inline(always)]
fn read_band(br: &mut Bits, ctx: &Ctx, cb: u8, out: &mut [i32]) -> Result<()> {
    match cb {
        1..=4 => {
            let signed = cb <= 2;
            for q in out.as_chunks_mut::<4>().0 {
                let mut idx = ctx.huff.spectral(cb, br).ok_or(Error::Malformed("spectral code"))?;
                let mut v = [0i32; 4];
                for j in (0..4).rev() {
                    v[j] = (idx % 3) as i32;
                    idx /= 3;
                }
                for x in &mut v {
                    if signed {
                        *x -= 1;
                    } else if *x != 0 && br.bit() {
                        *x = -*x;
                    }
                }
                q.copy_from_slice(&v);
            }
        }
        _ => {
            let (m, signed) = match cb {
                5 | 6 => (9, true),
                7 | 8 => (8, false),
                9 | 10 => (13, false),
                _ => (17, false),
            };
            for q in out.as_chunks_mut::<2>().0 {
                let idx = ctx.huff.spectral(cb, br).ok_or(Error::Malformed("spectral code"))?;
                let mut v = [(idx / m) as i32, (idx % m) as i32];
                if signed {
                    v[0] -= 4;
                    v[1] -= 4;
                } else {
                    for x in &mut v {
                        if *x != 0 && br.bit() {
                            *x = -*x;
                        }
                    }
                    if cb == ESC_HCB {
                        for x in &mut v {
                            if x.unsigned_abs() == 16 {
                                let e = read_escape(br)?;
                                *x = if *x < 0 { -e } else { e };
                            }
                        }
                    }
                }
                q.copy_from_slice(&v);
            }
        }
    }
    Ok(())
}

fn read_escape(br: &mut Bits) -> Result<i32> {
    let mut n = 0;
    while br.bit() {
        n += 1;
        if n > 8 {
            return Err(Error::Malformed("escape"));
        }
    }
    Ok((1 << (n + 4)) + br.read(n + 4) as i32)
}

fn read_tns(br: &mut Bits, ctx: &Ctx, ics: &mut Ics, short: bool) -> Result<()> {
    let (nw, nfb, lb, ob, max_order) = if short { (8, 1, 4, 3, 7) } else { (1, 2, 6, 5, 12) };
    let num_swb = (ctx.swb(short).len() - 1) as i32;
    for w in 0..nw {
        let n = br.read(nfb) as usize;
        ics.tns_n[w] = n as u8;
        if n == 0 {
            continue;
        }
        let res = br.read(1) as usize;
        let mut top = num_swb;
        for t in ics.tns[w].iter_mut().take(n) {
            let len = br.read(lb) as i32;
            let order = br.read(ob) as usize;
            if order > max_order {
                return Err(Error::Malformed("tns order"));
            }
            let bottom = (top - len).max(0);
            t.start_band = bottom as u8;
            t.end_band = top as u8;
            t.order = order as u8;
            top = bottom;
            if order == 0 {
                continue;
            }
            t.down = br.bit();
            let compress = br.read(1) as usize;
            let bits = 3 + res as u32 - compress as u32;
            let mut parcor = [0f32; 12];
            for p in parcor.iter_mut().take(order) {
                let raw = br.read(bits) as i32;
                // 符号を広げる
                let v = (raw << (32 - bits)) >> (32 - bits);
                *p = ctx.tns_coef[res][compress][(v + 8) as usize];
            }
            // PARCOR → LPC
            let mut a = [0f32; 13];
            for m in 1..=order {
                let k = parcor[m - 1];
                let mut b = a;
                for i in 1..m {
                    b[i] = a[i] + k * a[m - i];
                }
                a = b;
                a[m] = k;
            }
            t.lpc[..order].copy_from_slice(&a[1..=order]);
        }
    }
    Ok(())
}

/// TNS の全極フィルタ
pub fn apply_tns(ctx: &Ctx, ics: &mut Ics) {
    let short = ics.info.short();
    let swb = ctx.swb(short);
    let maxb = (if short { TNS_MAX_BANDS_SHORT } else { TNS_MAX_BANDS_LONG })[ctx.sr_index] as usize;
    let lim = maxb.min(ics.info.max_sfb as usize);
    for w in 0..if short { 8 } else { 1 } {
        for f in 0..ics.tns_n[w] as usize {
            let t = ics.tns[w][f];
            let order = t.order as usize;
            if order == 0 {
                continue;
            }
            let start = swb[(t.start_band as usize).min(lim)] as usize;
            let end = swb[(t.end_band as usize).min(lim)] as usize;
            if end <= start {
                continue;
            }
            let x = &mut ics.coef[w * 128 + start..w * 128 + end];
            let lpc = &t.lpc[..order];
            if t.down {
                let n = x.len();
                for m in 0..n {
                    let i = n - 1 - m;
                    let mut y = x[i];
                    for (j, &a) in lpc.iter().enumerate().take(m) {
                        y -= a * x[i + j + 1];
                    }
                    x[i] = y;
                }
            } else {
                for i in 0..x.len() {
                    let mut y = x[i];
                    for (j, &a) in lpc.iter().enumerate().take(i) {
                        y -= a * x[i - j - 1];
                    }
                    x[i] = y;
                }
            }
        }
    }
}

/// 帯域 idx の、各窓での係数の範囲を順に呼ぶ
fn for_band(ctx: &Ctx, info: &IcsInfo, mut f: impl FnMut(usize, usize, core::ops::Range<usize>)) {
    let swb = ctx.swb(info.short());
    let max_sfb = info.max_sfb as usize;
    let mut win = 0;
    for (g, &glen) in info.group_len[..info.num_groups as usize].iter().enumerate() {
        let glen = glen as usize;
        for sfb in 0..max_sfb {
            for w in win..win + glen {
                let base = w * 128;
                f(g * max_sfb + sfb, w, base + swb[sfb] as usize..base + swb[sfb + 1] as usize);
            }
        }
        win += glen;
    }
}

/// 32 ビットの線形合同法
#[inline(always)]
fn rand(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    *state as i32 as f32
}

fn fill_noise(x: &mut [f32], gain: f32, state: &mut u32) {
    let mut e = 0f32;
    for v in x.iter_mut() {
        *v = rand(state);
        e += *v * *v;
    }
    if e > 0.0 {
        let s = gain / crate::math::sqrt(e as f64) as f32;
        for v in x.iter_mut() {
            *v *= s;
        }
    }
}

/// PNS（1 チャンネル）
pub fn apply_pns(ctx: &Ctx, ics: &mut Ics, state: &mut u32) {
    let info = ics.info;
    if !ics.band_type[..info.num_groups as usize * info.max_sfb as usize].contains(&NOISE_HCB) {
        return;
    }
    let (bt, gain, coef) = (&ics.band_type, &ics.gain, &mut ics.coef);
    for_band(ctx, &info, |idx, _, r| {
        if bt[idx] == NOISE_HCB {
            fill_noise(&mut coef[r], gain[idx], state);
        }
    });
}

/// チャンネル対の処理。ms_used は帯域ごと（なければ None）
pub fn apply_pair(ctx: &Ctx, l: &mut Ics, r: &mut Ics, ms: Option<&[bool; MAX_BANDS]>, ms_all: bool, state: &mut u32) {
    apply_pns(ctx, l, state);
    let info = r.info;
    let n = info.num_groups as usize * info.max_sfb as usize;
    let has_noise = r.band_type[..n].contains(&NOISE_HCB);
    let has_is = r.band_type[..n].iter().any(|&b| b == INTENSITY_HCB || b == INTENSITY_HCB2);
    // 右の PNS。M/S が立っていて左も雑音なら、左と同じ雑音を使う
    if has_noise {
        for_band(ctx, &info, |idx, _, rg| {
            if r.band_type[idx] != NOISE_HCB {
                return;
            }
            if ms.is_some_and(|m| m[idx]) && l.band_type[idx] == NOISE_HCB {
                let s = if l.gain[idx] > 0.0 { r.gain[idx] / l.gain[idx] } else { 0.0 };
                for i in rg {
                    r.coef[i] = l.coef[i] * s;
                }
            } else {
                fill_noise(&mut r.coef[rg], r.gain[idx], state);
            }
        });
    }
    if let Some(m) = ms {
        for_band(ctx, &info, |idx, _, rg| {
            let (bl, br) = (l.band_type[idx], r.band_type[idx]);
            if !m[idx] || bl == NOISE_HCB || br >= NOISE_HCB {
                return;
            }
            for i in rg {
                let (a, b) = (l.coef[i], r.coef[i]);
                l.coef[i] = a + b;
                r.coef[i] = a - b;
            }
        });
    }
    if has_is {
        for_band(ctx, &info, |idx, _, rg| {
            let b = r.band_type[idx];
            if b != INTENSITY_HCB && b != INTENSITY_HCB2 {
                return;
            }
            let mut s = r.gain[idx];
            if b == INTENSITY_HCB2 {
                s = -s;
            }
            // ms_mask_present == 1 のときだけ反転する
            if !ms_all && ms.is_some_and(|m| m[idx]) {
                s = -s;
            }
            for i in rg {
                r.coef[i] = l.coef[i] * s;
            }
        });
    }
}

pub fn read_ms(br: &mut Bits, info: &IcsInfo, ms: &mut [bool; MAX_BANDS]) -> Result<(bool, bool)> {
    match br.read(2) {
        0 => Ok((false, false)),
        1 => {
            for m in ms.iter_mut().take(info.num_groups as usize * info.max_sfb as usize) {
                *m = br.bit();
            }
            Ok((true, false))
        }
        2 => {
            ms.fill(true);
            Ok((true, true))
        }
        _ => Err(Error::Malformed("ms_mask_present")),
    }
}
