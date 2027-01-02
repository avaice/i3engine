//! Permissions Policy。文書と、中の iframe に使わせる機能を、`Permissions-Policy` ヘッダーと iframe の allow 属性で決める
//!
//! 扱うのは、作ってある機能だけ。知らない名前は、仕様どおり読み飛ばす

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::security::source_matches;
use crate::url::Url;

/// 機能。どれも、初めは同じ出どころの iframe にだけ使わせる（default allowlist が 'self'）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Feature {
    Autoplay,
    ClipboardWrite,
    CredentialsCreate,
    CredentialsGet,
}

impl Feature {
    const ALL: [Feature; 4] = [Feature::Autoplay, Feature::ClipboardWrite, Feature::CredentialsCreate, Feature::CredentialsGet];

    fn parse(name: &str) -> Option<Feature> {
        match name {
            "autoplay" => Some(Feature::Autoplay),
            "clipboard-write" => Some(Feature::ClipboardWrite),
            "publickey-credentials-create" => Some(Feature::CredentialsCreate),
            "publickey-credentials-get" => Some(Feature::CredentialsGet),
            _ => None,
        }
    }
}

#[derive(Clone, Default, Debug)]
struct Allowlist {
    all: bool,
    /// 決めた文書の出どころ
    own: bool,
    /// iframe の src の出どころ
    src: bool,
    sources: Vec<String>,
}

impl Allowlist {
    fn has(&self, origin: &str) -> bool {
        self.all || Url::parse(origin, None).is_some_and(|url| self.sources.iter().any(|source| source_matches(source, &url)))
    }
}

/// 1 つの文書の決まり。既定は、一番外の文書のもの
#[derive(Clone, Default, Debug)]
pub struct Permissions {
    /// 外の文書が使わせない機能
    denied: Vec<Feature>,
    /// ヘッダーで決めたもの
    declared: Vec<(Feature, Allowlist)>,
}

/// iframe と、それがある文書
#[derive(Clone, Default)]
pub struct Container {
    pub permissions: Permissions,
    /// iframe がある文書の出どころ（不透明なら "null"）
    pub origin: String,
    /// allow 属性
    pub allow: String,
    /// iframe の src の出どころ（不透明なら "null"）
    pub src: String,
    /// 中に出す文書が、src で読んだものか。不透明な出どころは文字で比べられないので、これで見分ける
    pub initial: bool,
}

fn same(a: &str, b: &str) -> bool {
    a != "null" && a == b
}

impl Permissions {
    /// container の中に出す、出どころが origin の文書のもの
    pub fn inherit(container: &Container, origin: &str) -> Permissions {
        let allow = parse_allow(&container.allow);
        let own = same(&container.origin, origin);
        let src = if container.src == "null" { origin == "null" && container.initial } else { container.src == origin };
        let enabled = |feature: Feature| {
            let outer = &container.permissions;
            outer.allows(feature)
                && outer.declared(feature).is_none_or(|list| list.own && own || list.has(origin))
                && find(&allow, feature).map_or(own, |list| list.own && own || list.src && src || list.has(origin))
        };
        Permissions { denied: Feature::ALL.into_iter().filter(|&feature| !enabled(feature)).collect(), declared: Vec::new() }
    }

    /// 応答のヘッダーを読む。origin は文書の出どころ
    pub fn declare(&mut self, headers: &[(String, String)], origin: &str) {
        let values: Vec<&str> = headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("permissions-policy")).map(|(_, value)| value.as_str()).collect();
        for (feature, value) in dictionary(&values.join(",")).unwrap_or_default() {
            let mut list = Allowlist::default();
            for item in value {
                match item {
                    Item::Token(word) if word == "*" => list.all = true,
                    Item::Token(word) if word == "self" => list.own = true,
                    // 'self' などの決まった字は、ヘッダーでは引用符なしで書く
                    Item::String(source) if !source.is_empty() && !source.starts_with('\'') => list.sources.push(source),
                    _ => {}
                }
            }
            self.declared.push((feature, list));
        }
        let own = |list: &Allowlist| list.own || list.has(origin);
        for (feature, list) in &self.declared {
            if !own(list) && !self.denied.contains(feature) {
                self.denied.push(*feature);
            }
        }
    }

    fn declared(&self, feature: Feature) -> Option<&Allowlist> {
        find(&self.declared, feature)
    }

    /// この文書が使えるか
    pub fn allows(&self, feature: Feature) -> bool {
        !self.denied.contains(&feature)
    }
}

