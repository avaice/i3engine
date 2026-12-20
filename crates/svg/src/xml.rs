//! XML を読んで要素の木にする。検証はしない。壊れていても読める所まで読む

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

pub const NONE: u32 = u32::MAX;

const MAX_NODES: usize = 100_000;
const MAX_ATTRS: usize = 400_000;
const MAX_OPEN: usize = 256; // 開いたままの要素の数。超えた分の子は捨てる
const MAX_ENTITIES: usize = 64;
const MAX_CSS: usize = 1 << 20;
const MAX_EXPANDED: usize = 1 << 20;
const MAX_ENTITY_DEPTH: u32 = 4;

pub struct Attr<'a> {
    pub name: &'a str,
    pub value: Cow<'a, str>,
}

pub struct Node<'a> {
    pub name: &'a str, // 接頭辞を除いた名前。SVG でない名前空間の要素は ""
    pub parent: u32,
    pub first_child: u32,
    pub next: u32,
    pub attrs: (u32, u32),
}

#[derive(Default)]
pub struct Doc<'a> {
    pub nodes: Vec<Node<'a>>,
    pub attrs: Vec<Attr<'a>>,
    pub css: String,     // <style> の中身をつないだもの
    pub truncated: bool, // 上限で読むのをやめた
}

impl<'a> Doc<'a> {
    pub fn attrs(&self, node: u32) -> &[Attr<'a>] {
        let (start, end) = self.nodes[node as usize].attrs;
        &self.attrs[start as usize..end as usize]
    }

    pub fn attr(&self, node: u32, name: &str) -> Option<&str> {
        self.attrs(node).iter().find(|attr| attr.name == name).map(|attr| attr.value.as_ref())
    }

    /// href。なければ xlink:href
    pub fn href(&self, node: u32) -> Option<&str> {
        self.attr(node, "href").or_else(|| self.attr(node, "xlink:href"))
    }

    pub fn children(&self, node: u32) -> Children<'_, 'a> {
        Children { doc: self, next: self.nodes[node as usize].first_child }
    }
}

pub struct Children<'d, 'a> {
    doc: &'d Doc<'a>,
    next: u32,
}

impl Iterator for Children<'_, '_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let id = self.next;
        if id == NONE {
            return None;
        }
        self.next = self.doc.nodes[id as usize].next;
        Some(id)
    }
}

struct Open<'a> {
    raw: &'a [u8], // 接頭辞つきの名前
    node: u32,     // NONE なら捨てている要素
    last_child: u32,
}

fn text(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("")
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let rest = bytes.get(from..)?;
    rest.windows(needle.len()).position(|window| window == needle).map(|at| from + at)
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// 文字参照と実体参照を戻す
fn decode<'a>(raw: &'a [u8], entities: &[(&'a [u8], &'a [u8])]) -> Cow<'a, str> {
    if !raw.contains(&b'&') {
        return Cow::Borrowed(text(raw));
    }
    let mut out = String::new();
    let mut pos = 0;
    while pos < raw.len() {
        let amp = raw[pos..].iter().position(|&byte| byte == b'&').map_or(raw.len(), |at| pos + at);
        out.push_str(text(&raw[pos..amp]));
        if amp >= raw.len() {
            break;
        }
        // 名前は 32 バイトまで
        let end = raw[amp + 1..].iter().take(33).position(|&byte| byte == b';').map(|at| amp + 1 + at);
        let Some(end) = end else {
            out.push('&');
            pos = amp + 1;
            continue;
        };
        let name = &raw[amp + 1..end];
        match name {
            b"amp" => out.push('&'),
            b"lt" => out.push('<'),
            b"gt" => out.push('>'),
            b"quot" => out.push('"'),
            b"apos" => out.push('\''),
            [b'#', digits @ ..] => {
                let (digits, radix) = match digits {
                    [b'x' | b'X', hex @ ..] => (hex, 16),
                    _ => (digits, 10),
                };
                let code = u32::from_str_radix(text(digits), radix).ok().and_then(char::from_u32);
                out.push(code.unwrap_or('\u{FFFD}'));
            }
            _ => match entities.iter().find(|(key, _)| *key == name) {
                Some((_, value)) => out.push_str(text(value)), // 入れ子の参照は展開しない
                None => out.push_str(text(&raw[amp..=end])),
            },
        }
        pos = end + 1;
    }
    Cow::Owned(out)
}

pub fn parse(bytes: &[u8]) -> Doc<'_> {
    let mut parser = Parser {
        doc: Doc::default(),
        entities: Vec::new(),
        open: Vec::new(),
        dropped: 0,
        last_root: NONE,
        expanded: 0,
    };
    parser.run(bytes, 0);
    parser.doc
}

struct Parser<'a> {
    doc: Doc<'a>,
    entities: Vec<(&'a [u8], &'a [u8])>,
    open: Vec<Open<'a>>,
    dropped: usize, // MAX_OPEN を超えて開いている要素の数
    last_root: u32,
    expanded: usize, // 要素を含む実体を展開した量
}

