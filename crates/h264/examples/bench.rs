//! MP4 の映像を復号して fps を出す。使い方: cargo run --release --example bench -- <file.mp4> [回数]
#[path = "../tests/common/mod.rs"]
mod common;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("MP4 ファイルを指定する");
    let reps: usize = args.next().map(|s| s.parse().unwrap()).unwrap_or(3);
    let t = common::read_mp4(&std::fs::read(&path).unwrap());
    let mut best = f64::MAX;
    let mut frames = 0;
    let mut size = (0, 0);
    for _ in 0..reps {
        let mut d = h264::Decoder::from_avcc(&t.avcc).unwrap();
        frames = 0;
        let st = Instant::now();
        for (i, s) in t.samples.iter().enumerate() {
            if let Err(e) = d.decode_sample(s, i as i64) {
                eprintln!("sample {i}: {e:?}");
            }
            while let Some(f) = d.next_frame() {
                size = (f.width, f.height);
                frames += 1;
            }
        }
        d.flush();
        while d.next_frame().is_some() {
            frames += 1;
        }
        best = best.min(st.elapsed().as_secs_f64());
    }
    println!("{}x{} {} フレーム {:.1} ms {:.1} fps", size.0, size.1, frames, best * 1000.0, frames as f64 / best);
}
