// 見本（target/testdata）を読んで描く速さを表示する
//   cargo run --release --example bench

use std::hint::black_box;
use std::time::Instant;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata");

// 何度かやって、一番速かった回のミリ秒
fn best<T>(runs: usize, mut f: impl FnMut() -> T) -> f64 {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            black_box(f());
            start.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::MAX, f64::min)
}

fn files(group: &str) -> Vec<(String, Vec<u8>)> {
    let Ok(dir) = std::fs::read_dir(format!("{DIR}/{group}")) else { return Vec::new() };
    let mut out: Vec<_> = dir
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "svg"))
        .map(|path| (path.file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read(&path).unwrap()))
        .collect();
    out.sort();
    out
}

// 長い辺を long 画素にしたときの、読む時間と描く時間
fn measure(bytes: &[u8], long: u32) -> (u32, u32, f64, f64) {
    let image = svg::Svg::parse(bytes).expect("svg");
    let (width, height) = image.size();
    let scale = long as f32 / width.max(height) as f32;
    let (width, height) =
        (((width as f32 * scale).round() as u32).max(1), ((height as f32 * scale).round() as u32).max(1));
    let parse = best(20, || svg::Svg::parse(black_box(bytes)).map(|image| image.size()));
    let draw = best(20, || image.render(width, height, 0xFF00_0000));
    (width, height, parse, draw)
}

fn main() {
    if !std::path::Path::new(DIR).is_dir() {
        eprintln!("skip: no {DIR} (run tools/fetch-testdata.sh)");
        return;
    }
    println!("アイコン（24x24 前後）を長い辺 48 画素に。読む + 描くの合計（ms）");
    for group in ["ooui", "material", "css", "feather"] {
        let times: Vec<f64> = files(group)
            .iter()
            .map(|(_, bytes)| {
                let (_, _, parse, draw) = measure(bytes, 48);
                parse + draw
            })
            .collect();
        if times.is_empty() {
            continue;
        }
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let max = times.iter().cloned().fold(0.0, f64::max);
        println!("  {group:<10} {:>3} 個  平均 {mean:.3}  最大 {max:.3}", times.len());
    }
    println!("ロゴと国旗を長い辺 300 画素に（ms）");
    for group in ["logos", "flags"] {
        for (name, bytes) in files(group) {
            let (width, height, parse, draw) = measure(&bytes, 300);
            println!(
                "  {name:<40} {:>6} バイト {width:>3}x{height:<3} 読む {parse:>6.3}  描く {draw:>7.3}",
                bytes.len()
            );
        }
    }
}
