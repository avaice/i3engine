// 入口の約束ごと: 種類の見分け、大きさ、縮め方、上限、画面より小さい絵（画像を取得していなくても走る）

mod common;

use common::{Rng, png, testdata};
use image::{Error, Kind};

#[test]
fn kinds() {
    assert_eq!(image::kind(b"\x89PNG\r\n\x1a\n...."), Kind::Png);
    assert_eq!(image::kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Kind::Jpeg);
    assert_eq!(image::kind(b"GIF89a...."), Kind::Gif);
    assert_eq!(image::kind(b"GIF87a...."), Kind::Gif);
    assert_eq!(image::kind(b"RIFF\x10\0\0\0WEBPVP8 "), Kind::WebP);
    assert_eq!(image::kind(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), Kind::Svg);
    assert_eq!(image::kind(b"\xEF\xBB\xBF  <?xml version=\"1.0\"?>\n<!-- c -->\n<svg/>"), Kind::Svg);
    assert_eq!(image::kind(b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"\"><svg/>"), Kind::Svg);
    assert_eq!(image::kind(b"<?xml version=\"1.0\"?><html/>"), Kind::Unknown);
    assert_eq!(image::kind(b"RIFF\x10\0\0\0WAVEfmt "), Kind::Unknown);
    assert_eq!(image::kind(b"BM"), Kind::Unknown);
    assert_eq!(image::kind(b""), Kind::Unknown);
    for bytes in [&b"<svg/>"[..], b"BM", b""] {
        assert_eq!(image::size(bytes), None);
        assert_eq!(image::memory(bytes, None), None);
        assert_eq!(image::decode(bytes, None).err(), Some(Error::Unsupported));
    }
}

/// 面積の平均を、そのままの定義で計算する（色は透明度で重みづけ）
fn average(pixels: &[u32], (w, h): (u32, u32), (out_w, out_h): (u32, u32)) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    for oy in 0..out_h {
        for ox in 0..out_w {
            let (x0, x1) = (ox as f64 * w as f64 / out_w as f64, (ox + 1) as f64 * w as f64 / out_w as f64);
            let (y0, y1) = (oy as f64 * h as f64 / out_h as f64, (oy + 1) as f64 * h as f64 / out_h as f64);
            let mut sum = [0.0; 4];
            for y in y0.floor() as u32..(y1.ceil() as u32).min(h) {
                for x in x0.floor() as u32..(x1.ceil() as u32).min(w) {
                    let cover = ((x as f64 + 1.0).min(x1) - (x as f64).max(x0)).max(0.0)
                        * ((y as f64 + 1.0).min(y1) - (y as f64).max(y0)).max(0.0);
                    let p = pixels[(y * w + x) as usize];
                    let a = (p >> 24) as f64;
                    sum[3] += cover * a;
                    for i in 0..3 {
                        sum[i] += cover * a * (p >> (i * 8) & 0xFF) as f64;
                    }
                }
            }
            let area = (x1 - x0) * (y1 - y0);
            let color = |v: f64| if sum[3] > 0.0 { v / sum[3] } else { 0.0 };
            out.push([color(sum[0]), color(sum[1]), color(sum[2]), sum[3] / area]);
        }
    }
    out
}

#[test]
fn fit_is_area_average() {
    let mut rng = Rng(7);
    for (w, h, opaque) in [(64, 48, true), (61, 47, false), (300, 7, false), (5, 200, true), (1, 1, false)] {
        let pixels: Vec<u32> = (0..w * h)
            .map(|i| {
                // 透明な所、半透明な所、不透明な所を混ぜる
                let alpha = if opaque { 255 } else { [0, 255, rng.next() as u32 & 0xFF][(i / 7 % 3) as usize] };
                alpha << 24 | rng.next() as u32 & 0xFF_FFFF
            })
            .collect();
        let bytes = png(w, h, &pixels);
        assert_eq!(image::size(&bytes), Some((w, h)));
        let full = image::decode(&bytes, None).unwrap();
        assert_eq!((full.width, full.height, full.opaque), (w, h, opaque));
        assert_eq!(full.pixels, pixels);

        for fit in
            [(w, h), (w + 5, h * 2), (w / 2, h / 2), (w / 3, h), (w, h / 5), (7, 3), (1, 1), (0, 0), (w - 1, h - 1)]
        {
            let image = image::decode(&bytes, Some(fit)).unwrap();
            let expect = (fit.0.clamp(1, w), fit.1.clamp(1, h));
            assert_eq!((image.width, image.height), expect, "{w}x{h} -> {fit:?}");
            assert_eq!((image.full_width, image.full_height), (w, h));
            assert_eq!(image.opaque, image.pixels.iter().all(|p| p >> 24 == 255));
            assert!(image::memory(&bytes, Some(fit)).unwrap() <= image::memory(&bytes, None).unwrap());
            for (i, (&p, want)) in image.pixels.iter().zip(average(&pixels, (w, h), expect)).enumerate() {
                let alpha = (p >> 24) as f64;
                assert!(
                    (alpha - want[3]).abs() <= 0.501,
                    "{w}x{h} -> {fit:?} pixel {i}: alpha {alpha} want {}",
                    want[3]
                );
                // ほとんど透明な画素の色は、透明度の丸めで大きく動くので比べない
                if want[3] >= 8.0 {
                    for c in 0..3 {
                        let got = (p >> (c * 8) & 0xFF) as f64;
                        assert!((got - want[c]).abs() <= 0.501, "{w}x{h} -> {fit:?} pixel {i}: {got} want {}", want[c]);
                    }
                }
            }
        }
    }
}

