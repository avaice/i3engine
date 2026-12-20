// DOM。ノードも属性も文字列も、それぞれ 1 本の Vec に並べて番号で指す

use alloc::string::String;
use alloc::vec::Vec;

use crate::atom::{Atom, Atoms};
use crate::atoms_gen::atom;

mod attrns;
mod docs;
mod flat;
mod mutate;
mod serialize;

pub use attrns::{XLINK_NS, XML_NS, XMLNS_NS};
pub use docs::DocInfo;
pub use mutate::{Changes, DomError};

/// ノードの番号
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(pub(crate) u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// 0 から `Document::len()` の手前までの番号から作る
    pub fn from_index(i: usize) -> NodeId {
        NodeId(i as u32)
    }
}

pub(crate) const NONE: u32 = u32::MAX;
pub(crate) const ROOT: u32 = 0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum NodeKind {
    Document = 0,
    Doctype = 1,
    Element = 2,
    Text = 3,
    Comment = 4,
    ProcessingInstruction = 5,
    /// `<template>` の中身を入れる入れ物
    TemplateContent = 6,
    /// DocumentFragment（`create_fragment` と `parse_fragment` が作る）
    DocumentFragment = 7,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Namespace {
    Html = 0,
    Svg = 1,
    MathMl = 2,
    /// 上の 3 つ以外（createElementNS で作った要素。URI は `namespace_uri`）
    Other = 3,
}

/// 属性の名前空間
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum AttrNamespace {
    None = 0,
    XLink = 1,
    Xml = 2,
    Xmlns = 3,
    /// 上の 4 つ以外（URI と接頭辞は `Attr::ext` が指す `attr_exts`）、または上の名前空間で接頭辞が決まりと違うもの
    Other = 4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuirksMode {
    NoQuirks,
    LimitedQuirks,
    Quirks,
}

/// 属性。値は `Document::attr_value` で取り出す
#[derive(Clone, Copy, Debug)]
pub struct Attr {
    pub name: Atom,
    pub ns: AttrNamespace,
    /// ns が Other のとき、`attr_exts` の番号
    pub(crate) ext: u16,
    pub(crate) start: u32,
    pub(crate) len: u32,
}

/// DOCTYPE の中身
#[derive(Clone, Copy, Debug)]
pub struct Doctype<'a> {
    pub name: &'a str,
    pub public_id: &'a str,
    pub system_id: &'a str,
}

// タグは「アトム | 名前空間 << 30」で持つ。HTML の要素ならアトムの値そのまま
pub(crate) const NS_SHIFT: u32 = 30;
pub(crate) const ATOM_MASK: u32 = (1 << NS_SHIFT) - 1;
pub(crate) const SVG: u32 = 1 << NS_SHIFT;
pub(crate) const MATHML: u32 = 2 << NS_SHIFT;

const KIND_MASK: u32 = 7;
const SLACK: u32 = 1 << 3; // テキストの後ろに予備の領域がある
const OPEN: u32 = 1 << 4; // 解析中、開いている要素のスタックに載っている
const FREE: u32 = 1 << 5; // `free` 済みで、空きリストにつながっている（next が次の空き）
// 要素: カスタム要素として定義済み（:defined）/ フラグメント: shadow root（a が host）
pub(crate) const CUSTOM: u32 = 1 << 6;
pub(crate) const SHADOW: u32 = 1 << 6;
const COUNT_SHIFT: u32 = 8;
pub(crate) const MAX_ATTRS: usize = (1 << 24) - 1;
// 位置を u32 で持つので、文字列の合計はこの大きさまで
const MAX_TEXT: usize = 0xE000_0000;
// これを超えたら解析を打ち切る（1 トークンで足される分の余裕を残す）
pub(crate) const MAX_TEXT_SOFT: usize = 0x8000_0000;

// 32 バイト
#[derive(Clone, Copy)]
#[repr(C)]
struct Node {
    parent: u32,
    first_child: u32,
    last_child: u32,
    prev: u32,
    next: u32,
    meta: u32, // 種類（下位 3 ビット）、フラグ、属性の数や PI の名前の長さ（上位 24 ビット）
    a: u32,    // 要素: タグ / テキスト・コメント・PI: 文字列の位置 / DOCTYPE: doctypes の番号
    b: u32,    // 要素: 属性の位置 / テキスト・コメント・PI: 文字列の長さ
}

const _: () = assert!(size_of::<Node>() == 32 && size_of::<Attr>() == 16);

#[derive(Clone, Copy)]
struct DoctypeData {
    name: (u32, u32),
    public_id: (u32, u32),
    system_id: (u32, u32),
}

/// ホストが要素に渡す状態（フォームなどの状態の擬似クラスの判定に使う）。
/// 一度でも設定された要素では、対応する擬似クラスは属性ではなくこの状態で判定する
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct ElementState(pub u32);

impl ElementState {
    pub const VALID: ElementState = ElementState(1 << 0);
    pub const INVALID: ElementState = ElementState(1 << 1);
    pub const USER_VALID: ElementState = ElementState(1 << 2);
    pub const USER_INVALID: ElementState = ElementState(1 << 3);
    pub const IN_RANGE: ElementState = ElementState(1 << 4);
    pub const OUT_OF_RANGE: ElementState = ElementState(1 << 5);
    pub const CHECKED: ElementState = ElementState(1 << 6);
    pub const INDETERMINATE: ElementState = ElementState(1 << 7);
    pub const DEFAULT: ElementState = ElementState(1 << 8);
    pub const PLACEHOLDER_SHOWN: ElementState = ElementState(1 << 9);
    pub const READ_WRITE: ElementState = ElementState(1 << 10);
    pub const AUTOFILL: ElementState = ElementState(1 << 11);
    pub const MODAL: ElementState = ElementState(1 << 12);
    pub const OPEN: ElementState = ElementState(1 << 13);
    pub const POPOVER_OPEN: ElementState = ElementState(1 << 14);
    pub const DISABLED: ElementState = ElementState(1 << 15);
    pub const REQUIRED: ElementState = ElementState(1 << 16);
    pub const DEFINED: ElementState = ElementState(1 << 17);
    pub const FOCUS_VISIBLE: ElementState = ElementState(1 << 18);
    pub const ENABLED: ElementState = ElementState(1 << 19);
    pub const OPTIONAL: ElementState = ElementState(1 << 20);
    pub const PLAYING: ElementState = ElementState(1 << 21);
    pub const PAUSED: ElementState = ElementState(1 << 22);
    pub const SEEKING: ElementState = ElementState(1 << 23);
    pub const BUFFERING: ElementState = ElementState(1 << 24);
    pub const STALLED: ElementState = ElementState(1 << 25);
    pub const MUTED: ElementState = ElementState(1 << 26);
    pub const VOLUME_LOCKED: ElementState = ElementState(1 << 27);
    pub const FULLSCREEN: ElementState = ElementState(1 << 28);
    pub const PICTURE_IN_PICTURE: ElementState = ElementState(1 << 29);
    /// HTML の directionality の結果（:dir() の判定に使う）
    pub const DIR_LTR: ElementState = ElementState(1 << 30);
    pub const DIR_RTL: ElementState = ElementState(1 << 31);

    pub const fn empty() -> ElementState {
        ElementState(0)
    }
    pub const fn bits(self) -> u32 {
        self.0
    }
    pub const fn contains(self, other: ElementState) -> bool {
        self.0 & other.0 == other.0
    }
}

impl core::ops::BitOr for ElementState {
    type Output = ElementState;
    fn bitor(self, o: ElementState) -> ElementState {
        ElementState(self.0 | o.0)
    }
}

impl core::ops::BitOrAssign for ElementState {
    fn bitor_assign(&mut self, o: ElementState) {
        self.0 |= o.0;
    }
}

/// img が選んだ画像
#[derive(Clone, PartialEq, Debug)]
pub struct ImagePick {
    /// srcset と <picture> から選んだもの（None: src のまま）
    pub url: Option<String>,
    /// 読めた画像の画素の数
    pub natural: Option<(u32, u32)>,
    /// 1 CSS px あたりの画素
    pub density: f64,
    /// 大きさの属性（width, height）を img の代わりに持つ <source> の、その値
    pub size: Option<[Option<String>; 2]>,
}

/// 解析してできた文書
pub struct Document {
    nodes: Vec<Node>,
    attrs: Vec<Attr>,
    text: String,
    doctypes: Vec<DoctypeData>,
    /// 利用者が入力欄に入れた値（ノードの番号, 値）
    user: Vec<(u32, String)>,
    /// 要素の中のスクロールの位置（ノードの番号, (横, 縦)。1/64 px）
    scrolls: Vec<(u32, (i32, i32))>,
    pub(crate) atoms: Atoms,
    pub(crate) quirks: QuirksMode,
    pub(crate) truncated: bool,
    /// スクリプトが動く文書か（`<noscript>` の読み方と書き方が変わる）
    pub(crate) scripting: bool,
    /// 空きノードの先頭（NONE ならなし）
    free_head: u32,
    /// 置き換え・解放で使われなくなった文字列と属性の見積り（大きくなったら詰め直す）
    text_garbage: usize,
    attr_garbage: usize,
    /// 前回の `take_changes` からの変更
    changes: Changes,
    /// id と name の値のハッシュ → 要素（`element_by_id` か `has_named` が初めて呼ばれたときに作り、以後は変更に合わせて直す）
    ids: Option<alloc::collections::BTreeSet<(u64, u32)>>,
    /// shadow host → shadow root
    shadows: alloc::collections::BTreeMap<u32, u32>,
    /// 宣言的に作った shadow root → 設定（1: closed 2: delegatesFocus 4: clonable 8: serializable 16: manual 32: 宣言的のまま）
    shadow_flags: alloc::collections::BTreeMap<u32, u8>,
    /// slot → 割り当てられたノード（ホストが渡す。空なら入れない）と、その逆（ノード → slot, 何番目）
    slotted: alloc::collections::BTreeMap<u32, Vec<u32>>,
    slot_of: alloc::collections::BTreeMap<u32, (u32, u32)>,
    /// 木の根（文書か shadow root）→ adoptedStyleSheets の中身
    adopted: alloc::collections::BTreeMap<u32, Vec<alloc::sync::Arc<str>>>,
    /// 接頭辞か、HTML・SVG・MathML 以外の名前空間をもつ要素 → (名前空間の URI, 接頭辞)。
    /// 名前空間が 3 のときは URI、それ以外は URI を持たない（EMPTY なら null）
    ext_names: alloc::collections::BTreeMap<u32, (Atom, Atom)>,
    /// 属性の (名前空間の URI, 接頭辞)。`Attr::ext` が指す（同じ組は 1 つ）
    attr_exts: Vec<(Atom, Atom)>,
    /// 根以外の文書ノード → 情報（docs.rs）
    docs: alloc::collections::BTreeMap<u32, DocInfo>,
    /// 根の文書のものでないノード → それが属する文書ノード
    owners: alloc::collections::BTreeMap<u32, u32>,
    /// CSSOM で書き換えた `<style>` の中身: ノード → (書き換えたときの元の中身, 書き換えた後の中身)
    sheet_text: alloc::collections::BTreeMap<u32, (String, String)>,
    /// 文書ノード → その template の中身の文書（inert な文書。自分自身を指すものもある）
    inerts: alloc::collections::BTreeMap<u32, u32>,
    /// ホストが渡した要素の状態（設定された要素だけ）
    pub(crate) estates: alloc::collections::BTreeMap<u32, ElementState>,
    /// トップレイヤーの要素（後ろが手前）
    pub(crate) top: Vec<NodeId>,
    /// :state() 用のカスタム状態
    pub(crate) cstates: alloc::collections::BTreeMap<u32, Vec<String>>,
    /// スクリプトのアニメーション（番号の順）
    pub(crate) effects: alloc::collections::BTreeMap<u32, Vec<crate::Effect>>,
    /// img が選んだ画像
    pub(crate) picks: alloc::collections::BTreeMap<u32, ImagePick>,
}

impl Document {
    pub(crate) fn new() -> Document {
        let mut doc = Document {
            nodes: Vec::new(),
            attrs: Vec::new(),
            text: String::new(),
            doctypes: Vec::new(),
            user: Vec::new(),
            scrolls: Vec::new(),
            atoms: Atoms::new(),
            quirks: QuirksMode::NoQuirks,
            truncated: false,
            scripting: false,
            free_head: NONE,
            text_garbage: 0,
            attr_garbage: 0,
            changes: Changes::default(),
            ids: None,
            shadows: alloc::collections::BTreeMap::new(),
            shadow_flags: alloc::collections::BTreeMap::new(),
            slotted: alloc::collections::BTreeMap::new(),
            slot_of: alloc::collections::BTreeMap::new(),
            adopted: alloc::collections::BTreeMap::new(),
            ext_names: alloc::collections::BTreeMap::new(),
            attr_exts: Vec::new(),
            docs: alloc::collections::BTreeMap::new(),
            owners: alloc::collections::BTreeMap::new(),
            sheet_text: alloc::collections::BTreeMap::new(),
            inerts: alloc::collections::BTreeMap::new(),
            estates: alloc::collections::BTreeMap::new(),
            top: Vec::new(),
            cstates: alloc::collections::BTreeMap::new(),
            effects: alloc::collections::BTreeMap::new(),
            picks: alloc::collections::BTreeMap::new(),
        };
        doc.new_node(NodeKind::Document, 0, 0, 0);
        doc
    }

    // ---- 読み取り ----

    /// 文書ノード
    pub fn root(&self) -> NodeId {
        NodeId(ROOT)
    }

    /// ノードの数。番号は 0 からこの数の手前まで
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// CDATA セクションか
    pub fn is_cdata(&self, n: NodeId) -> bool {
        let m = self.nodes[n.0 as usize].meta;
        m & KIND_MASK == NodeKind::Text as u32 && m >> COUNT_SHIFT == 1
    }

    /// CDATA でないテキストか（normalize や wholeText が対象にする Text）
    pub fn is_exclusive_text(&self, n: NodeId) -> bool {
        let m = self.nodes[n.0 as usize].meta;
        m & KIND_MASK == NodeKind::Text as u32 && m >> COUNT_SHIFT != 1
    }

    pub fn kind(&self, n: NodeId) -> NodeKind {
        self.kind_of(n.0)
    }

    pub fn parent(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.nodes[n.index()].parent)
    }

    pub fn first_child(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.nodes[n.index()].first_child)
    }

    pub fn last_child(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.nodes[n.index()].last_child)
    }

    pub fn next_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.nodes[n.index()].next)
    }

    pub fn prev_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.nodes[n.index()].prev)
    }

    /// 子を順にたどる
    pub fn children(&self, n: NodeId) -> Children<'_> {
        Children { doc: self, next: self.nodes[n.index()].first_child }
    }

    /// `root` の子孫を文書順にたどる（`root` 自身と `<template>` の中身は含まない）
    pub fn descendants(&self, root: NodeId) -> Descendants<'_> {
        Descendants { doc: self, root: root.0, next: self.nodes[root.index()].first_child }
    }

    /// 文書順で次のノード。`root` の外へは出ない
    pub fn next_in_tree(&self, n: NodeId, root: NodeId) -> Option<NodeId> {
        self.link(self.next_in_tree_raw(n.0, root.0))
    }

    /// 要素の名前。要素でなければ `Atom::EMPTY`
    pub fn tag(&self, n: NodeId) -> Atom {
        let node = &self.nodes[n.index()];
        if node.meta & KIND_MASK == NodeKind::Element as u32 { Atom(node.a & ATOM_MASK) } else { Atom::EMPTY }
    }

    /// 要素の名前空間
    pub fn namespace(&self, n: NodeId) -> Namespace {
        let node = &self.nodes[n.index()];
        if node.meta & KIND_MASK != NodeKind::Element as u32 {
            return Namespace::Html;
        }
        match node.a >> NS_SHIFT {
            1 => Namespace::Svg,
            2 => Namespace::MathMl,
            3 => Namespace::Other,
            _ => Namespace::Html,
        }
    }

    /// 要素の名前空間の URI（null なら None）
    pub fn namespace_uri(&self, n: NodeId) -> Option<&str> {
        let node = &self.nodes[n.index()];
        if node.meta & KIND_MASK != NodeKind::Element as u32 {
            return None;
        }
        match node.a >> NS_SHIFT {
            0 => Some("http://www.w3.org/1999/xhtml"),
            1 => Some("http://www.w3.org/2000/svg"),
            2 => Some("http://www.w3.org/1998/Math/MathML"),
            _ => self.ext_names.get(&n.0).map(|e| self.atoms.name(e.0)).filter(|s| !s.is_empty()),
        }
    }

    /// 要素の名前空間が HTML・SVG・MathML のどれでもないか
    pub fn is_foreign_ns(&self, n: NodeId) -> bool {
        let node = &self.nodes[n.index()];
        node.meta & KIND_MASK == NodeKind::Element as u32 && node.a >> NS_SHIFT == 3
    }

    /// 要素の接頭辞
    pub fn prefix(&self, n: NodeId) -> Option<&str> {
        if self.ext_names.is_empty() {
            return None;
        }
        self.ext_names.get(&n.0).map(|e| self.atoms.name(e.1)).filter(|s| !s.is_empty())
    }

    /// HTML の要素で、名前が `name` か
    pub fn is_html(&self, n: NodeId, name: Atom) -> bool {
        let node = &self.nodes[n.index()];
        node.meta & KIND_MASK == NodeKind::Element as u32 && node.a == name.0
    }

    /// 要素の属性
    pub fn attrs(&self, n: NodeId) -> &[Attr] {
        self.attrs_of(n.0)
    }

    /// 名前空間なしの属性の値
    pub fn attr(&self, n: NodeId, name: Atom) -> Option<&str> {
        self.attrs_of(n.0).iter().find(|a| a.name == name && a.ns == AttrNamespace::None).map(|a| self.attr_value(a))
    }

    pub fn attr_value(&self, a: &Attr) -> &str {
        self.slice(a.start, a.len)
    }

    /// 利用者が入れた値。入力欄は文字、チェックは "1" か ""、選択肢は選んだ option の番号
    pub fn user_value(&self, n: NodeId) -> Option<&str> {
        self.user.iter().find(|(i, _)| *i == n.0).map(|(_, v)| v.as_str())
    }

    /// 利用者の値を捨てる（dirty でなくする）
    pub fn clear_user_value(&mut self, n: NodeId) {
        let before = self.user.len();
        self.user.retain(|(i, _)| *i != n.0);
        if self.user.len() != before {
            self.note_value(n.0);
        }
    }

    pub fn set_user_value(&mut self, n: NodeId, value: &str) {
        match self.user.iter_mut().find(|(i, _)| *i == n.0) {
            Some((_, v)) if v == value => return,
            Some((_, v)) => {
                v.clear();
                v.push_str(value);
            }
            None => self.user.push((n.0, String::from(value))),
        }
        self.note_value(n.0);
    }

    /// トップレイヤーの何番目か（大きいほど手前）
    pub fn top_layer(&self, n: NodeId) -> Option<usize> {
        self.top.iter().position(|&t| t == n)
    }

    /// トップレイヤーの要素（後ろが手前）
    pub fn top(&self) -> &[NodeId] {
        &self.top
    }

    /// 設定された状態か
    pub fn has_state(&self, n: NodeId, bit: ElementState) -> bool {
        self.estates.get(&n.0).is_some_and(|s| s.contains(bit))
    }

    /// トップレイヤーの要素を決める（後ろが手前）
    pub fn set_top_layer(&mut self, list: &[NodeId]) {
        if self.top == list {
            return;
        }
        let old = core::mem::replace(&mut self.top, list.to_vec());
        for &n in old.iter().chain(list) {
            if old.iter().position(|&t| t == n) != list.iter().position(|&t| t == n) {
                self.note_state(n.0);
            }
        }
    }

    /// チェックボックスとラジオが選ばれているか
    pub fn is_checked(&self, n: NodeId) -> bool {
        use crate::names;
        let ty = self.attr(n, names::TYPE).unwrap_or("");
        if !ty.eq_ignore_ascii_case("checkbox") && !ty.eq_ignore_ascii_case("radio") {
            return false;
        }
        match self.user_value(n) {
            Some(v) => !v.is_empty(),
            None => self.attr(n, names::CHECKED).is_some(),
        }
    }

    /// option が選ばれているか（複数選べる select は、属性だけを見る）
    pub(crate) fn is_selected(&self, n: NodeId) -> bool {
        use crate::names;
        let own = self.attr(n, names::SELECTED).is_some();
        let mut up = self.parent(n);
        if let Some(p) = up.filter(|&p| self.is_html(p, names::OPTGROUP)) {
            up = self.parent(p);
        }
        let Some(select) = up.filter(|&p| self.is_html(p, names::SELECT)) else { return own };
        if self.attr(select, names::MULTIPLE).is_some() {
            return own;
        }
        if let Some(i) = self.user_value(select).and_then(|v| v.parse::<u32>().ok()) {
            return i == n.0;
        }
        // 最後の selected。なければ、メニューの select は使える最初の option
        let options = || self.descendants(select).filter(|&o| self.is_html(o, names::OPTION));
        match options().filter(|&o| self.attr(o, names::SELECTED).is_some()).last() {
            Some(o) => o == n,
            None => self.listbox_rows(select).is_none() && options().find(|&o| !self.is_disabled(o)) == Some(n),
        }
    }

    /// 部品が使えなくなっているか（祖先の fieldset と optgroup を含む）
    pub fn is_disabled(&self, n: NodeId) -> bool {
        use crate::names;
        if self.attr(n, names::DISABLED).is_some() {
            return true;
        }
        if self.is_html(n, names::OPTION) {
            return self.parent(n).is_some_and(|p| self.is_html(p, names::OPTGROUP) && self.attr(p, names::DISABLED).is_some());
        }
        if self.is_html(n, names::OPTGROUP) {
            return false;
        }
        let (mut at, mut up) = (n, self.parent(n));
        while let Some(p) = up {
            if self.is_html(p, names::FIELDSET) && self.attr(p, names::DISABLED).is_some() {
                // 最初の legend の中は使える
                let legend = self.children(p).find(|&c| self.is_html(c, names::LEGEND));
                if legend != Some(at) {
                    return true;
                }
            }
            (at, up) = (p, self.parent(p));
        }
        false
    }

    /// 入力欄の値が空か
    pub(crate) fn is_blank(&self, n: NodeId) -> bool {
        use crate::names;
        match self.user_value(n) {
            Some(v) => v.is_empty(),
            None if self.is_html(n, names::TEXTAREA) => self.children(n).all(|c| self.kind(c) != NodeKind::Text || self.text(c).is_empty()),
            None => self.attr(n, names::VALUE).is_none_or(str::is_empty),
        }
    }

    /// 要素の中のスクロールの位置（横, 縦。1/64 px）
    pub fn scroll_offset(&self, n: NodeId) -> (i32, i32) {
        self.scrolls.iter().find(|(i, _)| *i == n.0).map_or((0, 0), |&(_, at)| at)
    }

    /// 一覧で出す select（multiple か、size が 2 以上）の、見せる行の数。ほかは None
    pub fn listbox_rows(&self, n: NodeId) -> Option<u32> {
        let size = self.attr(n, crate::names::SIZE).and_then(|v| v.trim().parse::<u32>().ok()).filter(|&v| v > 0);
        let multiple = self.attr(n, crate::names::MULTIPLE).is_some();
        match size {
            Some(v) if v > 1 || multiple => Some(v.min(1000)),
            None if multiple => Some(4),
            _ => None,
        }
    }

    pub fn set_scroll_offset(&mut self, n: NodeId, at: (i32, i32)) {
        match self.scrolls.iter_mut().find(|(i, _)| *i == n.0) {
            Some((_, old)) if *old == at => return,
            Some((_, old)) => *old = at,
            None if at == (0, 0) => return,
            None => self.scrolls.push((n.0, at)),
        }
        self.note_value(n.0);
    }

    /// テキスト・コメント・処理命令の中身
    pub fn text(&self, n: NodeId) -> &str {
        let node = &self.nodes[n.index()];
        match self.kind_of(n.0) {
            NodeKind::Text | NodeKind::Comment => self.slice(node.a, node.b),
            NodeKind::ProcessingInstruction => {
                let target = node.meta >> COUNT_SHIFT;
                self.slice(node.a + target, node.b.saturating_sub(target))
            }
            _ => "",
        }
    }

    /// 処理命令の名前
    pub fn pi_target(&self, n: NodeId) -> &str {
        let node = &self.nodes[n.index()];
        if self.kind_of(n.0) == NodeKind::ProcessingInstruction {
            self.slice(node.a, node.meta >> COUNT_SHIFT)
        } else {
            ""
        }
    }

    pub fn doctype(&self, n: NodeId) -> Option<Doctype<'_>> {
        if self.kind_of(n.0) != NodeKind::Doctype {
            return None;
        }
        let d = self.doctypes.get(self.nodes[n.index()].a as usize)?;
        Some(Doctype {
            name: self.slice(d.name.0, d.name.1),
            public_id: self.slice(d.public_id.0, d.public_id.1),
            system_id: self.slice(d.system_id.0, d.system_id.1),
        })
    }

    /// `<template>` の中身を入れたノード
    pub fn template_content(&self, n: NodeId) -> Option<NodeId> {
        let c = self.template_content_raw(n.0);
        if c == NONE { None } else { Some(NodeId(c)) }
    }

    pub fn quirks_mode(&self) -> QuirksMode {
        self.quirks
    }

    /// ノード数の上限に達して、途中で解析を打ち切ったか
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// アトムと名前の対応表
    pub fn atoms(&self) -> &Atoms {
        &self.atoms
    }

    /// 確保しているメモリ量（バイト）
    pub fn memory(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
            + self.attrs.capacity() * size_of::<Attr>()
            + self.text.capacity()
            + self.doctypes.capacity() * size_of::<DoctypeData>()
            + self.atoms.memory()
    }

    /// 内訳: (属性の数, 文字列バッファのバイト数)
    pub fn stats(&self) -> (usize, usize) {
        (self.attrs.len(), self.text.len())
    }

    fn link(&self, v: u32) -> Option<NodeId> {
        if v == NONE { None } else { Some(NodeId(v)) }
    }

    fn slice(&self, start: u32, len: u32) -> &str {
        self.text.get(start as usize..start as usize + len as usize).unwrap_or("")
    }

    // ---- ツリー構築から使う ----

    #[inline]
    pub(crate) fn kind_of(&self, n: u32) -> NodeKind {
        match self.nodes[n as usize].meta & KIND_MASK {
            0 => NodeKind::Document,
            1 => NodeKind::Doctype,
            2 => NodeKind::Element,
            3 => NodeKind::Text,
            4 => NodeKind::Comment,
            5 => NodeKind::ProcessingInstruction,
            6 => NodeKind::TemplateContent,
            _ => NodeKind::DocumentFragment,
        }
    }

    #[inline]
    pub(crate) fn is_open(&self, n: u32) -> bool {
        self.nodes[n as usize].meta & OPEN != 0
    }

    #[inline]
    pub(crate) fn set_open(&mut self, n: u32, open: bool) {
        let meta = &mut self.nodes[n as usize].meta;
        *meta = if open { *meta | OPEN } else { *meta & !OPEN };
    }

    #[inline]
    pub(crate) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    #[inline]
    pub(crate) fn text_len(&self) -> usize {
        self.text.len()
    }

    #[inline]
    pub(crate) fn first_child_of(&self, n: u32) -> u32 {
        self.nodes[n as usize].first_child
    }

    pub(crate) fn parent_of(&self, n: u32) -> u32 {
        self.nodes[n as usize].parent
    }

    #[inline]
    pub(crate) fn next_of(&self, n: u32) -> u32 {
        self.nodes[n as usize].next
    }

    #[inline]
    pub(crate) fn prev_of(&self, n: u32) -> u32 {
        self.nodes[n as usize].prev
    }

    #[inline]
    pub(crate) fn first_child_raw(&self, n: u32) -> u32 {
        self.nodes[n as usize].first_child
    }

    #[inline]
    pub(crate) fn tag_of(&self, n: u32) -> u32 {
        self.nodes[n as usize].a
    }

    pub(crate) fn attrs_of(&self, n: u32) -> &[Attr] {
        let node = &self.nodes[n as usize];
        if node.meta & KIND_MASK != NodeKind::Element as u32 {
            return &[];
        }
        let start = node.b as usize;
        self.attrs.get(start..start + (node.meta >> COUNT_SHIFT) as usize).unwrap_or(&[])
    }

    // <template> の中身は、要素のすぐ次の番号に作ってある
    pub(crate) fn template_content_raw(&self, n: u32) -> u32 {
        if self.nodes[n as usize].a == atom::TEMPLATE.0 && self.kind_of(n) == NodeKind::Element { n + 1 } else { NONE }
    }

    pub(crate) fn next_in_tree_raw(&self, mut n: u32, root: u32) -> u32 {
        let first = self.nodes[n as usize].first_child;
        if first != NONE {
            return first;
        }
        while n != root && n != NONE {
            let node = &self.nodes[n as usize];
            if node.next != NONE {
                return node.next;
            }
            n = node.parent;
        }
        NONE
    }

    /// これから来る入力に要る領域を取っておく（伸ばすたびの写し直しを減らす）。
    /// `tags` は入力に含まれる「<」の数、`bytes` は入力のバイト数。
    /// ノードは「<」1 つにつき 1 個強（要素と、その間のテキスト）、文字列は入力の 6〜7 割になるのがふつう。
    /// 足りなければ Vec が倍々に伸ばす
    pub(crate) fn reserve(&mut self, tags: usize, bytes: usize) {
        self.nodes.reserve(tags + tags / 4);
        self.attrs.reserve(tags / 2);
        self.text.reserve(bytes / 4 * 3);
    }

    /// 余分に確保している領域を返す
    pub fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
        self.attrs.shrink_to_fit();
        self.text.shrink_to_fit();
    }

    #[inline]
    fn new_node(&mut self, kind: NodeKind, extra: u32, a: u32, b: u32) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            parent: NONE,
            first_child: NONE,
            last_child: NONE,
            prev: NONE,
            next: NONE,
            meta: kind as u32 | extra << COUNT_SHIFT,
            a,
            b,
        });
        id
    }

    // 文字列を足して位置を返す。上限を超えるなら足さない
    fn push_str(&mut self, s: &str) -> (u32, u32) {
        if self.text.len() + s.len() > MAX_TEXT {
            self.truncated = true;
            return (self.text.len() as u32, 0);
        }
        let start = self.text.len() as u32;
        self.text.push_str(s);
        (start, s.len() as u32)
    }

    /// トークンの属性（値は `values` の中の範囲）を写して、(位置, 数) を返す
    pub(crate) fn push_attrs(&mut self, attrs: &[crate::tokenizer::AttrToken], values: &str) -> (u32, u32) {
        if attrs.is_empty() {
            return (0, 0);
        }
        let first = self.attrs.len() as u32;
        for a in attrs.iter().take(MAX_ATTRS) {
            let v = values.get(a.start as usize..a.start as usize + a.len as usize).unwrap_or("");
            let (start, len) = self.push_str(v);
            self.attrs.push(Attr { name: a.name, ns: AttrNamespace::None, ext: 0, start, len });
        }
        (first, self.attrs.len() as u32 - first)
    }

    /// 既にある属性の並びを写す（書式要素を作り直すとき。値の文字列は共有する）
    pub(crate) fn clone_attrs(&mut self, from: u32) -> (u32, u32) {
        let node = &self.nodes[from as usize];
        let (s, n) = (node.b as usize, (node.meta >> COUNT_SHIFT) as usize);
        if n == 0 || node.meta & KIND_MASK != NodeKind::Element as u32 {
            return (0, 0);
        }
        let start = self.attrs.len() as u32;
        self.attrs.extend_from_within(s..s + n);
        (start, n as u32)
    }

    pub(crate) fn attrs_mut(&mut self, start: u32, count: u32) -> &mut [Attr] {
        &mut self.attrs[start as usize..(start + count) as usize]
    }

    pub(crate) fn new_element(&mut self, tag: u32, attrs: (u32, u32)) -> u32 {
        let id = self.new_node(NodeKind::Element, attrs.1, tag, attrs.0);
        if tag == atom::TEMPLATE.0 {
            let content = self.new_node(NodeKind::TemplateContent, 0, 0, 0);
            self.nodes[content as usize].parent = id;
        }
        id
    }

    pub(crate) fn new_comment(&mut self, data: &str) -> u32 {
        let (start, len) = self.push_str(data);
        self.new_node(NodeKind::Comment, 0, start, len)
    }

    pub(crate) fn new_pi(&mut self, target: &str, data: &str) -> u32 {
        let (start, tlen) = self.push_str(target);
        let (_, dlen) = self.push_str(data);
        self.new_node(NodeKind::ProcessingInstruction, tlen.min(MAX_ATTRS as u32), start, tlen + dlen)
    }

    pub(crate) fn new_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> u32 {
        let d = DoctypeData {
            name: self.push_str(name),
            public_id: self.push_str(public_id),
            system_id: self.push_str(system_id),
        };
        self.doctypes.push(d);
        self.new_node(NodeKind::Doctype, 0, self.doctypes.len() as u32 - 1, 0)
    }

    /// `child` を `parent` の最後の子にする（`child` はどこにもつながっていないこと）
    #[inline]
    pub(crate) fn append(&mut self, parent: u32, child: u32) {
        let last = self.nodes[parent as usize].last_child;
        {
            let c = &mut self.nodes[child as usize];
            c.parent = parent;
            c.prev = last;
            c.next = NONE;
        }
        if last == NONE {
            self.nodes[parent as usize].first_child = child;
        } else {
            self.nodes[last as usize].next = child;
        }
        self.nodes[parent as usize].last_child = child;
    }

    /// `child` を `parent` の子 `before` の直前に入れる。`before` が NONE なら最後
    pub(crate) fn insert(&mut self, parent: u32, before: u32, child: u32) {
        if before == NONE || self.nodes[before as usize].parent != parent {
            return self.append(parent, child);
        }
        let prev = self.nodes[before as usize].prev;
        {
            let c = &mut self.nodes[child as usize];
            c.parent = parent;
            c.prev = prev;
            c.next = before;
        }
        self.nodes[before as usize].prev = child;
        if prev == NONE {
            self.nodes[parent as usize].first_child = child;
        } else {
            self.nodes[prev as usize].next = child;
        }
    }

    /// 親から外す
    pub(crate) fn detach(&mut self, child: u32) {
        let Node { parent, prev, next, .. } = self.nodes[child as usize];
        if parent == NONE {
            return;
        }
        if !self.slotted.is_empty() {
            self.unslot(child);
        }
        if prev == NONE {
            self.nodes[parent as usize].first_child = next;
        } else {
            self.nodes[prev as usize].next = next;
        }
        if next == NONE {
            self.nodes[parent as usize].last_child = prev;
        } else {
            self.nodes[next as usize].prev = prev;
        }
        let c = &mut self.nodes[child as usize];
        c.parent = NONE;
        c.prev = NONE;
        c.next = NONE;
    }

    /// `from` の子をすべて `to` の最後へ移す
    pub(crate) fn move_children(&mut self, from: u32, to: u32) {
        let first = self.nodes[from as usize].first_child;
        if first == NONE || from == to {
            return;
        }
        let last = self.nodes[from as usize].last_child;
        let mut c = first;
        while c != NONE {
            self.nodes[c as usize].parent = to;
            c = self.nodes[c as usize].next;
        }
        let to_last = self.nodes[to as usize].last_child;
        if to_last == NONE {
            self.nodes[to as usize].first_child = first;
        } else {
            self.nodes[to_last as usize].next = first;
            self.nodes[first as usize].prev = to_last;
        }
        self.nodes[to as usize].last_child = last;
        let f = &mut self.nodes[from as usize];
        f.first_child = NONE;
        f.last_child = NONE;
    }

    /// 文字を入れる。入れる場所の直前がテキストならそこへ足し、なければテキストノードを作る
    #[inline]
    pub(crate) fn insert_text(&mut self, parent: u32, before: u32, s: &str) {
        let prev = if before == NONE {
            self.nodes[parent as usize].last_child
        } else if self.nodes[before as usize].parent == parent {
            self.nodes[before as usize].prev
        } else {
            return;
        };
        if prev != NONE && self.nodes[prev as usize].meta & KIND_MASK == NodeKind::Text as u32 {
            return self.extend_text(prev, s);
        }
        if self.nodes[parent as usize].meta & KIND_MASK == NodeKind::Document as u32 {
            return;
        }
        let (start, len) = self.push_str(s);
        if before == NONE {
            self.push_child(parent, NodeKind::Text as u32, start, len);
        } else {
            let id = self.new_node(NodeKind::Text, 0, start, len);
            self.insert(parent, before, id);
        }
    }

    // ノードを作って、`parent` の最後の子にする
    #[inline]
    fn push_child(&mut self, parent: u32, meta: u32, a: u32, b: u32) -> u32 {
        let id = self.nodes.len() as u32;
        let p = &mut self.nodes[parent as usize];
        let last = p.last_child;
        p.last_child = id;
        if last == NONE {
            p.first_child = id;
        } else {
            self.nodes[last as usize].next = id;
        }
        self.nodes.push(Node { parent, first_child: NONE, last_child: NONE, prev: last, next: NONE, meta, a, b });
        id
    }

    /// 要素を作って `parent` の最後の子にし、開いている印をつける
    #[inline]
    pub(crate) fn push_element(&mut self, parent: u32, tag: u32, attrs: (u32, u32)) -> u32 {
        let id = self.push_child(parent, NodeKind::Element as u32 | OPEN | attrs.1 << COUNT_SHIFT, tag, attrs.0);
        if tag == atom::TEMPLATE.0 {
            let content = self.new_node(NodeKind::TemplateContent, 0, 0, 0);
            self.nodes[content as usize].parent = id;
        }
        id
    }

    fn extend_text(&mut self, id: u32, s: &str) {
        if self.text.len() + s.len() > MAX_TEXT {
            self.truncated = true;
            return;
        }
        let node = &mut self.nodes[id as usize];
        let (start, len) = (node.a as usize, node.b as usize);
        let end = start + len;
        if end == self.text.len() {
            // バッファの末尾にあるので、そのまま伸ばせる
            self.text.push_str(s);
            node.b += s.len() as u32;
            node.meta &= !SLACK;
            return;
        }
        let new_len = len + s.len();
        if node.meta & SLACK != 0 && new_len <= len.next_power_of_two() {
            node.b = new_len as u32;
            self.text.replace_range(end..end + s.len(), s);
            return;
        }
        // 末尾へ引っ越す。繰り返し伸ばされても写す量が増えないように、倍の領域を取っておく
        let cap = new_len.next_power_of_two();
        if self.text.len() + cap > MAX_TEXT {
            self.truncated = true;
            return;
        }
        node.a = self.text.len() as u32;
        node.b = new_len as u32;
        node.meta |= SLACK;
        self.text.reserve(cap);
        self.text.extend_from_within(start..end);
        self.text.push_str(s);
        self.text.extend(core::iter::repeat_n('\0', cap - new_len));
    }

    /// 要素にまだない属性だけを足す（2 つ目の `<html>` `<body>` の属性）
    pub(crate) fn add_missing_attrs(&mut self, n: u32, attrs: &[crate::tokenizer::AttrToken], values: &str) {
        const LIMIT: usize = 256; // 繰り返し足されても時間がかからないようにする
        let old = self.attrs_of(n);
        let (old_start, old_len) = (self.nodes[n as usize].b as usize, old.len());
        let missing = |a: &&crate::tokenizer::AttrToken| !old.iter().any(|o| o.name == a.name);
        if old_len >= LIMIT || !attrs.iter().any(|a| missing(&a)) {
            return;
        }
        let add: Vec<crate::tokenizer::AttrToken> =
            attrs.iter().filter(missing).take(LIMIT - old_len).copied().collect();
        let start = self.attrs.len();
        self.attrs.extend_from_within(old_start..old_start + old_len);
        for a in &add {
            let v = values.get(a.start as usize..a.start as usize + a.len as usize).unwrap_or("");
            let (vs, vl) = self.push_str(v);
            self.attrs.push(Attr { name: a.name, ns: AttrNamespace::None, ext: 0, start: vs, len: vl });
        }
        let node = &mut self.nodes[n as usize];
        node.b = start as u32;
        node.meta = (node.meta & 0xFF) | ((self.attrs.len() - start) as u32) << COUNT_SHIFT;
    }
}

pub struct Children<'a> {
    doc: &'a Document,
    next: u32,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        if self.next == NONE {
            return None;
        }
        let n = self.next;
        self.next = self.doc.nodes[n as usize].next;
        Some(NodeId(n))
    }
}

pub struct Descendants<'a> {
    doc: &'a Document,
    root: u32,
    next: u32,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        if self.next == NONE {
            return None;
        }
        let n = self.next;
        self.next = self.doc.next_in_tree_raw(n, self.root);
        Some(NodeId(n))
    }
}
