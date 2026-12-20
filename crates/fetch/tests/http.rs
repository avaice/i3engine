// HTTP のリクエストの組み立てと、レスポンスの解析

mod common;

use common::{Json, Rng, random_chunks};
use fetch::Url;
use fetch::http::{ContentType, Event, HttpError, Request, ResponseParser};
use fetch::inflate::{Format, Inflate};

/// 解析して分かったことを文字列の並びにしたもの。区切り方を変えても同じになるはず
#[derive(Debug, PartialEq, Clone, Default)]
struct Parsed {
    responses: Vec<String>,
    bodies: Vec<Vec<u8>>,
    error: Option<HttpError>,
    /// 最後の応答のあとに残ったバイト数
    rest: usize,
}

/// 同じ接続に続けて届く応答を、終わりまで読む。`heads` は各応答が HEAD へのものか
fn parse_chunks(chunks: &[&[u8]], heads: &[bool], close: bool) -> Parsed {
    let mut out = Parsed::default();
    let mut index = 0;
    let mut parser = ResponseParser::new(heads.first().copied().unwrap_or(false));
    let mut body = Vec::new();
    let mut started = false;
    let end = |parser: &ResponseParser, body: &mut Vec<u8>, out: &mut Parsed| {
        let r = parser.response().unwrap();
        let mut text = format!("HTTP/1.{} {} {:?}", r.minor, r.status, r.reason());
        for (name, value) in r.headers.iter() {
            text += &format!("\n{name}: {}", String::from_utf8_lossy(value));
        }
        for (name, value) in parser.trailers().iter() {
            text += &format!("\ntrailer {name}: {}", String::from_utf8_lossy(value));
        }
        text += &format!("\nreusable: {}", parser.reusable());
        out.responses.push(text);
        out.bodies.push(std::mem::take(body));
    };
    for (n, chunk) in chunks.iter().enumerate() {
        let mut data = *chunk;
        loop {
            match parser.feed(data) {
                Err(e) => {
                    out.error = Some(e);
                    return out;
                }
                Ok((used, event)) => {
                    data = &data[used..];
                    match event {
                        Event::NeedMore => {
                            assert!(data.is_empty());
                            break;
                        }
                        Event::Head => started = true,
                        Event::Body(part) => body.extend_from_slice(part),
                        Event::End => {
                            end(&parser, &mut body, &mut out);
                            started = false;
                            index += 1;
                            if !parser.reusable() || index == heads.len() {
                                out.rest = data.len() + chunks[n + 1..].iter().map(|c| c.len()).sum::<usize>();
                                return out;
                            }
                            parser = ResponseParser::new(heads[index]);
                        }
                    }
                }
            }
        }
    }
    if close {
        match parser.finish() {
            Ok(()) if started => end(&parser, &mut body, &mut out),
            Ok(()) => {}
            Err(e) => out.error = Some(e),
        }
    }
    out
}

/// 一度に渡しても、1 バイトずつでも、乱数で区切っても同じ結果になることを確かめて返す
fn parse_all_ways(data: &[u8], heads: &[bool], close: bool) -> Parsed {
    let whole = parse_chunks(&[data], heads, close);
    let single: Vec<&[u8]> = data.chunks(1).collect();
    assert_eq!(parse_chunks(&single, heads, close), whole, "1 byte at a time");
    let mut rng = Rng(data.len() as u64 + 3);
    for max in [2, 5, 40, 3000] {
        assert_eq!(parse_chunks(&random_chunks(data, &mut rng, max), heads, close), whole, "chunks up to {max}");
    }
    if data.len() <= 2000 {
        for cut in 0..=data.len() {
            assert_eq!(parse_chunks(&[&data[..cut], &data[cut..]], heads, close), whole, "cut at {cut}");
        }
    }
    whole
}

fn one(data: &[u8]) -> Parsed {
    parse_all_ways(data, &[false], true)
}