fn find(list: &[(Feature, Allowlist)], feature: Feature) -> Option<&Allowlist> {
    list.iter().find(|(name, _)| *name == feature).map(|(_, list)| list)
}

/// iframe の allow 属性
fn parse_allow(text: &str) -> Vec<(Feature, Allowlist)> {
    let mut found: Vec<(Feature, Allowlist)> = Vec::new();
    for declaration in text.split(';') {
        let mut words = declaration.split_ascii_whitespace().peekable();
        let Some(feature) = words.next().and_then(Feature::parse) else { continue };
        if find(&found, feature).is_some() {
            continue;
        }
        let mut list = Allowlist { src: words.peek().is_none(), ..Allowlist::default() };
        for word in words {
            if word == "*" {
                list.all = true;
            } else if word.eq_ignore_ascii_case("'self'") {
                list.own = true;
            } else if word.eq_ignore_ascii_case("'src'") {
                list.src = true;
            } else if let Some(url) = Url::parse(word, None).filter(|url| url.scheme != "blob" && url.username.is_empty() && url.password.is_empty()) {
                let origin = url.origin();
                // 「*.」はヘッダーだけ（Chrome と同じ）
                if origin != "null" && !origin.contains('*') {
                    list.sources.push(origin);
                }
            }
        }
        found.push((feature, list));
    }
    found
}

// ---- Structured Fields（RFC 9651）の Dictionary ----

enum Item {
    Token(String),
    String(String),
    /// 数、真偽値、バイト列、日付
    Other,
}

/// 知っている機能と値（リストでない値は 1 つ）。形が正しくなければ、全体を捨てる
fn dictionary(text: &str) -> Option<Vec<(Feature, Vec<Item>)>> {
    let mut p = Parser(text.trim_matches(' '));
    let mut found: Vec<(Feature, Vec<Item>)> = Vec::new();
    while !p.0.is_empty() {
        let name = p.key()?;
        let mut value = Vec::new();
        if p.eat("=") {
            if p.eat("(") {
                loop {
                    let spaced = p.spaces();
                    if p.eat(")") {
                        break;
                    }
                    if !value.is_empty() && !spaced {
                        return None;
                    }
                    value.push(p.item()?);
                    p.parameters()?;
                }
            } else {
                value.push(p.item()?);
            }
        }
        p.parameters()?;
        // 同じ名前は、後のものを使う
        if let Some(feature) = Feature::parse(name) {
            match found.iter_mut().find(|(old, _)| *old == feature) {
                Some((_, old)) => *old = value,
                None => found.push((feature, value)),
            }
        }
        p.0 = p.0.trim_start_matches([' ', '\t']);
        if p.0.is_empty() {
            break;
        }
        if !p.eat(",") {
            return None;
        }
        p.0 = p.0.trim_start_matches([' ', '\t']);
        if p.0.is_empty() {
            return None;
        }
    }
    Some(found)
}

struct Parser<'a>(&'a str);

impl<'a> Parser<'a> {
    fn eat(&mut self, text: &str) -> bool {
        let rest = self.0.strip_prefix(text);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    fn spaces(&mut self) -> bool {
        let rest = self.0.trim_start_matches(' ');
        let found = rest.len() < self.0.len();
        self.0 = rest;
        found
    }

    fn take(&mut self, test: impl Fn(char) -> bool) -> &'a str {
        let (found, rest) = self.0.split_at(self.0.find(|c| !test(c)).unwrap_or(self.0.len()));
        self.0 = rest;
        found
    }

