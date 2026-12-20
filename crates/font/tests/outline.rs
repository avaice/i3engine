// WPT の Ahem（環境変数 WPT_ROOT と、焼いたファイルがあるときだけ）で、アウトラインの字を測って描く

mod common;

use common::DIR;
use font::{Fonts, Link, Rect, Style, Target};

#[test]
fn ahem() {
    let Ok(root) = std::env::var("WPT_ROOT") else { return };
    let Ok(bytes) = std::fs::read(format!("{root}/fonts/Ahem.ttf")) else { return };
    let mut fonts = Fonts::new();
    let id = fonts.add_outline(&bytes).unwrap();
    assert!(fonts.outline_info(id).unwrap().families.iter().any(|f| f == "ahem"));
    let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: false, synthetic_bold: false, coords: Vec::new(), features: Vec::new() };
    let font = loop {
        match fonts.web_font(Style::default(), 20, std::slice::from_ref(&link)) {
            Ok(f) => break f,
            Err(missing) => {
                let dir = std::env::var("FONT_DIR").unwrap_or(DIR.into());
                let Ok(data) = std::fs::read(format!("{dir}/{}", missing.file())) else { return };
                fonts.add(data).unwrap();
            }
        }
    };
    assert_eq!(fonts.advance(font, 'X'), 20 * 64);
    let m = fonts.metrics(font);
    assert_eq!((m.ascent, m.descent), (16 * 64, 4 * 64));
    let mut pixels = vec![0xFFFFFF; 40 * 30];
    let mut target = Target { pixels: &mut pixels, width: 40, height: 30, stride: 40, clip: Rect::ALL };
    fonts.draw(&mut target, font, 0, 20, 0x000000, "X");
    assert_eq!(pixels[(20 - 16) * 40], 0);
    assert_eq!(pixels[(20 + 3) * 40 + 19], 0);
    assert_eq!(pixels[(20 + 4) * 40], 0xFFFFFF);
    assert_eq!(pixels[(20 - 17) * 40], 0xFFFFFF);
    assert_eq!(pixels[19 + 40 * 10], 0);
    assert_eq!(pixels[20 + 40 * 10], 0xFFFFFF);
}

#[test]
fn woff() {
    let Ok(root) = std::env::var("WPT_ROOT") else { return };
    let Ok(bytes) = std::fs::read(format!("{root}/fonts/Revalia.woff")) else { return };
    let mut fonts = Fonts::new();
    let id = fonts.add_outline(&bytes).unwrap();
    assert!(fonts.has_glyph(id, 'R'));
    assert!(!fonts.has_glyph(id, '\u{4E00}'));
    assert!(fonts.add_outline(b"wOFF1234").is_err());
    assert!(fonts.add_outline(&bytes[..bytes.len() / 2]).is_err());
}

// 壊れたファイルでも、読んで描くところで止まらない
#[test]
fn damaged() {
    let Ok(root) = std::env::var("WPT_ROOT") else { return };
    for name in ["Ahem.ttf", "Revalia.woff", "hasubi-mono/HasubiMono-Regular.woff2"] {
        let Ok(original) = std::fs::read(format!("{root}/fonts/{name}")) else { return };
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..if name.ends_with("woff2") { 40 } else { 200 } {
            let mut bytes = original.clone();
            for _ in 0..1 + round % 8 {
                let at = if round % 2 == 0 { next() as usize % bytes.len().min(400) } else { next() as usize % bytes.len() };
                bytes[at] = next() as u8;
            }
            let mut fonts = Fonts::new();
            if let Ok(id) = fonts.add_outline(&bytes) {
                let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: round % 3 == 0, synthetic_bold: round % 5 == 0, coords: Vec::new(), features: Vec::new() };
                let Ok(font) = fonts.web_font(Style::default(), 7 + round as u32, std::slice::from_ref(&link)) else { continue };
                let mut pixels = vec![0xFFFFFF; 100 * 100];
                let mut target = Target { pixels: &mut pixels, width: 100, height: 100, stride: 100, clip: Rect::ALL };
                fonts.draw(&mut target, font, 0, 50, 0, "AXgp\u{3042}");
            }
        }
    }
}

#[test]
fn woff2() {
    let Ok(root) = std::env::var("WPT_ROOT") else { return };
    for (name, c) in [("noto/NotoNaskhArabic-regular.woff2", '\u{0628}'), ("hasubi-mono/HasubiMono-Regular.woff2", 'A'), ("noto/NotoSansNko-regular-webfont.woff2", '\u{07CA}')] {
        let Ok(bytes) = std::fs::read(format!("{root}/fonts/{name}")) else { return };
        let mut fonts = Fonts::new();
        let id = fonts.add_outline(&bytes).unwrap_or_else(|_| panic!("{name}"));
        assert!(fonts.has_glyph(id, c), "{name}");
        let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: false, synthetic_bold: false, coords: Vec::new(), features: Vec::new() };
        let font = fonts.web_font(Style::default(), 40, std::slice::from_ref(&link));
        let Ok(font) = font else { continue };
        let mut pixels = vec![0xFFFFFF; 100 * 100];
        let mut target = Target { pixels: &mut pixels, width: 100, height: 100, stride: 100, clip: Rect::ALL };
        fonts.draw(&mut target, font, 0, 60, 0, &c.to_string());
        assert!(pixels.iter().any(|&p| p != 0xFFFFFF), "{name} drew nothing");
    }
}

#[test]
fn cff() {
    let Ok(root) = std::env::var("WPT_ROOT") else { return };
    for (name, c) in [("noto/cjk/NotoSansCJKjp-Regular-subset-chws.otf", 'A'), ("adobe-fonts/CSSHWOrientationTest.otf", 'A'), ("ahem-visible-zwnj.otf", 'X')] {
        let Ok(bytes) = std::fs::read(format!("{root}/fonts/{name}")) else { return };
        let mut fonts = Fonts::new();
        let id = fonts.add_outline(&bytes).unwrap_or_else(|_| panic!("{name}"));
        let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: false, synthetic_bold: false, coords: Vec::new(), features: Vec::new() };
        let Ok(font) = fonts.web_font(Style::default(), 40, std::slice::from_ref(&link)) else { continue };
        if !fonts.has_glyph(id, c) {
            eprintln!("{name}: no {c}");
            continue;
        }
        let mut pixels = vec![0xFFFFFF; 100 * 100];
        let mut target = Target { pixels: &mut pixels, width: 100, height: 100, stride: 100, clip: Rect::ALL };
        fonts.draw(&mut target, font, 0, 60, 0, &c.to_string());
        assert!(pixels.iter().any(|&p| p != 0xFFFFFF), "{name} drew nothing");
    }
}

#[test]
fn fit_across_shaping_runs() {
    let dir = std::env::var("FONT_DIR").unwrap_or(DIR.into());
    let Ok(data) = std::fs::read(format!("{dir}/sans.ttf")) else { return };
    let mut fonts = Fonts::new();
    let id = fonts.add_outline(&data).unwrap();
    fonts.add(data).unwrap();
    let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: false, synthetic_bold: false, coords: Vec::new(), features: Vec::new() };
    let font = fonts.web_font(Style::default(), 16, &[link]).unwrap();
    let unit = "office AV café\u{a0}";
    let text = unit.repeat(64);
    let width = fonts.width(font, unit);
    for n in [0, 1, 9, 10, 32, 64] {
        let limit = width * n;
        assert_eq!(fonts.fit(font, &text, limit), (unit.len() * n as usize, limit));
    }
    assert_eq!(fonts.width(font, &text), 64 * width);
}
