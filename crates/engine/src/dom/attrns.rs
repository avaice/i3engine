// 名前空間つきの属性。名前空間なしの属性は今まで通り `Atom` で探す（dom.rs / mutate.rs）。
// 名前空間つきは (URI, 接頭辞) を `attr_exts` に 1 組ずつ持ち、`Attr::ext` が指す

use alloc::string::String;

use super::*;

pub const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
pub const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

impl Document {
    /// 属性の (名前空間の URI, 接頭辞, 局所名)
    pub fn attr_parts<'a>(&'a self, a: &Attr) -> (Option<&'a str>, Option<&'a str>, &'a str) {
        let name = self.atoms.name(a.name);
        let split = |name: &'a str| match name.split_once(':') {
            Some((p, l)) => (Some(p), l),
            None => (None, name),
        };
        match a.ns {
            AttrNamespace::None => (None, None, name),
            AttrNamespace::XLink => {
                let (p, l) = split(name);
                (Some(XLINK_NS), p, l)
            }
            AttrNamespace::Xml => {
                let (p, l) = split(name);
                (Some(XML_NS), p, l)
            }
            AttrNamespace::Xmlns => {
                let (p, l) = split(name);
                (Some(XMLNS_NS), p, l)
            }
            AttrNamespace::Other => {
                let (uri, prefix) = self.attr_exts.get(a.ext as usize).copied().unwrap_or((Atom::EMPTY, Atom::EMPTY));
                let nz = |x: Atom| Some(self.atoms.name(x)).filter(|s| !s.is_empty());
                (nz(uri), nz(prefix), name)
            }
        }
    }

    /// 属性の名前（接頭辞つき）
    pub fn attr_qualified(&self, a: &Attr) -> String {
        match self.attr_parts(a) {
            (_, Some(p), l) => alloc::format!("{}:{}", p, l),
            (_, None, l) => String::from(l),
        }
    }

    /// 書き出すときの名前の (接頭辞, 局所名)。決まった名前空間の接頭辞は、付け方によらず xlink・xml・xmlns にする
    pub fn attr_serialized<'a>(&'a self, a: &Attr) -> (&'a str, &'a str) {
        match self.attr_parts(a) {
            (Some(XLINK_NS), _, local) => ("xlink", local),
            (Some(XML_NS), _, local) => ("xml", local),
            (Some(XMLNS_NS), _, "xmlns") => ("", "xmlns"),
            (Some(XMLNS_NS), _, local) => ("xmlns", local),
            (_, prefix, local) => (prefix.unwrap_or(""), local),
        }
    }

    /// 名前空間 `uri`・局所名 `local` の属性の位置（`attrs()` の中の番号）
    pub fn find_attr_ns(&self, node: NodeId, uri: Option<&str>, local: &str) -> Option<usize> {
        self.attrs_of(node.0).iter().position(|a| {
            let (u, _, l) = self.attr_parts(a);
            u == uri && l == local
        })
    }

    /// 名前空間つきの属性を設定する（あれば値だけ変える。接頭辞はそのまま）。`uri` が None なら名前空間なし
    pub fn set_attr_ns(&mut self, node: NodeId, uri: Option<&str>, prefix: Option<&str>, local: &str, value: &str) {
        if !self.is_alive(node) || self.kind_of(node.0) != NodeKind::Element {
            return;
        }
        let atom = self.atoms.intern(local.as_bytes());
        let Some(uri) = uri else {
            return self.set_attr(node, atom, value);
        };
        if let Some(i) = self.find_attr_ns(node, Some(uri), local) {
            let start = self.nodes[node.index()].b as usize;
            let old = self.attrs[start + i].len as usize;
            if self.slice(self.attrs[start + i].start, self.attrs[start + i].len) == value {
                return;
            }
            let (s, l) = self.push_str(value);
            self.attrs[start + i].start = s;
            self.attrs[start + i].len = l;
            self.text_garbage += old;
            self.after_attr(node, atom);
            return;
        }
        let u = self.atoms.intern(uri.as_bytes());
        let p = self.atoms.intern(prefix.unwrap_or("").as_bytes());
        let ext = match self.attr_exts.iter().position(|&e| e == (u, p)) {
            Some(i) => i,
            None => {
                self.attr_exts.push((u, p));
                self.attr_exts.len() - 1
            }
        };
        let n = node.index();
        let (start, count) = (self.nodes[n].b as usize, (self.nodes[n].meta >> COUNT_SHIFT) as usize);
        if count >= MAX_ATTRS || ext > u16::MAX as usize {
            return;
        }
        let (s, l) = self.push_str(value);
        let attr = Attr { name: atom, ns: AttrNamespace::Other, ext: ext as u16, start: s, len: l };
        if start + count != self.attrs.len() {
            let new_start = self.attrs.len();
            self.attrs.extend_from_within(start..start + count);
            self.nodes[n].b = new_start as u32;
            self.attr_garbage += count;
        }
        self.attrs.push(attr);
        self.nodes[n].meta = (self.nodes[n].meta & 0xFF) | ((count + 1) as u32) << COUNT_SHIFT;
        self.after_attr(node, atom);
    }

    /// 名前空間つきの属性を消す。消したか
    pub fn remove_attr_ns(&mut self, node: NodeId, uri: Option<&str>, local: &str) -> bool {
        if !self.is_alive(node) || self.kind_of(node.0) != NodeKind::Element {
            return false;
        }
        let Some(uri) = uri else {
            return match self.atoms.get(local) {
                Some(a) => self.remove_attr(node, a),
                None => false,
            };
        };
        let Some(i) = self.find_attr_ns(node, Some(uri), local) else { return false };
        let n = node.index();
        let (start, count) = (self.nodes[n].b as usize, (self.nodes[n].meta >> COUNT_SHIFT) as usize);
        let i = start + i;
        let name = self.attrs[i].name;
        self.text_garbage += self.attrs[i].len as usize;
        if start + count == self.attrs.len() {
            self.attrs.remove(i);
        } else {
            self.attrs.copy_within(i + 1..start + count, i);
            self.attr_garbage += 1;
        }
        self.nodes[n].meta = (self.nodes[n].meta & 0xFF) | ((count - 1) as u32) << COUNT_SHIFT;
        if count == 1 {
            self.nodes[n].b = 0; // 空になった位置は、ほかの属性が減ると並びの外を指す
        }
        self.after_attr(node, name);
        true
    }
}