impl<'a> Parser<'a> {
    /// 要素を含む実体（`<!ENTITY 名前 "<path .../>">`）を、その場に書いてあるものとして読む
    fn expand(&mut self, text: &'a [u8], depth: u32) {
        let mut pos = 0;
        while let Some(amp) = text[pos..].iter().position(|&byte| byte == b'&').map(|at| pos + at) {
            let Some(end) = text[amp..].iter().position(|&byte| byte == b';').map(|at| amp + at) else { break };
            let name = &text[amp + 1..end];
            if let Some(&(_, value)) = self.entities.iter().find(|(key, _)| *key == name)
                && value.contains(&b'<')
                && self.expanded + value.len() <= MAX_EXPANDED
            {
                self.expanded += value.len();
                self.run(value, depth + 1);
            }
            pos = end + 1;
        }
    }

    /// text と tspan の中の文字。`#text` という名前の要素にする（文字は同じ名前の属性）
    fn letters(&mut self, value: Cow<'a, str>) {
        let Some(top) = self.open.last_mut().filter(|top| self.dropped == 0 && top.node != NONE) else { return };
        if !matches!(self.doc.nodes[top.node as usize].name, "text" | "tspan" | "textPath") || self.doc.nodes.len() >= MAX_NODES {
            return;
        }
        let id = self.doc.nodes.len() as u32;
        let start = self.doc.attrs.len() as u32;
        self.doc.attrs.push(Attr { name: "#text", value });
        self.doc.nodes.push(Node { name: "#text", parent: top.node, first_child: NONE, next: NONE, attrs: (start, start + 1) });
        match core::mem::replace(&mut top.last_child, id) {
            NONE => self.doc.nodes[top.node as usize].first_child = id,
            last => self.doc.nodes[last as usize].next = id,
        }
    }

    fn run(&mut self, bytes: &'a [u8], depth: u32) {
        let mut pos = 0;

        while pos < bytes.len() {
            let lt = bytes[pos..].iter().position(|&byte| byte == b'<').map_or(bytes.len(), |at| pos + at);
            let in_style = self.dropped == 0
                && self
                    .open
                    .last()
                    .is_some_and(|top| top.node != NONE && self.doc.nodes[top.node as usize].name == "style");
            if in_style && lt > pos && self.doc.css.len() < MAX_CSS {
                self.doc.css.push_str(&decode(&bytes[pos..lt], &self.entities));
            } else if lt > pos && depth < MAX_ENTITY_DEPTH && !self.entities.is_empty() && bytes[pos..lt].contains(&b'&') {
                self.expand(&bytes[pos..lt], depth);
            }
            if !in_style && lt > pos {
                let value = decode(&bytes[pos..lt], &self.entities);
                self.letters(value);
            }
            if lt >= bytes.len() {
                break;
            }
            let rest = &bytes[lt..];
            if rest.starts_with(b"<!--") {
                pos = find(bytes, lt + 4, b"-->").map_or(bytes.len(), |at| at + 3);
            } else if rest.starts_with(b"<![CDATA[") {
                let end = find(bytes, lt + 9, b"]]>").unwrap_or(bytes.len());
                if in_style && self.doc.css.len() < MAX_CSS {
                    self.doc.css.push_str(text(&bytes[lt + 9..end]));
                } else {
                    self.letters(Cow::Borrowed(text(&bytes[lt + 9..end])));
                }
                pos = (end + 3).min(bytes.len());
            } else if rest.starts_with(b"<?") {
                pos = find(bytes, lt + 2, b"?>").map_or(bytes.len(), |at| at + 2);
            } else if rest.starts_with(b"<!") {
                pos = doctype(bytes, lt + 2, &mut self.entities);
            } else if rest.starts_with(b"</") {
                let end = bytes[lt..].iter().position(|&byte| byte == b'>').map_or(bytes.len(), |at| lt + at);
                let name = &bytes[lt + 2..end];
                let name = &name[..name.iter().position(|&byte| is_space(byte)).unwrap_or(name.len())];
                if self.dropped > 0 {
                    self.dropped -= 1;
                } else if let Some(at) = self.open.iter().rposition(|item| item.raw == name) {
                    self.open.truncate(at); // 閉じ忘れた子もまとめて閉じる
                }
                pos = (end + 1).min(bytes.len());
            } else {
                // 開始タグ
                let mut at = lt + 1;
                let start = at;
                while at < bytes.len() && !is_space(bytes[at]) && bytes[at] != b'>' && bytes[at] != b'/' {
                    at += 1;
                }
                let raw = &bytes[start..at];
                let keep = self.dropped == 0
                    && self.open.len() < MAX_OPEN
                    && self.open.last().is_none_or(|top| top.node != NONE)
                    && self.doc.nodes.len() < MAX_NODES;
                let attrs_start = self.doc.attrs.len() as u32;
                let mut self_closing = false;
                loop {
                    while at < bytes.len() && is_space(bytes[at]) {
                        at += 1;
                    }
                    if at >= bytes.len() {
                        break;
                    }
                    if bytes[at] == b'>' {
                        at += 1;
                        break;
                    }
                    if bytes[at] == b'/' {
                        self_closing = true;
                        at += 1;
                        continue;
                    }
                    self_closing = false;
                    let name_start = at;
                    while at < bytes.len() && !is_space(bytes[at]) && !matches!(bytes[at], b'=' | b'>' | b'/') {
                        at += 1;
                    }
                    let name = &bytes[name_start..at];
                    while at < bytes.len() && is_space(bytes[at]) {
                        at += 1;
                    }
                    let mut value: &[u8] = b"";
                    if at < bytes.len() && bytes[at] == b'=' {
                        at += 1;
                        while at < bytes.len() && is_space(bytes[at]) {
                            at += 1;
                        }
                        if at < bytes.len() && (bytes[at] == b'"' || bytes[at] == b'\'') {
                            let quote = bytes[at];
                            let end = bytes[at + 1..]
                                .iter()
                                .position(|&byte| byte == quote)
                                .map_or(bytes.len(), |n| at + 1 + n);
                            value = &bytes[at + 1..end];
                            at = (end + 1).min(bytes.len());
                        } else {
                            let value_start = at;
                            while at < bytes.len() && !is_space(bytes[at]) && bytes[at] != b'>' {
                                at += 1;
                            }
                            value = &bytes[value_start..at];
                        }
                    }
                    if keep && !name.is_empty() && self.doc.attrs.len() < MAX_ATTRS {
                        self.doc.attrs.push(Attr { name: text(name), value: decode(value, &self.entities) });
                    }
                }
                pos = at;

                if raw.is_empty() {
                    continue;
                }
                if !keep {
                    if self.doc.nodes.len() >= MAX_NODES || self.open.len() >= MAX_OPEN {
                        self.doc.truncated = true;
                    }
                    if !self_closing {
                        if self.open.len() < MAX_OPEN {
                            self.open.push(Open { raw, node: NONE, last_child: NONE });
                        } else {
                            self.dropped += 1;
                        }
                    }
                    continue;
                }
                // 接頭辞のない名前と svg: を SVG の要素として扱う
                let name = match raw.iter().position(|&byte| byte == b':') {
                    None => text(raw),
                    Some(colon) if &raw[..colon] == b"svg" => text(&raw[colon + 1..]),
                    Some(_) => "",
                };
                let id = self.doc.nodes.len() as u32;
                let parent = self.open.last().map_or(NONE, |top| top.node);
                self.doc.nodes.push(Node {
                    name,
                    parent,
                    first_child: NONE,
                    next: NONE,
                    attrs: (attrs_start, self.doc.attrs.len() as u32),
                });
                let last = match self.open.last_mut() {
                    Some(top) => core::mem::replace(&mut top.last_child, id),
                    None => core::mem::replace(&mut self.last_root, id),
                };
                if last != NONE {
                    self.doc.nodes[last as usize].next = id;
                } else if parent != NONE {
                    self.doc.nodes[parent as usize].first_child = id;
                }
                if !self_closing {
                    self.open.push(Open { raw, node: id, last_child: NONE });
                }
            }
        }
    }
}

