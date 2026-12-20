//! URL の解析、相対 URL の解決、直列化（WHATWG URL Standard）

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// 受け付ける URL の長さの上限
pub const MAX_URL_LEN: usize = 1024 * 1024;
/// data: URL の長さの上限（バイト）
pub const MAX_DATA_URL_LEN: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UrlError {
    /// 相対 URL なのに、基準にする URL がない（または基準にできない）
    Relative,
    /// ホストが正しくない
    Host,
    /// 非 ASCII のホストで、Punycode への変換を持っていない文字を含む
    Idna,
    /// ポート番号が正しくない
    Port,
    TooLong,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HostKind {
    /// ホストを持たない（`data:` や `about:` など）
    None,
    Empty,
    Domain,
    Ipv4,
    Ipv6,
    /// 特別でないスキームのホスト。解釈せずに持つ
    Opaque,
}

/// 解析済みの URL。直列化した文字列と、各部分の位置を持つ
#[derive(Clone)]
pub struct Url {
    s: String,
    /// スキームの直後の ':' の位置
    scheme_end: u32,
    username_end: u32,
    host_start: u32,
    host_end: u32,
    port: Option<u16>,
    path_start: u32,
    /// '?' の位置。クエリがなければ fragment_start と同じ
    query_start: u32,
    /// '#' の位置。フラグメントがなければ全体の長さ
    fragment_start: u32,
    host: HostKind,
    opaque_path: bool,
}

impl PartialEq for Url {
    fn eq(&self, other: &Url) -> bool {
        self.s == other.s
    }
}

impl Eq for Url {}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.s)
    }
}

impl fmt::Debug for Url {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Url({:?})", self.s)
    }
}

// ---- パーセントエンコード ----

/// パーセントエンコードする ASCII 文字の集合（ビット n が文字 n）。制御文字と非 ASCII はいつもエンコードする
pub type EncodeSet = u128;

const fn with(set: EncodeSet, chars: &[u8]) -> EncodeSet {
    let mut set = set;
    let mut i = 0;
    while i < chars.len() {
        set |= 1 << chars[i];
        i += 1;
    }
    set
}

/// C0 制御文字と DEL
pub const C0_CONTROL: EncodeSet = 0xFFFF_FFFF | 1 << 0x7F;
pub const FRAGMENT: EncodeSet = with(C0_CONTROL, b" \"<>`");
pub const QUERY: EncodeSet = with(C0_CONTROL, b" \"#<>");
pub const SPECIAL_QUERY: EncodeSet = with(QUERY, b"'");
pub const PATH: EncodeSet = with(QUERY, b"?^`{}");
pub const USERINFO: EncodeSet = with(PATH, b"/:;=@[\\]|");
/// `encodeURIComponent` と同じ集合
pub const COMPONENT: EncodeSet = with(USERINFO, b"$%&+,");

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// `set` に入っているバイトと非 ASCII を %XX にして `out` に足す
pub fn percent_encode(out: &mut String, bytes: &[u8], set: EncodeSet) {
    let keep = |b: u8| b < 0x80 && set >> b & 1 == 0;
    let mut rest = bytes;
    while !rest.is_empty() {
        let n = rest.iter().position(|&b| !keep(b)).unwrap_or(rest.len());
        // ASCII だけなので、いつも UTF-8 として正しい
        out.push_str(core::str::from_utf8(&rest[..n]).unwrap_or_default());
        if let Some(&b) = rest.get(n) {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 15) as usize] as char);
            rest = &rest[n + 1..];
        } else {
            break;
        }
    }
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// %XX をバイトに戻す。% のあとが 16 進 2 桁でなければ、そのまま残す
pub fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push(high << 4 | low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

// ---- 解析 ----

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

fn is_special(scheme: &str) -> bool {
    scheme == "file" || default_port(scheme).is_some()
}

/// 先頭がスキームなら、その長さ（直後が ':'）
fn scheme_len(s: &[u8]) -> Option<usize> {
    if !s.first()?.is_ascii_alphabetic() {
        return None;
    }
    let n = s.iter().position(|&b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))?;
    (s[n] == b':').then_some(n)
}

/// `C:` や `C|`
fn is_drive_letter(s: &[u8]) -> bool {
    matches!(s, [letter, b':' | b'|'] if letter.is_ascii_alphabetic())
}

