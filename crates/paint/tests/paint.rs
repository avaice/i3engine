mod common;

use common::{Page, spec};
use layout::{DisplayList, Entry, FontSpec, Item, Link, Measure, Rect};
use paint::Painter;

const WIDTH: usize = 640;
const HEIGHT: usize = 480;
const EDGE: u32 = 0x12_3456; // 描く範囲の外に置いておく色
const ALL: Rect = Rect { x: 0, y: 0, w: WIDTH as i32, h: HEIGHT as i32 };

fn random(seed: &mut u64, max: i32) -> i32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((*seed >> 33) % max.max(1) as u64) as i32
}

fn painter(list: DisplayList) -> Painter {
    let mut painter = Painter::new();
    painter.set_page(list);
    painter
}

// 1回で全体を描いた結果
fn whole(painter: &mut Painter, area: Rect, scroll: (i32, i32), focus: Option<usize>) -> Vec<u32> {
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    painter.invalidate();
    assert_eq!(painter.draw(&mut pixels, WIDTH, area, scroll, focus).is_some(), area.w > 0 && area.h > 0);
    pixels
}

fn at(pixels: &[u32], x: usize, y: usize) -> u32 {
    pixels[y * WIDTH + x]
}

#[test]
fn rects_blend_and_clip() {
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.rect(10, 10, 100, 100, 0xFF00_00FF);
    page.rect(60, 10, 100, 100, 0x80FF_0000); // 半分だけ青に重なる
    page.rect(200, 10, 50, 50, 0x00FF_0000); // 透明
    page.push_clip(300, 10, 100, 100);
    page.push_clip(350, 60, 100, 100);
    page.rect(0, 0, 640, 480, 0xFF00_8000);
    page.pop_clip();
    page.rect(300, 10, 20, 500, 0xFF80_0000);
    page.pop_clip();
    page.pop_clip(); // 余分な PopClip は無視する
    page.rect(500, 400, 20, 20, 0xFF11_2233);
    let pixels = whole(&mut painter(page.list), ALL, (0, 0), None);
    assert_eq!(at(&pixels, 5, 5), 0xFF_FFFF);
    assert_eq!(at(&pixels, 20, 20), 0x00_00FF);
    assert_eq!(at(&pixels, 80, 20), 0x80_007F); // 青と赤が半分ずつ
    assert_eq!(at(&pixels, 130, 20), 0xFF_7F7F); // 白と赤が半分ずつ
    assert_eq!(at(&pixels, 210, 20), 0xFF_FFFF);
    assert_eq!(at(&pixels, 349, 80), 0xFF_FFFF); // 内側の切り抜きの外
    assert_eq!(at(&pixels, 350, 60), 0x00_8000);
    assert_eq!(at(&pixels, 399, 109), 0x00_8000);
    assert_eq!(at(&pixels, 400, 80), 0xFF_FFFF); // 外側の切り抜きの外
    assert_eq!(at(&pixels, 380, 110), 0xFF_FFFF);
    assert_eq!(at(&pixels, 310, 109), 0x80_0000);
    assert_eq!(at(&pixels, 310, 110), 0xFF_FFFF);
    assert_eq!(at(&pixels, 510, 410), 0x11_2233);
}

#[test]
fn draws_only_inside_the_area() {
    let mut page = Page::default();
    page.list.background = 0x8000_0000; // 半透明の地は白に重ねる
    page.rect(-100, -100, 5000, 150, 0xFFFF_0000);
    let area = Rect { x: 40, y: 30, w: 300, h: 200 };
    let pixels = whole(&mut painter(page.list), area, (0, -20), None);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let inside = (40..340).contains(&x) && (30..230).contains(&y);
            let expected = if !inside {
                EDGE
            } else if y < 30 + 70 {
                0xFF_0000
            } else {
                0x7F_7F7F
            };
            assert_eq!(at(&pixels, x, y), expected, "({x}, {y})");
        }
    }
}

// いろいろな順に送っても、全体を描き直したものと同じ画素になる。出し直す範囲の外は変わらない
fn scroll_and_compare(mut painter: Painter, area: Rect, links: usize) {
    let height = painter.page().height;
    let mut reference = Painter::new();
    reference.set_page(painter.page().clone());
    common::add_images(&mut reference);
    assert!(common::load(&mut reference));

    let mut seed = 7;
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    let (mut scroll, mut across, mut focus) = (0, 0, None);
    for step in 0..500 {
        match random(&mut seed, 12) {
            0 => scroll = random(&mut seed, height + 400) - 200,
            1 => focus = (links > 0).then(|| random(&mut seed, links as i32 + 1) as usize), // 範囲の外の番号も混ぜる
            2 => focus = None,
            3 if step % 4 == 0 => {
                // 画像が届く・差し替わる
                let src = ["gradient.png", "missing.png", "disc.png"][step / 4 % 3];
                let size = 20 + random(&mut seed, 200) as u32;
                let image = common::image(size, 50, step % 8 == 0, |x, y| {
                    (x * 255 / size) << 24 | x << 16 | y << 8 | step as u32
                });
                assert!(painter.add_image(src, image.clone()) && reference.add_image(src, image));
            }
            3 => {}
            4 => scroll += random(&mut seed, 2 * area.h) - area.h,
            5 => across = random(&mut seed, 2 * area.w) - area.w,
            6 => across += random(&mut seed, 121) - 60,
            _ => scroll += random(&mut seed, 121) - 60,
        }
        let before = pixels.clone();
        let dirty = painter.draw(&mut pixels, WIDTH, area, (across, scroll), focus);
        let expected = whole(&mut reference, area, (across, scroll), focus);
        if let Some(wrong) = (0..pixels.len()).find(|&i| pixels[i] != expected[i]) {
            common::png(concat!(env!("CARGO_TARGET_TMPDIR"), "/got.png"), WIDTH, HEIGHT, &pixels);
            common::png(concat!(env!("CARGO_TARGET_TMPDIR"), "/expected.png"), WIDTH, HEIGHT, &expected);
            panic!("step {step}: scroll {across} {scroll}, focus {focus:?}: ({}, {}) differs", wrong % WIDTH, wrong / WIDTH);
        }
        let dirty = dirty.unwrap_or(Rect { x: 0, y: 0, w: 0, h: 0 });
        for (i, (new, old)) in pixels.iter().zip(&before).enumerate() {
            let (x, y) = ((i % WIDTH) as i32, (i / WIDTH) as i32);
            let inside = x >= dirty.x && x < dirty.x + dirty.w && y >= dirty.y && y < dirty.y + dirty.h;
            assert!(inside || new == old, "step {step}: ({x}, {y}) changed outside {dirty:?}");
        }
    }
}

