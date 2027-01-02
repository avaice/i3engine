//! 文書がしてよいことの決まり（CSP・sandbox・CORS・SRI・mixed content）
//!
//! 通信はアプリがするので、要求元の様子を `Client` で渡し、アプリは送る前とリダイレクトのたびに
//! `check` を、応答が来たら `cors_ok` を呼ぶ。スクリプトの実行と eval はここで止める。

use alloc::format;
use alloc::sync::Arc;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, NodeId, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::page;
use crate::permissions::Permissions;
use crate::url::Url;

// ---- 文書の決まり ----

/// Cookie と localStorage を使わせる範囲。利用者が、一番外の文書のサイトごとに決める
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Storage {
    #[default]
    Allowed,
    /// 別のサイトの iframe と通信には使わせない
    FirstParty,
    Blocked,
}

/// 文書を開くときにアプリが決める（`Page::set_security`）
#[derive(Clone, Default)]
pub struct Context {
    pub csp: Arc<Policies>,
    pub sandbox: Sandbox,
    /// アプリの文書。file: どうしを同じ出どころとして扱う
    pub app: bool,
    /// 祖先に https の文書がある
    pub secure: bool,
    /// 祖先に別のサイトの文書がある
    pub third_party: bool,
    /// 文書を取ってきた相手の場所
    pub space: Space,
    pub storage: Storage,
    pub permissions: Permissions,
    /// 利用者が、このサイトのスクリプトを止めている
    pub noscript: bool,
}

/// 通信の要求元
#[derive(Clone, Default)]
pub struct Client {
    pub url: String,
    /// 出どころ（不透明なら "null"）
    pub origin: String,
    pub csp: Arc<Policies>,
    pub app: bool,
    pub secure: bool,
    pub third_party: bool,
    pub space: Space,
    pub storage: Storage,
}

impl Context {
    /// ページのスクリプトを動かすか
    pub fn scripting(&self) -> bool {
        !self.noscript && !self.sandbox.blocks(Sandbox::SCRIPTS)
    }

    /// この文書が Cookie と localStorage を使えるか
    pub fn may_store(&self) -> bool {
        match self.storage {
            Storage::Allowed => true,
            Storage::FirstParty => !self.third_party,
            Storage::Blocked => false,
        }
    }

    /// url の文書の出どころ
    pub fn origin(&self, url: &str) -> String {
        match Url::parse(url, None) {
            Some(url) if !self.sandbox.blocks(Sandbox::ORIGIN) => url.origin(),
            _ => String::from("null"),
        }
    }

    pub fn client(&self, url: &str) -> Client {
        let secure = self.secure || url.starts_with("https:");
        let space = if self.app || url.starts_with("file:") { Space::Loopback } else { self.space };
        Client { url: String::from(url), origin: self.origin(url), csp: self.csp.clone(), app: self.app, secure, third_party: self.third_party, space, storage: self.storage }
    }
}

impl Client {
    pub fn same_origin(&self, url: &Url) -> bool {
        if url.scheme == "file" {
            return self.app;
        }
        self.origin != "null" && url.origin() == self.origin
    }

    pub fn is_file(&self) -> bool {
        self.app || self.url.starts_with("file:")
    }
}

/// 止めているもの（iframe の sandbox 属性と、CSP の sandbox）
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Sandbox(u16);

impl Sandbox {
    pub const SCRIPTS: Sandbox = Sandbox(1);
    /// 出どころを不透明にする
    pub const ORIGIN: Sandbox = Sandbox(2);
    pub const FORMS: Sandbox = Sandbox(4);
    pub const POPUPS: Sandbox = Sandbox(8);
    /// 操作なしで一番上を移す
    pub const TOP: Sandbox = Sandbox(16);
    /// 操作を受けて一番上を移す
    pub const TOP_BY_USER: Sandbox = Sandbox(32);
    /// alert・confirm・prompt
    pub const MODALS: Sandbox = Sandbox(64);
    /// sandbox のない新しいウィンドウ
    pub const ESCAPE: Sandbox = Sandbox(128);

    pub fn parse(text: &str) -> Sandbox {
        let mut flags = 255;
        for word in text.split_ascii_whitespace() {
            flags &= !match word.to_ascii_lowercase().as_str() {
                "allow-scripts" => 1,
                "allow-same-origin" => 2,
                "allow-forms" => 4,
                "allow-popups" => 8,
                "allow-top-navigation" => 16 | 32,
                "allow-top-navigation-by-user-activation" => 32,
                "allow-modals" => 64,
                "allow-popups-to-escape-sandbox" => 128,
                _ => 0,
            };
        }
        Sandbox(flags)
    }

    pub fn with(self, other: Sandbox) -> Sandbox {
        Sandbox(self.0 | other.0)
    }

    pub fn blocks(self, what: Sandbox) -> bool {
        self.0 & what.0 != 0
    }
}

// ---- 通信の検査 ----

/// IP アドレスの場所（Local Network Access の IP address space）。内側のものほど小さい
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Space {
    Loopback,
    Local,
    #[default]
    Public,
}

