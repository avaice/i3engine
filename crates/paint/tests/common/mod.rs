// テストと見本で使う、ページの組み立てと PNG の書き出し
#![allow(dead_code)]

use layout::{DisplayList, Entry, FontMetrics, FontSpec, Item, Link, Measure, Rect};
use paint::{Image, Painter};

pub const FONTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts");

pub const fn spec(px: u16) -> FontSpec {
    FontSpec { mono: false, bold: false, italic: false, px, weight: 400, family: 0, vary: 0, features: 0, synth: 3, letter: 0, word: 0, turn: 0, glyphs: layout::Glyphs::Along }
}

/// 足りないフォントを fontsから読む。読めなければ false
pub fn load(painter: &mut Painter) -> bool {
    while let Some(missing) = painter.missing() {
        let Ok(data) = std::fs::read(format!("{FONTS}/{}", &*missing.file())) else { return false };
        if !painter.add_font(data) {
            return false;
        }
    }
    true
}

pub fn metrics(painter: &mut Painter, font: FontSpec) -> FontMetrics {
    loop {
        let metrics = painter.measure().metrics(font);
        if painter.missing().is_none() || !load(painter) {
            return metrics;
        }
    }
}

fn px(units: i32) -> i32 {
    (units + 63) / 64
}

#[derive(Default)]
pub struct Page {
    pub list: DisplayList,
}

impl Page {
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let item = Item::Rect { rect: Rect { x, y, w, h }, color };
        self.list.entries.push(Entry { top: y, bottom: y.saturating_add(h), item });
    }

    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        self.rect(x, y, w, 2, color);
        self.rect(x, y + h - 2, w, 2, color);
        self.rect(x, y, 2, h, color);
        self.rect(x + w - 2, y, 2, h, color);
    }

    pub fn push_clip(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.list.entries.push(Entry { top: y, bottom: y + h, item: Item::PushClip { rect: Rect { x, y, w, h } } });
    }

    pub fn pop_clip(&mut self) {
        self.list.entries.push(Entry { top: 0, bottom: 0, item: Item::PopClip });
    }

    /// 上端が top の行に text を置く。(幅, 行の高さ) を返す
    pub fn text(
        &mut self,
        painter: &mut Painter,
        x: i32,
        top: i32,
        font: FontSpec,
        color: u32,
        text: &str,
    ) -> (i32, i32) {
        let metrics = metrics(painter, font);
        let width = px(painter.measure().width(font, text));
        let baseline = top + px(metrics.ascent);
        let bottom = baseline + px(metrics.descent);
        let start = self.list.text.len() as u32;
        self.list.text.push_str(text);
        let item = Item::Text { x, y: baseline, font, color, start, len: text.len() as u32 };
        self.list.entries.push(Entry { top, bottom, item });
        self.list.height = self.list.height.max(bottom);
        (width, bottom - top + px(metrics.line_gap))
    }

    /// 幅 width で折り返して置く。下端を返す
    pub fn paragraph(
        &mut self,
        painter: &mut Painter,
        x: i32,
        mut top: i32,
        width: i32,
        font: FontSpec,
        color: u32,
        text: &str,
    ) -> i32 {
        metrics(painter, font);
        let mut line = String::new();
        let mut used = 0;
        let mut lines = Vec::new();
        for c in text.chars() {
            let advance = painter.measure().advance(font, c);
            if used + advance > width * 64 && !line.is_empty() {
                lines.push(core::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used += advance;
        }
        lines.push(line);
        for line in lines {
            top += self.text(painter, x, top, font, color, &line).1;
        }
        top
    }

    fn source(&mut self, src: &str) -> u32 {
        match self.list.images.iter().position(|name| name == src) {
            Some(image) => image as u32,
            None => {
                self.list.images.push(String::from(src));
                self.list.images.len() as u32 - 1
            }
        }
    }

    pub fn image(&mut self, src: &str, x: i32, y: i32, w: i32, h: i32) {
        let item = Item::Image { rect: Rect { x, y, w, h }, image: self.source(src), pixelated: false };
        self.list.entries.push(Entry { top: y, bottom: y.saturating_add(h), item });
    }

    /// src の不透明な所を color で塗る
    pub fn mask(&mut self, src: &str, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let item = Item::Mask { rect: Rect { x, y, w, h }, image: self.source(src), color };
        self.list.entries.push(Entry { top: y, bottom: y.saturating_add(h), item });
    }

    pub fn link(&mut self, rects: &[Rect]) {
        self.list.links.push(Link { node: 0, href: String::from("https://example.com/"), rects: rects.to_vec() });
    }
}

const JAPANESE: &str = "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。";
const ENGLISH: &str = "Kingy is a hobby operating system written from scratch in Rust. Its browser lays out text with pre-baked glyph tables, then paints only what is visible.";
const CODE: &str = "fn main() { let page = layout(&doc, &styles, viewport, &mut painter.measure()); painter.set_page(page); } // 長い行は枠で切れる";

pub fn image(width: u32, height: u32, opaque: bool, pixel: impl Fn(u32, u32) -> u32) -> Image {
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| pixel(x, y)).collect();
    Image { pixels, width, height, natural: (width, height), opaque }
}

