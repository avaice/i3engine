# paint

表示リスト（`layout::DisplayList`）を画面のバッファに描く。依存は `layout` と `font` だけ、`no_std` + `alloc`、浮動小数点なし。

```rust
let mut painter = paint::Painter::new();
let list = loop {
    let list = layout::layout(&doc, &styles, viewport, &mut painter.measure());
    let Some(missing) = painter.missing() else { break list };
    // 要る面だけ読む。読めなければ、およその字幅で並べたものを使う（その字は描かない）
    if !painter.add_font(read(&format!("system/fonts/{}", &*missing.file()))) {
        break list;
    }
};
painter.set_page(list);
// pixels は 0x00RRGGBB で1行が width 個。area は上下の帯を除いた、ページを描く所
if let Some(dirty) = painter.draw(pixels, width, area, (scroll_x, scroll_y), focused_link) {
    surface.present(dirty.x as usize, dirty.y as usize, dirty.w as usize, dirty.h as usize);
}
```

画像は `page().images` の場所（src）ごとに渡す。届いた画像は、置いた所だけが次の `draw` で描き直される。

```rust
for src in painter.missing_images().map(String::from).collect::<Vec<_>>() {
    let (pixels, width, height) = decode(&fetch(&src)?)?; // 0xAARRGGBB
    painter.add_image(&src, paint::Image { pixels, width, height, natural: (width, height), opaque: false });
}
```

`draw` は前に描いたものを覚えていて、縦に送っただけなら中身をずらして新しく出た帯だけを描く。バッファをほかのものが書き換えたら `invalidate` を呼ぶ。

```sh
cargo test                                             # fonts がなければ、字を使うテストは飛ばす
cargo run --release --example bench                    # 1画面ぶんと、送り1回ぶんの時間
cargo run --release --example sample -- <出力フォルダ>  # 見本の PNG
```
