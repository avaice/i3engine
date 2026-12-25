// 内蔵のフォント（fonts の sans.ttf と mono.ttf）で、選ぶ・測る・描くを確かめる。ファイルがなければ飛ばす

mod common;

use common::{DIR, found, load};
use font::{Font, Fonts, Rect, Style, Target, UNIT};

const SANS: Style = Style { mono: false, bold: false, italic: false };
const BOLD: Style = Style { mono: false, bold: true, italic: false };
const ITALIC: Style = Style { mono: false, bold: false, italic: true };
const MONO: Style = Style { mono: true, bold: false, italic: false };

const WIDTH: usize = 160;
const HEIGHT: usize = 100;
const PAPER: u32 = 0xFFFFFF;

fn draw(fonts: &mut Fonts, font: Font, clip: Rect, x: i32, y: i32, color: u32, text: &str) -> (Vec<u32>, i32) {
    let mut pixels = vec![PAPER; WIDTH * HEIGHT];
    let mut target = Target { pixels: &mut pixels, width: WIDTH, height: HEIGHT, stride: WIDTH, clip };
    let end = fonts.draw(&mut target, font, x, y, color, text);
    (pixels, end)
}

// 黒で描いた絵の濃さの合計
fn ink(pixels: &[u32]) -> u32 {
    pixels.iter().map(|&p| 255 - (p & 0xFF)).sum()
}

// y 行目で、一番左のインクのある x
fn first(pixels: &[u32], y: usize) -> Option<usize> {
    (0..WIDTH).find(|&x| pixels[y * WIDTH + x] != PAPER)
}

#[test]
fn asks_for_the_file_it_needs() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    assert_eq!(fonts.font(SANS, 16).unwrap_err().file(), "sans.ttf");
    assert_eq!(fonts.font(BOLD, 24).unwrap_err().file(), "sans.ttf");
    // 等幅は、ない字を引くための本文用が先に要る
    assert_eq!(fonts.font(MONO, 14).unwrap_err().file(), "sans.ttf");
    fonts.add(std::fs::read(format!("{DIR}/sans.ttf")).unwrap()).unwrap();
    let missing = fonts.font(MONO, 14).unwrap_err();
    assert_eq!(missing.file(), "mono.ttf");
    // 頼まれた方として登録される
    fonts.add(std::fs::read(format!("{DIR}/{}", missing.file())).unwrap()).unwrap();
    let font = fonts.font(MONO, 14).unwrap();
    assert_eq!(fonts.font(MONO, 14), Ok(font));
    assert_ne!(fonts.font(MONO, 15), Ok(font));
    assert_ne!(fonts.font(Style { bold: true, ..MONO }, 14), Ok(font));
    // 2回目に add しても、同じフォントのまま
    fonts.add(std::fs::read(format!("{DIR}/mono.ttf")).unwrap()).unwrap();
    assert_eq!(fonts.font(MONO, 14), Ok(font));
}

#[test]
fn add_checks_the_file() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    assert!(fonts.add(Vec::new()).is_err());
    assert!(fonts.add(b"KWF1 but not really".to_vec()).is_err());
    assert!(fonts.add(vec![0; 4096]).is_err());
    assert!(fonts.font(SANS, 16).is_err()); // 読めないものは登録されない
    // Missing が出ていなければ、固定幅フラグで決まる（sans.ttf は立っていない）
    let mut fonts = Fonts::new();
    fonts.add(std::fs::read(format!("{DIR}/sans.ttf")).unwrap()).unwrap();
    assert!(fonts.font(SANS, 16).is_ok());
    assert_eq!(fonts.font(MONO, 16).unwrap_err().file(), "mono.ttf");
}