#[test]
fn request() {
    let url = Url::parse("http://example.com/a/b?q=1#frag", None).unwrap();
    let mut out = Vec::new();
    Request::get(url.clone()).write(&mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "GET /a/b?q=1 HTTP/1.1\r\nHost: example.com\r\nUser-Agent: Mozilla/5.0 (Kingy; x86_64) Kingy/0.1\r\n\
         Accept: */*\r\nAccept-Encoding: gzip, deflate\r\nConnection: keep-alive\r\n\r\n"
    );

    let mut request = Request::new("POST", Url::parse("https://[::1]:8443", None).unwrap());
    request.headers.set("user-agent", b"test");
    request.headers.remove("ACCEPT");
    request.headers.append("Cookie", b"a=1");
    request.headers.append("Cookie", b"b=2");
    // 改行を混ぜてヘッダを増やすことはできない
    assert!(request.headers.append("X-Evil", b"1\r\nInjected: yes"));
    assert!(!request.headers.append("Bad Name", b"x"));
    assert!(!request.headers.append("Bad\r\nName", b"x"));
    request.body = b"hello".to_vec();
    let mut out = Vec::new();
    request.write(&mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "POST / HTTP/1.1\r\nHost: [::1]:8443\r\nAccept-Encoding: gzip, deflate\r\nConnection: keep-alive\r\n\
         user-agent: test\r\nCookie: a=1\r\nCookie: b=2\r\nX-Evil: 1Injected: yes\r\nContent-Length: 5\r\n\r\nhello"
    );
    assert_eq!(request.headers.get_all("cookie").collect::<Vec<_>>(), [b"a=1", b"b=2"]);
    assert_eq!(request.headers.get_str("COOKIE"), Some("a=1"));
}

