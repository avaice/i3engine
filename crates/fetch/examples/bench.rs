// 展開、文字コードの変換、HTTP の解析の速さを表示する
//   cargo run --release --example bench [-- 名前の一部]   （データは tools/fetch-testdata.sh で取得しておく）

use std::time::Instant;

use fetch::encoding::{Decoder, Encoding};
use fetch::http::{Event, ResponseParser};
use fetch::inflate::{Format, Inflate, crc32};
use fetch::{Loader, Step, Url};

fn data(path: &str) -> Option<Vec<u8>> {
    let full = format!("{}/target/testdata/{path}", env!("CARGO_MANIFEST_DIR"));
    let found = std::fs::read(&full).ok();
    if found.is_none() {
        eprintln!("{full}: not found (run tools/fetch-testdata.sh)");
    }
    found
}

/// 何回か走らせて、いちばん速かった回の MB/s を表示する。`bytes` は 1 回で処理する量
fn bench(name: &str, bytes: usize, mut run: impl FnMut() -> usize) {
    if std::env::args().nth(1).is_some_and(|filter| !name.contains(&filter)) {
        return;
    }
    let mut best = f64::MAX;
    let mut check = 0;
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < 1.0 {
        let t = Instant::now();
        check = run();
        best = best.min(t.elapsed().as_secs_f64());
    }
    println!("{name:<52} {:>8.1} MB/s  ({check})", bytes as f64 / (1024.0 * 1024.0) / best);
}

/// 同じ接続に続けて届いた応答を、終わりまで解析する。戻り値は本文の合計
fn parse_http(input: &[u8], step: usize) -> usize {
    let mut total = 0;
    let mut parser = ResponseParser::new(false);
    for chunk in input.chunks(step) {
        let mut data = chunk;
        loop {
            let (used, event) = parser.feed(data).unwrap();
            data = &data[used..];
            match event {
                Event::NeedMore => break,
                Event::Head => total += parser.response().unwrap().headers.len(),
                Event::Body(body) => total += body.len(),
                Event::End => parser = ResponseParser::new(false),
            }
        }
    }
    total
}

/// 生の応答を Loader に通す。戻り値は受け取った本文の合計
fn load(raw: &[u8], step: usize) -> usize {
    let mut total = 0;
    let mut sink = |event: fetch::Event| match event {
        fetch::Event::Text(s) => total += s.len(),
        fetch::Event::Bytes(b) => total += b.len(),
        _ => {}
    };
    let mut loader = Loader::new(Url::parse("https://example.com/", None).unwrap());
    let mut chunks = raw.chunks(step);
    loop {
        match loader.step(&mut sink) {
            Step::Connect { .. } | Step::Send(_) => {}
            Step::Recv => match chunks.next() {
                Some(chunk) => loader.feed(chunk, &mut sink),
                None => loader.closed(&mut sink),
            },
            Step::Done => break,
            Step::Failed(e) => panic!("{e:?}"),
        }
    }
    total
}

fn inflate(format: Format, input: &[u8], step: usize) -> usize {
    let mut total = 0;
    let mut inflate = Inflate::new(format);
    for chunk in input.chunks(step) {
        inflate.feed(chunk, &mut |out| total += out.len()).unwrap();
    }
    inflate.finish().unwrap();
    total
}

fn decode(encoding: Encoding, input: &[u8], step: usize) -> usize {
    let mut total = 0;
    let mut decoder = Decoder::new(encoding);
    for chunk in input.chunks(step) {
        decoder.feed(chunk, &mut |s| total += s.len());
    }
    decoder.finish(&mut |s| total += s.len());
    total
}

