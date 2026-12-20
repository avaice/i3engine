// 内蔵のフォント（fonts）で、開く・測る・描く・作る速さを表示する
//   cargo run --release --example bench

use std::hint::black_box;
use std::time::Instant;

use font::{Font, Fonts, Rect, Style, Target, UNIT};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts");
const JAPANESE: &str = "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。しかもあとで聞くとそれは書生という人間中で一番獰悪な種族であったそうだ。";
const ENGLISH: &str = "Kingy is a hobby operating system written from scratch in Rust. Its browser draws text from outline fonts and remembers every glyph it has made. The quick brown fox jumps over the lazy dog.";

fn load(fonts: &mut Fonts, style: Style, px: u32) -> Font {
    loop {
        match fonts.font(style, px) {
            Ok(font) => return font,
            Err(missing) => {
                let path = format!("{DIR}/{}", missing.file());
                let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e} (run ./dev.sh build)"));
                fonts.add(data).expect("not a font file");
            }
        }
    }
}

// 何度かやって、一番速かった回の秒数
fn best<T>(runs: usize, mut f: impl FnMut() -> T) -> f64 {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            black_box(f());
            start.elapsed().as_secs_f64()
        })
        .fold(f64::MAX, f64::min)
}

const WIDTH: usize = 1280;
const HEIGHT: usize = 1024;

// 文章を折り返しながら面いっぱいに描く。描いた字の数を返す
fn page(fonts: &mut Fonts, pixels: &mut [u32], clip: Rect, font: Font, text: &str) -> usize {
    let metrics = fonts.metrics(font);
    let line = (metrics.ascent + metrics.descent) / UNIT + 1;
    let mut target = Target { pixels, width: WIDTH, height: HEIGHT, stride: WIDTH, clip };
    let (mut count, mut y, mut rest) = (0, metrics.ascent / UNIT + 1, text);
    while y + metrics.descent / UNIT < HEIGHT as i32 {
        if rest.is_empty() {
            rest = text;
        }
        let (bytes, _) = fonts.fit(font, rest, (WIDTH as i32 - 16) * UNIT);
        fonts.draw(&mut target, font, 8 * UNIT, y, 0x1A1A1A, &rest[..bytes]);
        count += rest[..bytes].chars().count();
        rest = &rest[bytes..];
        y += line;
    }
    count
}

