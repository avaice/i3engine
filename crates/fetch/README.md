# fetch

Kingy のブラウザがページを取りに行くための層。URL（WHATWG URL）、HTTP/1.1、gzip・deflate の展開、文字コードの判定と UTF-8 への変換（WHATWG Encoding）。依存クレートなし、`no_std` + `alloc`。

通信はしない。`step` が次にすること（つなぐ・送る・受け取る）を返し、届いたバイト列を `feed` に渡すと、本文が UTF-8 で少しずつ返る。

```rust
let mut loader = fetch::Loader::new(fetch::Url::parse("https://example.com/", None)?);
let mut sink = |event: fetch::Event| match event {
    fetch::Event::Head(head) => {}                 // 最終の応答のヘッダ
    fetch::Event::Redirect { response, to } => {}  // 次のリクエストは loader.request_mut() で直せる
    fetch::Event::Text(text) => parser.feed(text.as_bytes()),
    fetch::Event::Bytes(bytes) => {}               // 文字でない種類（画像など）
};
loop {
    match loader.step(&mut sink) {
        fetch::Step::Connect { host, port, tls } => conn = connect(host, port, tls)?, // 前の接続は閉じる
        fetch::Step::Send(bytes) => conn.send(bytes)?,
        fetch::Step::Recv => match conn.try_recv(&mut buf) {
            Recv::Data(n) => loader.feed(&buf[..n], &mut sink),
            Recv::Closed => loader.closed(&mut sink),
            Recv::WouldBlock => {}
        },
        fetch::Step::Done => break,
        fetch::Step::Failed(error) => return Err(error),
    }
}
```

各段は単独でも使える: `url::Url`、`http::{Request, ResponseParser}`、`inflate::Inflate`、`encoding::{Decoder, TextDecoder}`、`data_url::decode`。

```sh
tools/fetch-testdata.sh             # テストとベンチのデータを target/testdata に取得
cargo test                          # データがなければ、それを使うテストは飛ばす
cargo run --release --example bench # 速さ（tools/bench-zlib.py が比較相手）
python3 tools/gen.py                # src/encoding_gen.rs を作り直す
```
