# image

Kingy のブラウザ用の画像の読み込み。PNG・JPEG・GIF・WebP を 0xAARRGGBB の画素にする。`no_std` + `alloc`。

JPEG と PNG の展開は [zune-jpeg](https://crates.io/crates/zune-jpeg) と [zune-png](https://crates.io/crates/zune-png)。GIF と WebP（非可逆・可逆・透明度）は自前で、浮動小数点なし。WebP の画素は libwebp と同じになる。

```rust
match image::kind(&bytes) {
    image::Kind::Svg => {}     // 別の部品の担当
    image::Kind::Unknown => {} // 読めない
    _ => {}
}
let (width, height) = image::size(&bytes)?; // 画素は読まない。レイアウト用

// 表示する大きさを渡すと、縮めながら読む（面積の平均。幅も高さも、元より大きくはしない）
let image = image::decode(&bytes, Some((shown_width, shown_height)))?;
for (y, row) in image.pixels.chunks_exact(image.width as usize).enumerate() {
    // 1 画素 = 0xAARRGGBB（乗算済みではない）。image.opaque なら全部不透明
}
```

- JPEG は EXIF の向きを直して返す（`size` も直したあとの大きさ）
- アニメーション（GIF・WebP・APNG）は最初の 1 枚
- 読んでいる間に使うメモリの見積もり（`memory`）が上限（`MEMORY`。`decode_within` なら渡した値）を超える画像は、読まずに `TooLarge` を返す

```sh
tools/fetch-testdata.sh             # テストとベンチの画像を target/testdata に取得（正解の画素は sips・ImageMagick・dwebp で作る）
cargo test                          # 画像がなければ、それを使うテストは飛ばす
cargo run --release --example bench # 速さ（100 万画素あたりの ms）
cargo run --release --example view -- <画像> <出力.png> [幅 高さ]
python3 tools/vp8-tables.py <rfc6386.txt>  # src/webp/tables.rs を作り直す
```