#[test]
fn scrolling_matches_a_full_redraw() {
    let mut painter = Painter::new();
    let page = common::sample(&mut painter, 600);
    if painter.missing().is_some() {
        println!("fonts にフォントがないので飛ばす");
        return;
    }
    let links = page.list.links.len();
    painter.set_page(page.list);
    common::add_images(&mut painter);
    assert!(common::load(&mut painter));
    scroll_and_compare(painter, Rect { x: 20, y: 40, w: 600, h: 400 }, links);

    // 幅いっぱい（まとめて動かす道）
    let mut painter = Painter::new();
    let page = common::sample(&mut painter, WIDTH as i32);
    painter.set_page(page.list);
    common::add_images(&mut painter);
    assert!(common::load(&mut painter));
    scroll_and_compare(painter, Rect { x: 0, y: 40, w: WIDTH as i32, h: 400 }, links);
}

// 行の範囲（top / bottom）が字の絵より狭くても、ずらし描きで字が欠けない
#[test]
fn scrolling_matches_with_tight_line_boxes() {
    let mut painter = Painter::new();
    let mut page = common::sample(&mut painter, 600);
    if painter.missing().is_some() {
        return;
    }
    for entry in &mut page.list.entries {
        if let Item::Text { y, .. } = entry.item {
            (entry.top, entry.bottom) = (y - 4, y);
        }
    }
    painter.set_page(page.list);
    common::add_images(&mut painter);
    assert!(common::load(&mut painter));
    scroll_and_compare(painter, Rect { x: 20, y: 40, w: 600, h: 400 }, 2);
}

// 長い文字列は見えている所だけを描く。font で全部を描いたものと同じ画素になる
#[test]
fn long_text_is_trimmed_without_changing_pixels() {
    let mut painter = Painter::new();
    let line = "長い1行の文章 A long line of text, WAVE fjord. ".repeat(40);
    for (x, italic) in [(-9000, true), (-9000, false), (-3, true), (250, false), (-40000, false)] {
        let font = FontSpec { italic, ..spec(32) };
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        page.push_clip(-50000, 0, 50300, 100);
        page.text(&mut painter, x, 10, font, 0xFF00_0000, &line);
        if painter.missing().is_some() {
            println!("fonts にフォントがないので飛ばす");
            return;
        }
        let Item::Text { y, .. } = page.list.entries[1].item else { panic!() };
        painter.set_page(page.list);
        assert!(common::load(&mut painter));
        let pixels = whole(&mut painter, ALL, (0, 0), None);

        let mut fonts = font::Fonts::new();
        let style = font::Style { italic, ..Default::default() };
        let font = loop {
            match fonts.font(style, 32) {
                Ok(font) => break font,
                Err(missing) => {
                    fonts.add(std::fs::read(format!("{}/{}", common::FONTS, &*missing.file())).unwrap()).unwrap()
                }
            }
        };
        let mut expected = vec![0xFF_FFFF; WIDTH * HEIGHT];
        let clip = font::Rect { x0: 0, y0: 0, x1: 300, y1: 100 };
        let mut target = font::Target { pixels: &mut expected, width: WIDTH, height: HEIGHT, stride: WIDTH, clip };
        fonts.draw(&mut target, font, x * 64, y, 0, &line);
        assert!(pixels == expected, "x {x}, italic {italic}");
        assert_eq!(pixels.iter().any(|&pixel| pixel != 0xFF_FFFF), x > -40000);
    }
}

#[test]
fn missing_fonts_are_reported_and_loaded() {
    let mut painter = Painter::new();
    assert!(painter.missing().is_none());
    let font = FontSpec { mono: true, ..spec(28) };
    // ファイルがない間は、およその幅を返す
    assert_eq!(painter.measure().width(font, "ab字"), 28 * 64 * 2);
    assert!(painter.measure().metrics(font).ascent > 0);
    assert_eq!(painter.missing().unwrap().file(), "sans.ttf");
    assert!(!painter.add_font(vec![1, 2, 3]));

    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.list.text = String::from("字 text");
    let item = Item::Text { x: 10, y: 50, font, color: 0xFF00_0000, start: 0, len: 8 };
    page.list.entries.push(Entry { top: 20, bottom: 60, item });
    painter.set_page(page.list);
    assert_eq!(painter.missing().unwrap().file(), "sans.ttf");
    // フォントがなくても描ける（字は出ない）
    assert!(whole(&mut painter, ALL, (0, 0), None).iter().all(|&pixel| pixel == 0xFF_FFFF));
    if !common::load(&mut painter) {
        println!("fonts にフォントがないので、ここまで");
        return;
    }
    assert!(painter.missing().is_none());
    assert!(whole(&mut painter, ALL, (0, 0), None).iter().any(|&pixel| pixel != 0xFF_FFFF));
    let width = painter.measure().width(font, "ab");
    assert!(width > 0 && width == painter.measure().advance(font, 'a') + painter.measure().advance(font, 'b'));
    assert!(painter.missing().is_none());
}