fn starts_with_drive_letter(s: &[u8]) -> bool {
    s.len() >= 2 && is_drive_letter(&s[..2]) && matches!(s.get(2), None | Some(b'/' | b'\\' | b'?' | b'#'))
}

fn is_single_dot(s: &[u8]) -> bool {
    s == b"." || s.eq_ignore_ascii_case(b"%2e")
}

fn is_double_dot(s: &[u8]) -> bool {
    s == b".."
        || s.eq_ignore_ascii_case(b".%2e")
        || s.eq_ignore_ascii_case(b"%2e.")
        || s.eq_ignore_ascii_case(b"%2e%2e")
}

struct Parser {
    s: String,
    scheme_end: usize,
    special: bool,
    file: bool,
    username_end: usize,
    host_start: usize,
    host_end: usize,
    port: Option<u16>,
    path_start: usize,
    query_start: Option<usize>,
    fragment_start: Option<usize>,
    host: HostKind,
    opaque_path: bool,
}

impl Url {
    /// URL を解析する。`base` があれば、相対 URL をそれを基準に解決する
    pub fn parse(input: &str, base: Option<&Url>) -> Result<Url, UrlError> {
        // data: は、中身そのものなので長くてよい
        let data = input.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:"));
        if input.len() > if data { MAX_DATA_URL_LEN } else { MAX_URL_LEN } {
            return Err(UrlError::TooLong);
        }
        // 前後の制御文字と空白を落とし、途中のタブと改行を取り除く
        let trimmed = input.trim_matches(|c: char| c <= ' ');
        let cleaned: String;
        let mut input = trimmed.as_bytes();
        if input.iter().any(|&b| matches!(b, b'\t' | b'\n' | b'\r')) {
            cleaned = trimmed.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
            input = cleaned.as_bytes();
        }

        let mut p = Parser {
            s: String::with_capacity(input.len() + 8),
            scheme_end: 0,
            special: false,
            file: false,
            username_end: 0,
            host_start: 0,
            host_end: 0,
            port: None,
            path_start: 0,
            query_start: None,
            fragment_start: None,
            host: HostKind::None,
            opaque_path: false,
        };
        let scheme_end;
        if let Some(n) = scheme_len(input) {
            for &b in &input[..n] {
                p.s.push(b.to_ascii_lowercase() as char);
            }
            scheme_end = n;
            p.scheme_end = n;
            p.s.push(':');
            p.special = is_special(&p.s[..n]);
            p.file = &p.s[..n] == "file";
            let rest = &input[n + 1..];
            let same_scheme = base.filter(|b| b.scheme() == &p.s[..n]);
            if p.file {
                p.file_state(rest, same_scheme)?;
            } else if p.special {
                match same_scheme {
                    // スキームだけ書いた相対 URL（`http:foo`）
                    Some(base) if !rest.starts_with(b"//") => p.relative(rest, base)?,
                    _ => {
                        let slashes = rest.iter().take_while(|&&b| b == b'/' || b == b'\\').count();
                        p.authority(&rest[slashes..])?;
                    }
                }
            } else if rest.starts_with(b"//") {
                p.authority(&rest[2..])?;
            } else if rest.starts_with(b"/") {
                p.no_authority();
                p.path_segments(&rest[1..]);
            } else {
                p.no_authority();
                p.opaque_path(rest);
            }
        } else {
            let base = base.ok_or(UrlError::Relative)?;
            scheme_end = base.scheme_end as usize;
            p.scheme_end = scheme_end;
            p.s.push_str(&base.s[..scheme_end + 1]);
            p.special = base.is_special();
            p.file = base.scheme() == "file";
            if base.opaque_path {
                // パスが階層でない基準には、フラグメントだけを付け替えられる
                let Some(fragment) = input.strip_prefix(b"#") else { return Err(UrlError::Relative) };
                p.no_authority();
                p.opaque_path = true;
                p.s.push_str(&base.s[base.path_start as usize..base.fragment_start as usize]);
                if base.query_start < base.fragment_start {
                    p.query_start = Some(base.query_start as usize);
                }
                p.fragment(fragment);
            } else if p.file {
                p.file_state(input, Some(base))?;
            } else {
                p.relative(input, base)?;
            }
        }

        // ホストがなくパスが "//" で始まると、読み直したときにホストと取り違えるので "/." を挟む
        if p.host == HostKind::None && !p.opaque_path && p.s[p.path_start..].starts_with("//") {
            p.s.insert_str(p.path_start, "/.");
            p.path_start += 2;
            p.query_start = p.query_start.map(|q| q + 2);
            p.fragment_start = p.fragment_start.map(|f| f + 2);
        }
        let len = p.s.len();
        let fragment_start = p.fragment_start.unwrap_or(len);
        Ok(Url {
            scheme_end: scheme_end as u32,
            username_end: p.username_end as u32,
            host_start: p.host_start as u32,
            host_end: p.host_end as u32,
            port: p.port,
            path_start: p.path_start as u32,
            query_start: p.query_start.unwrap_or(fragment_start) as u32,
            fragment_start: fragment_start as u32,
            host: p.host,
            opaque_path: p.opaque_path,
            s: p.s,
        })
    }

