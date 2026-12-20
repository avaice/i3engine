// テスト用: 内蔵のフォント（fonts の sans.ttf と mono.ttf）を読む
#![allow(dead_code)]

use font::{Font, Fonts, Style};

pub const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts");

// font() が Missing を返す間、そのファイルを読んで add する。ファイルがなければ None
pub fn load(fonts: &mut Fonts, style: Style, px: u32) -> Option<Font> {
    loop {
        match fonts.font(style, px) {
            Ok(font) => return Some(font),
            Err(missing) => fonts.add(std::fs::read(format!("{DIR}/{}", missing.file())).ok()?).ok()?,
        }
    }
}

// sans.ttf と mono.ttf があるか。なければ、それを使うテストは飛ばす
pub fn found() -> bool {
    let found = ["sans.ttf", "mono.ttf"].iter().all(|name| std::path::Path::new(DIR).join(name).exists());
    if !found {
        eprintln!("{DIR} に sans.ttf と mono.ttf がないので飛ばす");
    }
    found
}