// 壊れた表示リストや、おかしな描き先でもパニックしない
#[test]
fn never_panics() {
    let edges =
        [i32::MIN, i32::MIN + 1, -1_000_000, -300, -1, 0, 1, 7, 300, 639, 640, 1_000_000, i32::MAX - 1, i32::MAX];
    let colors = [0, 0xFF00_0000, 0x80FF_FFFF, 0x01AB_CDEF, 0xFFFF_FFFF, 0xFE12_3456];
    let mut seed = 99;
    let mut loaded = Painter::new();
    let fonts = [
        spec(0),
        spec(1),
        spec(16),
        spec(32),
        spec(33),
        spec(u16::MAX),
        FontSpec { mono: true, bold: true, italic: true, px: 28, weight: 700, family: 0, vary: 0, features: 0, synth: 3, letter: 0, word: 0, turn: 0, glyphs: Default::default() },
    ];
    for &font in &fonts {
        common::metrics(&mut loaded, font);
    }
    for round in 0..300 {
        let mut pick = |from: &[i32]| from[random(&mut seed, from.len() as i32) as usize];
        let mut list = DisplayList { text: "日本語 and English ".repeat(30), ..DisplayList::default() };
        for _ in 0..200 {
            let rect = Rect { x: pick(&edges), y: pick(&edges), w: pick(&edges), h: pick(&edges) };
            let color = colors[(pick(&edges) as u32 % colors.len() as u32) as usize];
            let item = match pick(&[0, 1, 2, 3, 4, 5, 6, 6]) {
                6 if color & 1 == 0 => Item::Image { rect, image: pick(&[0, 0, 1, 1, 2, 3, 4, -1]) as u32, pixelated: color & 2 == 0 },
                6 => Item::Mask { rect, image: pick(&[0, 0, 1, 1, 2, 3, 4, -1]) as u32, color },
                0 | 1 => Item::Rect { rect, color },
                2 | 3 => Item::Text {
                    x: rect.x,
                    y: rect.y,
                    font: fonts[(rect.w as u32 % fonts.len() as u32) as usize],
                    color,
                    start: pick(&[0, 1, 2, 3, 100, 539, 540, 541, -1]) as u32,
                    len: pick(&[0, 1, 2, 3, 400, 540, -1]) as u32,
                },
                4 => Item::PushClip { rect },
                _ => Item::PopClip,
            };
            list.entries.push(Entry { top: pick(&edges), bottom: pick(&edges), item });
        }
        for _ in 0..3 {
            let rects = (0..4).map(|_| Rect { x: pick(&edges), y: pick(&edges), w: pick(&edges), h: pick(&edges) });
            list.links.push(Link { node: 0, href: String::new(), rects: rects.collect() });
        }
        list.images = ["a", "b", "a", "never"].map(String::from).to_vec();
        list.background = colors[round % colors.len()];
        list.width = pick(&edges);
        list.height = pick(&edges);
        loaded.set_page(list);
        let size = [1, 2, 3, 40, 300][round % 5];
        assert!(loaded.add_image("a", common::image(size, 7, round % 2 == 0, |x, y| x << 24 | y)));
        assert!(loaded.add_image("b", common::image(5, size, false, |x, y| (x * 60) << 24 | y)));
        // 大きさと画素の数が合わないものは受け取らない
        for (width, height, count) in
            [(0, 0, 0), (0, 5, 0), (3, 3, 8), (3, 3, 10), (u32::MAX, u32::MAX, 1), (1 << 25, 1, 0)]
        {
            let image = paint::Image { pixels: vec![0; count], width, height, natural: (9, 9), opaque: false };
            assert!(!loaded.add_image("b", image));
        }
        if round % 50 == 49 {
            loaded.forget_images();
        }
        let mut pixels = vec![EDGE; WIDTH * HEIGHT + 17];
        for _ in 0..12 {
            let area = match pick(&[0, 1, 2]) {
                0 => ALL,
                1 => Rect { x: 20, y: 30, w: 500, h: 300 },
                _ => Rect { x: pick(&edges), y: pick(&edges), w: pick(&edges), h: pick(&edges) },
            };
            let scroll = pick(&[i32::MIN, -1_000_000, -5, 0, 3, 40, 299, 300, 301, 1_000_000, i32::MAX]);
            let focus = [None, Some(0), Some(2), Some(3), Some(usize::MAX)][pick(&[0, 1, 2, 3, 4]) as usize];
            let width = [WIDTH, WIDTH, WIDTH, 0, 1, 639, 641, usize::MAX][pick(&[0, 1, 2, 3, 4, 5, 6, 7]) as usize];
            loaded.draw(&mut pixels, width, area, (0, scroll), focus);
        }
        loaded.draw(&mut [], WIDTH, ALL, (0, 0), None);
        loaded.draw(&mut pixels[..WIDTH - 1], WIDTH, ALL, (0, 0), None);
    }
}

fn solid(width: u32, height: u32, color: u32) -> paint::Image {
    common::image(width, height, false, |_, _| color)
}

