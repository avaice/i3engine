// スタイルシート: 規則の構造を読み取って保存する

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::props::{Decl, DeclParser, Names, Unsupported, property_code};
use super::registered::{self, Registered};
use super::selector::{Comp, NO_LIST, Namespaces, SelParser, Selectors, namespace_of};
use super::style::Arena;
use super::syntax::{self, Item, Mode, Texts, next, skip_ws, trim};
use super::token::{Tk, Tokens};
use super::value::{CalcOp, lower_atom};
use crate::atom::{Atom, Atoms};
use crate::atoms_gen::atom as k;
use crate::dom::NodeId;

pub(crate) const NONE: u32 = u32::MAX;

/// スタイルシートの出どころ
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    /// ブラウザが持つ既定のスタイル
    UserAgent,
    /// ページのスタイル
    Author,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SheetId(pub(crate) u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImportId(pub(crate) u32);

#[derive(Clone, Copy, Debug)]
pub(crate) enum RuleKind {
    Style {
        selectors: u32,
        block: u32,
    },
    /// query は texts の番号
    Media {
        query: u32,
    },
    Supports {
        ok: bool,
    },
    /// query は texts の番号
    Container {
        query: u32,
    },
    Layer {
        layer: u32,
    },
    /// @layer a, b; （layer_names の範囲）
    LayerNames {
        first: u32,
        count: u32,
    },
    Import {
        import: u32,
    },
    /// @property（registered の番号）
    Property {
        index: u32,
    },
    Keyframes {
        index: u32,
    },
    /// @scope（scope_rules の番号）
    Scope {
        index: u32,
    },
    /// 中身を使わない規則
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rule {
    pub kind: RuleKind,
    /// 外側の規則（rules の番号）。なければ NONE
    pub parent: u32,
}

/// @keyframes。frames の中の範囲
#[derive(Clone, Copy)]
pub(crate) struct Keyframes {
    pub name: u32,
    pub frames: (u32, u32),
}

/// 位置（0〜65536）と宣言ブロック
#[derive(Clone, Copy)]
pub(crate) struct Keyframe {
    pub offset: i32,
    pub block: u32,
}

/// 宣言ブロック。decls の中で、ふつうの宣言、!important の宣言の順に並ぶ
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    pub start: u32,
    pub normal: u32,
    pub important: u32,
}

/// @scope の範囲（セレクタの並び。なければ NO_LIST）
#[derive(Clone, Copy)]
pub(crate) struct ScopeRule {
    /// 範囲の根。なければ、スタイルシートを持つ要素の親
    pub start: u32,
    /// 範囲の外になる要素
    pub end: u32,
}

pub(crate) struct Layer {
    pub parent: u32,
}

pub(crate) struct ImportRule {
    pub url: u32,
    pub media: u32,
    pub supports: bool,
    /// 取り込み先のレイヤー（なければ NONE）
    pub layer: u32,
    /// 取り込んだシート（まだなら NONE）
    pub sheet: u32,
    pub from: u32,
}

pub(crate) struct Sheet {
    pub origin: Origin,
    pub rules: (u32, u32),
    /// <link media> <style media> の条件（texts の番号。なければ NONE）
    pub media: u32,
    pub layer: u32,
    /// 当てる木の範囲（`SCOPE_ANY` ならすべての木）
    pub scope: u16,
    /// `<style>` などの要素。なければ NONE
    pub owner: u32,
}

/// すべての木に当てる（UA のスタイルシート）
pub(crate) const SCOPE_ANY: u16 = u16::MAX;
/// どのスタイルシートも当てない shadow の木
pub(crate) const SCOPE_NONE: u16 = u16::MAX - 1;

/// @import の内容
pub struct Import<'a> {
    pub id: ImportId,
    /// 書かれていたままの URL（解決は呼び出し側）
    pub url: &'a str,
    /// すでに中身を渡したか
    pub loaded: bool,
}

/// @font-face の 1 項目（名前と、書かれていたままの値）
pub struct Descriptor<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

/// 当てているスタイルシートの一覧（前の計算の後に、何が変わったかを調べる）
pub(crate) struct SheetList {
    of: u32,
    /// 当てる順のシートと、その範囲
    top: Vec<(u32, u16)>,
    imported: usize,
    scopes: BTreeMap<u32, u16>,
    pub(crate) atoms: usize,
}

impl SheetList {
    // 範囲ごとのシートの並び
    fn by_scope(&self) -> BTreeMap<u16, Vec<u32>> {
        let mut m: BTreeMap<u16, Vec<u32>> = BTreeMap::new();
        for &(id, scope) in &self.top {
            m.entry(scope).or_default().push(id);
        }
        m
    }
}