    /// この URL を基準に、相対 URL を解決する
    pub fn join(&self, input: &str) -> Result<Url, UrlError> {
        Url::parse(input, Some(self))
    }

    /// 直列化した URL 全体
    pub fn as_str(&self) -> &str {
        &self.s
    }

    pub fn scheme(&self) -> &str {
        &self.s[..self.scheme_end as usize]
    }

    /// http・https・ws・wss・ftp・file
    pub fn is_special(&self) -> bool {
        is_special(self.scheme())
    }

    pub fn username(&self) -> &str {
        if self.host == HostKind::None {
            return "";
        }
        &self.s[self.scheme_end as usize + 3..self.username_end as usize]
    }

    pub fn password(&self) -> &str {
        // ユーザー情報は "user:pass@" の形。ホストの直前が '@'
        if self.username_end + 1 < self.host_start {
            &self.s[self.username_end as usize + 1..self.host_start as usize - 1]
        } else {
            ""
        }
    }

    /// ホスト。IPv6 は角かっこつき。ホストを持たない URL（`data:` など）は None
    pub fn host(&self) -> Option<&str> {
        (self.host != HostKind::None).then(|| &self.s[self.host_start as usize..self.host_end as usize])
    }

    /// URL に書かれたポート。スキームの既定のポートは None になる
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// つなぐ先のポート
    pub fn port_or_default(&self) -> Option<u16> {
        self.port.or_else(|| default_port(self.scheme()))
    }

    pub fn path(&self) -> &str {
        &self.s[self.path_start as usize..self.query_start as usize]
    }

    /// パスが階層でない（`data:` や `mailto:` など）
    pub fn has_opaque_path(&self) -> bool {
        self.opaque_path
    }

    /// '?' のあと。クエリがなければ None
    pub fn query(&self) -> Option<&str> {
        (self.query_start < self.fragment_start)
            .then(|| &self.s[self.query_start as usize + 1..self.fragment_start as usize])
    }

    /// '#' のあと。フラグメントがなければ None
    pub fn fragment(&self) -> Option<&str> {
        self.s.get(self.fragment_start as usize + 1..)
    }

    /// フラグメントを除いた URL
    pub fn without_fragment(&self) -> &str {
        &self.s[..self.fragment_start as usize]
    }

    /// HTTP のリクエスト行に書く部分（パスとクエリ）
    pub fn request_target(&self) -> &str {
        &self.s[self.path_start as usize..self.fragment_start as usize]
    }

    /// フラグメントがなければ、`other` のものを引き継ぐ（リダイレクト先の URL に使う）
    pub fn inherit_fragment(&mut self, other: &Url) {
        if self.fragment().is_none() && other.fragment().is_some() {
            self.s.push_str(&other.s[other.fragment_start as usize..]);
        }
    }

    /// スキーム・ホスト・ポートが同じ
    pub fn same_origin(&self, other: &Url) -> bool {
        self.scheme() == other.scheme() && self.host() == other.host() && self.port == other.port
    }

    /// ホストとポートのうしろ（"/." の目印やパスの前）
    fn authority_end(&self) -> usize {
        if self.host == HostKind::None { self.scheme_end as usize + 1 } else { self.path_start as usize }
    }
}

