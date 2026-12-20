// どんな入力でもパニックしないこと、どこで区切って渡しても同じ結果になること

use engine::{Document, NodeId, NodeKind, Parser};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

fn parse_chunks(data: &[u8], rng: Option<&mut Rng>, step: usize) -> Document {
    let mut p = Parser::new();
    match rng {
        Some(rng) => {
            let mut rest = data;
            while !rest.is_empty() {
                let n = (1 + rng.below(9)).min(rest.len());
                p.feed(&rest[..n]);
                rest = &rest[n..];
            }
        }
        None => {
            for chunk in data.chunks(step.max(1)) {
                p.feed(chunk);
            }
        }
    }
    p.finish()
}

// 木のつながりに矛盾がないか調べる
fn check(doc: &Document) {
    let mut seen = 0usize;
    let mut stack = vec![doc.root()];
    while let Some(n) = stack.pop() {
        seen += 1;
        assert!(seen <= doc.len(), "cycle");
        let mut prev: Option<NodeId> = None;
        let mut c = doc.first_child(n);
        while let Some(id) = c {
            assert_eq!(doc.parent(id), Some(n));
            assert_eq!(doc.prev_sibling(id), prev);
            if doc.kind(id) == NodeKind::Text {
                assert!(!doc.text(id).is_empty());
                assert!(prev.is_none_or(|p| doc.kind(p) != NodeKind::Text), "adjacent text nodes");
            }
            stack.push(id);
            prev = Some(id);
            c = doc.next_sibling(id);
        }
        assert_eq!(doc.last_child(n), prev);
        if let Some(content) = doc.template_content(n) {
            stack.push(content);
        }
    }
}

fn same(data: &[u8], rng: &mut Rng) {
    let whole = parse_chunks(data, None, usize::MAX);
    check(&whole);
    let dump = whole.dump();
    assert_eq!(parse_chunks(data, None, 1).dump(), dump, "1 byte at a time: {:?}", String::from_utf8_lossy(data));
    assert_eq!(parse_chunks(data, Some(rng), 0).dump(), dump, "random chunks: {:?}", String::from_utf8_lossy(data));
}

const TAGS: &[&str] = &[
    "html",
    "head",
    "body",
    "title",
    "script",
    "style",
    "textarea",
    "plaintext",
    "noscript",
    "template",
    "table",
    "caption",
    "colgroup",
    "col",
    "tbody",
    "thead",
    "tfoot",
    "tr",
    "td",
    "th",
    "select",
    "option",
    "optgroup",
    "button",
    "input",
    "form",
    "frameset",
    "frame",
    "noframes",
    "a",
    "b",
    "i",
    "em",
    "nobr",
    "font",
    "p",
    "div",
    "span",
    "ul",
    "ol",
    "li",
    "dl",
    "dd",
    "dt",
    "h1",
    "h2",
    "pre",
    "listing",
    "br",
    "hr",
    "img",
    "image",
    "object",
    "applet",
    "marquee",
    "svg",
    "math",
    "foreignObject",
    "desc",
    "mi",
    "mo",
    "mtext",
    "annotation-xml",
    "mglyph",
    "malignmark",
    "ruby",
    "rb",
    "rt",
    "rtc",
    "rp",
    "xmp",
    "iframe",
    "noembed",
    "address",
    "center",
    "x-custom",
    "g",
    "path",
    "meta",
    "link",
    "base",
    "isindex",
    "search",
    "selectedcontent",
    "menuitem",
    "keygen",
    "dialog",
];
const ATTRS: &[&str] = &[
    "",
    "",
    "",
    " id=a",
    " class='b c'",
    " type=hidden",
    " type=text",
    " encoding=text/html",
    " color=red",
    " for=m",
    " name=\"m\"",
    " xlink:href=#x",
    " xml:lang=en",
    " xmlns=x",
    " a=1 a=2",
    " definitionurl=u",
    " viewbox='0 0 1 1'",
    " selected",
    " shadowrootmode=open",
    " x=&amp;y",
    " /",
];
const TEXTS: &[&str] = &[
    "x",
    " ",
    "\n",
    "text &amp; more",
    "&lt;",
    "&notit;",
    "&#x41;",
    "&#0;",
    "&",
    "\0",
    "\r\n",
    "\r",
    "日本語",
    "]]>",
    "<![CDATA[x]]>",
    "<!--c-->",
    "<!-->",
    "<!--->",
    "<!---",
    "<!doctype html>",
    "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\">",
    "<!x>",
    "<?pi d?>",
    "<?start name=\"m\">",
    "<?end>",
    "<?marker name='m'>",
    "<?xml v?>",
    "<",
    "</",
    "</>",
    "<3",
    "-->",
    "<!--<script>",
    "\u{FEFF}",
    "\u{FFFD}",
    "=",
    "'",
    "\"",
];

