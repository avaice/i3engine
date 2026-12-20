# svg

Kingy のブラウザ用の SVG。XML・スタイル・パスの文法を読んで画素にする。パスの塗りと線は tiny-skia、グラデーションは自前（画素ごとの計算は整数）。`no_std` + `alloc`。

```rust
if svg::is_svg(bytes) {
    let (width, height) = svg::size(bytes)?; // 画像そのものの大きさ
    // 1 画素は 0xAARRGGBB（乗算済みでない）。最後の引数は currentColor の色
    let pixels = svg::render(bytes, width * scale, height * scale, 0xFF20_2020)?;
}

// 読むのを 1 回にする、読み飛ばしたものを数える
let image = svg::Svg::parse(bytes)?;
let (pixels, skipped) = image.render(48, 48, 0xFF20_2020)?; // skipped.text、skipped.filter など
```

| | |
| --- | --- |
| 要素 | `svg`（入れ子も） `g` `a` `switch` `path` `rect` `circle` `ellipse` `line` `polyline` `polygon` `defs` `use` `symbol` `linearGradient` `radialGradient` `stop` `clipPath` `mask` `style` |
| プロパティ | `fill` `stroke` `stroke-width` `stroke-linecap` `stroke-linejoin` `stroke-miterlimit` `stroke-dasharray` `stroke-dashoffset` `fill-rule` `clip-rule` `opacity` `fill-opacity` `stroke-opacity` `transform` `display` `visibility` `color` `clip-path` `mask` `overflow` `stop-color` `stop-opacity`。属性、`style` 属性、`<style>`（型・クラス・ID のセレクタと、子孫・子・コンマの並び） |
| 読み飛ばす | `text` `image` `filter` `pattern` `marker`、アニメーション、`script`、`foreignObject`、文書の外への参照 |
| 上限 | 入力 16MB、出力 400 万画素、要素 10 万、入れ子 48、描く要素の延べ数 20 万、重ね描きの入れ子 4、画素にした座標 ±100 万 |

```sh
tools/fetch-testdata.sh                    # 見本を target/testdata に取得
cargo test                                 # 見本がなければ、それを使うテストは飛ばす
cargo run --release --example bench        # 読む・描く速さ
cargo run --release --example png -- <出力フォルダ> <長い辺の画素数> <SVG>...
tools/compare.sh <出力フォルダ>             # rsvg-convert の出力と並べた一覧を作る
```