#[test]
fn limits() {
    // 大きさだけが巨大な PNG
    let mut huge = png(1, 1, &[0xFFFF_FFFF]);
    huge[16..24].copy_from_slice(&[0, 0, 0x4E, 0x20, 0, 0, 0x4E, 0x20]); // 20000x20000
    assert_eq!(image::size(&huge), Some((20000, 20000)));
    assert_eq!(image::decode(&huge, None).err(), Some(Error::TooLarge));
    huge[16..24].copy_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x0B, 0xB8]); // 4096x3000: 画素数は収まるが、メモリが上限を超える
    assert!(image::memory(&huge, None).unwrap() > image::MEMORY as u64);
    assert_eq!(image::decode(&huge, None).err(), Some(Error::TooLarge));
    // 縮めて読むなら収まるが、中身がないので壊れている
    assert_eq!(image::decode(&huge, Some((64, 64))).err(), Some(Error::Broken));
    huge[16..24].fill(0xFF);
    assert_eq!(image::memory(&huge, None), Some(u64::MAX));
    assert_eq!(image::decode(&huge, Some((1, 1))).err(), Some(Error::TooLarge));
    huge[16..24].fill(0);
    assert_eq!(image::size(&huge), None);
    assert_eq!(image::decode(&huge, None).err(), Some(Error::Broken));

    // 上限を自分で決める
    let bytes = png(100, 100, &[0xFF11_2233; 10000]);
    let need = image::memory(&bytes, None).unwrap() as usize;
    assert!(image::decode_within(&bytes, None, need).is_ok());
    assert_eq!(image::decode_within(&bytes, None, need - 1).err(), Some(Error::TooLarge));
}

