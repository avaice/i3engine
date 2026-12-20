// XML の構文解析（整形式かの検査と名前空間の解決まで。DTD は内部サブセットを読み飛ばすだけで、実体は定義済みのものと文字参照だけ）。
// 整形式でなければ false を返し、できかけの木は捨てる。CDATA セクションはテキストとして入れる

use alloc::string::String;
use alloc::vec::Vec;

use crate::dom::{Document, NodeId, XML_NS, XMLNS_NS};

const MAX_DEPTH: usize = 1024;

fn is_name_start(c: char) -> bool {
    c == '_' || c == ':' || c.is_ascii_alphabetic() || (c as u32 >= 0xC0 && c != '\u{D7}' && c != '\u{F7}' && !matches!(c as u32, 0x2000..=0x206F if !matches!(c as u32, 0x200C | 0x200D | 0x2070..=0x218F)) && c as u32 <= 0xEFFFF)
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.' || c == '\u{B7}' || matches!(c as u32, 0x300..=0x36F | 0x203F | 0x2040)
}

fn is_xml_char(c: char) -> bool {
    matches!(c as u32, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
    /// HTML の名前つき文字参照を使えるか（XHTML などの公開 ID の DOCTYPE があるとき）
    html_refs: bool,
}

// HTML の XML 構文で、HTML の名前つき文字参照の DTD を使う公開 ID
const HTML_REF_PUBLIC_IDS: [&str; 9] = [
    "-//W3C//DTD XHTML 1.0 Transitional//EN",
    "-//W3C//DTD XHTML 1.1//EN",
    "-//W3C//DTD XHTML 1.0 Strict//EN",
    "-//W3C//DTD XHTML 1.0 Frameset//EN",
    "-//W3C//DTD XHTML Basic 1.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0 plus SVG 1.1//EN",
    "-//W3C//DTD MathML 2.0//EN",
    "-//WAPFORUM//DTD XHTML Mobile 1.0//EN",
];

// HTML の名前つき文字参照（; まで含む名前）を引く
fn html_ref(name: &str) -> Option<(char, Option<char>)> {
    use crate::entities_gen as ent;
    let key = |i: usize| &ent::NAMES[ent::OFFSETS[i] as usize..ent::OFFSETS[i + 1] as usize];
    let want = name.as_bytes();
    let (mut a, mut z) = (0, ent::FIRST.len());
    while a < z {
        let m = (a + z) / 2;
        let k = key(m);
        // 表には ; で終わる名前と、昔の ; なしの名前がある。want に ; を付けたものと完全に一致するものを探す
        match k.iter().copied().cmp(want.iter().copied().chain(core::iter::once(b';'))) {
            core::cmp::Ordering::Less => a = m + 1,
            core::cmp::Ordering::Greater => z = m,
            core::cmp::Ordering::Equal => {
                return Some((char::from_u32(ent::FIRST[m])?, char::from_u32(ent::SECOND[m] as u32).filter(|&c| c != '\0')));
            }
        }
    }
    None
}

type Res<T> = Result<T, ()>;

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn starts(&self, p: &str) -> bool {
        self.rest().starts_with(p)
    }

    fn eat(&mut self, p: &str) -> bool {
        if self.starts(p) {
            self.i += p.len();
            true
        } else {
            false
        }
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn ws(&mut self) -> bool {
        let n = self.rest().len() - self.rest().trim_start_matches([' ', '\t', '\n', '\r']).len();
        self.i += n;
        n > 0
    }

    fn name(&mut self) -> Res<&'a str> {
        let r = self.rest();
        let mut it = r.char_indices();
        match it.next() {
            Some((_, c)) if is_name_start(c) => {}
            _ => return Err(()),
        }
        let end = it.find(|&(_, c)| !is_name_char(c)).map_or(r.len(), |(i, _)| i);
        self.i += end;
        Ok(&r[..end])
    }

    // 引用符で囲んだ文字列（そのまま）
    fn quoted(&mut self) -> Res<&'a str> {
        let q = self.peek().filter(|&c| c == '"' || c == '\'').ok_or(())?;
        self.i += 1;
        let r = self.rest();
        let end = r.find(q).ok_or(())?;
        self.i += end + 1;
        Ok(&r[..end])
    }

    // `&` の次から参照を読んで、out に足す
    fn reference(&mut self, out: &mut String) -> Res<()> {
        let r = self.rest();
        let end = r.find(';').ok_or(())?;
        let body = &r[..end];
        self.i += end + 1;
        let c = match body {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ if self.html_refs && !body.starts_with('#') => {
                let (a, b) = html_ref(body).ok_or(())?;
                out.push(a);
                if let Some(b) = b {
                    out.push(b);
                }
                return Ok(());
            }
            _ => {
                let num = body.strip_prefix('#').ok_or(())?;
                let v = match num.strip_prefix('x') {
                    Some(h) if !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(h, 16).map_err(|_| ())?,
                    None if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) => num.parse::<u32>().map_err(|_| ())?,
                    _ => return Err(()),
                };
                char::from_u32(v).filter(|&c| is_xml_char(c)).ok_or(())?
            }
        };
        out.push(c);
        Ok(())
    }

    fn attr_value(&mut self) -> Res<String> {
        let q = self.peek().filter(|&c| c == '"' || c == '\'').ok_or(())?;
        self.i += 1;
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or(())?;
            self.i += c.len_utf8();
            match c {
                _ if c == q => return Ok(out),
                '<' => return Err(()),
                '&' => self.reference(&mut out)?,
                '\t' | '\n' => out.push(' '),
                _ if !is_xml_char(c) => return Err(()),
                _ => out.push(c),
            }
        }
    }
}