fn main() {
    let sans = Style::default();
    let bold = Style { bold: true, ..sans };
    let mono = Style { mono: true, ..sans };

    println!("開く");
    for name in ["sans.ttf", "mono.ttf"] {
        let data =
            std::fs::read(format!("{DIR}/{name}")).unwrap_or_else(|e| panic!("{DIR}/{name}: {e} (run ./dev.sh build)"));
        let shared: &'static [u8] = data.clone().leak();
        let seconds = best(20, || {
            let mut fonts = Fonts::new();
            fonts.add(shared).unwrap();
            fonts
        });
        println!("  {name:16} {:6.1} µs（{:.2} MB）", seconds * 1e6, data.len() as f64 / 1e6);
    }

    let mut fonts = Fonts::new();
    println!("測る（ns/字）");
    // 時計の刻みより十分長くなるよう、文章をつなげて長くする
    let (english, japanese) = (ENGLISH.repeat(200), JAPANESE.repeat(200));
    let mixed = format!("{JAPANESE}{ENGLISH}").repeat(200);
    for (label, style, px) in [("16px", sans, 16), ("16px 太字", bold, 16), ("14px 等幅", mono, 14)]
    {
        let font = load(&mut fonts, style, px);
        let mut line = format!("  {label:18}");
        for (name, text) in [("英語", &english), ("日本語", &japanese), ("混在", &mixed)] {
            let count = text.chars().count() as f64;
            let width = best(200, || fonts.width(font, black_box(text)));
            let fit = best(200, || fonts.fit(font, black_box(text), i32::MAX));
            let each = best(200, || text.chars().map(|c| fonts.advance(font, c)).sum::<i32>());
            line += &format!(
                "  {name} width {:.2} fit {:.2} advance {:.2}",
                width * 1e9 / count,
                fit * 1e9 / count,
                each * 1e9 / count
            );
        }
        println!("{line}");
    }

    println!("描く（1280×1024 の面いっぱい。2回目以降）");
    let mut pixels = vec![0xFFFFFFu32; WIDTH * HEIGHT];
    for (label, style, px, text, clip) in [
        ("16px 日本語", sans, 16, JAPANESE, Rect::ALL),
        ("16px 英語", sans, 16, ENGLISH, Rect::ALL),
        ("32px 日本語", sans, 32, JAPANESE, Rect::ALL),
        ("32px 英語", sans, 32, ENGLISH, Rect::ALL),
        ("48px 太字 日本語", bold, 48, JAPANESE, Rect::ALL),
        ("20px 日本語", sans, 20, JAPANESE, Rect::ALL),
        ("14px 等幅 英語", mono, 14, ENGLISH, Rect::ALL),
        ("16px 日本語 斜体", Style { italic: true, ..sans }, 16, JAPANESE, Rect::ALL),
        ("32px 日本語 切り抜きの外", sans, 32, JAPANESE, Rect { x0: 0, y0: 0, x1: 0, y1: 0 }),
    ] {
        let font = load(&mut fonts, style, px);
        let count = page(&mut fonts, &mut pixels, clip, font, text);
        let seconds = best(30, || page(&mut fonts, black_box(&mut pixels), clip, font, text));
        let ink = px as f64 * px as f64 * if text == JAPANESE { 1.0 } else { 0.5 }; // 字の箱のおよその画素数
        println!(
            "  {label:32} {:7.1} ns/字  {:5.2} ns/画素  {:6.2} ms/面（{count} 字）",
            seconds * 1e9 / count as f64,
            seconds * 1e9 / count as f64 / ink,
            seconds * 1e3
        );
    }
    // 切り抜きにかかる字だけの速さ: 1行を、上下が切れる高さの帯に描く
    let font = load(&mut fonts, sans, 32);
    let line: String = JAPANESE.chars().take(38).collect();
    let clip = Rect { x0: 0, y0: 30, x1: WIDTH as i32, y1: 44 };
    let mut target = Target { pixels: &mut pixels, width: WIDTH, height: HEIGHT, stride: WIDTH, clip };
    let seconds = best(2000, || fonts.draw(&mut target, font, 8 * UNIT, 48, 0x1A1A1A, &line));
    println!("  {:32} {:7.1} ns/字", "32px 日本語 上下が切れる", seconds * 1e9 / 38.0);

    println!("作る（初めて描く字。µs/字）");
    let all: String = (0x3041..0x3097).chain(0x4E00..0x4F00).chain(0x21..0x7F).filter_map(char::from_u32).collect();
    for (label, style, px) in [
        ("標準 16", sans, 16),
        ("標準 32", sans, 32),
        ("標準 64", sans, 64),
        ("太字 16", bold, 16),
        ("太字 32", bold, 32),
        ("標準 16 斜体", Style { italic: true, ..sans }, 16),
        ("等幅 14", mono, 14),
    ] {
        let font = load(&mut fonts, style, px);
        let edge = Rect { x0: 0, y0: 0, x1: 1, y1: HEIGHT as i32 }; // 字は作るが、描く所はほとんどない
        let mut target = Target { pixels: &mut pixels, width: WIDTH, height: HEIGHT, stride: WIDTH, clip: edge };
        let seconds = best(5, || {
            fonts.forget();
            fonts.draw(&mut target, font, 0, 100, 0, &all)
        });
        let again = best(5, || fonts.draw(&mut target, font, 0, 100, 0, &all));
        println!("  {label:14} {:6.2}", (seconds - again) * 1e6 / all.chars().count() as f64);
    }
    let (faces, made) = fonts.memory();
    println!("メモリ: フォント {:.1} MB、作って覚えた字 {:.2} MB", faces as f64 / 1e6, made as f64 / 1e6);
}
