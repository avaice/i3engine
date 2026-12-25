// ページを並べて、結果を PNG に描く（字は仮の 5x7、全角は枠だけ）
//   cargo run --release --example dump -- <dir> <幅> <倍率> <out.png> [y0] [高さ]
// dir には page.html と、<link rel=stylesheet> の順に 0.css 1.css … を置く
use std::time::Instant;

use engine::css::{Env, Origin, States, StyleSheets, StyleSource, style_sources, style_text};
use layout::{DisplayList, FontMetrics, FontSpec, Item, Measure, Rect, Viewport};

pub struct Fake;

impl Measure for Fake {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        let px = f.px as i32;
        FontMetrics { ascent: px * 58, descent: px * 15, line_gap: 0 }
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        let px = f.px as i32;
        if f.mono {
            return if (c as u32) < 0x2E80 { px * 39 } else { px * 64 };
        }
        let w = match c {
            ' ' => 18,
            'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 17,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' => 22,
            'm' | 'w' | 'M' | 'W' => 52,
            'A'..='Z' => 42,
            c if (c as u32) < 0x2E80 => 35,
            _ => 64,
        };
        px * (w + if f.bold { 2 } else { 0 })
    }
}

#[rustfmt::skip]
static FONT: [u8; 475] = [
    0,0,0,0,0, 0,0,0x5F,0,0, 0,7,0,7,0, 0x14,0x7F,0x14,0x7F,0x14, 0x24,0x2A,0x7F,0x2A,0x12, 0x23,0x13,8,0x64,0x62,
    0x36,0x49,0x55,0x22,0x50, 0,5,3,0,0, 0,0x1C,0x22,0x41,0, 0,0x41,0x22,0x1C,0, 0x14,8,0x3E,8,0x14, 8,8,0x3E,8,8,
    0,0x50,0x30,0,0, 8,8,8,8,8, 0,0x60,0x60,0,0, 0x20,0x10,8,4,2, 0x3E,0x51,0x49,0x45,0x3E, 0,0x42,0x7F,0x40,0,
    0x42,0x61,0x51,0x49,0x46, 0x21,0x41,0x45,0x4B,0x31, 0x18,0x14,0x12,0x7F,0x10, 0x27,0x45,0x45,0x45,0x39,
    0x3C,0x4A,0x49,0x49,0x30, 1,0x71,9,5,3, 0x36,0x49,0x49,0x49,0x36, 6,0x49,0x49,0x29,0x1E, 0,0x36,0x36,0,0,
    0,0x56,0x36,0,0, 8,0x14,0x22,0x41,0, 0x14,0x14,0x14,0x14,0x14, 0,0x41,0x22,0x14,8, 2,1,0x51,9,6,
    0x32,0x49,0x79,0x41,0x3E, 0x7E,0x11,0x11,0x11,0x7E, 0x7F,0x49,0x49,0x49,0x36, 0x3E,0x41,0x41,0x41,0x22,
    0x7F,0x41,0x41,0x22,0x1C, 0x7F,0x49,0x49,0x49,0x41, 0x7F,9,9,9,1, 0x3E,0x41,0x49,0x49,0x7A, 0x7F,8,8,8,0x7F,
    0,0x41,0x7F,0x41,0, 0x20,0x40,0x41,0x3F,1, 0x7F,8,0x14,0x22,0x41, 0x7F,0x40,0x40,0x40,0x40, 0x7F,2,0xC,2,0x7F,
    0x7F,4,8,0x10,0x7F, 0x3E,0x41,0x41,0x41,0x3E, 0x7F,9,9,9,6, 0x3E,0x41,0x51,0x21,0x5E, 0x7F,9,0x19,0x29,0x46,
    0x46,0x49,0x49,0x49,0x31, 1,1,0x7F,1,1, 0x3F,0x40,0x40,0x40,0x3F, 0x1F,0x20,0x40,0x20,0x1F, 0x3F,0x40,0x38,0x40,0x3F,
    0x63,0x14,8,0x14,0x63, 7,8,0x70,8,7, 0x61,0x51,0x49,0x45,0x43, 0,0x7F,0x41,0x41,0, 2,4,8,0x10,0x20,
    0,0x41,0x41,0x7F,0, 4,2,1,2,4, 0x40,0x40,0x40,0x40,0x40, 0,1,2,4,0, 0x20,0x54,0x54,0x54,0x78, 0x7F,0x48,0x44,0x44,0x38,
    0x38,0x44,0x44,0x44,0x20, 0x38,0x44,0x44,0x48,0x7F, 0x38,0x54,0x54,0x54,0x18, 8,0x7E,9,1,2, 0xC,0x52,0x52,0x52,0x3E,
    0x7F,8,4,4,0x78, 0,0x44,0x7D,0x40,0, 0x20,0x40,0x44,0x3D,0, 0x7F,0x10,0x28,0x44,0, 0,0x41,0x7F,0x40,0,
    0x7C,4,0x18,4,0x78, 0x7C,8,4,4,0x78, 0x38,0x44,0x44,0x44,0x38, 0x7C,0x14,0x14,0x14,8, 8,0x14,0x14,0x18,0x7C,
    0x7C,8,4,4,8, 0x48,0x54,0x54,0x54,0x20, 4,0x3F,0x44,0x40,0x20, 0x3C,0x40,0x40,0x20,0x7C, 0x1C,0x20,0x40,0x20,0x1C,
    0x3C,0x40,0x30,0x40,0x3C, 0x44,0x28,0x10,0x28,0x44, 0xC,0x50,0x50,0x50,0x3C, 0x44,0x64,0x54,0x4C,0x44,
    0,8,0x36,0x41,0, 0,0,0x7F,0,0, 0,0x41,0x36,8,0, 8,8,0x2A,0x1C,8,
];