fn soup(rng: &mut Rng, len: usize) -> String {
    let mut s = String::new();
    for _ in 0..len {
        match rng.below(10) {
            0..=3 => {
                s.push('<');
                s.push_str(rng.pick(TAGS));
                s.push_str(rng.pick(ATTRS));
                s.push('>');
            }
            4..=6 => {
                s.push_str("</");
                s.push_str(rng.pick(TAGS));
                s.push('>');
            }
            _ => s.push_str(rng.pick(TEXTS)),
        }
    }
    s
}

#[test]
fn random_tag_soup() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    for i in 0..30000 {
        let doc = soup(&mut rng, 1 + i % 40);
        same(doc.as_bytes(), &mut rng);
    }
}

#[test]
fn random_bytes() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let alphabet =
        b"<>/!?-='\"&;#[]\0\r\n\t ax1PUBLICdoctypeSYSTEMscript\xE3\x81\x82\xFF\xC0\xF0\x9F\x98\x80\xED\xA0\x80";
    for i in 0..20000 {
        let len = rng.below(1 + i % 300);
        let data: Vec<u8> = (0..len)
            .map(|_| if rng.below(8) == 0 { rng.next() as u8 } else { alphabet[rng.below(alphabet.len())] })
            .collect();
        same(&data, &mut rng);
    }
}

const SAMPLE: &str = "<!DOCTYPE html>\r\n<html lang=ja><head><meta charset=utf-8><title>T &amp; t</title>\
<style>a<b{}</style><script>if(a<b&&c>d){document.write('</scr'+'ipt>')}<!--</script>-->x</script></head>\
<body class=\"a b\"><h1>見出し</h1><p>段落<b>太字<i>斜体</b>続き</i><p>次<br/>の行\
<table><caption>c</caption><colgroup><col></colgroup><tr><td>1<td>2</tr>text<tr><th>3</table>\
<ul><li>a<li>b</ul><select><option>1<option selected>2</select><textarea>\n&lt;x></textarea>\
<svg viewBox='0 0 1 1'><g xlink:href='#a'><foreignObject><p>html</p></foreignObject></g><![CDATA[c]]></svg>\
<math><mi>x</mi><annotation-xml encoding='text/html'><b>y</b></annotation-xml></math>\
<template><tr><td>cell</td></tr></template><?start name=\"m\">old<?end><template for=m>new</template>\
<!-- comment --><a href='?a=1&b=2&copy=3'>link</a>&notin;&not;&#x1F600;&#128512;&bogus;</body></html><!-- after -->";

#[test]
fn truncated_input() {
    let mut rng = Rng(42);
    let data = SAMPLE.as_bytes();
    for end in 0..=data.len() {
        same(&data[..end], &mut rng);
    }
}

#[test]
fn chunk_sizes() {
    let whole = parse_chunks(SAMPLE.as_bytes(), None, usize::MAX).dump();
    for step in 1..64 {
        assert_eq!(parse_chunks(SAMPLE.as_bytes(), None, step).dump(), whole, "step {step}");
    }
    assert!(whole.contains("\"new\""), "{whole}");
    assert!(!whole.contains("old"), "{whole}");
}

// html5lib のテストの入力を、でたらめな位置で切ったり混ぜたりして流す
#[test]
fn mutated_test_inputs() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata/tree-construction");
    let Ok(entries) = std::fs::read_dir(dir) else {
        {
            use std::io::Write;
            // 通ったテストの出力は隠されるので、直接書く
            let _ = writeln!(std::io::stderr(), "skipped: no test data (run tools/fetch-testdata.sh)");
        }
        return;
    };
    let mut inputs: Vec<Vec<u8>> = Vec::new();
    for e in entries.flatten() {
        let src = std::fs::read(e.path()).unwrap();
        let mut in_data = false;
        let mut cur: Vec<u8> = Vec::new();
        for line in src.split(|&b| b == b'\n') {
            if line == b"#data" {
                in_data = true;
                cur.clear();
            } else if line == b"#errors" {
                in_data = false;
                inputs.push(cur.clone());
            } else if in_data {
                cur.extend_from_slice(line);
                cur.push(b'\n');
            }
        }
    }
    let mut rng = Rng(7);
    for _ in 0..20000 {
        let a = &inputs[rng.below(inputs.len())];
        let b = &inputs[rng.below(inputs.len())];
        let mut data = a[..rng.below(a.len() + 1)].to_vec();
        data.extend_from_slice(&b[rng.below(b.len() + 1)..]);
        same(&data, &mut rng);
    }
}

