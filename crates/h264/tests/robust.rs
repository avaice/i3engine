//! 壊れた入力で panic しないこと（デバッグビルドでは桁あふれも検査される）
mod common;
use h264::Decoder;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn run(avcc: &[u8], samples: &[Vec<u8>]) {
    let mut d = match Decoder::from_avcc(avcc) {
        Ok(d) => d,
        Err(_) => Decoder::new(),
    };
    for (i, s) in samples.iter().enumerate() {
        let _ = d.decode_sample(s, i as i64);
        while d.next_frame().is_some() {}
        if i == samples.len() / 2 {
            d.reset();
        }
    }
    d.flush();
    while d.next_frame().is_some() {}
}

fn fuzz(name: &str, trials: usize, seed: u64) {
    let Some(p) = common::testdata(&format!("{name}.mp4")) else {
        eprintln!("{name}: テストデータがないのでスキップ");
        return;
    };
    let t = common::read_mp4(&std::fs::read(p).unwrap());
    let n = t.samples.len().min(24);
    // FUZZ_SEED・FUZZ_MUL で長く回せる
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ env("FUZZ_SEED", 0) | 1);
    for trial in 0..trials * env("FUZZ_MUL", 1) as usize {
        let mut avcc = t.avcc.clone();
        let mut ss: Vec<Vec<u8>> = t.samples[..n].to_vec();
        match trial % 6 {
            // ビット反転
            0 | 1 => {
                for _ in 0..1 + rng.below(20) {
                    let i = rng.below(n);
                    let l = ss[i].len();
                    if l > 4 {
                        let k = 4 + rng.below(l - 4);
                        ss[i][k] ^= 1 << rng.below(8);
                    }
                }
            }
            // ランダムなバイト列で上書き
            2 => {
                let i = rng.below(n);
                let l = ss[i].len();
                let a = rng.below(l);
                for k in a..(a + 1 + rng.below(64)).min(l) {
                    ss[i][k] = rng.next() as u8;
                }
            }
            // 切り詰め
            3 => {
                for _ in 0..3 {
                    let i = rng.below(n);
                    let l = ss[i].len();
                    ss[i].truncate(rng.below(l));
                }
            }
            // avcC を壊す
            4 => {
                let l = avcc.len();
                for _ in 0..1 + rng.below(4) {
                    let k = rng.below(l);
                    avcc[k] ^= 1 << rng.below(8);
                }
            }
            // サンプルの順番を入れ替える・落とす
            _ => {
                let a = rng.below(n);
                let b = rng.below(n);
                ss.swap(a, b);
                let c = rng.below(n);
                ss.remove(c);
            }
        }
        let r = std::panic::catch_unwind(|| run(&avcc, &ss));
        assert!(r.is_ok(), "{name}: trial {trial} で panic");
    }
}

#[test]
fn fuzz_cavlc() {
    fuzz("qcif_main_cavlc_b", 300, 1);
    fuzz("qcif_base", 200, 2);
}

#[test]
fn fuzz_cabac() {
    fuzz("qcif_high_cabac_b", 300, 3);
    fuzz("qcif_main_cabac_b", 200, 4);
}

#[test]
fn fuzz_slices_ltr() {
    fuzz("vt_ll_base_ltr", 60, 5);
    fuzz("vt_sw_base", 40, 6);
}

#[test]
fn garbage() {
    let mut rng = Rng(99);
    for _ in 0..2000 {
        let l = rng.below(300);
        let v: Vec<u8> = (0..l).map(|_| rng.next() as u8).collect();
        let r = std::panic::catch_unwind(|| {
            let mut d = Decoder::new();
            let _ = d.set_avcc(&v);
            let _ = d.decode_sample(&v, 0);
            let _ = d.decode_annexb(&v, 0);
            for c in v.chunks(7) {
                let _ = d.decode_nal(c);
            }
            d.flush();
        });
        assert!(r.is_ok());
    }
}
