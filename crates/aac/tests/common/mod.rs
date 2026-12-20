// テスト補助: ADTS の分割、WAV の読み取り、afconvert の PCM との比較
#![allow(dead_code)]
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testdata")
}

pub fn load(name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir().join(name)).ok()
}

/// ADTS を (ASC, フレームの列) に分ける
pub fn split_adts(d: &[u8]) -> ([u8; 2], Vec<&[u8]>) {
    let mut frames = vec![];
    let mut asc = [0u8; 2];
    let mut p = 0;
    while p + 7 <= d.len() {
        let h = &d[p..];
        assert!(h[0] == 0xff && h[1] & 0xf0 == 0xf0, "adts sync at {p}");
        let prot_absent = h[1] & 1 == 1;
        let profile = h[2] >> 6;
        let sfi = (h[2] >> 2) & 15;
        let ch = ((h[2] & 1) << 2) | (h[3] >> 6);
        let len = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | ((h[5] as usize) >> 5);
        assert_eq!(h[6] & 3, 0, "one raw block per frame");
        let aot = profile + 1;
        asc = [(aot << 3) | (sfi >> 1), ((sfi & 1) << 7) | (ch << 3)];
        let hl = if prot_absent { 7 } else { 9 };
        frames.push(&d[p + hl..p + len]);
        p += len;
    }
    (asc, frames)
}

/// 16 ビット PCM の WAV（チャンネル数, 周波数, 標本）
pub fn read_wav(d: &[u8]) -> (usize, u32, Vec<i16>) {
    assert_eq!(&d[0..4], b"RIFF");
    let mut p = 12;
    let (mut ch, mut rate) = (0, 0);
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let n = u32::from_le_bytes(d[p + 4..p + 8].try_into().unwrap()) as usize;
        let body = &d[p + 8..(p + 8 + n).min(d.len())];
        if id == b"fmt " {
            ch = u16::from_le_bytes([body[2], body[3]]) as usize;
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes([body[14], body[15]]), 16);
        } else if id == b"data" {
            return (ch, rate, body.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect());
        }
        p += 8 + n + (n & 1);
    }
    panic!("no data chunk")
}

#[derive(Debug)]
pub struct Cmp {
    pub lag: usize,
    pub max_err: i32,
    /// 誤差が 1 を超えた標本の割合
    pub over1: f64,
    pub snr_db: f64,
    pub compared: usize,
}

/// ours を lag だけずらして reference と比べる（lag は総当たりで探す）
pub fn compare(ours: &[i16], reference: &[i16], ch: usize) -> Cmp {
    let n_ours = ours.len() / ch;
    let n_ref = reference.len() / ch;
    // 信号のある所で探す
    let start =
        (0..n_ref).find(|&i| reference[i * ch].unsigned_abs() > 1000).unwrap_or(0).min(n_ref.saturating_sub(5000));
    let win = 2048.min(n_ref - start);
    let mut best = (u64::MAX, 0);
    for lag in 0..=4096.min(n_ours.saturating_sub(start + win)) {
        let mut e = 0u64;
        for i in start..start + win {
            let d = ours[(i + lag) * ch] as i64 - reference[i * ch] as i64;
            e += d.unsigned_abs();
            if e >= best.0 {
                break;
            }
        }
        if e < best.0 {
            best = (e, lag);
        }
    }
    compare_at(ours, reference, ch, best.1)
}

/// ours を lag だけずらして reference と比べる
pub fn compare_at(ours: &[i16], reference: &[i16], ch: usize, lag: usize) -> Cmp {
    let n_ref = reference.len() / ch;
    let n = n_ref.min(ours.len() / ch - lag);
    let (mut max_err, mut over1, mut sig, mut noise) = (0, 0usize, 0f64, 0f64);
    for i in 0..n * ch {
        let a = ours[lag * ch + i] as i32;
        let b = reference[i] as i32;
        let d = (a - b).abs();
        max_err = max_err.max(d);
        over1 += (d > 1) as usize;
        sig += (b as f64).powi(2);
        noise += (d as f64).powi(2);
    }
    Cmp {
        lag,
        max_err,
        over1: over1 as f64 / (n * ch) as f64,
        snr_db: if noise == 0.0 { f64::INFINITY } else { 10.0 * (sig / noise).log10() },
        compared: n,
    }
}

pub fn rms(x: &[i16]) -> f64 {
    (x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}