/// 3 ビットの符号だけで書いた GIF（色の番号は 0〜3）。画面 `screen`、絵は `frame`（左、上、幅、高さ）
fn gif(
    screen: (u16, u16),
    frame: (u16, u16, u16, u16),
    transparent: Option<u8>,
    interlaced: bool,
    indices: &[u8],
) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend(screen.0.to_le_bytes());
    out.extend(screen.1.to_le_bytes());
    out.extend([0x81, 0, 0]); // 4 色の表
    out.extend([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    if let Some(index) = transparent {
        out.extend([0x21, 0xF9, 4, 1, 0, 0, index, 0]);
    }
    out.push(0x2C);
    for v in [frame.0, frame.1, frame.2, frame.3] {
        out.extend(v.to_le_bytes());
    }
    out.extend([if interlaced { 0x40 } else { 0 }, 2]);
    // 符号が伸びないように、2 画素ごとに表を消す
    let mut codes = Vec::new();
    for pair in indices.chunks(2) {
        codes.push(4);
        codes.extend(pair);
    }
    codes.push(5);
    let (mut acc, mut bits, mut data) = (0u32, 0, Vec::new());
    for code in codes {
        acc |= (code as u32) << bits;
        bits += 3;
        while bits >= 8 {
            data.push(acc as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        data.push(acc as u8);
    }
    for block in data.chunks(255) {
        out.push(block.len() as u8);
        out.extend(block);
    }
    out.extend([0, 0x3B]);
    out
}

#[test]
fn gif_frame_smaller_than_screen() {
    const R: u32 = 0xFFFF_0000;
    const G: u32 = 0xFF00_FF00;
    const B: u32 = 0xFF00_00FF;
    const W: u32 = 0xFFFF_FFFF;
    // 5x4 の画面の (2, 1) に 2x3 の絵。番号 1（緑）は透過色
    let bytes = gif((5, 4), (2, 1, 2, 3), Some(1), false, &[0, 1, 2, 3, 3, 0]);
    assert_eq!(image::size(&bytes), Some((5, 4)));
    let image = image::decode(&bytes, None).unwrap();
    #[rustfmt::skip]
    assert_eq!(image.pixels, [
        0, 0, 0, 0, 0,
        0, 0, R, 0, 0,
        0, 0, B, W, 0,
        0, 0, W, R, 0,
    ]);
    assert!(!image.opaque);

    // 画面の大きさが 0 なら、絵の右下までを画面にする
    let bytes = gif((0, 0), (1, 0, 2, 1), None, false, &[1, 2]);
    assert_eq!(image::size(&bytes), Some((3, 1)));
    assert_eq!(image::decode(&bytes, None).unwrap().pixels, [0, G, B]);

    // インターレース: データの行の順は 0, 4, 2, 1, 3
    let bytes = gif((1, 5), (0, 0, 1, 5), None, true, &[0, 1, 2, 3, 0]);
    let image = image::decode(&bytes, None).unwrap();
    assert_eq!(image.pixels, [R, W, B, R, G]);
    assert!(image.opaque);

    // データが途中で終わっていれば、届いた所まで
    let mut bytes = gif((2, 2), (0, 0, 2, 2), None, false, &[0, 1, 2, 3]);
    let end = bytes.len() - 3;
    bytes.truncate(end);
    let image = image::decode(&bytes, None).unwrap();
    assert_eq!(image.pixels, [R, G, B, 0]);
    assert!(!image.opaque);
}

/// 幅が 0 の、透明度つきの WebP
#[test]
fn webp_zero_width() {
    #[rustfmt::skip]
    let bytes = [
        0x52, 0x49, 0x46, 0x46, 0x6A, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58,
        0x0A, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x41, 0x4C,
        0x50, 0x48, 0x23, 0x00, 0x00, 0x00, 0x05, 0x17, 0x20, 0x20, 0x49, 0x43, 0xE0, 0xF0, 0x8A, 0x88,
        0x58, 0x20, 0x93, 0xB6, 0xD1, 0x30, 0x4F, 0x61, 0xFE, 0x35, 0xED, 0x9D, 0x81, 0x88, 0xFE, 0x13,
        0x4C, 0xD2, 0x54, 0xDB, 0x31, 0x45, 0xA6, 0xDB, 0x01, 0x00, 0x56, 0x50, 0x38, 0x20, 0x20, 0x00,
        0x00, 0x00, 0x70, 0x01, 0x00, 0x9D, 0x01, 0x2A, 0x00, 0x00, 0x10, 0x00, 0x0F, 0xC0, 0xFE, 0x25,
        0xA0, 0x02, 0x74, 0x01, 0x40, 0x00, 0x00, 0xFE, 0xDA, 0x26, 0x95, 0x7A, 0xBC, 0xB9, 0x16, 0xC0,
        0x00, 0x00,
    ];
    assert!(image::decode(&bytes, None).is_err());
}

/// アニメーションの最初の 1 枚が画面より小さい WebP
#[test]
fn webp_frame_smaller_than_screen() {
    let Ok(mut bytes) = std::fs::read(testdata().join("webp/anim-first-small.webp")) else {
        eprintln!("webp/anim-first-small.webp: skipped (run tools/fetch-testdata.sh)");
        return;
    };
    const BLUE: u32 = 0xFF00_00FF;
    // 100x80 の画面の左上に 30x20 の青
    let image = image::decode(&bytes, None).unwrap();
    assert_eq!((image.width, image.height, image.opaque), (100, 80, false));
    for (x, y, want) in [(0, 0, BLUE), (29, 19, BLUE), (30, 19, 0), (29, 20, 0), (99, 79, 0)] {
        assert_eq!(image.pixels[y * 100 + x], want, "({x}, {y})");
    }
    // 絵の位置を (40, 30) にずらす（ANMF の中の位置は 2 画素単位）
    let anmf = bytes.windows(4).position(|w| w == b"ANMF").unwrap();
    bytes[anmf + 8] = 20;
    bytes[anmf + 11] = 15;
    let image = image::decode(&bytes, None).unwrap();
    for (x, y, want) in [(0, 0, 0), (39, 30, 0), (40, 30, BLUE), (69, 49, BLUE), (70, 49, 0), (69, 50, 0)] {
        assert_eq!(image.pixels[y * 100 + x], want, "({x}, {y})");
    }
    let small = image::decode(&bytes, Some((50, 40))).unwrap();
    assert_eq!((small.width, small.height), (50, 40));
    assert_eq!((small.pixels[15 * 50 + 20], small.pixels[14 * 50 + 20]), (BLUE, 0));
    // 画面からはみ出す位置は壊れている
    bytes[anmf + 8] = 40;
    assert_eq!(image::decode(&bytes, None).err(), Some(Error::Broken));
}