impl Space {
    pub fn of(ip: [u8; 4]) -> Space {
        match ip {
            [127, ..] | [198, 18 | 19, ..] | [0, 0, 0, 0] => Space::Loopback,
            [0 | 10, ..] | [100, 64..=127, ..] | [172, 16..=31, ..] | [192, 168, ..] | [169, 254, ..] => Space::Local,
            _ => Space::Public,
        }
    }
}

/// Local Network Access check。つなぐ相手の IP アドレスが分かったら呼ぶ。文書より内側の相手には許可が要り、尋ねる手段がないので断る
pub fn may_connect(client: &Client, url: &Url, ip: [u8; 4]) -> bool {
    let own = client.same_origin(url) && Url::parse(&client.origin, None).is_some_and(|origin| trustworthy(&origin));
    own || Space::of(ip) >= client.space
}

/// 何のための通信か
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Connect,
    Script,
    Style,
    Image,
    Font,
    Media,
    Worker,
    Frame,
}

impl Kind {
    /// Fetch の destination から
    pub fn of(dest: &str) -> Kind {
        match dest {
            "script" => Kind::Script,
            "style" => Kind::Style,
            "image" => Kind::Image,
            "font" => Kind::Font,
            "track" | "audio" | "video" => Kind::Media,
            "worker" => Kind::Worker,
            "iframe" => Kind::Frame,
            _ => Kind::Connect,
        }
    }
}

/// <script> などの要素が付ける情報
#[derive(Clone, Default, Debug)]
pub struct ScriptMeta {
    pub nonce: String,
    pub integrity: String,
    pub parser_inserted: bool,
}

/// ほかのサービスに HTTP を送りつけないよう、止めるポート（Fetch の bad port）
const BAD_PORTS: [u16; 83] = [
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161,
    179, 389, 427, 465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061,
    6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
];

/// 要求元が url を取ってよいか。cors は CORS で取る通信（file: を読めるのはアプリの文書だけ）
pub fn check(client: &Client, kind: Kind, script: Option<&ScriptMeta>, cors: bool, url: &Url, redirected: bool) -> Result<(), &'static str> {
    if url.scheme == "file" && (redirected || !client.is_file() || cors && !client.app) {
        return Err("net::ERR_UNKNOWN_URL_SCHEME");
    }
    if matches!(url.scheme.as_str(), "http" | "https" | "ws" | "wss") && url.port.is_some_and(|port| BAD_PORTS.contains(&port)) {
        return Err("net::ERR_UNSAFE_PORT");
    }
    if client.secure && matches!(url.scheme.as_str(), "http" | "ws") && !trustworthy(url) {
        return Err("net::ERR_BLOCKED_BY_CLIENT");
    }
    if !client.csp.allows(kind, script, url, redirected) {
        return Err("net::ERR_BLOCKED_BY_CSP");
    }
    Ok(())
}

/// https の文書の中の画像・動画と、upgrade-insecure-requests の通信は、http を https に変えて取る
pub fn upgrade(client: &Client, kind: Kind, url: &mut Url) {
    let ip = |host: &str| host.starts_with('[') || host.split('.').all(|part| part.bytes().all(|b| b.is_ascii_digit()));
    let mixed = client.secure && matches!(kind, Kind::Image | Kind::Media) && url.host.as_deref().is_some_and(|host| !ip(host));
    if url.scheme == "http" && (client.csp.upgrades() || mixed && !trustworthy(url)) {
        url.set_protocol("https");
    }
    if url.scheme == "ws" && client.csp.upgrades() {
        url.set_protocol("wss");
    }
}

/// 途中で書き換えられない相手か（potentially trustworthy URL）
pub fn trustworthy(url: &Url) -> bool {
    let host = url.host.as_deref().unwrap_or("");
    matches!(url.scheme.as_str(), "https" | "wss" | "file" | "data") || host == "localhost" || host.ends_with(".localhost") || host == "[::1]" || loopback(host)
}

fn loopback(host: &str) -> bool {
    host.starts_with("127.") && host.split('.').count() == 4 && host.split('.').all(|part| part.parse::<u8>().is_ok())
}

fn header<'a>(headers: &'a [(String, String)], name: &'a str) -> impl Iterator<Item = &'a str> {
    headers.iter().filter(move |h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.trim())
}

/// CORS check。include は資格情報（Cookie など）を付けた通信
pub fn cors_ok(headers: &[(String, String)], origin: &str, include: bool) -> bool {
    let mut allowed = header(headers, "access-control-allow-origin");
    let (Some(allow), None) = (allowed.next(), allowed.next()) else { return false };
    if !include && allow == "*" {
        return true;
    }
    allow == origin && (!include || header(headers, "access-control-allow-credentials").next() == Some("true"))
}

fn simple_method(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "POST")
}

