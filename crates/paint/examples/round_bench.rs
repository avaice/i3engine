// 角丸の項目をたくさん並べたページの描画時間を、角のない同じ並びと比べる
//   cargo run --release --example round_bench
use std::time::Instant;

use layout::{BoxShadow, DisplayList, Entry, Item, Rect, Shape};
use paint::Painter;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;

// 影つきのカード 4 x 3 枚（300 x 200、ぼかし 20px の外側の影と、内側の影）
fn cards() -> DisplayList {
    let mut list = DisplayList::default();
    for row in 0..3 {
        for col in 0..4 {
            let rect = Rect { x: col * 320 + 10, y: row * 235 + 15, w: 300, h: 200 };
            list.shadows.push(BoxShadow { radii: [128; 8], color: 0x6600_0000, dx: 0, dy: 4 * 16, blur: 20 * 16, spread: 0, inset: false });
            list.shadows.push(BoxShadow { radii: [128; 8], color: 0x3300_0000, dx: 0, dy: 0, blur: 8 * 16, spread: 0, inset: true });
            list.shapes.push(Shape { radii: [128; 8], ..Shape::default() });
            let (a, b) = (list.shadows.len() as u32 - 2, list.shadows.len() as u32 - 1);
            let shape = list.shapes.len() as u32 - 1;
            let mut push = |item: Item, extra: i32| {
                list.entries.push(Entry { top: rect.y - extra, bottom: rect.y + rect.h + extra, item });
            };
            push(Item::BoxShadow { rect, shadow: a }, 40);
            push(Item::RRect { rect, color: 0xFFFF_FFFF, shape, thumb: false }, 0);
            push(Item::BoxShadow { rect, shadow: b }, 0);
        }
    }
    list.width = WIDTH as i32;
    list.height = HEIGHT as i32;
    list
}

fn page(kind: u32) -> DisplayList {
    if kind == 2 {
        return cards();
    }
    let mut list = DisplayList::default();
    let push = |list: &mut DisplayList, item: Item, rect: Rect| {
        list.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item });
    };
    // 40 x 22 の升に、32px の丸と、枠線つきの角丸ボタンと、切り抜き
    for row in 0..22 {
        for col in 0..40 {
            let r = Rect { x: col * 32, y: row * 32, w: 30, h: 30 };
            let color = 0xFF00_0000 | (col as u32 * 6 << 16) | (row as u32 * 11 << 8) | 0x80;
            if kind == 0 {
                push(&mut list, Item::Rect { rect: r, color }, r);
                continue;
            }
            let shape = |list: &mut DisplayList, s: Shape| {
                list.shapes.push(s);
                list.shapes.len() as u32 - 1
            };
            match (row + col) % 3 {
                0 => {
                    let s = shape(&mut list, Shape { radii: [240; 8], ..Shape::default() });
                    push(&mut list, Item::RRect { rect: r, color, shape: s, thumb: false }, r);
                }
                1 => {
                    let s = shape(&mut list, Shape { radii: [96; 8], width: [16; 4], color: [0xFF11_2233; 4], ..Shape::default() });
                    push(&mut list, Item::RRect { rect: r, color, shape: s, thumb: false }, r);
                    push(&mut list, Item::RBorder { rect: r, shape: s, over: false }, r);
                }
                _ => {
                    let s = shape(&mut list, Shape { radii: [240; 8], ..Shape::default() });
                    push(&mut list, Item::PushRound { rect: r, shape: s }, r);
                    push(&mut list, Item::Rect { rect: r, color }, r);
                    list.entries.push(Entry { top: r.y, bottom: r.y + r.h, item: Item::PopClip });
                }
            }
        }
    }
    list.width = WIDTH as i32;
    list.height = HEIGHT as i32;
    list
}

fn main() {
    let mut pixels = vec![0; WIDTH * HEIGHT];
    let area = Rect { x: 0, y: 0, w: WIDTH as i32, h: HEIGHT as i32 };
    for (name, kind) in [("角なし 880 個", 0), ("角丸 880 個（塗り・枠・切り抜き）", 1), ("影つきカード 12 枚（ぼかし 20px の外側 + 内側）", 2)] {
        let mut painter = Painter::new();
        painter.set_page(page(kind));
        let times = 200;
        let start = Instant::now();
        for _ in 0..times {
            painter.invalidate();
            painter.draw(&mut pixels, WIDTH, area, (0, 0), None);
        }
        println!("{name}: {} µs / 画面", start.elapsed().as_micros() / times);
    }
}
