// テストの共通部品: テストデータの読み込み、JSON、乱数
#![allow(dead_code)]

use std::collections::BTreeMap;

/// target/testdata の下のファイル。なければ None（取得していない）
pub fn data(path: &str) -> Option<Vec<u8>> {
    let full = format!("{}/target/testdata/{path}", env!("CARGO_MANIFEST_DIR"));
    let found = std::fs::read(full).ok();
    if found.is_none() {
        note(&format!("skipped: no {path} (run tools/fetch-testdata.sh)"));
    }
    found
}

pub fn text(path: &str) -> Option<String> {
    data(path).map(|d| String::from_utf8(d).unwrap())
}

/// target/testdata の下のディレクトリにあるファイル名
pub fn list(dir: &str) -> Vec<String> {
    let full = format!("{}/target/testdata/{dir}", env!("CARGO_MANIFEST_DIR"));
    let Ok(entries) = std::fs::read_dir(full) else {
        note(&format!("skipped: no {dir} (run tools/fetch-testdata.sh)"));
        return Vec::new();
    };
    let mut names: Vec<String> = entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// 通ったテストの出力は隠されるので、直接書く
pub fn note(message: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{message}");
}

/// xorshift。再現できるように種は固定で使う
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

/// 乱数で決めた大きさに区切る
pub fn random_chunks<'a>(data: &'a [u8], rng: &mut Rng, max: usize) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let (head, tail) = rest.split_at((rng.below(max) + 1).min(rest.len()));
        out.push(head);
        rest = tail;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub fn parse(src: &str) -> Json {
        let mut p = JsonParser { s: src.as_bytes(), pos: 0 };
        let value = p.value();
        p.space();
        assert_eq!(p.pos, p.s.len(), "trailing data in JSON");
        value
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn array(&self) -> &[Json] {
        match self {
            Json::Array(a) => a,
            _ => &[],
        }
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(o) => o.get(key),
            _ => None,
        }
    }

    /// 数値の配列をバイト列にする
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Json::Array(a) => {
                Some(a.iter().map(|n| if let Json::Number(n) = n { *n as u8 } else { panic!() }).collect())
            }
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    s: &'a [u8],
    pos: usize,
}

impl JsonParser<'_> {
    fn space(&mut self) {
        while self.pos < self.s.len() && self.s[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        let hit = self.s[self.pos..].starts_with(word.as_bytes());
        if hit {
            self.pos += word.len();
        }
        hit
    }

    fn value(&mut self) -> Json {
        self.space();
        let first = self.s[self.pos];
        match first {
            b'{' => {
                self.pos += 1;
                let mut map = BTreeMap::new();
                loop {
                    self.space();
                    if self.eat("}") {
                        return Json::Object(map);
                    }
                    let key = self.string();
                    self.space();
                    assert!(self.eat(":"));
                    map.insert(key, self.value());
                    self.space();
                    self.eat(",");
                }
            }
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if self.eat("]") {
                        return Json::Array(items);
                    }
                    items.push(self.value());
                    self.space();
                    self.eat(",");
                }
            }
            b'"' => Json::String(self.string()),
            _ if self.eat("null") => Json::Null,
            _ if self.eat("true") => Json::Bool(true),
            _ if self.eat("false") => Json::Bool(false),
            _ => {
                let start = self.pos;
                while self.pos < self.s.len()
                    && matches!(self.s[self.pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    self.pos += 1;
                }
                Json::Number(std::str::from_utf8(&self.s[start..self.pos]).unwrap().parse().unwrap())
            }
        }
    }

    fn hex4(&mut self) -> u32 {
        let v = u32::from_str_radix(std::str::from_utf8(&self.s[self.pos..self.pos + 4]).unwrap(), 16).unwrap();
        self.pos += 4;
        v
    }

    /// 対にならないサロゲートは U+FFFD にする（ブラウザが文字列を受け取るときと同じ）
    fn string(&mut self) -> String {
        assert_eq!(self.s[self.pos], b'"');
        self.pos += 1;
        let mut out = Vec::new();
        fn push(out: &mut Vec<u8>, c: u32) {
            out.extend_from_slice(char::from_u32(c).unwrap_or('\u{FFFD}').encode_utf8(&mut [0; 4]).as_bytes())
        }
        loop {
            let b = self.s[self.pos];
            self.pos += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let e = self.s[self.pos];
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let mut c = self.hex4();
                            if (0xD800..0xDC00).contains(&c) && self.s[self.pos..].starts_with(b"\\u") {
                                let save = self.pos;
                                self.pos += 2;
                                let low = self.hex4();
                                if (0xDC00..0xE000).contains(&low) {
                                    c = 0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00);
                                } else {
                                    self.pos = save;
                                }
                            }
                            push(&mut out, c);
                        }
                        other => out.push(other),
                    }
                }
                // UTF-8 の続きもそのまま写す
                _ => out.push(b),
            }
        }
        String::from_utf8(out).unwrap()
    }
}