#[test]
fn content_length() {
    let p = one(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello");
    assert_eq!(p.responses, ["HTTP/1.1 200 \"OK\"\nContent-Type: text/plain\nContent-Length: 5\nreusable: true"]);
    assert_eq!(p.bodies, [b"hello"]);
    assert_eq!(p.error, None);
    // 長さ 0、説明なしのステータス行、LF だけの改行、先頭の空行
    let p = one(b"\r\nHTTP/1.0 404\nContent-Length: 0\nConnection: Keep-Alive\n\n");
    assert_eq!(p.responses, ["HTTP/1.0 404 \"\"\nContent-Length: 0\nConnection: Keep-Alive\nreusable: true"]);
    assert_eq!(p.bodies, [b""]);
    // 同じ値の重複は許す。食い違いと数でないものは誤り
    assert_eq!(one(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2, 2\r\n\r\nok").bodies, [b"ok"]);
    for bad in ["2\r\nContent-Length: 3", "-1", "1e3", "", "0x10", "99999999999999999999999"] {
        let data = format!("HTTP/1.1 200 OK\r\nContent-Length: {bad}\r\n\r\nxx");
        assert_eq!(one(data.as_bytes()).error, Some(HttpError::ContentLength), "{bad}");
    }
    // 途中で閉じた
    assert_eq!(one(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello").error, Some(HttpError::Truncated));
    assert_eq!(one(b"HTTP/1.1 200 OK\r\nContent-Len").error, Some(HttpError::Truncated));
    assert_eq!(one(b"").error, Some(HttpError::Closed));
}

#[test]
fn chunked() {
    let p = one(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
          5\r\nhello\r\n1;ext=1;other=\"x\"\r\n,\r\n00006 \r\n world\r\n0\r\nExpires: never\r\nX-Sum:  1 \r\n\r\n");
    assert_eq!(
        p.responses,
        ["HTTP/1.1 200 \"OK\"\nTransfer-Encoding: chunked\ntrailer Expires: never\ntrailer X-Sum: 1\nreusable: true"]
    );
    assert_eq!(p.bodies, [b"hello, world"]);
    assert_eq!((p.error, p.rest), (None, 0));
    // トレーラなし、LF だけ、大文字の 16 進
    let p = one(b"HTTP/1.1 200 OK\nTransfer-Encoding: gzip, chunked\n\nA\n0123456789\n0\n\n");
    assert_eq!(p.bodies, [b"0123456789"]);
    // chunked が最後でなければ、接続が閉じるまでが本文
    let p = one(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, gzip\r\n\r\n5\r\nhello");
    assert_eq!(p.bodies, [b"5\r\nhello"]);
    assert!(p.responses[0].ends_with("reusable: false"));
    // Content-Length と両方あれば chunked として読み、接続は使い回さない
    let p = one(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n");
    assert_eq!(p.bodies, [b"ok"]);
    assert!(p.responses[0].ends_with("reusable: false"));

    let chunked = |body: &str| one(format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{body}").as_bytes());
    for bad in
        ["\r\n", "g\r\n", "-1\r\n", "5\r\nhelloXX", "5\r\nhello\r\nzz", ";x\r\n", "11111111111111111\r\n", "0x5\r\n"]
    {
        assert_eq!(chunked(bad).error, Some(HttpError::Chunk), "{bad:?}");
    }
    for cut in ["", "5", "5\r\nhel", "5\r\nhello", "5\r\nhello\r\n", "5\r\nhello\r\n0\r\n", "0\r\nA: b\r\n"] {
        assert_eq!(chunked(cut).error, Some(HttpError::Truncated), "{cut:?}");
    }
    // 巨大なチャンク長は、届いた分だけ本文として渡して続きを待つ
    let p = chunked("ffffffffffffffff\r\nabc");
    assert_eq!((p.bodies.len(), p.error), (0, Some(HttpError::Truncated)));
    // 終わらない拡張とトレーラは上限で止める
    assert_eq!(chunked(&format!("5;{}", "x".repeat(5000))).error, Some(HttpError::Chunk));
    assert_eq!(chunked(&format!("0\r\n{}", "A: b\r\n".repeat(20000))).error, Some(HttpError::HeadTooLarge));
}

#[test]
fn until_close_and_no_body() {
    let p = one(b"HTTP/1.1 200 OK\r\nServer: x\r\n\r\nall of this\r\nis body");
    assert_eq!(p.responses, ["HTTP/1.1 200 \"OK\"\nServer: x\nreusable: false"]);
    assert_eq!(p.bodies, [b"all of this\r\nis body"]);
    // 閉じるまでは終わらない
    let open = parse_all_ways(b"HTTP/1.1 200 OK\r\n\r\nbody", &[false], false);
    assert_eq!((open.responses.len(), open.error), (0, None));

    // 本文のないステータス。Content-Length があっても本文は続かない
    for status in ["204 No Content", "304 Not Modified"] {
        let data =
            format!("HTTP/1.1 {status}\r\nContent-Length: 100\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        let p = parse_all_ways(data.as_bytes(), &[false, false], true);
        assert_eq!(p.bodies, [b"".to_vec(), b"ok".to_vec()], "{status}");
    }
    // HEAD への応答
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let p = parse_all_ways(data, &[true, true], true);
    assert_eq!(p.bodies, [b"", b""]);
    assert_eq!(p.rest, 0);
    // 1xx は読み捨てて、次の応答を待つ
    let p = one(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </a.css>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
    assert_eq!(p.responses, ["HTTP/1.1 200 \"OK\"\nContent-Length: 2\nreusable: true"]);
    assert_eq!(p.bodies, [b"ok"]);
}

#[test]
fn keep_alive() {
    let reusable = |head: &str| {
        let p = one(format!("{head}\r\nContent-Length: 0\r\n\r\n").as_bytes());
        p.responses[0].ends_with("reusable: true")
    };
    assert!(reusable("HTTP/1.1 200 OK"));
    assert!(reusable("HTTP/1.1 200 OK\r\nConnection: keep-alive"));
    assert!(!reusable("HTTP/1.1 200 OK\r\nConnection: close"));
    assert!(!reusable("HTTP/1.1 200 OK\r\nConnection: Upgrade, CLOSE"));
    assert!(!reusable("HTTP/1.0 200 OK"));
    assert!(reusable("HTTP/1.0 200 OK\r\nConnection: Keep-Alive"));

    // 同じ接続に続けて届いた応答を切り分ける
    let data = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\noneHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\ntwo\r\n0\r\n\r\n\
                 HTTP/1.1 404 Not Found\r\nContent-Length: 5\r\nConnection: close\r\n\r\nthreeHTTP/1.1 200 never read";
    let p = parse_all_ways(data, &[false; 4], true);
    assert_eq!(p.bodies, [b"one".to_vec(), b"two".to_vec(), b"three".to_vec()]);
    assert_eq!(p.rest, "HTTP/1.1 200 never read".len());
}

#[test]
fn headers() {
    let p = one(
        b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\nset-cookie: b=2\r\nX-Folded: one\r\n  two\r\n\tthree  \r\nno colon here\r\n\
          Bad Name: x\r\n: empty\r\nX-Empty:\r\nX-Spaces :   v  \r\nX-Bytes: caf\xE9\r\nContent-Length: 0\r\n\r\n",
    );
    assert_eq!(
        p.responses[0],
        "HTTP/1.1 200 \"OK\"\nSet-Cookie: a=1\nset-cookie: b=2\nX-Folded: one    two   three\nX-Empty: \nX-Spaces: v\n\
         X-Bytes: caf\u{FFFD}\nContent-Length: 0\nreusable: true"
    );
    let mut parser = ResponseParser::new(false);
    let data = b"HTTP/1.1 301 Moved Permanently\r\nLocation: /caf\xC3\xA9?x=\xE9#top\r\nSET-COOKIE: a\r\nSet-Cookie: b\r\n\r\n";
    assert_eq!(parser.feed(data), Ok((data.len(), Event::Head)));
    let response = parser.response().unwrap();
    assert_eq!(response.headers.get_all("set-cookie").collect::<Vec<_>>(), [b"a", b"b"]);
    assert_eq!(response.headers.get("location"), Some(&b"/caf\xC3\xA9?x=\xE9#top"[..]));
    assert_eq!(response.headers.get_str("location"), None);
    assert!(response.headers.contains("LOCATION") && !response.headers.contains("Locatio"));
    // Location は、基準の URL に対して解決する。フラグメントがなければ引き継ぐ
    let base = Url::parse("http://example.com/dir/page#frag", None).unwrap();
    assert_eq!(response.redirect(&base).unwrap().unwrap().as_str(), "http://example.com/caf%C3%A9?x=%E9#top");
    let mut parser = ResponseParser::new(false);
    parser.feed(b"HTTP/1.1 302 Found\r\nLocation: other?x\r\n\r\n").unwrap();
    assert_eq!(
        parser.response().unwrap().redirect(&base).unwrap().unwrap().as_str(),
        "http://example.com/dir/other?x#frag"
    );
    let mut parser = ResponseParser::new(false);
    parser.feed(b"HTTP/1.1 200 OK\r\nLocation: other\r\n\r\n").unwrap();
    assert!(parser.response().unwrap().redirect(&base).is_none());
}

#[test]
fn bad_heads() {
    for bad in [
        "HTTP/2 200 OK\r\n\r\n",
        "HTP/1.1 200 OK\r\n\r\n",
        "HTTP/1.1 20 OK\r\n\r\n",
        "HTTP/1.1 2000 OK\r\n\r\n",
        "HTTP/1.1 OK\r\n\r\n",
        "<html>\n\n",
        "HTTP/1.1  \r\n\r\n",
        "HTTP/1.1 099 x\r\n\r\n",
        "\0\0\0\n\n",
    ] {
        assert_eq!(one(bad.as_bytes()).error, Some(HttpError::StatusLine), "{bad:?}");
    }
    // 終わらないヘッダ
    let mut parser = ResponseParser::new(false);
    let mut result = parser.feed(b"HTTP/1.1 200 OK\r\n");
    let mut fed = 0;
    while result.is_ok() {
        result =
            parser.feed(b"X-Padding: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n");
        fed += 1;
        assert!(fed < 10_000);
    }
    assert_eq!(result, Err(HttpError::HeadTooLarge));
    let mut parser = ResponseParser::new(false);
    let mut result = Ok((0, Event::NeedMore));
    for _ in 0..1000 {
        result = parser.feed(&[b'a'; 1000]);
        if result.is_err() {
            break;
        }
    }
    assert_eq!(result, Err(HttpError::HeadTooLarge));
    // 行数の上限
    let many = format!("HTTP/1.1 200 OK\r\n{}\r\n", "A: b\r\n".repeat(1025));
    assert_eq!(one(many.as_bytes()).error, Some(HttpError::HeadTooLarge));
    // 誤りのあとは同じ誤りを返す
    let mut parser = ResponseParser::new(false);
    assert_eq!(parser.feed(b"nope\r\n\r\n"), Err(HttpError::StatusLine));
    assert_eq!(parser.feed(b"HTTP/1.1 200 OK\r\n\r\n"), Err(HttpError::StatusLine));
    assert_eq!(parser.finish(), Err(HttpError::StatusLine));
}

#[test]
fn content_type() {
    let ct = |s: &str| ContentType::parse(s.as_bytes());
    let full = |essence: &str, charset: Option<&str>| {
        Some(ContentType { essence: essence.into(), charset: charset.map(Into::into) })
    };
    assert_eq!(ct("text/html"), full("text/html", None));
    assert_eq!(ct(" Text/HTML ; Charset=Shift_JIS "), full("text/html", Some("Shift_JIS")));
    assert_eq!(ct("text/html;charset=\"utf-8\";x=y"), full("text/html", Some("utf-8")));
    assert_eq!(ct("text/html;charset=\"a\\\"b\""), full("text/html", Some("a\"b")));
    assert_eq!(ct("text/html; x=1; charset=euc-jp; charset=utf-8"), full("text/html", Some("euc-jp")));
    assert_eq!(ct("text/html;charset"), full("text/html", None));
    assert_eq!(ct("image/svg+xml"), full("image/svg+xml", None));
    for bad in ["", "text", "/html", "text/", "te xt/html", "text/ht ml", "text/html/x;", ";charset=utf-8"] {
        assert_eq!(ct(bad), None, "{bad:?}");
    }
    assert!(ct("text/html").unwrap().is_html() && ct("application/xhtml+xml").unwrap().is_html());
    assert!(
        ct("text/css").unwrap().is_text()
            && ct("application/json").unwrap().is_text()
            && ct("image/svg+xml").unwrap().is_text()
    );
    assert!(!ct("image/png").unwrap().is_text() && !ct("application/octet-stream").unwrap().is_text());
}

#[test]
fn wpt_mime_types() {
    // 種類と charset だけを比べる（ほかのパラメータは持たない）
    let Some(src) = common::text("wpt/mime-types.json") else { return };
    let (mut total, mut passed) = (0, 0);
    for case in Json::parse(&src).array() {
        let Some(input) = case.get("input").and_then(Json::str) else { continue };
        // 入力は 1 文字 = 1 バイト（U+00FF まで）
        if input.chars().any(|c| c as u32 > 0xFF) {
            continue;
        }
        let bytes: Vec<u8> = input.chars().map(|c| c as u8).collect();
        let got = ContentType::parse(&bytes);
        let expect = case.get("output").and_then(Json::str).map(|o| {
            let bytes: Vec<u8> = o.chars().map(|c| c as u32 as u8).collect();
            ContentType::parse(&bytes).expect(o)
        });
        total += 1;
        if got == expect {
            passed += 1;
        } else {
            common::note(&format!("mime-types: {input:?}: got {got:?}, expected {expect:?}"));
        }
    }
    common::note(&format!("wpt mime-types: {passed}/{total}"));
    assert_eq!(passed, total);
}

/// 実在のサーバーの生の応答を解析し、本文を展開して返す
fn decode_capture(raw: &[u8], step: usize) -> Vec<u8> {
    let mut parser = ResponseParser::new(false);
    let mut inflate: Option<Inflate> = None;
    let mut out = Vec::new();
    for chunk in raw.chunks(step) {
        let mut data = chunk;
        loop {
            let (used, event) = parser.feed(data).unwrap();
            data = &data[used..];
            match event {
                Event::NeedMore | Event::End => break,
                Event::Head => {
                    let response = parser.response().unwrap();
                    inflate = match response.headers.get_str("content-encoding") {
                        Some("gzip") => Some(Inflate::new(Format::Gzip)),
                        Some("deflate") => Some(Inflate::new(Format::Auto)),
                        _ => None,
                    };
                }
                Event::Body(part) => match &mut inflate {
                    Some(inflate) => {
                        inflate.feed(part, &mut |plain| out.extend_from_slice(plain)).unwrap();
                    }
                    None => out.extend_from_slice(part),
                },
            }
        }
    }
    parser.finish().unwrap();
    if let Some(inflate) = inflate {
        inflate.finish().unwrap();
    }
    out
}

#[test]
fn real_servers() {
    let names: Vec<String> = common::list("http").into_iter().filter(|n| n.ends_with(".raw")).collect();
    let mut summary = Vec::new();
    let mut same_as_curl = 0;
    for name in &names {
        let raw = common::data(&format!("http/{name}")).unwrap();
        let expect = common::data(&format!("http/{}.expect", name.trim_end_matches(".raw"))).unwrap();
        // curl は別の取得なので、内容が変わるページでは一致しない
        same_as_curl +=
            (common::data(&format!("http/{}.curl", name.trim_end_matches(".raw"))) == Some(expect.clone())) as usize;
        for step in [usize::MAX, 16 * 1024, 1447, 1] {
            assert!(decode_capture(&raw, step.min(raw.len())) == expect, "{name} in steps of {step}");
        }
        let mut parser = ResponseParser::new(false);
        parser.feed(&raw).unwrap();
        let response = parser.response().unwrap();
        let framing = if response.headers.contains("transfer-encoding") { "chunked" } else { "length" };
        let coding = response.headers.get_str("content-encoding").unwrap_or("identity");
        summary.push(format!(
            "{} {} {framing} {coding} {}B",
            name.trim_end_matches(".raw"),
            response.status,
            expect.len()
        ));
    }
    if !names.is_empty() {
        common::note(&format!(
            "real servers: {0}/{0} match the body decoded by Python, {same_as_curl} of them also match a separate curl fetch ({1})",
            names.len(),
            summary.join(", ")
        ));
    }
}

#[test]
fn garbage() {
    let mut rng = Rng(77);
    let valid: &[u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/html\r\n\r\n5\r\nhello\r\n3;x\r\nabc\r\n0\r\nT: 1\r\n\r\n";
    for round in 0..30_000 {
        // 乱数そのものと、正しい応答を少し壊したもの
        let data = if round % 2 == 0 {
            let len = rng.below(200);
            rng.bytes(len)
        } else {
            let mut data = valid.to_vec();
            for _ in 0..rng.below(4) + 1 {
                let at = rng.below(data.len());
                match rng.below(3) {
                    0 => data[at] = rng.next() as u8,
                    1 => {
                        data.remove(at);
                    }
                    _ => data.insert(at, b"\r\n:;0 fF"[rng.below(8)]),
                }
            }
            data
        };
        let whole = parse_chunks(&[&data], &[false, false], true);
        let cut = rng.below(data.len() + 1);
        assert_eq!(parse_chunks(&[&data[..cut], &data[cut..]], &[false, false], true), whole, "{data:?}");
        let single: Vec<&[u8]> = data.chunks(1).collect();
        assert_eq!(parse_chunks(&single, &[false, false], true), whole, "{data:?}");
    }
}
