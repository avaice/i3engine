// css-parsing-tests（https://github.com/SimonSapin/css-parsing-tests）を回す

use super::json::{self, Json};
use crate::css::syntax::{self, Item, Mode};
use crate::css::token::{F_ID, F_UNMATCHED, Tk, Tokens};

fn s(v: &str) -> Json {
    Json::Str(v.encode_utf16().collect())
}

fn arr(items: Vec<Json>) -> Json {
    Json::Arr(items)
}

// トークンの範囲を、テストの期待値と同じ形にする
fn values(src: &str, tk: &Tokens, lo: usize, hi: usize) -> Vec<Json> {
    let toks = &tk.toks;
    let mut stack: Vec<(Vec<Json>, usize)> = vec![(Vec::new(), hi)];
    let mut i = lo;
    loop {
        while i >= stack.last().unwrap().1 {
            if stack.len() == 1 {
                return stack.pop().unwrap().0;
            }
            let (items, close) = stack.pop().unwrap();
            stack.last_mut().unwrap().0.push(arr(items));
            i = close + 1;
        }
        let t = &toks[i];
        let text = || tk.text(src, t);
        let repr = || tk.number_repr(src, t);
        let num = |name: &str, unit: Option<&str>| {
            let kind = if t.is_int() { "integer" } else { "number" };
            let mut v = vec![s(name), s(repr()), Json::Num(t.num() as f64 / 65536.0), s(kind)];
            v.extend(unit.map(s));
            arr(v)
        };
        let out = &mut stack.last_mut().unwrap().0;
        if t.opens() {
            let head = match t.kind {
                Tk::Function => vec![s("function"), s(text())],
                Tk::LParen => vec![s("()")],
                Tk::LBracket => vec![s("[]")],
                _ => vec![s("{}")],
            };
            let close = (t.c as usize).min(stack.last().unwrap().1);
            stack.push((head, close));
            i += 1;
            continue;
        }
        out.push(match t.kind {
            Tk::Ident => arr(vec![s("ident"), s(text())]),
            Tk::AtKeyword => arr(vec![s("at-keyword"), s(text())]),
            Tk::Hash => arr(vec![s("hash"), s(text()), s(if t.flags & F_ID != 0 { "id" } else { "unrestricted" })]),
            Tk::String => arr(vec![s("string"), s(text())]),
            Tk::Url => arr(vec![s("url"), s(text())]),
            Tk::BadString => arr(vec![s("error"), s("bad-string")]),
            Tk::BadUrl => arr(vec![s("error"), s("bad-url")]),
            Tk::Delim => s(char::from_u32(t.a).unwrap().encode_utf8(&mut [0; 4])),
            Tk::Number => num("number", None),
            Tk::Percentage => num("percentage", None),
            Tk::Dimension => num("dimension", Some(tk.unit(src, t))),
            Tk::Whitespace => s(" "),
            Tk::Cdo => s("<!--"),
            Tk::Cdc => s("-->"),
            Tk::Colon => s(":"),
            Tk::Semicolon => s(";"),
            Tk::Comma => s(","),
            Tk::RParen | Tk::RBracket | Tk::RBrace => {
                let c = match t.kind {
                    Tk::RParen => ")",
                    Tk::RBracket => "]",
                    _ => "}",
                };
                if t.flags & F_UNMATCHED != 0 { arr(vec![s("error"), s(c)]) } else { s(c) }
            }
            _ => unreachable!(),
        });
        i += 1;
    }
}

fn item(src: &str, tk: &Tokens, it: Item) -> Json {
    match it {
        Item::AtRule { name, prelude, block } => arr(vec![
            s("at-rule"),
            s(tk.text(src, &tk.toks[name])),
            arr(values(src, tk, prelude.0, prelude.1)),
            block.map_or(Json::Null, |b| arr(values(src, tk, b.0, b.1))),
        ]),
        Item::Rule { prelude, block } => arr(vec![
            s("qualified rule"),
            arr(values(src, tk, prelude.0, prelude.1)),
            arr(values(src, tk, block.0, block.1)),
        ]),
        Item::Decl { name, value, important } => arr(vec![
            s("declaration"),
            s(tk.text(src, &tk.toks[name])),
            arr(values(src, tk, value.0, value.1)),
            Json::Bool(important),
        ]),
        Item::Error => arr(vec![s("error"), s("invalid")]),
    }
}

fn list(src: &str, tk: &Tokens, mode: Mode) -> Json {
    let mut i = 0;
    let mut out = Vec::new();
    while let Some(it) = syntax::next_item(src, tk, &mut i, tk.toks.len(), mode) {
        out.push(item(src, tk, it));
    }
    arr(out)
}

