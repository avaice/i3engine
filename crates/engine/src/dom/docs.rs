// 複数の文書。根（番号 0）のほかの文書ノードも同じ配列に置く。
// どの文書のノードか（`owners`）は、根の文書でないノードだけを覚える疎な表。文書が 1 つだけのページでは空で、何も払わない

use alloc::string::String;
use alloc::vec::Vec;

use super::*;

/// 文書ごとの情報（根の文書は持たない。根の文書の値は埋め込む側が知っている）
#[derive(Clone, Debug)]
pub struct DocInfo {
    /// XML 文書か（HTML 文書でない）
    pub xml: bool,
    pub content_type: String,
    pub url: String,
    pub charset: String,
    pub quirks: QuirksMode,
    /// 閲覧コンテキスト（window）との結びつき。0 は無し（iframe などで使う予定の場所）
    pub context: u32,
    /// `new Document()` で作った（HTMLDocument でも XMLDocument でもなく Document そのもの）
    pub plain: bool,
}

impl DocInfo {
    pub fn html() -> DocInfo {
        DocInfo {
            xml: false,
            content_type: String::from("text/html"),
            url: String::from("about:blank"),
            charset: String::from("UTF-8"),
            quirks: QuirksMode::NoQuirks,
            context: 0,
            plain: false,
        }
    }
}

impl Document {
    /// 文書のノードを作る（根とは別の木で、描画も走査もされない）
    pub fn create_document(&mut self, info: DocInfo) -> NodeId {
        let n = self.alloc(NodeKind::Document, 0, 0, 0);
        self.docs.insert(n, info);
        NodeId(n)
    }

    /// 根でない文書の情報
    pub fn doc_info(&self, n: NodeId) -> Option<&DocInfo> {
        if self.docs.is_empty() { None } else { self.docs.get(&n.0) }
    }

    pub fn doc_info_mut(&mut self, n: NodeId) -> Option<&mut DocInfo> {
        self.docs.get_mut(&n.0)
    }

    /// 根以外の文書があるか（なければ、どのノードも根の文書のもの）
    pub fn has_extra_docs(&self) -> bool {
        !self.docs.is_empty()
    }

    /// ノードの文書（文書ノードは自分自身）
    #[inline]
    pub fn owner(&self, n: NodeId) -> NodeId {
        if self.docs.is_empty() {
            return NodeId(ROOT);
        }
        self.owner_slow(n.0)
    }

    // n の文書でスクリプトが動くか（JS が作った文書では動かない）
    pub(crate) fn scripts(&self, n: u32) -> bool {
        self.scripting && self.owner(NodeId(n)).0 == ROOT
    }

    fn owner_slow(&self, n: u32) -> NodeId {
        if self.nodes[n as usize].meta & KIND_MASK == NodeKind::Document as u32 {
            return NodeId(n);
        }
        NodeId(self.owners.get(&n).copied().unwrap_or(ROOT))
    }

    /// template の中身が属する文書（inert な文書）。なければ作る。bool は作ったか
    pub fn inert_doc(&mut self, doc: NodeId) -> (NodeId, bool) {
        if let Some(&i) = self.inerts.get(&doc.0)
            && self.is_alive(NodeId(i))
            && self.docs.contains_key(&i)
        {
            return (NodeId(i), false);
        }
        let mut info = self.docs.get(&doc.0).cloned().unwrap_or_else(DocInfo::html);
        info.url = String::from("about:blank");
        info.context = 0;
        info.plain = false;
        info.quirks = QuirksMode::NoQuirks;
        let n = self.create_document(info);
        self.inerts.insert(doc.0, n.0);
        self.inerts.insert(n.0, n.0);
        (n, true)
    }

    /// ノードの文書を `doc` にする（部分木の全部。template の中身は、その文書の inert な文書に、shadow root も）。
    /// 変わらないものは触らず、表が空のまま `doc` が根なら何もしない
    pub fn adopt(&mut self, node: NodeId, doc: NodeId) {
        if doc.0 == ROOT && self.owners.is_empty() {
            return;
        }
        let mut stack: Vec<(u32, u32)> = alloc::vec![(node.0, doc.0)];
        while let Some((n, d)) = stack.pop() {
            if self.nodes[n as usize].meta & KIND_MASK != NodeKind::Document as u32 {
                if d == ROOT {
                    self.owners.remove(&n);
                } else {
                    self.owners.insert(n, d);
                }
            }
            let mut c = self.nodes[n as usize].first_child;
            while c != NONE {
                stack.push((c, d));
                c = self.nodes[c as usize].next;
            }
            let t = self.template_content_raw(n);
            if t != NONE {
                let inert = self.inert_doc(NodeId(d)).0;
                stack.push((t, inert.0));
            }
            if !self.shadows.is_empty()
                && let Some(&r) = self.shadows.get(&n)
            {
                stack.push((r, d));
            }
        }
    }

    /// `owners` に残っているノードが指す文書（まだ使われている文書を解放しないため）
    pub fn owned_docs(&self) -> impl Iterator<Item = (NodeId, NodeId)> + '_ {
        self.owners.iter().map(|(&n, &d)| (NodeId(n), NodeId(d)))
    }

    /// 解放するノードの記録を消す
    pub(super) fn forget_owner(&mut self, n: u32) {
        if self.owners.is_empty() && self.docs.is_empty() {
            return;
        }
        self.owners.remove(&n);
        self.docs.remove(&n);
        self.inerts.remove(&n);
    }

    /// `html` を HTML 文書として解析し、できた木（DOCTYPE も含む）を文書ノード `into` の子にする。
    /// 戻り値は解析した文書の互換モード
    pub fn parse_into(&mut self, into: NodeId, html: &str, declarative: bool) -> QuirksMode {
        let mut parser = crate::parser::Parser::new();
        parser.set_declarative(declarative);
        parser.feed(html.as_bytes());
        let src = parser.finish();
        self.import_children(&src, ROOT, into.0);
        let doc = self.owner(into);
        self.adopt(into, doc);
        src.quirks
    }

    pub fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        NodeId(self.new_doctype(name, public_id, system_id))
    }
}
