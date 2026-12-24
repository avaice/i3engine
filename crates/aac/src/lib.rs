//! AAC-LC・HE-AAC・HE-AAC v2 の復号（ISO/IEC 14496-3）。1 フレーム（raw_data_block）から PCM を作る。
//! HE-AAC は周波数と標本数がコアの 2 倍になり、v2 はモノラルがステレオになる
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bits;
mod config;
mod fft;
mod filterbank;
mod huff;
mod ics;
mod imdct;
mod math;
mod sbr;
mod tables;

use alloc::boxed::Box;
use alloc::vec::Vec;
use bits::Bits;
use filterbank::{Channel, Filterbank};
use ics::{Ctx, Ics};
use sbr::Sbr;

pub use config::{Config, parse_asc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Malformed(&'static str),
    Unsupported(&'static str),
}

pub type Result<T> = core::result::Result<T, Error>;

/// コアの 1 フレームの標本数（チャンネルごと）
const FRAME_LEN: usize = 1024;
pub const MAX_CHANNELS: usize = 8;

/// 復号で使った道具の回数（確認用）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub frames: u64,
    /// 窓の種類ごとのチャンネル数（long, start, short, stop）
    pub windows: [u64; 4],
    /// KBD 窓のチャンネル数
    pub kbd: u64,
    pub ms: u64,
    /// ms_mask_present == 2（全帯域）
    pub ms_all: u64,
    pub intensity: u64,
    pub pns: u64,
    pub tns: u64,
    pub pulse: u64,
    /// 高音域を作った SBR の要素
    pub sbr: u64,
    /// ステレオに戻したフレーム
    pub ps: u64,
}

pub struct Decoder {
    cfg: Config,
    ctx: Box<Ctx>,
    fb: Box<Filterbank>,
    ics: Box<[Ics; 2]>,
    ms: Box<[bool; ics::BANDS]>,
    chans: Vec<Channel>,
    /// チャンネルごとのコアの出力（16 ビットの大きさの浮動小数）
    pcm: Vec<f32>,
    sbr: Option<Box<Sbr>>,
    rng: u32,
    pub stats: Stats,
}

impl Decoder {
    /// AudioSpecificConfig で初期化する（コアが AAC-LC で、チャンネル構成 1〜7 のもの）
    pub fn new(asc: &[u8]) -> Result<Decoder> {
        let cfg = parse_asc(asc)?;
        if cfg.object_type != 2 {
            return Err(Error::Unsupported("object type"));
        }
        if cfg.frame_length_flag {
            return Err(Error::Unsupported("960 frame"));
        }
        if cfg.depends_on_core_coder {
            return Err(Error::Unsupported("core coder"));
        }
        if cfg.channels == 0 {
            return Err(Error::Unsupported("channel config"));
        }
        let ch = cfg.channels as usize;
        let mut d = Decoder {
            cfg,
            ctx: Box::new(make_ctx(cfg.sample_rate_index as usize)),
            fb: Box::new(Filterbank::new()),
            ics: Box::new([Ics::new(), Ics::new()]),
            ms: Box::new([false; ics::BANDS]),
            chans: (0..ch).map(|_| Channel::new()).collect(),
            pcm: alloc::vec![0.0; ch * FRAME_LEN],
            rng: 0x1f2e3d4c,
            sbr: None,
            stats: Stats::default(),
        };
        if cfg.sbr {
            d.start_sbr();
        }
        Ok(d)
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }
    /// 出力の周波数。`channels`・`frame_len` とともに、SBR が最初のフレームで分かる流れでは復号のあとに変わる
    pub fn sample_rate(&self) -> u32 {
        self.cfg.sample_rate * (self.frame_len() / FRAME_LEN) as u32
    }
    pub fn channels(&self) -> usize {
        self.sbr.as_ref().map_or(self.chans.len(), |s| s.channels())
    }
    /// 1 フレームの標本数（チャンネルごと）
    pub fn frame_len(&self) -> usize {
        self.sbr.as_ref().map_or(FRAME_LEN, |s| s.frame_len())
    }

    fn start_sbr(&mut self) {
        let c = &self.cfg;
        let half = c.ext_sample_rate == c.sample_rate;
        // SBR の表は 96 kHz まで
        if c.sample_rate <= 48000 {
            self.sbr = Some(Box::new(Sbr::new(
                tables::SAMPLE_RATES[c.sample_rate_index as usize],
                half,
                c.ps,
                self.chans.len(),
            )));
        }
    }

    /// 重ね合わせの状態を消す（シークのあと）
    pub fn reset(&mut self) {
        for c in &mut self.chans {
            c.reset();
        }
        if let Some(s) = &mut self.sbr {
            s.reset();
        }
    }

    /// 1 フレームを復号し、`frame_len` × チャンネル数の i16（インターリーブ）を `out` の後ろに足す
    pub fn decode(&mut self, frame: &[u8], out: &mut Vec<i16>) -> Result<()> {
        self.decode_raw(frame)?;
        self.interleave(out, |v| {
            let r = if v >= 0.0 { v + 0.5 } else { v - 0.5 };
            r as i16 // as は飽和する
        });
        Ok(())
    }

    /// 1 フレームを復号し、-1.0〜1.0 の f32（インターリーブ）を `out` の後ろに足す
    pub fn decode_f32(&mut self, frame: &[u8], out: &mut Vec<f32>) -> Result<()> {
        self.decode_raw(frame)?;
        self.interleave(out, |v| v * (1.0 / 32768.0));
        Ok(())
    }

    fn interleave<T>(&self, out: &mut Vec<T>, f: impl Fn(f32) -> T) {
        let pcm = self.sbr.as_ref().map_or(&self.pcm[..], |s| s.pcm());
        let (n, ch) = (self.frame_len(), self.channels());
        out.reserve(n * ch);
        for i in 0..n {
            for c in 0..ch {
                out.push(f(pcm[c * n + i]));
            }
        }
    }

    fn decode_raw(&mut self, frame: &[u8]) -> Result<()> {
        let mut br = Bits::new(frame);
        let nch = self.chans.len();
        let mut ch = 0usize;
        // 要素ごとのチャンネル数
        let (mut elements, mut count) = ([0u8; MAX_CHANNELS], 0);
        loop {
            if br.bits_left() < 3 {
                return Err(Error::Malformed("no END"));
            }
            match br.read(3) {
                // SCE・LFE
                0 | 3 => {
                    br.skip(4);
                    if ch + 1 > nch {
                        return Err(Error::Malformed("too many channels"));
                    }
                    let ics = &mut self.ics[0];
                    ics::read_ics(&mut br, &self.ctx, ics, false)?;
                    ics::apply_pns(&self.ctx, ics, &mut self.rng);
                    self.finish_channel(0, ch);
                    ch += 1;
                    elements[count] = 1;
                    count += 1;
                }
                // CPE
                1 => {
                    br.skip(4);
                    if ch + 2 > nch {
                        return Err(Error::Malformed("too many channels"));
                    }
                    let common = br.bit();
                    let (mut ms, mut ms_all) = (false, false);
                    if common {
                        let info = ics::read_ics_info(&mut br, &self.ctx)?;
                        self.ics[0].info = info;
                        self.ics[1].info = info;
                        (ms, ms_all) = ics::read_ms(&mut br, &info, &mut self.ms)?;
                    }
                    let [l, r] = &mut *self.ics;
                    ics::read_ics(&mut br, &self.ctx, l, common)?;
                    ics::read_ics(&mut br, &self.ctx, r, common)?;
                    ics::apply_pair(&self.ctx, l, r, if ms { Some(&*self.ms) } else { None }, ms_all, &mut self.rng);
                    self.stats.ms += ms as u64;
                    self.stats.ms_all += ms_all as u64;
                    self.finish_channel(0, ch);
                    self.finish_channel(1, ch + 1);
                    ch += 2;
                    elements[count] = 2;
                    count += 1;
                }
                2 => return Err(Error::Unsupported("coupling channel")),
                // DSE
                4 => {
                    br.skip(4);
                    let align = br.bit();
                    let mut n = br.read(8) as usize;
                    if n == 255 {
                        n += br.read(8) as usize;
                    }
                    if align {
                        br.align();
                    }
                    br.skip(8 * n as u32);
                }
                5 => skip_pce(&mut br),
                // FIL
                6 => {
                    let mut n = br.read(4) as usize;
                    if n == 15 {
                        n += br.read(8) as usize;
                        n -= 1;
                    }
                    let end = br.pos + 8 * n;
                    // 直前の要素の SBR（13、CRC の付いたものは 14）
                    let kind = if n > 0 { br.read(4) } else { 0 };
                    if matches!(kind, 13 | 14) && count > 0 && !self.cfg.no_sbr && end <= 8 * frame.len() {
                        if kind == 14 {
                            br.skip(10);
                        }
                        if self.sbr.is_none() {
                            self.start_sbr();
                        }
                        if let Some(s) = &mut self.sbr {
                            s.read(&mut br, end, count - 1, elements[count - 1] as usize, nch == 1);
                        }
                    }
                    br.pos = end;
                }
                _ => break,
            }
            if br.overrun() {
                return Err(Error::Malformed("truncated frame"));
            }
        }
        if ch != nch {
            return Err(Error::Malformed("channel count"));
        }
        if let Some(s) = &mut self.sbr {
            s.run(&self.pcm, &elements[..count], &mut self.stats);
        }
        self.stats.frames += 1;
        Ok(())
    }

    fn finish_channel(&mut self, i: usize, ch: usize) {
        let ics = &mut self.ics[i];
        let s = &mut self.stats;
        s.windows[ics.info.seq as usize & 3] += 1;
        s.kbd += ics.info.shape as u64;
        let n = ics.info.num_groups as usize * ics.info.max_sfb as usize;
        let bt = &ics.band_type[..n];
        s.pns += bt.contains(&13) as u64;
        if i == 1 {
            s.intensity += bt.iter().any(|&b| b >= 14) as u64;
        }
        s.tns += ics.tns_used() as u64;
        s.pulse += ics.pulse_used as u64;
        ics::apply_tns(&self.ctx, ics);
        self.fb.run(&mut self.chans[ch], ics.info.seq, ics.info.shape, &ics.coef, &mut self.pcm[ch * FRAME_LEN..]);
    }
}

fn skip_pce(br: &mut Bits) {
    br.skip(4 + 2 + 4);
    let front = br.read(4);
    let side = br.read(4);
    let back = br.read(4);
    let lfe = br.read(2);
    let assoc = br.read(3);
    let cc = br.read(4);
    if br.bit() {
        br.skip(4);
    }
    if br.bit() {
        br.skip(4);
    }
    if br.bit() {
        br.skip(3);
    }
    br.skip((front + side + back) * 5 + lfe * 4 + assoc * 4 + cc * 5);
    br.align();
    let n = br.read(8);
    br.skip(8 * n);
}

fn make_ctx(sr_index: usize) -> Ctx {
    use math::{PI, cbrt, sin};
    let mut pow43 = [0f32; 8192];
    for (i, p) in pow43.iter_mut().enumerate() {
        *p = (i as f64 * cbrt(i as f64)) as f32;
    }
    let mut sf_gain = [0f32; 256];
    for (i, g) in sf_gain.iter_mut().enumerate() {
        *g = math::exp2_quarter(i as i32 - 100);
    }
    let mut tns_coef = [[[0f32; 16]; 2]; 2];
    for (res, t) in tns_coef.iter_mut().enumerate() {
        let half = (1 << (res + 2)) as f64;
        let iqfac = (half - 0.5) / (PI / 2.0);
        let iqfac_m = (half + 0.5) / (PI / 2.0);
        for c in t.iter_mut() {
            for (k, v) in c.iter_mut().enumerate() {
                let x = k as f64 - 8.0;
                *v = sin(x / if x >= 0.0 { iqfac } else { iqfac_m }) as f32;
            }
        }
    }
    Ctx { huff: huff::Huff::new(), sr_index, pow43, sf_gain, tns_coef }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{BITS1, CODES1, SF_BITS, SF_CODES, SWB_LONG_48};

    struct W(Vec<u8>, usize);
    impl W {
        fn put(&mut self, v: u32, n: usize) {
            for i in (0..n).rev() {
                if self.1.is_multiple_of(8) {
                    self.0.push(0);
                }
                if (v >> i) & 1 != 0 {
                    *self.0.last_mut().unwrap() |= 0x80 >> (self.1 % 8);
                }
                self.1 += 1;
            }
        }
        fn sf(&mut self, delta: i32) {
            let i = (delta + 60) as usize;
            self.put(SF_CODES[i], SF_BITS[i] as usize);
        }
        /// 長い窓の ics_info（max_sfb）
        fn ics_info(&mut self, max_sfb: u32) {
            self.put(0, 1);
            self.put(0, 2);
            self.put(0, 1);
            self.put(max_sfb, 6);
            self.put(0, 1);
        }
        /// 雑音だけの ICS（帯域 0..4、nrg = 16, 17, 17, 15）
        fn noise_ics(&mut self, common: bool) {
            self.put(100, 8);
            if !common {
                self.ics_info(4);
            }
            self.put(13, 4);
            self.put(4, 5);
            self.put(256 + 6, 9);
            self.sf(1);
            self.sf(0);
            self.sf(-2);
            self.put(0, 3); // pulse, tns, gain control
        }
    }

    fn ctx() -> Ctx {
        make_ctx(4)
    }

    fn band_energy(c: &[f32], b: usize) -> f64 {
        c[SWB_LONG_48[b] as usize..SWB_LONG_48[b + 1] as usize].iter().map(|&v| (v as f64).powi(2)).sum()
    }

    #[test]
    fn pns_energy() {
        let mut w = W(vec![], 0);
        w.noise_ics(false);
        let ctx = ctx();
        let mut ics = Ics::new();
        ics::read_ics(&mut Bits::new(&w.0), &ctx, &mut ics, false).unwrap();
        let mut st = 1;
        ics::apply_pns(&ctx, &mut ics, &mut st);
        for (b, nrg) in [16, 17, 17, 15].into_iter().enumerate() {
            let e = band_energy(&ics.coef, b);
            let want = 2f64.powf(nrg as f64 / 2.0);
            assert!((e / want - 1.0).abs() < 1e-4, "band {b}: {e} vs {want}");
        }
        assert!(ics.coef[16..].iter().all(|&v| v == 0.0));
    }

    /// M/S の立った雑音帯域は左右で同じ雑音（大きさは右の値）
    #[test]
    fn pns_correlated() {
        let mut w = W(vec![], 0);
        w.ics_info(4);
        w.put(2, 2); // ms_mask_present = 2
        w.noise_ics(true);
        w.noise_ics(true);
        let ctx = ctx();
        let (mut l, mut r) = (Ics::new(), Ics::new());
        let mut br = Bits::new(&w.0);
        let info = ics::read_ics_info(&mut br, &ctx).unwrap();
        let mut ms = [false; ics::BANDS];
        assert_eq!(ics::read_ms(&mut br, &info, &mut ms).unwrap(), (true, true));
        l.info = info;
        r.info = info;
        ics::read_ics(&mut br, &ctx, &mut l, true).unwrap();
        ics::read_ics(&mut br, &ctx, &mut r, true).unwrap();
        ics::apply_pair(&ctx, &mut l, &mut r, Some(&ms), true, &mut 5);
        assert!(l.coef[..16] == r.coef[..16]);
        assert!(l.coef[0] != 0.0);
    }

    /// パルスは量子化値に足す（0 は負へ）
    #[test]
    fn pulse() {
        let mut w = W(vec![], 0);
        w.put(100, 8);
        w.ics_info(1);
        w.put(1, 4); // 符号表 1
        w.put(1, 5);
        w.sf(0);
        w.put(1, 1); // pulse_data_present
        w.put(1, 2); // 2 個
        w.put(0, 6);
        w.put(1, 5);
        w.put(3, 4);
        w.put(1, 5);
        w.put(2, 4);
        w.put(0, 2); // tns, gain control
        // (0, 1, 0, -1)
        let idx = 27 + 2 * 9 + 3;
        w.put(CODES1[idx] as u32, BITS1[idx] as usize);
        let ctx = ctx();
        let mut ics = Ics::new();
        ics::read_ics(&mut Bits::new(&w.0), &ctx, &mut ics, false).unwrap();
        let p = |x: f64| x.powf(4.0 / 3.0) as f32;
        let want = [0.0, p(4.0), -p(2.0), -p(1.0)];
        for i in 0..4 {
            assert!((ics.coef[i] - want[i]).abs() < 1e-4, "{i}: {:?}", &ics.coef[..4]);
        }
    }
}