#[test]
fn images_scale_and_blend() {
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.image("stripes", 10, 10, 64, 32); // 等倍
    page.image("stripes", 100, 10, 32, 16); // 半分: 縞が灰色にならされる
    page.image("stripes", 150, 10, 16, 8);
    page.image("ramp", 200, 10, 64, 20); // 拡大: 黒から白へなめらかに変わる
    page.image("half", 300, 10, 20, 20); // 半透明の赤
    page.image("half", 340, 10, 50, 50);
    page.image("edge", 400, 10, 1, 1); // 不透明な赤と、透明な緑を1画素に縮める
    page.image("clear", 420, 10, 30, 30);
    page.image("never", 460, 10, 30, 30); // 渡していない
    page.list.entries.push(Entry {
        top: 10,
        bottom: 40,
        item: Item::Image { rect: Rect { x: 500, y: 10, w: 30, h: 30 }, image: 99, pixelated: false },
    });
    page.push_clip(20, 100, 40, 10);
    page.image("stripes", -30, 90, 640, 320); // 拡大して、切り抜く
    page.pop_clip();
    let mut painter = painter(page.list);
    assert_eq!(painter.missing_images().collect::<Vec<_>>(), ["stripes", "ramp", "half", "edge", "clear", "never"]);
    assert_eq!(painter.measure().image_size("stripes"), None);
    let stripes = common::image(64, 32, true, |x, _| [0x1200_0000, 0x12FF_FFFF][(x % 2) as usize]);
    assert!(painter.add_image("stripes", paint::Image { natural: (640, 320), ..stripes }));
    assert!(painter.add_image("ramp", common::image(2, 1, false, |x, _| [0xFF00_0000, 0xFFFF_FFFF][x as usize])));
    assert!(painter.add_image("half", solid(20, 20, 0x80FF_0000)));
    assert!(painter.add_image("edge", common::image(2, 1, false, |x, _| [0xFFFF_0000, 0x0000_FF00][x as usize])));
    assert!(painter.add_image("clear", solid(3, 3, 0x0012_3456)));
    assert_eq!(painter.missing_images().collect::<Vec<_>>(), ["never"]);
    assert_eq!(painter.measure().image_size("stripes"), Some((640, 320))); // 元の大きさを答える
    assert_eq!(painter.measure().image_size("half"), Some((20, 20)));
    let pixels = whole(&mut painter, ALL, (0, 0), None);

    assert_eq!((at(&pixels, 10, 10), at(&pixels, 11, 41), at(&pixels, 74, 10)), (0, 0xFF_FFFF, 0xFF_FFFF));
    assert!((100..132).all(|x| (10..26).all(|y| at(&pixels, x, y) == 0x80_8080)));
    assert!((150..166).all(|x| (10..18).all(|y| at(&pixels, x, y) == 0x80_8080)));
    assert_eq!((at(&pixels, 132, 10), at(&pixels, 100, 26)), (0xFF_FFFF, 0xFF_FFFF));
    let ramp: Vec<u32> = (200..264).map(|x| at(&pixels, x, 20)).collect();
    assert_eq!((ramp[0], ramp[63]), (0, 0xFF_FFFF));
    assert!(ramp.windows(2).all(|pair| pair[0] <= pair[1] && pair[1] - pair[0] <= 0x0A_0A0A));
    assert!(ramp.iter().all(|gray| gray >> 16 == gray & 0xFF && gray >> 8 & 0xFF == gray & 0xFF));
    for (x, y) in [(300, 10), (319, 29), (340, 10), (389, 59), (365, 30)] {
        assert_eq!(at(&pixels, x, y), 0xFF_7F7F, "({x}, {y})");
    }
    assert_eq!(at(&pixels, 400, 10), 0xFF_7F7F); // 緑が混ざらない
    assert!((420..540).all(|x| (10..40).all(|y| at(&pixels, x, y) == 0xFF_FFFF)));
    // 切り抜きの中だけに、10倍に伸ばした縞が出る（補間するので、真っ白にはならない）
    for y in 90..120 {
        for x in 0..80 {
            let inside = (20..60).contains(&x) && (100..110).contains(&y);
            assert_eq!(at(&pixels, x, y) == 0xFF_FFFF, !inside, "({x}, {y})");
        }
    }
    let (kept, scaled) = painter.image_memory();
    assert!(
        kept >= (64 * 32 + 2 + 400 + 2 + 9) * 4 && scaled >= (32 * 16 + 16 * 8 + 64 * 20 + 50 * 50 + 1 + 30 * 30) * 4
    );
    painter.forget_images();
    assert_eq!(painter.image_memory(), (0, 0));
    assert_eq!(painter.missing_images().count(), 6);
    assert!(whole(&mut painter, ALL, (0, 0), None).iter().all(|&pixel| pixel == 0xFF_FFFF));
}

// 画像が届いたら、置いた所だけを描き直して、その範囲を返す
#[test]
fn a_new_image_repaints_only_its_place() {
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.image("a", 50, 100, 40, 30);
    page.image("b", 300, 500, 40, 30);
    page.image("a", 200, 150, 10, 10);
    let mut painter = painter(page.list);
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 20), None), Some(ALL));
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 20), None), None);
    assert!(painter.add_image("a", solid(4, 3, 0xFF00_00FF)));
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 20), None), Some(Rect { x: 50, y: 80, w: 160, h: 60 }));
    assert_eq!((at(&pixels, 50, 80), at(&pixels, 209, 139), at(&pixels, 210, 139)), (0x00_00FF, 0x00_00FF, 0xFF_FFFF));
    // 見えていない所の画像なら、描き直さない
    assert!(painter.add_image("b", solid(4, 3, 0xFF00_FF00)));
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 20), None), None);
    assert!(painter.add_image("unused", solid(4, 3, 0xFF00_FF00)));
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 20), None), None);
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 200), None), Some(ALL));
    assert_eq!(at(&pixels, 300, 300), 0x00_FF00);
}