/// スタイルシートの集まり。同じ文書に当てるものを、当てる順に足していく
pub struct StyleSheets {
    id: u32,
    pub(crate) atoms: Atoms,
    pub(crate) texts: Texts,
    pub(crate) selectors: Selectors,
    pub(crate) decls: Vec<Decl>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) rules: Vec<Rule>,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) top: Vec<u32>,
    pub(crate) layers: Vec<Layer>,
    // (親, 名前) → レイヤー
    layer_index: BTreeMap<(u32, u32), u32>,
    pub(crate) layer_names: Vec<u32>,
    /// @scope の範囲
    pub(crate) scope_rules: Vec<ScopeRule>,
    /// @scope の中の規則の parent（:scope だけの並び）。まだなければ NO_LIST
    scoped: u32,
    pub(crate) imports: Vec<ImportRule>,
    pub(crate) registered: Vec<Registered>,
    font_faces: Vec<(u32, u32)>,
    descriptors: Vec<(u32, u32)>,
    pub(crate) keyframes: Vec<Keyframes>,
    pub(crate) frames: Vec<Keyframe>,
    unsupported: Unsupported,
    skipped_rules: BTreeMap<String, u32>,
    /// cqw などの単位を使うか
    pub(crate) cq: bool,
    invalid_selectors: u32,
    removed_rules: usize,
    /// shadow root → 当てるスタイルシートの範囲（`set_scopes`）
    pub(crate) scopes: BTreeMap<u32, u16>,
    scratch: Arena,
    ops: Vec<CalcOp>,
    tk: Tokens,
    /// quirks モードの文書のもの
    pub(crate) quirks: bool,
}

struct SheetNames<'a>(&'a mut Atoms);

impl Names for SheetNames<'_> {
    fn custom(&mut self, name: &str) -> u32 {
        self.0.intern(name.as_bytes()).as_u32()
    }
}

// 一度にトークンにする数の目安（最上位の規則の切れ目まで読むので、これを超えることがある）
const CHUNK_TOKENS: usize = 16 * 1024;

// かたまりをまたいで持つ、スタイルシート全体の状態
struct Chunked {
    ns: Namespaces,
    imports_ok: bool,
}

// 読んでいる途中のブロック
struct Ctx {
    end: usize,
    mode: Mode,
    rule: u32,
    /// スタイル規則の中なら、そのセレクタ（`&` が指すもの）
    selectors: u32,
    layer: u32,
    /// 宣言を受け取る規則（まだブロックを持たないスタイル規則）。なければ NONE
    target: u32,
    normal: Vec<Decl>,
    important: Vec<Decl>,
}

impl Default for StyleSheets {
    fn default() -> StyleSheets {
        StyleSheets::new()
    }
}

impl StyleSheets {
    /// 空の集まり。UA のスタイルシートは入っていない（`with_ua` を使う）
    pub fn new() -> StyleSheets {
        StyleSheets {
            id: NEXT_ID.fetch_add(1, Relaxed),
            atoms: Atoms::new(),
            texts: Texts::new(),
            selectors: Selectors::new(),
            decls: Vec::new(),
            // 0 番は空のブロック
            blocks: alloc::vec![Block { start: 0, normal: 0, important: 0 }],
            rules: Vec::new(),
            sheets: Vec::new(),
            top: Vec::new(),
            layers: Vec::new(),
            layer_index: BTreeMap::new(),
            layer_names: Vec::new(),
            scope_rules: Vec::new(),
            scoped: NO_LIST,
            imports: Vec::new(),
            registered: Vec::new(),
            font_faces: Vec::new(),
            descriptors: Vec::new(),
            keyframes: Vec::new(),
            frames: Vec::new(),
            unsupported: Unsupported::default(),
            skipped_rules: BTreeMap::new(),
            cq: false,
            invalid_selectors: 0,
            removed_rules: 0,
            scopes: BTreeMap::new(),
            scratch: Arena::new(),
            ops: Vec::new(),
            tk: Tokens::new(),
            quirks: false,
        }
    }

    /// HTML の既定のスタイル（UA スタイルシート）を入れた集まり
    pub fn with_ua() -> StyleSheets {
        let mut s = StyleSheets::new();
        s.add(super::ua::UA_CSS, Origin::UserAgent, None);
        s
    }

    /// 文書のための集まり。quirks モードなら、そのための既定のスタイルと書き方も使う
    pub fn for_doc(doc: &crate::Document) -> StyleSheets {
        let mut s = StyleSheets::with_ua();
        if doc.quirks_mode() == crate::QuirksMode::Quirks {
            s.add(super::ua::QUIRKS_CSS, Origin::UserAgent, None);
            s.quirks = true;
        }
        s
    }

    /// スタイルシートを足す。media は `<link media>` や `<style media>` の値
    pub fn add(&mut self, css: &str, origin: Origin, media: Option<&str>) -> SheetId {
        let id = self.parse(css, origin, NONE);
        self.cq |= css.contains("cq");
        if let Some(m) = media.filter(|m| !m.trim().is_empty()) {
            self.sheets[id as usize].media = self.texts.add(m);
        }
        self.top.push(id);
        SheetId(id)
    }

    /// スタイルシートを `before` の直前に足す（None なら最後。`<style>` を途中に入れたときなど）
    pub fn insert(&mut self, before: Option<SheetId>, css: &str, origin: Origin, media: Option<&str>) -> SheetId {
        let id = self.add(css, origin, media);
        if let Some(i) = before.and_then(|b| self.top.iter().position(|&t| t == b.0)) {
            self.top.pop();
            self.top.insert(i, id.0);
        }
        id
    }

    /// スタイルシートを当てる木の範囲を決める（0 は文書。shadow の木の範囲は `set_scopes` で決める）
    pub fn set_scope(&mut self, id: SheetId, scope: u16) {
        self.sheets[id.0 as usize].scope = scope;
    }

    /// スタイルシートを持つ要素（範囲の根を書かない @scope の基準になる）
    pub fn set_owner(&mut self, id: SheetId, node: NodeId) {
        self.sheets[id.0 as usize].owner = node.0;
    }