/// CORS-safelisted request-header
pub fn simple_header(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    let unsafe_byte = |b: u8| b < 0x20 && b != b'\t' || matches!(b, b'"' | b'(' | b')' | b':' | b'<' | b'>' | b'?' | b'@' | b'[' | b'\\' | b']' | b'{' | b'}' | 0x7f);
    match name.to_ascii_lowercase().as_str() {
        "accept" => !value.bytes().any(unsafe_byte),
        "accept-language" | "content-language" => value.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "content-type" => {
            let essence = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
            !value.bytes().any(unsafe_byte) && matches!(essence.as_str(), "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain")
        }
        "range" => value.strip_prefix("bytes=").and_then(|range| range.split_once('-')).is_some_and(|(from, to)| {
            let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
            !from.is_empty() && digits(from) && digits(to)
        }),
        _ => false,
    }
}

/// 先に確かめる要求（preflight）が要るか。要るなら、確かめるヘッダーの名前（小文字、名前の順）
pub fn preflight(method: &str, headers: &[(String, String)]) -> Option<Vec<String>> {
    let total: usize = headers.iter().filter(|h| simple_header(&h.0, &h.1)).map(|h| h.1.len()).sum();
    let mut names: Vec<String> = headers.iter().filter(|h| total > 1024 || !simple_header(&h.0, &h.1)).map(|h| h.0.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    (!simple_method(method) || !names.is_empty()).then_some(names)
}

/// 先に確かめた答えが、method と names を許しているか
pub fn preflight_ok(status: u16, headers: &[(String, String)], origin: &str, include: bool, method: &str, names: &[String]) -> bool {
    if !(200..300).contains(&status) || !cors_ok(headers, origin, include) {
        return false;
    }
    let list = |name| header(headers, name).flat_map(|v| v.split(',')).map(str::trim).collect::<Vec<_>>();
    let (methods, allowed) = (list("access-control-allow-methods"), list("access-control-allow-headers"));
    let any = |list: &[&str]| !include && list.contains(&"*");
    (simple_method(method) || methods.contains(&method) || any(&methods))
        && names.iter().all(|name| allowed.iter().any(|a| a.eq_ignore_ascii_case(name)) || name != "authorization" && any(&allowed))
}

/// X-Content-Type-Options: nosniff
pub fn nosniff(headers: &[(String, String)]) -> bool {
    header(headers, "x-content-type-options").next().is_some_and(|v| v.split(',').next().unwrap_or("").trim().eq_ignore_ascii_case("nosniff"))
}

// ---- SRI ----

struct Hash {
    bits: u16,
    value: Vec<u8>,
}

fn parse_hash(text: &str) -> Option<Hash> {
    let (name, value) = text.split_once('-')?;
    let bits = match name.to_ascii_lowercase().as_str() {
        "sha256" => 256,
        "sha384" => 384,
        "sha512" => 512,
        _ => return None,
    };
    let value: Vec<u8> = value.bytes().map(|b| match b {
        b'-' => b'+',
        b'_' => b'/',
        b => b,
    }).collect();
    let value = crate::encoding::b64_decode(&value)?;
    (value.len() == bits as usize / 8).then_some(Hash { bits, value })
}

fn digest<'a>(bits: u16, data: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    fn run<'a, D: Digest>(data: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
        let mut d = D::new();
        data.for_each(|chunk| d.update(chunk));
        d.finalize().to_vec()
    }
    match bits {
        256 => run::<Sha256>(data),
        384 => run::<Sha384>(data),
        _ => run::<Sha512>(data),
    }
}

/// integrity 属性のうち、一番強い種類のもの
fn strongest(integrity: &str) -> Vec<Hash> {
    let list: Vec<Hash> = integrity.split_ascii_whitespace().filter_map(|word| parse_hash(word.split('?').next().unwrap_or(""))).collect();
    let top = list.iter().map(|h| h.bits).max();
    list.into_iter().filter(|h| Some(h.bits) == top).collect()
}

/// 中身が integrity の指定に合うか（使える指定がなければ合う）
pub fn integrity_ok<'a>(integrity: &str, data: impl Iterator<Item = &'a [u8]>) -> bool {
    let list = strongest(integrity);
    let Some(first) = list.first() else { return true };
    let own = digest(first.bits, data);
    list.iter().any(|h| h.value == own)
}

/// 中身を確かめる integrity の指定があるか
pub fn has_integrity(integrity: &str) -> bool {
    !strongest(integrity).is_empty()
}

// ---- CSP ----

#[derive(Clone, Default, Debug)]
pub struct Policies(Vec<Policy>);

#[derive(Clone, Debug)]
struct Policy {
    directives: Vec<(String, Vec<String>)>,
    /// 'self' の出どころ
    own: Option<Url>,
}

/// 文書の中に直に書いたもの
#[derive(Clone, Copy, PartialEq)]
pub enum Inline {
    Script,
    /// onclick などの属性
    Handler,
    Style,
}

impl Policies {
    /// 応答のヘッダーと、文書の <meta http-equiv> から集める。url は文書の URL
    pub fn read(headers: &[(String, String)], doc: &Document, url: &str) -> Policies {
        let mut all = Policies::default();
        for value in header(headers, "content-security-policy") {
            all.add(value, url, false);
        }
        all.add_meta(doc, url);
        all
    }

