// 壊れた入力: 切り詰め、バイトの書き換え、乱数。パニックしない・止まらない・メモリを使いすぎない
//   IMAGE_FUZZ=10 cargo test --release --test robust -- --nocapture   （回数を 10 倍にする）

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{Rng, files, name, testdata};

/// 使っているメモリと、その最大を数える
struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[derive(Default)]
struct Stats {
    cases: usize,
    ok: usize,
    panics: usize,
    slowest: Duration,
    /// 1 回の読み込みで増えたメモリの最大
    peak: usize,
    /// 見積もり（`image::memory`）を超えた分の最大
    over_estimate: usize,
}

impl Stats {
    /// 1 回読む。パニックしたら入力を target/testdata/crash に残す
    fn run(&mut self, label: &str, bytes: &[u8]) {
        let fit = if self.cases.is_multiple_of(2) { None } else { Some((8, 8)) };
        let estimate = image::memory(bytes, fit);
        let base = CURRENT.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let start = Instant::now();
        let result = std::panic::catch_unwind(|| image::decode(bytes, fit).map(|image| (image.width, image.height)));
        self.slowest = self.slowest.max(start.elapsed());
        let used = PEAK.load(Ordering::Relaxed) - base;
        self.peak = self.peak.max(used);
        if let Some(estimate) = estimate {
            self.over_estimate = self.over_estimate.max(used.saturating_sub(estimate as usize));
        }
        self.cases += 1;
        match result {
            Ok(Ok(_)) => self.ok += 1,
            Ok(Err(_)) => {}
            Err(_) => {
                self.panics += 1;
                let dir = testdata().join("crash");
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join(format!("{}-{}.bin", label.replace(['/', '.'], "_"), self.panics));
                if self.panics <= 20 {
                    eprintln!("panic: {label} -> {}", path.display());
                    std::fs::write(path, bytes).unwrap();
                }
            }
        }
    }
}

fn scale() -> usize {
    std::env::var("IMAGE_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(1)
}

/// `dirs` の中から、小さい順に `count` 個
fn smallest(dirs: &[&str], exts: &[&str], count: usize) -> Vec<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = dirs
        .iter()
        .flat_map(|dir| files(dir, exts))
        .map(|path| (std::fs::metadata(&path).unwrap().len(), path))
        .collect();
    found.sort();
    found.into_iter().take(count).map(|(_, path)| path).collect()
}

fn fuzz(kind: &str, magic: &[u8], samples: Vec<PathBuf>) {
    let mut stats = Stats::default();
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for path in &samples {
        let original = std::fs::read(path).unwrap();
        let label = name(path);

        // 切り詰め（小さなファイルは全位置）
        let step = original.len() / 2048 + 1;
        for len in (0..original.len()).step_by(step) {
            stats.run(&label, &original[..len]);
        }

        // 先頭のほう（大きさなどが入っている）を 1 バイトずつ極端な値にする
        for at in 0..original.len().min(700) {
            for value in [0x00, 0xFF, 0x7F, 0x80] {
                let mut bytes = original.clone();
                bytes[at] = value;
                stats.run(&label, &bytes);
            }
        }

        // でたらめに 1〜4 バイト書き換える
        for _ in 0..300 * scale() {
            let mut bytes = original.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(bytes.len());
                bytes[at] = match rng.below(3) {
                    0 => rng.next() as u8,
                    1 => bytes[at] ^ 1 << rng.below(8),
                    _ => bytes[at].wrapping_add(1),
                };
            }
            stats.run(&label, &bytes);
        }

        // 途中から先を乱数にする
        for _ in 0..50 * scale() {
            let mut bytes = original.clone();
            let from = rng.below(bytes.len());
            for b in &mut bytes[from..] {
                *b = rng.next() as u8;
            }
            stats.run(&label, &bytes);
        }
    }

    // 先頭の印のあとが全部乱数
    for _ in 0..5000 * scale() {
        let mut bytes = magic.to_vec();
        bytes.extend((0..rng.below(2048)).map(|_| rng.next() as u8));
        if kind == "webp" && bytes.len() >= 16 {
            bytes[8..12].copy_from_slice(b"WEBP");
            bytes[12..16].copy_from_slice([b"VP8 ", b"VP8L", b"VP8X"][rng.below(3)]);
        }
        stats.run(kind, &bytes);
    }

    println!(
        "{kind}: {} files, {} cases ({} decoded), {} panics, slowest {:?}, peak {:.1} MB, over estimate {:.1} MB",
        samples.len(),
        stats.cases,
        stats.ok,
        stats.panics,
        stats.slowest,
        stats.peak as f64 / 1048576.0,
        stats.over_estimate as f64 / 1048576.0
    );
    assert_eq!(stats.panics, 0, "{kind}");
    assert!(stats.slowest < Duration::from_secs(20), "{kind}");
    // 上限（image::MEMORY）+ 見積もりに入れていない分（符号の表など）
    assert!(stats.peak < image::MEMORY + (48 << 20), "{kind}");
}

/// 正常な画像で、実際に使ったメモリが見積もり（`image::memory`）に収まっているか
fn estimates() {
    for (dirs, exts) in [
        (&["pngsuite", "png", "web"][..], &["png"][..]),
        (&["jpeg", "photo", "web"], &["jpg"]),
        (&["gif", "web"], &["gif"]),
        (&["webp", "libwebp", "web"], &["webp"]),
    ] {
        // （超えた分、使った量、見積もり、名前）
        let mut worst = (0usize, 0usize, 0u64, String::new());
        let mut count = 0;
        for path in dirs.iter().flat_map(|dir| files(dir, exts)) {
            let bytes = std::fs::read(&path).unwrap();
            for fit in [None, Some((100, 100))] {
                let Some(estimate) = image::memory(&bytes, fit) else { continue };
                let base = CURRENT.load(Ordering::Relaxed);
                PEAK.store(base, Ordering::Relaxed);
                if image::decode(&bytes, fit).is_err() {
                    continue;
                }
                let used = PEAK.load(Ordering::Relaxed) - base;
                count += 1;
                let over = used.saturating_sub(estimate as usize);
                if over >= worst.0 {
                    worst = (over, used, estimate, format!("{} {fit:?}", name(&path)));
                }
            }
        }
        if count > 0 {
            println!(
                "{}: {count} decodes, worst over estimate: used {} estimated {} ({})",
                exts[0], worst.1, worst.2, worst.3
            );
            // 見積もりに入れていないのは、符号の表や 1 行分の作業場所など
            assert!(worst.0 < 4 << 20, "{}", worst.3);
        }
    }
}

// メモリを数えるので、種類ごとの検査は 1 つのテストの中で順に走らせる
#[test]
fn broken_inputs() {
    estimates();
    // パニックは 1 行で表示する（数が多いと読めないので）
    std::panic::set_hook(Box::new(|info| {
        eprintln!("panic at {}", info.location().map(|l| l.to_string()).unwrap_or_default())
    }));
    fuzz("png", b"\x89PNG\r\n\x1a\n", smallest(&["pngsuite", "web"], &["png"], 60));
    fuzz("jpeg", &[0xFF, 0xD8, 0xFF], smallest(&["jpeg", "web"], &["jpg"], 14));
    fuzz("gif", b"GIF89a", smallest(&["gif"], &["gif"], 8));
    fuzz("webp", b"RIFF\0\0\0\0WEBP", smallest(&["libwebp", "webp"], &["webp"], 60));
    let _ = std::panic::take_hook();
}