    /// shadow root ごとの範囲。ここにない shadow の木には、UA のスタイルシートだけを当てる
    pub fn set_scopes(&mut self, scopes: impl IntoIterator<Item = (NodeId, u16)>) {
        self.scopes = scopes.into_iter().map(|(n, s)| (n.0, s)).collect();
    }

    pub(crate) fn sheet_list(&self) -> SheetList {
        SheetList {
            of: self.id,
            top: self.top.iter().map(|&id| (id, self.sheets[id as usize].scope)).collect(),
            imported: self.imports.iter().filter(|im| im.sheet != NONE).count(),
            scopes: self.scopes.clone(),
            atoms: self.atoms.len(),
        }
    }

    /// `old` の後の変更が、shadow の木の中だけに響くなら、当てるシートの変わった shadow root を返す
    pub(crate) fn changed_roots(&self, old: &SheetList) -> Option<Vec<u32>> {
        let now = self.sheet_list();
        if (old.of, old.imported) != (now.of, now.imported) {
            return None;
        }
        // 範囲の根を書かない @scope は、シートを持つ要素を動かしただけでも、当てる範囲が変わる
        if self.scope_rules.iter().any(|r| r.start == NO_LIST) {
            return None;
        }
        let (before, after) = (old.by_scope(), now.by_scope());
        let empty = Vec::new();
        let same = |a: &u16, b: &u16| before.get(a).unwrap_or(&empty) == after.get(b).unwrap_or(&empty);
        if !same(&0, &0) || !same(&SCOPE_ANY, &SCOPE_ANY) {
            return None;
        }
        // @layer や @keyframes のように、ほかの規則の効き方を変えうるものがないこと
        let local = |id: u32| {
            let sheet = &self.sheets[id as usize];
            let rules = &self.rules[sheet.rules.0 as usize..sheet.rules.1 as usize];
            sheet.layer == NONE
                && rules.iter().all(|r| {
                    matches!(r.kind, RuleKind::Style { .. } | RuleKind::Media { .. } | RuleKind::Supports { .. } | RuleKind::Scope { .. } | RuleKind::Other)
                })
        };
        let (was, is): (BTreeSet<_>, BTreeSet<_>) = (old.top.iter().collect(), now.top.iter().collect());
        if !was.symmetric_difference(&is).all(|s| local(s.0)) {
            return None;
        }
        let scope = |list: &SheetList, root: u32| list.scopes.get(&root).copied().unwrap_or(SCOPE_NONE);
        let mut roots: Vec<u32> = old.scopes.keys().chain(now.scopes.keys()).copied().collect();
        roots.sort_unstable();
        roots.dedup();
        // (前の範囲, 今の範囲) → 当てるシートが変わるか
        let mut changed: BTreeMap<(u16, u16), bool> = BTreeMap::new();
        for &r in &roots {
            changed.entry((scope(old, r), scope(&now, r))).or_insert_with_key(|(a, b)| !same(a, b));
        }
        // シートに増減がなくても、当てるものを替えると、同じ名前の @keyframes の中身が変わりうる
        let ids: BTreeSet<u32> = (changed.iter().filter(|c| *c.1))
            .flat_map(|(k, _)| before.get(&k.0).into_iter().chain(after.get(&k.1)).flatten().copied())
            .collect();
        if !ids.into_iter().all(local) {
            return None;
        }
        roots.retain(|&r| changed[&(scope(old, r), scope(&now, r))]);
        Some(roots)
    }

    /// 足したスタイルシートを外す（`<style>` を消した・中身を変えたときなど）。
    /// 解析済みの中身はメモリに残るので、外した量が多くなったら作り直すこと（`removed_rules`）
    pub fn remove(&mut self, id: SheetId) -> bool {
        let Some(i) = self.top.iter().position(|&t| t == id.0) else { return false };
        self.top.remove(i);
        let r = self.sheets[id.0 as usize].rules;
        self.removed_rules += (r.1 - r.0) as usize;
        true
    }

    /// `remove` で外したスタイルシートの規則の数（@import したものは数えない）
    pub fn removed_rules(&self) -> usize {
        self.removed_rules
    }