#[test]
fn borrowed_files_take_no_memory() {
    if !found() {
        return;
    }
    let leak = |name: &str| -> &'static [u8] { Box::leak(std::fs::read(format!("{DIR}/{name}")).unwrap().into_boxed_slice()) };
    let mut fonts = Fonts::new();
    let font = loop {
        match fonts.font(MONO, 16) {
            Ok(font) => break font,
            Err(missing) => fonts.add(leak(missing.file())).unwrap(),
        }
    };
    assert_eq!(fonts.memory(), (0, fonts.memory().1));
    let (_, shapes) = fonts.memory();
    draw(&mut fonts, font, Rect::ALL, 2 * UNIT, 40, 0, "aあ");
    assert!(fonts.memory().1 > shapes);
    let mut owned = Fonts::new();
    load(&mut owned, MONO, 16).unwrap();
    assert!(owned.memory().0 > 1_000_000);
}

#[test]
fn any_size_builds() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    for px in [1, 2, 7, 12, 13, 15, 16, 17, 31, 100, 479, 480] {
        let font = load(&mut fonts, SANS, px).unwrap();
        let metrics = fonts.metrics(font);
        assert_eq!(metrics.px, px as i32);
        assert!(metrics.ascent > 0 && metrics.descent >= 0 && metrics.line_gap >= 0, "{px}px {metrics:?}");
        // 整数画素に丸めた値
        assert!([metrics.ascent, metrics.descent, metrics.line_gap].iter().all(|v| v % UNIT == 0), "{px}px {metrics:?}");
        assert!(metrics.ascent <= 2 * px as i32 * UNIT && metrics.descent <= px as i32 * UNIT);
        assert!(fonts.advance(font, 'あ') > 0 && fonts.advance(font, 'a') > 0);
        // 全角の字はほぼ 1em
        assert!((fonts.advance(font, 'あ') - px as i32 * UNIT).abs() <= UNIT, "{px}px");
    }
    // 範囲の外は、一番近い大きさにする
    let (zero, one) = (load(&mut fonts, SANS, 0).unwrap(), load(&mut fonts, SANS, 1).unwrap());
    assert_eq!(zero, one);
    let (big, max) = (load(&mut fonts, SANS, 5000).unwrap(), load(&mut fonts, SANS, 480).unwrap());
    assert_eq!(big, max);
    assert_eq!(fonts.metrics(big).px, 480);
}

#[test]
fn advances_scale_with_the_size() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let text = "abc xyz あ漢 Hello";
    let (small, large) = (load(&mut fonts, SANS, 16).unwrap(), load(&mut fonts, SANS, 64).unwrap());
    let (a, b) = (fonts.width(small, text) as f64, fonts.width(large, text) as f64);
    // 送り幅は字ごとに画素に丸めるので、字数 × 2.5px まではずれる
    assert!((b - a * 4.0).abs() <= text.chars().count() as f64 * 2.5 * 64.0, "{a} {b}");
    assert!(text.chars().all(|c| fonts.advance(small, c) % 64 == 0));
}

#[test]
fn measures_by_adding_advances() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let font = load(&mut fonts, SANS, 20).unwrap();
    let text = "ab あQ 語\u{2003}x";
    assert_eq!(fonts.width(font, ""), 0);
    assert_eq!(fonts.width(font, text), text.chars().map(|c| fonts.advance(font, c)).sum::<i32>());
    assert_eq!(fonts.advance(font, ' ') * 3, fonts.width(font, "   "));
    let spacing = font::Spacing { letter: 5, word: 70 };
    assert_eq!(fonts.width_spaced(font, "a b", spacing), fonts.width(font, "a b") + 3 * 5 + 70);
    assert_eq!(fonts.width_spaced(font, "ab", font::Spacing::default()), fonts.width(font, "ab"));

    // fit は、幅に入る所までの切れ目と幅
    let total = fonts.width(font, text);
    assert_eq!(fonts.fit(font, text, total), (text.len(), total));
    assert_eq!(fonts.fit(font, text, i32::MAX), (text.len(), total));
    let last = text.char_indices().last().unwrap().0;
    let before_last = total - fonts.advance(font, 'x');
    assert_eq!(fonts.fit(font, text, total - 1), (last, before_last));
    assert_eq!(fonts.fit(font, text, before_last), (last, before_last));
    assert_eq!(fonts.fit(font, text, 0), (0, 0));
    assert_eq!(fonts.fit(font, text, -5), (0, 0));
    let first = fonts.advance(font, 'a');
    assert_eq!(fonts.fit(font, text, first - 1), (0, 0));
    assert_eq!(fonts.fit(font, text, first), (1, first));
    // 切れ目は字の境目
    for max in (0..total).step_by(37) {
        let (bytes, width) = fonts.fit(font, text, max);
        assert!(text.is_char_boundary(bytes) && width <= max && width == fonts.width(font, &text[..bytes]));
    }
}

