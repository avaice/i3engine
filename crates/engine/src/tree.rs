// ツリー構築（WHATWG HTML 13.2.6）

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

use crate::atom::{Atom, Atoms};
use crate::atoms_gen::atom as a;
use crate::atoms_gen::{
    F_BLOCK, F_BLOCK_END, F_BREAKOUT, F_FORMATTING, F_HEADING, F_IMPLIED, F_IMPLIED_ALL, F_SCOPE, F_SCOPE_BUTTON,
    F_SCOPE_LIST, F_SCOPE_TABLE, F_SPECIAL, FLAGS, FOREIGN_ATTRS, STATIC_COUNT, SVG_ATTR_ADJUST, SVG_TAG_ADJUST,
};
use crate::dom::{ATOM_MASK, AttrNamespace, Document, MATHML, NONE, NodeId, NodeKind, QuirksMode, ROOT, SVG};
use crate::tokenizer::{DoctypeToken, Sink, Switch, Tag};

// 開いている要素の深さの上限。これより深い要素は、子を持たない要素として入れる。
// スコープの探索などスタックをたどる処理が、入れ子の深い入力で遅くならないようにする
const MAX_DEPTH: usize = 512;
// アクティブな書式要素のリストの長さの上限。超えたら古いものから捨てる
const MAX_AFE: usize = 256;
const MAX_PENDING: usize = 1 << 30;
// 書式要素の作り直しは、ここまでは無条件で認める
const FREE_CLONES: usize = 1 << 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

