// 内蔵のフォント（fonts の sans.ttf と mono.ttf）で見本を PNG に描く
//   cargo run --release --example sample -- <出力フォルダ>

const SIZES: [u16; 11] = [12, 14, 16, 20, 24, 28, 32, 40, 48, 64, 96];

use font::{Font, Fonts, Rect, Style, Target, UNIT};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts");
const TEXT: &str = "吾輩は猫である。名前はまだ無い。The quick brown fox jumps over the lazy dog. 0123456789 鬱響";
const CODE: &str = "fn main() { let x = [0, 1]; println!(\"{}\", x[0]); } // 日本語のコメント <tag> 0O1lI|";
const JAPANESE: &str = "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。吾輩はここで始めて人間というものを見た。しかもあとで聞くとそれは書生という人間中で一番獰悪な種族であったそうだ。";
const ENGLISH: &str = "Kingy is a hobby operating system written from scratch in Rust. Its browser draws text from TrueType outlines, with “smart quotes”, dashes, and symbols like © ™ € → are covered too. WAVE, AVATAR, Type.";

fn load(fonts: &mut Fonts, style: Style, px: u32) -> Font {
    loop {
        match fonts.font(style, px) {
            Ok(font) => return font,
            Err(missing) => {
                let path = format!("{DIR}/{}", missing.file());
                let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
                fonts.add(data).unwrap_or_else(|_| panic!("{path}: not a font"));
            }
        }
    }
}

struct Sheet {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
    y: i32,
    ink: u32,
}

impl Sheet {
    fn new(width: usize, height: usize, paper: u32, ink: u32) -> Sheet {
        Sheet { width, height, pixels: vec![paper; width * height], y: 8, ink }
    }

    fn line(&mut self, fonts: &mut Fonts, font: Font, text: &str) {
        let metrics = fonts.metrics(font);
        let baseline = self.y + (metrics.ascent + UNIT - 1) / UNIT;
        let mut target = Target {
            pixels: &mut self.pixels,
            width: self.width,
            height: self.height,
            stride: self.width,
            clip: Rect::ALL,
        };
        fonts.draw(&mut target, font, 8 * UNIT, baseline, self.ink, text);
        self.y = baseline + (metrics.descent + UNIT - 1) / UNIT;
    }

    fn label(&mut self, fonts: &mut Fonts, text: &str) {
        let font = load(fonts, Style::default(), 12);
        let ink = core::mem::replace(&mut self.ink, 0x808080);
        self.y += 6;
        self.line(fonts, font, text);
        self.ink = ink;
    }

    // 幅に入る所で折り返して描く
    fn paragraph(&mut self, fonts: &mut Fonts, font: Font, mut text: &str) {
        while !text.is_empty() {
            let (bytes, _) = fonts.fit(font, text, (self.width as i32 - 16) * UNIT);
            let bytes = if bytes == text.len() { bytes } else { text[..bytes].rfind(' ').map_or(bytes, |at| at + 1) };
            self.line(fonts, font, &text[..bytes.max(1)]);
            text = &text[bytes.max(1)..];
        }
    }

    // 使った所までを、zoom 倍（画素をそのまま大きく）にして保存する
    fn save(&self, path: &str, zoom: usize) {
        let height = ((self.y + 8) as usize).min(self.height);
        let mut pixels = Vec::with_capacity(self.width * zoom * height * zoom);
        for y in 0..height * zoom {
            pixels.extend((0..self.width * zoom).map(|x| self.pixels[y / zoom * self.width + x / zoom]));
        }
        png(path, self.width * zoom, height * zoom, &pixels);
        println!("{path}");
    }
}