/// `<!` の続き（DOCTYPE など）を読み飛ばす。中の `<!ENTITY 名前 "値">` は覚える。次に読む位置を返す
fn doctype<'a>(bytes: &'a [u8], mut pos: usize, entities: &mut Vec<(&'a [u8], &'a [u8])>) -> usize {
    let mut depth = 0usize; // [ ] の中
    while pos < bytes.len() {
        match bytes[pos] {
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            b'>' if depth == 0 => return pos + 1,
            quote @ (b'"' | b'\'') => {
                pos = bytes[pos + 1..].iter().position(|&byte| byte == quote).map_or(bytes.len(), |at| pos + 1 + at);
            }
            b'<' if bytes[pos..].starts_with(b"<!--") => {
                pos = find(bytes, pos + 4, b"-->").map_or(bytes.len(), |at| at + 2);
            }
            b'<' if bytes[pos..].starts_with(b"<!ENTITY") => {
                let mut at = pos + 8;
                while at < bytes.len() && is_space(bytes[at]) {
                    at += 1;
                }
                let name_start = at;
                while at < bytes.len() && !is_space(bytes[at]) && bytes[at] != b'>' {
                    at += 1;
                }
                let name = &bytes[name_start..at];
                while at < bytes.len() && is_space(bytes[at]) {
                    at += 1;
                }
                if at < bytes.len() && (bytes[at] == b'"' || bytes[at] == b'\'') {
                    let quote = bytes[at];
                    let end =
                        bytes[at + 1..].iter().position(|&byte| byte == quote).map_or(bytes.len(), |n| at + 1 + n);
                    if entities.len() < MAX_ENTITIES && !name.is_empty() && end < bytes.len() {
                        entities.push((name, &bytes[at + 1..end]));
                    }
                    pos = end;
                } else {
                    pos = at;
                    continue;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    bytes.len()
}