// 名前を (接頭辞, 局所名) に分ける。: が 2 つ以上、端にあるものは名前空間として不正
fn split_qname(q: &str) -> Res<(Option<&str>, &str)> {
    match q.split_once(':') {
        None => Ok((None, q)),
        Some((p, l)) if !p.is_empty() && !l.is_empty() && !l.contains(':') => Ok((Some(p), l)),
        _ => Err(()),
    }
}

struct Open {
    node: u32,
    name: String,
    scope: usize,
}

/// XML 文書（application/xhtml+xml など）を解析する。整形式でなければ None
pub fn parse_xml(src: &[u8]) -> Option<Document> {
    let text = String::from_utf8_lossy(src);
    let mut doc = Document::new();
    let root = doc.root();
    doc.parse_xml_into(root, &text).then_some(doc)
}

impl Document {
    /// `src` を XML として解析し、文書ノード `into` の子にする。整形式でなければ false（`into` は空に戻す）
    pub fn parse_xml_into(&mut self, into: NodeId, src: &str) -> bool {
        let ok = self.xml_build(into.0, src).is_ok();
        if !ok {
            while let Some(c) = self.first_child(into) {
                self.free(c);
            }
        }
        let owner = self.owner(into);
        self.adopt(into, owner);
        ok
    }

