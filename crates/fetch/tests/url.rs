// URL: 部分の取り出し、相対 URL の解決、日本語のホスト、壊れた入力

mod common;

use common::{Json, Rng};
use fetch::url::{self, Url, UrlError};

fn parse(s: &str) -> Url {
    Url::parse(s, None).unwrap()
}

#[test]
fn parts() {
    let u = parse("HTTPS://User:Pa%20ss@Example.COM:8443/a/./b/../c d?q=1 2#frag ment");
    assert_eq!(u.as_str(), "https://User:Pa%20ss@example.com:8443/a/c%20d?q=1%202#frag%20ment");
    assert_eq!((u.scheme(), u.username(), u.password()), ("https", "User", "Pa%20ss"));
    assert_eq!((u.host(), u.port(), u.port_or_default()), (Some("example.com"), Some(8443), Some(8443)));
    assert_eq!((u.path(), u.query(), u.fragment()), ("/a/c%20d", Some("q=1%202"), Some("frag%20ment")));
    assert_eq!(u.request_target(), "/a/c%20d?q=1%202");
    assert_eq!(u.without_fragment(), "https://User:Pa%20ss@example.com:8443/a/c%20d?q=1%202");
    assert!(u.is_special() && !u.has_opaque_path());

    let u = parse("http://example.com:80");
    assert_eq!((u.as_str(), u.port(), u.port_or_default(), u.path()), ("http://example.com/", None, Some(80), "/"));
    assert_eq!((u.query(), u.fragment(), u.username(), u.password()), (None, None, "", ""));
    let u = parse("http://example.com/?#");
    assert_eq!((u.query(), u.fragment(), u.request_target()), (Some(""), Some(""), "/?"));
    let u = parse("http://user@[::FFFF:1.2.3.4]/");
    assert_eq!((u.host(), u.username(), u.password()), (Some("[::ffff:102:304]"), "user", ""));
    let u = parse("http://0x7F.1/");
    assert_eq!(u.host(), Some("127.0.0.1"));

    let u = parse("data:text/html,<p>hi</p>#x");
    assert_eq!((u.scheme(), u.host(), u.path(), u.fragment()), ("data", None, "text/html,<p>hi</p>", Some("x")));
    assert!(u.has_opaque_path() && !u.is_special());
    let u = parse("about:blank");
    assert_eq!((u.scheme(), u.path(), u.host()), ("about", "blank", None));
    let u = parse("file:///C|/dir/../file.txt");
    assert_eq!((u.as_str(), u.host(), u.path()), ("file:///C:/file.txt", Some(""), "/C:/file.txt"));
    let u = parse("web+demo:/.//not-a-host/");
    assert_eq!((u.as_str(), u.path(), u.host()), ("web+demo:/.//not-a-host/", "//not-a-host/", None));
}

#[test]
fn relative() {
    let base = parse("http://example.com/a/b/c?q#f");
    for (input, expect) in [
        ("d", "http://example.com/a/b/d"),
        ("./d", "http://example.com/a/b/d"),
        ("../d", "http://example.com/a/d"),
        ("../../../../d", "http://example.com/d"),
        ("/d", "http://example.com/d"),
        ("//other.example/d", "http://other.example/d"),
        ("?x", "http://example.com/a/b/c?x"),
        ("#x", "http://example.com/a/b/c?q#x"),
        ("", "http://example.com/a/b/c?q"),
        ("https://x.example/", "https://x.example/"),
        ("http:d", "http://example.com/a/b/d"),
        ("  \n d\te \r", "http://example.com/a/b/de"),
        ("data:,x", "data:,x"),
        ("日本語.html", "http://example.com/a/b/%E6%97%A5%E6%9C%AC%E8%AA%9E.html"),
    ] {
        assert_eq!(base.join(input).unwrap().as_str(), expect, "{input:?}");
    }
    // <base href> のように、基準が別の基準から決まる
    let doc = parse("https://example.com/dir/page.html");
    let base = doc.join("../assets/").unwrap();
    assert_eq!(base.join("style.css").unwrap().as_str(), "https://example.com/assets/style.css");

    assert_eq!(Url::parse("page.html", None), Err(UrlError::Relative));
    assert_eq!(Url::parse("/", None), Err(UrlError::Relative));
    assert_eq!(parse("data:,x").join("y"), Err(UrlError::Relative));
    assert_eq!(parse("data:,x").join("#y").unwrap().as_str(), "data:,x#y");
    assert_eq!(parse("http://a/").join("http://[::1"), Err(UrlError::Host));
    assert_eq!(parse("http://a/").join("//b:99999/"), Err(UrlError::Port));
    assert_eq!(Url::parse(&format!("http://a/{}", "x".repeat(url::MAX_URL_LEN)), None), Err(UrlError::TooLong));

    let mut to = parse("http://b/x");
    to.inherit_fragment(&parse("http://a/#keep"));
    assert_eq!((to.as_str(), to.fragment()), ("http://b/x#keep", Some("keep")));
    let mut to = parse("http://b/x#own");
    to.inherit_fragment(&parse("http://a/#keep"));
    assert_eq!(to.as_str(), "http://b/x#own");
    assert!(parse("http://a:80/x").same_origin(&parse("http://a/y?z")));
    assert!(
        !parse("http://a/").same_origin(&parse("https://a/"))
            && !parse("http://a/").same_origin(&parse("http://a:81/"))
    );
}

