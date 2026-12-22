// 読み込みの流れ（リクエスト → HTTP → 展開 → 文字コード変換）と data: URL

mod common;

use common::{Json, Rng};
use fetch::encoding::{Decoder, Encoding};
use fetch::http::{HttpError, Request};
use fetch::inflate::InflateError;
use fetch::{BodyMode, Event, LoadError, Loader, Step, Url, data_url};

#[derive(Debug, Default, PartialEq, Clone)]
struct Outcome {
    /// つないだ相手と、送ったリクエストの 1 行目
    log: Vec<String>,
    sent: Vec<Vec<u8>>,
    heads: Vec<String>,
    text: String,
    bytes: Vec<u8>,
    error: Option<LoadError>,
    url: String,
    encoding: Option<Encoding>,
}

/// サーバー役。`connections[n]` は n 回目の接続で、リクエストごとに返すバイト列。返し終えたら接続を閉じる
fn run(loader: Loader, connections: &[&[&[u8]]], step: usize) -> Outcome {
    run_on(loader, connections, step, usize::MAX)
}

/// `run` の、はじめから `connections[connection]` につながっているもの
fn run_on(mut loader: Loader, connections: &[&[&[u8]]], step: usize, mut connection: usize) -> Outcome {
    let mut out = Outcome::default();
    let (mut heads, mut text, mut bytes) = (Vec::new(), String::new(), Vec::new());
    let mut sink = |event: Event| match event {
        Event::Redirect { response, to } => heads.push(format!("{} -> {to}", response.status)),
        Event::Head(head) => heads.push(format!(
            "{} {} {} text={}",
            head.response.map_or(0, |r| r.status),
            head.url,
            head.content_type.map_or("-", |c| &c.essence),
            head.text
        )),
        Event::Text(s) => text.push_str(s),
        Event::Bytes(b) => bytes.extend_from_slice(b),
    };
    let mut request = 0;
    let mut pending: &[u8] = &[];
    for _ in 0..10_000_000 {
        match loader.step(&mut sink) {
            Step::Connect { host, port, tls } => {
                out.log.push(format!("connect {host}:{port}{}", if tls { " tls" } else { "" }));
                connection = connection.wrapping_add(1);
                request = 0;
                pending = &[];
            }
            Step::Send(data) => {
                let line = data.split(|&b| b == b'\r').next().unwrap();
                out.log.push(String::from_utf8_lossy(line).into_owned());
                out.sent.push(data.to_vec());
                pending = connections.get(connection).and_then(|c| c.get(request)).copied().unwrap_or(&[]);
                request += 1;
            }
            Step::Recv => {
                if pending.is_empty() {
                    loader.closed(&mut sink);
                } else {
                    let (head, tail) = pending.split_at(step.min(pending.len()));
                    loader.feed(head, &mut sink);
                    pending = tail;
                }
            }
            Step::Done => break,
            Step::Failed(e) => {
                out.error = Some(e);
                break;
            }
        }
    }
    out.url = loader.url().as_str().into();
    out.encoding = loader.encoding();
    drop(sink);
    (out.heads, out.text, out.bytes) = (heads, text, bytes);
    out
}

fn get(url: &str) -> Loader {
    Loader::new(Url::parse(url, None).unwrap())
}

/// 区切り方を変えても同じ結果になることを確かめて返す
fn run_all_ways(make: impl Fn() -> Loader, connections: &[&[&[u8]]]) -> Outcome {
    let whole = run(make(), connections, usize::MAX);
    for step in [1, 2, 7, 100, 1447] {
        assert_eq!(run(make(), connections, step), whole, "in steps of {step}");
    }
    whole
}

fn gzip(text: &[u8]) -> Vec<u8> {
    // 無圧縮ブロック 1 つの gzip
    let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3, 1];
    out.extend_from_slice(&(text.len() as u16).to_le_bytes());
    out.extend_from_slice(&(!(text.len() as u16)).to_le_bytes());
    out.extend_from_slice(text);
    out.extend_from_slice(&fetch::inflate::crc32(0, text).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out
}

