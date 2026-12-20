// 正解との照合: sips（BMP）と ImageMagick・dwebp（PAM）が読んだ画素と突き合わせる

mod common;

use std::path::Path;

use common::{Reference, diff, files, name, reference};

/// 読んで正解と比べる。戻り値は（最大の差、平均の差）。正解がないか、こちらが読めなければ None
fn compare(path: &Path, ext: &str) -> Option<(u32, f64)> {
    let Reference { width, height, pixels } = reference(path, ext)?;
    let bytes = std::fs::read(path).unwrap();
    let image = match image::decode(&bytes, None) {
        Ok(image) => image,
        Err(error) => panic!("{}: {error:?}", name(path)),
    };
    assert_eq!((image.width, image.height), (width, height), "{}", name(path));
    assert_eq!(image::size(&bytes), Some((width, height)), "{}", name(path));
    assert_eq!(image.opaque, image.pixels.iter().all(|p| p >> 24 == 255), "{}", name(path));
    Some(diff(&image.pixels, &pixels))
}

/// フォルダの全部を比べて表示する。`exact` なら 1 つでも違えば失敗
fn check(dir: &str, exts: &[&str], reference: &str, exact: bool, skip: &[&str]) {
    let (mut count, mut worst, mut total) = (0, 0, 0.0);
    for path in files(dir, exts) {
        let file = path.file_name().unwrap().to_str().unwrap();
        if skip.iter().any(|s| file.starts_with(s)) {
            continue;
        }
        let Some((max, mean)) = compare(&path, reference) else { continue };
        if !exact || max > 0 {
            println!("{:<44} {reference}: max {max:>3} mean {mean:.3}", name(&path));
        }
        assert!(!exact || max == 0, "{}", name(&path));
        count += 1;
        worst = worst.max(max);
        total += mean;
    }
    if count > 0 {
        println!("{dir} vs {reference}: {count} files, max {worst}, mean {:.3}", total / count as f64);
    }
}

#[test]
fn png_suite() {
    check("pngsuite", &["png"], "pam", true, &["x"]);
    check("pngsuite", &["png"], "bmp", false, &["x"]);
}

#[test]
fn png() {
    check("png", &["png"], "pam", true, &[]);
    check("png", &["png"], "bmp", false, &[]);
    check("web", &["png"], "pam", true, &[]);
}

#[test]
fn jpeg() {
    for dir in ["jpeg", "photo", "web"] {
        check(dir, &["jpg"], "pam", false, &[]);
        check(dir, &["jpg"], "bmp", false, &["orient"]);
    }
}

#[test]
fn gif() {
    check("gif", &["gif"], "pam", true, &[]);
    check("gif", &["gif"], "bmp", false, &[]);
    check("web", &["gif"], "pam", true, &[]);
}

#[test]
fn webp() {
    check("webp", &["webp"], "pam", false, &[]);
    check("libwebp", &["webp"], "pam", false, &[]);
    check("web", &["webp"], "pam", false, &[]);
}

/// 壊れた PngSuite（x で始まる）は、読めないか、読めてもパニックしない
#[test]
fn png_suite_broken() {
    for path in files("pngsuite", &["png"]) {
        if path.file_name().unwrap().to_str().unwrap().starts_with('x') {
            let result = image::decode(&std::fs::read(&path).unwrap(), None);
            println!("{:<44} {:?}", name(&path), result.map(|image| (image.width, image.height)));
        }
    }
}