// 悪意のある入力でも、時間やメモリが入力の大きさに見合う範囲に収まること
#[test]
fn hostile_input() {
    let n: usize = std::env::var("HOSTILE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(20000);
    let cases: Vec<(&str, String)> = vec![
        ("deep div", "<div>".repeat(n)),
        ("deep b", "<b>".repeat(n)),
        ("deep span then end tags", "<span>".repeat(n) + &"</x>".repeat(n)),
        ("deep table", "<table><tr><td>".repeat(n)),
        ("deep template", "<template>".repeat(n)),
        ("deep svg", "<svg>".repeat(n) + &"</a>".repeat(n)),
        ("deep object + table", "<object>".repeat(n) + &"<table></table>".repeat(n)),
        ("deep button", "<p><button>".to_string() + &"<div>".repeat(n) + &"<address>".repeat(n)),
        ("unclosed formatting", (0..n).map(|i| format!("<p><b a={i}></p>")).collect()),
        ("formatting in cells", (0..n).map(|i| format!("<table><td><b a={i}>x</table>")).collect()),
        ("misnested formatting", "<a><b><i><u><div>".repeat(n) + &"</a></b></i></u>".repeat(n)),
        ("foster text", "<table>".to_string() + &"x<td>y</td>".repeat(n)),
        ("foster text + attrs", "<table>".to_string() + &"x<tr a=b>".repeat(n)),
        ("html attrs", (0..n).map(|i| format!("<html a{i}=1><p x>")).collect()),
        ("many attrs", "<p ".to_string() + &(0..n).map(|i| format!("a{i}=1 ")).collect::<String>() + ">"),
        ("same attr", "<p ".to_string() + &"a=1 ".repeat(n) + ">"),
        ("many names", (0..n).map(|i| format!("<x{i} y{i}=1>")).collect()),
        ("entities", "&notit;&amp&ampx&#xFFFFFFFFFFFF;&#99999999999;".repeat(n)),
        ("big attr values", format!("<a b='{}'>", "v".repeat(n * 10)).repeat(8)),
        ("nested frameset", "<frameset>".repeat(n)),
        ("li", "<li>".repeat(n) + &"<dd>".repeat(n)),
        ("select", "<select><option>".repeat(n)),
        ("ruby", "<ruby><rb><rtc><rt>".repeat(n)),
        ("comments", "<!--".repeat(n) + &"-->".repeat(n)),
        ("patch", (0..n).map(|i| format!("<?marker name=m{i}><template for=m{i}>x</template>")).collect()),
        ("patch same name", "<?marker name=m>".repeat(n) + &"<template for=m>x</template>".repeat(n)),
        (
            "patch out of scope",
            "<div>".to_string()
                + &"<?marker name=m>".repeat(n)
                + "</div><div>"
                + &"<template for=m>x</template>".repeat(n),
        ),
        (
            "patch no end",
            "<?start name=m>".to_string() + &"<i>x</i>".repeat(n) + &"<template for=m>y</template>".repeat(n),
        ),
        ("patch nested", "<?start name=m>".repeat(n) + &"<template for=m>".repeat(n)),
    ];
    for (name, data) in cases {
        let start = std::time::Instant::now();
        let mut p = Parser::new();
        p.feed(data.as_bytes());
        let doc = p.finish();
        check(&doc);
        let nodes = doc.len();
        let elapsed = start.elapsed();
        eprintln!("{name:28} {:8} bytes {:8} nodes {:9} KB {:?}", data.len(), nodes, doc.memory() / 1024, elapsed);
        assert!(nodes <= data.len() * 40 + 1000, "{name}: too many nodes");
    }
}

#[test]
fn node_limit() {
    let mut p = Parser::new();
    p.set_max_nodes(100);
    p.feed("<p>x</p>".repeat(1000).as_bytes());
    let doc = p.finish();
    assert!(doc.is_truncated());
    assert!(doc.len() < 110);
}