    pub fn add_meta(&mut self, doc: &Document, url: &str) {
        let head = doc.children(doc.root()).find(|&n| doc.is_html(n, names::HTML)).and_then(|html| doc.children(html).find(|&n| doc.is_html(n, names::HEAD)));
        for meta in head.into_iter().flat_map(|head| doc.children(head)).filter(|&n| doc.is_html(n, names::META)) {
            if doc.attr(meta, names::HTTP_EQUIV).is_some_and(|v| v.eq_ignore_ascii_case("content-security-policy")) {
                self.add(doc.attr(meta, names::CONTENT).unwrap_or(""), url, true);
            }
        }
    }

    /// 決まりの文字を足す（ヘッダーの値は「,」で並ぶ）
    pub fn add(&mut self, text: &str, url: &str, meta: bool) {
        for one in text.split(',') {
            let mut directives: Vec<(String, Vec<String>)> = Vec::new();
            for directive in one.split(';') {
                let mut words = directive.split_ascii_whitespace();
                let Some(name) = words.next().map(str::to_ascii_lowercase) else { continue };
                if directives.iter().any(|d| d.0 == name) || meta && matches!(name.as_str(), "frame-ancestors" | "sandbox" | "report-uri") {
                    continue;
                }
                directives.push((name, words.map(String::from).collect()));
            }
            if !directives.is_empty() {
                self.0.push(Policy { directives, own: Url::parse(url, None) });
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn extend(&mut self, other: &Policies) {
        self.0.extend(other.0.iter().cloned());
    }

    fn all(&self, names: &[&str], test: impl Fn(&Policy, &[String]) -> bool) -> bool {
        self.0.iter().all(|policy| policy.list(names).is_none_or(|list| test(policy, list)))
    }

    pub fn allows(&self, kind: Kind, script: Option<&ScriptMeta>, url: &Url, redirected: bool) -> bool {
        let names: &[&str] = match kind {
            Kind::Connect => &["connect-src", "default-src"],
            Kind::Script => &["script-src-elem", "script-src", "default-src"],
            Kind::Style => &["style-src-elem", "style-src", "default-src"],
            Kind::Image => &["img-src", "default-src"],
            Kind::Font => &["font-src", "default-src"],
            Kind::Media => &["media-src", "default-src"],
            Kind::Worker => &["worker-src", "child-src", "script-src", "default-src"],
            Kind::Frame => &["frame-src", "child-src", "default-src"],
        };
        self.all(names, |policy, list| {
            if let Some(meta) = script {
                if nonce_matches(list, &meta.nonce) || hashes_match(list, &meta.integrity) {
                    return true;
                }
                if kind == Kind::Script && has(list, "'strict-dynamic'") {
                    return !meta.parser_inserted;
                }
            }
            policy.matches(list, url, redirected)
        })
    }

    pub fn allows_inline(&self, kind: Inline, nonce: &str, text: &str) -> bool {
        let names: &[&str] = match kind {
            Inline::Script => &["script-src-elem", "script-src", "default-src"],
            Inline::Handler => &["script-src-attr", "script-src", "default-src"],
            Inline::Style => &["style-src-elem", "style-src", "default-src"],
        };
        self.all(names, |_, list| {
            let strict = list.iter().any(|s| nonce_of(s).is_some() || hash_of(s).is_some()) || kind != Inline::Style && has(list, "'strict-dynamic'");
            if has(list, "'unsafe-inline'") && !strict {
                return true;
            }
            if kind != Inline::Handler && nonce_matches(list, nonce) {
                return true;
            }
            (kind != Inline::Handler || has(list, "'unsafe-hashes'"))
                && list.iter().filter_map(|s| hash_of(s)).any(|h| h.value == digest(h.bits, core::iter::once(text.as_bytes())))
        })
    }

    /// eval など、文字をコードにすること
    pub fn allows_eval(&self) -> bool {
        self.all(&["script-src", "default-src"], |_, list| has(list, "'unsafe-eval'"))
    }

    pub fn allows_base(&self, url: &Url) -> bool {
        self.all(&["base-uri"], |policy, list| policy.matches(list, url, false))
    }

    pub fn allows_form(&self, url: &Url, redirected: bool) -> bool {
        self.all(&["form-action"], |policy, list| policy.matches(list, url, redirected))
    }

    /// form-action の部分だけを、ほかのプロセスへ渡す形にする（決まりの文字と、'self' の出どころの URL。それぞれを add に渡すと戻る）
    pub fn form_actions(&self) -> Vec<(String, String)> {
        let lists = self.0.iter().filter_map(|policy| Some((policy.list(&["form-action"])?, policy.own.as_ref())));
        // 'self' に要るのは出どころだけ。URL の残りは渡さない
        let place = |own: &Url| if matches!(own.scheme.as_str(), "http" | "https") { own.origin() } else { format!("{}:", own.scheme) };
        lists.map(|(list, own)| (format!("form-action {}", list.join(" ")), own.map_or(String::new(), place))).collect()
    }

    /// frame-ancestors の指定があるか（あれば X-Frame-Options は見ない）
    pub fn has_ancestors(&self) -> bool {
        self.0.iter().any(|policy| policy.list(&["frame-ancestors"]).is_some())
    }

    /// 祖先の出どころ（"https://example.com" の形）がどれも許されているか
    pub fn allows_ancestors(&self, origins: &[String]) -> bool {
        self.all(&["frame-ancestors"], |policy, list| {
            origins.iter().all(|origin| Url::parse(origin, None).is_some_and(|url| policy.matches(list, &url, true)))
        })
    }

    pub fn sandbox(&self) -> Sandbox {
        let lists = self.0.iter().filter_map(|policy| policy.list(&["sandbox"]));
        lists.fold(Sandbox::default(), |flags, list| flags.with(Sandbox::parse(&list.join(" "))))
    }

    pub fn upgrades(&self) -> bool {
        self.0.iter().any(|policy| policy.list(&["upgrade-insecure-requests"]).is_some())
    }
}

fn has(list: &[String], word: &str) -> bool {
    list.iter().any(|s| s.eq_ignore_ascii_case(word))
}

fn quoted(source: &str) -> Option<&str> {
    source.strip_prefix('\'')?.strip_suffix('\'')
}

fn nonce_of(source: &str) -> Option<&str> {
    let inner = quoted(source)?;
    let (name, value) = inner.split_at_checked(6)?;
    (name.eq_ignore_ascii_case("nonce-") && !value.is_empty()).then_some(value)
}

fn hash_of(source: &str) -> Option<Hash> {
    parse_hash(quoted(source)?)
}

fn nonce_matches(list: &[String], nonce: &str) -> bool {
    !nonce.is_empty() && list.iter().filter_map(|s| nonce_of(s)).any(|n| n == nonce)
}

/// integrity の指定がどれも、決まりの中のハッシュにあるか
fn hashes_match(list: &[String], integrity: &str) -> bool {
    let wanted = strongest(integrity);
    let known: Vec<Hash> = list.iter().filter_map(|s| hash_of(s)).collect();
    !wanted.is_empty() && wanted.iter().all(|w| known.iter().any(|k| k.value == w.value))
}

impl Policy {
    fn list(&self, names: &[&str]) -> Option<&[String]> {
        names.iter().find_map(|name| self.directives.iter().find(|d| d.0 == *name)).map(|d| d.1.as_slice())
    }

    fn matches(&self, list: &[String], url: &Url, redirected: bool) -> bool {
        list.iter().any(|source| self.source_matches(source, url, redirected))
    }

    fn source_matches(&self, source: &str, url: &Url, redirected: bool) -> bool {
        let own = self.own.as_ref();
        if source == "*" {
            return matches!(url.scheme.as_str(), "http" | "https" | "ws" | "wss") || own.is_some_and(|own| own.scheme == url.scheme);
        }
        if source.eq_ignore_ascii_case("'self'") {
            return own.is_some_and(|own| {
                own.host.is_some() && own.host == url.host && (own.scheme == url.scheme && own.port == url.port || own.port.is_none() && url.port.is_none() && (matches!(url.scheme.as_str(), "https" | "wss") || own.scheme == "http" && url.scheme == "ws"))
            });
        }
        if source.starts_with('\'') {
            return false;
        }
        // scheme:
        if let Some(scheme) = source.strip_suffix(':')
            && !scheme.is_empty() && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        {
            return scheme_matches(&scheme.to_ascii_lowercase(), &url.scheme);
        }
        let Some(host) = url.host.as_deref().filter(|host| !host.is_empty()) else { return false };
        let (scheme, rest) = match source.split_once("://") {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
            None => (None, source),
        };
        if !match &scheme {
            Some(scheme) => scheme_matches(scheme, &url.scheme),
            None => own.is_some_and(|own| scheme_matches(&own.scheme, &url.scheme)),
        } {
            return false;
        }
        let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (name, port) = match place.rfind(':').filter(|&at| !place[at..].contains(']')) {
            Some(at) => (&place[..at], Some(&place[at + 1..])),
            None => (place, None),
        };
        let name = name.to_ascii_lowercase();
        let host_ok = match name.strip_prefix('*') {
            Some("") => true,
            Some(suffix) => suffix.starts_with('.') && host.len() > suffix.len() && host.ends_with(suffix),
            None => host == name,
        };
        let default = crate::url::default_port(&url.scheme);
        let actual = url.port.or(default);
        let port_ok = match port {
            None => url.port.is_none(),
            Some("*") => true,
            Some(port) => port.parse::<u16>().ok().is_some_and(|port| Some(port) == actual || port == 80 && actual == Some(443)),
        };
        host_ok && port_ok && (redirected || path_matches(path, &url.pathname()))
    }
}

/// 出どころ url が、host-source か scheme-source の source に合うか
pub(crate) fn source_matches(source: &str, url: &Url) -> bool {
    Policy { directives: Vec::new(), own: Some(url.clone()) }.source_matches(source, url, false)
}

fn scheme_matches(allowed: &str, scheme: &str) -> bool {
    allowed == scheme || matches!((allowed, scheme), ("http", "https") | ("ws", "wss" | "http" | "https") | ("wss", "https"))
}

fn path_matches(allowed: &str, path: &str) -> bool {
    if allowed.is_empty() || allowed == "/" && path.is_empty() {
        return true;
    }
    let allowed = crate::url::percent_decode(allowed.split(['?', '#']).next().unwrap_or("").as_bytes());
    let path = crate::url::percent_decode(path.as_bytes());
    if allowed.ends_with(b"/") { path.starts_with(&allowed) } else { path == allowed }
}

// ---- JS と Page ----

impl crate::Page {
    /// 文書の決まりを決める（set_url のあと、スクリプトを動かす前に呼ぶ）
    pub fn set_security(vm: &mut Vm, context: Context) {
        vm.eval_allowed = context.csp.allows_eval();
        // Worker には localStorage も sessionStorage もない
        if !crate::workers::inside(vm) && (context.sandbox.blocks(Sandbox::ORIGIN) || !context.may_store()) {
            let g = vm.global;
            for name in ["localStorage", "sessionStorage"] {
                builtins::accessor(vm, g, name, Some(no_storage), None);
            }
        }
        page(vm).security = context;
    }

    /// 要素の nonce（内部スロット。なければ属性）
    pub fn nonce(&self, n: NodeId) -> String {
        self.nonces.get(&n.index()).cloned().or_else(|| self.doc.attr(n, names::NONCE).map(String::from)).unwrap_or_default()
    }
}

fn no_storage(vm: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    let why = if context(vm).may_store() { "The document is sandboxed and lacks the 'allow-same-origin' flag." } else { "Access is denied for this document." };
    Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to read the 'localStorage' property from 'Window': {why}"), "SecurityError"))
}

/// 今の文書の、通信の要求元としての様子
pub fn client(vm: &Vm) -> Client {
    let p = page(vm);
    p.security.client(&p.url)
}

/// 文書の決まり
pub fn context(vm: &Vm) -> &Context {
    &page(vm).security
}

/// 今の文書の出どころ
pub fn origin(vm: &Vm) -> String {
    let p = page(vm);
    p.security.origin(&p.url)
}

pub(crate) fn nonce(vm: &Vm, n: NodeId) -> String {
    page(vm).nonce(n)
}

/// 直に書いたスクリプトを動かしてよいか
pub(crate) fn inline_script(vm: &mut Vm, n: NodeId, text: &str) -> bool {
    let csp = page(vm).security.csp.clone();
    csp.is_empty() || csp.allows_inline(Inline::Script, &nonce(vm, n), text) || refuse(vm, "inline script")
}

pub(crate) fn inline_handler(vm: &mut Vm, text: &str) -> bool {
    page(vm).security.csp.allows_inline(Inline::Handler, "", text) || refuse(vm, "inline event handler")
}

fn refuse(vm: &mut Vm, what: &str) -> bool {
    page(vm).embedder.console(2, &alloc::format!("Refused to execute {} because it violates the document's Content Security Policy.", what));
    false
}

fn js_may_store(vm: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::bool(context(vm).may_store()))
}

fn js_origin(vm: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    let origin = origin(vm);
    Ok(vm.new_str(&origin))
}

/// N.sameOrigin(URL)
fn js_same_origin(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let url = vm.to_rust(arg(args, 0));
    let same = Url::parse(&url, None).is_some_and(|url| client(vm).same_origin(&url));
    Ok(Value::bool(same))
}

/// N.simpleHeader(名前, 値)
fn js_simple_header(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let (name, value) = (vm.to_rust(arg(args, 0)), vm.to_rust(arg(args, 1)));
    Ok(Value::bool(simple_header(&name, &value)))
}

/// N.integrityOk(指定, バイト列)
fn js_integrity(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let text = vm.to_rust(arg(args, 0));
    let bytes = crate::encoding::bytes_of(vm, arg(args, 1)).map_or(&[][..], |b| &*b);
    Ok(Value::bool(integrity_ok(&text, core::iter::once(bytes))))
}

/// N.hasIntegrity(指定)
fn js_has_integrity(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let text = vm.to_rust(arg(args, 0));
    Ok(Value::bool(has_integrity(&text)))
}

/// N.jsMime(Content-Type)
fn js_mime(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    // ページが Blob.prototype などを書き換えると、文字列でないものも来る
    let text = arg(args, 0);
    let js = vm.is_string(text) && crate::script::is_js_type(&vm.to_rust(text));
    Ok(Value::bool(js))
}

/// N.cspWorker(値): ネットワークから来た Worker は、その応答の決まりに従う
fn js_worker(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let text = vm.to_rust(arg(args, 0));
    worker_policy(vm, &text);
    Ok(Value::UNDEFINED)
}

pub(crate) fn worker_policy(vm: &mut Vm, text: &str) {
    let mut csp = Policies::default();
    csp.add(text, &page(vm).url, false);
    let context = Context { csp: Arc::new(csp), ..page(vm).security.clone() };
    crate::Page::set_security(vm, context);
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "origin", 0, js_origin);
    builtins::method(vm, n, "mayStore", 0, js_may_store);
    builtins::method(vm, n, "sameOrigin", 1, js_same_origin);
    builtins::method(vm, n, "simpleHeader", 2, js_simple_header);
    builtins::method(vm, n, "integrityOk", 2, js_integrity);
    builtins::method(vm, n, "hasIntegrity", 1, js_has_integrity);
    builtins::method(vm, n, "jsMime", 1, js_mime);
    builtins::method(vm, n, "cspWorker", 1, js_worker);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s, None).unwrap()
    }

    fn csp(text: &str) -> Policies {
        let mut p = Policies::default();
        p.add(text, "https://a.test/dir/page.html", false);
        p
    }

    fn headers(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(k, v)| (String::from(*k), String::from(*v))).collect()
    }

    #[test]
    fn form_actions() {
        let mut policies = csp("form-action 'self' https://pay.test/x; img-src 'none', script-src 'none', form-action https:");
        policies.add("form-action http://b.test:8080 'self'", "http://b.test:8080/secret?q", false);
        let packed = policies.form_actions();
        assert!(packed.len() == 3 && packed.iter().all(|(_, own)| !own.contains("secret")));
        let mut other = Policies::default();
        packed.iter().for_each(|(text, own)| other.add(text, own, false));
        for to in ["https://a.test/", "https://pay.test/x", "https://pay.test/y", "http://b.test:8080/", "https://c.test/"] {
            for redirected in [false, true] {
                assert_eq!(other.allows_form(&url(to), redirected), policies.allows_form(&url(to), redirected), "{to}");
            }
        }
        let mut one = Policies::default();
        one.add(&packed[0].0, &packed[0].1, false);
        assert!(one.allows_form(&url("https://a.test/"), false) && one.allows_form(&url("https://pay.test/y"), true));
        assert!(!one.allows_form(&url("https://pay.test/y"), false) && !one.allows_form(&url("https://c.test/"), true));
        assert!(csp("default-src 'none'").form_actions().is_empty());
        assert!(!csp("form-action").allows_form(&url("https://a.test/"), false));
        assert_eq!(csp("form-action").form_actions().len(), 1);
    }

    #[test]
    fn csp_sources() {
        let img = |policy: &str, to: &str| csp(policy).allows(Kind::Image, None, &url(to), false);
        assert!(img("script-src 'none'", "https://b.test/x.png"));
        assert!(!img("default-src 'none'", "https://a.test/x.png"));
        assert!(!img("default-src", "https://a.test/x.png"));
        assert!(img("img-src 'self'; default-src 'none'", "https://a.test/x.png"));
        assert!(!img("img-src 'self'", "http://a.test/x.png"));
        assert!(!img("img-src 'self'", "https://a.test:8443/x.png"));
        assert!(img("img-src *.b.test", "https://c.b.test/x.png"));
        assert!(!img("img-src *.b.test", "https://b.test/x.png"));
        assert!(!img("img-src *.b.test", "https://xb.test/x.png"));
        assert!(img("img-src http://b.test", "https://b.test/x.png"));
        assert!(img("img-src https:", "https://b.test/x.png"));
        assert!(!img("img-src https:", "http://b.test/x.png"));
        assert!(!img("img-src *", "data:image/png,x"));
        assert!(img("img-src data:", "data:image/png,x"));
        assert!(img("img-src b.test:*", "https://b.test:99/x.png"));
        assert!(img("img-src b.test/dir/", "https://b.test/dir/x.png"));
        assert!(!img("img-src b.test/dir/", "https://b.test/x.png"));
        assert!(csp("img-src b.test/dir/").allows(Kind::Image, None, &url("https://b.test/x.png"), true));
        assert!(!img("img-src 'self', img-src b.test", "https://b.test/x.png"));
    }

    #[test]
    fn csp_scripts() {
        let meta = |nonce: &str, parser_inserted| ScriptMeta { nonce: String::from(nonce), parser_inserted, ..Default::default() };
        let policy = csp("script-src 'nonce-abc' 'strict-dynamic' https: 'unsafe-inline'");
        let to = url("https://b.test/x.js");
        assert!(policy.allows(Kind::Script, Some(&meta("abc", true)), &to, false));
        assert!(!policy.allows(Kind::Script, Some(&meta("", true)), &to, false));
        assert!(policy.allows(Kind::Script, Some(&meta("", false)), &to, false));
        assert!(policy.allows_inline(Inline::Script, "abc", "1"));
        assert!(!policy.allows_inline(Inline::Script, "", "1"));
        assert!(!policy.allows_eval());
        assert!(csp("script-src 'unsafe-inline'").allows_inline(Inline::Handler, "", "1"));
        // echo -n 'alert(1)' | openssl dgst -sha256 -binary | base64
        let hashed = csp("script-src 'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='");
        assert!(hashed.allows_inline(Inline::Script, "", "alert(1)"));
        assert!(!hashed.allows_inline(Inline::Script, "", "alert(2)"));
        assert!(!hashed.allows_inline(Inline::Handler, "", "alert(1)"));
    }

    #[test]
    fn integrity() {
        let ok = |text: &str, data: &str| integrity_ok(text, data.as_bytes().chunks(3));
        assert!(ok("", "x"));
        assert!(ok("md5-abc", "x"));
        assert!(ok("sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=", "alert(1)"));
        assert!(!ok("sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=", "alert(2)"));
        // 強い種類だけを見る
        let strong = alloc::format!("sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI= sha512-{}==", "A".repeat(86));
        assert!(!ok(&strong, "alert(1)"));
    }

    #[test]
    fn cors() {
        let any = headers(&[("Access-Control-Allow-Origin", "*")]);
        assert!(cors_ok(&any, "https://a.test", false));
        assert!(!cors_ok(&any, "https://a.test", true));
        let own = headers(&[("Access-Control-Allow-Origin", "https://a.test"), ("Access-Control-Allow-Credentials", "true")]);
        assert!(cors_ok(&own, "https://a.test", true));
        assert!(!cors_ok(&own, "https://b.test", false));
        assert!(!cors_ok(&own, "null", false));
        assert!(preflight("GET", &headers(&[("Accept", "*/*")])).is_none());
        assert!(preflight("POST", &headers(&[("content-type", "text/plain;charset=UTF-8")])).is_none());
        assert_eq!(preflight("POST", &headers(&[("content-type", "application/json"), ("X-A", "1")])), Some(alloc::vec![String::from("content-type"), String::from("x-a")]));
        assert_eq!(preflight("PUT", &[]), Some(Vec::new()));
        let names = [String::from("x-a")];
        assert!(!preflight_ok(200, &own, "https://a.test", true, "PUT", &names));
        let mut full = own.clone();
        full.extend(headers(&[("access-control-allow-methods", "PUT, DELETE"), ("access-control-allow-headers", "X-A")]));
        assert!(preflight_ok(204, &full, "https://a.test", true, "PUT", &names));
        assert!(!preflight_ok(404, &full, "https://a.test", true, "PUT", &names));
    }

    #[test]
    fn requests() {
        let page = Context::default();
        let run = |context: &Context, from: &str, cors, to: &str| check(&context.client(from), Kind::Script, None, cors, &url(to), false).is_ok();
        assert!(!run(&page, "https://a.test/", false, "file:///a.js"));
        assert!(!run(&page, "about:blank", false, "file:///a.js"));
        assert!(run(&page, "file:///a.html", false, "file:///a.js"));
        assert!(!run(&page, "file:///a.html", true, "file:///a.js"));
        assert!(run(&Context { app: true, ..Default::default() }, "file:///a.html", true, "file:///a.js"));
        assert!(!run(&page, "https://a.test/", false, "http://a.test/a.js"));
        assert!(run(&page, "https://a.test/", false, "http://localhost:8000/a.js"));
        assert!(run(&page, "http://a.test/", false, "http://b.test/a.js"));
        let mut to = url("http://b.test/a.png");
        upgrade(&page.client("https://a.test/"), Kind::Image, &mut to);
        assert_eq!(to.href(), "https://b.test/a.png");
        let boxed = Context { sandbox: Sandbox::parse("allow-scripts"), ..Default::default() };
        assert_eq!(boxed.origin("https://a.test/"), "null");
        assert!(boxed.sandbox.blocks(Sandbox::FORMS) && !boxed.sandbox.blocks(Sandbox::SCRIPTS));
    }

    #[test]
    fn spaces() {
        for ip in [[127, 0, 0, 1], [127, 255, 0, 1], [0, 0, 0, 0], [198, 18, 0, 1], [198, 19, 255, 255]] {
            assert_eq!(Space::of(ip), Space::Loopback, "{ip:?}");
        }
        for ip in [[10, 0, 0, 1], [172, 16, 0, 1], [172, 31, 0, 1], [192, 168, 1, 1], [169, 254, 0, 1], [100, 64, 0, 1], [100, 127, 0, 1], [0, 0, 0, 1]] {
            assert_eq!(Space::of(ip), Space::Local, "{ip:?}");
        }
        for ip in [[8, 8, 8, 8], [172, 15, 0, 1], [172, 32, 0, 1], [192, 167, 0, 1], [100, 63, 0, 1], [100, 128, 0, 1], [198, 20, 0, 1]] {
            assert_eq!(Space::of(ip), Space::Public, "{ip:?}");
        }
        let (public, local, loopback) = ([8, 8, 8, 8], [192, 168, 1, 1], [127, 0, 0, 1]);
        let ok = |space, from: &str, to: &str, ip| may_connect(&Context { space, ..Default::default() }.client(from), &url(to), ip);
        assert!(ok(Space::Public, "https://a.test/", "https://b.test/", public));
        assert!(!ok(Space::Public, "https://a.test/", "https://b.test/", local));
        assert!(!ok(Space::Public, "https://a.test/", "http://localhost/", loopback));
        assert!(ok(Space::Local, "http://a.test/", "http://b.test/", local));
        assert!(!ok(Space::Local, "http://a.test/", "http://localhost/", loopback));
        assert!(ok(Space::Loopback, "http://localhost/", "http://b.test/", local));
        // 同じ出どころなら、途中で書き換えられないときだけ
        assert!(ok(Space::Public, "https://a.test/", "https://a.test/x", local));
        assert!(!ok(Space::Public, "http://a.test/", "http://a.test/x", local));
        assert!(ok(Space::Public, "file:///a.html", "http://b.test/", local));
        assert!(!ok(Space::Public, "about:blank", "http://b.test/", local));
    }
}