/// 16px の市松に、1px の細い縞を重ねたもの（縮めたときのぎざぎざが分かる）
pub fn checker() -> Image {
    image(256, 256, true, |x, y| match ((x / 16 + y / 16) % 2, y / 64) {
        (0, _) => 0xFF20_3040,
        (_, 1) => [0xFFFF_FFFF, 0xFF00_0000][(x % 2) as usize], // 縦の縞
        (_, 2) => [0xFFFF_FFFF, 0xFF00_0000][(y % 2) as usize], // 横の縞
        _ => 0xFFF0_E0A0,
    })
}

pub fn gradient() -> Image {
    image(300, 200, true, |x, y| 0xFF00_0000 | (x * 255 / 299) << 16 | (y * 255 / 199) << 8 | 0x60)
}

/// 縁がぼけた円。外側は透明で、色は緑（濃さを掛けずに混ぜると、縁が緑になる）
pub fn disc() -> Image {
    image(200, 200, false, |x, y| {
        let (dx, dy) = (x as i32 - 100, y as i32 - 100);
        let far = dx * dx + dy * dy;
        let alpha = ((95 * 95 - far) / 12).clamp(0, 255) as u32;
        if alpha == 0 { 0x0000_FF00 } else { alpha << 24 | 0xE0_3020 | ((x / 20 + y / 20) % 2) * 0x40 }
    })
}

/// 縁がはっきりした輪（色は赤。マスクにすると色は使われない）
pub fn ring() -> Image {
    image(48, 48, false, |x, y| {
        let (dx, dy) = (x as i32 * 2 - 47, y as i32 * 2 - 47);
        let far = dx * dx + dy * dy;
        if (26 * 26..46 * 46).contains(&far) { 0xFFFF_0000 } else { 0x0000_00FF }
    })
}

/// 細い線でできた、文字のような形（チェックの印と下線）。線の縁は半分の濃さ
pub fn glyph() -> Image {
    image(32, 32, false, |x, y| {
        let (x, y) = (x as i32, y as i32);
        // 線からの距離 × 2
        let stroke = if x < 12 { (2 * (y - x) - 24).abs() } else { (2 * (x + y) - 70).abs() };
        let stroke = if (4..=27).contains(&x) && (5..=25).contains(&y) { stroke } else { 99 };
        let under = if (4..28).contains(&x) && (28..30).contains(&y) { 0 } else { 99 };
        match stroke.min(under) {
            0..=2 => 0xFF12_3456,
            3..=4 => 0x8012_3456,
            _ => 0,
        }
    })
}

