# engine

Kingy のブラウザエンジン。いまは HTML の構文解析（WHATWG HTML 13.2）と DOM、CSS の構文解析・セレクタ・カスケード・計算済みスタイルまで。依存クレートなし、`no_std` + `alloc`。

```rust
let mut parser = engine::Parser::new();
parser.feed(bytes); // UTF-8。届いた順に何度でも
let doc = parser.finish();

use engine::css::{Env, Origin, States, StyleSheets};
let mut sheets = StyleSheets::with_ua();
sheets.add(css, Origin::Author, None); // 読み込む先は engine::css::style_sources(&doc) と sheets.imports() で分かる
let styles = sheets.compute(&doc, &Env::default(), &States::default());
let style = styles.get(node); // display: none の中は None
```

```sh
tools/fetch-testdata.sh                # テストとベンチのデータを target/testdata に取得
python3 tools/fetch-pages.py           # CSS のベンチに使う実物のページを取得
cargo test                             # データがなければ html5lib と css-parsing-tests のテストは飛ばす
cargo run --release --example bench    # HTML の速さとメモリ量
cargo run --release --example cssbench # CSS の速さとメモリ量
python3 tools/gen.py                   # src/*_gen.rs と src/css/props_gen.rs を作り直す
```