#[derive(Clone, Copy)]
enum Tok<'a> {
    Start(Tag<'a>),
    End(Atom),
    /// 文字の並び。2 つ目は、すべて空白かどうか
    Chars(&'a str, bool),
    Nul,
    Comment(&'a str),
    Pi(&'a str, &'a str),
    Doctype(DoctypeToken<'a>),
    Eof,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Done,
    /// 同じトークンを、いまの挿入モードでもう一度処理する
    Reprocess,
}
use Step::{Done, Reprocess};

// 開いている要素。タグは「アトム | 名前空間 << 30」
#[derive(Clone, Copy)]
struct Open {
    node: u32,
    tag: u32,
}

// アクティブな書式要素。node が NONE ならマーカー
#[derive(Clone, Copy)]
struct Format {
    node: u32,
    tag: u32,
}

// <template for> で差し替え中の場所
#[derive(Clone, Copy)]
struct Patch {
    template: u32,
    target: u32,
    start: u32,
    end: u32,
}

const M_MI: u32 = MATHML | a::MI.0;
const M_MO: u32 = MATHML | a::MO.0;
const M_MN: u32 = MATHML | a::MN.0;
const M_MS: u32 = MATHML | a::MS.0;
const M_MTEXT: u32 = MATHML | a::MTEXT.0;
const M_ANNOTATION_XML: u32 = MATHML | a::ANNOTATION_XML.0;
const S_FOREIGN_OBJECT: u32 = SVG | a::SVG_FOREIGN_OBJECT.0;
const S_DESC: u32 = SVG | a::DESC.0;
const S_TITLE: u32 = SVG | a::TITLE.0;
const S_SCRIPT: u32 = SVG | a::SCRIPT.0;

#[inline]
fn flags(tag: u32) -> u16 {
    if tag < STATIC_COUNT { FLAGS[tag as usize] } else { 0 }
}

// 外来要素のうち、スコープの境界で special でもあるもの
fn foreign_boundary(tag: u32) -> bool {
    matches!(tag, M_MI | M_MO | M_MN | M_MS | M_MTEXT | M_ANNOTATION_XML | S_FOREIGN_OBJECT | S_DESC | S_TITLE)
}

fn is_special(tag: u32) -> bool {
    flags(tag) & F_SPECIAL != 0 || foreign_boundary(tag)
}

fn mathml_text_point(tag: u32) -> bool {
    matches!(tag, M_MI | M_MO | M_MN | M_MS | M_MTEXT)
}

#[inline]
fn is_ws(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

// 公開識別子がこれで始まる DOCTYPE は quirks モード
static QUIRKY_PREFIXES: [&str; 55] = [
    "+//Silmaril//dtd html Pro v0r11 19970101//",
    "-//AS//DTD HTML 3.0 asWedit + extensions//",
    "-//AdvaSoft Ltd//DTD HTML 3.0 asWedit + extensions//",
    "-//IETF//DTD HTML 2.0 Level 1//",
    "-//IETF//DTD HTML 2.0 Level 2//",
    "-//IETF//DTD HTML 2.0 Strict Level 1//",
    "-//IETF//DTD HTML 2.0 Strict Level 2//",
    "-//IETF//DTD HTML 2.0 Strict//",
    "-//IETF//DTD HTML 2.0//",
    "-//IETF//DTD HTML 2.1E//",
    "-//IETF//DTD HTML 3.0//",
    "-//IETF//DTD HTML 3.2 Final//",
    "-//IETF//DTD HTML 3.2//",
    "-//IETF//DTD HTML 3//",
    "-//IETF//DTD HTML Level 0//",
    "-//IETF//DTD HTML Level 1//",
    "-//IETF//DTD HTML Level 2//",
    "-//IETF//DTD HTML Level 3//",
    "-//IETF//DTD HTML Strict Level 0//",
    "-//IETF//DTD HTML Strict Level 1//",
    "-//IETF//DTD HTML Strict Level 2//",
    "-//IETF//DTD HTML Strict Level 3//",
    "-//IETF//DTD HTML Strict//",
    "-//IETF//DTD HTML//",
    "-//Metrius//DTD Metrius Presentational//",
    "-//Microsoft//DTD Internet Explorer 2.0 HTML Strict//",
    "-//Microsoft//DTD Internet Explorer 2.0 HTML//",
    "-//Microsoft//DTD Internet Explorer 2.0 Tables//",
    "-//Microsoft//DTD Internet Explorer 3.0 HTML Strict//",
    "-//Microsoft//DTD Internet Explorer 3.0 HTML//",
    "-//Microsoft//DTD Internet Explorer 3.0 Tables//",
    "-//Netscape Comm. Corp.//DTD HTML//",
    "-//Netscape Comm. Corp.//DTD Strict HTML//",
    "-//O'Reilly and Associates//DTD HTML 2.0//",
    "-//O'Reilly and Associates//DTD HTML Extended 1.0//",
    "-//O'Reilly and Associates//DTD HTML Extended Relaxed 1.0//",
    "-//SQ//DTD HTML 2.0 HoTMetaL + extensions//",
    "-//SoftQuad Software//DTD HoTMetaL PRO 6.0::19990601::extensions to HTML 4.0//",
    "-//SoftQuad//DTD HoTMetaL PRO 4.0::19971010::extensions to HTML 4.0//",
    "-//Spyglass//DTD HTML 2.0 Extended//",
    "-//Sun Microsystems Corp.//DTD HotJava HTML//",
    "-//Sun Microsystems Corp.//DTD HotJava Strict HTML//",
    "-//W3C//DTD HTML 3 1995-03-24//",
    "-//W3C//DTD HTML 3.2 Draft//",
    "-//W3C//DTD HTML 3.2 Final//",
    "-//W3C//DTD HTML 3.2//",
    "-//W3C//DTD HTML 3.2S Draft//",
    "-//W3C//DTD HTML 4.0 Frameset//",
    "-//W3C//DTD HTML 4.0 Transitional//",
    "-//W3C//DTD HTML Experimental 19960712//",
    "-//W3C//DTD HTML Experimental 970421//",
    "-//W3C//DTD W3 HTML//",
    "-//W3O//DTD W3 HTML 3.0//",
    "-//WebTechs//DTD Mozilla HTML 2.0//",
    "-//WebTechs//DTD Mozilla HTML//",
];

fn quirks_mode(d: &DoctypeToken) -> QuirksMode {
    if d.force_quirks || d.name != Some("html") {
        return QuirksMode::Quirks;
    }
    let public = d.public_id.unwrap_or("");
    let system = d.system_id.unwrap_or("");
    let html401 = starts_with_ci(public, "-//W3C//DTD HTML 4.01 Frameset//")
        || starts_with_ci(public, "-//W3C//DTD HTML 4.01 Transitional//");
    if public.eq_ignore_ascii_case("-//W3O//DTD W3 HTML Strict 3.0//EN//")
        || public.eq_ignore_ascii_case("-/W3C/DTD HTML 4.0 Transitional/EN")
        || public.eq_ignore_ascii_case("HTML")
        || system.eq_ignore_ascii_case("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd")
        || QUIRKY_PREFIXES.iter().any(|p| starts_with_ci(public, p))
        || (system.is_empty() && html401)
    {
        return QuirksMode::Quirks;
    }
    if starts_with_ci(public, "-//W3C//DTD XHTML 1.0 Frameset//")
        || starts_with_ci(public, "-//W3C//DTD XHTML 1.0 Transitional//")
        || html401
    {
        return QuirksMode::LimitedQuirks;
    }
    QuirksMode::NoQuirks
}

pub(crate) struct TreeBuilder {
    pub(crate) doc: Document,
    mode: Mode,
    orig_mode: Mode,
    template_modes: Vec<Mode>,
    open: Vec<Open>,
    formats: Vec<Format>,
    head: u32,
    form: u32,
    frameset_ok: bool,
    foster: bool,
    ignore_lf: bool, // <pre> などの直後。次の文字が改行なら捨てる
    pending: String, // テーブルの中に直接書かれた文字をためる
    pending_non_ws: bool,
    switch: Switch,
    patches: Vec<Patch>,
    markers: BTreeMap<u64, VecDeque<u32>>, // <?start> と <?marker> のノード。名前のハッシュで引く
    patch_work: usize,                     // 印を探すのにかけた手間
    clones: usize,                         // 書式要素を作り直した数
    open_p: u32,                           // 開いている p 要素の数
    pub(crate) max_nodes: usize,
    stopped: bool,
    /// フラグメント解析の文脈の要素のタグ（なければ 0）と、それを表すノード（木にはつながっていない）
    ctx: u32,
    ctx_node: u32,
    /// 宣言的 Shadow DOM を受け付けるか
    pub(crate) declarative: bool,
    /// shadow root になる予定の template (template, host, 設定)
    decl: Vec<(u32, u32, u8)>,
}

// 名前が valid custom element name か
fn valid_custom_name(n: &str) -> bool {
    let b = n.as_bytes();
    if b.is_empty() || !b[0].is_ascii_lowercase() || !n.contains('-') {
        return false;
    }
    if matches!(
        n,
        "annotation-xml" | "color-profile" | "font-face" | "font-face-src" | "font-face-uri" | "font-face-format" | "font-face-name" | "missing-glyph"
    ) {
        return false;
    }
    n.chars().all(|c| !c.is_ascii_uppercase() && (c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_') || !c.is_ascii()))
}

impl TreeBuilder {
    pub(crate) fn new() -> TreeBuilder {
        TreeBuilder {
            doc: Document::new(),
            mode: Mode::Initial,
            orig_mode: Mode::Initial,
            template_modes: Vec::new(),
            open: Vec::new(),
            formats: Vec::new(),
            head: NONE,
            form: NONE,
            frameset_ok: true,
            foster: false,
            ignore_lf: false,
            pending: String::new(),
            pending_non_ws: false,
            switch: Switch::None,
            patches: Vec::new(),
            markers: BTreeMap::new(),
            patch_work: 0,
            clones: 0,
            open_p: 0,
            max_nodes: 1 << 24,
            stopped: false,
            ctx: 0,
            ctx_node: NONE,
            declarative: false,
            decl: Vec::new(),
        }
    }

    // ---- 開いている要素のスタック ----

    #[inline]
    fn cur(&self) -> Open {
        self.open.last().copied().unwrap_or(Open { node: ROOT, tag: 0 })
    }

    // adjusted current node。フラグメント解析でスタックに根しかなければ文脈の要素
    #[inline]
    fn adjusted(&self) -> Option<Open> {
        if self.ctx != 0 && self.open.len() == 1 {
            return Some(Open { node: self.ctx_node, tag: self.ctx });
        }
        self.open.last().copied()
    }

    #[inline]
    fn adjusted_tag(&self) -> u32 {
        if self.ctx != 0 && self.open.len() == 1 { self.ctx } else { self.cur().tag }
    }

    #[inline]
    fn push(&mut self, node: u32, tag: u32) {
        self.doc.set_open(node, true);
        self.pushed(node, tag);
    }

    // 開いている p の数を数えておく（0 なら「p を閉じるか」の探索を省ける）
    #[inline]
    fn pushed(&mut self, node: u32, tag: u32) {
        self.open_p += (tag == a::P.0) as u32;
        self.open.push(Open { node, tag });
    }

    #[inline]
    fn closed(&mut self, e: Open) {
        self.open_p -= (e.tag == a::P.0) as u32;
        self.doc.set_open(e.node, false);
    }

    #[inline]
    fn pop(&mut self) {
        if let Some(e) = self.open.pop() {
            self.closed(e);
        }
    }

    fn remove_open(&mut self, i: usize) {
        if i < self.open.len() {
            let e = self.open.remove(i);
            self.closed(e);
        }
    }

    fn pop_to(&mut self, len: usize) {
        while self.open.len() > len {
            self.pop();
        }
    }

    /// `tag` の要素を取り出すまで取り出す
    fn pop_until(&mut self, tag: Atom) {
        self.pop_until_any(|t| t == tag.0);
    }

    fn pop_until_any(&mut self, hit: impl Fn(u32) -> bool) {
        while let Some(e) = self.open.pop() {
            self.closed(e);
            if hit(e.tag) {
                break;
            }
        }
    }

    fn position(&self, node: u32) -> Option<usize> {
        self.open.iter().rposition(|e| e.node == node)
    }

    fn in_scope_mask(&self, tag: u32, mask: u16) -> bool {
        for e in self.open.iter().rev() {
            if e.tag == tag {
                return true;
            }
            if flags(e.tag) & mask != 0 || (e.tag >= SVG && mask & F_SCOPE != 0 && foreign_boundary(e.tag)) {
                return false;
            }
        }
        false
    }

    fn in_scope(&self, tag: Atom) -> bool {
        self.in_scope_mask(tag.0, F_SCOPE)
    }

    fn in_button_scope(&self, tag: Atom) -> bool {
        self.in_scope_mask(tag.0, F_SCOPE | F_SCOPE_BUTTON)
    }

    fn in_table_scope(&self, tag: Atom) -> bool {
        self.in_scope_mask(tag.0, F_SCOPE_TABLE)
    }

    fn node_in_scope(&self, node: u32) -> bool {
        for e in self.open.iter().rev() {
            if e.node == node {
                return true;
            }
            if flags(e.tag) & F_SCOPE != 0 || foreign_boundary(e.tag) {
                return false;
            }
        }
        false
    }

    fn heading_in_scope(&self) -> bool {
        for e in self.open.iter().rev() {
            if flags(e.tag) & F_HEADING != 0 {
                return true;
            }
            if flags(e.tag) & F_SCOPE != 0 || foreign_boundary(e.tag) {
                return false;
            }
        }
        false
    }

    fn implied_end(&mut self, except: Atom) {
        loop {
            let tag = self.cur().tag;
            if flags(tag) & F_IMPLIED == 0 || tag == except.0 {
                break;
            }
            self.pop();
        }
    }

    fn close_p(&mut self) {
        self.implied_end(a::P);
        self.pop_until(a::P);
    }

    #[inline]
    fn close_p_in_button_scope(&mut self) {
        if self.open_p != 0 && self.in_button_scope(a::P) {
            self.close_p();
        }
    }

    fn in_template_contents(&self) -> bool {
        !self.template_modes.is_empty()
    }

    // ---- 挿入 ----

    /// ノードを入れる場所。(親, その直前に入れる子。NONE なら最後)
    #[inline]
    fn place(&self, target: Open) -> (u32, u32) {
        if self.foster && matches!(Atom(target.tag), a::TABLE | a::TBODY | a::TFOOT | a::THEAD | a::TR) {
            return self.foster_place();
        }
        if target.tag == a::TEMPLATE.0 {
            return self.template_place(target.node);
        }
        (target.node, NONE)
    }

    // テーブルの中に置けないものは、テーブルの手前へ出す
    fn foster_place(&self) -> (u32, u32) {
        for i in (0..self.open.len()).rev() {
            let e = self.open[i];
            if e.tag == a::TEMPLATE.0 {
                return self.template_place(e.node);
            }
            if e.tag == a::TABLE.0 {
                let parent = self.doc.parent_of(e.node);
                if parent != NONE {
                    return (parent, e.node);
                }
                let above = if i > 0 { self.open[i - 1] } else { Open { node: ROOT, tag: 0 } };
                if above.tag == a::TEMPLATE.0 {
                    return self.template_place(above.node);
                }
                return (above.node, NONE);
            }
        }
        (self.open.first().map_or(ROOT, |e| e.node), NONE)
    }

    fn template_place(&self, template: u32) -> (u32, u32) {
        if let Some(p) = self.patches.iter().rev().find(|p| p.template == template) {
            if p.end != NONE && self.doc.parent_of(p.end) == p.target {
                return (p.target, p.end);
            }
            return (p.target, NONE);
        }
        (self.doc.template_content_raw(template), NONE)
    }

    #[inline]
    fn insert_chars(&mut self, s: &str) {
        let (parent, before) = self.place(self.cur());
        self.doc.insert_text(parent, before, s);
    }

    fn insert_comment(&mut self, data: &str) {
        let (parent, before) = self.place(self.cur());
        let c = self.doc.new_comment(data);
        self.doc.insert(parent, before, c);
    }

    fn comment_in(&mut self, parent: u32, data: &str) {
        let c = self.doc.new_comment(data);
        self.doc.append(parent, c);
    }

    fn insert_pi(&mut self, target: &str, data: &str) {
        let (parent, before) = self.place(self.cur());
        let p = self.new_pi(target, data);
        self.doc.insert(parent, before, p);
    }

    fn pi_in(&mut self, parent: u32, target: &str, data: &str) {
        let p = self.new_pi(target, data);
        self.doc.append(parent, p);
    }

    fn new_pi(&mut self, target: &str, data: &str) -> u32 {
        let p = self.doc.new_pi(target, data);
        if target == "start" || target == "marker" {
            // <template for> の差し替え先になりうるので、名前で引けるように控える
            if let Some(name) = pi_attr(data, "name") {
                self.markers.entry(name_key(&name)).or_default().push_back(p);
            }
        }
        p
    }

    /// HTML の要素を作って入れ、開いている要素に積む
    fn insert_element(&mut self, t: Tag) -> u32 {
        let attrs = self.doc.push_attrs(t.attrs, t.values);
        let (parent, before) = self.place(self.cur());
        if before == NONE {
            let node = self.doc.push_element(parent, t.name.0, attrs);
            self.pushed(node, t.name.0);
            return node;
        }
        let node = self.doc.new_element(t.name.0, attrs);
        self.doc.insert(parent, before, node);
        self.push(node, t.name.0);
        node
    }

    /// 属性なしの開始タグがあったものとして要素を入れる
    fn insert_implied(&mut self, name: Atom) -> u32 {
        self.insert_element(Tag { name, self_closing: false, attrs: &[], values: "" })
    }

    /// 要素を入れて、すぐ閉じる
    fn insert_void(&mut self, t: Tag) {
        self.insert_element(t);
        self.pop();
    }

    fn insert_foreign(&mut self, t: Tag, ns: u32) -> u32 {
        let mut name = t.name.0;
        if ns == SVG
            && let Some(&(_, to)) = SVG_TAG_ADJUST.iter().find(|p| p.0 == name)
        {
            name = to;
        }
        let (start, count) = self.doc.push_attrs(t.attrs, t.values);
        for attr in self.doc.attrs_mut(start, count) {
            let n = attr.name.0;
            if ns == SVG {
                if let Some(&(_, to)) = SVG_ATTR_ADJUST.iter().find(|p| p.0 == n) {
                    attr.name = Atom(to);
                }
            } else if attr.name == a::DEFINITIONURL {
                attr.name = a::DEFINITION_URL;
            }
            if let Some(&(_, ans)) = FOREIGN_ATTRS.iter().find(|p| p.0 == n) {
                attr.ns = match ans {
                    1 => AttrNamespace::XLink,
                    2 => AttrNamespace::Xml,
                    _ => AttrNamespace::Xmlns,
                };
            }
        }
        let node = self.doc.new_element(ns | name, (start, count));
        let (parent, before) = self.place(self.cur());
        self.doc.insert(parent, before, node);
        self.push(node, ns | name);
        node
    }

    // 既にある要素と同じタグ・同じ属性の要素を作る（書式要素の作り直し）
    fn clone_element(&mut self, from: u32) -> u32 {
        let attrs = self.doc.clone_attrs(from);
        self.doc.new_element(self.doc.tag_of(from), attrs)
    }

    // 中身をテキストとして読む要素（RCDATA / RAWTEXT）
    fn raw_text(&mut self, t: Tag, switch: Switch) {
        self.insert_element(t);
        self.switch = switch;
        self.orig_mode = self.mode;
        self.mode = Mode::Text;
    }

    // ---- アクティブな書式要素 ----

    fn same_attrs(&self, x: u32, y: u32) -> bool {
        let (ax, ay) = (self.doc.attrs_of(x), self.doc.attrs_of(y));
        if ax.len() != ay.len() {
            return false;
        }
        let eq = |p: &crate::dom::Attr, q: &crate::dom::Attr| {
            p.name == q.name && p.ns == q.ns && self.doc.attr_value(p) == self.doc.attr_value(q)
        };
        if ax.iter().zip(ay).all(|(p, q)| eq(p, q)) {
            return true;
        }
        // 順序が違っても同じとみなすのは、属性が少ないときだけ（比較の手間を抑える）
        ax.len() <= 16 && ax.iter().all(|p| ay.iter().any(|q| eq(p, q)))
    }

    fn push_format(&mut self, node: u32, tag: u32) {
        // 同じ要素は 3 つまで（Noah's Ark）
        let mut count = 0;
        let mut earliest = 0;
        for i in (0..self.formats.len()).rev() {
            let f = self.formats[i];
            if f.node == NONE {
                break;
            }
            if f.tag == tag && self.same_attrs(f.node, node) {
                count += 1;
                earliest = i;
            }
        }
        if count >= 3 {
            self.formats.remove(earliest);
        }
        if self.formats.len() >= MAX_AFE {
            self.formats.remove(0);
        }
        self.formats.push(Format { node, tag });
    }

    fn push_marker(&mut self) {
        if self.formats.len() >= MAX_AFE {
            self.formats.remove(0);
        }
        self.formats.push(Format { node: NONE, tag: 0 });
    }

    fn clear_to_marker(&mut self) {
        while let Some(f) = self.formats.pop() {
            if f.node == NONE {
                break;
            }
        }
    }

    fn format_index(&self, node: u32) -> Option<usize> {
        self.formats.iter().rposition(|f| f.node == node)
    }

    /// 閉じられてしまった書式要素を開き直す
    #[inline]
    fn reconstruct(&mut self) {
        if let Some(last) = self.formats.last()
            && last.node != NONE
            && !self.doc.is_open(last.node)
        {
            self.reconstruct_slow();
        }
    }

    fn reconstruct_slow(&mut self) {
        let mut i = self.formats.len() - 1;
        while i > 0 {
            let f = self.formats[i - 1];
            if f.node == NONE || self.doc.is_open(f.node) {
                break;
            }
            i -= 1;
        }
        while i < self.formats.len() && self.open.len() < MAX_DEPTH {
            // 作り直しでノードが際限なく増えないように、元からあるノードの数に見合う分までにする。
            // 超えたら、閉じられた書式要素は閉じたままにする
            if self.clones >= FREE_CLONES + 4 * (self.doc.node_count() - self.clones) {
                self.formats.truncate(i);
                break;
            }
            self.clones += 1;
            let f = self.formats[i];
            let node = self.clone_element(f.node);
            let (parent, before) = self.place(self.cur());
            self.doc.insert(parent, before, node);
            self.push(node, f.tag);
            self.formats[i].node = node;
            i += 1;
        }
    }

    fn any_other_end_tag(&mut self, name: Atom) {
        for i in (0..self.open.len()).rev() {
            let e = self.open[i];
            if e.tag == name.0 {
                self.implied_end(name);
                self.pop_to(i);
                return;
            }
            if is_special(e.tag) {
                return;
            }
        }
    }

    /// adoption agency algorithm
    fn adoption(&mut self, subject: Atom) {
        let tag = subject.0;
        let cur = self.cur();
        if cur.tag == tag && self.format_index(cur.node).is_none() {
            self.pop();
            return;
        }
        for _ in 0..8 {
            let mut found = None;
            for i in (0..self.formats.len()).rev() {
                let f = self.formats[i];
                if f.node == NONE {
                    break;
                }
                if f.tag == tag {
                    found = Some(i);
                    break;
                }
            }
            let Some(mut fi) = found else { return self.any_other_end_tag(subject) };
            let fnode = self.formats[fi].node;
            if fnode == self.cur().node {
                // いちばん多い場合。書式要素がいま開いている要素そのものなら、閉じるだけ
                self.pop();
                self.formats.remove(fi);
                return;
            }
            let Some(fpos) = self.position(fnode) else {
                self.formats.remove(fi);
                return;
            };
            if !self.node_in_scope(fnode) || fpos == 0 {
                return;
            }
            // 書式要素より後に開いた要素のうち、最初の special な要素
            let Some(mut bpos) = (fpos + 1..self.open.len()).find(|&i| is_special(self.open[i].tag)) else {
                self.pop_to(fpos);
                self.formats.remove(fi);
                return;
            };
            let common = self.open[fpos - 1];
            let furthest = self.open[bpos].node;
            let mut bookmark = fi;
            let mut last = furthest;
            let mut npos = bpos;
            let mut inner = 0;
            loop {
                inner += 1;
                npos -= 1;
                let node = self.open[npos];
                if node.node == fnode {
                    break;
                }
                let mut ni = self.format_index(node.node);
                if inner > 3
                    && let Some(i) = ni.take()
                {
                    self.formats.remove(i);
                    if i < fi {
                        fi -= 1;
                    }
                    if i < bookmark {
                        bookmark -= 1;
                    }
                }
                let Some(ni) = ni else {
                    self.remove_open(npos);
                    bpos -= 1;
                    continue;
                };
                let new = self.clone_element(node.node);
                self.formats[ni].node = new;
                self.doc.set_open(node.node, false);
                self.doc.set_open(new, true);
                self.open[npos].node = new;
                if last == furthest {
                    bookmark = ni + 1;
                }
                self.doc.detach(last);
                self.doc.append(new, last);
                last = new;
            }
            self.doc.detach(last);
            let (parent, before) = self.place(common);
            self.doc.insert(parent, before, last);

            let new = self.clone_element(fnode);
            self.doc.move_children(furthest, new);
            self.doc.append(furthest, new);

            self.formats.remove(fi);
            if bookmark > fi {
                bookmark -= 1;
            }
            let bookmark = bookmark.min(self.formats.len());
            self.formats.insert(bookmark, Format { node: new, tag });

            self.remove_open(fpos);
            bpos -= 1;
            self.open.insert(bpos + 1, Open { node: new, tag });
            self.doc.set_open(new, true);
        }
    }

    // ---- モードの切り替え ----

    fn reset_mode(&mut self) {
        for i in (0..self.open.len()).rev() {
            let last = i == 0;
            // フラグメント解析では、いちばん下は文脈の要素として扱う
            let tag = if last && self.ctx != 0 { self.ctx } else { self.open[i].tag };
            self.mode = match Atom(tag) {
                a::TD | a::TH if !last => Mode::InCell,
                a::TR => Mode::InRow,
                a::TBODY | a::THEAD | a::TFOOT => Mode::InTableBody,
                a::CAPTION => Mode::InCaption,
                a::COLGROUP => Mode::InColumnGroup,
                a::TABLE => Mode::InTable,
                a::TEMPLATE => self.template_modes.last().copied().unwrap_or(Mode::InBody),
                a::HEAD if !last => Mode::InHead,
                a::BODY => Mode::InBody,
                a::FRAMESET => Mode::InFrameset,
                a::HTML => {
                    if self.head == NONE {
                        Mode::BeforeHead
                    } else {
                        Mode::AfterHead
                    }
                }
                _ if last => Mode::InBody,
                _ => continue,
            };
            return;
        }
        self.mode = Mode::InBody;
    }

    fn stop(&mut self) {
        self.pop_to(0);
        self.stopped = true;
    }

    // ---- トークンの振り分け ----

    fn html_integration_point(&self, e: Open) -> bool {
        match e.tag {
            S_FOREIGN_OBJECT | S_DESC | S_TITLE => true,
            M_ANNOTATION_XML => self.doc.attrs_of(e.node).iter().any(|at| {
                at.name == a::ENCODING && {
                    let v = self.doc.attr_value(at);
                    v.eq_ignore_ascii_case("text/html") || v.eq_ignore_ascii_case("application/xhtml+xml")
                }
            }),
            _ => false,
        }
    }

    // 外来要素（SVG / MathML）の規則で処理するか
    fn use_foreign(&self, tok: &Tok) -> bool {
        let Some(cur) = self.adjusted() else { return false };
        if cur.tag < SVG {
            return false;
        }
        match tok {
            Tok::Eof => false,
            Tok::Start(t) => {
                !(mathml_text_point(cur.tag) && t.name != a::MGLYPH && t.name != a::MALIGNMARK
                    || cur.tag == M_ANNOTATION_XML && t.name == a::SVG
                    || self.html_integration_point(cur))
            }
            Tok::Chars(..) | Tok::Nul => !(mathml_text_point(cur.tag) || self.html_integration_point(cur)),
            _ => true,
        }
    }

    fn process(&mut self, tok: Tok) {
        loop {
            let step = if self.use_foreign(&tok) { self.foreign(tok) } else { self.step(self.mode, tok) };
            if step == Done || self.stopped {
                break;
            }
        }
    }

    fn step(&mut self, mode: Mode, tok: Tok) -> Step {
        match mode {
            Mode::Initial => self.initial(tok),
            Mode::BeforeHtml => self.before_html(tok),
            Mode::BeforeHead => self.before_head(tok),
            Mode::InHead => self.in_head(tok),
            Mode::InHeadNoscript => self.in_head_noscript(tok),
            Mode::AfterHead => self.after_head(tok),
            Mode::InBody => self.in_body(tok),
            Mode::Text => self.text_mode(tok),
            Mode::InTable => self.in_table(tok),
            Mode::InTableText => self.in_table_text(tok),
            Mode::InCaption => self.in_caption(tok),
            Mode::InColumnGroup => self.in_column_group(tok),
            Mode::InTableBody => self.in_table_body(tok),
            Mode::InRow => self.in_row(tok),
            Mode::InCell => self.in_cell(tok),
            Mode::InTemplate => self.in_template(tok),
            Mode::AfterBody => self.after_body(tok),
            Mode::InFrameset => self.in_frameset(tok),
            Mode::AfterFrameset => self.after_frameset(tok),
            Mode::AfterAfterBody => self.after_after_body(tok),
            Mode::AfterAfterFrameset => self.after_after_frameset(tok),
        }
    }

    // 空白とそれ以外に分けて処理する（モードによって扱いが違う）
    fn chars_slow(&mut self, s: &str) {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let ws = is_ws(b[i]);
            let mut j = i + 1;
            while j < b.len() && is_ws(b[j]) == ws {
                j += 1;
            }
            if let Some(part) = s.get(i..j) {
                self.process(Tok::Chars(part, ws));
            }
            i = j;
        }
    }

    // ---- 各挿入モード ----

    fn initial(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(_, true) => Done,
            Tok::Comment(c) => {
                self.comment_in(ROOT, c);
                Done
            }
            Tok::Pi(t, d) => {
                self.pi_in(ROOT, t, d);
                Done
            }
            Tok::Doctype(d) => {
                let node =
                    self.doc.new_doctype(d.name.unwrap_or(""), d.public_id.unwrap_or(""), d.system_id.unwrap_or(""));
                self.doc.append(ROOT, node);
                self.doc.quirks = quirks_mode(&d);
                self.mode = Mode::BeforeHtml;
                Done
            }
            _ => {
                self.doc.quirks = QuirksMode::Quirks;
                self.mode = Mode::BeforeHtml;
                Reprocess
            }
        }
    }

    fn before_html(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Doctype(_) | Tok::Chars(_, true) => return Done,
            Tok::Comment(c) => {
                self.comment_in(ROOT, c);
                return Done;
            }
            Tok::Pi(t, d) => {
                self.pi_in(ROOT, t, d);
                return Done;
            }
            Tok::Start(t) if t.name == a::HTML => {
                let attrs = self.doc.push_attrs(t.attrs, t.values);
                let node = self.doc.new_element(a::HTML.0, attrs);
                self.doc.append(ROOT, node);
                self.push(node, a::HTML.0);
                self.mode = Mode::BeforeHead;
                return Done;
            }
            Tok::End(name) if !matches!(name, a::HEAD | a::BODY | a::HTML | a::BR) => return Done,
            _ => {}
        }
        let node = self.doc.new_element(a::HTML.0, (0, 0));
        self.doc.append(ROOT, node);
        self.push(node, a::HTML.0);
        self.mode = Mode::BeforeHead;
        Reprocess
    }

    fn before_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(_, true) | Tok::Doctype(_) => return Done,
            Tok::Comment(c) => {
                self.insert_comment(c);
                return Done;
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                return Done;
            }
            Tok::Start(t) if t.name == a::HTML => return self.in_body(tok),
            Tok::Start(t) if t.name == a::HEAD => {
                self.head = self.insert_element(t);
                self.mode = Mode::InHead;
                return Done;
            }
            Tok::End(name) if !matches!(name, a::HEAD | a::BODY | a::HTML | a::BR) => return Done,
            _ => {}
        }
        self.head = self.insert_implied(a::HEAD);
        self.mode = Mode::InHead;
        Reprocess
    }

    fn in_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, true) => {
                self.insert_chars(s);
                return Done;
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return Done;
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                return Done;
            }
            Tok::Doctype(_) => return Done,
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::BASE | a::BASEFONT | a::BGSOUND | a::LINK | a::META => {
                    self.insert_void(t);
                    return Done;
                }
                a::TITLE => {
                    self.raw_text(t, Switch::Rcdata);
                    return Done;
                }
                a::NOFRAMES | a::STYLE => {
                    self.raw_text(t, Switch::Rawtext);
                    return Done;
                }
                a::NOSCRIPT if self.doc.scripting => {
                    self.raw_text(t, Switch::Rawtext);
                    return Done;
                }
                a::NOSCRIPT => {
                    self.insert_element(t);
                    self.mode = Mode::InHeadNoscript;
                    return Done;
                }
                a::SCRIPT => {
                    self.raw_text(t, Switch::ScriptData);
                    return Done;
                }
                a::TEMPLATE => {
                    self.template_start(t);
                    return Done;
                }
                a::HEAD => return Done,
                _ => {}
            },
            Tok::End(name) => match name {
                a::HEAD => {
                    self.pop();
                    self.mode = Mode::AfterHead;
                    return Done;
                }
                a::TEMPLATE => {
                    self.template_end();
                    return Done;
                }
                a::BODY | a::HTML | a::BR => {}
                _ => return Done,
            },
            _ => {}
        }
        self.pop();
        self.mode = Mode::AfterHead;
        Reprocess
    }

    fn template_start(&mut self, t: Tag) {
        if self.open.len() >= MAX_DEPTH {
            return self.insert_void(t);
        }
        self.push_marker();
        self.frameset_ok = false;
        self.mode = Mode::InTemplate;
        self.template_modes.push(Mode::InTemplate);
        let attrs = self.doc.push_attrs(t.attrs, t.values);
        let node = self.doc.new_element(a::TEMPLATE.0, attrs);
        let (parent, before) = self.place(self.cur());
        if self.declarative && t.attr(a::FOR).is_none() {
            self.declarative_start(&t, node);
        }
        self.push(node, a::TEMPLATE.0);
        // for 属性があれば、名前の合う処理命令（<?start> <?marker>）の場所へ中身を流し込む
        if let Some(name) = t.attr(a::FOR)
            && (before == NONE || self.doc.parent_of(before) == parent)
        {
            let mut scope = parent;
            if self.open.len() > 1 && self.open[1].node == scope && self.open[1].tag == a::BODY.0 {
                let p = self.doc.parent_of(scope);
                if p != NONE {
                    scope = p;
                }
            }
            self.prepare_patch(scope, node, name);
        }
        self.doc.insert(parent, before, node);
    }

    // <template shadowrootmode> なら、host の shadow root にする予約をする
    fn declarative_start(&mut self, t: &Tag, template: u32) {
        let Some(mode) = t.attr(a::SHADOWROOTMODE) else { return };
        let mut f = if mode.eq_ignore_ascii_case("open") {
            0u8
        } else if mode.eq_ignore_ascii_case("closed") {
            1
        } else {
            return;
        };
        // 文脈の要素や根の html には付けない
        if self.open.len() <= 1 {
            return;
        }
        let c = self.cur();
        let host = (c.node, c.tag);
        if host.1 >> crate::dom::NS_SHIFT != 0 {
            return;
        }
        let name = self.doc.atoms.name(Atom(host.1 & crate::dom::ATOM_MASK));
        let ok = matches!(
            name,
            "article" | "aside" | "blockquote" | "body" | "div" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "main" | "nav" | "p" | "section" | "span"
        ) || valid_custom_name(name);
        if !ok || self.decl.iter().any(|d| d.1 == host.0) {
            return;
        }
        let has = |n: &str| t.attrs.iter().any(|x| self.doc.atoms.name(x.name) == n);
        if has("shadowrootdelegatesfocus") {
            f |= 2;
        }
        if has("shadowrootclonable") {
            f |= 4;
        }
        if has("shadowrootserializable") {
            f |= 8;
        }
        if t.attrs.iter().any(|x| self.doc.atoms.name(x.name) == "shadowrootslotassignment" && t.value(x).eq_ignore_ascii_case("manual")) {
            f |= 16;
        }
        f |= 32;
        self.decl.push((template, host.0, f));
    }

    // 閉じた template が予約済みなら、中身を host の shadow root に移して template は外す
    fn declarative_end(&mut self, template: u32) {
        let Some(i) = self.decl.iter().position(|d| d.0 == template) else { return };
        let (_, host, f) = self.decl.remove(i);
        let Some(root) = self.doc.attach_shadow(NodeId(host)) else { return };
        self.doc.set_shadow_flags(root, f);
        let content = self.doc.template_content_raw(template);
        loop {
            let c = self.doc.first_child_of(content);
            if c == NONE {
                break;
            }
            self.doc.detach(c);
            self.doc.append(root.0, c);
        }
        self.doc.detach(template);
    }

    fn prepare_patch(&mut self, scope: u32, template: u32, name: &str) {
        if name.is_empty() {
            return;
        }
        let Some((start, end)) = self.find_markers(scope, name) else { return };
        let target = self.doc.parent_of(start);
        if start != end {
            // 開始と終了の印の間にあるものを取り除く
            let mut n = self.doc.next_of(start);
            while n != NONE && n != end {
                let next = self.doc.next_of(n);
                self.doc.detach(n);
                n = next;
            }
        }
        self.patches.push(Patch { template, target, start, end });
    }

    // 差し替え先の印を探す。印になりうる処理命令は、作ったときに名前ごとに控えてあるので、木全体は調べない。
    // 同じ名前の印がいくつもあれば、先に作られたものを選ぶ（ノードが移動していなければ文書順と同じ）。
    // 探す手間の合計には上限を設け、超えたら見つからなかったことにする
    fn find_markers(&mut self, scope: u32, name: &str) -> Option<(u32, u32)> {
        let limit = 8 * self.doc.node_count() + (1 << 16);
        let key = name_key(name);
        let mut found = NONE;
        let mut i = 0;
        loop {
            let list = self.markers.get_mut(&key)?;
            // もう木から外された印は捨てる
            while list.front().is_some_and(|&m| self.doc.parent_of(m) == NONE) {
                list.pop_front();
            }
            let Some(&m) = list.get(i) else { break };
            i += 1;
            self.patch_work += 1;
            if self.patch_work > limit {
                return None;
            }
            if self.within(m, scope) && pi_attr(self.doc.text(NodeId(m)), "name").as_deref() == Some(name) {
                found = m;
                break;
            }
        }
        if found == NONE {
            return None;
        }
        if self.doc.pi_target(NodeId(found)) == "marker" {
            return Some((found, found));
        }
        // <?start> に対応する <?end> を、後ろの兄弟から探す。なければ親の最後までが範囲
        let mut depth = 0;
        let mut s = self.doc.next_of(found);
        while s != NONE {
            if self.doc.kind_of(s) == NodeKind::ProcessingInstruction {
                match self.doc.pi_target(NodeId(s)) {
                    "start" => depth += 1,
                    "end" if depth == 0 => return Some((found, s)),
                    "end" => depth -= 1,
                    _ => {}
                }
            }
            s = self.doc.next_of(s);
        }
        Some((found, NONE))
    }

    // n が scope の子孫か（<template> の中身は、外から見て子孫ではない）
    fn within(&mut self, mut n: u32, scope: u32) -> bool {
        loop {
            self.patch_work += 1;
            n = self.doc.parent_of(n);
            if n == scope {
                return true;
            }
            if n == NONE || self.doc.kind_of(n) == NodeKind::TemplateContent {
                return false;
            }
        }
    }

    fn template_end(&mut self) {
        if !self.in_template_contents() {
            return;
        }
        loop {
            let tag = self.cur().tag;
            if flags(tag) & F_IMPLIED_ALL == 0 {
                break;
            }
            self.pop();
        }
        if let Some(template) = self.open.iter().rev().find(|e| e.tag == a::TEMPLATE.0)
            && let Some(i) = self.patches.iter().rposition(|p| p.template == template.node)
        {
            let p = self.patches.remove(i);
            self.doc.detach(p.start);
            if p.end != NONE {
                self.doc.detach(p.end);
            }
        }
        let template = self.open.iter().rev().find(|e| e.tag == a::TEMPLATE.0).map(|e| e.node);
        self.pop_until(a::TEMPLATE);
        self.clear_to_marker();
        self.template_modes.pop();
        if let Some(t) = template
            && !self.decl.is_empty()
        {
            self.declarative_end(t);
        }
        self.reset_mode();
    }

    fn in_head_noscript(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Doctype(_) => return Done,
            Tok::Chars(_, true) | Tok::Comment(_) | Tok::Pi(..) => return self.in_head(tok),
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::BASEFONT | a::BGSOUND | a::LINK | a::META | a::NOFRAMES | a::STYLE => return self.in_head(tok),
                a::HEAD | a::NOSCRIPT => return Done,
                _ => {}
            },
            Tok::End(name) => match name {
                a::NOSCRIPT => {
                    self.pop();
                    self.mode = Mode::InHead;
                    return Done;
                }
                a::BR => {}
                _ => return Done,
            },
            _ => {}
        }
        self.pop();
        self.mode = Mode::InHead;
        Reprocess
    }

    fn after_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, true) => {
                self.insert_chars(s);
                return Done;
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return Done;
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                return Done;
            }
            Tok::Doctype(_) => return Done,
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::BODY => {
                    self.insert_element(t);
                    self.frameset_ok = false;
                    self.mode = Mode::InBody;
                    return Done;
                }
                a::FRAMESET => {
                    self.insert_element(t);
                    self.mode = Mode::InFrameset;
                    return Done;
                }
                a::BASE
                | a::BASEFONT
                | a::BGSOUND
                | a::LINK
                | a::META
                | a::NOFRAMES
                | a::SCRIPT
                | a::STYLE
                | a::TEMPLATE
                | a::TITLE => {
                    // head を一時的に開き直して、その中へ入れる
                    let head = self.head;
                    if head == NONE {
                        return Done;
                    }
                    self.push(head, a::HEAD.0);
                    let step = self.in_head(tok);
                    if let Some(i) = self.position(head) {
                        self.remove_open(i);
                    }
                    return step;
                }
                a::HEAD => return Done,
                _ => {}
            },
            Tok::End(name) => match name {
                a::TEMPLATE => return self.in_head(tok),
                a::BODY | a::HTML | a::BR => {}
                _ => return Done,
            },
            _ => {}
        }
        self.insert_implied(a::BODY);
        self.frameset_ok = true;
        self.mode = Mode::InBody;
        Reprocess
    }

    fn in_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Nul | Tok::Doctype(_) => Done,
            Tok::Chars(s, ws) => {
                self.reconstruct();
                self.insert_chars(s);
                if !ws {
                    self.frameset_ok = false;
                }
                Done
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                Done
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                Done
            }
            Tok::Start(t) => self.in_body_start(t),
            Tok::End(name) => self.in_body_end(name),
            Tok::Eof => {
                if self.in_template_contents() {
                    return self.in_template(tok);
                }
                self.stop();
                Done
            }
        }
    }

    // 深さの上限に達していても、いつもどおり処理してよい開始タグ（積まないか、積んでもすぐ閉じるもの）
    fn shallow(name: Atom) -> bool {
        matches!(
            name,
            a::HTML
                | a::BODY
                | a::FRAMESET
                | a::BASE
                | a::BASEFONT
                | a::BGSOUND
                | a::LINK
                | a::META
                | a::NOFRAMES
                | a::SCRIPT
                | a::STYLE
                | a::TEMPLATE
                | a::TITLE
                | a::AREA
                | a::BR
                | a::EMBED
                | a::IMG
                | a::KEYGEN
                | a::WBR
                | a::INPUT
                | a::PARAM
                | a::SOURCE
                | a::TRACK
                | a::HR
                | a::IMAGE
                | a::TEXTAREA
                | a::XMP
                | a::IFRAME
                | a::NOEMBED
                | a::CAPTION
                | a::COL
                | a::COLGROUP
                | a::FRAME
                | a::HEAD
                | a::TBODY
                | a::TD
                | a::TFOOT
                | a::TH
                | a::THEAD
                | a::TR
        )
    }

    fn in_body_start(&mut self, t: Tag) -> Step {
        let name = t.name;
        if self.open.len() >= MAX_DEPTH && !Self::shallow(name) {
            match name {
                a::MATH => self.insert_foreign(t, MATHML),
                a::SVG => self.insert_foreign(t, SVG),
                _ => self.insert_element(t),
            };
            self.pop();
            return Done;
        }
        let f = flags(name.0);
        if f & F_BLOCK != 0 {
            self.close_p_in_button_scope();
            self.insert_element(t);
            return Done;
        }
        if f & F_FORMATTING != 0 {
            match name {
                a::A => {
                    let mut existing = NONE;
                    for f in self.formats.iter().rev() {
                        if f.node == NONE {
                            break;
                        }
                        if f.tag == a::A.0 {
                            existing = f.node;
                            break;
                        }
                    }
                    if existing != NONE {
                        self.adoption(a::A);
                        if let Some(i) = self.format_index(existing) {
                            self.formats.remove(i);
                        }
                        if let Some(i) = self.position(existing) {
                            self.remove_open(i);
                        }
                    }
                    self.reconstruct();
                }
                a::NOBR => {
                    self.reconstruct();
                    if self.in_scope(a::NOBR) {
                        self.adoption(a::NOBR);
                        self.reconstruct();
                    }
                }
                _ => self.reconstruct(),
            }
            let node = self.insert_element(t);
            self.push_format(node, name.0);
            return Done;
        }
        match name {
            a::HTML => {
                if !self.in_template_contents()
                    && let Some(html) = self.open.first()
                {
                    self.doc.add_missing_attrs(html.node, t.attrs, t.values);
                }
            }
            a::BASE
            | a::BASEFONT
            | a::BGSOUND
            | a::LINK
            | a::META
            | a::NOFRAMES
            | a::SCRIPT
            | a::STYLE
            | a::TEMPLATE
            | a::TITLE => return self.in_head(Tok::Start(t)),
            a::BODY => {
                if self.open.len() >= 2 && self.open[1].tag == a::BODY.0 && !self.in_template_contents() {
                    self.frameset_ok = false;
                    self.doc.add_missing_attrs(self.open[1].node, t.attrs, t.values);
                }
            }
            a::FRAMESET => {
                if self.open.len() >= 2 && self.open[1].tag == a::BODY.0 && self.frameset_ok {
                    self.doc.detach(self.open[1].node);
                    self.pop_to(1);
                    self.insert_element(t);
                    self.mode = Mode::InFrameset;
                }
            }
            a::H1 | a::H2 | a::H3 | a::H4 | a::H5 | a::H6 => {
                self.close_p_in_button_scope();
                if flags(self.cur().tag) & F_HEADING != 0 {
                    self.pop();
                }
                self.insert_element(t);
            }
            a::PRE | a::LISTING => {
                self.close_p_in_button_scope();
                self.insert_element(t);
                self.ignore_lf = true;
                self.frameset_ok = false;
            }
            a::FORM => {
                if self.form == NONE || self.in_template_contents() {
                    self.close_p_in_button_scope();
                    let node = self.insert_element(t);
                    if !self.in_template_contents() {
                        self.form = node;
                    }
                }
            }
            a::LI | a::DD | a::DT => {
                self.frameset_ok = false;
                for i in (0..self.open.len()).rev() {
                    let tag = self.open[i].tag;
                    let hit = if name == a::LI { tag == a::LI.0 } else { tag == a::DD.0 || tag == a::DT.0 };
                    if hit {
                        self.implied_end(Atom(tag));
                        self.pop_until(Atom(tag));
                        break;
                    }
                    if is_special(tag) && !matches!(Atom(tag), a::ADDRESS | a::DIV | a::P) {
                        break;
                    }
                }
                self.close_p_in_button_scope();
                self.insert_element(t);
            }
            a::PLAINTEXT => {
                self.close_p_in_button_scope();
                self.insert_element(t);
                self.switch = Switch::Plaintext;
            }
            a::BUTTON => {
                if self.in_scope(a::BUTTON) {
                    self.implied_end(Atom::EMPTY);
                    self.pop_until(a::BUTTON);
                }
                self.reconstruct();
                self.insert_element(t);
                self.frameset_ok = false;
            }
            a::APPLET | a::MARQUEE | a::OBJECT => {
                self.reconstruct();
                self.insert_element(t);
                self.push_marker();
                self.frameset_ok = false;
            }
            a::TABLE => {
                if self.doc.quirks != QuirksMode::Quirks {
                    self.close_p_in_button_scope();
                }
                self.insert_element(t);
                self.frameset_ok = false;
                self.mode = Mode::InTable;
            }
            a::AREA | a::BR | a::EMBED | a::IMG | a::KEYGEN | a::WBR => {
                self.reconstruct();
                self.insert_void(t);
                self.frameset_ok = false;
            }
            // フラグメント解析で文脈が select なら、select と input は無視する
            a::INPUT | a::SELECT if self.ctx == a::SELECT.0 => {}
            a::INPUT => {
                if self.in_scope(a::SELECT) {
                    self.pop_until(a::SELECT);
                }
                self.reconstruct();
                self.insert_void(t);
                if !t.attr(a::TYPE).is_some_and(|v| v.eq_ignore_ascii_case("hidden")) {
                    self.frameset_ok = false;
                }
            }
            a::PARAM | a::SOURCE | a::TRACK => self.insert_void(t),
            a::HR => {
                self.close_p_in_button_scope();
                if self.in_scope(a::SELECT) {
                    self.implied_end(Atom::EMPTY);
                }
                self.insert_void(t);
                self.frameset_ok = false;
            }
            a::IMAGE => return self.in_body_start(Tag { name: a::IMG, ..t }),
            a::TEXTAREA => {
                self.insert_element(t);
                self.ignore_lf = true;
                self.switch = Switch::Rcdata;
                self.orig_mode = self.mode;
                self.frameset_ok = false;
                self.mode = Mode::Text;
            }
            a::XMP => {
                self.close_p_in_button_scope();
                self.reconstruct();
                self.frameset_ok = false;
                self.raw_text(t, Switch::Rawtext);
            }
            a::IFRAME => {
                self.frameset_ok = false;
                self.raw_text(t, Switch::Rawtext);
            }
            a::NOEMBED => self.raw_text(t, Switch::Rawtext),
            a::NOSCRIPT if self.doc.scripting => self.raw_text(t, Switch::Rawtext),
            a::SELECT => {
                if self.in_scope(a::SELECT) {
                    self.pop_until(a::SELECT);
                } else {
                    self.reconstruct();
                    self.insert_element(t);
                    self.frameset_ok = false;
                }
            }
            a::OPTION | a::OPTGROUP => {
                if self.in_scope(a::SELECT) {
                    self.implied_end(if name == a::OPTION { a::OPTGROUP } else { Atom::EMPTY });
                } else if self.cur().tag == a::OPTION.0 {
                    self.pop();
                }
                self.reconstruct();
                self.insert_element(t);
            }
            a::RB | a::RTC | a::RP | a::RT => {
                if self.in_scope(a::RUBY) {
                    self.implied_end(if matches!(name, a::RP | a::RT) { a::RTC } else { Atom::EMPTY });
                }
                self.insert_element(t);
            }
            a::MATH | a::SVG => {
                self.reconstruct();
                self.insert_foreign(t, if name == a::MATH { MATHML } else { SVG });
                if t.self_closing {
                    self.pop();
                }
            }
            a::CAPTION
            | a::COL
            | a::COLGROUP
            | a::FRAME
            | a::HEAD
            | a::TBODY
            | a::TD
            | a::TFOOT
            | a::TH
            | a::THEAD
            | a::TR => {}
            _ => {
                self.reconstruct();
                self.insert_element(t);
            }
        }
        Done
    }

    fn in_body_end(&mut self, name: Atom) -> Step {
        let f = flags(name.0);
        if f & F_BLOCK_END != 0 {
            if self.in_scope(name) {
                self.implied_end(Atom::EMPTY);
                self.pop_until(name);
            }
            return Done;
        }
        if f & F_FORMATTING != 0 {
            self.adoption(name);
            return Done;
        }
        match name {
            a::TEMPLATE => return self.in_head(Tok::End(name)),
            a::BODY | a::HTML => {
                if self.in_scope(a::BODY) {
                    self.mode = Mode::AfterBody;
                    if name == a::HTML {
                        return Reprocess;
                    }
                }
            }
            a::FORM => {
                if !self.in_template_contents() {
                    let node = self.form;
                    self.form = NONE;
                    if node != NONE && self.node_in_scope(node) {
                        self.implied_end(Atom::EMPTY);
                        if let Some(i) = self.position(node) {
                            self.remove_open(i);
                        }
                    }
                } else if self.in_scope(a::FORM) {
                    self.implied_end(Atom::EMPTY);
                    self.pop_until(a::FORM);
                }
            }
            a::P => {
                if !self.in_button_scope(a::P) {
                    self.insert_implied(a::P);
                }
                self.close_p();
            }
            a::LI => {
                if self.in_scope_mask(a::LI.0, F_SCOPE | F_SCOPE_LIST) {
                    self.implied_end(a::LI);
                    self.pop_until(a::LI);
                }
            }
            a::DD | a::DT => {
                if self.in_scope(name) {
                    self.implied_end(name);
                    self.pop_until(name);
                }
            }
            a::H1 | a::H2 | a::H3 | a::H4 | a::H5 | a::H6 => {
                if self.heading_in_scope() {
                    self.implied_end(Atom::EMPTY);
                    self.pop_until_any(|t| flags(t) & F_HEADING != 0);
                }
            }
            a::APPLET | a::MARQUEE | a::OBJECT => {
                if self.in_scope(name) {
                    self.implied_end(Atom::EMPTY);
                    self.pop_until(name);
                    self.clear_to_marker();
                }
            }
            a::BR => {
                return self.in_body_start(Tag { name: a::BR, self_closing: false, attrs: &[], values: "" });
            }
            _ => self.any_other_end_tag(name),
        }
        Done
    }

    fn text_mode(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, _) => {
                self.insert_chars(s);
                Done
            }
            Tok::Eof => {
                self.pop();
                self.mode = self.orig_mode;
                Reprocess
            }
            Tok::End(_) => {
                self.pop();
                self.mode = self.orig_mode;
                Done
            }
            _ => Done,
        }
    }

    fn clear_to_context(&mut self, extra: fn(Atom) -> bool) {
        loop {
            let tag = Atom(self.cur().tag);
            if matches!(tag, a::TEMPLATE | a::HTML) || extra(tag) || self.open.is_empty() {
                break;
            }
            self.pop();
        }
    }

    fn clear_to_table(&mut self) {
        self.clear_to_context(|t| t == a::TABLE);
    }

    fn clear_to_table_body(&mut self) {
        self.clear_to_context(|t| matches!(t, a::TBODY | a::TFOOT | a::THEAD));
    }

    fn clear_to_row(&mut self) {
        self.clear_to_context(|t| t == a::TR);
    }

    // テーブルの中に置けないトークン。in body の規則で、テーブルの手前へ出す
    fn table_anything_else(&mut self, tok: Tok) -> Step {
        self.foster = true;
        let step = self.in_body(tok);
        self.foster = false;
        step
    }

    fn in_table(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(..) | Tok::Nul
                if matches!(Atom(self.cur().tag), a::TABLE | a::TBODY | a::TEMPLATE | a::TFOOT | a::THEAD | a::TR) =>
            {
                self.pending.clear();
                self.pending_non_ws = false;
                self.orig_mode = self.mode;
                self.mode = Mode::InTableText;
                Reprocess
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                Done
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(t) => match t.name {
                a::CAPTION => {
                    self.clear_to_table();
                    self.push_marker();
                    self.insert_element(t);
                    self.mode = Mode::InCaption;
                    Done
                }
                a::COLGROUP => {
                    self.clear_to_table();
                    self.insert_element(t);
                    self.mode = Mode::InColumnGroup;
                    Done
                }
                a::COL => {
                    self.clear_to_table();
                    self.insert_implied(a::COLGROUP);
                    self.mode = Mode::InColumnGroup;
                    Reprocess
                }
                a::TBODY | a::TFOOT | a::THEAD => {
                    self.clear_to_table();
                    self.insert_element(t);
                    self.mode = Mode::InTableBody;
                    Done
                }
                a::TD | a::TH | a::TR => {
                    self.clear_to_table();
                    self.insert_implied(a::TBODY);
                    self.mode = Mode::InTableBody;
                    Reprocess
                }
                a::TABLE => {
                    if !self.in_table_scope(a::TABLE) {
                        return Done;
                    }
                    self.pop_until(a::TABLE);
                    self.reset_mode();
                    Reprocess
                }
                a::STYLE | a::SCRIPT | a::TEMPLATE => self.in_head(tok),
                a::INPUT if t.attr(a::TYPE).is_some_and(|v| v.eq_ignore_ascii_case("hidden")) => {
                    self.insert_void(t);
                    Done
                }
                a::FORM => {
                    if self.form == NONE || self.in_template_contents() {
                        let node = self.insert_element(t);
                        if !self.in_template_contents() {
                            self.form = node;
                        }
                        self.pop();
                    }
                    Done
                }
                _ => self.table_anything_else(tok),
            },
            Tok::End(name) => match name {
                a::TABLE => {
                    if self.in_table_scope(a::TABLE) {
                        self.pop_until(a::TABLE);
                        self.reset_mode();
                    }
                    Done
                }
                a::BODY
                | a::CAPTION
                | a::COL
                | a::COLGROUP
                | a::HTML
                | a::TBODY
                | a::TD
                | a::TFOOT
                | a::TH
                | a::THEAD
                | a::TR => Done,
                a::TEMPLATE => self.in_head(tok),
                _ => self.table_anything_else(tok),
            },
            Tok::Eof => self.in_body(tok),
            _ => self.table_anything_else(tok),
        }
    }

    fn in_table_text(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Nul => Done,
            Tok::Chars(s, ws) => {
                if self.pending.len() + s.len() <= MAX_PENDING {
                    self.pending.push_str(s);
                }
                self.pending_non_ws |= !ws;
                Done
            }
            _ => {
                let text = core::mem::take(&mut self.pending);
                if !text.is_empty() {
                    if self.pending_non_ws {
                        self.foster = true;
                        self.reconstruct();
                        self.insert_chars(&text);
                        self.frameset_ok = false;
                        self.foster = false;
                    } else {
                        self.insert_chars(&text);
                    }
                }
                self.pending = text;
                self.pending.clear();
                self.mode = self.orig_mode;
                Reprocess
            }
        }
    }

    fn close_caption(&mut self) -> bool {
        if !self.in_table_scope(a::CAPTION) {
            return false;
        }
        self.implied_end(Atom::EMPTY);
        self.pop_until(a::CAPTION);
        self.clear_to_marker();
        self.mode = Mode::InTable;
        true
    }

    fn in_caption(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::End(a::CAPTION) => {
                self.close_caption();
                Done
            }
            Tok::Start(t)
                if matches!(
                    t.name,
                    a::CAPTION | a::COL | a::COLGROUP | a::TBODY | a::TD | a::TFOOT | a::TH | a::THEAD | a::TR
                ) =>
            {
                if self.close_caption() {
                    Reprocess
                } else {
                    Done
                }
            }
            Tok::End(a::TABLE) => {
                if self.close_caption() {
                    Reprocess
                } else {
                    Done
                }
            }
            Tok::End(
                a::BODY | a::COL | a::COLGROUP | a::HTML | a::TBODY | a::TD | a::TFOOT | a::TH | a::THEAD | a::TR,
            ) => Done,
            _ => self.in_body(tok),
        }
    }

    fn in_column_group(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, true) => {
                self.insert_chars(s);
                return Done;
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return Done;
            }
            Tok::Pi(t, d) => {
                self.insert_pi(t, d);
                return Done;
            }
            Tok::Doctype(_) => return Done,
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::COL => {
                    self.insert_void(t);
                    return Done;
                }
                a::TEMPLATE => return self.in_head(tok),
                _ => {}
            },
            Tok::End(name) => match name {
                a::COLGROUP => {
                    if self.cur().tag == a::COLGROUP.0 {
                        self.pop();
                        self.mode = Mode::InTable;
                    }
                    return Done;
                }
                a::COL => return Done,
                a::TEMPLATE => return self.in_head(tok),
                _ => {}
            },
            Tok::Eof => return self.in_body(tok),
            _ => {}
        }
        if self.cur().tag != a::COLGROUP.0 {
            return Done;
        }
        self.pop();
        self.mode = Mode::InTable;
        Reprocess
    }

    fn in_table_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Start(t) => match t.name {
                a::TR => {
                    self.clear_to_table_body();
                    self.insert_element(t);
                    self.mode = Mode::InRow;
                    Done
                }
                a::TH | a::TD => {
                    self.clear_to_table_body();
                    self.insert_implied(a::TR);
                    self.mode = Mode::InRow;
                    Reprocess
                }
                a::CAPTION | a::COL | a::COLGROUP | a::TBODY | a::TFOOT | a::THEAD => self.close_table_body(),
                _ => self.in_table(tok),
            },
            Tok::End(name) => match name {
                a::TBODY | a::TFOOT | a::THEAD => {
                    if self.in_table_scope(name) {
                        self.clear_to_table_body();
                        self.pop();
                        self.mode = Mode::InTable;
                    }
                    Done
                }
                a::TABLE => self.close_table_body(),
                a::BODY | a::CAPTION | a::COL | a::COLGROUP | a::HTML | a::TD | a::TH | a::TR => Done,
                _ => self.in_table(tok),
            },
            _ => self.in_table(tok),
        }
    }

    fn close_table_body(&mut self) -> Step {
        if !(self.in_table_scope(a::TBODY) || self.in_table_scope(a::THEAD) || self.in_table_scope(a::TFOOT)) {
            return Done;
        }
        self.clear_to_table_body();
        self.pop();
        self.mode = Mode::InTable;
        Reprocess
    }

    fn close_row(&mut self) -> bool {
        if !self.in_table_scope(a::TR) {
            return false;
        }
        self.clear_to_row();
        self.pop();
        self.mode = Mode::InTableBody;
        true
    }

    fn in_row(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Start(t) => match t.name {
                a::TH | a::TD => {
                    self.clear_to_row();
                    self.insert_element(t);
                    self.mode = Mode::InCell;
                    self.push_marker();
                    Done
                }
                a::CAPTION | a::COL | a::COLGROUP | a::TBODY | a::TFOOT | a::THEAD | a::TR => {
                    if self.close_row() {
                        Reprocess
                    } else {
                        Done
                    }
                }
                _ => self.in_table(tok),
            },
            Tok::End(name) => match name {
                a::TR => {
                    self.close_row();
                    Done
                }
                a::TABLE => {
                    if self.close_row() {
                        Reprocess
                    } else {
                        Done
                    }
                }
                a::TBODY | a::TFOOT | a::THEAD => {
                    if self.in_table_scope(name) && self.close_row() {
                        Reprocess
                    } else {
                        Done
                    }
                }
                a::BODY | a::CAPTION | a::COL | a::COLGROUP | a::HTML | a::TD | a::TH => Done,
                _ => self.in_table(tok),
            },
            _ => self.in_table(tok),
        }
    }

    fn close_cell(&mut self) {
        self.implied_end(Atom::EMPTY);
        self.pop_until_any(|t| t == a::TD.0 || t == a::TH.0);
        self.clear_to_marker();
        self.mode = Mode::InRow;
    }

    fn in_cell(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::End(name) => match name {
                a::TD | a::TH => {
                    if self.in_table_scope(name) {
                        self.implied_end(Atom::EMPTY);
                        self.pop_until(name);
                        self.clear_to_marker();
                        self.mode = Mode::InRow;
                    }
                    Done
                }
                a::BODY | a::CAPTION | a::COL | a::COLGROUP | a::HTML => Done,
                a::TABLE | a::TBODY | a::TFOOT | a::THEAD | a::TR => {
                    if !self.in_table_scope(name) {
                        return Done;
                    }
                    self.close_cell();
                    Reprocess
                }
                _ => self.in_body(tok),
            },
            Tok::Start(t)
                if matches!(
                    t.name,
                    a::CAPTION | a::COL | a::COLGROUP | a::TBODY | a::TD | a::TFOOT | a::TH | a::THEAD | a::TR
                ) =>
            {
                if !(self.in_table_scope(a::TD) || self.in_table_scope(a::TH)) {
                    return Done;
                }
                self.close_cell();
                Reprocess
            }
            _ => self.in_body(tok),
        }
    }

    fn in_template(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(..) | Tok::Nul | Tok::Comment(_) | Tok::Pi(..) | Tok::Doctype(_) => self.in_body(tok),
            Tok::Start(t) => {
                let mode = match t.name {
                    a::BASE
                    | a::BASEFONT
                    | a::BGSOUND
                    | a::LINK
                    | a::META
                    | a::NOFRAMES
                    | a::SCRIPT
                    | a::STYLE
                    | a::TEMPLATE
                    | a::TITLE => return self.in_head(tok),
                    a::CAPTION | a::COLGROUP | a::TBODY | a::TFOOT | a::THEAD => Mode::InTable,
                    a::COL => Mode::InColumnGroup,
                    a::TR => Mode::InTableBody,
                    a::TD | a::TH => Mode::InRow,
                    _ => Mode::InBody,
                };
                self.template_modes.pop();
                self.template_modes.push(mode);
                self.mode = mode;
                Reprocess
            }
            Tok::End(a::TEMPLATE) => self.in_head(tok),
            Tok::End(_) => Done,
            Tok::Eof => {
                if !self.open.iter().any(|e| e.tag == a::TEMPLATE.0) {
                    self.stop();
                    return Done;
                }
                self.pop_until(a::TEMPLATE);
                self.clear_to_marker();
                self.template_modes.pop();
                self.reset_mode();
                Reprocess
            }
        }
    }

    fn after_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(_, true) => self.in_body(tok),
            Tok::Comment(c) => {
                let html = self.open.first().map_or(ROOT, |e| e.node);
                self.comment_in(html, c);
                Done
            }
            Tok::Pi(t, d) => {
                let html = self.open.first().map_or(ROOT, |e| e.node);
                self.pi_in(html, t, d);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(t) if t.name == a::HTML => self.in_body(tok),
            Tok::End(a::HTML) => {
                self.mode = Mode::AfterAfterBody;
                Done
            }
            Tok::Eof => {
                self.stop();
                Done
            }
            _ => {
                self.mode = Mode::InBody;
                Reprocess
            }
        }
    }

    fn in_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, true) => self.insert_chars(s),
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Pi(t, d) => self.insert_pi(t, d),
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::FRAMESET if self.open.len() < MAX_DEPTH => {
                    self.insert_element(t);
                }
                a::FRAMESET | a::FRAME => self.insert_void(t),
                a::NOFRAMES => return self.in_head(tok),
                _ => {}
            },
            Tok::End(a::FRAMESET) => {
                if self.open.len() > 1 {
                    self.pop();
                    if self.cur().tag != a::FRAMESET.0 {
                        self.mode = Mode::AfterFrameset;
                    }
                }
            }
            Tok::Eof => self.stop(),
            _ => {}
        }
        Done
    }

    fn after_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Chars(s, true) => self.insert_chars(s),
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Pi(t, d) => self.insert_pi(t, d),
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::NOFRAMES => return self.in_head(tok),
                _ => {}
            },
            Tok::End(a::HTML) => self.mode = Mode::AfterAfterFrameset,
            Tok::Eof => self.stop(),
            _ => {}
        }
        Done
    }

    fn after_after_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Comment(c) => {
                self.comment_in(ROOT, c);
                Done
            }
            Tok::Pi(t, d) => {
                self.pi_in(ROOT, t, d);
                Done
            }
            Tok::Doctype(_) | Tok::Chars(_, true) => self.in_body(tok),
            Tok::Start(t) if t.name == a::HTML => self.in_body(tok),
            Tok::Eof => {
                self.stop();
                Done
            }
            _ => {
                self.mode = Mode::InBody;
                Reprocess
            }
        }
    }

    fn after_after_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Comment(c) => self.comment_in(ROOT, c),
            Tok::Pi(t, d) => self.pi_in(ROOT, t, d),
            Tok::Doctype(_) | Tok::Chars(_, true) => return self.in_body(tok),
            Tok::Start(t) => match t.name {
                a::HTML => return self.in_body(tok),
                a::NOFRAMES => return self.in_head(tok),
                _ => {}
            },
            Tok::Eof => self.stop(),
            _ => {}
        }
        Done
    }

    // ---- 外来要素（SVG / MathML）の中 ----

    // HTML の要素か、HTML を置ける場所に戻るまで閉じる
    fn leave_foreign(&mut self) {
        loop {
            let cur = self.cur();
            if cur.tag < SVG || mathml_text_point(cur.tag) || self.html_integration_point(cur) {
                break;
            }
            self.pop();
        }
    }

    fn foreign(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Nul => self.insert_chars("\u{FFFD}"),
            Tok::Chars(s, ws) => {
                self.insert_chars(s);
                if !ws {
                    self.frameset_ok = false;
                }
            }
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Pi(t, d) => self.insert_pi(t, d),
            Tok::Doctype(_) => {}
            Tok::Start(t) => {
                let breakout = flags(t.name.0) & F_BREAKOUT != 0
                    || t.name == a::FONT && t.attrs.iter().any(|at| matches!(at.name, a::COLOR | a::FACE | a::SIZE));
                if breakout {
                    self.leave_foreign();
                    return self.step(self.mode, tok);
                }
                let ns = self.adjusted().map_or(0, |e| e.tag) & !ATOM_MASK;
                self.insert_foreign(t, ns);
                if t.self_closing || self.open.len() > MAX_DEPTH {
                    self.pop();
                }
            }
            Tok::End(name) => {
                if name == a::BR || name == a::P {
                    self.leave_foreign();
                    return self.step(self.mode, tok);
                }
                if name == a::SCRIPT && self.cur().tag == S_SCRIPT {
                    self.pop();
                    return Done;
                }
                let mut i = self.open.len() - 1;
                loop {
                    if i == 0 {
                        return Done;
                    }
                    // 要素の名前は大文字入りに直してあるので、小文字に戻して比べる
                    let mut n = self.open[i].tag & ATOM_MASK;
                    if let Some(&(lower, _)) = SVG_TAG_ADJUST.iter().find(|p| p.1 == n) {
                        n = lower;
                    }
                    if n == name.0 {
                        self.pop_to(i);
                        return Done;
                    }
                    i -= 1;
                    if self.open[i].tag < SVG {
                        return self.step(self.mode, tok);
                    }
                }
            }
            Tok::Eof => return self.step(self.mode, tok),
        }
        Done
    }

    // 1 トークンごとの前処理。上限に達していたら、以後は何も足さない
    #[inline]
    fn begin(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        if self.doc.node_count() >= self.max_nodes || self.doc.text_len() >= crate::dom::MAX_TEXT_SOFT {
            self.doc.truncated = true;
            self.stopped = true;
            return false;
        }
        true
    }

    pub(crate) fn finish(mut self) -> Document {
        // 閉じずに終わった宣言的 template も shadow root にする（内側から）
        while !self.decl.is_empty() {
            let t = self.decl[self.decl.len() - 1].0;
            self.declarative_end(t);
        }
        self.pop_to(0);
        self.doc
    }
}