#[test]
fn japanese_hosts() {
    // 期待値は Python の "…".encode("punycode") で作った
    for (host, expect) in [
        ("日本語.jp", "xn--wgv71a119e.jp"),
        ("ドメイン名例.jp", "xn--eckwd4c7cu47r2wf.jp"),
        ("はじめよう.みんな", "xn--p8j9a0d9c9a.xn--q9jyb4c"),
        ("東京都.example", "xn--1lqs71dym3a.example"),
        ("A日本.Example。JP", "xn--a-kn6bt1b.example.jp"),
        ("日本a-b.jp", "xn--a-b-s08fl0d.jp"),
        ("ひらがな々.jp", "xn--u6jwhmd4a1i.jp"),
        ("www.%E6%97%A5%E6%9C%AC%E8%AA%9E.jp", "www.xn--wgv71a119e.jp"),
    ] {
        assert_eq!(parse(&format!("https://{host}/")).host(), Some(expect), "{host}");
    }
    // 変換の表が要る文字は未対応
    for host in ["café.example", "Ａ.example", "ß.example", "日本語é.jp", "ｶﾅ.jp", "한국.kr", "か\u{3099}.jp"]
    {
        assert_eq!(Url::parse(&format!("https://{host}/"), None), Err(UrlError::Idna), "{host}");
    }
    assert_eq!(Url::parse("https://%FF.example/", None), Err(UrlError::Host));
}

#[test]
fn percent_encoding() {
    let mut out = String::new();
    url::percent_encode(&mut out, "a b/é?&=+\u{0}~".as_bytes(), url::COMPONENT);
    assert_eq!(out, "a%20b%2F%C3%A9%3F%26%3D%2B%00~");
    out.clear();
    url::percent_encode(&mut out, b"a b/?&\xFF", url::PATH);
    assert_eq!(out, "a%20b/%3F&%FF");
    assert_eq!(url::percent_decode(b"a%20b%2f%C3%A9%zz%4"), "a b/é%zz%4".as_bytes());
    assert_eq!(url::percent_decode(b"%"), b"%");
    assert_eq!(url::percent_decode(b"%41%4"), b"A%4");

    // WPT の percent-encoding.json のうち、UTF-8 の分
    let Some(src) = common::text("wpt/percent-encoding.json") else { return };
    let mut count = 0;
    for case in Json::parse(&src).array() {
        let (Some(input), Some(expect)) =
            (case.get("input").and_then(Json::str), case.get("output").and_then(|o| o.get("utf-8")))
        else {
            continue;
        };
        let u = parse(&format!("https://doesnotmatter.invalid/?{input}#{input}"));
        assert_eq!(u.query(), expect.str(), "{input:?}");
        assert_eq!(u.fragment(), expect.str(), "{input:?}");
        count += 1;
    }
    common::note(&format!("wpt percent-encoding (utf-8): {count}/{count}"));
}

#[test]
fn reparse_is_stable() {
    // 直列化したものを読み直すと、同じ URL になる
    let Some(src) = common::text("wpt/urltestdata.json") else { return };
    let mut count = 0;
    for case in Json::parse(&src).array() {
        let Some(input) = case.get("input").and_then(Json::str) else { continue };
        let base = case.get("base").and_then(Json::str).and_then(|b| Url::parse(b, None).ok());
        let Ok(first) = Url::parse(input, base.as_ref()) else { continue };
        let again = parse(first.as_str());
        assert_eq!(again.as_str(), first.as_str(), "{input:?}");
        assert_eq!(
            (again.host(), again.path(), again.query(), again.fragment()),
            (first.host(), first.path(), first.query(), first.fragment())
        );
        count += 1;
    }
    assert!(count > 600);
}

#[test]
fn garbage() {
    let mut rng = Rng(99);
    let alphabet: Vec<char> =
        "abc:/\\?#@[]%.0123456789xX|- \t\n日é\u{0}\u{7f}%2e%2E%41~&=+;'\"<>`{}^".chars().collect();
    let bases = [
        parse("http://example.com/a/b?c#d"),
        parse("file:///C:/dir/file"),
        parse("data:text/plain,x"),
        parse("foo://host/p"),
        parse("bar:/p/q"),
    ];
    let mut ok = 0;
    for round in 0..200_000 {
        let mut s = String::new();
        if round % 3 == 0 {
            s.push_str(["http://", "https:", "file:", "foo://", "//", "data:", "ws://[", "http://1."][rng.below(8)]);
        }
        for _ in 0..rng.below(24) {
            s.push(alphabet[rng.below(alphabet.len())]);
        }
        let base = (round % 2 == 0).then(|| &bases[rng.below(bases.len())]);
        if let Ok(first) = Url::parse(&s, base) {
            // 読み直しても変わらない
            match Url::parse(first.as_str(), None) {
                Ok(again) => assert_eq!(again.as_str(), first.as_str(), "{s:?} with base {base:?}"),
                Err(e) => panic!("{s:?} with base {base:?} gave {first}, which fails with {e:?}"),
            }
            // 各部分をつなぐと全体になる
            let mut joined = format!("{}:", first.scheme());
            if let Some(host) = first.host() {
                joined += "//";
                if !first.username().is_empty() || !first.password().is_empty() {
                    joined += first.username();
                    if !first.password().is_empty() {
                        joined += &format!(":{}", first.password());
                    }
                    joined += "@";
                }
                joined += host;
                if let Some(port) = first.port() {
                    joined += &format!(":{port}");
                }
            } else if first.path().starts_with("//") {
                joined += "/.";
            }
            joined += first.path();
            if let Some(q) = first.query() {
                joined += &format!("?{q}");
            }
            if let Some(f) = first.fragment() {
                joined += &format!("#{f}");
            }
            assert_eq!(joined, first.as_str(), "{s:?} with base {base:?}");
            ok += 1;
        }
    }
    assert!(ok > 50_000, "{ok}");
}
