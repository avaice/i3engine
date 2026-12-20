// WPT の url/resources/urltestdata.json を回す

mod common;

use common::Json;
use fetch::url::{Url, UrlError};

/// 期待と違った項目の名前。全部合っていれば None
fn mismatch(url: &Url, case: &Json) -> Option<&'static str> {
    let want = |key: &str| case.get(key).and_then(Json::str).unwrap_or("").to_string();
    let host = url.host().unwrap_or("");
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    let prefixed = |mark: &str, part: Option<&str>| match part {
        Some(s) if !s.is_empty() => format!("{mark}{s}"),
        _ => String::new(),
    };
    let got = [
        ("href", url.as_str().to_string()),
        ("protocol", format!("{}:", url.scheme())),
        ("username", url.username().to_string()),
        ("password", url.password().to_string()),
        ("host", if port.is_empty() { host.to_string() } else { format!("{host}:{port}") }),
        ("hostname", host.to_string()),
        ("port", port.clone()),
        ("pathname", url.path().to_string()),
        ("search", prefixed("?", url.query())),
        ("hash", prefixed("#", url.fragment())),
    ];
    got.into_iter().find(|(key, value)| *value != want(key)).map(|(key, _)| key)
}

#[test]
fn urltestdata() {
    let Some(src) = common::text("wpt/urltestdata.json") else { return };
    let cases = Json::parse(&src);
    let (mut total, mut passed) = (0, 0);
    let mut failures: Vec<String> = Vec::new();
    let mut idna: Vec<String> = Vec::new();
    for case in cases.array() {
        let Some(input) = case.get("input").and_then(Json::str) else { continue };
        total += 1;
        let base_text = case.get("base").and_then(Json::str);
        let expect_failure = case.get("failure") == Some(&Json::Bool(true));
        let base = match base_text.map(|b| Url::parse(b, None)) {
            Some(Ok(base)) => Some(base),
            Some(Err(e)) => {
                failures.push(format!("base {base_text:?} failed: {e:?}"));
                continue;
            }
            None => None,
        };
        let result = Url::parse(input, base.as_ref());
        let problem = match (&result, expect_failure) {
            (Err(_), true) => None,
            (Ok(url), true) => Some(format!("should fail, got {url}")),
            (Err(e), false) => Some(format!("failed with {e:?}, expected {:?}", case.get("href").and_then(Json::str))),
            (Ok(url), false) => mismatch(url, case)
                .map(|key| format!("{key}: got {url}, expected {:?}", case.get("href").and_then(Json::str))),
        };
        match problem {
            None => passed += 1,
            // 日本語以外の非 ASCII のホストは Punycode にしない（変換表を持っていない）
            Some(_) if result == Err(UrlError::Idna) => {
                idna.push(format!("{input:?} -> {:?}", case.get("host").and_then(Json::str).unwrap_or("?")));
            }
            Some(problem) => failures.push(format!("{input:?} (base {base_text:?}): {problem}")),
        }
    }
    common::note(&format!(
        "urltestdata: {passed}/{total} ({} need IDNA mapping, {} other)",
        idna.len(),
        failures.len()
    ));
    for f in idna.iter().chain(&failures) {
        common::note(f);
    }
    assert!(failures.is_empty());
    assert_eq!(idna.len(), 11);
}