/// HTML のフラグメント解析。`name`・`ns`（0: HTML 1: SVG 2: MathML）の要素の中に `html` を書いたものとして解析し、
/// 根の要素（html）の子として木を作った文書を返す
pub(crate) fn parse_fragment_doc(name: &str, ns: u32, in_form: bool, annotation_html: bool, declarative: bool, scripting: bool, html: &str) -> Document {
    use crate::tokenizer::{State, Tokenizer};
    let mut tb = TreeBuilder::new();
    tb.doc.scripting = scripting;
    let local = tb.doc.atoms.intern(name.as_bytes());
    let tag = if ns == 0 { local.0 } else { local.0 | ns << crate::dom::NS_SHIFT };
    let root = tb.doc.new_element(a::HTML.0, (0, 0));
    tb.doc.append(ROOT, root);
    tb.push(root, a::HTML.0);
    // 文脈の要素は木の外に作る（統合点かどうかを属性で調べるため）
    tb.ctx_node = tb.doc.new_element(tag, (0, 0));
    if annotation_html {
        tb.doc.set_attr(NodeId(tb.ctx_node), a::ENCODING, "text/html");
    }
    tb.ctx = tag;
    tb.declarative = declarative;
    if ns == 0 && local == a::TEMPLATE {
        tb.template_modes.push(Mode::InTemplate);
    }
    if in_form {
        tb.form = tb.doc.new_element(a::FORM.0, (0, 0));
    }
    tb.reset_mode();
    let mut t = Tokenizer::new();
    if ns == 0 {
        let state = match local {
            a::TITLE | a::TEXTAREA => State::Rcdata,
            a::STYLE | a::XMP | a::IFRAME | a::NOEMBED | a::NOFRAMES => State::Rawtext,
            a::NOSCRIPT if scripting => State::Rawtext,
            a::SCRIPT => State::ScriptData,
            a::PLAINTEXT => State::Plaintext,
            _ => State::Data,
        };
        t.set_state(state, local);
    }
    t.feed(html, &mut tb);
    t.finish(&mut tb);
    tb.finish()
}