#[test]
fn masks_paint_the_color_through_the_shape() {
    const COLOR: u32 = 0xFF20_4060;
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.mask("shape", 10, 10, 4, 1, COLOR); // 等倍
    page.mask("shape", 10, 20, 4, 1, 0x8020_4060); // 半透明の色
    page.rect(20, 20, 1, 1, 0x8020_4060);
    page.mask("shape", 10, 30, 4, 1, 0x0020_4060); // 透明な色
    page.mask("photo", 100, 10, 30, 20, COLOR); // 不透明な画像は、全面が型
    page.mask("photo", 100, 40, 30, 20, 0x8020_4060);
    page.rect(140, 40, 30, 20, 0x8020_4060);
    page.mask("solid", 200, 10, 30, 30, COLOR); // 拡大と縮小
    page.mask("half", 240, 10, 30, 30, COLOR);
    page.mask("half", 280, 10, 3, 3, COLOR);
    page.mask("never", 320, 10, 30, 30, COLOR); // 渡していないものは、塗りつぶさない
    page.list.entries.push(Entry {
        top: 0,
        bottom: 99,
        item: Item::Mask { rect: Rect { x: 360, y: 10, w: 30, h: 30 }, image: 99, color: COLOR },
    });
    page.push_clip(410, 20, 10, 5);
    page.mask("solid", 400, 10, 30, 30, COLOR);
    page.pop_clip();
    page.mask("solid", -15, 100, 30, 30, COLOR); // 画面の外にはみ出す
    page.image("shape", 10, 60, 4, 1); // 同じ画像を、画像としても使う
    let mut painter = painter(page.list);
    // まだ1つも届いていなければ、マスクは何も描かない（出るのは Rect の2つだけ）
    assert_eq!(whole(&mut painter, ALL, (0, 0), None).iter().filter(|&&pixel| pixel != 0xFF_FFFF).count(), 1 + 30 * 20);

    let shape = [0xFFAA_BBCC, 0x80FF_0000, 0x0000_FF00, 0xFF00_0000];
    assert!(painter.add_image("shape", common::image(4, 1, false, |x, _| shape[x as usize])));
    assert!(painter.add_image("photo", common::image(3, 2, true, |x, y| x << 24 | y)));
    assert!(painter.add_image("solid", solid(3, 3, 0xFF11_2233)));
    assert!(painter.add_image("half", solid(9, 9, 0x8011_2233)));
    let pixels = whole(&mut painter, ALL, (0, 0), None);
    let row =
        |x: usize, y: usize| [at(&pixels, x, y), at(&pixels, x + 1, y), at(&pixels, x + 2, y), at(&pixels, x + 3, y)];

    // 不透明な所は色、半分の所は半分、透明な所は地のまま。画像の色は出ない
    assert_eq!(row(10, 10), [0x20_4060, 0x8F_9FAF, 0xFF_FFFF, 0x20_4060]);
    let faint = at(&pixels, 20, 20); // 同じ色の Rect
    assert_eq!(faint, 0x8F_9FAF);
    assert_eq!(row(10, 20), [faint, 0xC7_CFD7, 0xFF_FFFF, faint]);
    assert_eq!(row(10, 30), [0xFF_FFFF; 4]);
    assert_eq!(row(10, 60), [0xAA_BBCC, 0xFF_7F7F, 0xFF_FFFF, 0]);
    assert!((100..130).all(|x| (10..30).all(|y| at(&pixels, x, y) == 0x20_4060)));
    assert!(
        (100..130).all(|x| (40..60).all(|y| at(&pixels, x, y) == at(&pixels, x + 40, y) && at(&pixels, x, y) == faint))
    );
    assert!((200..230).all(|x| (10..40).all(|y| at(&pixels, x, y) == 0x20_4060)));
    assert!((240..270).all(|x| (10..40).all(|y| at(&pixels, x, y) == 0x8F_9FAF)));
    assert!((280..283).all(|x| (10..13).all(|y| at(&pixels, x, y) == 0x8F_9FAF)));
    assert!((284..400).all(|x| (0..50).all(|y| at(&pixels, x, y) == 0xFF_FFFF)));
    for y in 0..50 {
        for x in 395..440 {
            let inside = (410..420).contains(&x) && (20..25).contains(&y);
            assert_eq!(at(&pixels, x, y), if inside { 0x20_4060 } else { 0xFF_FFFF }, "({x}, {y})");
        }
    }
    assert_eq!((at(&pixels, 0, 100), at(&pixels, 14, 129), at(&pixels, 15, 129)), (0x20_4060, 0x20_4060, 0xFF_FFFF));
}

// マスクの画像が後から届いたら、その場所を描き直す
#[test]
fn a_new_mask_image_repaints_its_place() {
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.mask("icon", 50, 100, 16, 16, 0xFF00_8000);
    let mut painter = painter(page.list);
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 0), None), Some(ALL));
    assert!(pixels.iter().all(|&pixel| pixel == 0xFF_FFFF));
    assert!(painter.add_image("icon", solid(16, 16, 0xFF00_0000)));
    assert_eq!(painter.draw(&mut pixels, WIDTH, ALL, (0, 0), None), Some(Rect { x: 50, y: 100, w: 16, h: 16 }));
    assert_eq!((at(&pixels, 50, 100), at(&pixels, 65, 115), at(&pixels, 66, 115)), (0x00_8000, 0x00_8000, 0xFF_FFFF));
}