impl Parser {
    fn no_authority(&mut self) {
        let end = self.s.len();
        (self.username_end, self.host_start, self.host_end, self.path_start) = (end, end, end, end);
    }

    /// 基準の URL から、ユーザー情報・ホスト・ポートを写す。スキームは同じなので位置もそのまま使える
    fn copy_authority(&mut self, base: &Url) {
        self.s.truncate(base.scheme_end as usize + 1);
        self.s.push_str(&base.s[base.scheme_end as usize + 1..base.authority_end()]);
        self.username_end = base.username_end as usize;
        self.host_start = base.host_start as usize;
        self.host_end = base.host_end as usize;
        self.port = base.port;
        self.host = base.host;
        self.path_start = self.s.len();
    }

    /// スキームのない入力を、基準の URL に対して解決する
    fn relative(&mut self, rest: &[u8], base: &Url) -> Result<(), UrlError> {
        let special = self.special;
        let slash = |b: Option<&u8>| matches!(b, Some(b'/')) || special && matches!(b, Some(b'\\'));
        if slash(rest.first()) {
            if slash(rest.get(1)) {
                // "//host/..."
                let skip = if self.special { rest.iter().take_while(|&&b| b == b'/' || b == b'\\').count() } else { 2 };
                return self.authority(&rest[skip..]);
            }
            self.copy_authority(base);
            self.path_segments(&rest[1..]);
            return Ok(());
        }
        self.copy_authority(base);
        self.s.push_str(base.path());
        match rest.first() {
            None => self.copy_query(base),
            Some(b'?') => self.query(&rest[1..]),
            Some(b'#') => {
                self.copy_query(base);
                self.fragment(&rest[1..]);
            }
            Some(_) => {
                self.shorten();
                self.path_segments(rest);
            }
        }
        Ok(())
    }

    fn copy_query(&mut self, base: &Url) {
        if base.query_start < base.fragment_start {
            self.query_start = Some(self.s.len());
            self.s.push_str(&base.s[base.query_start as usize..base.fragment_start as usize]);
        }
    }

    fn file_state(&mut self, rest: &[u8], base: Option<&Url>) -> Result<(), UrlError> {
        let slash = |b: Option<&u8>| matches!(b, Some(b'/' | b'\\'));
        self.s.push_str("//");
        self.no_authority();
        self.host = HostKind::Empty;
        if slash(rest.first()) {
            if slash(rest.get(1)) {
                let rest = &rest[2..];
                let end = rest.iter().position(|&b| matches!(b, b'/' | b'\\' | b'?' | b'#')).unwrap_or(rest.len());
                // "file://C:/..." はホストではなくドライブ
                if is_drive_letter(&rest[..end]) {
                    self.path_segments(rest);
                    return Ok(());
                }
                if end > 0 {
                    self.parse_host(&rest[..end])?;
                    if &self.s[self.host_start..] == "localhost" {
                        self.s.truncate(self.host_start);
                        self.host = HostKind::Empty;
                    }
                    self.host_end = self.s.len();
                    self.path_start = self.s.len();
                }
                self.path(&rest[end..]);
                return Ok(());
            }
            if let Some(base) = base {
                self.copy_authority(base);
                // 基準のドライブは引き継ぐ
                let path = base.path().as_bytes();
                if !starts_with_drive_letter(&rest[1..])
                    && is_normalized_drive(path.split(|&b| b == b'/').nth(1).unwrap_or(b""))
                {
                    self.s.push_str(&base.path()[..3]);
                }
            }
            self.path_segments(&rest[1..]);
            return Ok(());
        }
        let Some(base) = base else {
            self.path_segments(rest);
            return Ok(());
        };
        self.copy_authority(base);
        match rest.first() {
            None => {
                self.s.push_str(base.path());
                self.copy_query(base);
            }
            Some(b'?') => {
                self.s.push_str(base.path());
                self.query(&rest[1..]);
            }
            Some(b'#') => {
                self.s.push_str(base.path());
                self.copy_query(base);
                self.fragment(&rest[1..]);
            }
            Some(_) => {
                if !starts_with_drive_letter(rest) {
                    self.s.push_str(base.path());
                    self.shorten();
                }
                self.path_segments(rest);
            }
        }
        Ok(())
    }