fn name_key(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, c| (h ^ c as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

// 処理命令のデータを「名前="値"」の並び（XML の疑似属性）として読み、key の値を返す。書式に合わなければ None
fn pi_attr<'a>(data: &'a str, key: &str) -> Option<Cow<'a, str>> {
    let b = data.as_bytes();
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let mut found = None;
    let mut i = 0;
    loop {
        let before = i;
        while i < b.len() && ws(b[i]) {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if before == i && i != 0 {
            return None;
        }
        let ks = i;
        while i < b.len() && !ws(b[i]) && !matches!(b[i], b'=' | b'"' | b'\'' | b'<' | b'&') {
            i += 1;
        }
        let k = data.get(ks..i)?;
        while i < b.len() && ws(b[i]) {
            i += 1;
        }
        if k.is_empty() || i >= b.len() || b[i] != b'=' {
            return None;
        }
        i += 1;
        while i < b.len() && ws(b[i]) {
            i += 1;
        }
        if i >= b.len() || (b[i] != b'"' && b[i] != b'\'') {
            return None;
        }
        let quote = b[i];
        i += 1;
        let vs = i;
        while i < b.len() && b[i] != quote && b[i] != b'<' {
            i += 1;
        }
        if i >= b.len() || b[i] != quote {
            return None;
        }
        let v = data.get(vs..i)?;
        i += 1;
        if k == key {
            found = Some(v);
        }
    }
    let v = found?;
    if !v.contains('&') {
        return Some(Cow::Borrowed(v));
    }
    // 値の中の文字参照を戻す
    let mut out = String::new();
    let mut rest = v;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let end = rest[p..].find(';')?;
        let name = &rest[p + 1..p + end];
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = match name.strip_prefix("#x") {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => name.strip_prefix('#')?.parse().ok()?,
                };
                char::from_u32(code)?
            }
        });
        rest = &rest[p + end + 1..];
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}