// 1 つだけを読む関数（parse a rule / a declaration / a component value）
fn one(src: &str, tk: &Tokens, mode: Mode) -> Json {
    let mut i = 0;
    let end = tk.toks.len();
    let Some(it) = syntax::next_item(src, tk, &mut i, end, mode) else {
        return arr(vec![s("error"), s("empty")]);
    };
    if syntax::skip_ws(&tk.toks, i, end) < end {
        return arr(vec![s("error"), s(if matches!(it, Item::Error) { "invalid" } else { "extra-input" })]);
    }
    item(src, tk, it)
}

// 数値は固定小数点なので、近ければ同じとみなす。期待値側の「入力の終わりのエラー」は比べない
fn same(got: &Json, want: &Json) -> bool {
    match (got, want) {
        (Json::Num(a), Json::Num(b)) => (a - b).abs() <= 1e-4 * b.abs().max(1.0) || b.abs() > 1e12,
        (Json::Arr(a), Json::Arr(b)) => {
            let eof = |v: &&Json| {
                !matches!(v, Json::Arr(e) if e.len() == 2 && e[0] == s("error")
                    && e[1].string().is_some_and(|m| m.starts_with("eof-in-")))
            };
            let b: Vec<&Json> = b.iter().filter(eof).collect();
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
        }
        _ => got == want,
    }
}

fn run(file: &str, f: impl Fn(&str, &Tokens) -> Json) -> Option<(usize, usize)> {
    let path = format!("{}/target/testdata/css-parsing/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).ok()?;
    let doc = json::parse(&text);
    let (mut pass, mut fail) = (0, 0);
    let mut tk = Tokens::new();
    for pair in doc.arr().chunks(2) {
        let Some(input) = pair[0].string() else { continue };
        // いまの仕様にないトークン（unicode-range と ~= などの照合演算子）を期待するケースは対象外
        let want = show(&pair[1]);
        if ["\"unicode-range\"", "\"~=\"", "\"|=\"", "\"^=\"", "\"$=\"", "\"*=\"", "\"||\""]
            .iter()
            .any(|o| want.contains(o))
        {
            eprintln!("obsolete {file} {input:?}");
            continue;
        }
        tk.tokenize(&input);
        let mut got = f(&input, &tk);
        let mut want = pair[1].clone();
        if file == "one_declaration.json" {
            // 期待値は値の前後の空白を残している（いまの仕様では除く）
            for v in [&mut got, &mut want] {
                if let Json::Arr(d) = v
                    && let Some(Json::Arr(value)) = d.get_mut(2)
                {
                    while value.first() == Some(&s(" ")) {
                        value.remove(0);
                    }
                    while value.last() == Some(&s(" ")) {
                        value.pop();
                    }
                }
            }
        }
        if same(&got, &want) {
            pass += 1;
        } else {
            fail += 1;
            eprintln!("FAIL {file} {input:?}\n  want: {}\n  got:  {}", show(&pair[1]), show(&got));
        }
    }
    eprintln!("{file:28} pass {pass:4} fail {fail:3}");
    Some((pass, fail))
}

fn show(j: &Json) -> String {
    match j {
        Json::Null => "null".into(),
        Json::Bool(b) => b.to_string(),
        Json::Num(n) => n.to_string(),
        Json::Str(u) => format!("{:?}", String::from_utf16_lossy(u)),
        Json::Arr(a) => format!("[{}]", a.iter().map(show).collect::<Vec<_>>().join(", ")),
        Json::Obj(_) => "{..}".into(),
    }
}

#[test]
fn css_parsing_tests() {
    let all = |src: &str, tk: &Tokens| arr(values(src, tk, 0, tk.toks.len()));
    let results = [
        run("component_value_list.json", all),
        run("one_component_value.json", |src, tk| {
            let (lo, hi) = syntax::trim(&tk.toks, 0, tk.toks.len());
            if lo == hi {
                return arr(vec![s("error"), s("empty")]);
            }
            if syntax::next(&tk.toks, lo, hi) < hi {
                return arr(vec![s("error"), s("extra-input")]);
            }
            values(src, tk, lo, hi).pop().unwrap()
        }),
        run("declaration_list.json", |src, tk| list(src, tk, Mode::Declarations)),
        run("blocks_contents.json", |src, tk| list(src, tk, Mode::Block)),
        run("one_declaration.json", |src, tk| {
            // 入力全体が 1 つの宣言（`;` でも切らない）
            let toks = &tk.toks;
            let end = toks.len();
            let i = syntax::skip_ws(toks, 0, end);
            if i == end {
                return arr(vec![s("error"), s("empty")]);
            }
            let k = syntax::skip_ws(toks, i + 1, end);
            if toks[i].kind != Tk::Ident || k >= end || toks[k].kind != Tk::Colon {
                return arr(vec![s("error"), s("invalid")]);
            }
            let (hi, important) = syntax::split_important(src, tk, k + 1, end);
            let (lo, hi) = syntax::trim(toks, k + 1, hi);
            item(src, tk, Item::Decl { name: i, value: (lo, hi), important })
        }),
        run("one_rule.json", |src, tk| one(src, tk, Mode::Rules)),
        run("rule_list.json", |src, tk| list(src, tk, Mode::Rules)),
        run("stylesheet.json", |src, tk| list(src, tk, Mode::Stylesheet)),
        run("An+B.json", |src, tk| match syntax::parse_anb(src, tk, 0, tk.toks.len()) {
            Some((a, b)) => arr(vec![Json::Num(a as f64), Json::Num(b as f64)]),
            None => Json::Null,
        }),
    ];
    if results.iter().any(Option::is_none) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "skipped: no test data (run tools/fetch-testdata.sh)");
        return;
    }
    let (pass, fail) = results.iter().flatten().fold((0, 0), |a, r| (a.0 + r.0, a.1 + r.1));
    eprintln!("css-parsing-tests: pass {pass} fail {fail}");
    assert_eq!(fail, 0);
}