    /// "//" のあと。ユーザー情報、ホスト、ポートを読んで、パスへ進む
    fn authority(&mut self, rest: &[u8]) -> Result<(), UrlError> {
        let end = rest
            .iter()
            .position(|&b| matches!(b, b'/' | b'?' | b'#') || self.special && b == b'\\')
            .unwrap_or(rest.len());
        let (authority, rest) = rest.split_at(end);
        self.s.push_str("//");
        let user_start = self.s.len();
        self.username_end = user_start;
        let mut host_port = authority;
        // 最後の '@' までがユーザー情報。その中の '@' はエンコードされる
        if let Some(at) = authority.iter().rposition(|&b| b == b'@') {
            host_port = &authority[at + 1..];
            if host_port.is_empty() {
                return Err(UrlError::Host);
            }
            let user_info = &authority[..at];
            let colon = user_info.iter().position(|&b| b == b':').unwrap_or(user_info.len());
            percent_encode(&mut self.s, &user_info[..colon], USERINFO);
            self.username_end = self.s.len();
            if colon + 1 < user_info.len() {
                self.s.push(':');
                percent_encode(&mut self.s, &user_info[colon + 1..], USERINFO);
            }
            if self.s.len() > user_start {
                self.s.push('@');
            }
        }

        // ポートの前の ':' を探す。角かっこの中（IPv6）の ':' は数えない
        let mut bracket = false;
        let mut colon = None;
        for (i, &b) in host_port.iter().enumerate() {
            match b {
                b'[' => bracket = true,
                b']' => bracket = false,
                b':' if !bracket => {
                    colon = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let host = &host_port[..colon.unwrap_or(host_port.len())];
        if host.is_empty() && (self.special || colon.is_some()) {
            return Err(UrlError::Host);
        }
        self.host_start = self.s.len();
        self.parse_host(host)?;
        self.host_end = self.s.len();
        if let Some(colon) = colon {
            let digits = &host_port[colon + 1..];
            let mut port = 0u32;
            for &b in digits {
                if !b.is_ascii_digit() {
                    return Err(UrlError::Port);
                }
                port = port * 10 + (b - b'0') as u32;
                if port > 65535 {
                    return Err(UrlError::Port);
                }
            }
            if !digits.is_empty() && default_port(&self.s[..self.scheme_end]) != Some(port as u16) {
                self.port = Some(port as u16);
                self.s.push(':');
                push_decimal(&mut self.s, port);
            }
        }
        self.path_start = self.s.len();
        self.path(rest);
        Ok(())
    }

    /// ホストを解釈して、直列化したものを足す
    fn parse_host(&mut self, raw: &[u8]) -> Result<(), UrlError> {
        self.host_start = self.s.len();
        if let Some(inner) = raw.strip_prefix(b"[") {
            let inner = inner.strip_suffix(b"]").ok_or(UrlError::Host)?;
            let address = parse_ipv6(inner).ok_or(UrlError::Host)?;
            push_ipv6(&mut self.s, &address);
            self.host = HostKind::Ipv6;
            return Ok(());
        }
        if !self.special {
            if raw.iter().any(|&b| is_forbidden_host(b)) {
                return Err(UrlError::Host);
            }
            percent_encode(&mut self.s, raw, C0_CONTROL);
            self.host = if raw.is_empty() { HostKind::Empty } else { HostKind::Opaque };
            return Ok(());
        }
        // %XX を戻してから、ドメインとして整える
        let decoded;
        let mut domain = raw;
        if raw.contains(&b'%') {
            decoded = percent_decode(raw);
            domain = &decoded;
        }
        if domain.is_ascii() {
            for &b in domain {
                self.s.push(b.to_ascii_lowercase() as char);
            }
        } else {
            let text = core::str::from_utf8(domain).map_err(|_| UrlError::Host)?;
            domain_to_ascii(&mut self.s, text)?;
        }
        let host = &self.s.as_bytes()[self.host_start..];
        if host.is_empty() || host.iter().any(|&b| is_forbidden_host(b) || b <= 0x1F || b == b'%' || b == 0x7F) {
            return Err(UrlError::Host);
        }
        self.host = HostKind::Domain;
        if ends_in_number(host) {
            let address = parse_ipv4(host).ok_or(UrlError::Host)?;
            self.s.truncate(self.host_start);
            for (i, part) in address.to_be_bytes().into_iter().enumerate() {
                if i > 0 {
                    self.s.push('.');
                }
                push_decimal(&mut self.s, part as u32);
            }
            self.host = HostKind::Ipv4;
        }
        Ok(())
    }

    /// ホストのあとのパス。先頭の '/' は区切りとして読み飛ばす
    fn path(&mut self, rest: &[u8]) {
        match rest.first() {
            Some(b'/') => self.path_segments(&rest[1..]),
            Some(b'\\') if self.special => self.path_segments(&rest[1..]),
            Some(b'?') if !self.special => self.query(&rest[1..]),
            Some(b'#') if !self.special => self.fragment(&rest[1..]),
            None if !self.special => {}
            _ => self.path_segments(rest),
        }
    }

    /// パスを '/' で区切って読む。"." と ".." はここで解決する
    fn path_segments(&mut self, mut rest: &[u8]) {
        loop {
            let end = rest
                .iter()
                .position(|&b| matches!(b, b'/' | b'?' | b'#') || self.special && b == b'\\')
                .unwrap_or(rest.len());
            let segment = &rest[..end];
            let last = !matches!(rest.get(end), Some(b'/' | b'\\'));
            if is_double_dot(segment) {
                self.shorten();
                if last {
                    self.s.push('/');
                }
            } else if is_single_dot(segment) {
                if last {
                    self.s.push('/');
                }
            } else {
                self.s.push('/');
                if self.file && self.s.len() == self.path_start + 1 && is_drive_letter(segment) {
                    // "C|" は "C:" にそろえる
                    self.s.push(segment[0] as char);
                    self.s.push(':');
                } else {
                    percent_encode(&mut self.s, segment, PATH);
                }
            }
            match rest.get(end) {
                None => return,
                Some(b'?') => return self.query(&rest[end + 1..]),
                Some(b'#') => return self.fragment(&rest[end + 1..]),
                Some(_) => rest = &rest[end + 1..],
            }
        }
    }

    /// パスの最後の区切りを取り除く。file のドライブだけは残す
    fn shorten(&mut self) {
        let path = &self.s.as_bytes()[self.path_start..];
        if self.file && path.len() == 3 && is_normalized_drive(&path[1..]) {
            return;
        }
        if let Some(i) = path.iter().rposition(|&b| b == b'/') {
            self.s.truncate(self.path_start + i);
        }
    }

    fn opaque_path(&mut self, rest: &[u8]) {
        self.opaque_path = true;
        let end = rest.iter().position(|&b| b == b'?' || b == b'#').unwrap_or(rest.len());
        // クエリやフラグメントの直前の空白は、読み直したときに落ちないようエンコードする
        let spaces = rest[..end].iter().rev().take_while(|&&b| b == b' ').count();
        let spaces = if end < rest.len() { spaces.min(1) } else { 0 };
        percent_encode(&mut self.s, &rest[..end - spaces], C0_CONTROL);
        if spaces > 0 {
            self.s.push_str("%20");
        }
        match rest.get(end) {
            Some(b'?') => self.query(&rest[end + 1..]),
            Some(_) => self.fragment(&rest[end + 1..]),
            None => {}
        }
    }

    fn query(&mut self, rest: &[u8]) {
        self.query_start = Some(self.s.len());
        self.s.push('?');
        let end = rest.iter().position(|&b| b == b'#').unwrap_or(rest.len());
        percent_encode(&mut self.s, &rest[..end], if self.special { SPECIAL_QUERY } else { QUERY });
        if end < rest.len() {
            self.fragment(&rest[end + 1..]);
        }
    }

    fn fragment(&mut self, rest: &[u8]) {
        self.fragment_start = Some(self.s.len());
        self.s.push('#');
        percent_encode(&mut self.s, rest, FRAGMENT);
    }
}

/// "C:" の形
fn is_normalized_drive(segment: &[u8]) -> bool {
    matches!(segment, [letter, b':'] if letter.is_ascii_alphabetic())
}

fn is_forbidden_host(b: u8) -> bool {
    matches!(
        b,
        0 | b'\t'
            | b'\n'
            | b'\r'
            | b' '
            | b'#'
            | b'/'
            | b':'
            | b'<'
            | b'>'
            | b'?'
            | b'@'
            | b'['
            | b'\\'
            | b']'
            | b'^'
            | b'|'
    )
}

fn push_decimal(out: &mut String, value: u32) {
    let mut digits = [0u8; 10];
    let mut n = 0;
    let mut v = value;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for &d in digits[..n].iter().rev() {
        out.push(d as char);
    }
}

// ---- IPv4 / IPv6 ----

/// IPv4 の 1 つ分。10 進のほか、0x つきの 16 進と 0 始まりの 8 進を受け付ける
fn parse_ipv4_number(s: &[u8]) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = match s {
        [b'0', b'x' | b'X', rest @ ..] => (rest, 16),
        [b'0', rest @ ..] if !rest.is_empty() => (rest, 8),
        _ => (s, 10),
    };
    let mut value = 0u64;
    for &b in digits {
        let d = hex_value(b).filter(|&d| (d as u64) < radix)?;
        value = value.saturating_mul(radix).saturating_add(d as u64);
    }
    Some(value)
}

/// 最後の区切りが数なら、ホスト全体を IPv4 として読む
fn ends_in_number(host: &[u8]) -> bool {
    let host = host.strip_suffix(b".").unwrap_or(host);
    let last = host.rsplit(|&b| b == b'.').next().unwrap_or(host);
    if last.is_empty() {
        return false;
    }
    last.iter().all(u8::is_ascii_digit) || parse_ipv4_number(last).is_some()
}

fn parse_ipv4(host: &[u8]) -> Option<u32> {
    let host = host.strip_suffix(b".").unwrap_or(host);
    let mut numbers = [0u64; 4];
    let mut count = 0;
    for part in host.split(|&b| b == b'.') {
        if count == 4 {
            return None;
        }
        numbers[count] = parse_ipv4_number(part)?;
        count += 1;
    }
    // 最後の数は、残りのバイトをまとめて表せる
    let last = numbers[count - 1];
    if numbers[..count - 1].iter().any(|&n| n > 255) || last >= 1 << (8 * (5 - count)) {
        return None;
    }
    let mut address = last as u32;
    for (i, &n) in numbers[..count - 1].iter().enumerate() {
        address += (n as u32) << (8 * (3 - i));
    }
    Some(address)
}

fn parse_ipv6(s: &[u8]) -> Option<[u16; 8]> {
    let mut address = [0u16; 8];
    let mut piece = 0;
    let mut compress = None;
    let mut i = 0;
    if s.first() == Some(&b':') {
        if s.get(1) != Some(&b':') {
            return None;
        }
        i = 2;
        piece = 1;
        compress = Some(1);
    }
    while i < s.len() {
        if piece == 8 {
            return None;
        }
        if s[i] == b':' {
            if compress.is_some() {
                return None;
            }
            i += 1;
            piece += 1;
            compress = Some(piece);
            continue;
        }
        let start = i;
        let mut value = 0u16;
        while i < s.len() && i - start < 4 {
            let Some(d) = hex_value(s[i]) else { break };
            value = value << 4 | d as u16;
            i += 1;
        }
        match s.get(i) {
            Some(b'.') => {
                // 末尾に IPv4 の書き方を埋め込める
                if i == start || piece > 6 {
                    return None;
                }
                i = start;
                let mut seen = 0;
                while i < s.len() {
                    if seen > 0 {
                        if s[i] != b'.' || seen >= 4 {
                            return None;
                        }
                        i += 1;
                    }
                    let digits = i;
                    let mut part = 0u16;
                    while i < s.len() && s[i].is_ascii_digit() {
                        // 0 で始まる 2 桁以上は認めない
                        if i > digits && part == 0 {
                            return None;
                        }
                        part = part * 10 + (s[i] - b'0') as u16;
                        if part > 255 {
                            return None;
                        }
                        i += 1;
                    }
                    if i == digits {
                        return None;
                    }
                    address[piece] = address[piece] << 8 | part;
                    seen += 1;
                    if seen == 2 || seen == 4 {
                        piece += 1;
                    }
                }
                if seen != 4 {
                    return None;
                }
                break;
            }
            Some(b':') => {
                i += 1;
                if i == s.len() {
                    return None;
                }
            }
            Some(_) => return None,
            None => {}
        }
        address[piece] = value;
        piece += 1;
    }
    if let Some(compress) = compress {
        // "::" の右側を末尾へ寄せる
        let moved = piece - compress;
        address.copy_within(compress..piece, 8 - moved);
        address[compress..8 - moved].fill(0);
    } else if piece != 8 {
        return None;
    }
    Some(address)
}

fn push_ipv6(out: &mut String, address: &[u16; 8]) {
    // 0 が 2 つ以上続くいちばん長い所（同じ長さなら最初）を "::" にする
    let (mut best_start, mut best_len) = (8, 1);
    let mut i = 0;
    while i < 8 {
        let start = i;
        while i < 8 && address[i] == 0 {
            i += 1;
        }
        if i - start > best_len {
            (best_start, best_len) = (start, i - start);
        }
        i += 1;
    }
    out.push('[');
    let mut i = 0;
    while i < 8 {
        if i == best_start {
            out.push_str(if i == 0 { "::" } else { ":" });
            i += best_len;
            continue;
        }
        let mut started = false;
        for shift in [12, 8, 4, 0] {
            let digit = (address[i] >> shift & 15) as usize;
            if digit != 0 || started || shift == 0 {
                out.push(HEX[digit].to_ascii_lowercase() as char);
                started = true;
            }
        }
        if i != 7 {
            out.push(':');
        }
        i += 1;
    }
    out.push(']');
}

// ---- 国際化ドメイン名 ----

/// 変換の表（UTS #46）なしで Punycode にできる文字。ひらがな・カタカナ・漢字は、
/// 表の上でもそのまま使える文字で、正規化（NFC）でも変わらない
fn is_plain_japanese(c: char) -> bool {
    matches!(c, '\u{3005}' | '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{30FC}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}')
}

/// 非 ASCII を含むドメインを ASCII にする。日本語のラベルだけを扱い、ほかの文字は未対応として誤りにする
fn domain_to_ascii(out: &mut String, domain: &str) -> Result<(), UrlError> {
    let mut first = true;
    // 全角の句点も区切りになる
    for label in domain.split(['.', '\u{3002}', '\u{FF0E}', '\u{FF61}']) {
        if !first {
            out.push('.');
        }
        first = false;
        if label.is_ascii() {
            for c in label.chars() {
                out.push(c.to_ascii_lowercase());
            }
            continue;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || is_plain_japanese(c)) {
            return Err(UrlError::Idna);
        }
        out.push_str("xn--");
        punycode(out, label);
    }
    Ok(())
}

/// Punycode（RFC 3492）にして足す
fn punycode(out: &mut String, label: &str) {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    let digit = |d: u32| (if d < 26 { b'a' + d as u8 } else { b'0' + (d - 26) as u8 }) as char;
    let mut basic = 0u32;
    for c in label.chars().filter(char::is_ascii) {
        out.push(c.to_ascii_lowercase());
        basic += 1;
    }
    if basic > 0 {
        out.push('-');
    }
    let total = label.chars().count() as u32;
    let (mut n, mut delta, mut bias, mut handled) = (0x80u32, 0u32, 72u32, basic);
    while handled < total {
        // まだ出していない文字のうち、いちばん小さいもの
        let Some(m) = label.chars().map(|c| c as u32).filter(|&c| c >= n).min() else { return };
        delta = delta.saturating_add((m - n).saturating_mul(handled + 1));
        n = m;
        for c in label.chars().map(|c| c as u32) {
            if c < n {
                delta = delta.saturating_add(1);
            }
            if c != n {
                continue;
            }
            let mut q = delta;
            let mut k = BASE;
            loop {
                let t = if k <= bias {
                    T_MIN
                } else if k >= bias + T_MAX {
                    T_MAX
                } else {
                    k - bias
                };
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (BASE - t)));
                q = (q - t) / (BASE - t);
                k += BASE;
            }
            out.push(digit(q));
            // 次の差分の符号化に使うしきい値を調整する
            let mut d = if handled == basic { delta / 700 } else { delta / 2 };
            d += d / (handled + 1);
            let mut k = 0;
            while d > (BASE - T_MIN) * T_MAX / 2 {
                d /= BASE - T_MIN;
                k += BASE;
            }
            bias = k + (BASE - T_MIN + 1) * d / (d + 38);
            delta = 0;
            handled += 1;
        }
        delta = delta.saturating_add(1);
        n += 1;
    }
}
