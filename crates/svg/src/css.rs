//! `<style>` の簡単な規則。セレクタは型・クラス・ID と、その並び（子孫と子）だけ

use alloc::string::String;
use alloc::vec::Vec;

use crate::xml::{Doc, NONE};

const MAX_RULES: usize = 4096;

struct Rule<'d> {
    parts: (u32, u32), // Sheet::parts の範囲。右端が要素そのもの
    specificity: u32,
    body: &'d str,
}

struct Part<'d> {
    compound: &'d str, // "rect.a#b" のような、空白を含まないひとかたまり
    child: bool,       // 左隣との関係が >（親）。false は子孫
}

#[derive(Default)]
pub struct Sheet<'d> {
    rules: Vec<Rule<'d>>,
    parts: Vec<Part<'d>>,
    pub unsupported: u32, // 読めなかったセレクタと @ 規則の数
}

/// コメントを取り除く
pub fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// 対応する } の位置。text は { の次から
fn block_end(text: &str) -> usize {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' if depth == 0 => return at,
            b'}' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

impl<'d> Sheet<'d> {
    pub fn parse(css: &'d str) -> Sheet<'d> {
        let mut sheet = Sheet::default();
        let mut rest = css;
        loop {
            rest = rest.trim_start();
            // HTML の名残の <!-- と --> は無視する
            if let Some(next) = rest.strip_prefix("<!--").or_else(|| rest.strip_prefix("-->")) {
                rest = next;
                continue;
            }
            let Some(open) = rest.find('{') else { break };
            let prelude = rest[..open].trim();
            if prelude.starts_with('@') {
                sheet.unsupported += 1;
                // @import のように ; で終わるものと、ブロックを持つもの
                match rest[..open].find(';') {
                    Some(semicolon) => rest = &rest[semicolon + 1..],
                    None => {
                        let end = block_end(&rest[open + 1..]);
                        rest = rest.get(open + 1 + end + 1..).unwrap_or("");
                    }
                }
                continue;
            }
            let end = block_end(&rest[open + 1..]);
            let body = &rest[open + 1..open + 1 + end];
            rest = rest.get(open + 1 + end + 1..).unwrap_or("");
            for selector in prelude.split(',') {
                if sheet.rules.len() >= MAX_RULES {
                    return sheet;
                }
                if !sheet.add(selector, body) {
                    sheet.unsupported += 1;
                }
            }
        }
        sheet
    }

    fn add(&mut self, selector: &'d str, body: &'d str) -> bool {
        let start = self.parts.len();
        let mut specificity = 0u32;
        let mut pending_child = false;
        // > の前後に空白がなくても分かれるように、> を独立した語として読む
        let mut rest = selector.trim();
        if rest.is_empty() {
            return false;
        }
        while !rest.is_empty() {
            rest = rest.trim_start();
            if let Some(next) = rest.strip_prefix('>') {
                if pending_child || self.parts.len() == start {
                    self.parts.truncate(start);
                    return false;
                }
                pending_child = true;
                rest = next;
                continue;
            }
            let end = rest.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(rest.len());
            let compound = &rest[..end];
            rest = &rest[end..];
            if compound.is_empty() {
                continue;
            }
            // 知らない書き方（擬似クラス、属性、+ や ~）が入っていたら、この規則は使わない
            let known = |byte: u8| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'#' | b'*') || byte >= 0x80
            };
            if !compound.bytes().all(known) {
                self.parts.truncate(start);
                return false;
            }
            let (ids, classes) = (compound.matches('#').count() as u32, compound.matches('.').count() as u32);
            let tag = !compound.starts_with(['.', '#', '*']);
            specificity += (ids.min(255) << 16) + (classes.min(255) << 8) + tag as u32;
            self.parts.push(Part { compound, child: pending_child });
            pending_child = false;
        }
        if pending_child || self.parts.len() == start {
            self.parts.truncate(start);
            return false;
        }
        self.rules.push(Rule { parts: (start as u32, self.parts.len() as u32), specificity, body });
        true
    }

    /// node に当たる規則の宣言を、弱い順に out へ入れる
    pub fn matching(&self, doc: &Doc, node: u32, out: &mut Vec<&'d str>) {
        out.clear();
        if self.rules.is_empty() {
            return;
        }
        let mut hits: Vec<(u32, u32)> = Vec::new(); // 詳細度、順番
        for (index, rule) in self.rules.iter().enumerate() {
            let parts = &self.parts[rule.parts.0 as usize..rule.parts.1 as usize];
            if self.matches(doc, node, parts) {
                hits.push((rule.specificity, index as u32));
            }
        }
        hits.sort_unstable();
        out.extend(hits.iter().map(|&(_, index)| self.rules[index as usize].body));
    }

    fn matches(&self, doc: &Doc, node: u32, parts: &[Part]) -> bool {
        let Some((last, mut rest)) = parts.split_last() else { return false };
        if !compound_matches(doc, node, last.compound) {
            return false;
        }
        let mut current = node;
        let mut child = last.child;
        while let Some((part, before)) = rest.split_last() {
            // 子孫は、当たる先祖が見つかるまでさかのぼる（後戻りはしない）
            loop {
                current = doc.nodes[current as usize].parent;
                if current == NONE {
                    return false;
                }
                if compound_matches(doc, current, part.compound) {
                    break;
                }
                if child {
                    return false;
                }
            }
            child = part.child;
            rest = before;
        }
        true
    }
}

fn compound_matches(doc: &Doc, node: u32, compound: &str) -> bool {
    let end = compound.find(['.', '#']).unwrap_or(compound.len());
    let tag = &compound[..end];
    if !tag.is_empty() && tag != "*" && tag != doc.nodes[node as usize].name {
        return false;
    }
    let mut rest = &compound[end..];
    while !rest.is_empty() {
        let end = rest[1..].find(['.', '#']).map_or(rest.len(), |at| at + 1);
        let name = &rest[1..end];
        let hit = if rest.starts_with('#') {
            doc.attr(node, "id") == Some(name)
        } else {
            doc.attr(node, "class").is_some_and(|classes| classes.split_ascii_whitespace().any(|class| class == name))
        };
        if !hit {
            return false;
        }
        rest = &rest[end..];
    }
    true
}

/// `名前: 値; ...` を分ける。値の中の ( ) と引用符の中の ; では切らない。返すのは名前、値、!important か
pub fn declarations(body: &str) -> impl Iterator<Item = (&str, &str, bool)> {
    let mut rest = body;
    core::iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            let (mut depth, mut quote) = (0usize, 0u8);
            let mut end = rest.len();
            for (at, byte) in rest.bytes().enumerate() {
                match byte {
                    _ if quote != 0 => {
                        if byte == quote {
                            quote = 0;
                        }
                    }
                    b'"' | b'\'' => quote = byte,
                    b'(' => depth += 1,
                    b')' => depth = depth.saturating_sub(1),
                    b';' if depth == 0 => {
                        end = at;
                        break;
                    }
                    _ => {}
                }
            }
            let declaration = &rest[..end];
            rest = rest.get(end + 1..).unwrap_or("");
            let Some((name, value)) = declaration.split_once(':') else { continue };
            let value = value.trim();
            let (value, important) = match value.rfind('!') {
                Some(at) if value[at + 1..].trim().eq_ignore_ascii_case("important") => (value[..at].trim_end(), true),
                _ => (value, false),
            };
            return Some((name.trim(), value, important));
        }
    })
}
