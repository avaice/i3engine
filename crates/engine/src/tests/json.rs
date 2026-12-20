// テストデータを読むための最小限の JSON 読み取り。文字列は UTF-16 の列で持つ（単独のサロゲートがあるため）

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u16>),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn arr(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
        }
    }

    pub fn units(&self) -> Option<&[u16]> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn string(&self) -> Option<String> {
        self.units().and_then(|u| String::from_utf16(u).ok())
    }
}

pub fn parse(src: &str) -> Json {
    let mut p = Parser { b: src.as_bytes(), i: 0 };
    p.value()
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn value(&mut self) -> Json {
        self.ws();
        match self.b[self.i] {
            b'{' => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.b[self.i] == b'}' {
                        self.i += 1;
                        break;
                    }
                    if self.b[self.i] == b',' {
                        self.i += 1;
                        continue;
                    }
                    let key = String::from_utf16(&self.string()).unwrap();
                    self.ws();
                    assert_eq!(self.b[self.i], b':');
                    self.i += 1;
                    items.push((key, self.value()));
                }
                Json::Obj(items)
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.b[self.i] == b']' {
                        self.i += 1;
                        break;
                    }
                    if self.b[self.i] == b',' {
                        self.i += 1;
                        continue;
                    }
                    items.push(self.value());
                }
                Json::Arr(items)
            }
            b'"' => Json::Str(self.string()),
            b't' => {
                self.i += 4;
                Json::Bool(true)
            }
            b'f' => {
                self.i += 5;
                Json::Bool(false)
            }
            b'n' => {
                self.i += 4;
                Json::Null
            }
            _ => {
                let start = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    self.i += 1;
                }
                Json::Num(std::str::from_utf8(&self.b[start..self.i]).unwrap().parse().unwrap())
            }
        }
    }

    fn string(&mut self) -> Vec<u16> {
        assert_eq!(self.b[self.i], b'"');
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let start = self.i;
            while !matches!(self.b[self.i], b'"' | b'\\') {
                self.i += 1;
            }
            out.extend(std::str::from_utf8(&self.b[start..self.i]).unwrap().encode_utf16());
            let c = self.b[self.i];
            self.i += 1;
            if c == b'"' {
                return out;
            }
            let e = self.b[self.i];
            self.i += 1;
            match e {
                b'u' => {
                    let hex = std::str::from_utf8(&self.b[self.i..self.i + 4]).unwrap();
                    out.push(u16::from_str_radix(hex, 16).unwrap());
                    self.i += 4;
                }
                b'n' => out.push(b'\n' as u16),
                b't' => out.push(b'\t' as u16),
                b'r' => out.push(b'\r' as u16),
                b'b' => out.push(8),
                b'f' => out.push(12),
                other => out.push(other as u16),
            }
        }
    }
}

/// 文字列の中の \uXXXX をもう一段戻す（doubleEscaped のテスト用）
pub fn unescape(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < units.len() {
        if units[i] == b'\\' as u16 && i + 5 < units.len() && units[i + 1] == b'u' as u16 {
            let hex: String = units[i + 2..i + 6].iter().map(|&u| u as u8 as char).collect();
            if let Ok(v) = u16::from_str_radix(&hex, 16) {
                out.push(v);
                i += 6;
                continue;
            }
        }
        out.push(units[i]);
        i += 1;
    }
    out
}
