// 読む速さを表示する。100 万画素あたりの ms（縮める前の画素数で割る）
//   cargo run --release --example bench [-- 名前の一部]   （画像は tools/fetch-testdata.sh で取得しておく）

use std::time::Instant;

fn data(path: &str) -> Option<Vec<u8>> {
    let full = format!("{}/target/testdata/{path}", env!("CARGO_MANIFEST_DIR"));
    let found = std::fs::read(&full).ok();
    if found.is_none() {
        eprintln!("{full}: not found (run tools/fetch-testdata.sh)");
    }
    found
}

/// 何回か走らせて、いちばん速かった回を表示する
fn bench(name: &str, path: &str, fit: Option<(u32, u32)>) {
    if std::env::args().nth(1).is_some_and(|filter| !name.contains(&filter)) {
        return;
    }
    let Some(bytes) = data(path) else { return };
    let (width, height) = image::size(&bytes).unwrap();
    let mut best = f64::MAX;
    let mut check = (0, 0);
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < 1.0 {
        let t = Instant::now();
        let image = image::decode(&bytes, fit).unwrap();
        best = best.min(t.elapsed().as_secs_f64());
        check = (image.width, image.height);
    }
    let megapixels = width as f64 * height as f64 / 1e6;
    println!(
        "{name:<34} {width:>4}x{height:<4} -> {:>4}x{:<4} {:>8.2} ms {:>7.2} ms/MP",
        check.0,
        check.1,
        best * 1e3,
        best * 1e3 / megapixels
    );
}

fn main() {
    let small = Some((400, 300));
    bench("jpeg baseline 4:2:0", "jpeg/baseline-420.jpg", None);
    bench("jpeg baseline 4:4:4", "jpeg/baseline-444.jpg", None);
    bench("jpeg progressive 4:2:0", "jpeg/progressive-420.jpg", None);
    bench("jpeg gray", "jpeg/gray.jpg", None);
    bench("jpeg 12MP", "jpeg/big.jpg", None);
    bench("jpeg 12MP, fit 400x300", "jpeg/big.jpg", small);
    bench("png photo 3MP", "png/big.png", None);
    bench("png photo 3MP, fit 400x300", "png/big.png", small);
    bench("png photo interlaced", "png/photo-interlaced.png", None);
    bench("png rgba", "png/gallery3-1.png", None);
    bench("png logo (palette)", "web/google-logo.png", None);
    bench("gif photo", "gif/photo.gif", None);
    bench("gif interlaced", "gif/interlaced.gif", None);
    bench("gif animation (first frame)", "web/wikipedia-earth.gif", None);
    bench("webp lossy q75", "webp/lossy-q75.webp", None);
    bench("webp lossy q10", "webp/lossy-q10.webp", None);
    bench("webp lossy q100", "webp/lossy-q100.webp", None);
    bench("webp lossy 12MP", "webp/lossy-big.webp", None);
    bench("webp lossy 12MP, fit 400x300", "webp/lossy-big.webp", small);
    bench("webp lossy + alpha", "webp/alpha-lossy.webp", None);
    bench("webp lossless photo", "webp/lossless.webp", None);
    bench("webp lossless photo, fit 400x300", "webp/lossless.webp", small);
    bench("webp lossless rgba", "webp/gallery3-1-ll.webp", None);
    bench("webp lossless palette", "webp/lossless-basn3p08.webp", None);
}
