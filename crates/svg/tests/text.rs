// 文字の置き方。字は 1 文字が 1em 四方の塗りつぶし
use svg::{Extent, Font, Type};

struct Boxes;

impl Type for Boxes {
    fn measure(&mut self, font: &Font, text: &str) -> Extent {
        Extent { advance: (text.chars().count() * font.px as usize) as f32, ascent: font.px as f32, descent: 0.0 }
    }

    fn draw(&mut self, font: &Font, text: &str, x: i32, y: i32, out: &mut [u8], width: usize, _: usize) {
        let px = font.px as i32;
        for (i, c) in text.chars().enumerate() {
            for (row, col) in (0..px).flat_map(|r| (0..px).map(move |c| (r, c))).filter(|_| c != ' ') {
                out[(y - px + row) as usize * width + (x + i as i32 * px + col) as usize] = 255;
            }
        }
    }
}

// 40x10 に描いた、上から 5 行目の塗り
fn row(body: &str) -> String {
    let text = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="10">{body}</svg>"#);
    let pixels = svg::render_text(text.as_bytes(), "", 40, 10, 0xFF00_0000, &mut Boxes).unwrap();
    (0..40).step_by(5).map(|x| if pixels[5 * 40 + x + 2] >> 24 > 128 { '#' } else { '.' }).collect()
}

#[test]
fn places_text() {
    assert_eq!(row(r#"<text y="10" font-size="10">ab</text>"#), "####....");
    assert_eq!(row(r#"<text x="20" y="10" font-size="10" text-anchor="middle">ab</text>"#), "..####..");
    assert_eq!(row(r#"<text x="40" y="10" style="font:10px x;text-anchor:end">a</text>"#), "......##");
    assert_eq!(row(r#"<text y="10" font-size="10">  a<tspan dx="10">b</tspan>  </text>"#), "##..##..");
    assert_eq!(row(r#"<text x="0 30" y="10" font-size="10">ab</text>"#), "##....##");
    assert_eq!(row(r#"<text y="10" font-size="10" letter-spacing="5">ab</text>"#), "##.##...");
    assert_eq!(row(r#"<mask id="m"><text y="10" font-size="10" fill="white">a</text></mask><rect width="40" height="10" mask="url(#m)"/>"#), "##......");
    assert_eq!(row(r#"<clipPath id="m"><text y="10" font-size="10">a</text></clipPath><rect width="40" height="10" clip-path="url(#m)"/>"#), "##......");
}

#[test]
fn places_text_on_a_path() {
    // パスに沿って、字を 1 つずつ置く（baseline は y = 10）
    assert_eq!(row(r##"<path id="p" d="M0 10 L40 10"/><text font-size="10"><textPath href="#p">ab</textPath></text>"##), "####....");
    assert_eq!(row(r##"<path id="p" d="M0 10 L40 10"/><text font-size="10"><textPath href="#p" startOffset="20">ab</textPath></text>"##), "....####");
    // 長さを超えた字は出さない
    assert_eq!(row(r##"<path id="p" d="M0 10 L12 10"/><text font-size="10"><textPath href="#p">abc</textPath></text>"##), "##......");
}
