//! 復号の速さ: cargo run --release --example bench [ADTS ファイル...]
use std::time::Instant;

fn split_adts(d: &[u8]) -> ([u8; 2], Vec<&[u8]>) {
    let (mut asc, mut frames, mut p) = ([0u8; 2], vec![], 0);
    while p + 7 <= d.len() {
        let h = &d[p..];
        let (profile, sfi, ch) = (h[2] >> 6, (h[2] >> 2) & 15, ((h[2] & 1) << 2) | (h[3] >> 6));
        let len = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | ((h[5] as usize) >> 5);
        asc = [((profile + 1) << 3) | (sfi >> 1), ((sfi & 1) << 7) | (ch << 3)];
        frames.push(&d[p + if h[1] & 1 == 1 { 7 } else { 9 }..p + len]);
        p += len;
    }
    (asc, frames)
}

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata/");
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        files = ["music44_st_128", "music48_st_160", "music44_mono_64", "sweep48_st_256"]
            .iter()
            .map(|n| format!("{dir}{n}.aac"))
            .collect();
    }
    for path in files {
        let data = std::fs::read(&path).unwrap();
        let (asc, frames) = split_adts(&data);
        let mut d = aac::Decoder::new(&asc).unwrap();
        let mut out = Vec::with_capacity(2048);
        let reps: usize = std::env::var("REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        let t = Instant::now();
        for _ in 0..reps {
            d.reset();
            for f in &frames {
                out.clear();
                d.decode(f, &mut out).unwrap();
            }
        }
        let secs = t.elapsed().as_secs_f64();
        let audio = (reps * frames.len() * 1024) as f64 / d.sample_rate() as f64;
        println!(
            "{:<20} {}ch {}Hz: {:.1} µs/frame, {:.0}x realtime",
            path.rsplit('/').next().unwrap(),
            d.channels(),
            d.sample_rate(),
            secs * 1e6 / (reps * frames.len()) as f64,
            audio / secs
        );
    }
}
