// セレクタの問い合わせ（querySelector / matches / closest 用）

use alloc::vec::Vec;

use super::selector::{Info, Lazy, MatchCache, Matcher, NO_LIST, Namespaces, SelParser, Selectors};
use super::syntax::Texts;
use super::token::Tokens;
use crate::dom::{Document, NONE, NodeId, NodeKind};

/// 解析済みのセレクタ。文書のアトムで作ってあるので、解析した文書にだけ使える（同じ文書なら何度でも使える）
pub struct SelectorList {
    sels: Selectors,
    texts: Texts,
    list: u32,
}

/// セレクタを解析する。解釈できなければ Err（SyntaxError にする）。
/// 擬似要素のセレクタ（`::before` など）は解析できるが、何にも当てはまらない
pub fn parse_selector(doc: &mut Document, text: &str) -> Result<SelectorList, ()> {
    let mut tk = Tokens::new();
    tk.tokenize(text);
    let mut sels = Selectors::new();
    let mut texts = Texts::new();
    let ns = Namespaces::default();
    let list = SelParser { src: text, tk: &tk, atoms: &mut doc.atoms, arena: &mut sels, texts: &mut texts, ns: &ns, split: None, scoped: NO_LIST, saw_scope: false, saw_amp: false }
        .list(0, tk.toks.len(), NO_LIST, None, false, 0)
        .ok_or(())?;
    Ok(SelectorList { sels, texts, list })
}

impl SelectorList {
    // 照合の道具を作って f に渡す
    fn with<R>(&self, doc: &Document, many: bool, f: impl FnOnce(&mut Matcher<'_>) -> R) -> R {
        let lazy = Lazy::new(doc, many);
        let mut cache = MatchCache::new();
        let mut m = Matcher::new(doc, Info::Lazy(&lazy), &self.sels, &self.texts, &[], lazy.root(), &mut cache);
        m.identity = true;
        f(&mut m)
    }

    /// 要素が当てはまるか。`scope` は `:scope` が指す要素（なければ文書の根の要素）
    pub fn matches(&self, doc: &Document, el: NodeId, scope: Option<NodeId>) -> bool {
        if !doc.is_alive(el) || doc.kind(el) != NodeKind::Element {
            return false;
        }
        let scope = scope.map_or(NONE, |s| s.0);
        self.with(doc, false, |m| {
            m.subject = el.0;
            m.matches_list(self.list, el.0, scope)
        })
    }

    /// `el` 自身か祖先で、最初に当てはまる要素（closest。`:scope` は `el`）
    pub fn closest(&self, doc: &Document, el: NodeId) -> Option<NodeId> {
        if !doc.is_alive(el) {
            return None;
        }
        self.with(doc, false, |m| {
            let mut n = Some(el);
            while let Some(x) = n {
                if doc.kind(x) != NodeKind::Element {
                    break;
                }
                m.subject = x.0;
                if m.matches_list(self.list, x.0, el.0) {
                    return Some(x);
                }
                n = doc.parent(x);
            }
            None
        })
    }

    /// `root` の子孫で、最初に当てはまる要素（文書順。`root` 自身は含まない。`:scope` は `root`）
    pub fn query_first(&self, doc: &Document, root: NodeId) -> Option<NodeId> {
        let mut out = None;
        self.walk(doc, root, |n| {
            out = Some(n);
            false
        });
        out
    }

    /// `root` の子孫で当てはまる要素をすべて、文書順に `out` に足す
    pub fn query_all(&self, doc: &Document, root: NodeId, out: &mut Vec<NodeId>) {
        self.walk(doc, root, |n| {
            out.push(n);
            true
        });
    }

    // 当てはまる要素ごとに f を呼ぶ。f が false を返したら止める
    fn walk(&self, doc: &Document, root: NodeId, mut f: impl FnMut(NodeId) -> bool) {
        if !doc.is_alive(root) {
            return;
        }
        let scope = if doc.kind(root) == NodeKind::Element { root.0 } else { NONE };
        self.with(doc, true, |m| {
            for n in doc.descendants(root) {
                if doc.kind(n) != NodeKind::Element {
                    continue;
                }
                m.subject = n.0;
                if m.matches_list(self.list, n.0, scope) && !f(n) {
                    return;
                }
            }
        });
    }
}