impl Sink for TreeBuilder {
    fn atoms(&mut self) -> &mut Atoms {
        &mut self.doc.atoms
    }

    #[inline]
    fn text(&mut self, s: &str) {
        // ノード数の上限は、文字以外のトークンのところで調べる（文字だけでノードが増え続けることはない）
        if self.stopped {
            return;
        }
        let mut s = s;
        if self.ignore_lf {
            self.ignore_lf = false;
            if let Some(rest) = s.strip_prefix('\n') {
                if rest.is_empty() {
                    return;
                }
                s = rest;
            }
        }
        // よくある場合（本文の中、テキスト要素の中）は、振り分けを通さずに入れる
        if self.adjusted_tag() < SVG {
            match self.mode {
                Mode::InBody => {
                    self.reconstruct();
                    self.insert_chars(s);
                    if self.frameset_ok && !s.bytes().all(is_ws) {
                        self.frameset_ok = false;
                    }
                    return;
                }
                Mode::Text => return self.insert_chars(s),
                _ => {}
            }
        }
        self.chars_slow(s);
    }

    fn nul(&mut self) {
        if self.begin() {
            self.ignore_lf = false;
            self.process(Tok::Nul);
        }
    }

    fn start_tag(&mut self, tag: Tag) -> Switch {
        if !self.begin() {
            return Switch::None;
        }
        self.ignore_lf = false;
        self.switch = Switch::None;
        // 本文の中の HTML の要素がほとんどなので、振り分けを通さずに処理する
        if self.mode != Mode::InBody || self.adjusted_tag() >= SVG || self.in_body_start(tag) == Reprocess {
            self.process(Tok::Start(tag));
        }
        self.switch
    }

    fn end_tag(&mut self, name: Atom) {
        if self.begin() {
            self.ignore_lf = false;
            if self.mode != Mode::InBody || self.adjusted_tag() >= SVG || self.in_body_end(name) == Reprocess {
                self.process(Tok::End(name));
            }
        }
    }

    fn comment(&mut self, data: &str) {
        if self.begin() {
            self.ignore_lf = false;
            self.process(Tok::Comment(data));
        }
    }

    fn pi(&mut self, target: &str, data: &str) {
        if self.begin() {
            self.ignore_lf = false;
            self.process(Tok::Pi(target, data));
        }
    }

    fn doctype(&mut self, d: DoctypeToken) {
        if self.begin() {
            self.ignore_lf = false;
            self.process(Tok::Doctype(d));
        }
    }

    fn eof(&mut self) {
        if !self.stopped {
            self.process(Tok::Eof);
        }
    }

    fn in_foreign(&self) -> bool {
        self.adjusted().is_some_and(|e| e.tag >= SVG)
    }
}