#[test]
fn missing_glyphs_are_notdef() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let font = load(&mut fonts, SANS, 32).unwrap();
    // フォントにない字は、どれも同じ .notdef
    let notdef = fonts.advance(font, '\u{10FFFF}');
    assert!(notdef > 0);
    assert_eq!(fonts.advance(font, '\u{E000}'), notdef);
    assert!(draw(&mut fonts, font, Rect::ALL, 10 * UNIT, 50, 0, "\u{10FFFF}").0.iter().any(|&p| p != PAPER));
    // 字のない空白は、幅だけ空く
    for (c, em) in [('\u{2003}', 1.0), ('\u{2002}', 0.5), ('\u{3000}', 1.0)] {
        assert_eq!(fonts.advance(font, c), (32.0 * em * UNIT as f64) as i32, "{c:?}");
        assert!(draw(&mut fonts, font, Rect::ALL, 10 * UNIT, 50, 0, &c.to_string()).0.iter().all(|&p| p == PAPER));
    }
    // 内蔵のフォント自身の字は、own_glyph にならない
    assert!(!fonts.own_glyph(font, 'a'));
    assert!(!fonts.own_glyph(font, '\u{10FFFF}'));
}

#[test]
fn mono_takes_missing_glyphs_from_sans() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let mono = load(&mut fonts, MONO, 24).unwrap();
    let sans = load(&mut fonts, SANS, 24).unwrap();
    // ASCII は同じ幅
    let widths: Vec<i32> = (' '..='~').map(|c| fonts.advance(mono, c)).collect();
    assert!(widths[0] > 0 && widths.iter().all(|&w| w == widths[0]), "{widths:?}");
    assert_ne!(widths[0], fonts.advance(sans, 'i'));
    // 日本語は等幅にないので、本文用から引く
    for c in ['あ', '漢'] {
        assert_eq!(fonts.advance(mono, c), fonts.advance(sans, c), "{c:?}");
    }
    // どちらにもない字は、等幅の .notdef
    assert_eq!(fonts.advance(mono, '\u{10FFFF}'), fonts.advance(mono, '\u{E000}'));
    let (a, _) = draw(&mut fonts, mono, Rect::ALL, 2 * UNIT, 50, 0, "あ漢");
    let (b, _) = draw(&mut fonts, sans, Rect::ALL, 2 * UNIT, 50, 0, "あ漢");
    assert!(a == b && a.iter().any(|&p| p != PAPER));
    assert_ne!(draw(&mut fonts, mono, Rect::ALL, 2 * UNIT, 50, 0, "iW").0, draw(&mut fonts, sans, Rect::ALL, 2 * UNIT, 50, 0, "iW").0);
}

