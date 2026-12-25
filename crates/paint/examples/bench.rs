// 縦に長いページで、1画面ぶんの描画と、少し送ったときの描画の時間を計る
//   cargo run --release --example bench
#[path = "../tests/common/mod.rs"]
mod common;

use std::time::Instant;

use layout::Rect;
use paint::Painter;

const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;
const AREA: Rect = Rect { x: 0, y: 72, w: WIDTH as i32, h: HEIGHT as i32 - 72 - 36 };

// f を times 回動かして、1回あたりのマイクロ秒
fn time(times: u32, mut f: impl FnMut(u32)) -> u128 {
    let start = Instant::now();
    for i in 0..times {
        f(i);
    }
    start.elapsed().as_micros() / times as u128
}

// 画像1枚を、source の大きさから size の大きさにして描く時間（地を塗る時間は引く）
fn images() {
    println!("画像1枚の描画（µs）: 作って描く / 覚えたものを描く");
    let mut pixels = vec![0; WIDTH * HEIGHT];
    let mut blank = Painter::new();
    blank.set_page(common::Page::default().list);
    let fill = time(50, |_| {
        blank.invalidate();
        blank.draw(&mut pixels, WIDTH, AREA, (0, 0), None);
    });
    let cases = [
        ("等倍", (1200, 800), (1200, 800)),
        ("1/2 に縮小", (1200, 800), (600, 400)),
        ("1/3 に縮小", (1800, 1200), (600, 400)),
        ("0.7 倍に縮小", (1200, 800), (840, 560)),
        ("2 倍に拡大", (300, 200), (600, 400)),
        ("1.5 倍に拡大", (800, 532), (1200, 798)),
    ];
    for (name, source, size) in cases {
        for opaque in [true, false] {
            let mut image = common::photo(source.0, source.1);
            if !opaque {
                image.opaque = false;
                image
                    .pixels
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, pixel)| *pixel = *pixel & 0xFF_FFFF | (i as u32 % 256) << 24);
            }
            let mut painter = Painter::new();
            assert!(painter.add_image("photo", image));
            // 幅を1画素ずつ変えて、毎回作らせる
            let same = (source.0 as i32, source.1 as i32) == size;
            let fresh = time(20, |i| {
                let mut page = common::Page::default();
                page.image("photo", 10, 10, size.0 + if same { 0 } else { i as i32 + 1 }, size.1);
                painter.set_page(page.list);
                painter.draw(&mut pixels, WIDTH, AREA, (0, 0), None);
            });
            let mut page = common::Page::default();
            page.image("photo", 10, 10, size.0, size.1);
            painter.set_page(page.list);
            painter.draw(&mut pixels, WIDTH, AREA, (0, 0), None);
            let kept = time(50, |_| {
                painter.invalidate();
                painter.draw(&mut pixels, WIDTH, AREA, (0, 0), None);
            });
            let kind = if opaque { "不透明" } else { "透ける" };
            let (from, to) = (format!("{}x{}", source.0, source.1), format!("{}x{}", size.0, size.1));
            println!(
                "  {name:<10} {from:>9} -> {to:>9} {kind}: {:>6} / {:>6}",
                fresh.saturating_sub(fill),
                kept.saturating_sub(fill)
            );
        }
    }
}

fn main() {
    images();
    println!("{WIDTH}x{HEIGHT}、描く範囲 {}x{}（時間は µs）", AREA.w, AREA.h);
    println!(
        "{:>8} {:>10} {:>9} {:>9} {:>9} {:>9} {:>9}",
        "項目", "高さ", "索引", "全体", "送り8", "送り40", "送り200"
    );
    for entries in [5_000, 50_000, 200_000] {
        let mut painter = Painter::new();
        let page = common::long(&mut painter, AREA.w, entries);
        let (count, height) = (page.list.entries.len(), page.list.height);
        let list = page.list.clone();
        let index = time(5, |_| painter.set_page(list.clone())) - time(5, |_| drop(list.clone()));
        if !common::load(&mut painter) {
            println!("fonts にフォントがない（./dev.sh build で焼く）。字は描かない");
        }
        let mut pixels = vec![0; WIDTH * HEIGHT];
        let middle = height / 2;
        let whole = time(50, |i| {
            painter.invalidate();
            painter.draw(&mut pixels, WIDTH, AREA, (0, middle + i as i32 * 7), None);
        });
        let mut steps = [0; 3];
        for (step, by) in steps.iter_mut().zip([8, 40, 200]) {
            painter.draw(&mut pixels, WIDTH, AREA, (0, middle), None);
            *step = time(200, |i| {
                painter.draw(&mut pixels, WIDTH, AREA, (0, middle + (i as i32 + 1) * by), None);
            });
        }
        println!("{count:>8} {height:>10} {index:>9} {whole:>9} {:>9} {:>9} {:>9}", steps[0], steps[1], steps[2]);
    }
}
