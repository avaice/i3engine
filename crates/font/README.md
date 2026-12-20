# font

Kingy のブラウザ用フォント。アウトラインのフォント（TrueType・CFF・WOFF）を読み、字幅を測り、字を描く。内蔵のフォントは `sans.ttf` と `mono.ttf`。依存クレートなし、`no_std` + `alloc`、浮動小数点なし。

```rust
let mut fonts = font::Fonts::new();
let font = loop {
    match fonts.font(font::Style { bold: true, ..Default::default() }, 16 * scale) {
        Ok(font) => break font,
        Err(missing) => fonts.add(read(&format!("system/fonts/{}", missing.file())))?, // 要るファイルだけ読む
    }
};
let width = fonts.width(font, "こんにちは"); // 1/64 px
let mut target = font::Target { pixels, width, height, stride, clip: font::Rect::ALL };
fonts.draw(&mut target, font, x * font::UNIT, baseline, 0x202020, "こんにちは");
```

大きさは 1〜480 px。太字は可変フォントの wght 700、斜体は合成。

```sh
cargo test                                             # fonts に sans.ttf と mono.ttf がなければ、それを使うテストは飛ばす
cargo run --release --example bench                    # 開く・測る・描く・作る速さ
cargo run --release --example sample -- <出力フォルダ>  # 見本の PNG
```
