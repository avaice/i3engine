// 壊れたフォントを開いても、範囲の外を読まない・パニックしないこと。壊すのは小さい mono.ttf だけ（sans.ttf は大きい）

mod common;

use font::{Fonts, Link, Rect, Style, Target};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const TEXT: &str = "abc xyz あ漢→\u{1F600} ?\u{10FFFF}\0";

const SIZES: [u32; 3] = [9, 16, 40];

fn mono_ttf() -> Option<Vec<u8>> {
    std::fs::read(format!("{}/mono.ttf", common::DIR)).ok()
}

// 本文用と等幅の両方に file を使って、測る・描くをひととおり通す。開けたら true
fn exercise(file: &[u8]) -> bool {
    let mut fonts = Fonts::new();
    let (width, height) = (70, 50);
    let mut pixels = vec![0x123456u32; (width + 3) * height];
    let mut opened = false;
    for px in SIZES {
        for (mono, bold, italic) in
            [(false, false, false), (false, true, true), (true, false, false), (true, true, true)]
        {
            let font = loop {
                match fonts.font(Style { mono, bold, italic }, px) {
                    Ok(font) => break Some(font),
                    Err(_) => match fonts.add(file.to_vec()) {
                        Ok(()) => opened = true,
                        Err(_) => break None,
                    },
                }
            };
            let Some(font) = font else { continue };
            let total = fonts.width(font, TEXT);
            assert_eq!(total, TEXT.chars().map(|c| fonts.advance(font, c)).sum::<i32>());
            let (bytes, fitted) = fonts.fit(font, TEXT, total / 2);
            assert!(TEXT.is_char_boundary(bytes) && fitted <= total / 2);
            for (clip, stride) in [(Rect::ALL, width), (Rect { x0: 5, y0: 7, x1: 40, y1: 33 }, width + 3)] {
                let mut target = Target { pixels: &mut pixels, width, height, stride, clip };
                for (x, y) in [(3 * 64, px as i32), (-200, 10), (60 * 64 + 17, 49), (64, -5), (64, 300)] {
                    fonts.draw(&mut target, font, x, y, 0xABCDEF, TEXT);
                }
            }
        }
    }
    fonts.forget();
    opened
}

// Web フォントとして開いて描く
fn exercise_web(file: &[u8]) {
    let mut fonts = Fonts::new();
    let Ok(id) = fonts.add_outline(file) else { return };
    let link = Link { outline: Some(id), ranges: Vec::new(), synthetic_italic: true, synthetic_bold: true, coords: Vec::new(), features: Vec::new() };
    let _ = fonts.has_glyph(id, 'A');
    let _ = fonts.outline_info(id);
    let Ok(font) = fonts.web_font(Style::default(), 24, std::slice::from_ref(&link)) else { return };
    let mut pixels = vec![0xFFFFFF; 100 * 100];
    let mut target = Target { pixels: &mut pixels, width: 100, height: 100, stride: 100, clip: Rect::ALL };
    fonts.draw(&mut target, font, 0, 50, 0, TEXT);
    fonts.heights(font);
}

#[test]
fn intact() {
    let Some(file) = mono_ttf() else { return };
    assert!(exercise(&file));
    exercise_web(&file);
}

#[test]
fn truncated() {
    let Some(file) = mono_ttf() else { return };
    // 表の途中・表の境目・ファイルの終わりの手前で切る
    let mut lengths: Vec<usize> = (0..600).step_by(7).collect();
    lengths.extend((600..file.len()).step_by(file.len() / 50));
    lengths.extend(file.len() - 8..file.len());
    for len in lengths {
        exercise(&file[..len]);
        exercise_web(&file[..len]);
    }
}

#[test]
fn flipped_bytes() {
    let Some(file) = mono_ttf() else { return };
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut opened = 0;
    for round in 0..60 {
        let mut broken = file.clone();
        for _ in 0..1 + rng.below(4) {
            // 先頭の表の案内を多めに変える
            let at = if round % 2 == 0 { rng.below(400) } else { rng.below(broken.len()) };
            broken[at] = rng.next() as u8;
        }
        opened += exercise(&broken) as usize;
        exercise_web(&broken);
    }
    assert!(opened > 10, "{opened}"); // 変えても開けたものを、十分な数だけ通している
}

#[test]
fn random_bytes() {
    let mut rng = Rng(42);
    for _ in 0..1000 {
        let mut file: Vec<u8> = (0..rng.below(4000)).map(|_| rng.next() as u8).collect();
        // 先頭は TrueType の形にして、表を読む所まで進ませる
        for (slot, byte) in file.iter_mut().zip(*b"\0\x01\0\0\0\x05\0\x80\0\x02\0\x20") {
            *slot = byte;
        }
        exercise(&file);
        exercise_web(&file);
    }
}

#[test]
fn bad_targets() {
    if !common::found() {
        return;
    }
    let mut fonts = Fonts::new();
    let font = common::load(&mut fonts, Style::default(), 16).unwrap();
    let mut pixels = vec![0u32; 100];
    // 面が pixels に収まっていなければ、何も描かない
    for (width, height, stride) in [(20, 20, 20), (10, 10, 5), (10, 11, 10), (usize::MAX, 2, usize::MAX), (0, 0, 0)] {
        let mut target = Target { pixels: &mut pixels, width, height, stride, clip: Rect::ALL };
        fonts.draw(&mut target, font, 0, 8, 0xFFFFFF, TEXT);
        assert!(pixels.iter().all(|&p| p == 0));
    }
    let inside_out = Rect { x0: 8, y0: 8, x1: 2, y1: 2 };
    let mut target = Target { pixels: &mut pixels, width: 10, height: 10, stride: 10, clip: inside_out };
    fonts.draw(&mut target, font, 0, 8, 0xFFFFFF, TEXT);
    target.clip = Rect::ALL;
    fonts.draw(&mut target, font, i32::MAX - 5, i32::MIN + 5, 0xFFFFFF, TEXT);
    fonts.draw(&mut target, font, i32::MIN + 5, i32::MAX - 5, 0xFFFFFF, TEXT);
    assert!(pixels.iter().all(|&p| p == 0));
}