// 項目を足す・抜く・変えると、違う所だけを描いても、全部描いたのと同じになる
#[test]
fn a_changed_page_repaints_to_the_same_pixels() {
    use layout::{BoxShadow, Entry, Item, LineKind, Shape};
    let mut seed = 7u64;
    let mut random = |max: i32| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) % max as u64) as i32
    };
    let (width, height) = (300usize, 260usize);
    let area = Rect { x: 0, y: 0, w: width as i32, h: height as i32 };
    // 1 つぶん（組なら、始まりと中身と終わり）
    let mut block = |list: &mut DisplayList| -> Vec<Entry> {
        let rect = Rect { x: random(280), y: random(700), w: 10 + random(120), h: 10 + random(200) };
        let color = 0xFF00_0000 | random(0xFF_FFFF) as u32;
        let entry = |item: Item| Entry { top: rect.y, bottom: rect.y + rect.h, item };
        let inner = Rect { x: rect.x + 3, y: rect.y + 2, w: rect.w, h: rect.h / 2 };
        let fill = Entry { top: inner.y, bottom: inner.y + inner.h, item: Item::Rect { rect: inner, color } };
        list.shapes.push(Shape { radii: [random(300) as u16; 8], width: [32; 4], color: [color; 4], style: [LineKind::Solid; 4], gap: [0; 2] });
        let shape = list.shapes.len() as u32 - 1;
        match random(6) {
            0 => vec![entry(Item::RRect { rect, color, shape, thumb: false })],
            1 => vec![entry(Item::RBorder { rect, shape, over: false })],
            2 => {
                list.shadows.push(BoxShadow { radii: [64; 8], color: 0x8000_0000, dx: 0, dy: 64, blur: 160, spread: 0, inset: false });
                vec![Entry { top: rect.y - 20, bottom: rect.y + rect.h + 24, item: Item::BoxShadow { rect, shadow: list.shadows.len() as u32 - 1 } }]
            }
            3 => vec![entry(Item::PushRound { rect, shape }), fill, entry(Item::PopClip)],
            4 => vec![entry(Item::PushOpacity { rect, alpha: 100, transform: u32::MAX }), fill, entry(Item::PushRound { rect: inner, shape }), fill, entry(Item::PopClip), entry(Item::PopClip)],
            _ => vec![fill],
        }
    };
    let mut page = DisplayList { background: 0xFFFF_FFFF, ..Default::default() };
    let mut blocks: Vec<Vec<Entry>> = (0..40).map(|_| block(&mut page)).collect();
    let mut painter = Painter::new();
    let mut pixels = vec![0; width * height];
    let mut part = 0;
    for step in 0..300 {
        let at = step * 7 % blocks.len();
        match step % 4 {
            0 => blocks[at] = block(&mut page),
            1 => blocks.insert(at, block(&mut page)),
            2 => drop(blocks.remove(at)),
            _ => blocks.swap(at, 0),
        }
        // 全体を 1 つの組で囲む
        let whole = Rect { x: 0, y: 0, w: 300, h: 600 };
        let around = |item| Entry { top: 0, bottom: 600, item };
        page.entries = vec![around(Item::PushOpacity { rect: whole, alpha: 200, transform: u32::MAX })];
        page.entries.extend(blocks.iter().flatten().copied());
        page.entries.push(around(Item::PopClip));
        let scroll = (step as i32 / 5 * 13) % 400;
        painter.set_page(page.clone());
        let drawn = painter.draw(&mut pixels, width, area, (0, scroll), None);
        part += drawn.is_none_or(|r| r.h < height as i32) as i32;
        let mut fresh = Painter::new();
        fresh.set_page(page.clone());
        let mut whole = vec![0; width * height];
        fresh.draw(&mut whole, width, area, (0, scroll), None);
        assert!(pixels == whole, "step {step}");
    }
    assert!(part > 150, "{part}");
}

#[test]
fn overlaid_places_are_erased_after_scrolling() {
    let area = Rect { x: 20, y: 40, w: 600, h: 400 };
    let page = || {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        for i in 0..40 {
            page.rect(0, i * 50, 600, 30, 0xFF00_0000 | (i as u32 * 0x05_0301));
        }
        painter(page.list)
    };
    let mut painter = page();
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    painter.draw(&mut pixels, WIDTH, area, (0, 100), None);
    let mut scroll = 100;
    for by in [30, -70, 0, 390, 1000] {
        // 端からはみ出すものも、文書の外に描いたものもある
        for rect in [Rect { x: 50, y: 60, w: 80, h: 20 }, Rect { x: 580, y: 420, w: 40, h: 20 }] {
            for y in rect.y..rect.y + rect.h {
                for x in rect.x..rect.x + rect.w {
                    pixels[y as usize * WIDTH + x as usize] = 0x12_3456;
                }
            }
            painter.overlaid(Rect { x: rect.x - 2, y: rect.y - 2, w: rect.w + 4, h: rect.h + 4 });
        }
        scroll += by;
        painter.draw(&mut pixels, WIDTH, area, (0, scroll), None);
        assert!(pixels == whole(&mut page(), area, (0, scroll), None), "scroll {scroll}");
    }
}

#[test]
fn underlines_skip_the_ink_of_the_text() {
    let area = Rect { x: 0, y: 0, w: 400, h: 100 };
    // 線の上で、線の色のままの画素の数
    let kept = |text: &str, all: Option<bool>| {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        let rect = Rect { x: 10, y: 54, w: 60, h: 2 };
        let item = match all {
            Some(all) => Item::Underline { rect, color: 0xFFFF_0000, all },
            None => Item::Rect { rect, color: 0xFFFF_0000 },
        };
        page.list.entries.push(Entry { top: 54, bottom: 56, item });
        let start = page.list.text.len() as u32;
        page.list.text.push_str(text);
        let item = Item::Text { x: 10, y: 50, font: spec(32), color: 0xFF00_0000, start, len: text.len() as u32 };
        page.list.entries.push(Entry { top: 20, bottom: 60, item });
        let mut painter = painter(page.list);
        while painter.missing().is_some() {
            assert!(common::load(&mut painter));
        }
        let pixels = whole(&mut painter, area, (0, 0), None);
        (10..70).filter(|&x| at(&pixels, x, 54) & 0xFF_FFFF == 0xFF_0000).count()
    };
    assert_eq!(kept("nnn", Some(false)), 60);
    let (skip, plain) = (kept("ppp", Some(false)), kept("ppp", None));
    assert!(skip > 0 && skip + 6 < plain, "{skip} {plain}");
    // 漢字は、all のときだけ避ける
    assert_eq!(kept("鬱", Some(false)), kept("鬱", None));
}

// 線は字の高さより太く指定できる。字と重なる所だけを調べる
#[test]
fn huge_underlines_look_only_near_the_text() {
    let shown = |px: u16| {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        let rect = Rect { x: 10, y: 54, w: 200, h: i32::MAX / 2 };
        page.list.entries.push(Entry { top: 54, bottom: i32::MAX, item: Item::Underline { rect, color: 0xFFFF_0000, all: false } });
        page.list.text.push_str("ppp");
        let item = Item::Text { x: 10, y: 50, font: spec(px), color: 0xFF00_0000, start: 0, len: 3 };
        page.list.entries.push(Entry { top: 20, bottom: 60, item });
        let mut painter = painter(page.list);
        while painter.missing().is_some() {
            assert!(common::load(&mut painter));
        }
        painter
    };
    let mut painter = shown(32);
    for scroll in [0, 1000] {
        let pixels = whole(&mut painter, ALL, (0, scroll), None);
        // 字のある所は途切れ、ない所は続く
        assert_eq!(at(&pixels, 20, HEIGHT - 1) & 0xFF_FFFF, 0xFF_FFFF);
        assert_eq!(at(&pixels, 200, HEIGHT - 1) & 0xFF_FFFF, 0xFF_0000);
    }
    // 拡大を重ねて、字の大きさの指定が大きくなっても、調べる広さは増えない
    whole(&mut shown(u16::MAX), ALL, (0, 0), None);
}