/// 写真くらいの、細かい模様がある画像
pub fn photo(width: u32, height: u32) -> Image {
    image(width, height, true, |x, y| {
        let noise = (x.wrapping_mul(2654435761) ^ y.wrapping_mul(40503)).wrapping_mul(2246822519) >> 27;
        0xFF00_0000 | (x * 200 / width + noise) << 16 | (y * 200 / height + noise) << 8 | ((x + y) % 256)
    })
}

/// sample が使う画像を渡す
pub fn add_images(painter: &mut Painter) {
    assert!(painter.add_image("checker.png", checker()));
    assert!(painter.add_image("gradient.png", gradient()));
    assert!(painter.add_image("disc.png", disc()));
    assert!(painter.add_image("ring.svg", ring()));
    assert!(painter.add_image("glyph.svg", glyph()));
}

/// いろいろなものを置いたページ（幅 width）
pub fn sample(painter: &mut Painter, width: i32) -> Page {
    let mut page = Page::default();
    page.list.width = width;
    page.list.background = 0xFFFB_F8F1;
    let ink = 0xFF20_2020;
    let side = 32;
    let inner = width - side * 2;

    page.rect(0, 0, width, 120, 0xFF1F_3A5F);
    page.text(painter, side, 30, FontSpec { bold: true, ..spec(48) }, 0xFFFF_FFFF, "Kingy ブラウザ 描画の見本");
    let mut y = 150;
    for (px, color) in [(32, ink), (28, 0xFF7A_1F1F), (24, 0xFF1F_6F3A), (16, 0xFF55_5555)] {
        y = page.paragraph(painter, side, y, inner, spec(px), color, JAPANESE) + 12;
        y = page.paragraph(painter, side, y, inner, spec(px), color, ENGLISH) + 20;
    }
    y = page.paragraph(
        painter,
        side,
        y,
        inner,
        FontSpec { bold: true, ..spec(32) },
        ink,
        "太字の文章 Bold text 0123456789",
    ) + 8;
    y = page.paragraph(
        painter,
        side,
        y,
        inner,
        FontSpec { italic: true, ..spec(32) },
        ink,
        "斜体の文章 Italic text 0123456789",
    ) + 8;
    let both = FontSpec { bold: true, italic: true, ..spec(28) };
    y = page.paragraph(painter, side, y, inner, both, 0xFF8A_4B00, "太字の斜体 Bold italic") + 20;

    // 等幅の字を、枠で切り抜く
    let mono = FontSpec { mono: true, ..spec(28) };
    page.rect(side, y, inner, 100, 0xFFEE_EEEE);
    page.frame(side, y, inner, 100, 0xFF99_9999);
    page.push_clip(side + 2, y + 2, inner - 4, 96);
    page.text(painter, side + 12, y + 10, mono, ink, CODE);
    page.text(painter, side + 12, y + 50, FontSpec { bold: true, ..mono }, 0xFF00_55AA, CODE);
    page.pop_clip();
    y += 130;

    // 半透明を文章に重ねる
    let top = y;
    y = page.paragraph(painter, side, y, inner, spec(32), ink, JAPANESE) + 20;
    page.rect(side + 40, top - 10, 300, y - top, 0x80FF_0000);
    page.rect(side + 200, top + 20, 400, y - top, 0x4000_40FF);
    page.rect(side + 500, top, 200, 60, 0xC000_0000);
    y += 30;

    // 入れ子の切り抜き: 重なった所だけに色が付く
    page.frame(side, y, 400, 160, 0xFF99_9999);
    page.frame(side + 200, y + 60, 400, 160, 0xFF99_9999);
    page.push_clip(side, y, 400, 160);
    page.push_clip(side + 200, y + 60, 400, 160);
    page.rect(-1000, y - 1000, 5000, 5000, 0xFF2E_8B57);
    page.text(painter, side + 150, y + 80, spec(32), 0xFFFF_FFFF, "切り抜きの中だけに見える文章");
    page.pop_clip();
    page.rect(side + 10, y + 10, 100, 40, 0xFFE0_A000); // 外側の切り抜きだけが掛かる
    page.pop_clip();
    y += 250;

    // 画面からはみ出すもの
    page.rect(-60, y, 120, 50, 0xFFAA_3333);
    page.rect(width - 60, y, 500, 50, 0xFF33_33AA);
    page.text(
        painter,
        -90,
        y + 60,
        spec(32),
        ink,
        "左にはみ出して始まる文章と、右にはみ出して終わる長い文章。".repeat(3).as_str(),
    );
    y += 130;

    // リンク（2行にまたがる）
    let (w, h) = page.text(painter, side + 300, y, spec(32), 0xFF1A_4FBF, "リンクの文字が行を");
    let (w2, _) = page.text(painter, side, y + h, spec(32), 0xFF1A_4FBF, "またぐ場合");
    page.rect(side + 300, y + h - 4, w, 2, 0xFF1A_4FBF);
    page.rect(side, y + h * 2 - 4, w2, 2, 0xFF1A_4FBF);
    page.link(&[Rect { x: side + 300, y, w, h }, Rect { x: side, y: y + h, w: w2, h }]);
    y += h * 2 + 30;
    let (w, h) = page.text(painter, side, y, spec(24), 0xFF1A_4FBF, "もう1つのリンク");
    page.link(&[Rect { x: side, y, w, h }]);
    y += h + 30;

    // 画像: 等倍、縮小、拡大
    page.image("checker.png", side, y, 256, 256);
    page.image("checker.png", side + 276, y, 128, 128);
    page.image("checker.png", side + 276, y + 148, 95, 95);
    page.image("checker.png", side + 391, y + 148, 61, 100);
    page.image("gradient.png", side + 424, y, 150, 100);
    page.image("gradient.png", side + 594, y, 600, 256);
    y += 276;
    // 透ける画像を、色の上に重ねる
    page.rect(side, y, 700, 220, 0xFF30_4860);
    page.rect(side + 350, y, 350, 220, 0xFFF0_F0F0);
    page.image("disc.png", side + 10, y + 10, 200, 200);
    page.image("disc.png", side + 250, y + 60, 100, 100);
    page.image("disc.png", side + 380, y - 40, 300, 300);
    page.text(painter, side + 720, y + 10, spec(24), ink, "まだ届いていない画像→");
    page.image("missing.png", side + 1000, y, 100, 100);
    y += 290;
    // 切り抜きと、画面の外にはみ出すもの、とても大きく伸ばしたもの
    page.image("gradient.png", -150, y, 300, 200);
    page.image("checker.png", width - 128, y, 256, 256);
    page.frame(side + 198, y - 2, 304, 154, 0xFF99_9999);
    page.push_clip(side + 200, y, 300, 150);
    page.image("checker.png", side + 150, y - 60, 400, 400);
    page.pop_clip();
    page.frame(side + 548, y - 2, 304, 204, 0xFF99_9999);
    page.push_clip(side + 550, y, 300, 200);
    page.image("gradient.png", side - 2000, y - 3000, 6000, 6000);
    page.pop_clip();
    y += 290;

    // マスク: 画像の不透明な所だけを色で塗る。等倍、縮小、拡大、半透明の色
    page.rect(side + 600, y - 10, 620, 210, 0xFF20_2830);
    for (i, color) in [ink, 0xFF1A_4FBF, 0xFFC0_2020, 0x8000_8040, 0x40FF_8000].into_iter().enumerate() {
        let x = side + i as i32 * 110;
        page.mask("glyph.svg", x, y, 32, 32, color);
        page.mask("glyph.svg", x + 40, y, 16, 16, color);
        page.mask("glyph.svg", x + 40, y + 20, 13, 13, color);
        page.mask("ring.svg", x, y + 50, 48, 48, color);
        page.mask("ring.svg", x + 56, y + 50, 24, 24, color);
        page.mask("disc.png", x, y + 110, 80, 80, color);
        let light = [0xFFFF_FFFF, 0xFF80_C0FF, 0xFFFF_D040, 0x80FF_FFFF, 0x40FF_FFFF][i];
        page.mask("glyph.svg", x + 620, y, 80, 80, light);
        page.mask("ring.svg", x + 620, y + 90, 100, 100, light);
    }
    page.text(painter, side, y + 196, spec(24), ink, "文字の横に置く印");
    page.mask("glyph.svg", side + 200, y + 200, 24, 24, ink);
    page.mask("missing.png", side + 240, y + 200, 24, 24, ink); // まだ届いていないマスクは描かない
    page.mask("gradient.png", side + 280, y + 200, 24, 24, 0xFF1F_6F3A); // 不透明な画像は、全面を塗る
    // 切り抜きと、画面の外にはみ出すもの
    page.frame(side + 348, y + 198, 104, 44, 0xFF99_9999);
    page.push_clip(side + 350, y + 200, 100, 40);
    page.mask("ring.svg", side + 330, y + 170, 140, 140, 0xFFC0_2020);
    page.pop_clip();
    page.mask("disc.png", -60, y + 210, 120, 120, 0xFF1F_3A5F);
    page.mask("ring.svg", width - 50, y + 210, 100, 100, 0xC01F_3A5F);
    y += 350;

    for i in 0..30 {
        let color = if i % 2 == 0 { ink } else { 0xFF44_4488 };
        y = page.paragraph(painter, side, y, inner, spec(if i % 3 == 0 { 32 } else { 28 }), color, JAPANESE) + 16;
    }
    page.list.height = y + 40;
    page
}

