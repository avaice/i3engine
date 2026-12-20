// html5lib-tests の木の書き方に直列化する（テスト用）

use alloc::string::String;
use alloc::vec::Vec;

use crate::dom::{AttrNamespace, Document, Namespace, NodeId, NodeKind};

impl Document {
    /// html5lib-tests の `#document` と同じ形式の文字列にする
    pub fn dump(&self) -> String {
        let mut out = String::new();
        let mut stack: Vec<(NodeId, usize)> = Vec::new();
        let push_children = |stack: &mut Vec<(NodeId, usize)>, n: NodeId, depth: usize| {
            let mut c = self.last_child(n);
            while let Some(id) = c {
                stack.push((id, depth));
                c = self.prev_sibling(id);
            }
        };
        push_children(&mut stack, self.root(), 0);
        let mut names: Vec<(String, &str)> = Vec::new();
        while let Some((n, depth)) = stack.pop() {
            out.push_str("| ");
            for _ in 0..depth {
                out.push_str("  ");
            }
            match self.kind(n) {
                NodeKind::Doctype => {
                    let d = self.doctype(n).unwrap();
                    out.push_str("<!DOCTYPE ");
                    out.push_str(d.name);
                    if !d.public_id.is_empty() || !d.system_id.is_empty() {
                        out.push_str(" \"");
                        out.push_str(d.public_id);
                        out.push_str("\" \"");
                        out.push_str(d.system_id);
                        out.push('"');
                    }
                    out.push('>');
                }
                NodeKind::Element => {
                    out.push('<');
                    match self.namespace(n) {
                        Namespace::Html => {}
                        Namespace::Svg => out.push_str("svg "),
                        Namespace::MathMl => out.push_str("math "),                        Namespace::Other => out.push_str("other "),
                    }
                    out.push_str(self.atoms().name(self.tag(n)));
                    out.push('>');
                    names.clear();
                    for a in self.attrs(n) {
                        let name = self.atoms().name(a.name);
                        // 名前空間つきの属性は「接頭辞 名前」と書く
                        let shown = match a.ns {
                            AttrNamespace::None => String::from(name),
                            AttrNamespace::XLink => name.replacen("xlink:", "xlink ", 1),
                            AttrNamespace::Xml => name.replacen("xml:", "xml ", 1),
                            AttrNamespace::Xmlns if name == "xmlns" => String::from("xmlns xmlns"),
                            AttrNamespace::Xmlns => name.replacen("xmlns:", "xmlns ", 1),
                            AttrNamespace::Other => match self.attr_parts(a) {
                                (_, Some(p), l) => alloc::format!("{} {}", p, l),
                                (_, None, l) => String::from(l),
                            },
                        };
                        names.push((shown, self.attr_value(a)));
                    }
                    names.sort();
                    for (name, value) in &names {
                        out.push_str("\n| ");
                        for _ in 0..depth + 1 {
                            out.push_str("  ");
                        }
                        out.push_str(name);
                        out.push_str("=\"");
                        out.push_str(value);
                        out.push('"');
                    }
                    push_children(&mut stack, n, depth + 1);
                    if let Some(content) = self.template_content(n) {
                        stack.push((content, depth + 1));
                    }
                }
                NodeKind::Text => {
                    out.push('"');
                    out.push_str(self.text(n));
                    out.push('"');
                }
                NodeKind::Comment => {
                    out.push_str("<!-- ");
                    out.push_str(self.text(n));
                    out.push_str(" -->");
                }
                NodeKind::ProcessingInstruction => {
                    out.push_str("<?");
                    out.push_str(self.pi_target(n));
                    out.push(' ');
                    out.push_str(self.text(n));
                    out.push_str("?>");
                }
                NodeKind::TemplateContent | NodeKind::DocumentFragment => {
                    out.push_str("content");
                    push_children(&mut stack, n, depth + 1);
                }
                NodeKind::Document => {}
            }
            out.push('\n');
        }
        out
    }
}