    /// @import の一覧。入れ子の @import も、取り込んだ後に現れる
    pub fn imports(&self) -> impl Iterator<Item = Import<'_>> {
        self.imports.iter().enumerate().map(|(i, im)| Import {
            id: ImportId(i as u32),
            url: self.texts.get(im.url),
            loaded: im.sheet != NONE,
        })
    }

    /// @import されたスタイルシートの中身を渡す
    pub fn add_import(&mut self, import: ImportId, css: &str) -> Option<SheetId> {
        let im = self.imports.get(import.0 as usize)?;
        if im.sheet != NONE {
            return None;
        }
        let (origin, layer) = (self.sheets[im.from as usize].origin, im.layer);
        let base = if layer != NONE { layer } else { self.sheets[im.from as usize].layer };
        let id = self.parse(css, origin, base);
        self.cq |= css.contains("cq");
        self.sheets[id as usize].scope = self.sheets[self.imports[import.0 as usize].from as usize].scope;
        self.sheets[id as usize].owner = self.sheets[self.imports[import.0 as usize].from as usize].owner;
        self.imports[import.0 as usize].sheet = id;
        Some(SheetId(id))
    }

    /// @font-face の規則ごとの項目
    pub fn font_faces(&self) -> impl Iterator<Item = impl Iterator<Item = Descriptor<'_>>> {
        self.font_faces.iter().map(move |&(start, n)| {
            self.descriptors[start as usize..(start + n) as usize]
                .iter()
                .map(move |&(name, value)| Descriptor { name: self.texts.get(name), value: self.texts.get(value) })
        })
    }

    /// @keyframes の名前
    pub fn keyframes(&self) -> impl Iterator<Item = &str> {
        self.keyframes.iter().map(|k| self.texts.get(k.name))
    }

    /// 解釈できなかった宣言の集計
    pub fn unsupported(&self) -> &Unsupported {
        &self.unsupported
    }

    /// 読み飛ばした at-rule（名前 → 回数）と、解釈できずに捨てたセレクタの数
    pub fn skipped(&self) -> (&BTreeMap<String, u32>, u32) {
        (&self.skipped_rules, self.invalid_selectors)
    }

    /// 規則の数と宣言の数
    pub fn counts(&self) -> (usize, usize) {
        (self.rules.len(), self.decls.len())
    }

    /// 確保しているメモリ量（バイト）
    pub fn memory(&self) -> usize {
        self.atoms.memory()
            + self.texts.memory()
            + self.selectors.memory()
            + self.decls.capacity() * size_of::<Decl>()
            + self.blocks.capacity() * size_of::<Block>()
            + self.rules.capacity() * size_of::<Rule>()
            + self.frames.capacity() * size_of::<Keyframe>()
    }

    pub(crate) fn block(&self, id: u32) -> (&[Decl], &[Decl]) {
        let b = self.blocks[id as usize];
        let s = b.start as usize;
        let (n, i) = (b.normal as usize, b.important as usize);
        (&self.decls[s..s + n], &self.decls[s + n..s + n + i])
    }

    // 名前（a.b.c）からレイヤーを引く。なければ作る
    fn layer(&mut self, mut parent: u32, name: &str) -> u32 {
        for part in name.split('.') {
            let atom = self.atoms.intern(part.as_bytes());
            // 名前なしのレイヤーは、書かれるたびに別のものになる
            let found =
                if atom == Atom::EMPTY { None } else { self.layer_index.get(&(parent, atom.as_u32())).copied() };
            parent = match found {
                Some(i) => i,
                None => {
                    self.layers.push(Layer { parent });
                    let id = self.layers.len() as u32 - 1;
                    if atom != Atom::EMPTY {
                        self.layer_index.insert((parent, atom.as_u32()), id);
                    }
                    id
                }
            };
        }
        parent
    }

    // 範囲のトークンから、レイヤーの名前（ident(.ident)*）を読む
    fn layer_name(src: &str, tk: &Tokens, lo: usize, hi: usize) -> Option<String> {
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let mut name = String::new();
        let mut i = lo;
        let mut want_ident = true;
        while i < hi {
            let t = &toks[i];
            if want_ident && t.kind == Tk::Ident {
                name.push_str(tk.text(src, t));
            } else if !want_ident && t.is_delim(b'.') {
                name.push('.');
            } else {
                return None;
            }
            want_ident = !want_ident;
            i += 1;
        }
        (!name.is_empty() && !want_ident).then_some(name)
    }

    fn flush(&mut self, ctx: &mut Ctx) {
        if ctx.normal.is_empty() && ctx.important.is_empty() {
            return;
        }
        let block = self.blocks.len() as u32;
        self.blocks.push(Block {
            start: self.decls.len() as u32,
            normal: ctx.normal.len() as u32,
            important: ctx.important.len() as u32,
        });
        self.decls.append(&mut ctx.normal);
        self.decls.append(&mut ctx.important);
        if ctx.target != NONE {
            if let RuleKind::Style { block: b, .. } = &mut self.rules[ctx.target as usize].kind {
                *b = block;
            }
            ctx.target = NONE;
        } else if ctx.selectors != NO_LIST {
            // 入れ子の規則の後に書かれた宣言は、同じセレクタの別の規則として順番を保つ
            self.rules.push(Rule { kind: RuleKind::Style { selectors: ctx.selectors, block }, parent: ctx.rule });
        }
    }

    fn parse(&mut self, css: &str, origin: Origin, base_layer: u32) -> u32 {
        let mut tk = core::mem::replace(&mut self.tk, Tokens::new());
        let first_rule = self.rules.len() as u32;
        let sheet = self.sheets.len() as u32;
        self.sheets.push(Sheet { origin, rules: (first_rule, first_rule), media: NONE, layer: base_layer, scope: if origin == Origin::UserAgent { SCOPE_ANY } else { 0 }, owner: NONE });
        let mut state = Chunked { ns: Namespaces::default(), imports_ok: true };
        // 全体のトークンを一度に持たない。最上位の規則の切れ目ごとに、トークンにして読む
        let mut limit = css.len().min(u32::MAX as usize / 2);
        while !css.is_char_boundary(limit) {
            limit -= 1;
        }
        let mut pos = 0;
        while pos < limit {
            let n = tk.tokenize_chunk(&css[pos..limit], CHUNK_TOKENS);
            if n == 0 {
                break;
            }
            self.parse_chunk(&css[pos..pos + n], &tk, sheet, base_layer, &mut state);
            pos += n;
        }
        self.sheets[sheet as usize].rules.1 = self.rules.len() as u32;
        // 大きく膨らんだバッファは持ち続けない
        if tk.toks.capacity() > 4 * CHUNK_TOKENS {
            tk = Tokens::new();
        }
        self.tk = tk;
        sheet
    }

    // トークンにした最上位の規則の並び 1 かたまりを読む
    fn parse_chunk(&mut self, css: &str, tk: &Tokens, sheet: u32, base_layer: u32, state: &mut Chunked) {
        let mut ns = core::mem::take(&mut state.ns);
        let mut imports_ok = state.imports_ok;
        let mut out: Vec<Decl> = Vec::new();
        let mut stack: Vec<Ctx> = alloc::vec![Ctx {
            end: tk.toks.len(),
            mode: Mode::Stylesheet,
            rule: NONE,
            selectors: NO_LIST,
            layer: base_layer,
            target: NONE,
            normal: Vec::new(),
            important: Vec::new(),
        }];
        let mut i = 0usize;
        // いちばん内側のブロックを取り出して 1 つ読み、続きがあれば積み直す
        while let Some(mut ctx) = stack.pop() {
            let Some(item) = syntax::next_item(css, &tk, &mut i, ctx.end, ctx.mode) else {
                self.flush(&mut ctx);
                i = ctx.end + 1;
                continue;
            };
            let top_level = stack.is_empty();
            let (parent, rule, layer) = (ctx.selectors, ctx.rule, ctx.layer);
            // 宣言でなければ、ここまでの宣言を確定してから規則を読む
            if !matches!(item, Item::Decl { .. } | Item::Error) {
                self.flush(&mut ctx);
            }
            match item {
                Item::Error => stack.push(ctx),
                Item::Decl { name, value, important } => {
                    out.clear();
                    let mut p = DeclParser {
                        src: css,
                        tk: &tk,
                        texts: &mut self.texts,
                        tag: 0,
                        out: &mut out,
                        scratch: &mut self.scratch,
                        ops: &mut self.ops,
                        names: &mut SheetNames(&mut self.atoms),
                        unsupported: Some(&mut self.unsupported),
                        quirks: self.quirks,
                    };
                    p.declaration(tk.text(css, &tk.toks[name]), value.0, value.1);
                    if important { &mut ctx.important } else { &mut ctx.normal }.extend_from_slice(&out);
                    stack.push(ctx);
                }
                Item::Rule { prelude, block } => {
                    imports_ok = false;
                    stack.push(ctx);
                    let anchor = self.anchor(parent);
                    let list = SelParser {
                        src: css,
                        tk: &tk,
                        atoms: &mut self.atoms,
                        arena: &mut self.selectors,
                        texts: &mut self.texts,
                        ns: &ns,
                        split: None,
                        scoped: self.scoped,
                        saw_scope: false, saw_amp: false,
                    }
                    .list(prelude.0, prelude.1, parent, anchor, false, 0);
                    let Some(list) = list else {
                        self.invalid_selectors += 1;
                        continue;
                    };
                    let id = self.rules.len() as u32;
                    self.rules.push(Rule { kind: RuleKind::Style { selectors: list, block: 0 }, parent: rule });
                    stack.push(Ctx {
                        end: block.1,
                        mode: Mode::Block,
                        rule: id,
                        selectors: list,
                        layer,
                        target: id,
                        normal: Vec::new(),
                        important: Vec::new(),
                    });
                    i = block.0;
                }
                Item::AtRule { name, prelude, block } => {
                    let at = lower_atom(tk.text(css, &tk.toks[name]));
                    stack.push(ctx);
                    // 中に規則を持つ at-rule に入る
                    let enter = |this: &mut StyleSheets,
                                 stack: &mut Vec<Ctx>,
                                 kind: RuleKind,
                                 layer: u32,
                                 block: (usize, usize)| {
                        let id = this.rules.len() as u32;
                        this.rules.push(Rule { kind, parent: rule });
                        stack.push(Ctx {
                            end: block.1,
                            mode: if parent != NO_LIST { Mode::Block } else { Mode::Rules },
                            rule: id,
                            selectors: parent,
                            layer,
                            target: NONE,
                            normal: Vec::new(),
                            important: Vec::new(),
                        });
                    };
                    if !matches!(at, k::IMPORT | k::CHARSET | k::LAYER) || block.is_some() {
                        imports_ok = false;
                    }
                    match (at, block) {
                        (k::MEDIA, Some(b)) => {
                            let toks = &tk.toks;
                            let (lo, hi) = trim(toks, prelude.0, prelude.1);
                            let text =
                                if lo < hi { &css[toks[lo].start as usize..toks[hi - 1].end as usize] } else { "" };
                            let query = self.texts.add(text);
                            enter(self, &mut stack, RuleKind::Media { query }, layer, b);
                            i = b.0;
                        }
                        (k::CONTAINER, Some(b)) => {
                            let toks = &tk.toks;
                            let (lo, hi) = trim(toks, prelude.0, prelude.1);
                            if lo < hi {
                                let query = self.texts.add(&css[toks[lo].start as usize..toks[hi - 1].end as usize]);
                                enter(self, &mut stack, RuleKind::Container { query }, layer, b);
                                i = b.0;
                            }
                        }
                        (k::SCOPE, Some(b)) => {
                            let Some(scope) = self.scope_prelude(css, tk, prelude, parent, &ns) else { continue };
                            let id = self.rules.len() as u32;
                            self.rules.push(Rule { kind: RuleKind::Scope { index: self.scope_rules.len() as u32 }, parent: rule });
                            self.scope_rules.push(scope);
                            // 中の & は :where(:scope)、宣言は根の要素のもの
                            stack.push(Ctx {
                                end: b.1,
                                mode: Mode::Block,
                                rule: id,
                                selectors: self.scoped,
                                layer,
                                target: NONE,
                                normal: Vec::new(),
                                important: Vec::new(),
                            });
                            i = b.0;
                        }
                        (k::SUPPORTS, Some(b)) => {
                            let ok = self.supports(css, &tk, prelude.0, prelude.1, 0, &ns).unwrap_or(false);
                            if ok {
                                enter(self, &mut stack, RuleKind::Supports { ok }, layer, b);
                                i = b.0;
                            }
                        }
                        (k::LAYER, Some(b)) => {
                            let (lo, hi) = trim(&tk.toks, prelude.0, prelude.1);
                            let id = if lo == hi {
                                self.layers.push(Layer { parent: layer });
                                self.layers.len() as u32 - 1
                            } else {
                                match Self::layer_name(css, &tk, lo, hi) {
                                    Some(n) => self.layer(layer, &n),
                                    None => continue,
                                }
                            };
                            enter(self, &mut stack, RuleKind::Layer { layer: id }, id, b);
                            i = b.0;
                        }
                        (k::LAYER, None) => {
                            let toks = &tk.toks;
                            let first = self.layer_names.len() as u32;
                            let mut start = prelude.0;
                            let mut j = prelude.0;
                            let mut ok = true;
                            loop {
                                if j >= prelude.1 || toks[j].kind == Tk::Comma {
                                    match Self::layer_name(css, &tk, start, j) {
                                        Some(n) => {
                                            let id = self.layer(layer, &n);
                                            self.layer_names.push(id);
                                        }
                                        None => ok = false,
                                    }
                                    if j >= prelude.1 {
                                        break;
                                    }
                                    start = j + 1;
                                }
                                j += 1;
                            }
                            let count = self.layer_names.len() as u32 - first;
                            if ok && count > 0 {
                                self.rules.push(Rule { kind: RuleKind::LayerNames { first, count }, parent: rule });
                            } else {
                                self.layer_names.truncate(first as usize);
                            }
                        }
                        (k::IMPORT, None) if top_level && imports_ok => {
                            self.import(css, &tk, prelude, sheet, layer, &ns);
                        }
                        (k::NAMESPACE, None) if top_level => {
                            let toks = &tk.toks;
                            let (lo, hi) = trim(toks, prelude.0, prelude.1);
                            let mut j = lo;
                            let mut prefix = None;
                            if j < hi && toks[j].kind == Tk::Ident {
                                prefix = Some(self.atoms.intern(tk.text(css, &toks[j]).as_bytes()));
                                j = skip_ws(toks, j + 1, hi);
                            }
                            if j < hi && matches!(toks[j].kind, Tk::String | Tk::Url) {
                                let n = namespace_of(tk.text(css, &toks[j]));
                                match prefix {
                                    Some(p) => ns.prefixes.push((p, n)),
                                    None => ns.default = Some(n),
                                }
                            }
                        }
                        (k::FONT_FACE, Some(b)) => {
                            let first = self.descriptors.len() as u32;
                            let mut j = b.0;
                            while let Some(it) = syntax::next_item(css, &tk, &mut j, b.1, Mode::Declarations) {
                                if let Item::Decl { name, value, .. } = it {
                                    let toks = &tk.toks;
                                    let v = if value.0 < value.1 {
                                        &css[toks[value.0].start as usize..toks[value.1 - 1].end as usize]
                                    } else {
                                        ""
                                    };
                                    let n = self.texts.add(tk.text(css, &toks[name]));
                                    let v = self.texts.add(v);
                                    self.descriptors.push((n, v));
                                }
                            }
                            self.font_faces.push((first, self.descriptors.len() as u32 - first));
                            self.rules.push(Rule { kind: RuleKind::Other, parent: rule });
                        }
                        (k::KEYFRAMES | k::_WEBKIT_KEYFRAMES | k::_MOZ_KEYFRAMES, Some(b)) => {
                            let toks = &tk.toks;
                            let (lo, hi) = trim(toks, prelude.0, prelude.1);
                            if lo + 1 == hi && matches!(toks[lo].kind, Tk::Ident | Tk::String) {
                                let name = self.texts.add(tk.text(css, &toks[lo]));
                                let frames = self.keyframe_list(css, tk, b);
                                let index = self.keyframes.len() as u32;
                                self.keyframes.push(Keyframes { name, frames });
                                self.rules.push(Rule { kind: RuleKind::Keyframes { index }, parent: rule });
                            }
                        }
                        (k::PROPERTY, Some(b)) => {
                            let toks = &tk.toks;
                            let (lo, hi) = trim(toks, prelude.0, prelude.1);
                            if lo + 1 == hi
                                && toks[lo].kind == Tk::Ident
                                && let name = tk.text(css, &toks[lo])
                                && name.len() > 2
                                && name.starts_with("--")
                                && let Some(d) = registered::descriptors(css, tk, b)
                            {
                                let index = self.registered.len() as u32;
                                self.registered.push(Registered {
                                    name: self.atoms.intern(name.as_bytes()).as_u32(),
                                    syntax: self.texts.add(d.syntax),
                                    inherits: d.inherits,
                                    initial: d.initial.map_or(NONE, |t| self.texts.add(t)),
                                });
                                self.rules.push(Rule { kind: RuleKind::Property { index }, parent: rule });
                            }
                        }
                        (k::CHARSET, _) => {}
                        _ => {
                            // @page など。中身ごと読み飛ばす
                            let n = tk.text(css, &tk.toks[name]).to_ascii_lowercase();
                            *self.skipped_rules.entry(n).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        state.ns = ns;
        state.imports_ok = imports_ok;
    }

    // 入れ子の規則の、& のないセレクタの前につくもの
    fn anchor(&self, parent: u32) -> Option<Comp> {
        match parent {
            NO_LIST => None,
            p if p == self.scoped => Some(Comp::Scope),
            p => Some(Comp::Is(p)),
        }
    }

    // @scope の (根) to (外) を読む。書き方が違えば None
    fn scope_prelude(&mut self, css: &str, tk: &Tokens, (lo, hi): (usize, usize), parent: u32, ns: &Namespaces) -> Option<ScopeRule> {
        if self.scoped == NO_LIST {
            self.scoped = self.selectors.scope_list();
        }
        let toks = &tk.toks;
        let mut i = skip_ws(toks, lo, hi);
        let part = |this: &mut StyleSheets, i: &mut usize, parent: u32| -> Option<u32> {
            if *i >= hi || toks[*i].kind != Tk::LParen {
                return Some(NO_LIST);
            }
            let close = (toks[*i].c as usize).min(hi);
            let anchor = this.anchor(parent);
            let list = SelParser {
                src: css,
                tk,
                atoms: &mut this.atoms,
                arena: &mut this.selectors,
                texts: &mut this.texts,
                ns,
                split: None,
                scoped: this.scoped,
                saw_scope: false, saw_amp: false,
            }
            .list(*i + 1, close, parent, anchor, false, 0)?;
            *i = skip_ws(toks, close + 1, hi);
            this.selectors.list(list).iter().all(|s| s.pseudo == 0).then_some(list)
        };
        let start = part(self, &mut i, parent)?;
        let mut end = NO_LIST;
        if i < hi && toks[i].kind == Tk::Ident && lower_atom(tk.text(css, &toks[i])) == k::TO {
            i = skip_ws(toks, i + 1, hi);
            end = part(self, &mut i, self.scoped)?;
            if end == NO_LIST {
                return None;
            }
        }
        (i >= hi).then_some(ScopeRule { start, end })
    }

    // @keyframes の中身。宣言がない位置も残す
    fn keyframe_list(&mut self, css: &str, tk: &Tokens, b: (usize, usize)) -> (u32, u32) {
        let toks = &tk.toks;
        let mut found: Vec<Keyframe> = Vec::new();
        let mut i = b.0;
        while let Some(item) = syntax::next_item(css, tk, &mut i, b.1, Mode::Rules) {
            let Item::Rule { prelude, block } = item else { continue };
            // 位置の並び（1 つでも読めなければ捨てる）
            let mut offsets: Vec<i32> = Vec::new();
            let mut a = prelude.0;
            let ok = loop {
                let e = super::complex::comma_end(toks, a, prelude.1);
                let (lo, hi) = trim(toks, a, e);
                if lo + 1 != hi {
                    break false;
                }
                offsets.push(match toks[lo].kind {
                    Tk::Ident => match lower_atom(tk.text(css, &toks[lo])) {
                        k::FROM => 0,
                        k::TO => 65536,
                        _ => break false,
                    },
                    Tk::Percentage if (0..=100 << 16).contains(&toks[lo].val()) => (toks[lo].val() / 100) as i32,
                    _ => break false,
                });
                if e >= prelude.1 {
                    break true;
                }
                a = e + 1;
            };
            if !ok {
                continue;
            }
            let mut out = Vec::new();
            let mut j = block.0;
            while let Some(it) = syntax::next_item(css, tk, &mut j, block.1, Mode::Declarations) {
                if let Item::Decl { name, value, important: false } = it {
                    DeclParser {
                        src: css,
                        tk,
                        texts: &mut self.texts,
                        tag: 0,
                        out: &mut out,
                        scratch: &mut self.scratch,
                        ops: &mut self.ops,
                        names: &mut SheetNames(&mut self.atoms),
                        unsupported: Some(&mut self.unsupported),
                        quirks: false,
                    }
                    .declaration(tk.text(css, &toks[name]), value.0, value.1);
                }
            }
            let id = self.blocks.len() as u32;
            self.blocks.push(Block { start: self.decls.len() as u32, normal: out.len() as u32, important: 0 });
            self.decls.append(&mut out);
            found.extend(offsets.into_iter().map(|offset| Keyframe { offset, block: id }));
        }
        found.sort_by_key(|f| f.offset);
        let start = self.frames.len() as u32;
        self.frames.append(&mut found);
        (start, self.frames.len() as u32 - start)
    }

    // @import url [layer | layer(名前)]? [supports(条件)]? メディアクエリ?
    fn import(
        &mut self,
        css: &str,
        tk: &Tokens,
        prelude: (usize, usize),
        sheet: u32,
        base_layer: u32,
        ns: &Namespaces,
    ) {
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, prelude.0, prelude.1);
        if lo >= hi {
            return;
        }
        let t = &toks[lo];
        let mut i = next(toks, lo, hi);
        let url = match t.kind {
            Tk::String | Tk::Url => tk.text(css, t),
            Tk::Function if tk.text(css, t).eq_ignore_ascii_case("url") => {
                let a = skip_ws(toks, lo + 1, hi);
                if a < hi && toks[a].kind == Tk::String { tk.text(css, &toks[a]) } else { return }
            }
            _ => return,
        };
        let url = self.texts.add(url);
        i = skip_ws(toks, i, hi);
        let mut layer = NONE;
        if i < hi && lower_atom(tk.text(css, &toks[i])) == k::LAYER {
            if toks[i].kind == Tk::Ident {
                self.layers.push(Layer { parent: base_layer });
                layer = self.layers.len() as u32 - 1;
                i = skip_ws(toks, i + 1, hi);
            } else if toks[i].kind == Tk::Function {
                let close = (toks[i].c as usize).min(hi);
                if let Some(n) = Self::layer_name(css, tk, i + 1, close) {
                    layer = self.layer(base_layer, &n);
                }
                i = skip_ws(toks, close + 1, hi);
            }
        }
        let mut supports = true;
        if i < hi && toks[i].kind == Tk::Function && lower_atom(tk.text(css, &toks[i])) == k::SUPPORTS {
            let close = (toks[i].c as usize).min(hi);
            // 中身は条件か、宣言そのもの
            supports = self
                .supports(css, tk, i + 1, close, 0, ns)
                .or_else(|| self.supports_decl(css, tk, i + 1, close))
                .unwrap_or(false);
            i = skip_ws(toks, close + 1, hi);
        }
        let media = if i < hi { self.texts.add(&css[toks[i].start as usize..toks[hi - 1].end as usize]) } else { NONE };
        let id = self.imports.len() as u32;
        self.imports.push(ImportRule { url, media, supports, layer, sheet: NONE, from: sheet });
        self.rules.push(Rule { kind: RuleKind::Import { import: id }, parent: NONE });
    }

    // 「プロパティ: 値」を解釈できるか
    fn supports_decl(&mut self, css: &str, tk: &Tokens, lo: usize, hi: usize) -> Option<bool> {
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || toks[lo].kind != Tk::Ident {
            return None;
        }
        let c = skip_ws(toks, lo + 1, hi);
        if c >= hi || toks[c].kind != Tk::Colon {
            return None;
        }
        let name = tk.text(css, &toks[lo]);
        if name.starts_with("--") {
            return Some(true);
        }
        if property_code(name) == 0 {
            return Some(false);
        }
        let (vhi, _) = syntax::split_important(css, tk, c + 1, hi);
        let mut out = Vec::new();
        let mut texts = Texts::new();
        let mut p = DeclParser {
            src: css,
            tk,
            texts: &mut texts,
            tag: 0,
            out: &mut out,
            scratch: &mut self.scratch,
            ops: &mut self.ops,
            names: &mut SheetNames(&mut self.atoms),
            unsupported: None,
            quirks: false,
        };
        Some(p.declaration(name, c + 1, vhi))
    }

    // @supports の条件。解釈できない形は None
    fn supports(&mut self, css: &str, tk: &Tokens, lo: usize, hi: usize, depth: u32, ns: &Namespaces) -> Option<bool> {
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || depth > 16 {
            return None;
        }
        let atom = |i: usize| lower_atom(tk.text(css, &toks[i]));
        let mut i = lo;
        if toks[i].kind == Tk::Ident && atom(i) == k::NOT {
            let j = skip_ws(toks, i + 1, hi);
            if j >= hi || next(toks, j, hi) != hi {
                return None;
            }
            return self.supports_in_parens(css, tk, j, hi, depth, ns).map(|v| !v);
        }
        let mut result = self.supports_in_parens(css, tk, i, hi, depth, ns)?;
        i = skip_ws(toks, next(toks, i, hi), hi);
        let mut op = Atom::EMPTY;
        while i < hi {
            if toks[i].kind != Tk::Ident {
                return None;
            }
            let o = atom(i);
            if !matches!(o, k::AND | k::OR) || (op != Atom::EMPTY && op != o) {
                return None;
            }
            op = o;
            i = skip_ws(toks, i + 1, hi);
            if i >= hi {
                return None;
            }
            let rhs = self.supports_in_parens(css, tk, i, hi, depth, ns)?;
            result = if o == k::AND { result && rhs } else { result || rhs };
            i = skip_ws(toks, next(toks, i, hi), hi);
        }
        Some(result)
    }

    fn supports_in_parens(
        &mut self,
        css: &str,
        tk: &Tokens,
        i: usize,
        hi: usize,
        depth: u32,
        ns: &Namespaces,
    ) -> Option<bool> {
        let toks = &tk.toks;
        let t = &toks[i];
        let close = (t.c as usize).min(hi);
        match t.kind {
            Tk::LParen => {
                if let Some(v) = self.supports_decl(css, tk, i + 1, close) {
                    return Some(v);
                }
                // 入れ子の条件。解釈できない形は偽
                Some(self.supports(css, tk, i + 1, close, depth + 1, ns).unwrap_or(false))
            }
            Tk::Function => Some(match lower_atom(tk.text(css, t)) {
                k::SELECTOR => {
                    let mut scratch = Selectors::new();
                    SelParser {
                        src: css,
                        tk,
                        atoms: &mut self.atoms,
                        arena: &mut scratch,
                        texts: &mut Texts::new(),
                        ns,
                        split: None, scoped: NO_LIST, saw_scope: false, saw_amp: false,
                    }
                    .list(i + 1, close, NO_LIST, None, false, 0)
                    .is_some()
                }
                _ => false,
            }),
            _ => None,
        }
    }
}
