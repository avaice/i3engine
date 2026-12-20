// HTML のシリアライズ（innerHTML / outerHTML）

use alloc::string::String;
use alloc::vec::Vec;

use super::*;

// 終了タグを書かない要素
fn is_void(tag: Atom) -> bool {
    matches!(
        tag,
        atom::AREA
            | atom::BASE
            | atom::BASEFONT
            | atom::BGSOUND
            | atom::BR
            | atom::COL
            | atom::EMBED
            | atom::FRAME
            | atom::HR
            | atom::IMG
            | atom::INPUT
            | atom::KEYGEN
            | atom::LINK
            | atom::META
            | atom::PARAM
            | atom::SOURCE
            | atom::TRACK
            | atom::WBR
    )
}

// 中身を escape しない要素（noscript はスクリプトが動く文書のときだけで、呼ぶ側が見る）
fn is_raw(tag: Atom) -> bool {
    matches!(
        tag,
        atom::STYLE | atom::SCRIPT | atom::XMP | atom::IFRAME | atom::NOEMBED | atom::NOFRAMES | atom::PLAINTEXT
    )
}

fn escape(out: &mut String, s: &str, attribute: bool) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{A0}' => out.push_str("&nbsp;"),
            '"' if attribute => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

// shadow root の終わりに </template> を書く印
const SHADOW_CLOSE: u32 = NONE - 1;

impl Document {
    /// `outer` なら node 自身を含めて（outerHTML）、そうでなければ子だけ（innerHTML）書き出す。
    /// 文書・フラグメント・`<template>` の中身は、`outer` でも子だけ
    pub fn serialize(&self, node: NodeId, outer: bool) -> String {
        self.serialize_with(node, outer, &|_| None)
    }

    /// `serialize` に加えて、`shadow` が Some(`<template>` の属性) を返した shadow root を
    /// host の最初に `<template ...>中身</template>` として書く
    pub fn serialize_with(&self, node: NodeId, outer: bool, shadow: &dyn Fn(NodeId) -> Option<String>) -> String {
        let mut out = String::new();
        if !self.is_alive(node) {
            return out;
        }
        let kind = self.kind_of(node.0);
        // (次に書く子, 閉じる要素)
        let mut stack: Vec<(u32, u32)> = Vec::new();
        if outer && matches!(kind, NodeKind::Element | NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction | NodeKind::Doctype) {
            if let Some(frame) = self.open_node(node.0, &mut out) {
                stack.push(frame);
                self.open_shadow(node.0, &mut out, &mut stack, shadow);
            }
        } else {
            let start = if kind == NodeKind::Element && node.0 != NONE {
                self.content_or_self(node.0)
            } else {
                node.0
            };
            stack.push((self.nodes[start as usize].first_child, NONE));
            if kind == NodeKind::Element {
                self.open_shadow(node.0, &mut out, &mut stack, shadow);
            }
        }
        while let Some(top) = stack.last_mut() {
            let c = top.0;
            if c == NONE {
                let close = top.1;
                stack.pop();
                if close == SHADOW_CLOSE {
                    out.push_str("</template>");
                } else if close != NONE {
                    self.close_tag(close, &mut out);
                }
                continue;
            }
            top.0 = self.nodes[c as usize].next;
            if let Some(frame) = self.open_node(c, &mut out) {
                stack.push(frame);
                self.open_shadow(c, &mut out, &mut stack, shadow);
            }
        }
        out
    }

    fn open_shadow(&self, n: u32, out: &mut String, stack: &mut Vec<(u32, u32)>, shadow: &dyn Fn(NodeId) -> Option<String>) {
        if self.shadows.is_empty() {
            return;
        }
        let Some(&r) = self.shadows.get(&n) else { return };
        let Some(attrs) = shadow(NodeId(r)) else { return };
        out.push_str("<template");
        out.push_str(&attrs);
        out.push('>');
        stack.push((self.nodes[r as usize].first_child, SHADOW_CLOSE));
    }

    // template なら中身のノード
    fn content_or_self(&self, n: u32) -> u32 {
        let c = self.template_content_raw(n);
        if c == NONE { n } else { c }
    }

    // 1 つのノードの先頭を書く。子を書く必要があれば (最初の子, 閉じる要素) を返す
    fn open_node(&self, n: u32, out: &mut String) -> Option<(u32, u32)> {
        let node = &self.nodes[n as usize];
        match self.kind_of(n) {
            NodeKind::Element => {
                let tag = Atom(node.a & ATOM_MASK);
                let name = self.atoms.name(tag);
                out.push('<');
                out.push_str(name);
                for a in self.attrs_of(n) {
                    out.push(' ');
                    let (prefix, local) = self.attr_serialized(a);
                    if !prefix.is_empty() {
                        out.push_str(prefix);
                        out.push(':');
                    }
                    out.push_str(local);
                    out.push_str("=\"");
                    escape(out, self.attr_value(a), true);
                    out.push('"');
                }
                out.push('>');
                let html = node.a >> NS_SHIFT == 0;
                if html && is_void(tag) {
                    return None;
                }
                let first = self.nodes[self.content_or_self(n) as usize].first_child;
                Some((first, n))
            }
            NodeKind::Text => {
                let raw = node.parent != NONE
                    && self.kind_of(node.parent) == NodeKind::Element
                    && self.nodes[node.parent as usize].a >> NS_SHIFT == 0
                    && (is_raw(Atom(self.nodes[node.parent as usize].a))
                        || self.nodes[node.parent as usize].a == atom::NOSCRIPT.0 && self.scripts(node.parent));
                let s = self.slice(node.a, node.b);
                if raw {
                    out.push_str(s);
                } else {
                    escape(out, s, false);
                }
                None
            }
            NodeKind::Comment => {
                out.push_str("<!--");
                out.push_str(self.slice(node.a, node.b));
                out.push_str("-->");
                None
            }
            NodeKind::ProcessingInstruction => {
                out.push_str("<?");
                out.push_str(self.pi_target(NodeId(n)));
                out.push(' ');
                out.push_str(self.text(NodeId(n)));
                out.push('>');
                None
            }
            NodeKind::Doctype => {
                if let Some(d) = self.doctype(NodeId(n)) {
                    out.push_str("<!DOCTYPE ");
                    out.push_str(d.name);
                    out.push('>');
                }
                None
            }
            // 文書・フラグメント・テンプレートの中身は、子だけ書く
            _ => Some((node.first_child, NONE)),
        }
    }

    fn close_tag(&self, n: u32, out: &mut String) {
        out.push_str("</");
        out.push_str(self.atoms.name(Atom(self.nodes[n as usize].a & ATOM_MASK)));
        out.push('>');
    }
}
