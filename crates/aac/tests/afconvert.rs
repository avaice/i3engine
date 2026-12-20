// afconvert で作った AAC-LC を復号し、afconvert が復号した PCM と比べる（target/testdata が無ければ飛ばす）
mod common;
use common::*;

pub const NAMES: [&str; 11] = [
    "music44_st_128",
    "music48_st_160",
    "music44_st_48",
    "music44_mono_64",
    "music48_mono_96",
    "sweep44_mono_64",
    "sweep48_mono_48",
    "sweep44_st_96",
    "sweep48_st_256",
    "noise44_st_32",
    "noise44_st_64",
];

#[test]
fn adts_matches_afconvert() {
    let mut total = aac::Stats::default();
    let mut any = false;
    for name in NAMES {
        let Some(adts) = load(&format!("{name}.aac")) else { continue };
        let (ch, rate, reference) = read_wav(&load(&format!("{name}.ref.wav")).unwrap());
        any = true;
        let (asc, frames) = split_adts(&adts);
        let mut d = aac::Decoder::new(&asc).unwrap();
        assert_eq!((d.channels(), d.sample_rate()), (ch, rate), "{name}");
        let mut pcm = vec![];
        for (i, f) in frames.iter().enumerate() {
            d.decode(f, &mut pcm).unwrap_or_else(|e| panic!("{name} frame {i}: {e:?}"));
        }
        let c = compare(&pcm, &reference, ch);
        let s = d.stats;
        println!("{name}: {c:?}\n    {s:?}");
        for k in 0..4 {
            total.windows[k] += s.windows[k];
        }
        total.kbd += s.kbd;
        total.ms += s.ms;
        total.intensity += s.intensity;
        total.pns += s.pns;
        total.tns += s.tns;
        total.pulse += s.pulse;
        assert!(c.max_err <= 4 || c.snr_db >= 80.0, "{name}: {c:?}");
    }
    println!("total {total:?}");
    if !any {
        eprintln!("no testdata");
    }
}

/// HE-AAC は SBR を読み飛ばしてコア（半分の周波数）だけを出す
#[test]
fn he_aac_core_only() {
    let Some(adts) = load("he_music44_st.aac") else { return };
    let (_, _, reference) = read_wav(&load("he_music44_st.ref.wav").unwrap());
    let (asc, frames) = split_adts(&adts);
    let mut d = aac::Decoder::new(&asc).unwrap();
    assert_eq!((d.channels(), d.sample_rate()), (2, 22050));
    let mut pcm = vec![];
    for f in &frames {
        d.decode(f, &mut pcm).unwrap();
    }
    assert!(d.stats.fill >= frames.len() as u64);
    // 音量がおおよそ合っていること
    let (a, b) = (rms(&pcm), rms(&reference));
    println!("rms {a} vs {b}");
    assert!(a > b * 0.5 && a < b * 1.5);
}

/// 壊れたフレームでパニックしない
#[test]
fn corrupt_frames_never_panic() {
    let Some(adts) = load("music44_st_128.aac") else { return };
    let (asc, frames) = split_adts(&adts);
    let mut st = 99u64;
    let mut rnd = |m: usize| {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((st >> 33) as usize) % m
    };
    let mut d = aac::Decoder::new(&asc).unwrap();
    let mut out = vec![];
    let mut errors = 0;
    for round in 0..20000 {
        let mut f = frames[rnd(frames.len())].to_vec();
        match round % 4 {
            0 => {
                for _ in 0..1 + rnd(4) {
                    let p = rnd(f.len());
                    f[p] ^= 1 << rnd(8);
                }
            }
            1 => f.truncate(rnd(f.len())),
            2 => f.iter_mut().for_each(|b| *b = rnd(256) as u8),
            _ => {
                let p = rnd(f.len());
                f[p] = rnd(256) as u8;
            }
        }
        out.clear();
        if d.decode(&f, &mut out).is_err() {
            errors += 1;
        }
    }
    println!("errors {errors}/20000");
    // 他の ASC（周波数・チャンネル構成）でも
    for asc in [[0x11u8, 0x90], [0x13, 0x08], [0x12, 0x38], [0x15, 0x88], [0x16, 0x08]] {
        let mut d = aac::Decoder::new(&asc).unwrap();
        for _ in 0..3000 {
            let mut f = frames[rnd(frames.len())].to_vec();
            let p = rnd(f.len());
            f[p] ^= 1 << rnd(8);
            out.clear();
            let _ = d.decode(&f, &mut out);
        }
    }
    for _ in 0..2000 {
        let n = rnd(8);
        let asc: Vec<u8> = (0..n).map(|_| rnd(256) as u8).collect();
        let _ = aac::Decoder::new(&asc);
    }
}