fn main() {
    println!("-- inflate (MB/s of output)");
    for (file, plain) in [("bench/whatwg.html.gz", "bench/whatwg.html"), ("bench/ja.html.gz", "bench/ja.html")] {
        let (Some(gz), Some(plain)) = (data(file), data(plain)) else { continue };
        bench(&format!("{file} gzip, whole"), plain.len(), || inflate(Format::Gzip, &gz, usize::MAX));
        bench(&format!("{file} gzip, 16KB chunks"), plain.len(), || inflate(Format::Gzip, &gz, 16 * 1024));
        // CRC32 の分を除いた速さ（gzip のヘッダ 10 バイトとトレーラ 8 バイトを外す）
        let raw = &gz[10..gz.len() - 8];
        bench(&format!("{file} raw deflate, whole"), plain.len(), || inflate(Format::Raw, raw, usize::MAX));
        bench(&format!("{file} crc32 only, 32KB at a time"), plain.len(), || {
            plain.chunks(32 * 1024).fold(0, |crc, chunk| crc32(crc, chunk)) as usize
        });
    }
    for file in [
        "inflate/zeros.l6.gz",
        "inflate/random.l6.gz",
        "inflate/html.l0.gz",
        "inflate/html.fixed.gz",
        "inflate/mixed.l6.gz",
    ] {
        let Some(gz) = data(file) else { continue };
        let size = inflate(Format::Gzip, &gz, usize::MAX);
        bench(file, size, || inflate(Format::Gzip, &gz, usize::MAX));
    }

    println!("-- HTTP (MB/s of input)");
    if let Some(body) = data("bench/whatwg.html") {
        // 16KB ごとのチャンクにした大きな応答
        let mut chunked = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for chunk in body.chunks(16 * 1024) {
            chunked.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
            chunked.extend_from_slice(chunk);
            chunked.extend_from_slice(b"\r\n");
        }
        chunked.extend_from_slice(b"0\r\n\r\n");
        bench("chunked body (16KB chunks), fed 16KB at a time", chunked.len(), || parse_http(&chunked, 16 * 1024));
        bench("chunked body (16KB chunks), fed 1447B at a time", chunked.len(), || parse_http(&chunked, 1447));
    }
    if let Some(raw) = data("http/wikipedia-ja.raw") {
        // ヘッダだけの応答（304）を続けて読む
        let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&raw[..head_end]).replacen("200 OK", "304 Not Modified", 1);
        let many = head.repeat(2000);
        bench(&format!("headers only ({} B each)", head.len()), many.len(), || parse_http(many.as_bytes(), 16 * 1024));
    }

    println!("-- Loader: HTTP + inflate + decode (MB/s of output)");
    for file in ["http/wikipedia-ja.raw", "http/w3-tr.raw", "http/aozora.raw"] {
        let Some(raw) = data(file) else { continue };
        let size = load(&raw, usize::MAX);
        bench(&format!("{file}, fed 16KB at a time"), size, || load(&raw, 16 * 1024));
        bench(&format!("{file}, fed 1447B at a time"), size, || load(&raw, 1447));
    }

    println!("-- URL");
    if let Some(page) = data("bench/ja.html") {
        // ページの中の href を、ページの URL を基準に解決する
        let page = String::from_utf8_lossy(&page).into_owned();
        let hrefs: Vec<&str> = page.split("href=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
        let base = Url::parse("https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC", None).unwrap();
        let bytes: usize = hrefs.iter().map(|h| h.len()).sum();
        let name = format!("{} hrefs resolved against the page URL", hrefs.len());
        if !std::env::args().nth(1).is_some_and(|filter| !name.contains(&filter)) {
            let mut best = f64::MAX;
            let start = Instant::now();
            let mut ok = 0;
            while start.elapsed().as_secs_f64() < 1.0 {
                let t = Instant::now();
                ok = hrefs.iter().filter(|h| base.join(h).is_ok()).count();
                best = best.min(t.elapsed().as_secs_f64());
            }
            println!(
                "{name:<52} {:>8.1} MB/s  {:.0} ns/URL  ({ok} ok)",
                bytes as f64 / (1024.0 * 1024.0) / best,
                best * 1e9 / hrefs.len() as f64
            );
        }
    }

    println!("-- decode to UTF-8 (MB/s of input)");
    for (file, encoding) in [
        ("text/ja.utf8", Encoding::Utf8),
        ("text/ja.sjis", Encoding::ShiftJis),
        ("text/ja.euc", Encoding::EucJp),
        ("text/ja.jis", Encoding::Iso2022Jp),
        ("text/ja.utf16le", Encoding::Utf16Le),
        ("bench/whatwg.html", Encoding::Utf8),
        ("bench/whatwg.html", Encoding::Windows1252),
        ("bench/whatwg.html", Encoding::ShiftJis),
    ] {
        let Some(input) = data(file) else { continue };
        bench(&format!("{file} as {}, 16KB chunks", encoding.name()), input.len(), || {
            decode(encoding, &input, 16 * 1024)
        });
    }
    // タグを除いた日本語の本文（ASCII がほとんどない）
    if let Some(page) = data("text/ja.sjis") {
        let text: Vec<u8> = {
            let mut out = Vec::new();
            let mut i = 0;
            while i < page.len() {
                if page[i] >= 0x81 && i + 1 < page.len() {
                    out.extend_from_slice(&page[i..i + 2]);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out
        };
        bench("text/ja.sjis, double-byte only", text.len(), || decode(Encoding::ShiftJis, &text, 16 * 1024));
    }
}