fn response(head: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

#[test]
fn simple_page() {
    let page = response("200 OK\r\nContent-Type: text/html; charset=utf-8", "<p>こんにちは</p>".as_bytes());
    let out = run_all_ways(|| get("http://example.com/index.html#top"), &[&[&page]]);
    assert_eq!(out.log, ["connect example.com:80", "GET /index.html HTTP/1.1"]);
    assert_eq!(out.heads, ["200 http://example.com/index.html#top text/html text=true"]);
    assert_eq!((out.text.as_str(), out.error, out.encoding), ("<p>こんにちは</p>", None, Some(Encoding::Utf8)));
    assert!(out.bytes.is_empty());

    // https、ポートの指定、IPv6
    let out = run(get("https://example.com:8443/"), &[&[&page]], usize::MAX);
    assert_eq!(out.log[0], "connect example.com:8443 tls");
    assert!(String::from_utf8_lossy(&out.sent[0]).contains("\r\nHost: example.com:8443\r\n"));
    let out = run(get("https://[::1]/"), &[&[&page]], usize::MAX);
    assert_eq!(out.log[0], "connect ::1:443 tls");
}

#[test]
fn gzip_and_charset() {
    // gzip を解いてから、<meta> の Shift_JIS を UTF-8 にする
    let mut html = b"<!DOCTYPE html><meta charset=Shift_JIS><title>".to_vec();
    html.extend_from_slice(b"\x93\xFA\x96\x7B\x8C\xEA</title>");
    let page = response("200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip", &gzip(&html));
    let out = run_all_ways(|| get("http://example.com/"), &[&[&page]]);
    assert_eq!(out.text, "<!DOCTYPE html><meta charset=Shift_JIS><title>日本語</title>");
    assert_eq!((out.error, out.encoding), (None, Some(Encoding::ShiftJis)));

    // 文字でない種類はバイト列のまま。指定すれば文字としても読める
    let image = response("200 OK\r\nContent-Type: image/png\r\nContent-Encoding: x-gzip", &gzip(b"\x89PNG\r\n"));
    let out = run_all_ways(|| get("http://example.com/a.png"), &[&[&image]]);
    assert_eq!((out.bytes.as_slice(), out.text.as_str()), (&b"\x89PNG\r\n"[..], ""));
    assert_eq!(out.heads, ["200 http://example.com/a.png image/png text=false"]);
    let text = |mode| {
        let mut loader = get("http://example.com/a");
        loader.body_mode = mode;
        run(loader, &[&[&response("200 OK\r\nContent-Type: text/css; charset=euc-jp", b"\xA4\xA2")]], usize::MAX)
    };
    assert_eq!(text(BodyMode::Auto).text, "あ");
    assert_eq!(text(BodyMode::Bytes).bytes, b"\xA4\xA2");
    // 既定の文字コードを変える
    let mut loader = get("http://example.com/a");
    loader.fallback = Encoding::ShiftJis;
    let out = run(loader, &[&[&response("200 OK", b"\x82\xA0")]], usize::MAX);
    assert_eq!((out.text.as_str(), out.heads[0].as_str()), ("あ", "200 http://example.com/a - text=true"));

    // 扱えない圧縮、壊れた圧縮、途中で切れた圧縮
    let br = response("200 OK\r\nContent-Encoding: br", b"xx");
    assert_eq!(run(get("http://example.com/"), &[&[&br]], usize::MAX).error, Some(LoadError::ContentEncoding));
    let twice = response("200 OK\r\nContent-Encoding: gzip, gzip", b"xx");
    assert_eq!(run(get("http://example.com/"), &[&[&twice]], usize::MAX).error, Some(LoadError::ContentEncoding));
    let bad = response("200 OK\r\nContent-Encoding: gzip", b"not gzip at all");
    assert_eq!(
        run_all_ways(|| get("http://example.com/"), &[&[&bad]]).error,
        Some(LoadError::Inflate(InflateError::Header))
    );
    let full = gzip(b"hello");
    let cut = response("200 OK\r\nContent-Encoding: gzip", &full[..full.len() - 3]);
    let out = run_all_ways(|| get("http://example.com/"), &[&[&cut]]);
    assert_eq!((out.text.as_str(), out.error), ("hello", Some(LoadError::Inflate(InflateError::Truncated))));
    // 本文のない応答は、圧縮の指定があっても誤りにしない
    let empty = b"HTTP/1.1 304 Not Modified\r\nContent-Encoding: gzip\r\n\r\n";
    assert_eq!(run(get("http://example.com/"), &[&[empty]], usize::MAX).error, None);
    // deflate は zlib つきでも、なしでも読む
    let raw = [0x4B, 0x4C, 0x4A, 0x06, 0x00];
    let zlib = [0x78, 0x9C, 0x4B, 0x4C, 0x4A, 0x06, 0x00, 0x02, 0x4D, 0x01, 0x27];
    for body in [&raw[..], &zlib[..]] {
        let page = response("200 OK\r\nContent-Encoding: deflate", body);
        assert_eq!(run_all_ways(|| get("http://example.com/"), &[&[&page]]).text, "abc");
    }
}

#[test]
fn redirects() {
    let moved = response("301 Moved Permanently\r\nLocation: /new?x=1", b"moved");
    let page = response("200 OK", b"done");
    // 同じ相手へのリダイレクトは、接続をそのまま使う
    let out = run_all_ways(|| get("http://example.com/old#frag"), &[&[&moved, &page]]);
    assert_eq!(out.log, ["connect example.com:80", "GET /old HTTP/1.1", "GET /new?x=1 HTTP/1.1"]);
    assert_eq!(
        out.heads,
        ["301 -> http://example.com/new?x=1#frag", "200 http://example.com/new?x=1#frag - text=true"]
    );
    assert_eq!((out.text.as_str(), out.url.as_str()), ("done", "http://example.com/new?x=1#frag"));

    // 別の相手へはつなぎ直す。接続を閉じる応答のあともつなぎ直す
    let away = response("302 Found\r\nLocation: https://other.example/", b"");
    let out = run_all_ways(|| get("http://example.com/"), &[&[&away], &[&page]]);
    assert_eq!(
        out.log,
        ["connect example.com:80", "GET / HTTP/1.1", "connect other.example:443 tls", "GET / HTTP/1.1"]
    );
    let closing = response("302 Found\r\nLocation: /b\r\nConnection: close", b"");
    let out = run_all_ways(|| get("http://example.com/a"), &[&[&closing], &[&page]]);
    assert_eq!(out.log, ["connect example.com:80", "GET /a HTTP/1.1", "connect example.com:80", "GET /b HTTP/1.1"]);
    // 本文が大きいリダイレクトは、読み捨てずにつなぎ直す
    let big = response("302 Found\r\nLocation: /b", &vec![b'x'; 100_000]);
    let out = run(get("http://example.com/a"), &[&[&big], &[&page]], 4096);
    assert_eq!((out.log.len(), out.text.as_str()), (4, "done"));
    // 長さの分からない本文（接続が閉じるまで）のリダイレクト
    let open: &[u8] = b"HTTP/1.1 302 Found\r\nLocation: /b\r\n\r\nbody until close";
    let out = run_all_ways(|| get("http://example.com/a"), &[&[open], &[&page]]);
    assert_eq!((out.log.len(), out.text.as_str(), out.error), (4, "done", None));

    // Location のない 3xx と、リダイレクトでない 3xx は、そのまま最終の応答
    let plain = response("302 Found", b"no location");
    assert_eq!(run(get("http://example.com/"), &[&[&plain]], usize::MAX).text, "no location");
    let multiple = response("300 Multiple Choices\r\nLocation: /x", b"choices");
    assert_eq!(run(get("http://example.com/"), &[&[&multiple]], usize::MAX).text, "choices");

    // 回数の上限
    let again = response("302 Found\r\nLocation: /loop", b"");
    let forever: Vec<&[u8]> = vec![&again; 100];
    let out = run(get("http://example.com/"), &[&forever], usize::MAX);
    assert_eq!((out.error, out.sent.len()), (Some(LoadError::TooManyRedirects), 21));
    let mut loader = get("http://example.com/");
    loader.max_redirects = 2;
    assert_eq!(run(loader, &[&forever], usize::MAX).sent.len(), 3);

    // 追わない設定では、3xx をそのまま返す
    let mut loader = get("http://example.com/");
    loader.follow_redirects = false;
    let moved = response("302 Found\r\nLocation: /next", b"moved");
    let out = run(loader, &[&[&moved]], usize::MAX);
    assert_eq!((out.sent.len(), out.text.as_str(), out.url.as_str()), (1, "moved", "http://example.com/"));
    assert!(out.heads[0].starts_with("302 http://example.com/"), "{:?}", out.heads);

    // http・https 以外へは進まない。壊れた Location は誤り
    for (location, error) in [
        ("data:text/html,x", LoadError::Scheme),
        ("file:///etc/passwd", LoadError::Scheme),
        ("javascript:alert(1)", LoadError::Scheme),
        ("http://[bad/", LoadError::Url(fetch::url::UrlError::Host)),
    ] {
        let to = response(&format!("302 Found\r\nLocation: {location}"), b"");
        assert_eq!(run(get("http://example.com/"), &[&[&to]], usize::MAX).error, Some(error), "{location}");
    }
}

#[test]
fn redirect_methods() {
    let post = || {
        let mut request = Request::new("POST", Url::parse("http://example.com/form", None).unwrap());
        request.headers.set("Content-Type", b"application/x-www-form-urlencoded");
        request.headers.set("Authorization", b"Basic xxx");
        request.body = b"a=1".to_vec();
        Loader::with_request(request)
    };
    let page = response("200 OK", b"ok");
    for (status, method) in [(301, "GET"), (302, "GET"), (303, "GET"), (307, "POST"), (308, "POST")] {
        let to = response(&format!("{status} X\r\nLocation: /next"), b"");
        let out = run(post(), &[&[&to, &page]], usize::MAX);
        assert_eq!(out.log[2], format!("{method} /next HTTP/1.1"), "{status}");
        let sent = String::from_utf8_lossy(&out.sent[1]).into_owned();
        // GET に変わったら本文とその説明は送らない。同じ相手なので認証は残る
        assert_eq!(sent.ends_with("\r\n\r\na=1"), method == "POST", "{status}");
        assert_eq!(sent.contains("Content-Type"), method == "POST", "{status}");
        assert!(sent.contains("Authorization: Basic xxx"), "{status}");
    }
    // 別の相手へは認証を持ち越さない
    let to = response("307 X\r\nLocation: http://other.example/next", b"");
    let out = run(post(), &[&[&to], &[&page]], usize::MAX);
    let sent = String::from_utf8_lossy(&out.sent[1]).into_owned();
    assert!(sent.starts_with("POST /next HTTP/1.1\r\nHost: other.example\r\n") && !sent.contains("Authorization"));
    // HEAD は 303 でも HEAD のまま。本文は読まない
    let head = || Loader::with_request(Request::new("HEAD", Url::parse("http://example.com/", None).unwrap()));
    let to: &[u8] = b"HTTP/1.1 303 See Other\r\nLocation: /next\r\nContent-Length: 10\r\n\r\n";
    let last: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n";
    let out = run_all_ways(head, &[&[to, last]]);
    assert_eq!((out.log[2].as_str(), out.error, out.text.as_str()), ("HEAD /next HTTP/1.1", None, ""));
}

#[test]
fn request_hook_and_reuse() {
    // リダイレクトのたびに、次のリクエストへヘッダを足せる
    let moved = response("302 Found\r\nLocation: /b\r\nSet-Cookie: id=7", b"");
    let page = response("200 OK", b"ok");
    let mut loader = get("http://example.com/a");
    loader.request_mut().headers.set("Cookie", b"first=1");
    let mut cookie = None;
    let mut sent = Vec::new();
    let mut replies = [&moved[..], &page[..]].into_iter();
    loop {
        let mut sink = |event: Event| {
            if let Event::Redirect { response, .. } = event {
                cookie = response.headers.get_str("set-cookie").map(str::to_string);
            }
        };
        match loader.step(&mut sink) {
            Step::Connect { .. } => {}
            Step::Send(data) => sent.push(String::from_utf8_lossy(data).into_owned()),
            Step::Recv => {
                loader.feed(replies.next().unwrap(), &mut sink);
                if let Some(cookie) = cookie.take() {
                    loader.request_mut().headers.set("Cookie", cookie.as_bytes());
                }
            }
            Step::Done => break,
            Step::Failed(e) => panic!("{e:?}"),
        }
    }
    assert!(
        sent[0].contains("Cookie: first=1\r\n") && sent[1].contains("Cookie: id=7\r\n") && !sent[1].contains("first")
    );
    assert!(loader.reusable());
    assert_eq!(loader.response().unwrap().status, 200);

    // 使い回した接続が切れていたら、つなぎ直して送り直す（1 回だけ）
    let out = run(get("http://example.com/a"), &[&[&moved], &[&page]], usize::MAX);
    assert_eq!(
        out.log,
        ["connect example.com:80", "GET /a HTTP/1.1", "GET /b HTTP/1.1", "connect example.com:80", "GET /b HTTP/1.1"]
    );
    assert_eq!((out.text.as_str(), out.error), ("ok", None));
    let out = run(get("http://example.com/a"), &[&[&moved], &[]], usize::MAX);
    assert_eq!(out.error, Some(LoadError::Http(HttpError::Closed)));
    // 最初の接続で何も返らなければ、そのまま誤り
    let out = run(get("http://example.com/a"), &[&[]], usize::MAX);
    assert_eq!((out.error, out.log.len()), (Some(LoadError::Http(HttpError::Closed)), 2));
}

#[test]
fn reuse_across_loaders() {
    let page = response("200 OK", b"ok");
    let reuse = |url: &str| {
        let mut loader = get(url);
        loader.reuse(false, "example.com", 80);
        loader
    };
    // 同じ相手なら、つながずに送る
    let out = run_on(reuse("http://example.com/a"), &[&[&page]], usize::MAX, 0);
    assert_eq!((out.log.as_slice(), out.text.as_str()), (&["GET /a HTTP/1.1".to_string()][..], "ok"));
    // 相手が違えば、つなぎ直す
    let out = run_on(reuse("https://example.com/a"), &[&[], &[&page]], usize::MAX, 0);
    assert_eq!(out.log, ["connect example.com:443 tls", "GET /a HTTP/1.1"]);
    // 引き継いだ接続が切れていたら、つなぎ直して送り直す
    let out = run_on(reuse("http://example.com/a"), &[&[], &[&page]], usize::MAX, 0);
    assert_eq!(out.log, ["GET /a HTTP/1.1", "connect example.com:80", "GET /a HTTP/1.1"]);
    assert_eq!((out.text.as_str(), out.error), ("ok", None));
}

#[test]
fn limits_and_errors() {
    let mut loader = get("http://example.com/");
    loader.max_body = 10;
    let out = run(loader, &[&[&response("200 OK", b"0123456789A")]], 4);
    // 上限までは渡す
    assert_eq!((out.error, out.text.as_str()), (Some(LoadError::TooLarge), "0123456789"));
    // 展開後の大きさで数える
    let mut loader = get("http://example.com/");
    loader.max_body = 1000;
    let bomb = response("200 OK\r\nContent-Encoding: gzip", &gzip(&[b'a'; 5000]));
    assert_eq!(run(loader, &[&[&bomb]], usize::MAX).error, Some(LoadError::TooLarge));

    for url in ["ftp://example.com/", "file:///a", "about:blank", "javascript:1", "ws://example.com/"] {
        let out = run(get(url), &[], usize::MAX);
        assert_eq!((out.error, out.log.len()), (Some(LoadError::Scheme), 0), "{url}");
    }
    let out = run(get("http://example.com/"), &[&[b"SSH-2.0-OpenSSH\r\n\r\n"]], usize::MAX);
    assert_eq!(out.error, Some(LoadError::Http(HttpError::StatusLine)));
    let out = run(get("http://example.com/"), &[&[b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort"]], usize::MAX);
    assert_eq!((out.error, out.text.as_str()), (Some(LoadError::Http(HttpError::Truncated)), "short"));
}

#[test]
fn data_urls() {
    let out = run(get("data:text/html;charset=utf-8,%3Cp%3E%E3%81%82#frag"), &[], usize::MAX);
    assert_eq!(out.heads, ["0 data:text/html;charset=utf-8,%3Cp%3E%E3%81%82#frag text/html text=true"]);
    assert_eq!((out.text.as_str(), out.error, out.log.len()), ("<p>あ", None, 0));
    let out = run(get("data:image/png;base64,iVBORw0KGgo="), &[], usize::MAX);
    assert_eq!(
        (out.bytes.as_slice(), out.heads[0].as_str()),
        (&b"\x89PNG\r\n\x1a\n"[..], "0 data:image/png;base64,iVBORw0KGgo= image/png text=false")
    );
    let out = run(get("data:;charset=shift_jis;base64,gqA="), &[], usize::MAX);
    assert_eq!((out.text.as_str(), out.encoding), ("あ", Some(Encoding::ShiftJis)));
    assert_eq!(run(get("data:text/plain"), &[], usize::MAX).error, Some(LoadError::DataUrl));
    assert_eq!(run(get("data:;base64,a"), &[], usize::MAX).error, Some(LoadError::DataUrl));
}

#[test]
fn wpt_data_urls() {
    let Some(src) = common::text("wpt/data-urls.json") else { return };
    let (mut total, mut passed) = (0, 0);
    for case in Json::parse(&src).array() {
        let [input, mime, rest @ ..] = case.array() else { panic!() };
        let input = input.str().unwrap();
        total += 1;
        let got = Url::parse(input, None).ok().and_then(|url| data_url::decode(&url));
        let ok = match (&got, mime.str()) {
            (None, None) => true,
            (Some(data), Some(mime)) => {
                // 種類と charset だけを比べる（ほかのパラメータは持たない）
                let expect = fetch::http::ContentType::parse(mime.as_bytes()).unwrap();
                data.content_type == expect && Some(&data.body) == rest[0].bytes().as_ref()
            }
            _ => false,
        };
        if ok {
            passed += 1;
        } else {
            common::note(&format!("data-urls: {input:?}: got {got:?}, expected {mime:?}"));
        }
    }
    common::note(&format!("wpt data-urls: {passed}/{total}"));
    assert_eq!(passed, total);

    let Some(src) = common::text("wpt/base64.json") else { return };
    let cases = Json::parse(&src);
    for case in cases.array() {
        let [input, expect] = case.array() else { panic!() };
        let input = input.str().unwrap();
        assert_eq!(data_url::base64(input.as_bytes()), expect.bytes(), "{input:?}");
    }
    common::note(&format!("wpt base64: {0}/{0}", cases.array().len()));
}

#[test]
fn real_servers() {
    let names: Vec<String> = common::list("http").into_iter().filter(|n| n.ends_with(".raw")).collect();
    for name in &names {
        if name == "redirect.raw" {
            continue;
        }
        let raw = common::data(&format!("http/{name}")).unwrap();
        let expect = common::data(&format!("http/{}.expect", name.trim_end_matches(".raw"))).unwrap();
        // バイト列のまま受け取る
        let bytes = || {
            let mut loader = get("https://example.com/");
            loader.body_mode = BodyMode::Bytes;
            loader
        };
        for step in [usize::MAX, 16 * 1024, 1447] {
            let out = run(bytes(), &[&[&raw]], step);
            assert!(out.error.is_none() && out.bytes == expect, "{name} in steps of {step}");
        }
        // 文字として受け取る。期待する文字コードで変換したものと同じになる
        let whole = run(get("https://example.com/"), &[&[&raw]], usize::MAX);
        let encoding = whole.encoding.unwrap();
        let mut text = String::new();
        let mut decoder = Decoder::new(encoding);
        decoder.feed(&expect, &mut |s| text.push_str(s));
        decoder.finish(&mut |s| text.push_str(s));
        assert!(whole.error.is_none() && whole.text == text, "{name}");
        for step in [16 * 1024, 1447, 1] {
            assert!(run(get("https://example.com/"), &[&[&raw]], step) == whole, "{name} as text in steps of {step}");
        }
        common::note(&format!("real server {name}: {} -> {} bytes of text", encoding.name(), text.len()));
        match name.as_str() {
            "aozora.raw" => assert!(encoding == Encoding::ShiftJis && text.contains("吾輩は猫である")),
            "iij.raw" => assert_eq!(encoding, Encoding::Windows1252),
            _ => assert_eq!(encoding, Encoding::Utf8),
        }
    }
    // リダイレクトの応答から、次の応答へ
    let (Some(first), Some(second)) = (common::data("http/redirect.raw"), common::data("http/w3.raw")) else { return };
    let out = run_all_ways(|| get("http://www.w3.org/"), &[&[&first], &[&second]]);
    assert_eq!(out.log, ["connect www.w3.org:80", "GET / HTTP/1.1", "connect www.w3.org:443 tls", "GET / HTTP/1.1"]);
    assert_eq!((out.url.as_str(), out.error), ("https://www.w3.org/", None));
    assert!(out.text.contains("World Wide Web Consortium"));
}

#[test]
fn garbage() {
    let mut rng = Rng(123);
    let mut page = response(
        "200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip",
        &gzip("<meta charset=euc-jp>\u{3042}".as_bytes()),
    );
    page.extend_from_slice(&response("302 Found\r\nLocation: /x", b"abc"));
    for round in 0..20_000 {
        let data = if round % 2 == 0 {
            let len = rng.below(300);
            rng.bytes(len)
        } else {
            let mut data = page.clone();
            for _ in 0..rng.below(4) + 1 {
                let at = rng.below(data.len());
                data[at] = rng.next() as u8;
            }
            data
        };
        let whole = run(get("http://example.com/"), &[&[&data, &data], &[&data]], usize::MAX);
        let step = rng.below(20) + 1;
        assert_eq!(run(get("http://example.com/"), &[&[&data, &data], &[&data]], step), whole, "{data:?}");
    }
}