/// entries 個くらいの項目がある、縦に長いページ
pub fn long(painter: &mut Painter, width: i32, entries: usize) -> Page {
    let mut page = Page::default();
    page.list.width = width;
    page.list.background = 0xFFFF_FFFF;
    let mut y = 0;
    let chars: Vec<char> = JAPANESE.chars().chain(ENGLISH.chars()).collect();
    let mut at = 0;
    let bold = FontSpec { bold: true, ..spec(32) };
    while page.list.entries.len() < entries {
        let line = page.list.entries.len();
        if line % 40 < 3 {
            page.rect(24, y, width - 48, 46, 0xFFF0_F0F0); // 色の付いた段落
        }
        let mut x = 32;
        let mut height = 0;
        // 1行を3つの文字列に分ける（太さや色が変わる所）
        for (font, color) in [(spec(32), 0xFF20_2020), (bold, 0xFF20_2020), (spec(32), 0xFF1A_4FBF)] {
            let text: String = (0..12).map(|i| chars[(at + i) % chars.len()]).collect();
            at += 12;
            let (w, h) = page.text(painter, x, y, font, color, &text);
            x += w;
            height = h;
        }
        if line % 25 == 0 {
            page.rect(x - 100, y + height - 4, 100, 2, 0xFF1A_4FBF);
            page.link(&[Rect { x: x - 100, y, w: 100, h: height }]);
        }
        y += height + 6;
    }
    page.list.height = y;
    page
}

/// 0x00RRGGBB の画素を PNG にする（圧縮はしない）
pub fn png(path: &str, width: usize, height: usize, pixels: &[u32]) {
    let mut raw = Vec::with_capacity((width * 3 + 1) * height);
    for row in pixels.chunks(width).take(height) {
        raw.push(0);
        for pixel in row {
            raw.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
    }
    let mut data = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        data.push(blocks.peek().is_none() as u8);
        data.extend_from_slice(&(block.len() as u16).to_le_bytes());
        data.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        data.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    data.extend_from_slice(&(b << 16 | a).to_be_bytes());

    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        file.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let from = file.len();
        file.extend_from_slice(kind);
        file.extend_from_slice(body);
        let mut crc = !0u32;
        for &byte in &file[from..] {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        file.extend_from_slice(&(!crc).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    std::fs::write(path, file).unwrap_or_else(|e| panic!("{path}: {e}"));
}
