// 見本のページを描いて PNG にする
//   cargo run --release --example sample -- <出力フォルダ>
#[path = "../tests/common/mod.rs"]
mod common;

use layout::Rect;
use paint::Painter;

const WIDTH: usize = 1280;
const HEIGHT: usize = 900;
const AREA: Rect = Rect { x: 0, y: 72, w: WIDTH as i32, h: HEIGHT as i32 - 72 - 36 }; // 上下の帯を除いた所

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| String::from("."));
    let mut painter = Painter::new();
    let page = common::sample(&mut painter, AREA.w);
    let bottom = page.list.height - AREA.h;
    painter.set_page(page.list);
    common::add_images(&mut painter);
    println!("まだ渡していない画像: {:?}", painter.missing_images().collect::<Vec<_>>());
    if !common::load(&mut painter) {
        println!("fonts にフォントがない（./dev.sh build で焼く）。字は描かない");
    }

    let mut pixels = vec![0x30_3030; WIDTH * HEIGHT];
    let save = |name: &str, pixels: &[u32]| {
        let path = format!("{dir}/{name}.png");
        common::png(&path, WIDTH, HEIGHT, pixels);
        println!("{path}");
    };
    painter.draw(&mut pixels, WIDTH, AREA, (0, 0), None);
    save("top", &pixels);

    // 少しずつ下へ送る（ずらし描き）。途中でリンクを選ぶ
    let stops = [
        ("styles", 800, None),
        ("clip", 1250, None),
        ("link", 1250, Some(0)),
        ("link-next", 1250, Some(1)),
        ("images", 1900, None),
        ("images-clip", 2470, None),
        ("masks", 2820, None),
        ("bottom", bottom, Some(1)),
    ];
    let mut scroll = 0;
    for (name, to, focus) in stops {
        while scroll != to {
            scroll += (to - scroll).clamp(-37, 37);
            painter.draw(&mut pixels, WIDTH, AREA, (0, scroll), focus);
        }
        let dirty = painter.draw(&mut pixels, WIDTH, AREA, (0, scroll), focus);
        save(name, &pixels);

        // 作り直した Painter で全体を描いたものと比べる
        let mut whole = vec![0x30_3030; WIDTH * HEIGHT];
        let mut fresh = Painter::new();
        fresh.set_page(painter.page().clone());
        common::add_images(&mut fresh);
        common::load(&mut fresh);
        fresh.draw(&mut whole, WIDTH, AREA, (0, scroll), focus);
        let same = if whole == pixels { "同じ" } else { "違う" };
        println!(
            "  scroll {scroll}: 全体の描き直しと{same}。出し直す範囲 {dirty:?}。画像のメモリ {:?}",
            painter.image_memory()
        );
    }
}
