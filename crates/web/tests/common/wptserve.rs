//! WPT 用の小さな wptserve（examples/wpt.rs から使う）
//! - 静的ファイル: `.headers`・`__dir__.headers`、`.sub.` と `pipe=sub` の置き換え、`pipe=header(..)|status(..)`、`.asis`
//! - `.py`: wptserve_shim.py（常駐の python3）で、WPT のハンドラーをそのまま動かす
//! - 通信の層の代わり: Cookie（ホストごと）、Referer、User-Agent、redirect: follow のときのリダイレクト
#![allow(dead_code)]
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

pub const HOST: &str = "web-platform.test";
pub const ALT_HOST: &str = "not-web-platform.test";
const USER_AGENT: &str = "Mozilla/5.0 (i3engine WPT)";

pub struct Url {
    pub scheme: String,
    pub userinfo: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub query: String,
}

impl Url {
    pub fn parse(url: &str) -> Option<Url> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let rest = rest.split('#').next().unwrap();
        let cut = rest.find(['/', '?']).unwrap_or(rest.len());
        let (auth, pq) = rest.split_at(cut);
        let userinfo = auth.contains('@');
        let hostport = auth.rsplit('@').next().unwrap();
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() => (h, p.parse().ok()?),
            Some((h, _)) => (h, if scheme == "https" { 443 } else { 80 }),
            None => (hostport, if scheme == "https" { 443 } else { 80 }),
        };
        let (path, query) = pq.split_once('?').unwrap_or((pq, ""));
        let path = if path.is_empty() { "/".to_string() } else { path.to_string() };
        Some(Url { scheme, userinfo, host: host.to_ascii_lowercase(), port, path, query: query.to_string() })
    }

    pub fn origin(&self) -> String {
        let default = if self.scheme == "https" { 443 } else { 80 };
        if self.port == default { format!("{}://{}", self.scheme, self.host) } else { format!("{}://{}:{}", self.scheme, self.host, self.port) }
    }
}

pub fn origin_of(url: &str) -> Option<String> {
    Url::parse(url).map(|u| u.origin())
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// クエリを (名前, 値) に（+ は空白）
pub fn query_pairs(q: &str) -> Vec<(String, String)> {
    q.split('&').filter(|s| !s.is_empty()).map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (pct_decode(&k.replace('+', " ")), pct_decode(&v.replace('+', " ")))
    }).collect()
}

pub struct Req<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: &'a [u8],
}

#[derive(Default)]
pub struct Resp {
    pub status: u16,
    pub text: String,
    pub headers: Vec<(String, String)>,
    /// ヘッダーが出るまでの仮想時間（ミリ秒）
    pub head_t: f64,
    pub chunks: Vec<(f64, Vec<u8>)>,
}

impl Resp {
    fn new(status: u16, ct: &str, body: Vec<u8>) -> Resp {
        let text = if status == 200 { "OK" } else { "Not Found" }.to_string();
        let mut headers = Vec::new();
        if !ct.is_empty() {
            headers.push(("Content-Type".to_string(), ct.to_string()));
        }
        Resp { status, text, headers, head_t: 0.0, chunks: vec![(0.0, body)] }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }

    pub fn body_len(&self) -> usize {
        self.chunks.iter().map(|c| c.1.len()).sum()
    }
}

struct Py {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

struct Cookie {
    host: String,
    /// Domain= があれば、その下のホストにも送る
    domain: bool,
    name: String,
    value: String,
}

pub struct Server {
    root: PathBuf,
    py: Option<Py>,
    cookies: Vec<Cookie>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut p) = self.py.take() {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
    }
}