// 縦中横の並びは、一部を選んでも枠の全体に色が付く
#[test]
fn part_of_combined_text_selects_all_of_it() {
    let font = FontSpec { turn: 1, glyphs: layout::Glyphs::Combined, ..spec(32) };
    let shown = |marks: Vec<(u32, u32)>| {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        page.list.text = "123".into();
        page.list.entries.push(Entry { top: 90, bottom: 142, item: Item::Text { x: 200, y: 100, font, color: 0xFF00_0000, start: 0, len: 3 } });
        let mut painter = painter(page.list);
        whole(&mut painter, ALL, (0, 0), None);
        assert!(common::load(&mut painter));
        assert_eq!(layout::Measure::stops(&mut painter.measure(), font, "123"), [32 * 64; 3]);
        painter.set_selection(marks);
        whole(&mut painter, ALL, (0, 0), None)
    };
    let all = shown(vec![(0, 3)]);
    assert!(all != shown(vec![]));
    assert!(all == shown(vec![(1, 2)]));
}

// 大きな字の長い縦中横は、区切って描いても続いて見える
#[test]
fn long_combined_text_is_drawn_in_strips() {
    for px in [600, 1000, u16::MAX] {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        let font = FontSpec { turn: 1, glyphs: layout::Glyphs::Combined, ..spec(px) };
        page.list.text = "―".repeat(200);
        let len = page.list.text.len() as u32;
        page.list.entries.push(Entry { top: -2000, bottom: 2000, item: Item::Text { x: WIDTH as i32 / 2, y: 0, font, color: 0xFF00_0000, start: 0, len } });
        let mut painter = painter(page.list);
        whole(&mut painter, ALL, (0, 0), None);
        common::load(&mut painter);
        whole(&mut painter, ALL, (0, 0), None);
    }
}

// 縦中横の並びは、長くても 1em の枠からはみ出さない
#[test]
fn combined_text_fits_in_one_em() {
    for text in ["12", "1234567", &"mW".repeat(2000)] {
        let mut page = Page::default();
        page.list.background = 0xFFFF_FFFF;
        let font = FontSpec { turn: 1, glyphs: layout::Glyphs::Combined, ..spec(32) };
        page.list.text = text.into();
        page.list.entries.push(Entry { top: 90, bottom: 142, item: Item::Text { x: 200, y: 100, font, color: 0xFF00_0000, start: 0, len: text.len() as u32 } });
        let mut painter = painter(page.list);
        whole(&mut painter, ALL, (0, 0), None);
        assert!(common::load(&mut painter));
        let pixels = whole(&mut painter, ALL, (0, 0), None);
        let mut ink = 0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                if at(&pixels, x, y) != 0xFF_FFFF {
                    assert!((183..=216).contains(&x) && (99..=133).contains(&y), "{x} {y}");
                    ink += 1;
                }
            }
        }
        assert!(ink > 50, "{ink}");
    }
}

// 後で塗りつぶされる所を省いて描いても、省かないときと同じになる。何も描かない Backdrop が先頭にあれば省かない
#[test]
fn skipping_covered_places_does_not_change_pixels() {
    use layout::{LineKind, Shape};
    let mut seed = 5u64;
    let mut random = |max: i32| random(&mut seed, max);
    for round in 0..400 {
        let mut list = DisplayList { background: 0xFFFF_FFFF, ..DisplayList::default() };
        list.images.extend(["solid", "half", "frame"].map(String::from));
        for radius in [0, 160, 1200] {
            list.shapes.push(Shape { radii: [radius; 8], width: [0; 4], color: [0; 4], style: [LineKind::Solid; 4], gap: [0; 2] });
        }
        let mut open = 0;
        for _ in 0..3 + random(12) {
            let (w, h) = if random(3) == 0 { (random(200), random(200)) } else { (400 + random(400), 300 + random(400)) };
            let rect = Rect { x: random(120) - 60, y: random(120) - 60, w, h };
            let color = [0xFF00_0000, 0x8000_0000][random(4) as usize / 3] | random(0xFF_FFFF) as u32;
            let shape = random(3) as u32;
            let item = match random(9) {
                0 | 1 => Item::Rect { rect, color },
                2 => Item::RRect { rect, color, shape, thumb: false },
                3 | 4 => Item::Image { rect, image: random(3) as u32, pixelated: true },
                5 => Item::PushRound { rect, shape },
                6 => Item::PushClip { rect },
                7 => Item::PushOpacity { rect, alpha: [255, 128][random(2) as usize], transform: u32::MAX },
                _ if open > 0 => Item::PopClip,
                _ => continue,
            };
            open += match item {
                Item::PushRound { .. } | Item::PushClip { .. } | Item::PushOpacity { .. } => 1,
                Item::PopClip => -1,
                _ => 0,
            };
            list.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item });
        }
        list.entries.extend((0..open).map(|_| Entry { top: 0, bottom: 0, item: Item::PopClip }));
        let mut plain = list.clone();
        let nothing = Rect { x: 0, y: -10_000, w: 0, h: 20_000 };
        plain.entries.insert(0, Entry { top: nothing.y, bottom: 10_000, item: Item::Backdrop { rect: nothing, shape: 0, filter: (0, 0) } });
        let draw = |list: DisplayList| {
            let mut painter = painter(list);
            painter.add_image("solid", solid(8, 8, 0xFF20_4060));
            painter.add_image("half", solid(8, 8, 0x8020_4060));
            painter.add_frame("frame", vec![0x40_8020; 64], (8, 8), (8, 8));
            whole(&mut painter, ALL, (0, 0), None)
        };
        assert!(draw(list) == draw(plain), "{round}");
    }
}