#[test]
fn bold_is_wider_and_darker() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let (regular, bold) = (load(&mut fonts, SANS, 24).unwrap(), load(&mut fonts, BOLD, 24).unwrap());
    assert_ne!(regular, bold);
    let text = "Hello World あ漢";
    assert!(fonts.width(bold, text) > fonts.width(regular, text));
    let (a, _) = draw(&mut fonts, regular, Rect::ALL, 5 * UNIT, 50, 0, text);
    let (b, _) = draw(&mut fonts, bold, Rect::ALL, 5 * UNIT, 50, 0, text);
    assert!(ink(&b) > ink(&a) + ink(&a) / 10, "{} {}", ink(&a), ink(&b));
    // 等幅の太字は、幅は変わらず濃くなる
    let (mono, mono_bold) = (load(&mut fonts, MONO, 24).unwrap(), load(&mut fonts, Style { bold: true, ..MONO }, 24).unwrap());
    assert_eq!(fonts.width(mono, "Hello"), fonts.width(mono_bold, "Hello"));
    let (a, _) = draw(&mut fonts, mono, Rect::ALL, 5 * UNIT, 50, 0, "Hello");
    let (b, _) = draw(&mut fonts, mono_bold, Rect::ALL, 5 * UNIT, 50, 0, "Hello");
    assert!(ink(&b) > ink(&a));
}

#[test]
fn italic_leans_to_the_right() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let (upright, italic) = (load(&mut fonts, SANS, 40).unwrap(), load(&mut fonts, ITALIC, 40).unwrap());
    assert_ne!(upright, italic);
    assert_eq!(fonts.width(upright, "lll"), fonts.width(italic, "lll"));
    let (straight, _) = draw(&mut fonts, upright, Rect::ALL, 20 * UNIT, 60, 0, "l");
    let (leaning, _) = draw(&mut fonts, italic, Rect::ALL, 20 * UNIT, 60, 0, "l");
    // 上の方は右に、下の方は左にずれる
    let (top, bottom) = (60 - 30, 59);
    assert!(first(&leaning, top).unwrap() > first(&straight, top).unwrap() + 2);
    assert!(first(&leaning, bottom).unwrap() <= first(&straight, bottom).unwrap());
}

#[test]
fn draws_at_the_pen_and_returns_the_next_x() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let font = load(&mut fonts, SANS, 20).unwrap();
    let text = "Hi あ";
    let (pixels, end) = draw(&mut fonts, font, Rect::ALL, 10 * UNIT + 17, 50, 0x204060, text);
    assert_eq!(end, 10 * UNIT + 17 + fonts.width(font, text));
    assert!(pixels.iter().all(|&p| p == PAPER || p == 0x204060 || (p >> 16 & 0xFF) >= 0x20));
    assert!(pixels.iter().any(|&p| p == 0x204060));
    // 字は基線の上に出る。基線より 20px 上より高くは出ない
    let rows: Vec<usize> = (0..HEIGHT).filter(|&y| (0..WIDTH).any(|x| pixels[y * WIDTH + x] != PAPER)).collect();
    assert!(*rows.first().unwrap() >= 50 - 2 * 20 && *rows.last().unwrap() < 50 + 20);
    // 色の上位 8bit は無視する
    assert_eq!(draw(&mut fonts, font, Rect::ALL, 10 * UNIT, 50, 0xFF20_4060, text).0, draw(&mut fonts, font, Rect::ALL, 10 * UNIT, 50, 0x204060, text).0);
    // 字の位置は画素に丸める
    assert_eq!(draw(&mut fonts, font, Rect::ALL, 10 * UNIT + 5, 50, 0, "H").0, draw(&mut fonts, font, Rect::ALL, 10 * UNIT, 50, 0, "H").0);
    // 空の文字列は何も描かず、x もそのまま
    let (pixels, end) = draw(&mut fonts, font, Rect::ALL, 123, 50, 0, "");
    assert!(pixels.iter().all(|&p| p == PAPER) && end == 123);
}