struct Canvas {
    w: i32,
    h: i32,
    y0: i32,
    px: Vec<u8>,
    clips: Vec<Rect>,
}

impl Canvas {
    fn clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or(Rect { x: 0, y: self.y0, w: self.w, h: self.h })
    }

    fn fill(&mut self, r: Rect, color: u32) {
        let c = self.clip();
        let (x0, y0) = (r.x.max(c.x).max(0), r.y.max(c.y).max(self.y0));
        let (x1, y1) = ((r.x + r.w).min(c.x + c.w).min(self.w), (r.y + r.h).min(c.y + c.h).min(self.y0 + self.h));
        let a = color >> 24;
        let rgb = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (((y - self.y0) * self.w + x) * 3) as usize;
                for k in 0..3 {
                    let d = self.px[i + k] as u32;
                    self.px[i + k] = ((rgb[k] as u32 * a + d * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }

    fn text(&mut self, x: i32, y: i32, font: FontSpec, color: u32, s: &str) {
        let mut m = Fake;
        let mut pen = x * 64;
        let p = font.px as i32;
        for c in s.chars() {
            let adv = m.advance(font, c);
            let gx = (pen + 32) >> 6;
            let cw = (adv >> 6).max(1);
            if (c as u32) >= 0x21 && (c as u32) < 0x7F {
                let g = &FONT[(c as usize - 0x20) * 5..][..5];
                let gw = (cw * 4 / 5).max(3);
                let gh = (p * 7 / 10).max(5);
                for j in 0..gh {
                    for i in 0..gw {
                        if g[(i * 5 / gw) as usize] >> (j * 7 / gh) & 1 != 0 {
                            self.fill(Rect { x: gx + i, y: y - gh + j, w: if font.bold { 2 } else { 1 }, h: 1 }, color);
                        }
                    }
                }
            } else if c != ' ' && c != '\u{a0}' {
                // 全角などは枠
                let (bw, bh) = ((cw - 2).max(2), (p * 8 / 10).max(3));
                let (bx, by) = (gx + 1, y - bh + p / 10);
                self.fill(Rect { x: bx, y: by, w: bw, h: 1 }, color);
                self.fill(Rect { x: bx, y: by + bh - 1, w: bw, h: 1 }, color);
                self.fill(Rect { x: bx, y: by, w: 1, h: bh }, color);
                self.fill(Rect { x: bx + bw - 1, y: by, w: 1, h: bh }, color);
            }
            pen += adv;
        }
    }
}

fn crc32(data: &[u8], mut c: u32) -> u32 {
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    c
}

fn png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgb.len() + h as usize);
    for row in rgb.chunks((w * 3) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    // 圧縮しない deflate
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(chunks.peek().is_none() as u8);
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&(b << 16 | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        let c = crc32(data, crc32(name, !0));
        out.extend_from_slice(&(!c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

pub fn render(dl: &DisplayList, y0: i32, h: i32, show_links: bool) -> Vec<u8> {
    let w = dl.width;
    let bg = dl.background;
    let mut cv = Canvas { w, h, y0, px: Vec::new(), clips: Vec::new() };
    for _ in 0..(w * h) {
        cv.px.extend_from_slice(&[(bg >> 16) as u8, (bg >> 8) as u8, bg as u8]);
    }
    for e in &dl.entries {
        match e.item {
            Item::ImageSize { .. } | Item::Masked { .. } | Item::MaskLayer { .. } | Item::Field { .. } | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body | Item::Repeat { .. } | Item::Backdrop { .. } => {}
            Item::Rect { rect, color } | Item::Underline { rect, color, .. } => {
                if e.bottom > y0 && e.top < y0 + h {
                    cv.fill(rect, color);
                }
            }
            Item::Text { x, y, font, color, start, len } => {
                if e.bottom > y0 && e.top < y0 + h {
                    cv.text(x, y, font, color, &dl.text[start as usize..(start + len) as usize]);
                }
            }
            Item::PushClip { rect } | Item::PushRound { rect, .. } | Item::PushText { rect, .. } => {
                let c = cv.clip();
                let (x0, y0) = (rect.x.max(c.x), rect.y.max(c.y));
                let (x1, y1) = ((rect.x + rect.w).min(c.x + c.w), (rect.y + rect.h).min(c.y + c.h));
                cv.clips.push(Rect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) });
            }
            Item::PopClip => {
                cv.clips.pop();
            }
            Item::TextShadow { .. } | Item::RRect { .. } | Item::RBorder { .. } | Item::PushOpacity { .. } | Item::BoxShadow { .. } => {}
            Item::Image { rect, .. } => {
                if e.bottom > y0 && e.top < y0 + h {
                    cv.fill(rect, 0xFFCC_CCCC);
                }
            }
            Item::Mask { rect, color, .. } => {
                if e.bottom > y0 && e.top < y0 + h {
                    cv.fill(rect, color);
                }
            }
            Item::Gradient { rect, gradient } => {
                if e.bottom > y0 && e.top < y0 + h {
                    cv.fill(rect, dl.gradients[gradient as usize].stops.first().map_or(0, |s| s.1));
                }
            }
        }
    }
    if show_links {
        for l in &dl.links {
            for r in &l.rects {
                cv.fill(Rect { x: r.x, y: r.y + r.h - 1, w: r.w, h: 1 }, 0x80FF_0000);
            }
        }
    }
    png(w as u32, h as u32, &cv.px)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("dump <dir> <幅> <倍率> <out.png> [y0] [高さ]");
        return;
    }
    let dir = &args[1];
    let width: i32 = args[2].parse().unwrap();
    let scale: i32 = args[3].parse().unwrap();
    let html = std::fs::read(format!("{dir}/page.html")).unwrap();
    let t = Instant::now();
    let doc = engine::parse(&html);
    let t_parse = t.elapsed();
    let mut sheets = StyleSheets::with_ua();
    let mut n = 0;
    for s in style_sources(&doc) {
        match s {
            StyleSource::Link { media, .. } => {
                if let Ok(css) = std::fs::read(format!("{dir}/{n}.css")) {
                    sheets.add(&String::from_utf8_lossy(&css), Origin::Author, media);
                }
                n += 1;
            }
            StyleSource::Inline { node, media } => {
                sheets.add(&style_text(&doc, node), Origin::Author, media);
            }
        }
    }
    let env = Env { width: (width / scale) as u32, height: 800, scale: 64 * scale as u32, ..Env::default() };
    let t = Instant::now();
    let styles = sheets.compute(&doc, &env, &States::default());
    let t_css = t.elapsed();
    let vp = Viewport { width, height: 800 * scale, scale: 64 * scale };
    let mut best = std::time::Duration::MAX;
    let mut dl = DisplayList::default();
    for _ in 0..5 {
        let t = Instant::now();
        dl = layout::layout(&doc, &styles, vp, &mut Fake);
        best = best.min(t.elapsed());
    }
    println!(
        "{dir}: html {} bytes, {} nodes | parse {:.1?} css {:.1?} layout {:.1?} | {}x{} px, {} entries, {} text bytes, {} links",
        html.len(),
        doc.len(),
        t_parse,
        t_css,
        best,
        dl.width,
        dl.height,
        dl.entries.len(),
        dl.text.len(),
        dl.links.len()
    );
    // いちばん深い要素（箱の入れ子の上限と比べる目安）
    let mut deepest = 0;
    for n in doc.descendants(doc.root()) {
        if doc.first_child(n).is_none() {
            let (mut d, mut p) = (0, doc.parent(n));
            while let Some(x) = p {
                d += 1;
                p = doc.parent(x);
            }
            deepest = deepest.max(d);
        }
    }
    println!("  深さ {deepest}");
    // 背景画像・グラデーション・マスクのある要素の数
    let (mut urls, mut grads, mut masks) = (0, 0, 0);
    for n in doc.descendants(doc.root()) {
        let Some(st) = styles.get(n) else { continue };
        let b = st.border;
        let has = |id: u32, f: fn(&engine::css::Image) -> bool| id != 0 && styles.images(id).iter().any(f);
        urls += has(b.background_image, |i| matches!(i, engine::css::Image::Url(_))) as u32;
        grads += has(b.background_image, |i| matches!(i, engine::css::Image::Gradient(_))) as u32;
        masks += has(b.mask_image, |i| matches!(i, engine::css::Image::Url(_))) as u32;
    }
    let count = |f: fn(&Item) -> bool| dl.entries.iter().filter(|e| f(&e.item)).count();
    println!(
        "  背景画像 {urls} 要素、グラデーション {grads} 要素、マスク {masks} 要素 | 項目: Image {}、Mask {}、images {}",
        count(|i| matches!(i, Item::Image { .. })),
        count(|i| matches!(i, Item::Mask { .. })),
        dl.images.len()
    );
    let y0: i32 = args.get(5).map(|v| v.parse().unwrap()).unwrap_or(0);
    let h: i32 = args.get(6).map(|v| v.parse().unwrap()).unwrap_or(2000).min((dl.height - y0).max(200));
    std::fs::write(&args[4], render(&dl, y0, h, true)).unwrap();
}