// 絵の一部だけを書き換えても、全体を差し替えたものと同じ画素になる
#[test]
fn changing_part_of_an_image_matches_replacing_it() {
    let (w, h) = (200, 150);
    let mut page = Page::default();
    page.list.background = 0xFFFF_FFFF;
    page.image("live", 30, 40, w, h);
    page.rect(100, 60, 80, 40, 0x80FF_0000); // 上に半透明の箱
    page.image("live", 300, 10, 311, 90); // 伸び縮み
    page.push_clip(300, 200, 120, 60);
    page.image("live", 280, 190, w, h);
    page.pop_clip();
    page.mask("live", 20, 330, 50, 50, 0xFF00_FF00);
    // 上下と左右を返す。大きさは同じ
    let turned = |m: &mut [f32; 16]| (m[0], m[5], m[12], m[13]) = (-1.0, -1.0, w as f32, h as f32);
    // 端数のある平行移動。不透明なら画素に丸め、半透明なら補間して重ねる
    let shifted = |m: &mut [f32; 16]| (m[12], m[13]) = (-60.5, 20.25);
    let mut group = |x: i32, y: i32, alpha: u32, set: &dyn Fn(&mut [f32; 16])| {
        let mut m = [0.0; 16];
        (m[0], m[5], m[10], m[15]) = (1.0, 1.0, 1.0, 1.0);
        set(&mut m);
        let corners = [(0.0, 0.0), (w as f32, h as f32)].map(|(x, y)| (m[0] * x + m[12], m[5] * y + m[13]));
        let ends = |a: f32, b: f32| (a.min(b).floor() as i32, a.max(b).ceil() as i32);
        let ((x0, x1), (y0, y1)) = (ends(corners[0].0, corners[1].0), ends(corners[0].1, corners[1].1));
        page.list.transforms.push(layout::Transform {
            m,
            persp: [0.0; 3],
            preserve: false,
            hidden_back: false,
            in_persp: false,
            in_space: false,
            filter: (0, 0),
            blend: layout::Blend::Normal,
            isolate: false,
            bounds: [x0, y0, x1, y1],
        });
        let transform = page.list.transforms.len() as u32 - 1;
        page.list.entries.push(Entry { top: y + y0, bottom: y + y1, item: Item::PushOpacity { rect: Rect { x, y, w, h }, alpha, transform } });
        page.image("live", x, y, w, h);
        page.pop_clip();
    };
    group(420, 250, 255, &turned);
    group(130, 300, 255, &shifted);
    group(350, 120, 120, &shifted);

    let size = (w as u32, h as u32);
    let mut now: Vec<u32> = (0..w * h).map(|i| (i % w) as u32 * 5 << 8 | (i / w) as u32).collect();
    let (mut painter, mut reference) = (painter(page.list.clone()), painter(page.list));
    assert!(!painter.change_image("live", size, &[ALL], |_| panic!()));
    painter.add_frame("live", now.clone(), size, (0, 0));
    assert!(!painter.change_image("live", (size.1, size.0), &[ALL], |_| panic!()));
    let mut pixels = vec![EDGE; WIDTH * HEIGHT];
    let (mut seed, mut scroll, mut small) = (3, 0, 0);
    for step in 0..200 {
        let rects: Vec<Rect> = (0..random(&mut seed, 4))
            .map(|_| Rect { x: random(&mut seed, w + 20) - 20, y: random(&mut seed, h + 20) - 20, w: random(&mut seed, 60), h: random(&mut seed, 40) })
            .collect();
        for (i, pixel) in (0..).zip(&mut now) {
            let (x, y) = (i % w, i / w);
            if rects.iter().any(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) {
                *pixel = step * 0x01_0305 + i as u32;
            }
        }
        assert!(painter.change_image("live", size, &rects, |old| old.copy_from_slice(&now)));
        reference.add_frame("live", now.clone(), size, (0, 0));
        if random(&mut seed, 4) == 0 {
            scroll = random(&mut seed, 100) - 50;
        }
        let drawn = painter.draw(&mut pixels, WIDTH, ALL, (0, scroll), None);
        small += drawn.is_none() as i32;
        assert!(pixels == whole(&mut reference, ALL, (0, scroll), None), "step {step}: {rects:?}");
    }
    assert!(small > 20, "{small}");
}

// 並べる画像が描いた後に届いても、並べる範囲の全体を描き直す
#[test]
fn late_tiles_cover_the_whole_background() {
    let area = Rect { x: 0, y: 0, w: 300, h: 200 };
    for mask in [false, true] {
        let mut list = DisplayList { height: 200, images: vec!["late.svg".into()], ..DisplayList::default() };
        let rect = Rect { x: 0, y: 0, w: 10, h: 10 };
        let tile = if mask { Item::Mask { rect, image: 0, color: 0xFF00_8000 } } else { Item::Image { rect, image: 0, pixelated: false } };
        for item in [Item::Repeat { rect: area, step: [640, 640], count: [30, 20] }, tile] {
            list.entries.push(Entry { top: 0, bottom: 200, item });
        }
        let mut painter = Painter::new();
        painter.set_page(list.clone());
        let mut pixels = vec![EDGE; WIDTH * HEIGHT];
        let mut draw = |painter: &mut Painter| {
            painter.draw(&mut pixels, WIDTH, area, (0, 0), None);
            pixels.clone()
        };
        draw(&mut painter);
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='green'/></svg>";
        let plan = paint::vector::plan(svg, "", None, 64, 800).unwrap();
        assert_eq!(painter.add_svg("late.svg", svg, &plan, 0xFF00_0000), Some(true));
        let late = draw(&mut painter);
        for (x, y) in [(5, 5), (155, 105), (295, 195)] {
            assert_eq!(at(&late, x, y), 0x00_8000, "({x}, {y})");
        }
    }
}