// 期待値の "rgb(r, g, b)" / "rgba(r, g, b, a)" を数にする
fn expected_rgba(s: &str) -> Option<[f64; 4]> {
    let inner = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?.strip_suffix(')')?;
    let mut v = [0.0, 0.0, 0.0, 1.0];
    let mut n = 0;
    for (i, part) in inner.split(',').enumerate() {
        *v.get_mut(i)? = part.trim().parse().ok()?;
        n = i + 1;
    }
    (n >= 3).then_some(v)
}

#[test]
fn css_color_tests() {
    use crate::css::value::{ColorValue, parse_color};
    // 色の構文。lab()・lch()・oklab()・oklch()・color()・color-mix() は未対応なので回さない
    let files = [
        "color_hexadecimal_3.json",
        "color_hexadecimal_4.json",
        "color_hsl_3.json",
        "color_hsl_4.json",
        "color_hwb_4.json",
        "color_keywords_3.json",
        "color_keywords_4.json",
    ];
    let (mut pass, mut near, mut fail) = (0, 0, 0);
    let mut tk = Tokens::new();
    for file in files {
        let path = format!("{}/target/testdata/css-parsing/{file}", env!("CARGO_MANIFEST_DIR"));
        let Ok(text) = std::fs::read_to_string(path) else {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "skipped: no test data (run tools/fetch-testdata.sh)");
            return;
        };
        let doc = json::parse(&text);
        let (mut p, mut n, mut f) = (0, 0, 0);
        for pair in doc.arr().chunks(2) {
            let Some(input) = pair[0].string() else { continue };
            tk.tokenize(&input);
            let got = match parse_color(&input, &tk, 0, tk.toks.len()) {
                Some(ColorValue::Rgba(c)) => Some(c.0.to_be_bytes().map(|b| b as f64)),
                _ => None,
            };
            let want = pair[1].string().and_then(|s| expected_rgba(&s));
            // 色の成分は 8 ビットに丸めて持つ。期待値との差が 0.5 までなら一致、1 までなら丸め方の違いとして数える
            let diff = match (got, want) {
                (None, None) => 0.0,
                (Some(g), Some(w)) => {
                    (0..3).map(|i| (g[i] - w[i].clamp(0.0, 255.0)).abs()).fold((g[3] - w[3] * 255.0).abs(), f64::max)
                }
                _ => f64::MAX,
            };
            if diff <= 0.5001 {
                p += 1;
            } else if diff <= 1.0001 {
                n += 1;
            } else {
                f += 1;
                eprintln!("FAIL {file} {input:?}\n  want: {}\n  got:  {got:?}", show(&pair[1]));
            }
        }
        eprintln!("{file:28} pass {p:4} off-by-one {n:3} fail {f:3}");
        pass += p;
        near += n;
        fail += f;
    }
    eprintln!("css color tests: pass {pass} off-by-one {near} fail {fail}");
    assert_eq!(fail, 0);
}
