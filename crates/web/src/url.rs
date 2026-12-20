//! WHATWG URL の解析・直列化（JS に依存しない）
//!
//! ドメインの ASCII 化は `idna`。

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum Path {
    /// 「/」で始まらない不透明なパス（mailto:x など）
    Opaque(String),
    List(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Url {
    pub scheme: String,
    pub username: String,
    pub password: String,
    /// 直列化したホスト（IPv6 は [] つき）。空ホストは Some("")
    pub host: Option<String>,
    pub port: Option<u16>,
    pub path: Path,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum St {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Hostname,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

// ---- パーセントエンコード ----

#[derive(Clone, Copy, PartialEq)]
pub enum Set {
    C0,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    Userinfo,
    Component,
    Form,
}

fn in_set(set: Set, c: u32) -> bool {
    if c <= 0x1f || c > 0x7e {
        return true;
    }
    let ch = c as u8 as char;
    let frag = matches!(ch, ' ' | '"' | '<' | '>' | '`');
    let query = matches!(ch, ' ' | '"' | '#' | '<' | '>');
    let path = query || matches!(ch, '?' | '^' | '`' | '{' | '}');
    let user = path || matches!(ch, '/' | ':' | ';' | '=' | '@' | '[' | '\\' | ']' | '^' | '|');
    let comp = user || matches!(ch, '$' | '%' | '&' | '+' | ',');
    match set {
        Set::C0 => false,
        Set::Fragment => frag,
        Set::Query => query,
        Set::SpecialQuery => query || ch == '\'',
        Set::Path => path,
        Set::Userinfo => user,
        Set::Component => comp,
        Set::Form => comp || matches!(ch, '!' | '\'' | '(' | ')' | '~'),
    }
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub fn encode_char(out: &mut String, c: char, set: Set) {
    let mut b = [0u8; 4];
    let s = c.encode_utf8(&mut b);
    if c.is_ascii() && !in_set(set, c as u32) {
        out.push(c);
        return;
    }
    if set == Set::Form && c == ' ' {
        out.push('+');
        return;
    }
    for &x in s.as_bytes() {
        out.push('%');
        out.push(HEX[(x >> 4) as usize] as char);
        out.push(HEX[(x & 15) as usize] as char);
    }
}

pub fn encode_str(s: &str, set: Set) -> String {
    let mut o = String::new();
    for c in s.chars() {
        encode_char(&mut o, c, set);
    }
    o
}

fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode(s: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() && hexval(s[i + 1]).is_some() && hexval(s[i + 2]).is_some() {
            o.push(hexval(s[i + 1]).unwrap() * 16 + hexval(s[i + 2]).unwrap());
            i += 3;
        } else {
            o.push(s[i]);
            i += 1;
        }
    }
    o
}

/// application/x-www-form-urlencoded の値を復号する（+ は空白）
pub fn form_decode(s: &str) -> String {
    let b: Vec<u8> = s.bytes().map(|c| if c == b'+' { b' ' } else { c }).collect();
    String::from_utf8_lossy(&percent_decode(&b)).into_owned()
}

// ---- ホスト ----

fn is_special(s: &str) -> bool {
    matches!(s, "http" | "https" | "ws" | "wss" | "ftp" | "file")
}

pub fn default_port(s: &str) -> Option<u16> {
    match s {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

fn forbidden_host(c: char) -> bool {
    matches!(c, '\0' | '\t' | '\n' | '\r' | ' ' | '#' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|')
}

fn forbidden_domain(c: char) -> bool {
    forbidden_host(c) || (c as u32) <= 0x1f || c == '%' || c == '\x7f'
}

// punycode（RFC 3492）
pub(crate) fn punycode_encode(input: &[char]) -> Option<String> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    let mut out = String::new();
    for &c in input {
        if c.is_ascii() {
            out.push(c);
        }
    }
    let b = out.len() as u32;
    let mut h = b;
    if b > 0 {
        out.push('-');
    }
    let mut n: u32 = 128;
    let mut delta: u32 = 0;
    let mut bias: u32 = 72;
    let adapt = |mut delta: u32, num: u32, first: bool| -> u32 {
        delta = if first { delta / DAMP } else { delta / 2 };
        delta += delta / num;
        let mut k = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            k += BASE;
        }
        k + (BASE - TMIN + 1) * delta / (delta + SKEW)
    };
    let digit = |d: u32| -> char { if d < 26 { (b'a' + d as u8) as char } else { (b'0' + (d - 26) as u8) as char } };
    while (h as usize) < input.len() {
        let m = input.iter().map(|&c| c as u32).filter(|&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in input {
            let c = c as u32;
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias { TMIN } else if k >= bias + TMAX { TMAX } else { k - bias };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                bias = adapt(delta, h + 1, h == b);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(out)
}

pub use crate::idna::domain_to_ascii;

fn ends_in_number(s: &str) -> bool {
    let mut parts: Vec<&str> = s.split('.').collect();
    if parts.last() == Some(&"") {
        if parts.len() == 1 {
            return false;
        }
        parts.pop();
    }
    let last = parts[parts.len() - 1];
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    parse_ipv4_number(last).is_some()
}

/// 0x・0 つきを含む数（失敗は None）
fn parse_ipv4_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if s.len() >= 2 && (s.starts_with("0x") || s.starts_with("0X")) {
        (&s[2..], 16)
    } else if s.len() >= 2 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    if digits.is_empty() {
        return Some(0);
    }
    let mut v: u64 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix)? as u64;
        v = v.checked_mul(radix as u64)?.checked_add(d)?;
        if v > u64::from(u32::MAX) * 256 {
            v = u64::from(u32::MAX) * 256; // 大きすぎる値は丸める（のちに失敗になる）
        }
    }
    Some(v)
}

fn parse_ipv4(s: &str) -> Option<u32> {
    let mut parts: Vec<&str> = s.split('.').collect();
    if parts.last() == Some(&"") && parts.len() > 1 {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let mut nums = Vec::new();
    for p in &parts {
        nums.push(parse_ipv4_number(p)?);
    }
    let n = nums.len();
    for &x in &nums[..n - 1] {
        if x > 255 {
            return None;
        }
    }
    let last = nums[n - 1];
    if last >= 256u64.pow((5 - n) as u32) {
        return None;
    }
    let mut ip = last;
    for (i, &x) in nums[..n - 1].iter().enumerate() {
        ip += x * 256u64.pow((3 - i) as u32);
    }
    Some(ip as u32)
}

fn parse_ipv6(s: &str) -> Option<[u16; 8]> {
    let c: Vec<char> = s.chars().collect();
    let mut addr = [0u16; 8];
    let mut piece = 0usize;
    let mut compress: Option<usize> = None;
    let mut p = 0usize;
    let at = |i: usize| c.get(i).copied();
    if at(p) == Some(':') {
        if at(p + 1) != Some(':') {
            return None;
        }
        p += 2;
        piece += 1;
        compress = Some(piece);
    }
    while p < c.len() {
        if piece == 8 {
            return None;
        }
        if at(p) == Some(':') {
            if compress.is_some() {
                return None;
            }
            p += 1;
            piece += 1;
            compress = Some(piece);
            continue;
        }
        let mut value: u32 = 0;
        let mut length = 0;
        while length < 4 && at(p).is_some_and(|x| x.is_ascii_hexdigit()) {
            value = value * 16 + at(p).unwrap().to_digit(16).unwrap();
            p += 1;
            length += 1;
        }
        if at(p) == Some('.') {
            if length == 0 {
                return None;
            }
            p -= length;
            if piece > 6 {
                return None;
            }
            let mut seen = 0;
            while p < c.len() {
                let mut v4: Option<u32> = None;
                if seen > 0 {
                    if at(p) == Some('.') && seen < 4 {
                        p += 1;
                    } else {
                        return None;
                    }
                }
                if !at(p).is_some_and(|x| x.is_ascii_digit()) {
                    return None;
                }
                while let Some(d) = at(p).and_then(|x| x.to_digit(10)) {
                    match v4 {
                        None => v4 = Some(d),
                        Some(0) => return None,
                        Some(v) => v4 = Some(v * 10 + d),
                    }
                    if v4.unwrap() > 255 {
                        return None;
                    }
                    p += 1;
                }
                addr[piece] = (addr[piece] as u32 * 0x100 + v4.unwrap()) as u16;
                seen += 1;
                if seen == 2 || seen == 4 {
                    piece += 1;
                }
            }
            if seen != 4 {
                return None;
            }
            break;
        } else if at(p) == Some(':') {
            p += 1;
            if p >= c.len() {
                return None;
            }
        } else if p < c.len() {
            return None;
        }
        addr[piece] = value as u16;
        piece += 1;
    }
    if let Some(cp) = compress {
        let mut swaps = piece - cp;
        piece = 7;
        while piece != 0 && swaps > 0 {
            addr.swap(piece, cp + swaps - 1);
            piece -= 1;
            swaps -= 1;
        }
    } else if piece != 8 {
        return None;
    }
    Some(addr)
}

fn serialize_ipv6(a: &[u16; 8]) -> String {
    // 0 が続く最長の部分（2 つ以上）を ::
    let (mut best, mut best_len) = (usize::MAX, 0);
    let mut i = 0;
    while i < 8 {
        if a[i] == 0 {
            let s = i;
            while i < 8 && a[i] == 0 {
                i += 1;
            }
            if i - s > best_len {
                best = s;
                best_len = i - s;
            }
        } else {
            i += 1;
        }
    }
    if best_len < 2 {
        best = usize::MAX;
    }
    let mut o = String::from("[");
    let mut ignore0 = false;
    for (i, &x) in a.iter().enumerate() {
        if ignore0 && x == 0 {
            continue;
        }
        ignore0 = false;
        if best == i {
            o.push_str(if i == 0 { "::" } else { ":" });
            ignore0 = true;
            continue;
        }
        o.push_str(&alloc::format!("{:x}", x));
        if i != 7 {
            o.push(':');
        }
    }
    o.push(']');
    o
}

/// ホストを解析して直列化する
pub fn parse_host(input: &str, opaque: bool) -> Option<String> {
    if let Some(rest) = input.strip_prefix('[') {
        let inner = rest.strip_suffix(']')?;
        return Some(serialize_ipv6(&parse_ipv6(inner)?));
    }
    if opaque {
        if input.chars().any(forbidden_host) {
            return None;
        }
        return Some(encode_str(input, Set::C0));
    }
    let decoded = String::from_utf8_lossy(&percent_decode(input.as_bytes())).into_owned();
    let ascii = domain_to_ascii(&decoded)?;
    if ascii.is_empty() || ascii.chars().any(forbidden_domain) {
        return None;
    }
    if ends_in_number(&ascii) {
        let ip = parse_ipv4(&ascii)?;
        return Some(alloc::format!("{}.{}.{}.{}", ip >> 24, (ip >> 16) & 255, (ip >> 8) & 255, ip & 255));
    }
    Some(ascii)
}

// ---- 補助 ----

fn is_drive(a: char, b: char) -> bool {
    a.is_ascii_alphabetic() && (b == ':' || b == '|')
}

fn is_norm_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn is_drive_str(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    c.len() == 2 && is_drive(c[0], c[1])
}

fn starts_with_drive(c: &[char]) -> bool {
    c.len() >= 2 && is_drive(c[0], c[1]) && (c.len() == 2 || matches!(c[2], '/' | '\\' | '?' | '#'))
}

fn is_single_dot(s: &str) -> bool {
    s == "." || s.eq_ignore_ascii_case("%2e")
}

fn is_double_dot(s: &str) -> bool {
    matches!(s.to_ascii_lowercase().as_str(), ".." | ".%2e" | "%2e." | "%2e%2e")
}

impl Url {
    fn empty() -> Url {
        Url {
            scheme: String::new(),
            username: String::new(),
            password: String::new(),
            host: None,
            port: None,
            path: Path::List(Vec::new()),
            query: None,
            fragment: None,
        }
    }

    pub fn is_special(&self) -> bool {
        is_special(&self.scheme)
    }

    fn has_opaque_path(&self) -> bool {
        matches!(self.path, Path::Opaque(_))
    }

    fn includes_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    fn cannot_have_creds(&self) -> bool {
        matches!(self.host.as_deref(), None | Some("")) || self.scheme == "file"
    }

    fn list(&mut self) -> &mut Vec<String> {
        if let Path::Opaque(_) = self.path {
            self.path = Path::List(Vec::new());
        }
        match &mut self.path {
            Path::List(l) => l,
            _ => unreachable!(),
        }
    }

    fn shorten_path(&mut self) {
        let file = self.scheme == "file";
        let l = self.list();
        if file && l.len() == 1 && is_norm_drive(&l[0]) {
            return;
        }
        l.pop();
    }

    /// 基準 URL つきで解析する
    pub fn parse(input: &str, base: Option<&Url>) -> Option<Url> {
        let mut u = Url::empty();
        let trimmed = input.trim_matches(|c: char| (c as u32) <= 0x20);
        let cleaned: String = trimmed.chars().filter(|&c| !matches!(c, '\t' | '\n' | '\r')).collect();
        run(&mut u, &cleaned, base, None).ok()?;
        Some(u)
    }

    /// 直列化（fragment を除くこともできる）
    pub fn serialize(&self, with_fragment: bool) -> String {
        let mut o = String::new();
        o.push_str(&self.scheme);
        o.push(':');
        if let Some(h) = &self.host {
            o.push_str("//");
            if self.includes_credentials() {
                o.push_str(&self.username);
                if !self.password.is_empty() {
                    o.push(':');
                    o.push_str(&self.password);
                }
                o.push('@');
            }
            o.push_str(h);
            if let Some(p) = self.port {
                o.push(':');
                o.push_str(&alloc::format!("{}", p));
            }
        } else if let Path::List(l) = &self.path {
            if l.len() > 1 && l[0].is_empty() {
                o.push_str("/.");
            }
        }
        o.push_str(&self.pathname());
        if let Some(q) = &self.query {
            o.push('?');
            o.push_str(q);
        }
        if with_fragment {
            if let Some(f) = &self.fragment {
                o.push('#');
                o.push_str(f);
            }
        }
        o
    }

    pub fn href(&self) -> String {
        self.serialize(true)
    }

    pub fn pathname(&self) -> String {
        match &self.path {
            Path::Opaque(s) => s.clone(),
            Path::List(l) => {
                let mut o = String::new();
                for s in l {
                    o.push('/');
                    o.push_str(s);
                }
                o
            }
        }
    }

    pub fn origin(&self) -> String {
        match self.scheme.as_str() {
            "http" | "https" | "ws" | "wss" | "ftp" => {
                let mut o = alloc::format!("{}://{}", self.scheme, self.host.as_deref().unwrap_or(""));
                if let Some(p) = self.port {
                    o.push_str(&alloc::format!(":{}", p));
                }
                o
            }
            "blob" => {
                if let Path::Opaque(p) = &self.path {
                    if let Some(u) = Url::parse(p, None) {
                        if u.scheme == "http" || u.scheme == "https" {
                            return u.origin();
                        }
                    }
                }
                String::from("null")
            }
            _ => String::from("null"),
        }
    }

    pub fn protocol(&self) -> String {
        alloc::format!("{}:", self.scheme)
    }

    pub fn hostname(&self) -> String {
        self.host.clone().unwrap_or_default()
    }

    /// host（ポートつき）
    pub fn host_port(&self) -> String {
        match (&self.host, self.port) {
            (None, _) => String::new(),
            (Some(h), None) => h.clone(),
            (Some(h), Some(p)) => alloc::format!("{}:{}", h, p),
        }
    }

    pub fn search(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => alloc::format!("?{}", q),
            _ => String::new(),
        }
    }

    pub fn hash(&self) -> String {
        match &self.fragment {
            Some(f) if !f.is_empty() => alloc::format!("#{}", f),
            _ => String::new(),
        }
    }

    // ---- setter（失敗したら何も変えない） ----

    pub fn set_protocol(&mut self, v: &str) {
        let mut t = self.clone();
        if run(&mut t, &alloc::format!("{}:", v), None, Some(St::SchemeStart)).is_ok() {
            *self = t;
        }
    }

    pub fn set_username(&mut self, v: &str) {
        if self.cannot_have_creds() {
            return;
        }
        self.username = encode_str(v, Set::Userinfo);
    }

    pub fn set_password(&mut self, v: &str) {
        if self.cannot_have_creds() {
            return;
        }
        self.password = encode_str(v, Set::Userinfo);
    }

    pub fn set_host(&mut self, v: &str) {
        if self.has_opaque_path() {
            return;
        }
        let mut t = self.clone();
        // 失敗は host の変更より前に起きる。port だけが失敗したときは host を残す
        let _ = run(&mut t, v, None, Some(St::Host));
        *self = t;
    }

    pub fn set_hostname(&mut self, v: &str) {
        if self.has_opaque_path() {
            return;
        }
        let mut t = self.clone();
        // 失敗は host の変更より前に起きる。port だけが失敗したときは host を残す
        let _ = run(&mut t, v, None, Some(St::Hostname));
        *self = t;
    }

    pub fn set_port(&mut self, v: &str) {
        if self.cannot_have_creds() {
            return;
        }
        if v.is_empty() {
            self.port = None;
            return;
        }
        let mut t = self.clone();
        if run(&mut t, v, None, Some(St::Port)).is_ok() {
            *self = t;
        }
    }

    pub fn set_pathname(&mut self, v: &str) {
        if self.has_opaque_path() {
            return;
        }
        let mut t = self.clone();
        t.path = Path::List(Vec::new());
        if run(&mut t, v, None, Some(St::PathStart)).is_ok() {
            *self = t;
        }
    }

    pub fn set_search(&mut self, v: &str) {
        if v.is_empty() {
            self.query = None;
            return;
        }
        let v = v.strip_prefix('?').unwrap_or(v);
        let cleaned: String = v.chars().filter(|&c| !matches!(c, '\t' | '\n' | '\r')).collect();
        self.query = Some(String::new());
        let mut t = self.clone();
        if run(&mut t, &cleaned, None, Some(St::Query)).is_ok() {
            *self = t;
        }
    }

    pub fn set_hash(&mut self, v: &str) {
        if v.is_empty() {
            self.fragment = None;
            return;
        }
        let v = v.strip_prefix('#').unwrap_or(v);
        let cleaned: String = v.chars().filter(|&c| !matches!(c, '\t' | '\n' | '\r')).collect();
        self.fragment = Some(String::new());
        let mut t = self.clone();
        if run(&mut t, &cleaned, None, Some(St::Fragment)).is_ok() {
            *self = t;
        }
    }
}

/// 状態機械。Err は失敗
fn run(url: &mut Url, input: &str, base: Option<&Url>, over: Option<St>) -> Result<(), ()> {
    // 基本の URL 解析と同じく、タブと改行は取り除く
    let chars: Vec<char> = input.chars().filter(|&c| !matches!(c, '\t' | '\n' | '\r')).collect();
    let mut state = over.unwrap_or(St::SchemeStart);
    let mut buffer = String::new();
    let mut at_seen = false;
    let mut inside_brackets = false;
    let mut password_seen = false;
    let mut p: isize = 0;
    let n = chars.len() as isize;
    loop {
        let c: Option<char> = if p >= 0 && p < n { Some(chars[p as usize]) } else { None };
        let special = url.is_special();
        let rest_starts = |off: isize, ch: char| -> bool { p + off >= 0 && p + off < n && chars[(p + off) as usize] == ch };
        match state {
            St::SchemeStart => {
                if let Some(ch) = c.filter(|x| x.is_ascii_alphabetic()) {
                    buffer.push(ch.to_ascii_lowercase());
                    state = St::Scheme;
                } else if over.is_none() {
                    state = St::NoScheme;
                    p -= 1;
                } else {
                    return Err(());
                }
            }
            St::Scheme => {
                if let Some(ch) = c.filter(|x| x.is_ascii_alphanumeric() || matches!(x, '+' | '-' | '.')) {
                    buffer.push(ch.to_ascii_lowercase());
                } else if c == Some(':') {
                    if over.is_some() {
                        if is_special(&url.scheme) != is_special(&buffer) {
                            return Ok(());
                        }
                        if (url.includes_credentials() || url.port.is_some()) && buffer == "file" {
                            return Ok(());
                        }
                        if url.scheme == "file" && url.host.as_deref() == Some("") {
                            return Ok(());
                        }
                    }
                    url.scheme = core::mem::take(&mut buffer);
                    if over.is_some() {
                        if url.port == default_port(&url.scheme) {
                            url.port = None;
                        }
                        return Ok(());
                    }
                    let special = url.is_special();
                    if url.scheme == "file" {
                        state = St::File;
                    } else if special && base.is_some_and(|b| b.scheme == url.scheme) {
                        state = St::SpecialRelativeOrAuthority;
                    } else if special {
                        state = St::SpecialAuthoritySlashes;
                    } else if rest_starts(1, '/') {
                        state = St::PathOrAuthority;
                        p += 1;
                    } else {
                        url.path = Path::Opaque(String::new());
                        state = St::OpaquePath;
                    }
                } else if over.is_none() {
                    buffer.clear();
                    state = St::NoScheme;
                    p = -1;
                } else {
                    return Err(());
                }
            }
            St::NoScheme => {
                let Some(b) = base else { return Err(()) };
                if b.has_opaque_path() && c != Some('#') {
                    return Err(());
                } else if b.has_opaque_path() {
                    url.scheme = b.scheme.clone();
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    url.fragment = Some(String::new());
                    state = St::Fragment;
                } else if b.scheme != "file" {
                    state = St::Relative;
                    p -= 1;
                } else {
                    state = St::File;
                    p -= 1;
                }
            }
            St::SpecialRelativeOrAuthority => {
                if c == Some('/') && rest_starts(1, '/') {
                    state = St::SpecialAuthorityIgnoreSlashes;
                    p += 1;
                } else {
                    state = St::Relative;
                    p -= 1;
                }
            }
            St::PathOrAuthority => {
                if c == Some('/') {
                    state = St::Authority;
                } else {
                    state = St::Path;
                    p -= 1;
                }
            }
            St::Relative => {
                let b = base.ok_or(())?;
                url.scheme = b.scheme.clone();
                if c == Some('/') || (is_special(&b.scheme) && c == Some('\\')) {
                    state = St::RelativeSlash;
                } else {
                    url.username = b.username.clone();
                    url.password = b.password.clone();
                    url.host = b.host.clone();
                    url.port = b.port;
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    if c == Some('?') {
                        url.query = Some(String::new());
                        state = St::Query;
                    } else if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = St::Fragment;
                    } else if c.is_some() {
                        url.query = None;
                        url.shorten_path();
                        state = St::Path;
                        p -= 1;
                    }
                }
            }
            St::RelativeSlash => {
                if special && (c == Some('/') || c == Some('\\')) {
                    state = St::SpecialAuthorityIgnoreSlashes;
                } else if c == Some('/') {
                    state = St::Authority;
                } else {
                    let b = base.ok_or(())?;
                    url.username = b.username.clone();
                    url.password = b.password.clone();
                    url.host = b.host.clone();
                    url.port = b.port;
                    state = St::Path;
                    p -= 1;
                }
            }
            St::SpecialAuthoritySlashes => {
                if c == Some('/') && rest_starts(1, '/') {
                    state = St::SpecialAuthorityIgnoreSlashes;
                    p += 1;
                } else {
                    state = St::SpecialAuthorityIgnoreSlashes;
                    p -= 1;
                }
            }
            St::SpecialAuthorityIgnoreSlashes => {
                if c != Some('/') && c != Some('\\') {
                    state = St::Authority;
                    p -= 1;
                }
            }
            St::Authority => {
                if c == Some('@') {
                    if at_seen {
                        buffer.insert_str(0, "%40");
                    }
                    at_seen = true;
                    for ch in buffer.chars() {
                        if ch == ':' && !password_seen {
                            password_seen = true;
                            continue;
                        }
                        if password_seen {
                            encode_char(&mut url.password, ch, Set::Userinfo);
                        } else {
                            encode_char(&mut url.username, ch, Set::Userinfo);
                        }
                    }
                    buffer.clear();
                } else if matches!(c, None | Some('/') | Some('?') | Some('#')) || (special && c == Some('\\')) {
                    if at_seen && buffer.is_empty() {
                        return Err(());
                    }
                    p -= buffer.chars().count() as isize + 1;
                    buffer.clear();
                    state = St::Host;
                } else {
                    buffer.push(c.unwrap());
                }
            }
            St::Host | St::Hostname => {
                if over.is_some() && url.scheme == "file" {
                    p -= 1;
                    state = St::FileHost;
                } else if c == Some(':') && !inside_brackets {
                    if buffer.is_empty() {
                        return Err(());
                    }
                    if over == Some(St::Hostname) {
                        return Err(());
                    }
                    url.host = Some(parse_host(&buffer, !special).ok_or(())?);
                    buffer.clear();
                    state = St::Port;
                } else if matches!(c, None | Some('/') | Some('?') | Some('#')) || (special && c == Some('\\')) {
                    p -= 1;
                    if special && buffer.is_empty() {
                        return Err(());
                    } else if over.is_some() && buffer.is_empty() && (url.includes_credentials() || url.port.is_some()) {
                        return Err(());
                    }
                    url.host = Some(parse_host(&buffer, !special).ok_or(())?);
                    buffer.clear();
                    state = St::PathStart;
                    if over.is_some() {
                        return Ok(());
                    }
                } else {
                    let ch = c.unwrap();
                    if ch == '[' {
                        inside_brackets = true;
                    }
                    if ch == ']' {
                        inside_brackets = false;
                    }
                    buffer.push(ch);
                }
            }
            St::Port => {
                if let Some(ch) = c.filter(|x| x.is_ascii_digit()) {
                    buffer.push(ch);
                } else if matches!(c, None | Some('/') | Some('?') | Some('#')) || (special && c == Some('\\')) || over.is_some() {
                    if !buffer.is_empty() {
                        let mut port: u32 = 0;
                        for d in buffer.chars() {
                            port = port * 10 + d.to_digit(10).unwrap();
                            if port > 65535 {
                                return Err(());
                            }
                        }
                        url.port = if default_port(&url.scheme) == Some(port as u16) { None } else { Some(port as u16) };
                        buffer.clear();
                        if over.is_some() {
                            return Ok(());
                        }
                    }
                    if over.is_some() {
                        return Ok(());
                    }
                    state = St::PathStart;
                    p -= 1;
                } else {
                    return Err(());
                }
            }
            St::File => {
                url.scheme = String::from("file");
                url.host = Some(String::new());
                if c == Some('/') || c == Some('\\') {
                    state = St::FileSlash;
                } else if let Some(b) = base.filter(|b| b.scheme == "file") {
                    url.host = b.host.clone();
                    url.path = b.path.clone();
                    url.query = b.query.clone();
                    if c == Some('?') {
                        url.query = Some(String::new());
                        state = St::Query;
                    } else if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = St::Fragment;
                    } else if c.is_some() {
                        url.query = None;
                        if !starts_with_drive(&chars[p as usize..]) {
                            url.shorten_path();
                        } else {
                            url.path = Path::List(Vec::new());
                        }
                        state = St::Path;
                        p -= 1;
                    }
                } else {
                    state = St::Path;
                    p -= 1;
                }
            }
            St::FileSlash => {
                if c == Some('/') || c == Some('\\') {
                    state = St::FileHost;
                } else {
                    if let Some(b) = base.filter(|b| b.scheme == "file") {
                        url.host = b.host.clone();
                        let rest = if p >= 0 && p <= n { &chars[p as usize..] } else { &chars[..0] };
                        if !starts_with_drive(rest) {
                            if let Path::List(l) = &b.path {
                                if !l.is_empty() && is_norm_drive(&l[0]) {
                                    url.list().push(l[0].clone());
                                }
                            }
                        }
                    }
                    state = St::Path;
                    p -= 1;
                }
            }
            St::FileHost => {
                if matches!(c, None | Some('/') | Some('\\') | Some('?') | Some('#')) {
                    p -= 1;
                    if over.is_none() && is_drive_str(&buffer) {
                        state = St::Path;
                    } else if buffer.is_empty() {
                        url.host = Some(String::new());
                        if over.is_some() {
                            return Ok(());
                        }
                        state = St::PathStart;
                    } else {
                        let mut h = parse_host(&buffer, !special).ok_or(())?;
                        if h == "localhost" {
                            h.clear();
                        }
                        url.host = Some(h);
                        if over.is_some() {
                            return Ok(());
                        }
                        buffer.clear();
                        state = St::PathStart;
                    }
                } else {
                    buffer.push(c.unwrap());
                }
            }
            St::PathStart => {
                if special {
                    state = St::Path;
                    if c != Some('/') && c != Some('\\') {
                        p -= 1;
                    }
                } else if over.is_none() && c == Some('?') {
                    url.query = Some(String::new());
                    state = St::Query;
                } else if over.is_none() && c == Some('#') {
                    url.fragment = Some(String::new());
                    state = St::Fragment;
                } else if c.is_some() {
                    state = St::Path;
                    if c != Some('/') {
                        p -= 1;
                    }
                } else if over.is_some() && url.host.is_none() {
                    url.list().push(String::new());
                }
            }
            St::Path => {
                let slash = c == Some('/') || (special && c == Some('\\'));
                if c.is_none() || slash || (over.is_none() && (c == Some('?') || c == Some('#'))) {
                    if is_double_dot(&buffer) {
                        url.shorten_path();
                        if !slash {
                            url.list().push(String::new());
                        }
                    } else if is_single_dot(&buffer) && !slash {
                        url.list().push(String::new());
                    } else if !is_single_dot(&buffer) {
                        if url.scheme == "file" && url.list().is_empty() && is_drive_str(&buffer) {
                            let first: String = buffer.chars().next().unwrap().into();
                            buffer = alloc::format!("{}:", first);
                        }
                        let seg = core::mem::take(&mut buffer);
                        url.list().push(seg);
                    }
                    buffer.clear();
                    if c == Some('?') {
                        url.query = Some(String::new());
                        state = St::Query;
                    }
                    if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = St::Fragment;
                    }
                } else {
                    encode_char(&mut buffer, c.unwrap(), Set::Path);
                }
            }
            St::OpaquePath => {
                if matches!(c, Some('?' | '#')) {
                    // ? や # の前の末尾の空白は %20 にする
                    if let Path::Opaque(s) = &mut url.path {
                        if s.ends_with(' ') {
                            s.pop();
                            s.push_str("%20");
                        }
                    }
                }
                if c == Some('?') {
                    url.query = Some(String::new());
                    state = St::Query;
                } else if c == Some('#') {
                    url.fragment = Some(String::new());
                    state = St::Fragment;
                } else if let Some(ch) = c {
                    if let Path::Opaque(s) = &mut url.path {
                        encode_char(s, ch, Set::C0);
                    }
                }
            }
            St::Query => {
                if (over.is_none() && c == Some('#')) || c.is_none() {
                    let set = if special { Set::SpecialQuery } else { Set::Query };
                    let enc = encode_str(&buffer, set);
                    url.query.get_or_insert_with(String::new).push_str(&enc);
                    buffer.clear();
                    if c == Some('#') {
                        url.fragment = Some(String::new());
                        state = St::Fragment;
                    }
                } else {
                    buffer.push(c.unwrap());
                }
            }
            St::Fragment => {
                if let Some(ch) = c {
                    encode_char(url.fragment.get_or_insert_with(String::new), ch, Set::Fragment);
                }
            }
        }
        p += 1;
        if p > n {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<String> {
        Url::parse(s, None).map(|u| u.href())
    }
    fn pb(s: &str, b: &str) -> Option<String> {
        let base = Url::parse(b, None).unwrap();
        Url::parse(s, Some(&base)).map(|u| u.href())
    }

    #[test]
    fn basic() {
        assert_eq!(p("http://example.com").unwrap(), "http://example.com/");
        assert_eq!(p("HTTP://EXAMPLE.com:80/a").unwrap(), "http://example.com/a");
        assert_eq!(p("https://example.com:443/").unwrap(), "https://example.com/");
        assert_eq!(p("http://example.com:8080/a?b#c").unwrap(), "http://example.com:8080/a?b#c");
        assert_eq!(p("  http://a.com/ \n").unwrap(), "http://a.com/");
        assert_eq!(p("ht\ttp://a.com/\nx").unwrap(), "http://a.com/x");
        assert_eq!(p("http://user:pa ss@host/").unwrap(), "http://user:pa%20ss@host/");
        assert_eq!(p("http://u@host/").unwrap(), "http://u@host/");
        assert_eq!(p("http://:p@host/").unwrap(), "http://:p@host/");
        assert_eq!(p("http://a@b@host/").unwrap(), "http://a%40b@host/");
        assert_eq!(p("http:\\\\a.com\\x\\y").unwrap(), "http://a.com/x/y");
        assert_eq!(p("http:a.com").unwrap(), "http://a.com/");
        assert_eq!(p("http:///a.com/x").unwrap(), "http://a.com/x");
        assert!(p("http://").is_none());
        assert!(p("http://a b/").is_none());
        assert!(p("http://a.com:99999/").is_none());
        assert!(p("http://a.com:x/").is_none());
        assert!(p("/relative").is_none());
        assert!(p("").is_none());
        assert!(p("1http://x").is_none());
    }

    #[test]
    fn relative() {
        let b = "http://a.com/b/c/d;p?q#f";
        assert_eq!(pb("g", b).unwrap(), "http://a.com/b/c/g");
        assert_eq!(pb("./g", b).unwrap(), "http://a.com/b/c/g");
        assert_eq!(pb("g/", b).unwrap(), "http://a.com/b/c/g/");
        assert_eq!(pb("/g", b).unwrap(), "http://a.com/g");
        assert_eq!(pb("//g", b).unwrap(), "http://g/");
        assert_eq!(pb("?y", b).unwrap(), "http://a.com/b/c/d;p?y");
        assert_eq!(pb("g?y", b).unwrap(), "http://a.com/b/c/g?y");
        assert_eq!(pb("#s", b).unwrap(), "http://a.com/b/c/d;p?q#s");
        assert_eq!(pb("g#s", b).unwrap(), "http://a.com/b/c/g#s");
        assert_eq!(pb("", b).unwrap(), "http://a.com/b/c/d;p?q");
        assert_eq!(pb(".", b).unwrap(), "http://a.com/b/c/");
        assert_eq!(pb("./", b).unwrap(), "http://a.com/b/c/");
        assert_eq!(pb("..", b).unwrap(), "http://a.com/b/");
        assert_eq!(pb("../", b).unwrap(), "http://a.com/b/");
        assert_eq!(pb("../g", b).unwrap(), "http://a.com/b/g");
        assert_eq!(pb("../..", b).unwrap(), "http://a.com/");
        assert_eq!(pb("../../g", b).unwrap(), "http://a.com/g");
        assert_eq!(pb("../../../g", b).unwrap(), "http://a.com/g");
        assert_eq!(pb("/./g", b).unwrap(), "http://a.com/g");
        assert_eq!(pb("g.", b).unwrap(), "http://a.com/b/c/g.");
        assert_eq!(pb("g/./h", b).unwrap(), "http://a.com/b/c/g/h");
        assert_eq!(pb("g/../h", b).unwrap(), "http://a.com/b/c/h");
        assert_eq!(pb("g;x=1/../y", b).unwrap(), "http://a.com/b/c/y");
        assert_eq!(pb("https:g", b).unwrap(), "https://g/");
        assert_eq!(pb("http:g", b).unwrap(), "http://a.com/b/c/g");
        assert_eq!(pb("\\g", b).unwrap(), "http://a.com/g");
        assert_eq!(pb("%2e%2E/x", "http://a/b/c").unwrap(), "http://a/x");
        assert_eq!(pb("a/%2e", "http://a/b/c").unwrap(), "http://a/b/a/");
        assert_eq!(pb("x", "http://a.com").unwrap(), "http://a.com/x");
        assert_eq!(pb("//h:81/p", "https://a.com/").unwrap(), "https://h:81/p");
    }

    #[test]
    fn dots() {
        assert_eq!(p("http://a/b/./c/../d").unwrap(), "http://a/b/d");
        assert_eq!(p("http://a/b/c/..").unwrap(), "http://a/b/");
        assert_eq!(p("http://a/b/c/.").unwrap(), "http://a/b/c/");
        assert_eq!(p("http://a/..").unwrap(), "http://a/");
        assert_eq!(p("http://a/%2e%2e/b").unwrap(), "http://a/b");
        assert_eq!(p("http://a//b").unwrap(), "http://a//b");
        assert_eq!(p("http://a/b//").unwrap(), "http://a/b//");
    }

    #[test]
    fn encoding() {
        assert_eq!(p("http://a/ b\"<>`{}").unwrap(), "http://a/%20b%22%3C%3E%60%7B%7D");
        assert_eq!(p("http://a/?q=a b'\"<>#x y").unwrap(), "http://a/?q=a%20b%27%22%3C%3E#x%20y");
        assert_eq!(p("foo://a/?q=a b'").unwrap(), "foo://a/?q=a%20b'");
        assert_eq!(p("http://a/#`<>\"").unwrap(), "http://a/#%60%3C%3E%22");
        assert_eq!(p("http://a/\u{e9}?\u{e9}#\u{e9}").unwrap(), "http://a/%C3%A9?%C3%A9#%C3%A9");
        assert_eq!(p("http://a/%zz%41").unwrap(), "http://a/%zz%41");
        assert_eq!(p("http://a/\u{1f600}").unwrap(), "http://a/%F0%9F%98%80");
        assert_eq!(p("mailto:a b@c.com?x y").unwrap(), "mailto:a b@c.com?x%20y");
        assert_eq!(p("data:text/plain,hi there#f").unwrap(), "data:text/plain,hi there#f");
        assert_eq!(p("javascript:alert(1)").unwrap(), "javascript:alert(1)");
        assert_eq!(p("http://a/?").unwrap(), "http://a/?");
        assert_eq!(p("http://a/#").unwrap(), "http://a/#");
    }

    #[test]
    fn hosts() {
        assert_eq!(p("http://EXAMPLE.COM./").unwrap(), "http://example.com./");
        assert_eq!(p("http://%41.com/").unwrap(), "http://a.com/");
        assert_eq!(p("http://192.168.0.1/").unwrap(), "http://192.168.0.1/");
        assert_eq!(p("http://0x7f.1/").unwrap(), "http://127.0.0.1/");
        assert_eq!(p("http://0300.0250.0.1/").unwrap(), "http://192.168.0.1/");
        assert_eq!(p("http://3232235521/").unwrap(), "http://192.168.0.1/");
        assert_eq!(p("http://1.2.3/").unwrap(), "http://1.2.0.3/");
        assert!(p("http://256.1.1.1/").is_none());
        assert!(p("http://1.2.3.4.5/").is_none());
        assert!(p("http://4294967296/").is_none());
        assert_eq!(p("http://1.2.3.4a/").unwrap(), "http://1.2.3.4a/");
        assert_eq!(p("http://[::1]/").unwrap(), "http://[::1]/");
        assert_eq!(p("http://[2001:DB8:0:0:0:0:0:1]:8080/x").unwrap(), "http://[2001:db8::1]:8080/x");
        assert_eq!(p("http://[0:0:0:0:0:0:0:0]/").unwrap(), "http://[::]/");
        assert_eq!(p("http://[1:0:0:2:0:0:0:3]/").unwrap(), "http://[1:0:0:2::3]/");
        assert_eq!(p("http://[::ffff:1.2.3.4]/").unwrap(), "http://[::ffff:102:304]/");
        assert!(p("http://[::1/").is_none());
        assert!(p("http://[1:2:3]/").is_none());
        assert_eq!(p("http://m\u{fc}nchen.de/").unwrap(), "http://xn--mnchen-3ya.de/");
        assert_eq!(p("http://\u{4f8b}\u{3048}.jp/").unwrap(), "http://xn--r8jz45g.jp/");
        assert_eq!(p("http://B\u{fc}cher.example/").unwrap(), "http://xn--bcher-kva.example/");
        assert_eq!(p("foo://EXAMPLE.com/").unwrap(), "foo://EXAMPLE.com/");
        assert_eq!(p("foo://a b/").is_none(), true);
        assert!(p("http://a%2fb/").is_none());
        assert_eq!(p("sc://\u{f1}/").unwrap(), "sc://%C3%B1/");
        assert_eq!(p("foo://[::1]:5/").unwrap(), "foo://[::1]:5/");
    }

    #[test]
    fn ports() {
        assert_eq!(p("http://a:0/").unwrap(), "http://a:0/");
        assert_eq!(p("http://a:00080/").unwrap(), "http://a/");
        assert_eq!(p("ws://a:80/").unwrap(), "ws://a/");
        assert_eq!(p("wss://a:443/").unwrap(), "wss://a/");
        assert_eq!(p("http://a:443/").unwrap(), "http://a:443/");
        assert_eq!(p("foo://a:80/").unwrap(), "foo://a:80/");
        assert_eq!(p("http://a:/x").unwrap(), "http://a/x");
        assert_eq!(p("http://a:65535").unwrap(), "http://a:65535/");
        assert!(p("http://a:65536").is_none());
    }

    #[test]
    fn files() {
        assert_eq!(p("file:///a/b").unwrap(), "file:///a/b");
        assert_eq!(p("file://localhost/a").unwrap(), "file:///a");
        assert_eq!(p("file://host/a").unwrap(), "file://host/a");
        assert_eq!(p("file:/a").unwrap(), "file:///a");
        assert_eq!(p("file:a").unwrap(), "file:///a");
        assert_eq!(p("file:///C|/x").unwrap(), "file:///C:/x");
        assert_eq!(p("file://C:/x").unwrap(), "file:///C:/x");
        assert_eq!(p("file:").unwrap(), "file:///");
        assert_eq!(pb("/x", "file:///C:/a/b").unwrap(), "file:///C:/x");
        assert_eq!(pb("..", "file:///C:/a/b").unwrap(), "file:///C:/");
        assert_eq!(pb("../..", "file:///C:/a/b").unwrap(), "file:///C:/");
        assert_eq!(pb("../../../x", "file:///C:/a/b").unwrap(), "file:///C:/x");
        assert_eq!(pb("c|/z", "file:///d:/a").unwrap(), "file:///c:/z");
        assert_eq!(pb("y", "file:///a/b").unwrap(), "file:///a/y");
        assert_eq!(pb("?q", "file:///a/b").unwrap(), "file:///a/b?q");
        assert_eq!(pb("//h/p", "file:///a/b").unwrap(), "file://h/p");
    }

    #[test]
    fn opaque() {
        let b = "mailto:a@b.com";
        assert!(pb("x", b).is_none());
        assert_eq!(pb("#f", b).unwrap(), "mailto:a@b.com#f");
        assert_eq!(p("about:blank").unwrap(), "about:blank");
        assert_eq!(p("blob:https://a.com/uuid").unwrap(), "blob:https://a.com/uuid");
        assert_eq!(p("web+x:/a/../b").unwrap(), "web+x:/b");
        assert_eq!(p("foo:/.//b").unwrap(), "foo:/.//b");
        assert_eq!(p("foo://a//b").unwrap(), "foo://a//b");
        assert_eq!(p("foo:////b").unwrap(), "foo:////b");
    }

    #[test]
    fn origin_and_parts() {
        let u = Url::parse("https://user:pw@Ex.com:8443/p/a?x=1#h", None).unwrap();
        assert_eq!(u.origin(), "https://ex.com:8443");
        assert_eq!(u.protocol(), "https:");
        assert_eq!(u.host_port(), "ex.com:8443");
        assert_eq!(u.hostname(), "ex.com");
        assert_eq!(u.pathname(), "/p/a");
        assert_eq!(u.search(), "?x=1");
        assert_eq!(u.hash(), "#h");
        assert_eq!(Url::parse("file:///a", None).unwrap().origin(), "null");
        assert_eq!(Url::parse("data:,x", None).unwrap().origin(), "null");
        assert_eq!(Url::parse("blob:https://a.com:1/u", None).unwrap().origin(), "https://a.com:1");
        let e = Url::parse("http://a/?", None).unwrap();
        assert_eq!(e.search(), "");
        assert_eq!(Url::parse("http://a/#", None).unwrap().hash(), "");
    }

    #[test]
    fn setters() {
        let mut u = Url::parse("http://a.com/p?q#h", None).unwrap();
        u.set_protocol("https");
        assert_eq!(u.href(), "https://a.com/p?q#h");
        u.set_protocol("foo");
        assert_eq!(u.href(), "https://a.com/p?q#h");
        u.set_host("b.org:99");
        assert_eq!(u.href(), "https://b.org:99/p?q#h");
        u.set_hostname("c.net");
        assert_eq!(u.href(), "https://c.net:99/p?q#h");
        u.set_port("443");
        assert_eq!(u.href(), "https://c.net/p?q#h");
        u.set_port("8080abc");
        assert_eq!(u.href(), "https://c.net:8080/p?q#h");
        u.set_port("abc");
        assert_eq!(u.href(), "https://c.net:8080/p?q#h");
        u.set_port("");
        assert_eq!(u.href(), "https://c.net/p?q#h");
        u.set_username("us er");
        u.set_password("p@ss");
        assert_eq!(u.href(), "https://us%20er:p%40ss@c.net/p?q#h");
        u.set_pathname("/x y/../z");
        assert_eq!(u.href(), "https://us%20er:p%40ss@c.net/z?q#h");
        u.set_search("a=b c");
        assert_eq!(u.search(), "?a=b%20c");
        u.set_search("?z");
        assert_eq!(u.search(), "?z");
        u.set_search("");
        assert_eq!(u.href(), "https://us%20er:p%40ss@c.net/z#h");
        u.set_hash("#n n");
        assert_eq!(u.hash(), "#n%20n");
        u.set_hash("");
        assert_eq!(u.href(), "https://us%20er:p%40ss@c.net/z");
        u.set_host("");
        assert_eq!(u.hostname(), "c.net");
        let mut m = Url::parse("mailto:a@b", None).unwrap();
        m.set_pathname("x");
        m.set_host("h");
        m.set_username("u");
        assert_eq!(m.href(), "mailto:a@b");
        let mut f = Url::parse("file:///a", None).unwrap();
        f.set_username("u");
        f.set_port("1");
        assert_eq!(f.href(), "file:///a");
        let mut s = Url::parse("http://a/", None).unwrap();
        s.set_pathname("");
        assert_eq!(s.href(), "http://a/");
        s.set_pathname("a/b");
        assert_eq!(s.href(), "http://a/a/b");
        s.set_hostname("1.2.3");
        assert_eq!(s.href(), "http://1.2.0.3/a/b");
    }

    #[test]
    fn forms() {
        assert_eq!(encode_str("a b&c=d/é*-._~!'()", Set::Form), "a+b%26c%3Dd%2F%C3%A9*-._%7E%21%27%28%29");
        assert_eq!(form_decode("a+b%20c%2"), "a b c%2");
        assert_eq!(form_decode("%C3%A9%ZZ"), "é%ZZ");
        assert_eq!(encode_str("a b", Set::Component), "a%20b");
    }
}
