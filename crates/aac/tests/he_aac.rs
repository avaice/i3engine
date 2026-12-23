// HE-AAC の復号。音は 440 Hz と 9〜12 kHz の雑音で、左が右の 4 倍（v2 では 5 倍）の大きさ
mod common;
use common::split_adts;

const HE: &[u8] = include_bytes!("data/he.aac");
/// コアはモノラルで、左右はパラメトリックステレオ
const HE_V2: &[u8] = include_bytes!("data/he2.aac");

fn decode(d: &mut aac::Decoder, frames: &[&[u8]]) -> Vec<f32> {
    let mut pcm = vec![];
    for f in frames {
        d.decode_f32(f, &mut pcm).unwrap();
    }
    pcm
}

/// チャンネル `ch` の、`lo`〜`hi` Hz の大きさ（実効値）
fn level(pcm: &[f32], ch: usize, lo: usize, hi: usize) -> f64 {
    const N: usize = 4410;
    let x: Vec<f64> = pcm.iter().skip(2 * 20000 + ch).step_by(2).take(N).map(|&v| v as f64).collect();
    let power = (lo / 10..hi / 10).map(|k| {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let (s, c) = ((i * k % N) as f64 / N as f64 * std::f64::consts::TAU).sin_cos();
            re += v * c;
            im += v * s;
        }
        re * re + im * im
    });
    (2.0 * power.sum::<f64>()).sqrt() / N as f64
}

fn near(got: f64, want: f64) {
    assert!((got / want - 1.0).abs() < 0.25, "{got} vs {want}");
}

/// コアは 22050 Hz なので、9 kHz から上は SBR が作る
#[test]
fn restores_treble() {
    let (asc, frames) = split_adts(HE);
    let mut d = aac::Decoder::new(&asc).unwrap();
    assert_eq!((d.channels(), d.sample_rate(), d.frame_len()), (2, 22050, 1024));
    let pcm = decode(&mut d, &frames);
    // ADTS では、最初のフレームで SBR と分かる
    assert_eq!((d.channels(), d.sample_rate(), d.frame_len()), (2, 44100, 2048));
    assert_eq!(pcm.len(), frames.len() * 2048 * 2);
    assert_eq!(d.stats.sbr, frames.len() as u64);
    near(level(&pcm, 0, 400, 480), 0.177);
    near(level(&pcm, 1, 400, 480), 0.044);
    near(level(&pcm, 0, 9000, 12000), 0.032);
    near(level(&pcm, 1, 9000, 12000), 0.008);
    assert!(level(&pcm, 0, 13000, 20000) < 0.002);
}

#[test]
fn restores_stereo() {
    let (asc, frames) = split_adts(HE_V2);
    let mut d = aac::Decoder::new(&asc).unwrap();
    let pcm = decode(&mut d, &frames);
    assert_eq!((d.channels(), d.sample_rate(), d.frame_len()), (2, 44100, 2048));
    assert_eq!(d.stats.ps, frames.len() as u64);
    near(level(&pcm, 0, 400, 480), 0.177);
    near(level(&pcm, 1, 400, 480), 0.036);
    near(level(&pcm, 0, 9000, 12000), 0.036);
    near(level(&pcm, 1, 9000, 12000), 0.008);
}

/// ASC で SBR と分かれば、最初から 2 倍の周波数。SBR がないと書いてあれば作らない
#[test]
fn explicit_signalling() {
    let (_, frames) = split_adts(HE);
    let mut d = aac::Decoder::new(&[0x2b, 0x92, 0x08, 0x00]).unwrap();
    assert_eq!((d.channels(), d.sample_rate(), d.frame_len()), (2, 44100, 2048));
    decode(&mut d, &frames);
    // 出力の周波数がコアと同じ
    let mut d = aac::Decoder::new(&[0x2b, 0x93, 0x88, 0x00]).unwrap();
    assert_eq!((d.channels(), d.sample_rate(), d.frame_len()), (2, 22050, 1024));
    let pcm = decode(&mut d, &frames);
    assert_eq!(pcm.len(), frames.len() * 1024 * 2);
    assert!(d.stats.sbr > 0);
    // 後ろに付く 0x2b7 の表明で、sbrPresentFlag が 0
    let mut d = aac::Decoder::new(&[0x13, 0x90, 0x56, 0xe5, 0x00]).unwrap();
    decode(&mut d, &frames);
    assert_eq!((d.sample_rate(), d.stats.sbr), (22050, 0));
}

/// 途中から復号しても、少し先から同じ音になる
#[test]
fn restarts_midway() {
    for data in [HE, HE_V2] {
        let (asc, frames) = split_adts(data);
        let mut d = aac::Decoder::new(&asc).unwrap();
        let whole = decode(&mut d, &frames);
        d.reset();
        let part = decode(&mut d, &frames[4..]);
        for ch in 0..2 {
            let whole = &whole[4 * 2048 * 2..];
            for (lo, hi) in [(400, 480), (9000, 12000)] {
                let (a, b) = (level(&part, ch, lo, hi), level(whole, ch, lo, hi));
                assert!((a / b - 1.0).abs() < 0.1, "{ch} {lo}: {a} vs {b}");
            }
        }
    }
}

/// 壊れたフレームでパニックせず、無限大や NaN も出さない
#[test]
fn corrupt_frames() {
    let mut st = 7u64;
    let mut rnd = |m: usize| {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((st >> 33) as usize) % m
    };
    for data in [HE, HE_V2] {
        let (asc, frames) = split_adts(data);
        let mut d = aac::Decoder::new(&asc).unwrap();
        let mut out = vec![];
        for i in 0..6000 {
            let mut f = frames[i % frames.len()].to_vec();
            if rnd(3) == 0 {
                for _ in 0..1 + rnd(3) {
                    let p = rnd(f.len());
                    f[p] ^= 1 << rnd(8);
                }
            }
            out.clear();
            let _ = d.decode_f32(&f, &mut out);
            assert!(out.iter().all(|v| v.is_finite()));
        }
    }
}