// 圧縮しない PNG
fn png(path: &str, width: usize, height: usize, pixels: &[u32]) {
    let mut raw = Vec::with_capacity((width * 3 + 1) * height);
    for row in pixels.chunks(width) {
        raw.push(0);
        raw.extend(row.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]));
    }
    let mut zlib = vec![0x78, 0x01];
    for (i, block) in raw.chunks(0xFFFF).enumerate() {
        zlib.push(((i + 1) * 0xFFFF >= raw.len()) as u8);
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    let (a, b) =
        raw.iter().fold((1u32, 0u32), |(a, b), &byte| ((a + byte as u32) % 65521, (b + a + byte as u32) % 65521));
    zlib.extend((b << 16 | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = out[start..].iter().fold(!0u32, |crc, &byte| {
            (0..8).fold(crc ^ byte as u32, |crc, _| if crc & 1 != 0 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 })
        });
        out.extend((!crc).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap_or_else(|e| panic!("{path}: {e}"));
}

const LIGHT: (u32, u32) = (0xFFFFFF, 0x1A1A1A);
const DARK: (u32, u32) = (0x101820, 0xE8E8E8);
const BOLD: Style = Style { mono: false, bold: true, italic: false };
const MONO: Style = Style { mono: true, bold: false, italic: false };

fn main() {
    let Some(out) = std::env::args().nth(1) else {
        return eprintln!("usage: sample <out dir>");
    };
    std::fs::create_dir_all(&out).unwrap();
    let mut fonts = Fonts::new();

    // 各大きさの標準と太字
    for (name, (paper, ink), sizes) in
        [("sizes-light", LIGHT, &SIZES[..9]), ("sizes-dark", DARK, &SIZES[..9]), ("sizes-large", LIGHT, &SIZES[8..])]
    {
        let mut sheet = Sheet::new(1400, 1400, paper, ink);
        for &px in sizes {
            sheet.label(&mut fonts, &format!("{px}px"));
            for style in [Style::default(), BOLD] {
                let font = load(&mut fonts, style, px as u32);
                sheet.line(&mut fonts, font, TEXT);
            }
        }
        sheet.save(&format!("{out}/{name}.png"), 1);
    }

    // 小さな字を画素が見える大きさで
    for (name, (paper, ink)) in [("small-light", LIGHT), ("small-dark", DARK)] {
        let mut sheet = Sheet::new(440, 400, paper, ink);
        for px in [12, 14, 16, 20] {
            for style in [Style::default(), BOLD, MONO] {
                let font = load(&mut fonts, style, px);
                sheet.line(&mut fonts, font, "吾輩は猫である。The quick fox 0123 鬱響");
            }
        }
        sheet.save(&format!("{out}/{name}.png"), 3);
    }

    // 等幅と斜体
    let mut sheet = Sheet::new(1400, 1200, LIGHT.0, LIGHT.1);
    for px in [12, 14, 16, 24, 28, 32] {
        sheet.label(&mut fonts, &format!("{px}px"));
        for (bold, italic) in [(false, false), (true, false), (false, true)] {
            let font = load(&mut fonts, Style { mono: true, bold, italic }, px);
            sheet.line(&mut fonts, font, CODE);
        }
    }
    sheet.save(&format!("{out}/mono.png"), 1);
    let mut sheet = Sheet::new(1400, 1200, LIGHT.0, LIGHT.1);
    for px in [14, 16, 24, 32, 48] {
        sheet.label(&mut fonts, &format!("{px}px"));
        for bold in [false, true] {
            let font = load(&mut fonts, Style { mono: false, bold, italic: true }, px);
            sheet.line(&mut fonts, font, TEXT);
        }
    }
    sheet.save(&format!("{out}/italic.png"), 1);

    // 折り返した文章（字間を見る）
    for (name, (paper, ink), sizes, width) in [
        ("paragraph-light", LIGHT, [14, 16], 640),
        ("paragraph-dark", DARK, [14, 16], 640),
        ("paragraph-hidpi", LIGHT, [28, 32], 1280),
    ] {
        let mut sheet = Sheet::new(width, 1600, paper, ink);
        for px in sizes {
            sheet.label(&mut fonts, &format!("{px}px"));
            let font = load(&mut fonts, Style::default(), px);
            sheet.paragraph(&mut fonts, font, JAPANESE);
            sheet.y += px as i32 / 2;
            sheet.paragraph(&mut fonts, font, ENGLISH);
            sheet.y += px as i32 / 2;
            let font = load(&mut fonts, BOLD, px);
            sheet.paragraph(&mut fonts, font, &ENGLISH[..ENGLISH.find(". Its").unwrap() + 1]);
        }
        sheet.save(&format!("{out}/{name}.png"), 1);
    }
}