    fn xml_build(&mut self, into: u32, src: &str) -> Res<()> {
        let mut norm = String::with_capacity(src.len());
        let src = src.strip_prefix('\u{FEFF}').unwrap_or(src);
        let mut it = src.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\r' {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                norm.push('\n');
            } else {
                norm.push(c);
            }
        }
        let mut p = Parser { s: &norm, i: 0, html_refs: false };
        // XML 宣言
        if p.starts("<?xml") && p.rest().as_bytes().get(5).is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'?')) {
            let end = p.rest().find("?>").ok_or(())?;
            p.i += end + 2;
        }
        let mut scope: Vec<(String, String)> = Vec::new();
        let mut stack: Vec<Open> = Vec::new();
        let mut text = String::new();
        let mut root_seen = false;
        let mut doctype_seen = false;
        loop {
            if p.i >= norm.len() {
                break;
            }
            let parent = stack.last().map_or(into, |o| o.node);
            if p.starts("<!--") {
                self.xml_flush(&mut text, &stack, parent)?;
                p.i += 4;
                let r = p.rest();
                let end = r.find("--").ok_or(())?;
                if !r[end..].starts_with("-->") || !r[..end].chars().all(is_xml_char) {
                    return Err(());
                }
                let c = self.create_comment(&r[..end]);
                self.append(parent, c.0);
                p.i += end + 3;
            } else if p.starts("<![CDATA[") {
                if stack.is_empty() {
                    return Err(());
                }
                p.i += 9;
                let r = p.rest();
                let end = r.find("]]>").ok_or(())?;
                if !r[..end].chars().all(is_xml_char) {
                    return Err(());
                }
                text.push_str(&r[..end]);
                p.i += end + 3;
            } else if p.starts("<?") {
                self.xml_flush(&mut text, &stack, parent)?;
                p.i += 2;
                let target = p.name()?;
                if target.eq_ignore_ascii_case("xml") || target.contains(':') {
                    return Err(());
                }
                let r = p.rest();
                let end = r.find("?>").ok_or(())?;
                let body = &r[..end];
                let data = if body.is_empty() {
                    body
                } else if body.starts_with([' ', '\t', '\n']) {
                    body.trim_start_matches([' ', '\t', '\n'])
                } else {
                    return Err(());
                };
                if !data.chars().all(is_xml_char) {
                    return Err(());
                }
                let n = self.create_pi(target, data);
                self.append(parent, n.0);
                p.i += end + 2;
            } else if p.starts("<!DOCTYPE") {
                if !stack.is_empty() || root_seen || doctype_seen {
                    return Err(());
                }
                doctype_seen = true;
                p.i += 9;
                if !p.ws() {
                    return Err(());
                }
                let name = p.name()?;
                p.ws();
                let (mut public_id, mut system_id) = ("", "");
                if p.eat("SYSTEM") {
                    p.ws();
                    system_id = p.quoted()?;
                } else if p.eat("PUBLIC") {
                    p.ws();
                    public_id = p.quoted()?;
                    p.ws();
                    system_id = p.quoted()?;
                    p.html_refs = HTML_REF_PUBLIC_IDS.contains(&public_id);
                }
                p.ws();
                if p.eat("[") {
                    // 内部サブセットは読み飛ばす（引用符とコメントの中の ] は数えない）
                    loop {
                        if p.starts("<!--") {
                            let end = p.rest().find("-->").ok_or(())?;
                            p.i += end + 3;
                            continue;
                        }
                        match p.peek().ok_or(())? {
                            ']' => {
                                p.i += 1;
                                break;
                            }
                            q @ ('"' | '\'') => {
                                p.i += 1;
                                let end = p.rest().find(q).ok_or(())?;
                                p.i += end + 1;
                            }
                            c => p.i += c.len_utf8(),
                        }
                    }
                    p.ws();
                }
                if !p.eat(">") {
                    return Err(());
                }
                let d = self.new_doctype(name, public_id, system_id);
                self.append(into, d);
            } else if p.starts("</") {
                self.xml_flush(&mut text, &stack, parent)?;
                p.i += 2;
                let name = p.name()?;
                p.ws();
                if !p.eat(">") {
                    return Err(());
                }
                let open = stack.pop().ok_or(())?;
                if open.name != name {
                    return Err(());
                }
                scope.truncate(open.scope);
            } else if p.starts("<") {
                self.xml_flush(&mut text, &stack, parent)?;
                if stack.is_empty() && root_seen {
                    return Err(());
                }
                if stack.len() >= MAX_DEPTH {
                    return Err(());
                }
                p.i += 1;
                let qname = p.name()?;
                let (eprefix, elocal) = split_qname(qname)?;
                let mut raw: Vec<(&str, String)> = Vec::new();
                let empty;
                loop {
                    let had_ws = p.ws();
                    if p.eat("/>") {
                        empty = true;
                        break;
                    }
                    if p.eat(">") {
                        empty = false;
                        break;
                    }
                    if !had_ws {
                        return Err(());
                    }
                    let an = p.name()?;
                    p.ws();
                    if !p.eat("=") {
                        return Err(());
                    }
                    p.ws();
                    let v = p.attr_value()?;
                    if raw.iter().any(|(n, _)| *n == an) {
                        return Err(());
                    }
                    raw.push((an, v));
                }
                let saved = scope.len();
                // 名前空間の宣言を先に集める
                for (an, v) in &raw {
                    let prefix = if *an == "xmlns" {
                        ""
                    } else if let Some(pf) = an.strip_prefix("xmlns:") {
                        if pf.is_empty() || pf.contains(':') || pf == "xmlns" || v.is_empty() {
                            return Err(());
                        }
                        if (pf == "xml") != (v == XML_NS) || v == XMLNS_NS {
                            return Err(());
                        }
                        pf
                    } else {
                        continue;
                    };
                    if prefix.is_empty() && (v == XML_NS || v == XMLNS_NS) {
                        return Err(());
                    }
                    scope.push((String::from(prefix), v.clone()));
                }
                let lookup = |scope: &Vec<(String, String)>, prefix: &str| -> Option<String> {
                    if prefix == "xml" {
                        return Some(String::from(XML_NS));
                    }
                    scope.iter().rev().find(|(p, _)| p == prefix).map(|(_, u)| u.clone()).filter(|u| !u.is_empty())
                };
                let uri = match eprefix {
                    Some(pf) => Some(lookup(&scope, pf).ok_or(())?),
                    None => lookup(&scope, ""),
                };
                let local = self.atoms.intern(elocal.as_bytes());
                let el = self.create_element_ns(uri.as_deref(), eprefix, local);
                // 属性（(URI, 局所名) の重複は不正）
                let mut seen: Vec<(Option<String>, &str)> = Vec::new();
                for (an, v) in &raw {
                    let (apf, alocal) = split_qname(an)?;
                    let auri = if *an == "xmlns" {
                        Some(String::from(XMLNS_NS))
                    } else {
                        match apf {
                            Some("xmlns") => Some(String::from(XMLNS_NS)),
                            Some(pf) => Some(lookup(&scope, pf).ok_or(())?),
                            None => None,
                        }
                    };
                    if seen.iter().any(|(u, l)| *u == auri && *l == alocal) {
                        return Err(());
                    }
                    seen.push((auri.clone(), alocal));
                    self.set_attr_ns(el, auri.as_deref(), apf, alocal, v);
                }
                self.append(parent, el.0);
                self.id_index(el.0);
                if stack.is_empty() {
                    root_seen = true;
                }
                if empty {
                    scope.truncate(saved);
                } else {
                    stack.push(Open { node: el.0, name: String::from(qname), scope: saved });
                }
            } else {
                // 文字データ
                let r = p.rest();
                let end = r.find(['<', '&']).unwrap_or(r.len());
                let chunk = &r[..end];
                if chunk.contains("]]>") || !chunk.chars().all(is_xml_char) {
                    return Err(());
                }
                text.push_str(chunk);
                p.i += end;
                if p.eat("&") {
                    if stack.is_empty() {
                        return Err(());
                    }
                    p.reference(&mut text)?;
                }
            }
        }
        self.xml_flush(&mut text, &stack, stack.last().map_or(into, |o| o.node))?;
        if !stack.is_empty() || !root_seen {
            return Err(());
        }
        Ok(())
    }

    // たまったテキストを入れる（要素の外では空白だけ許す）
    fn xml_flush(&mut self, text: &mut String, stack: &[Open], parent: u32) -> Res<()> {
        if text.is_empty() {
            return Ok(());
        }
        if stack.is_empty() {
            if !text.chars().all(|c| matches!(c, ' ' | '\t' | '\n')) {
                return Err(());
            }
        } else {
            let t = self.create_text(text);
            self.append(parent, t.0);
        }
        text.clear();
        Ok(())
    }
}