#[test]
fn clips_like_a_mask() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let text = "abc xyz あ漢→Q";
    for (px, style) in [(16, SANS), (20, BOLD), (24, ITALIC), (40, SANS), (14, MONO)] {
        let font = load(&mut fonts, style, px).unwrap();
        for (x, y) in [(-37, 30), (5 * UNIT + 20, 55), (-40 * UNIT, 90), (60 * UNIT, 5)] {
            let (whole, end) = draw(&mut fonts, font, Rect::ALL, x, y, 0x0000FF, text);
            assert_eq!(end, x + fonts.width(font, text));
            for clip in [
                Rect { x0: 13, y0: 9, x1: 77, y1: 41 },
                Rect { x0: -5, y0: 30, x1: 500, y1: 31 },
                Rect { x0: 50, y0: 0, x1: 51, y1: 100 },
                Rect { x0: 20, y0: 20, x1: 20, y1: 60 },
                Rect { x0: 60, y0: 50, x1: 10, y1: 5 },
            ] {
                let (pixels, clipped_end) = draw(&mut fonts, font, clip, x, y, 0x0000FF, text);
                assert_eq!(clipped_end, end);
                for (i, (&got, &full)) in pixels.iter().zip(&whole).enumerate() {
                    let (px_x, px_y) = ((i % WIDTH) as i32, (i / WIDTH) as i32);
                    let inside = px_x >= clip.x0 && px_x < clip.x1 && px_y >= clip.y0 && px_y < clip.y1;
                    assert_eq!(got, if inside { full } else { PAPER }, "{px}px ({px_x}, {px_y})");
                }
            }
        }
    }
}

#[test]
fn forget_and_trim_keep_the_picture() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let text = "abc あ漢 Q";
    let sans = load(&mut fonts, SANS, 16).unwrap();
    let mono = load(&mut fonts, MONO, 14).unwrap();
    let before = draw(&mut fonts, mono, Rect::ALL, 2 * UNIT, 50, 0, text);
    let sans_before = draw(&mut fonts, sans, Rect::ALL, 2 * UNIT, 50, 0, text);
    let (_, made) = fonts.memory();
    assert!(made > 0);

    // 作った字を忘れさせても、同じ絵になる
    fonts.forget();
    assert_eq!(fonts.memory().1, 0);
    assert_eq!(draw(&mut fonts, mono, Rect::ALL, 2 * UNIT, 50, 0, text), before);

    // 使うフォントと、その代替の本文用を残す
    fonts.trim(|font| font == mono);
    assert!(fonts.memory().1 < made);
    let mono = load(&mut fonts, MONO, 14).unwrap();
    assert_eq!(draw(&mut fonts, mono, Rect::ALL, 2 * UNIT, 50, 0, text), before);
    // 捨てたフォントは、引き直すと同じ絵になる
    let sans = load(&mut fonts, SANS, 16).unwrap();
    assert_eq!(draw(&mut fonts, sans, Rect::ALL, 2 * UNIT, 50, 0, text), sans_before);
}

// 大きな字は、覚えきれずに捨てたあとも、描く範囲の外にあるなら作り直さない
#[test]
fn large_glyphs_outside_the_clip_are_not_made_again() {
    if !found() {
        return;
    }
    let mut fonts = Fonts::new();
    let font = load(&mut fonts, SANS, 500).unwrap();
    let text: String = ('A'..='Z').chain('a'..='z').chain('\u{C0}'..='\u{FF}').collect();
    let clip = Rect { x0: 0, y0: 0, x1: WIDTH as i32, y1: HEIGHT as i32 };
    draw(&mut fonts, font, clip, 0, 300, 0, &text);
    fonts.forget();
    draw(&mut fonts, font, clip, 0, 300, 0, &text);
    // 見えるのは最初の字だけ
    let start = fonts.memory().1;
    let (first, _) = draw(&mut fonts, font, clip, 0, 300, 0, &text);
    let made = fonts.memory().1;
    assert!(made != start);
    assert!(draw(&mut fonts, font, clip, 0, 300, 0, &text).0 == first);
    assert_eq!(fonts.memory().1, made);
}