pub fn known_host(host: &str) -> bool {
    host == HOST || host.ends_with(&format!(".{}", HOST)) || host == ALT_HOST || host.ends_with(&format!(".{}", ALT_HOST)) || host == "localhost" || host == "127.0.0.1"
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn unb64(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// 内側の JSON に使う（wpt.rs の J と同じ形のものは持たないので、必要なだけ読む）
mod mini_json {
    pub enum V {
        Null,
        Num(f64),
        Str(String),
        Arr(Vec<V>),
        Obj(Vec<(String, V)>),
        Bool(bool),
    }
    impl V {
        pub fn get(&self, k: &str) -> Option<&V> {
            match self {
                V::Obj(o) => o.iter().find(|e| e.0 == k).map(|e| &e.1),
                _ => None,
            }
        }
        pub fn arr(&self) -> &[V] {
            match self {
                V::Arr(a) => a,
                _ => &[],
            }
        }
        pub fn s(&self) -> &str {
            match self {
                V::Str(s) => s,
                _ => "",
            }
        }
        pub fn n(&self) -> f64 {
            match self {
                V::Num(n) => *n,
                _ => 0.0,
            }
        }
    }
    pub fn parse(s: &str) -> Option<V> {
        let mut p = P { b: s.as_bytes(), i: 0 };
        p.v()
    }
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn v(&mut self) -> Option<V> {
            self.ws();
            match *self.b.get(self.i)? {
                b'{' => {
                    self.i += 1;
                    let mut o = Vec::new();
                    loop {
                        self.ws();
                        if self.b[self.i] == b'}' {
                            self.i += 1;
                            return Some(V::Obj(o));
                        }
                        let k = self.st()?;
                        self.ws();
                        self.i += 1;
                        let v = self.v()?;
                        o.push((k, v));
                        self.ws();
                        if self.b[self.i] == b',' {
                            self.i += 1;
                        }
                    }
                }
                b'[' => {
                    self.i += 1;
                    let mut a = Vec::new();
                    loop {
                        self.ws();
                        if self.b[self.i] == b']' {
                            self.i += 1;
                            return Some(V::Arr(a));
                        }
                        a.push(self.v()?);
                        self.ws();
                        if self.b[self.i] == b',' {
                            self.i += 1;
                        }
                    }
                }
                b'"' => self.st().map(V::Str),
                b'n' => {
                    self.i += 4;
                    Some(V::Null)
                }
                b't' => {
                    self.i += 4;
                    Some(V::Bool(true))
                }
                b'f' => {
                    self.i += 5;
                    Some(V::Bool(false))
                }
                _ => {
                    let st = self.i;
                    while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                        self.i += 1;
                    }
                    std::str::from_utf8(&self.b[st..self.i]).ok()?.parse().ok().map(V::Num)
                }
            }
        }
        fn st(&mut self) -> Option<String> {
            self.i += 1;
            let mut s = String::new();
            loop {
                let c = *self.b.get(self.i)?;
                self.i += 1;
                match c {
                    b'"' => return Some(s),
                    b'\\' => {
                        let e = self.b[self.i];
                        self.i += 1;
                        match e {
                            b'n' => s.push('\n'),
                            b'r' => s.push('\r'),
                            b't' => s.push('\t'),
                            b'b' => s.push('\u{8}'),
                            b'f' => s.push('\u{c}'),
                            b'u' => {
                                let h = u32::from_str_radix(std::str::from_utf8(&self.b[self.i..self.i + 4]).ok()?, 16).ok()?;
                                self.i += 4;
                                let cp = if (0xD800..0xDC00).contains(&h) && self.b.get(self.i) == Some(&b'\\') {
                                    let l = u32::from_str_radix(std::str::from_utf8(&self.b[self.i + 2..self.i + 6]).ok()?, 16).ok()?;
                                    self.i += 6;
                                    0x10000 + ((h - 0xD800) << 10) + (l - 0xDC00)
                                } else {
                                    h
                                };
                                s.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                            }
                            c => s.push(c as char),
                        }
                    }
                    _ => {
                        let st = self.i - 1;
                        let len = match c {
                            0..=0x7F => 1,
                            0xC0..=0xDF => 2,
                            0xE0..=0xEF => 3,
                            _ => 4,
                        };
                        self.i = st + len;
                        s.push_str(std::str::from_utf8(&self.b[st..st + len]).ok()?);
                    }
                }
            }
        }
    }
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// ヘッダーの値（ISO-8859-1 のバイトを 1 文字ずつ）を JSON に
fn latin1(s: &str) -> String {
    s.to_string()
}

impl Server {
    pub fn new(root: &Path) -> Server {
        Server { root: root.to_path_buf(), py: None, cookies: Vec::new() }
    }

    /// 通信の層として 1 件を処理する。follow なら 3xx を追う（戻りの url は最後の URL）
    pub fn fetch(&mut self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], cookies: CookieMode, referrer: &str, policy: &str, follow: bool) -> (Resp, String) {
        let (mut method, mut url, mut body) = (method.to_string(), url.to_string(), body.to_vec());
        let mut headers: Vec<(String, String)> = headers.to_vec();
        for _ in 0..20 {
            let mut h: Vec<(String, String)> = headers.iter().filter(|p| !p.0.eq_ignore_ascii_case("cookie") && !p.0.eq_ignore_ascii_case("referer")).cloned().collect();
            if !h.iter().any(|p| p.0.eq_ignore_ascii_case("user-agent")) {
                h.push(("User-Agent".into(), USER_AGENT.into()));
            }
            if let Some(r) = referer(referrer, policy, &url) {
                h.push(("Referer".into(), r));
            }
            let send = match cookies {
                CookieMode::Include => true,
                CookieMode::Omit => false,
                CookieMode::SameOrigin => origin_of(referrer).is_some() && origin_of(referrer) == origin_of(&url),
            };
            let u = Url::parse(&url);
            if send {
                if let Some(u) = &u {
                    let c = self.cookie_header(&u.host);
                    if !c.is_empty() {
                        h.push(("Cookie".into(), c));
                    }
                }
            }
            let resp = self.handle(&Req { method: &method, url: &url, headers: h, body: &body });
            if send {
                if let Some(u) = &u {
                    for (k, v) in &resp.headers {
                        if k.eq_ignore_ascii_case("set-cookie") {
                            self.store_cookie(&u.host, v);
                        }
                    }
                }
            }
            let loc = resp.header("location").map(str::to_string);
            if !follow || !matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                return (resp, url);
            }
            let Some(loc) = loc else { return (resp, url) };
            let Some(next) = resolve(&url, &loc) else { return (resp, url) };
            if (matches!(resp.status, 301 | 302) && method == "POST") || (resp.status == 303 && method != "GET" && method != "HEAD") {
                method = "GET".into();
                body.clear();
                headers.retain(|p| !matches!(p.0.to_ascii_lowercase().as_str(), "content-type" | "content-encoding" | "content-language" | "content-location"));
            }
            url = next;
        }
        (Resp::new(0, "", Vec::new()), url)
    }

    pub fn cookie_header(&self, host: &str) -> String {
        let v: Vec<String> = self.cookies.iter().filter(|c| c.host == host || (c.domain && host.ends_with(&format!(".{}", c.host)))).map(|c| format!("{}={}", c.name, c.value)).collect();
        v.join("; ")
    }

    pub fn store_cookie(&mut self, host: &str, v: &str) {
        let mut parts = v.split(';');
        let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else { return };
        let (name, value) = (name.trim().to_string(), value.trim().to_string());
        let (mut ch, mut domain, mut delete) = (host.to_string(), false, false);
        for a in parts {
            let (k, val) = a.split_once('=').unwrap_or((a, ""));
            match k.trim().to_ascii_lowercase().as_str() {
                "max-age" => delete |= val.trim().parse::<i64>().is_ok_and(|n| n <= 0),
                "expires" => delete |= val.contains("1970"),
                "domain" => {
                    let d = val.trim().trim_start_matches('.').to_ascii_lowercase();
                    if host == d || host.ends_with(&format!(".{}", d)) {
                        ch = d;
                        domain = true;
                    } else {
                        return;
                    }
                }
                _ => {}
            }
        }
        self.cookies.retain(|c| !(c.host == ch && c.name == name));
        if !delete {
            self.cookies.push(Cookie { host: ch, domain, name, value });
        }
    }

    pub fn handle(&mut self, req: &Req) -> Resp {
        let Some(u) = Url::parse(req.url) else { return Resp::new(404, "text/plain", b"bad url".to_vec()) };
        let path = pct_decode(&u.path);
        let rel = path.trim_start_matches('/');
        if rel.split('/').any(|c| c == "..") {
            return Resp::new(404, "text/plain", b"not found".to_vec());
        }
        let file = self.root.join(rel);
        let q = query_pairs(&u.query);
        let mut resp = if rel.ends_with(".py") && file.is_file() {
            self.python(&file, req)
        } else if rel.ends_with(".asis") && file.is_file() {
            asis(&std::fs::read(&file).unwrap_or_default())
        } else {
            match std::fs::read(&file) {
                Ok(b) => {
                    let mut r = Resp::new(200, "", Vec::new());
                    let mut hs = Vec::new();
                    if let Some(dir) = file.parent() {
                        hs.extend(headers_file(&dir.join("__dir__.headers")));
                    }
                    hs.extend(headers_file(&PathBuf::from(format!("{}.headers", file.display()))));
                    if !hs.iter().any(|h| h.0.eq_ignore_ascii_case("content-type")) {
                        r.headers.push(("Content-Type".into(), mime(rel).into()));
                    }
                    r.headers.extend(hs);
                    let name = rel.rsplit('/').next().unwrap_or("");
                    let b = if name.contains(".sub.") { self.substitute(&b, &u, req, &q) } else { b };
                    r.chunks = vec![(0.0, b)];
                    r
                }
                Err(_) => Resp::new(404, "text/plain", b"not found".to_vec()),
            }
        };
        if let Some((_, pipe)) = q.iter().find(|p| p.0 == "pipe") {
            self.pipes(pipe, &mut resp, &u, req, &q);
        }
        resp
    }

    fn pipes(&mut self, pipe: &str, resp: &mut Resp, u: &Url, req: &Req, q: &[(String, String)]) {
        for f in split_pipes(pipe) {
            let (name, args) = match f.split_once('(') {
                Some((n, a)) => (n.trim().to_string(), split_args(a.strip_suffix(')').unwrap_or(a))),
                None => (f.trim().to_string(), Vec::new()),
            };
            match name.as_str() {
                "header" if args.len() >= 2 => {
                    let append = args.get(2).is_some_and(|a| a.eq_ignore_ascii_case("true"));
                    if !append {
                        resp.headers.retain(|h| !h.0.eq_ignore_ascii_case(&args[0]));
                    }
                    resp.headers.push((args[0].clone(), args[1].clone()));
                }
                "status" if !args.is_empty() => {
                    resp.status = args[0].parse().unwrap_or(200);
                    resp.text = match resp.status {
                        200 => "OK",
                        404 => "Not Found",
                        _ => "",
                    }
                    .into();
                }
                "sub" => {
                    let b: Vec<u8> = resp.chunks.drain(..).flat_map(|c| c.1).collect();
                    resp.chunks = vec![(0.0, self.substitute(&b, u, req, q))];
                }
                _ => {}
            }
        }
    }

    /// `{{...}}` の置き換え（wptserve の sub の一部）
    fn substitute(&self, b: &[u8], u: &Url, req: &Req, q: &[(String, String)]) -> Vec<u8> {
        let s = String::from_utf8_lossy(b);
        let mut out = String::new();
        let mut rest: &str = &s;
        while let Some(i) = rest.find("{{") {
            out.push_str(&rest[..i]);
            let Some(j) = rest[i..].find("}}") else {
                out.push_str(&rest[i..]);
                rest = "";
                break;
            };
            let expr = rest[i + 2..i + j].trim();
            match sub_value(expr, u, req, q) {
                Some(v) => out.push_str(&v),
                None => out.push_str(&rest[i..i + j + 2]),
            }
            rest = &rest[i + j + 2..];
        }
        out.push_str(rest);
        out.into_bytes()
    }

    fn python(&mut self, file: &Path, req: &Req) -> Resp {
        if self.py.is_none() {
            let shim = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/common/wptserve_shim.py");
            let Ok(mut child) = Command::new("python3").arg("-I").arg(&shim).current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
                return Resp::new(500, "text/plain", b"python3 not found".to_vec());
            };
            let stdin = child.stdin.take().unwrap();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            self.py = Some(Py { child, stdin, stdout });
        }
        let hs: Vec<String> = req.headers.iter().map(|(k, v)| format!("[{},{}]", jstr(k), jstr(&latin1(v)))).collect();
        let line = format!("{{\"file\":{},\"method\":{},\"url\":{},\"headers\":[{}],\"body\":\"{}\"}}\n", jstr(&file.to_string_lossy()), jstr(req.method), jstr(req.url), hs.join(","), b64(req.body));
        let py = self.py.as_mut().unwrap();
        let mut got = String::new();
        if py.stdin.write_all(line.as_bytes()).is_err() || py.stdin.flush().is_err() || py.stdout.read_line(&mut got).unwrap_or(0) == 0 {
            self.py = None;
            return Resp::new(500, "text/plain", b"python handler died".to_vec());
        }
        let Some(j) = mini_json::parse(&got) else { return Resp::new(500, "text/plain", b"bad handler output".to_vec()) };
        Resp {
            status: j.get("status").map_or(500.0, |v| v.n()) as u16,
            text: j.get("text").map_or("", |v| v.s()).to_string(),
            headers: j.get("headers").map_or(&[][..], |v| v.arr()).iter().map(|p| (p.arr()[0].s().to_string(), p.arr()[1].s().to_string())).collect(),
            head_t: j.get("head_t").map_or(0.0, |v| v.n()),
            chunks: j.get("chunks").map_or(&[][..], |v| v.arr()).iter().map(|c| (c.arr()[0].n(), unb64(c.arr()[1].s()))).collect(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum CookieMode {
    Omit,
    SameOrigin,
    Include,
}

/// `a(..)|b(..)` や `a(..)b(..)` を 1 つずつに（引数の中の `\\` はそのまま残す）
fn split_pipes(p: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut depth, mut esc) = (String::new(), 0, false);
    for c in p.chars() {
        if esc {
            cur.push(c);
            esc = false;
            continue;
        }
        match c {
            '\\' => {
                esc = true;
                cur.push(c);
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
                if depth == 0 {
                    out.push(std::mem::take(&mut cur));
                }
            }
            '|' if depth == 0 => {
                if !cur.trim().is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

fn split_args(a: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut esc) = (String::new(), false);
    for c in a.chars() {
        if esc {
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ',' {
            out.push(std::mem::take(&mut cur).trim().to_string());
        } else {
            cur.push(c);
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn sub_value(expr: &str, u: &Url, req: &Req, q: &[(String, String)]) -> Option<String> {
    let idx = |s: &str| -> Vec<String> { s.split('[').skip(1).map(|p| p.trim_end_matches(']').to_string()).collect() };
    let head = expr.split('[').next().unwrap_or("").trim();
    let a = idx(expr);
    let sub = |pre: &str, base: &str| if pre.is_empty() { base.to_string() } else { format!("{}.{}", pre, base) };
    let dom = |n: &str| match n {
        "" => String::new(),
        "www" | "www1" | "www2" => n.to_string(),
        "天気の良い日" => "xn--n8j6ds53lwwkrqhv28a".into(),
        "élève" => "xn--lve-6lad".into(),
        _ => n.to_string(),
    };
    Some(match head {
        "host" => HOST.into(),
        "domains" => sub(&dom(a.first()?), HOST),
        "hosts" => {
            let base = if a.first().map(String::as_str) == Some("alt") { ALT_HOST } else { HOST };
            sub(&dom(a.get(1).map_or("", String::as_str)), base)
        }
        "ports" => {
            let i: usize = a.get(1)?.parse().ok()?;
            match a.first()?.as_str() {
                "http" => ["8000", "8001"].get(i)?.to_string(),
                "https" => ["8443", "8444"].get(i)?.to_string(),
                "https-public" => "8446".into(),
                "ws" => "8666".into(),
                "wss" => "8667".into(),
                "h2" => "9000".into(),
                _ => return None,
            }
        }
        "location" => match a.first()?.as_str() {
            "host" => if matches!(u.port, 80 | 443) { u.host.clone() } else { format!("{}:{}", u.host, u.port) },
            "hostname" => u.host.clone(),
            "port" => u.port.to_string(),
            "scheme" => u.scheme.clone(),
            "server" => u.origin(),
            "path" => u.path.clone(),
            "query" => if u.query.is_empty() { String::new() } else { format!("?{}", u.query) },
            "pathname" => u.path.clone(),
            _ => return None,
        },
        "GET" => { let k = a.first()?; q.iter().find(|p| &p.0 == k).map(|p| p.1.clone()).unwrap_or_default() }
        "headers" => { let k = a.first()?; req.headers.iter().find(|p| p.0.eq_ignore_ascii_case(k)).map(|p| p.1.clone()).unwrap_or_default() }
        "uuid()" => {
            let r: u64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
            format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", r as u32, (r >> 32) as u16, r & 0xfff, (r >> 12) & 0xfff, r & 0xffff_ffff_ffff)
        }
        _ => return None,
    })
}

fn headers_file(p: &Path) -> Vec<(String, String)> {
    let Ok(s) = std::fs::read_to_string(p) else { return Vec::new() };
    s.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

fn asis(b: &[u8]) -> Resp {
    let split = b.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, i + 4)).or_else(|| b.windows(2).position(|w| w == b"\n\n").map(|i| (i, i + 2)));
    let (head, body) = match split {
        Some((i, j)) => (&b[..i], b[j..].to_vec()),
        None => (b, Vec::new()),
    };
    let head = String::from_utf8_lossy(head);
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let mut it = status_line.splitn(3, ' ');
    it.next();
    let status = it.next().and_then(|s| s.parse().ok()).unwrap_or(200);
    let text = it.next().unwrap_or("").to_string();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    Resp { status, text, headers, head_t: 0.0, chunks: vec![(0.0, body)] }
}

/// 相対の Location を絶対 URL に
pub fn resolve(base: &str, loc: &str) -> Option<String> {
    if loc.contains("://") {
        return Some(loc.to_string());
    }
    let b = Url::parse(base)?;
    let origin = b.origin();
    if let Some(r) = loc.strip_prefix("//") {
        return Some(format!("{}://{}", b.scheme, r));
    }
    if loc.starts_with('/') {
        return Some(format!("{}{}", origin, loc));
    }
    if loc.starts_with('?') {
        return Some(format!("{}{}{}", origin, b.path, loc));
    }
    let dir = &b.path[..b.path.rfind('/').map_or(0, |i| i + 1)];
    let mut segs: Vec<&str> = dir.split('/').collect();
    segs.pop();
    let (lp, lq) = loc.split_once('?').map_or((loc, None), |(p, q)| (p, Some(q)));
    for s in lp.split('/') {
        match s {
            "." => {}
            ".." => {
                if segs.len() > 1 {
                    segs.pop();
                }
            }
            s => segs.push(s),
        }
    }
    Some(format!("{}{}{}", origin, segs.join("/"), lq.map_or(String::new(), |q| format!("?{}", q))))
}

/// Referer の値（Referrer Policy の決まりどおり）
pub fn referer(referrer: &str, policy: &str, target: &str) -> Option<String> {
    let r = Url::parse(referrer)?;
    let t = Url::parse(target)?;
    let full = referrer.split('#').next().unwrap().to_string();
    let full = match full.split_once("://") {
        Some((s, rest)) if rest.split('/').next().unwrap_or("").contains('@') => {
            let (auth, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            format!("{}://{}{}", s, auth.rsplit('@').next().unwrap(), tail)
        }
        _ => full,
    };
    let origin = format!("{}/", r.origin());
    let same = r.origin() == t.origin();
    let downgrade = r.scheme == "https" && t.scheme != "https";
    match policy {
        "no-referrer" => None,
        "no-referrer-when-downgrade" => (!downgrade).then_some(full),
        "same-origin" => same.then_some(full),
        "origin" => Some(origin),
        "strict-origin" => (!downgrade).then_some(origin),
        "origin-when-cross-origin" => Some(if same { full } else { origin }),
        "unsafe-url" => Some(full),
        _ => {
            if same {
                Some(full)
            } else if downgrade {
                None
            } else {
                Some(origin)
            }
        }
    }
}

pub fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "html" | "htm" => "text/html; charset=utf-8",
        "xhtml" | "xht" => "application/xhtml+xml",
        "xml" => "text/xml",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "txt" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}