    fn key(&mut self) -> Option<&'a str> {
        if !self.0.starts_with(|c: char| c.is_ascii_lowercase() || c == '*') {
            return None;
        }
        Some(self.take(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.*".contains(c)))
    }

    fn parameters(&mut self) -> Option<()> {
        while self.eat(";") {
            self.spaces();
            self.key()?;
            if self.eat("=") {
                self.item()?;
            }
        }
        Some(())
    }

    fn number(&mut self) -> Option<bool> {
        self.eat("-");
        let whole = self.take(|c| c.is_ascii_digit()).len();
        if self.eat(".") {
            let part = self.take(|c| c.is_ascii_digit()).len();
            return ((1..=12).contains(&whole) && (1..=3).contains(&part)).then_some(false);
        }
        (1..=15).contains(&whole).then_some(true)
    }

    fn item(&mut self) -> Option<Item> {
        match self.0.chars().next()? {
            '"' => self.string().map(Item::String),
            '-' | '0'..='9' => self.number().map(|_| Item::Other),
            '*' | 'a'..='z' | 'A'..='Z' => Some(Item::Token(self.take(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~:/".contains(c)).to_string())),
            '?' => (self.eat("?0") || self.eat("?1")).then_some(Item::Other),
            ':' => {
                self.eat(":");
                self.take(|c| c.is_ascii_alphanumeric() || "+/=".contains(c));
                self.eat(":").then_some(Item::Other)
            }
            '@' => {
                self.eat("@");
                self.number()?.then_some(Item::Other)
            }
            '%' => {
                self.eat("%");
                self.string().map(|_| Item::Other)
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat("\"") {
            return None;
        }
        let mut out = String::new();
        let mut chars = self.0.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    self.0 = &self.0[at + 1..];
                    return Some(out);
                }
                '\\' => out.push(chars.next().map(|(_, c)| c).filter(|c| matches!(c, '"' | '\\'))?),
                ' '..='~' => out.push(c),
                _ => return None,
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: &str = "https://top.test";
    const IN: &str = "https://in.test";

    fn declared(value: &str) -> Permissions {
        let mut out = Permissions::default();
        out.declare(&[("Permissions-Policy".into(), value.into())], TOP);
        out
    }

    fn allowed(outer: &Permissions, allow: &str, src: &str, initial: bool, origin: &str) -> bool {
        let container = Container { permissions: outer.clone(), origin: TOP.into(), allow: allow.into(), src: src.into(), initial };
        Permissions::inherit(&container, origin).allows(Feature::Autoplay)
    }

    #[test]
    fn attribute() {
        let top = Permissions::default();
        assert!(top.allows(Feature::Autoplay));
        for (allow, own, other, moved) in [
            ("", true, false, false),
            ("autoplay", false, true, false),
            ("AUTOPLAY", true, false, false),
            ("fullscreen; autoplay ; clipboard-write", false, true, false),
            ("autoplay *", true, true, true),
            ("autoplay 'none'", false, false, false),
            ("autoplay 'none'; autoplay *", false, false, false),
            ("autoplay 'SELF'", true, false, false),
            ("autoplay 'self' 'src'", true, true, false),
            ("autoplay https://in.test/path", false, true, false),
            ("autoplay in.test", false, false, false),
            ("autoplay https://*.test", false, false, false),
            ("autoplay https://user@in.test", false, false, false),
            ("autoplay https://moved.test", false, false, true),
            ("clipboard-write", true, false, false),
        ] {
            // src は別のサイト。中の文書が、外と同じ出どころ、src のとおり、別のサイトへ移ったあと
            let got = [TOP, IN, "https://moved.test"].map(|origin| allowed(&top, allow, IN, true, origin));
            assert_eq!(got, [own, other, moved], "{allow}");
        }
        assert!(allowed(&top, "autoplay", TOP, true, TOP));
        // 不透明な出どころは、src で読んだ文書だけ
        assert!(allowed(&top, "autoplay", "null", true, "null"));
        assert!(!allowed(&top, "autoplay", "null", false, "null"));
        assert!(allowed(&top, "autoplay *", "null", false, "null"));
        assert!(!allowed(&top, "", "null", true, "null"));
        assert!(!allowed(&top, "autoplay 'self'", "null", true, "null"));
    }

    #[test]
    fn header() {
        // 文書、同じ出どころの iframe、allow="autoplay" の別のサイトの iframe
        for (value, want) in [
            ("", [true, true, true]),
            ("autoplay=()", [false, false, false]),
            ("autoplay=*", [true, true, true]),
            ("autoplay=(*)", [true, true, true]),
            ("autoplay=self", [true, true, false]),
            ("autoplay=(self \"https://in.test\")", [true, true, true]),
            ("autoplay=(self \"https://*.test\")", [true, true, true]),
            ("autoplay=(self \"https://*.in.test\" \"https://*.*.test\" \"*://in.test\")", [true, true, false]),
            // 自分を入れないと、中の iframe にも使わせられない
            ("autoplay=(\"https://in.test\")", [false, false, false]),
            ("autoplay=(\"https://top.test\")", [true, true, false]),
            ("autoplay=(\"'self'\")", [false, false, false]),
            ("autoplay", [false, false, false]),
            ("autoplay=?1, camera=()", [false, false, false]),
            ("camera=(), geolocation=(self \"a\\\"b\");report-to=x, autoplay=();a=1;b=\"c\"", [false, false, false]),
            ("autoplay=(), autoplay=*", [true, true, true]),
            // 形が正しくなければ、全体を捨てる
            ("autoplay=(), ", [true, true, true]),
            ("autoplay=(),", [true, true, true]),
            ("autoplay=() camera=()", [true, true, true]),
            ("autoplay=(self", [true, true, true]),
            ("autoplay 'none'", [true, true, true]),
            ("autoplay=(), Camera=()", [true, true, true]),
            ("autoplay=(\"a\"\"b\")", [true, true, true]),
            ("autoplay=(), x=1.2345", [true, true, true]),
            ("autoplay=(), x=:YQ==:, y=@12, z=-1.5, w=?0, v=%\"a\"", [false, false, false]),
        ] {
            let top = declared(value);
            let got = [top.allows(Feature::Autoplay), allowed(&top, "", TOP, true, TOP), allowed(&top, "autoplay", IN, true, IN)];
            assert_eq!(got, want, "{value}");
        }
        // 知らない名前がいくつあっても、読める
        let many: String = (0..60000).map(|i| alloc::format!("x{i},")).collect();
        assert!(!declared(&(many + "autoplay=()")).allows(Feature::Autoplay));
        // ヘッダーが 2 つあれば、つないで読む
        let mut two = Permissions::default();
        two.declare(&[("permissions-policy".into(), "camera=()".into()), ("permissions-policy".into(), "autoplay=()".into())], TOP);
        assert!(!two.allows(Feature::Autoplay) && two.allows(Feature::ClipboardWrite));
    }

    #[test]
    fn nested() {
        // 外が使わせない機能は、中のヘッダーでも、さらに中の allow でも使えない
        let container = |permissions: Permissions, origin: &str, allow: &str| Container { permissions, origin: origin.into(), allow: allow.into(), src: IN.into(), initial: true };
        let mut inner = Permissions::inherit(&container(Permissions::default(), TOP, ""), IN);
        inner.declare(&[("permissions-policy".into(), "autoplay=*".into())], IN);
        assert!(!inner.allows(Feature::Autoplay));
        assert!(!Permissions::inherit(&container(inner, IN, "autoplay *"), IN).allows(Feature::Autoplay));
        // 任された iframe は、同じ出どころと、さらに任せた相手に使わせられる
        let inner = Permissions::inherit(&container(Permissions::default(), TOP, "autoplay"), IN);
        assert!(Permissions::inherit(&container(inner.clone(), IN, ""), IN).allows(Feature::Autoplay));
        assert!(!Permissions::inherit(&container(inner.clone(), IN, ""), TOP).allows(Feature::Autoplay));
        assert!(Permissions::inherit(&container(inner, IN, "autoplay https://top.test"), TOP).allows(Feature::Autoplay));
        // 出どころの不透明な文書は、自分には使えて、中の不透明な文書には使わせない
        let mut opaque = Permissions::default();
        opaque.declare(&[("permissions-policy".into(), "autoplay=self".into())], "null");
        assert!(opaque.allows(Feature::Autoplay));
        assert!(!Permissions::inherit(&Container { permissions: opaque, origin: "null".into(), allow: "autoplay".into(), src: "null".into(), initial: true }, "null").allows(Feature::Autoplay));
    }
}
