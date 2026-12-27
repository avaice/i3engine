// カスケードと計算済みスタイル: 規則を引ける形にまとめ、要素ごとに当てはまる規則を集めて値を決める

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::hash::Hasher;

use super::complex::Cx;
use super::media::{self, Env};
use super::props::{
    Decl, DeclParser, L_AUTO, L_CONTENT, L_FIT_CONTENT, L_MAX_CONTENT, L_MIN_CONTENT, L_NONE, L_NORMAL, L_STRETCH, Names,
    Flow, LOGICAL, PROP_CUSTOM, Vk, WIDE_INHERIT, WIDE_INITIAL, WIDE_REVERT, WIDE_REVERT_LAYER,
};
use super::props_gen::{INHERITED, PROP_COUNT, PROPS, Prop};
use super::registered::{self, Registered};
use super::selector::{
    Comb, Comp, DEP_ANCESTOR, DEP_CHILDREN, DEP_SIBLING, E_ACTIVE, E_ELEMENT, E_FIRST, E_FOCUS, E_FOCUS_WITHIN,
    E_HOVER, E_HTML, E_LAST, E_LINK, E_MATHML, E_ROOT, E_SVG, E_TARGET, ElemInfo, Info, MatchCache, Matcher, NO_LIST, Pc, Pseudo,
};
use super::sheet::{NONE, Origin, RuleKind, SCOPE_ANY, SCOPE_NONE, ScopeRule, StyleSheets};
use super::style::*;
use super::syntax::{self, Item, Mode, Texts, next, skip_ws, trim};
use super::token::{Tk, Tokens};
use super::contain::{Condition, Container, Containers, Known};
use super::value::{self, CalcOp, Color, Len, ONE, PX, UNITS, Unit, Units, lower_atom};
use crate::atom::{Atom, Atoms};
use crate::atoms_gen::STATIC_COUNT;
use crate::atoms_gen::atom as k;
use crate::dom::{Document, Namespace, NodeId, NodeKind};

mod anim;
mod lerp;
mod update;
pub use anim::{MotionEvent, MotionEventKind};
pub use super::timeline::{Scroller, Span, Timeline};
pub use update::Update;

/// 呼び出し側が渡す要素の状態
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct States {
    /// ポインタが載っている要素（祖先も :hover になる）
    pub hover: Option<NodeId>,
    pub active: Option<NodeId>,
    pub focus: Option<NodeId>,
    /// URL の # が指す要素
    pub target: Option<NodeId>,
}

// 引ける形にした規則 1 つ（セレクタ 1 つにつき 1 つ）
#[derive(Clone, Copy)]
struct Entry {
    sel: u32,
    block: u32,
    spec: u32,
    order: u32,
    /// レイヤーの順位（0 から。レイヤーの外は `Cascade::layers`）
    rank: u16,
    ua: bool,
    pseudo: u8,
    /// content を設定するか（擬似要素を作るかどうかの判断に使う）
    content: bool,
    /// @container の条件（Cascade::conds の番号）。なければ NONE
    cond: u32,
    /// @scope の範囲（Cascade::ranges の番号）。なければ NONE
    range: u32,
}

/// @scope の範囲
struct Range {
    /// 外側の @scope（ranges の番号）。なければ NONE
    parent: u32,
    rule: ScopeRule,
    /// スタイルシートを持つ要素
    owner: u32,
}

// 引いた先に並べる候補。照合の前に、これだけで落とせるものを落とす
#[derive(Clone, Copy)]
struct Cand {
    entry: u32,
    /// 祖先に要るもの（ブルームフィルタの位置。なければ NO_HASH）
    hashes: [u16; 3],
    /// 要素に要る印（:hover、:link、:root など）
    need: u16,
    scope: u16,
}

// 要素の属する木のほかに、shadow の境目をまたいで当てる規則
const HOST: usize = 0;
const SLOTTED: usize = 1;
const PART: usize = 2;

// 規則を持つ木の、要素から見た位置。ふつうの宣言は後のものほど強く、!important は逆
const CTX_HOST: u32 = 0; // 要素の持つ shadow の中（:host）
const CTX_SLOT: u32 = 1; // 入っている slot の木（::slotted()。slot をいくつもくぐるなら、奥ほど弱い）
const CTX_OWN: u32 = 3; // 要素の属する木
const CTX_PART: u32 = 4; // その外側（::part()。外ほど強い）
const CTXS: u32 = 6;

const NO_HASH: u16 = u16::MAX;
const BLOOM_BITS: u32 = 12;

#[inline]
fn bloom_pos(kind: u32, atom: u32) -> u16 {
    ((atom ^ kind << 28).wrapping_mul(0x9E37_79B1) >> (32 - BLOOM_BITS)) as u16
}

const KEY_TAG: u32 = 1;
const KEY_ID: u32 = 2;
const KEY_CLASS: u32 = 3;

/// 環境に合わせて規則を選び、引ける形にしたもの
pub struct Cascade<'a> {
    sheets: &'a StyleSheets,
    env: Env,
    entries: Vec<Entry>,
    // アトムの番号 → (始まり, 個数)。list の中の範囲
    by_id: Vec<(u32, u32)>,
    by_class: Vec<(u32, u32)>,
    by_tag: Vec<(u32, u32)>,
    universal: (u32, u32),
    /// 右端で属性を要求するもの（属性名で引く）
    by_attr: Vec<(u32, u32)>,
    list: Vec<Cand>,
    /// :host、::slotted()、::part() の規則。範囲の順
    special: [Vec<Cand>; 3],
    /// 作成者のレイヤーの数
    layers: u32,
    /// セレクタや見た目の指定が参照する属性名（アトムの番号で引く）。1: あるかどうかだけ / 2: 値も
    attrs_used: Vec<u8>,
    /// セレクタが何に頼っているか（差分更新用）
    deps: update::Deps,
    /// @property で登録されたカスタムプロパティ（名前の番号で引く）
    registered: BTreeMap<u32, Registered>,
    /// 有効な @keyframes。(範囲, 名前) → StyleSheets::keyframes の番号
    keyframes: BTreeMap<(u16, &'a str), u32>,
    conds: Vec<Condition<'a>>,
    ranges: Vec<Range>,
    /// 計算の間だけ渡される、フォントの寸法を引く口（`with_dims`）
    dims: core::cell::Cell<Option<core::ptr::NonNull<DimsFn<'static>>>>,
}

/// ch・ic を解くために、フォントの寸法を引く口
pub type DimsFn<'f> = dyn FnMut(&FontQuery) -> Dims + 'f;

/// 寸法を知りたいフォント
pub struct FontQuery<'a> {
    /// font-family のうち、ジェネリックより前の名前つきのもの
    pub names: &'a [&'a str],
    pub mono: bool,
    pub weight: u16,
    pub italic: bool,
    /// 大きさ（1/64 CSS px）
    pub size: i32,
}

/// フォントの寸法（1/64 CSS px。負なら分からない）
#[derive(Clone, Copy)]
pub struct Dims {
    /// 「0」の送り幅
    pub ch: i32,
    /// 「水」の送り幅
    pub ic: i32,
    /// 小文字 x の高さ
    pub ex: i32,
    /// 大文字 H の高さ
    pub cap: i32,
}

impl StyleSheets {
    /// 環境（ビューポートの大きさなど）に合う規則を選んで、スタイルを計算できる形にする
    pub fn cascade(&self, env: &Env) -> Cascade<'_> {
        Cascade::new(self, env)
    }

    /// 文書の全要素のスタイルを計算する
    pub fn compute(&self, doc: &Document, env: &Env, states: &States) -> Styles {
        self.cascade(env).compute(doc, states)
    }
}

const UA_IMPORTANT: u32 = u32::MAX >> 1; // UA の !important の段

// 部品の既定の見た目をやめさせるプロパティ（枠と背景）か
fn frames(p: Prop) -> bool {
    use Prop::*;
    matches!(
        p,
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth
            | BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle
            | BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor
            | BorderTopLeftRadius | BorderTopRightRadius | BorderBottomRightRadius | BorderBottomLeftRadius
            | BackgroundColor | BackgroundImage | BackgroundPositionX | BackgroundPositionY | BackgroundSize
            | BackgroundRepeat | BackgroundOrigin | BackgroundClip | BackgroundAttachment
    )
}

fn is_color(p: Prop) -> bool {
    use Prop::*;
    matches!(
        p,
        Color | BackgroundColor | BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor | OutlineColor
            | TextDecorationColor | Fill | Stroke | StopColor | WebkitTextFillColor
    )
}

// 名前や並びから、等幅のフォントか（レイアウトの is_mono と同じ見方）
fn font_is_mono(s: &Styles, id: u32) -> bool {
    for f in s.font_family(id) {
        match *f {
            Family::Monospace => return true,
            Family::Named(n) => {
                let name = s.string(n);
                if name.len() < 40 {
                    let mut buf = [0u8; 40];
                    let b = &mut buf[..name.len()];
                    b.copy_from_slice(name.as_bytes());
                    b.make_ascii_lowercase();
                    let has = |w: &[u8]| b.windows(w.len()).any(|x| x == w);
                    if has(b"mono") || has(b"courier") || has(b"consolas") || has(b"menlo") {
                        return true;
                    }
                }
            }
            _ => return false,
        }
    }
    false
}

// calc() などの文字列に、数に続く ch・ic・ex・cap があるか（フォントの寸法が要るか）
fn mentions_font_unit(s: &str) -> bool {
    let b = s.as_bytes();
    (1..b.len()).any(|i| {
        if !(b[i - 1].is_ascii_digit() || b[i - 1] == b'.') {
            return false;
        }
        let word = b[i..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        let unit = &b[i..i + word];
        ["ch", "ic", "ex", "cap"].iter().any(|u| unit.eq_ignore_ascii_case(u.as_bytes()))
    })
}

fn put_custom(set: &mut Vec<(u32, u32)>, name: u32, value: Option<u32>) {
    match (set.binary_search_by_key(&name, |e| e.0), value) {
        (Ok(i), Some(v)) => set[i].1 = v,
        (Ok(i), None) => {
            set.remove(i);
        }
        (Err(i), Some(v)) => set.insert(i, (name, v)),
        (Err(_), None) => {}
    }
}

impl<'a> Cascade<'a> {
    /// run の間、ch・ic をフォントの寸法で解く（渡さなければ仕様の代わりの値）
    pub fn with_dims<R>(&self, dims: &mut DimsFn<'_>, run: impl FnOnce(&Self) -> R) -> R {
        // 参照の寿命を消して持たせる。run が終わるまでに必ず外す
        let ptr = core::ptr::NonNull::from(dims);
        let ptr: core::ptr::NonNull<DimsFn<'static>> = unsafe { core::mem::transmute(ptr) };
        let before = self.dims.replace(Some(ptr));
        let r = run(self);
        self.dims.set(before);
        r
    }

    fn new(sheets: &'a StyleSheets, env: &Env) -> Cascade<'a> {
        let mut tk = Tokens::new();
        let mut media_ok = |text: u32| -> bool {
            if text == NONE {
                return true;
            }
            let s = sheets.texts.get(text);
            tk.tokenize(s);
            media::matches(s, &tk, 0, tk.toks.len(), env)
        };
        // 有効な規則を、当てる順に並べる。@import は取り込んだシートをその場に展開する
        let mut active: Vec<bool> = alloc::vec![false; sheets.rules.len()];
        let mut found: Vec<(u32, u32, u32, bool, u16, u32, u32)> = Vec::new(); // (セレクタの並び, ブロック, レイヤー, UA か, 範囲, @container の条件, @scope)
        let mut declared: Vec<u32> = Vec::new(); // 宣言された順のレイヤー
        let mut registered = BTreeMap::new();
        let mut keyframes = BTreeMap::new();
        let mut seen_layer = alloc::vec![false; sheets.layers.len()];
        let mut chain: Vec<u32> = Vec::new();
        let mut declare = |layer: u32, declared: &mut Vec<u32>| {
            // 親から順に宣言する
            chain.clear();
            let mut l = layer;
            while l != NONE && !seen_layer[l as usize] {
                seen_layer[l as usize] = true;
                chain.push(l);
                l = sheets.layers[l as usize].parent;
            }
            declared.extend(chain.iter().rev());
        };
        // 規則の中身が属するレイヤー（@layer ならそのレイヤー、ほかは外側と同じ）
        let mut inner_layer: Vec<u32> = alloc::vec![NONE; sheets.rules.len()];
        // 規則の中身に当てる @container の条件
        let mut inner_cond: Vec<u32> = alloc::vec![NONE; sheets.rules.len()];
        let mut conds: Vec<Condition> = Vec::new();
        // 規則の中身の @scope
        let mut inner_range: Vec<u32> = alloc::vec![NONE; sheets.rules.len()];
        let mut ranges: Vec<Range> = Vec::new();
        // (シート, 次に見る規則, そのシートの規則が属するレイヤーの下駄)
        let mut stack: Vec<(u32, u32)> = Vec::new();
        for &top in sheets.top.iter().rev() {
            stack.push((top, sheets.sheets[top as usize].rules.0));
        }
        let mut sheet_ok = alloc::vec![None::<bool>; sheets.sheets.len()];
        while let Some((sheet, at)) = stack.pop() {
            let sh = &sheets.sheets[sheet as usize];
            let ok = *sheet_ok[sheet as usize].get_or_insert_with(|| media_ok(sh.media));
            if !ok || at >= sh.rules.1 {
                continue;
            }
            let mut i = at;
            while i < sh.rules.1 {
                let rule = &sheets.rules[i as usize];
                let parent_ok = rule.parent == NONE || active[rule.parent as usize];
                // 規則が属するレイヤー: 外側の @layer、なければシートのレイヤー
                let layer = if rule.parent == NONE { sh.layer } else { inner_layer[rule.parent as usize] };
                inner_layer[i as usize] = if let RuleKind::Layer { layer: l } = rule.kind { l } else { layer };
                let mut on = parent_ok;
                let cond = if rule.parent == NONE { NONE } else { inner_cond[rule.parent as usize] };
                inner_cond[i as usize] = cond;
                let range = if rule.parent == NONE { NONE } else { inner_range[rule.parent as usize] };
                inner_range[i as usize] = range;
                match rule.kind {
                    RuleKind::Container { query } if parent_ok => {
                        inner_cond[i as usize] = conds.len() as u32;
                        conds.push(Condition::new(sheets.texts.get(query), cond));
                    }
                    RuleKind::Scope { index } if parent_ok => {
                        inner_range[i as usize] = ranges.len() as u32;
                        ranges.push(Range { parent: range, rule: sheets.scope_rules[index as usize], owner: sh.owner });
                    }
                    RuleKind::Style { selectors, block } if parent_ok => {
                        if layer != NONE {
                            declare(layer, &mut declared);
                        }
                        if block != 0 {
                            found.push((selectors, block, layer, sh.origin == Origin::UserAgent, sh.scope, cond, range));
                        }
                    }
                    RuleKind::Property { index } if parent_ok && sh.scope == 0 => {
                        let r = sheets.registered[index as usize];
                        registered.insert(r.name, r);
                    }
                    RuleKind::Keyframes { index } if parent_ok => {
                        keyframes.insert((sh.scope, sheets.texts.get(sheets.keyframes[index as usize].name)), index);
                    }
                    RuleKind::Media { query } => on = parent_ok && media_ok(query),
                    RuleKind::Supports { ok } => on = parent_ok && ok,
                    RuleKind::Layer { layer } if parent_ok => declare(layer, &mut declared),
                    RuleKind::LayerNames { first, count } if parent_ok => {
                        for &l in &sheets.layer_names[first as usize..(first + count) as usize] {
                            declare(l, &mut declared);
                        }
                    }
                    RuleKind::Import { import } if parent_ok => {
                        let im = &sheets.imports[import as usize];
                        if im.layer != NONE {
                            declare(im.layer, &mut declared);
                        }
                        if im.sheet != NONE && im.supports && media_ok(im.media) && stack.len() < 64 {
                            // 取り込んだシートを先に処理して、続きは後で
                            active[i as usize] = true;
                            stack.push((sheet, i + 1));
                            stack.push((im.sheet, sheets.sheets[im.sheet as usize].rules.0));
                            sheet_ok[im.sheet as usize] = Some(true);
                            i = u32::MAX;
                            break;
                        }
                    }
                    _ => {}
                }
                active[i as usize] = on;
                i += 1;
            }
            let _ = i;
        }
        // レイヤーの順位: 子のレイヤーが先、そのレイヤー自身の規則が後。きょうだいは宣言された順
        let mut rank = alloc::vec![0u16; sheets.layers.len()];
        let mut order: Vec<(u32, u32)> =
            declared.iter().enumerate().map(|(seq, &l)| (sheets.layers[l as usize].parent, seq as u32)).collect();
        order.sort_unstable();
        let children = |parent: u32| -> &[(u32, u32)] {
            let lo = order.partition_point(|e| e.0 < parent);
            let hi = order.partition_point(|e| e.0 <= parent);
            &order[lo..hi]
        };
        let mut next_rank = 0u16;
        let mut walk: Vec<(u32, usize)> = alloc::vec![(NONE, 0)];
        while let Some((parent, at)) = walk.pop() {
            let kids = children(parent);
            if at < kids.len() {
                walk.push((parent, at + 1));
                walk.push((declared[kids[at].1 as usize], 0));
            } else if parent != NONE {
                // 順位は MAX_LAYERS で頭打ちにする（それより多いレイヤーは同じ順位になる）
                rank[parent as usize] = next_rank;
                next_rank = (next_rank + 1).min(MAX_LAYERS);
            }
        }
        let layers = next_rank as u32;

        // 規則をセレクタごとに分けて、右端の ID・クラス・タグで引けるようにする
        let n_atoms = sheets.atoms.len();
        let mut entries: Vec<Entry> = Vec::new();
        let mut keys: [Vec<(u32, Cand)>; 5] = [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut special: [Vec<Cand>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut tags = Vec::new();
        for (order, &(list, block, layer, ua, scope, cond, range)) in found.iter().enumerate() {
            let rank = if layer == NONE { layers as u16 } else { rank[layer as usize] };
            let (normal, important) = sheets.block(block);
            let content = normal.iter().chain(important).any(|d| d.prop == Prop::Content as u16);
            for (si, sel) in sheets.selectors.list(list).iter().enumerate() {
                let comps = sheets.selectors.comps(sel);
                let first_sel = sheets.selectors.lists[list as usize].0;
                // :visited など、決して当てはまらないものは入れない
                if comps.contains(&Comp::Pc(Pc::Never)) {
                    continue;
                }
                let id = entries.len() as u32;
                // 右端の複合セレクタから、引くためのキーと、要素に要る印を選ぶ
                let mut key = (3usize, 0u32);
                let mut need = 0u16;
                tags.clear();
                for c in comps {
                    match *c {
                        Comp::Comb(_) => break,
                        Comp::Id(a) if key.0 > 0 => key = (0, a.as_u32()),
                        Comp::Class(a) if key.0 > 1 => key = (1, a.as_u32()),
                        Comp::Tag { lower, exact } if key.0 > 2 && lower == exact => key = (2, lower.as_u32()),
                        Comp::Attr { lower, exact, .. } if key.0 == 3 && lower == exact => key = (4, lower.as_u32()),
                        Comp::Pc(pc) => {
                            need |= match pc {
                                Pc::Hover => E_HOVER,
                                Pc::Active => E_ACTIVE,
                                Pc::Focus => E_FOCUS,
                                Pc::Target => E_TARGET,
                                Pc::Link | Pc::AnyLink => E_LINK,
                                Pc::Root => E_ROOT,
                                Pc::FirstChild => E_FIRST,
                                Pc::LastChild => E_LAST,
                                Pc::OnlyChild => E_FIRST | E_LAST,
                                _ => 0,
                            }
                        }
                        // :is(a, b, c) がタグだけの並びなら、それぞれのタグで引けるようにする
                        Comp::Is(l) if key.0 >= 3 && tags.is_empty() => {
                            let alts = sheets.selectors.list(l);
                            let all_tags = !alts.is_empty()
                                && alts.len() <= 16
                                && alts.iter().all(|s| {
                                    s.pseudo == 0
                                        && matches!(sheets.selectors.comps(s), [Comp::Tag { lower, exact }] if lower == exact)
                                });
                            if all_tags {
                                for s in alts {
                                    if let [Comp::Tag { lower, .. }] = sheets.selectors.comps(s)
                                        && !tags.contains(&lower.as_u32())
                                    {
                                        tags.push(lower.as_u32());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // 祖先の複合セレクタから、ブルームフィルタで確かめるものを選ぶ
                let mut hashes = [NO_HASH; 3];
                let mut nh = 0;
                let mut ancestor = false;
                let mut best: Option<(u32, u32)> = None;
                for c in comps.iter().chain(core::iter::once(&Comp::Comb(Comb::Next))) {
                    match *c {
                        Comp::Comb(comb) => {
                            if let (true, Some((kind, atom))) = (ancestor, best)
                                && nh < 3
                            {
                                hashes[nh] = bloom_pos(kind, atom);
                                nh += 1;
                            }
                            ancestor = matches!(comb, Comb::Descendant | Comb::Child | Comb::Slot | Comb::Part);
                            best = None;
                        }
                        Comp::Id(a) => best = Some((KEY_ID, a.as_u32())),
                        Comp::Class(a) if !matches!(best, Some((KEY_ID, _))) => best = Some((KEY_CLASS, a.as_u32())),
                        Comp::Tag { lower, exact } if best.is_none() && lower == exact => {
                            best = Some((KEY_TAG, lower.as_u32()))
                        }
                        _ => {}
                    }
                }
                entries.push(Entry {
                    sel: first_sel + si as u32,
                    block,
                    spec: sel.spec,
                    order: order as u32,
                    rank,
                    ua,
                    pseudo: sel.pseudo,
                    content,
                    cond,
                    range,
                });
                let cand = Cand { entry: id, hashes, need, scope };
                // shadow の境目をまたぐものは別にする。:is() などの中の :host は、どちらにも当てはまりうる
                let subject = comps.split(|c| matches!(c, Comp::Comb(_))).next().unwrap_or(&[]);
                let over = match comps.iter().find(|c| matches!(c, Comp::Comb(_))) {
                    Some(Comp::Comb(Comb::Slot)) => Some(SLOTTED),
                    Some(Comp::Comb(Comb::Part)) => Some(PART),
                    _ if sheets.selectors.mentions_host(subject) => Some(HOST),
                    _ => None,
                };
                if let Some(kind) = over {
                    special[kind].push(cand);
                    if kind != HOST || subject.iter().any(|c| matches!(c, Comp::Host(_) | Comp::HostContext(_))) {
                        continue;
                    }
                }
                if key.0 >= 3 && !tags.is_empty() {
                    for &t in &tags {
                        keys[2].push((t, cand));
                    }
                } else {
                    keys[key.0].push((key.1, cand));
                }
            }
        }
        for list in &mut special {
            list.sort_by_key(|c| c.scope);
        }
        let mut list: Vec<Cand> = Vec::with_capacity(entries.len());
        let mut maps: [Vec<(u32, u32)>; 5] = [
            alloc::vec![(0, 0); n_atoms],
            alloc::vec![(0, 0); n_atoms],
            alloc::vec![(0, 0); n_atoms],
            Vec::new(),
            alloc::vec![(0, 0); n_atoms],
        ];
        for kind in [0, 1, 2, 4] {
            // 同じキーの中では、規則の順を保つ
            keys[kind].sort_by_key(|e| (e.0, e.1.entry));
            for &(atom, cand) in &keys[kind] {
                let slot = &mut maps[kind][atom as usize];
                if slot.1 == 0 {
                    slot.0 = list.len() as u32;
                }
                slot.1 += 1;
                list.push(cand);
            }
        }
        let universal = (list.len() as u32, keys[3].len() as u32);
        list.extend(keys[3].iter().map(|e| e.1));
        let [by_id, by_class, by_tag, _, by_attr] = maps;
        // スタイルに影響しうる属性: セレクタに現れるものと、見た目の指定や状態に使うもの
        let mut attrs_used = alloc::vec![0u8; n_atoms];
        for a in [
            k::STYLE,
            k::WIDTH,
            k::HEIGHT,
            k::MULTIPLE,
            k::BGCOLOR,
            k::TEXT,
            k::COLOR,
            k::SIZE,
            k::ALIGN,
            k::VALIGN,
            k::NOWRAP,
            k::BORDER,
            k::LANG,
            k::DIR,
            k::VALUE,
            k::PART,
        ]
        .into_iter()
        .chain(PRESENTATION)
        {
            attrs_used[a.as_u32() as usize] = 2;
        }
        for a in [k::DISABLED, k::CHECKED, k::SELECTED, k::REQUIRED, k::READONLY, k::PLACEHOLDER, k::HIDDEN, k::HREF] {
            attrs_used[a.as_u32() as usize] = 1;
        }
        for c in &sheets.selectors.comps {
            if let Comp::Attr { lower, exact, op, .. } = *c {
                for a in [lower, exact] {
                    if let Some(slot) = attrs_used.get_mut(a.as_u32() as usize) {
                        *slot = (*slot).max(if op == super::selector::AttrOp::Exists { 1 } else { 2 });
                    }
                }
            }
        }
        let lists = ranges.iter().flat_map(|r| [r.rule.start, r.rule.end]).filter(|&l| l != NO_LIST);
        let deps = update::Deps::scan(&sheets.selectors, entries.iter().map(|e| e.sel), lists, n_atoms);
        Cascade { sheets, env: *env, entries, by_id, by_class, by_tag, universal, by_attr, list, special, layers, attrs_used, deps, registered, conds, ranges, keyframes, dims: core::cell::Cell::new(None) }
    }

    // 宣言の強さ。rank はレイヤーの順位（0 は UA）
    fn level(&self, ctx: u32, rank: u32, important: bool) -> u32 {
        let n = self.layers + 1;
        if important { 1 + CTXS * n + (CTXS - 1 - ctx) * n + (self.layers - rank) } else { 1 + ctx * n + rank }
    }

    fn special(&self, kind: usize, scope: u16) -> &[Cand] {
        let list = &self.special[kind];
        let start = list.partition_point(|c| c.scope < scope);
        let end = list.partition_point(|c| c.scope <= scope);
        &list[start..end]
    }

    /// 選ばれた規則（セレクタ単位）の数
    pub fn rule_count(&self) -> usize {
        self.entries.len()
    }

    /// 文書の全要素のスタイルを計算する
    pub fn compute(&self, doc: &Document, states: &States) -> Styles {
        let mut c = Computer::new(self, doc);
        c.prepare(states);
        c.run();
        c.styles
    }

    /// `compute` と同じ結果に、`update` で差分更新するための下ごしらえをつけて返す
    pub fn compute_live(&self, doc: &Document, states: &States) -> Styles {
        self.live_with(doc, states, None, Containers::default())
    }

    /// `compute_live` に加えて、アニメーションとトランジションを時刻 now（1/1000 秒）から動かす。
    /// `old` があれば、その中で動いているアニメーションを引き継ぐ
    pub fn compute_moving(&self, doc: &Document, states: &States, now: f64, old: Option<&mut Styles>) -> Styles {
        let mut containers = Containers::default();
        let mut motions = match old {
            Some(old) => {
                containers.known = core::mem::take(&mut old.containers.known);
                old.carry_motions()
            }
            None => None,
        }
        .unwrap_or_default();
        motions.now = now;
        let mut styles = self.live_with(doc, states, Some(motions), containers);
        styles.arrive();
        styles
    }

    fn live_with(&self, doc: &Document, states: &States, motions: Option<alloc::boxed::Box<anim::Motions>>, containers: Containers) -> Styles {
        let mut c = Computer::new(self, doc);
        c.styles.motions = motions;
        c.styles.containers = containers;
        c.log_has();
        c.prepare(states);
        c.run();
        c.into_live(states)
    }

    /// 結果の使い回しをせず、要素を 1 つずつ計算する（`compute` と同じ結果になることを確かめるためのもの）
    #[doc(hidden)]
    pub fn compute_plain(&self, doc: &Document, states: &States) -> Styles {
        self.compute_without(doc, states, 0xFF)
    }

    #[doc(hidden)]
    pub fn compute_without(&self, doc: &Document, states: &States, mask: u8) -> Styles {
        let mut c = Computer::new(self, doc);
        c.plain = mask;
        c.match_cache.enabled = mask & 32 == 0;
        c.prepare(states);
        c.run();
        c.styles
    }
}

/// 計算済みスタイルの集まり。要素からは番号で指し、同じ内容は 1 つにまとめてある
pub struct Styles {
    /// ch・ic など、フォントの寸法に頼る単位を解いたか（Web フォントが読めたら計算し直す）
    font_units: bool,
    node_style: Vec<u32>,
    pseudo: Vec<(u32, u8, u32)>,
    /// pseudo にある要素の印（1 要素 1 ビット）と、それより前の印の数
    has_pseudo: Vec<(u64, u32)>,
    /// 印の順に並べた、pseudo の中の始まり
    pseudo_at: Vec<u32>,
    /// `Cascade::reveal` で計算した、display: none の中の要素（と擬似要素）のスタイル
    hidden: BTreeMap<(u32, u8), u32>,
    ids: Interner<StyleIds>,
    /// zoom で伸ばしたスタイルの番号（伸ばす前の番号から引く）と、ids をどこまで見たか
    zoomed: BTreeMap<u32, u32>,
    zoom_seen: usize,
    /// 縦書きの並べ方で使う、辺を論理の向きに読み替えたスタイル（`Axes::VERTICAL` の順。ids と同じ番号で引く）。使う向きだけ作る
    turned: [Vec<StyleIds>; 3],
    /// 使う向き（`Axes::VERTICAL` の順の bit）と、text をどこまで見たか
    turns: u8,
    turn_seen: usize,
    text: Interner<TextStyle>,
    boxs: Interner<BoxStyle>,
    size: Interner<SizeStyle>,
    border: Interner<BorderStyle>,
    flex: Interner<FlexStyle>,
    grid: Interner<GridStyle>,
    motion: Interner<MotionStyle>,
    pub(super) arena: Arena,
    /// カスタムプロパティの組。(名前の番号, 値の文字列の番号) を名前順に
    pub(super) custom: ListInterner<(u32, u32)>,
    /// 計算時に現れた、カスタムプロパティの名前（番号に 0x4000_0000 を足して使う）
    pub(super) local_names: StrInterner,
    stats: Stats,
    /// `compute_live` で作ったときだけ持つ、差分更新のための下ごしらえ
    live: Option<alloc::boxed::Box<update::Live>>,
    /// 実行中のアニメーションとトランジション。時刻を伝えない使い方なら None
    motions: Option<alloc::boxed::Box<anim::Motions>>,
    containers: Containers,
    /// style 属性に cqw などの単位がある
    cq: bool,
}

/// 計算の内訳
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    /// スタイルを計算した要素の数
    pub elements: u32,
    /// 直前の兄弟のスタイルをそのまま使った数
    pub shared: u32,
    /// 当てはまる規則の組が以前と同じで、結果を使い回した数
    pub reused: u32,
    /// 値を決めるところまで計算した数
    pub cascaded: u32,
    /// セレクタの照合を試みた回数と、ブルームフィルタで照合せずに済ませた回数
    pub matched: u32,
    pub rejected: u32,
    /// 照合が兄弟の位置や子に頼ったため、兄弟が使い回せなかった要素の数
    pub by_sibling: u32,
    pub by_children: u32,
    /// 祖先の兄弟や子に頼ったため、ほかの場所の同じ形の要素が使い回せなかった数
    pub by_ancestor: u32,
    /// 要素の形の種類と、根からの形の並びの種類
    pub shapes: u32,
    pub chains: u32,
}

/// 1 つの要素の計算済みスタイル
#[derive(Clone, Copy)]
pub struct Style<'a> {
    pub text: &'a TextStyle,
    pub boxs: &'a BoxStyle,
    pub size: &'a SizeStyle,
    pub border: &'a BorderStyle,
    pub flex: &'a FlexStyle,
    pub grid: &'a GridStyle,
    pub motion: &'a MotionStyle,
    /// 祖先の分も掛けた zoom（16.16）。used のスタイルでは、長さはもう伸びている
    pub zoom: i32,
}

impl Cascade<'_> {
    /// 並べた結果のコンテナの大きさで、スタイルが変わりうるか
    pub fn sized(&self, styles: &Styles) -> bool {
        !self.conds.is_empty() || self.sheets.cq || styles.cq
    }
}

impl Styles {
    /// コンテナ（container-type が normal でない要素）
    pub fn containers(&self, doc: &Document) -> Vec<NodeId> {
        let is = |b: &BoxStyle| b.container_type & CONTAINER_INLINE != 0;
        if !self.boxs.items.iter().any(is) {
            return Vec::new();
        }
        let nodes = self.node_style.iter().enumerate().filter(|&(_, &id)| self.view(id).is_some_and(|s| is(s.boxs)));
        nodes.map(|(i, _)| NodeId(i as u32)).filter(|&n| doc.is_alive(n)).collect()
    }

    /// 並べた結果のコンテナの中身の大きさ（1/64 px）を伝える。
    /// 変わっていて、次の `Cascade::update` で計算し直すなら true
    pub fn set_containers(&mut self, sizes: &[(NodeId, i32, i32)]) -> bool {
        let old = core::mem::take(&mut self.containers.known);
        let mut known = BTreeMap::new();
        let mut resized = Vec::new();
        let mut first = true;
        for &(n, width, height) in sizes {
            let Some(st) = self.get(n) else { continue };
            let kind = st.boxs.container_type;
            let same = old.get(&n.0).map(|k| k.kind == kind && k.width == width && (k.height == height || kind & CONTAINER_SIZE != CONTAINER_SIZE));
            if same != Some(true) {
                resized.push(n.0);
                first &= same.is_none();
            }
            let names = self.arena.words.get(st.boxs.container_name).iter().map(|&w| self.arena.strs.get(w).into()).collect();
            known.insert(n.0, Known { width, height, kind, names });
        }
        let any = !resized.is_empty();
        self.containers = Containers { known, resized, first };
        any
    }

    /// ch・ic など、フォントの寸法に頼る単位を使っているか
    pub fn uses_font_units(&self) -> bool {
        self.font_units
    }

    fn new(nodes: usize) -> Styles {
        let mut s = Styles {
            font_units: false,
            node_style: alloc::vec![NONE; nodes],
            pseudo: Vec::new(),
            has_pseudo: Vec::new(),
            pseudo_at: Vec::new(),
            hidden: BTreeMap::new(),
            ids: Interner::new(),
            zoomed: BTreeMap::new(),
            zoom_seen: 0,
            turned: Default::default(),
            turns: 0,
            turn_seen: 0,
            text: Interner::new(),
            boxs: Interner::new(),
            size: Interner::new(),
            border: Interner::new(),
            flex: Interner::new(),
            grid: Interner::new(),
            motion: Interner::new(),
            arena: Arena::new(),
            custom: ListInterner::new(),
            local_names: StrInterner::new(),
            stats: Stats::default(),
            live: None,
            motions: None,
            containers: Containers::default(),
            cq: false,
        };
        // 0 番は初期値
        s.text.intern(&TextStyle::initial());
        s.boxs.intern(&finish_box(BoxStyle::initial(), Color::BLACK));
        s.size.intern(&SizeStyle::initial());
        let mut b = BorderStyle::initial();
        b.finish(Color::BLACK);
        s.border.intern(&b);
        s.flex.intern(&FlexStyle::initial());
        s.grid.intern(&GridStyle::initial());
        s.motion.intern(&MotionStyle::initial());
        s
    }

    fn view(&self, id: u32) -> Option<Style<'_>> {
        Some(self.group(self.ids.items.get(id as usize)?))
    }

    fn group(&self, ids: &StyleIds) -> Style<'_> {
        Style {
            text: &self.text.items[ids.text as usize],
            boxs: &self.boxs.items[ids.boxs as usize],
            size: &self.size.items[ids.size as usize],
            border: &self.border.items[ids.border as usize],
            flex: &self.flex.items[ids.flex as usize],
            grid: &self.grid.items[ids.grid as usize],
            motion: &self.motion.items[ids.motion as usize],
            zoom: self.text.items[ids.text as usize].zoom,
        }
    }

    /// 無名の箱のスタイル。継承する値は parent から、ほかは初期値
    pub fn anonymous<'a>(&'a self, parent: Style<'a>) -> Style<'a> {
        Style {
            text: parent.text,
            boxs: &self.boxs.items[0],
            size: &self.size.items[0],
            border: &self.border.items[0],
            flex: &self.flex.items[0],
            grid: &self.grid.items[0],
            motion: &self.motion.items[0],
            zoom: parent.zoom,
        }
    }

    /// 要素の計算済みスタイル。要素でないノードと、display: none の中の要素は None
    pub fn get(&self, node: NodeId) -> Option<Style<'_>> {
        self.view(*self.node_style.get(node.index())?)
    }

    /// 2 つの要素のスタイルが同じか（どちらもスタイルのない要素も同じとみなす）
    pub fn same_style(&self, a: NodeId, b: NodeId) -> bool {
        let id = |n: NodeId| self.node_style.get(n.index()).filter(|&&id| id != NONE);
        id(a) == id(b)
    }

    /// 並べるときに使うスタイル。zoom で伸ばした長さが入る
    pub fn used(&self, node: NodeId) -> Option<Style<'_>> {
        self.zoomed_view(*self.node_style.get(node.index())?)
    }

    /// 並べるときに使う、擬似要素のスタイル
    pub fn used_pseudo(&self, node: NodeId, which: Pseudo) -> Option<Style<'_>> {
        self.zoomed_view(self.pseudo_id(node, which)?)
    }

    /// used の、辺を axes の論理の向きに読み替えたもの
    pub fn used_along(&self, node: NodeId, axes: Axes) -> Option<Style<'_>> {
        self.along(*self.node_style.get(node.index())?, axes)
    }

    /// used_pseudo の、辺を axes の論理の向きに読み替えたもの
    pub fn used_pseudo_along(&self, node: NodeId, which: Pseudo, axes: Axes) -> Option<Style<'_>> {
        self.along(self.pseudo_id(node, which)?, axes)
    }

    fn along(&self, id: u32, axes: Axes) -> Option<Style<'_>> {
        let Some(at) = Axes::VERTICAL.iter().position(|&a| a == axes) else { return self.zoomed_view(id) };
        let zoom = self.view(id)?.zoom;
        let id = if zoom == ONE { id } else { *self.zoomed.get(&id)? };
        Some(Style { zoom, ..self.group(self.turned[at].get(id as usize)?) })
    }

    /// 縦書きの要素があるか
    pub fn has_vertical(&self) -> bool {
        self.turns != 0
    }

    // 縦書きの文書なら、新しくできたスタイルの、辺を読み替えたものを作っておく
    fn apply_axes(&mut self) {
        for t in &self.text.items[self.turn_seen..] {
            if let Some(at) = Axes::VERTICAL.iter().position(|&a| a == t.writing_mode.axes()) {
                self.turns |= 1 << at;
            }
        }
        self.turn_seen = self.text.items.len();
        for (at, axes) in Axes::VERTICAL.into_iter().enumerate().filter(|(at, _)| self.turns & 1 << at != 0) {
            while let Some(&ids) = self.ids.items.get(self.turned[at].len()) {
                let boxs = self.boxs.items[ids.boxs as usize].turned();
                let size = self.size.items[ids.size as usize].turned(axes);
                let border = self.border.items[ids.border as usize].turned(axes);
                let ids = StyleIds { boxs: self.boxs.intern(&boxs), size: self.size.intern(&size), border: self.border.intern(&border), ..ids };
                self.turned[at].push(ids);
            }
        }
    }

    fn zoomed_view(&self, id: u32) -> Option<Style<'_>> {
        let st = self.view(id)?;
        if st.zoom == ONE {
            return Some(st);
        }
        Some(Style { zoom: st.zoom, ..self.view(*self.zoomed.get(&id)?)? })
    }

    /// 祖先の分も掛けた zoom（16.16）
    pub fn zoom(&self, node: NodeId) -> i32 {
        if self.zoomed.is_empty() { ONE } else { self.get(node).map_or(ONE, |s| s.zoom) }
    }

    /// 新しくできたスタイルのうち、zoom のあるものを伸ばしておく
    fn apply_zoom(&mut self) {
        while let Some(&ids) = self.ids.items.get(self.zoom_seen) {
            let id = self.zoom_seen as u32;
            self.zoom_seen += 1;
            let by = self.text.items[ids.text as usize].zoom;
            if by == ONE {
                continue;
            }
            let mut z = super::zoom::Zoom { by, arena: &mut self.arena };
            let text = z.text(&self.text.items[ids.text as usize]);
            let boxs = z.boxs(&self.boxs.items[ids.boxs as usize]);
            let size = z.size(&self.size.items[ids.size as usize]);
            let border = z.border(&self.border.items[ids.border as usize]);
            let flex = z.flex(&self.flex.items[ids.flex as usize]);
            let grid = z.grid(&self.grid.items[ids.grid as usize]);
            let to = StyleIds {
                text: self.text.intern(&text),
                boxs: self.boxs.intern(&boxs),
                size: self.size.intern(&size),
                border: self.border.intern(&border),
                flex: self.flex.intern(&flex),
                grid: self.grid.intern(&grid),
                motion: ids.motion,
            };
            let to = self.ids.intern(&to);
            self.zoomed.insert(id, to);
        }
    }

    /// スタイルの番号。同じ番号なら同じ内容
    pub fn id(&self, node: NodeId) -> Option<u32> {
        self.node_style.get(node.index()).copied().filter(|&id| id != NONE)
    }

    /// 擬似要素のスタイル（::before / ::after は content が none でないもの、::marker / ::placeholder は当てはまる規則があるもの）
    pub fn pseudo(&self, node: NodeId, which: Pseudo) -> Option<Style<'_>> {
        self.view(self.pseudo_id(node, which)?)
    }

    /// 要素の擬似要素が pseudo のどこから並んでいるか
    #[inline]
    fn pseudo_start(&self, node: NodeId) -> Option<usize> {
        let &(marks, before) = self.has_pseudo.get(node.0 as usize / 64)?;
        let bit = 1 << (node.0 % 64);
        if marks & bit == 0 {
            return None;
        }
        self.pseudo_at.get(before as usize + (marks & (bit - 1)).count_ones() as usize).map(|&at| at as usize)
    }

    /// スタイルのある擬似要素を持つか
    #[inline]
    pub fn has_pseudo(&self, node: NodeId) -> bool {
        self.pseudo_start(node).is_some()
    }

    #[inline]
    fn pseudo_id(&self, node: NodeId, which: Pseudo) -> Option<u32> {
        let at = self.pseudo_start(node)?;
        self.pseudo.get(at..)?.iter().take_while(|e| e.0 == node.0).find(|e| e.1 == which as u8).map(|e| e.2)
    }

    /// `Cascade::reveal` で計算したスタイル
    pub fn hidden(&self, node: NodeId, which: Option<Pseudo>) -> Option<Style<'_>> {
        self.view(*self.hidden.get(&(node.0, which.map_or(0, |p| p as u8)))?)
    }

    fn mark_pseudo(&mut self) {
        self.has_pseudo.clear();
        self.has_pseudo.resize(self.pseudo.last().map_or(0, |e| e.0 as usize / 64 + 1), (0, 0));
        self.pseudo_at.clear();
        let mut last = None;
        for (i, e) in self.pseudo.iter().enumerate() {
            if last.replace(e.0) != Some(e.0) {
                self.has_pseudo[e.0 as usize / 64].0 |= 1 << (e.0 % 64);
                self.pseudo_at.push(i as u32);
            }
        }
        let mut before = 0;
        for w in &mut self.has_pseudo {
            w.1 = before;
            before += w.0.count_ones();
        }
    }

    /// 割合の混ざった長さを、基準の長さ（1/64 px）を与えて求める。auto などは None
    pub fn resolve(&self, len: Len, base: i32) -> Option<i32> {
        match len {
            Len::Px(v) => Some(v),
            Len::Percent(p) => Some(value::percent_of(p, base)),
            Len::Calc(id) => Some(value::eval(self.arena.calcs.get(id), base)),
            _ => None,
        }
    }

    /// calc() の式
    pub fn calc(&self, id: u32) -> &[CalcOp] {
        self.arena.calcs.get(id)
    }

    pub fn font_family(&self, id: u32) -> &[Family] {
        self.arena.families.get(id)
    }

    /// stroke-dasharray の (% なら 1, 値)
    pub fn dash_array(&self, id: u32) -> &[(u32, i32)] {
        self.arena.counters.get(id)
    }

    /// font-variation-settings の (軸の名前, 16.16 の値) と、font-feature-settings の (機能の名前, 値)
    pub fn font_variations(&self, id: u32) -> &[(u32, i32)] {
        self.arena.counters.get(id)
    }

    pub fn content(&self, id: u32) -> &[ContentItem] {
        self.arena.contents.get(id)
    }

    pub fn tracks(&self, id: u32) -> &[Track] {
        self.arena.tracks.get(id)
    }

    pub fn areas(&self, id: u32) -> &[GridArea] {
        self.arena.areas.get(id)
    }

    /// 変換の関数の並び（`BorderStyle::transform` など）
    pub fn transform_list(&self, id: u32) -> &[TransformFn] {
        self.arena.transforms.get(id)
    }

    pub fn filters(&self, id: u32) -> &[FilterFn] {
        self.arena.filters.get(id)
    }

    /// 切り抜く形（`BorderStyle::clip_path` / `clip`）
    /// border-image-slice・width・outset の値（上右下左。slice は fill があれば最後に Fill）。空なら初期値
    pub fn border_image_list(&self, id: u32) -> &[BiVal] {
        self.arena.bvals.get(id)
    }

    pub fn clip_shape(&self, id: u32) -> &[ClipPart] {
        self.arena.clips.get(id)
    }

    /// 影の並び（`BorderStyle::box_shadow`）。先頭がいちばん手前
    pub fn shadows(&self, id: u32) -> &[Shadow] {
        self.arena.shadows.get(id)
    }

    /// mix-blend-mode を使う要素がありうるか
    pub fn blends(&self) -> bool {
        self.boxs.items.iter().any(|b| b.mix_blend_mode != Blend::Normal)
    }

    /// 画像の並び（`BorderStyle::background_image` / `mask_image`）。先頭がいちばん手前
    pub fn images(&self, id: u32) -> &[Image] {
        self.arena.images.get(id)
    }

    /// グラデーション（`Image::Gradient`）。先頭が種類、残りが停止点と中間点
    pub fn gradient(&self, id: u32) -> &[GradientPart] {
        self.arena.gradients.get(id)
    }

    fn image_layer(&self, ids: [u32; 7], i: usize) -> Option<ImageLayer> {
        let image = *self.arena.images.get(ids[0]).get(i)?;
        // 画像より少ない並びは繰り返して使い、書かれていなければ初期値
        fn pick<T: Copy>(list: &[T], i: usize, default: T) -> T {
            if list.is_empty() { default } else { list[i % list.len()] }
        }
        Some(ImageLayer {
            image,
            position: [
                pick(self.arena.positions.get(ids[1]), i, [Len::Percent(0); 2])[0],
                pick(self.arena.positions.get(ids[6]), i, [Len::Percent(0); 2])[1],
            ],
            size: pick(self.arena.image_sizes.get(ids[2]), i, ImageSize::Size([Len::Auto; 2])),
            repeat: pick(self.arena.image_repeats.get(ids[3]), i, [ImageRepeat::Repeat; 2]),
            origin: pick(self.arena.bg_boxes.get(ids[4]), i, BoxArea::PaddingBox),
            clip: pick(self.arena.bg_boxes.get(ids[5]), i, BoxArea::BorderBox),
        })
    }

    /// 背景画像の i 番目の層（0 がいちばん手前）。層の数は `images(b.background_image).len()`
    pub fn background_layer(&self, b: &BorderStyle, i: usize) -> Option<ImageLayer> {
        self.image_layer(
            [
                b.background_image,
                b.background_position[0],
                b.background_size,
                b.background_repeat,
                b.background_origin,
                b.background_clip,
                b.background_position[1],
            ],
            i,
        )
    }

    /// 背景色を切り抜く範囲。いちばん奥の層の background-clip（CSS Backgrounds 3 §3.7）
    pub fn background_color_clip(&self, b: &BorderStyle) -> BoxArea {
        let n = self.arena.images.get(b.background_image).len().max(1);
        let list = self.arena.bg_boxes.get(b.background_clip);
        if list.is_empty() { BoxArea::BorderBox } else { list[(n - 1) % list.len()] }
    }

    /// マスク画像の i 番目の層
    pub fn mask_layer(&self, b: &BorderStyle, i: usize) -> Option<ImageLayer> {
        let mut layer = self.image_layer([b.mask_image, b.mask_position, b.mask_size, b.mask_repeat, b.mask_origin, b.mask_clip, b.mask_position], i)?;
        if b.mask_origin == 0 {
            layer.origin = BoxArea::BorderBox;
        }
        Some(layer)
    }

    /// mask-composite の i 番目（0 add、1 subtract、2 intersect、3 exclude）
    pub fn mask_composite(&self, b: &BorderStyle, i: usize) -> u32 {
        let list = self.arena.words.get(b.mask_composite);
        if list.is_empty() { 0 } else { list[i % list.len()] }
    }

    /// counter-reset などの (名前, 値) の並び
    pub fn counters(&self, id: u32) -> &[(u32, i32)] {
        self.arena.counters.get(id)
    }

    /// フォント名・content の文字列・線や領域の名前
    pub fn string(&self, id: u32) -> &str {
        self.arena.strs.get(id)
    }

    /// 異なるスタイルの数
    pub fn unique(&self) -> usize {
        self.ids.items.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// 確保しているメモリ量（バイト）
    pub fn memory(&self) -> usize {
        self.node_style.capacity() * 4
            + self.pseudo.capacity() * 12
            + self.has_pseudo.capacity() * 16
            + self.pseudo_at.capacity() * 4
            + self.ids.memory()
            + self.text.memory()
            + self.boxs.memory()
            + self.size.memory()
            + self.border.memory()
            + self.flex.memory()
            + self.grid.memory()
            + self.motion.memory()
            + self.arena.memory()
            + self.custom.memory()
    }
}

// 行の高さ（normal は font-size の 1.2 倍とみなす）
fn line_height(text: &TextStyle) -> i32 {
    match text.line_height {
        LineHeight::Normal => (text.font_size as i64 * 6 / 5) as i32,
        LineHeight::Number(n) => value::clamp_i32((n as i64 * text.font_size as i64) >> 16),
        LineHeight::Length(v) => v,
    }
}

fn finish_box(mut b: BoxStyle, color: Color) -> BoxStyle {
    // 線を引かないなら色は使わないので、同じ値にそろえる（まとめやすくする）
    if b.text_decoration_line == 0 {
        b.text_decoration_color = Color::BLACK;
    } else if b.decoration_current {
        b.text_decoration_color = color;
    }
    b.decoration_current = false;
    // 片方の軸だけがスクロールするなら、もう片方も visible・clip ではいられない
    let scrolls = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
    if scrolls(b.overflow_x) != scrolls(b.overflow_y) {
        for o in [&mut b.overflow_x, &mut b.overflow_y] {
            *o = match *o {
                Overflow::Visible => Overflow::Auto,
                Overflow::Clip => Overflow::Hidden,
                o => o,
            };
        }
    }
    // -webkit-line-clamp の効く -webkit-box は、ブロックコンテナになる
    if b.webkit_box != 0 && b.box_orient_vertical && b.cont != Continue::Normal {
        b.display = if b.webkit_box == 1 { Display::FlowRoot } else { Display::InlineBlock };
    }
    b
}

// 当てはまった宣言ブロック（ふつうの宣言と !important の宣言は別々に並べる）
#[derive(Clone, Copy)]
struct Matched {
    level: u32,
    spec: u32,
    /// @scope の根に近いほど大きい。範囲がなければ 0
    near: u32,
    order: u32,
    block: u32,
    important: bool,
    ua: bool,
}

/// 親のスタイルと当てはまったブロックの並びから求めた、スタイルの番号
struct StyleResults {
    keys: ListInterner<u64>,
    ids: Vec<u32>,
}

impl StyleResults {
    /// 差分更新のために覚えておく数の上限
    const KEPT: usize = 2048;
    /// 覚えておくキーの長さの合計の上限
    const KEPT_LEN: usize = 1 << 16;

    fn new() -> StyleResults {
        StyleResults { keys: ListInterner::new(), ids: Vec::new() }
    }

    /// 次の差分更新に引き継ぐ。多すぎれば捨てる
    fn keep(&mut self) -> StyleResults {
        let kept = core::mem::replace(self, StyleResults::new());
        if kept.ids.len() > StyleResults::KEPT || kept.keys.items.len() > StyleResults::KEPT_LEN { StyleResults::new() } else { kept }
    }
}

/// 区別するレイヤーの数の上限
const MAX_LAYERS: u16 = 16000;

/// 計算時に作る宣言（style 属性、var() を置き換えた値、属性による見た目の指定）につける印
const LOCAL: u32 = 0x8000_0000;

/// 親を見て決める text-align（計算値には残らない）。match-parent、th の既定、table の既定
const TA_MATCH: i32 = crate::css::props::TA_MATCH;
const TA_TH: i32 = 101;
const TA_TABLE: i32 = 102;

const BORDER_WIDTHS: [Prop; 4] = [Prop::BorderTopWidth, Prop::BorderRightWidth, Prop::BorderBottomWidth, Prop::BorderLeftWidth];
const BORDER_STYLES: [Prop; 4] = [Prop::BorderTopStyle, Prop::BorderRightStyle, Prop::BorderBottomStyle, Prop::BorderLeftStyle];

/// HTML の rules for parsing dimension values: 「数」か「数%」
fn dimension(s: &str) -> Option<(Vk, i32)> {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '+').as_bytes();
    let mut i = 0;
    let mut n = 0i64;
    while let Some(d) = s.get(i).filter(|c| c.is_ascii_digit()) {
        n = (n * 10 + (d - b'0') as i64).min(1 << 20);
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let mut milli = n * 1000;
    if s.get(i) == Some(&b'.') {
        i += 1;
        let mut unit = 100;
        while let Some(d) = s.get(i).filter(|c| c.is_ascii_digit()) {
            milli += (d - b'0') as i64 * unit;
            unit /= 10;
            i += 1;
        }
    }
    if s.get(i) == Some(&b'%') {
        Some((Vk::Pct, (milli.min(10_000_000) * ONE as i64 / 1000) as i32))
    } else {
        Some((Vk::Px, (milli * PX as i64 / 1000) as i32))
    }
}

/// HTML の rules for parsing a legacy color value
fn legacy_color(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if s.bytes().all(|c| c.is_ascii_alphabetic()) {
        let mut tk = Tokens::new();
        tk.tokenize(s);
        // currentcolor などは名前の色ではない
        if let Some(value::ColorValue::Rgba(c)) = value::parse_color(s, &tk, 0, tk.toks.len()) {
            return Some(c.0);
        }
    }
    let rgb = |r: u32, g: u32, b: u32| Some(r << 24 | g << 16 | b << 8 | 0xFF);
    let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0);
    let b = s.as_bytes();
    if b.len() == 4 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit) {
        return rgb(hex(b[1]) * 17, hex(b[2]) * 17, hex(b[3]) * 17);
    }
    let mut d: Vec<u8> = Vec::new();
    for c in s.chars() {
        if c as u32 > 0xFFFF {
            d.push(b'0');
        }
        d.push(if c.is_ascii() { c as u8 } else { b'0' });
    }
    d.truncate(128);
    if d[0] == b'#' {
        d.remove(0);
    }
    for c in &mut d {
        if !c.is_ascii_hexdigit() {
            *c = b'0';
        }
    }
    while d.is_empty() || d.len() % 3 != 0 {
        d.push(b'0');
    }
    let len = d.len() / 3;
    let mut parts: Vec<&[u8]> = d.chunks(len).collect();
    if len > 8 {
        for p in &mut parts {
            *p = &p[len - 8..];
        }
    }
    while parts[0].len() > 2 && parts.iter().all(|p| p[0] == b'0') {
        for p in &mut parts {
            *p = &p[1..];
        }
    }
    let two = |p: &[u8]| p.iter().take(2).fold(0, |n, &c| n * 16 + hex(c));
    rgb(two(parts[0]), two(parts[1]), two(parts[2]))
}

struct LocalNames<'a> {
    atoms: &'a Atoms,
    extra: &'a mut StrInterner,
}

impl Names for LocalNames<'_> {
    fn custom(&mut self, name: &str) -> u32 {
        match self.atoms.get(name) {
            Some(a) => a.as_u32(),
            None => 0x4000_0000 | self.extra.intern(name),
        }
    }
}

struct Frame {
    node: u32,
    next_child: u32,
    style: u32,
    // 最近計算した子のうち、スタイルを使い回せるもの（ノード、その ::before・::after、根からの形の番号）
    recent: [(u32, [u32; KEPT], u32); RECENT],
    // 根からこの要素までの「形」（名前・ID・クラス・属性・印）の並びにつけた番号
    chain: u32,
}

/// スタイルを計算する擬似要素
const KEPT_PSEUDO: [Pseudo; KEPT] = [Pseudo::Before, Pseudo::After, Pseudo::Marker, Pseudo::FirstLetter, Pseudo::Placeholder, Pseudo::Backdrop, Pseudo::Scrollbar];
const KEPT: usize = 7;
const RECENT: usize = 4;

struct Computer<'a> {
    /// フォントの寸法を引く口（`Cascade::with_dims`）と、引いた結果（フォントごと）
    dims: Option<core::ptr::NonNull<DimsFn<'static>>>,
    dims_known: BTreeMap<(u32, u16, bool, i32), (i32, i32, i32, i32)>,
    // 結果の使い回しをしない（検証用）
    plain: u8,
    c: &'a Cascade<'a>,
    sheets: &'a StyleSheets,
    doc: &'a Document,
    styles: Styles,
    info: Vec<ElemInfo>,
    classes: Vec<u32>,
    xlat: Vec<u32>,
    root: u32,
    units: Units,
    bloom: Vec<u8>,
    matched: Vec<Matched>,
    matched_pseudo: [Vec<Matched>; KEPT],
    /// 計算中の要素がトップレイヤーにあるか
    on_top: bool,
    // プロパティごとの勝った宣言
    winners: [Decl; PROP_COUNT],
    winner_level: [u32; PROP_COUNT],
    stamp: [u32; PROP_COUNT],
    generation: u32,
    touched: Vec<u16>,
    /// 計算中の要素を右から左へ書くか
    flow: Flow,
    customs: Vec<(u32, u32)>,
    /// currentcolor の色
    current: Color,
    match_cache: MatchCache,
    // 使い回しの表。どれも、鍵の中身そのものを比べて引く（ハッシュが同じだけでは使い回さない）
    keybuf: Vec<u64>,
    results: StyleResults,
    /// この計算でしか通じない宣言（style 属性など）を含むもの
    local_results: StyleResults,
    shape_table: Table,
    shape_reps: Vec<u32>,
    chains: Interner<(u32, u32)>,
    // 根からの形の並びごとに、最後に計算した結果を 1 つ覚える（親のスタイル, スタイル, ::before と ::after）
    chain_cache: Vec<(u32, u32, [u32; KEPT])>,
    // 計算時に作る宣言
    local_decls: Vec<Decl>,
    inline_important: Vec<Decl>,
    local_blocks: Vec<(u32, u32, u32)>,
    local_texts: Texts,
    inline_strs: StrInterner,
    inline_blocks: Vec<u32>,
    hint_keys: ListInterner<u64>,
    hint_blocks: Vec<u32>,
    custom_keys: ListInterner<u64>,
    custom_results: Vec<u32>,
    custom_bases: Vec<u32>,
    pending_keys: ListInterner<u64>,
    pending_results: Vec<(u32, u32)>,
    refs_memo: Memo,
    refs_ranges: Vec<(u32, u32)>,
    refs: Vec<u32>,
    tk: Tokens,
    buf: String,
    ops: Vec<CalcOp>,
    scratch: Arena,
    // ノード → その木の根（shadow のある文書だけ。なければ空）
    trees: Vec<u32>,
    /// 差分更新中か。true なら、計算した要素を `visited` に記録する
    resume: bool,
    visited: Vec<u32>,
    pseudo_seq: Vec<u32>,
    /// 差分更新中、計算（消去）する直前のスタイル (要素, 番号)。変化の種類を調べるのに使う
    prior: Vec<(u32, u32)>,
    /// 差分更新の前の ::before などの一覧
    old_pseudo: Vec<(u32, u8, u32)>,
    /// 全体を計算し直すときの、前のスタイルと ::before などの一覧
    prev: Option<(Vec<u32>, Vec<(u32, u8, u32)>)>,
    /// 継承しないのに inherit で写したプロパティ
    explicit: Vec<u16>,
    /// cqw などの単位を使うか
    cq: bool,
    /// (条件, 問い合わせを始める要素) → 当てはまるか
    cond_memo: BTreeMap<(u32, u32), bool>,
    range_memo: RangeMemo,
    /// コンテナの大きさの変化に合わせて計算し直している（トランジションを始めない）
    still: bool,
}

// 書く向きで辺が決まる宣言を、辺の決まったプロパティの宣言にする。var() を含む宣言の aux には、向きを残す
fn physical(d: Decl, flow: Flow) -> Decl {
    if d.prop & LOGICAL == 0 {
        return d;
    }
    let prop = d.prop & !LOGICAL;
    let aux = if d.kind == Vk::Pending { flow.code() } else { d.aux };
    Decl { prop: flow.physical(prop).unwrap_or(prop), aux, ..d }
}

const EMPTY_DECL: Decl = Decl { prop: 0, kind: Vk::Wide, aux: 0, v: 0, x: 0 };

// プロパティが属するグループ
const G_TEXT: u8 = 0;
const G_BOX: u8 = 1;
const G_SIZE: u8 = 2;
const G_BORDER: u8 = 3;
const G_FLEX: u8 = 4;
const G_GRID: u8 = 5;
const G_MOTION: u8 = 6;

fn group_of(prop: u16) -> u8 {
    if prop < Prop::Display as u16 {
        G_TEXT
    } else if prop < Prop::Width as u16 {
        G_BOX
    } else if prop < Prop::BorderTopWidth as u16 {
        G_SIZE
    } else if prop < Prop::FlexDirection as u16 {
        G_BORDER
    } else if prop < Prop::GridTemplateColumns as u16 {
        G_FLEX
    } else if prop < Prop::AnimationName as u16 {
        G_GRID
    } else {
        G_MOTION
    }
}

// 値を決める途中の、7 つのグループ
#[derive(Clone)]
struct Work {
    text: TextStyle,
    boxs: BoxStyle,
    size: SizeStyle,
    border: BorderStyle,
    flex: FlexStyle,
    grid: GridStyle,
    motion: MotionStyle,
}

// プロパティに対応するフィールドを写す（inherit と initial に使う）
macro_rules! copy_fields {
    ($prop:expr, $dst:expr, $src:expr; $($p:ident => $w:ident.$g:ident.$f:ident $([$i:expr])?,)*) => {
        match $prop {
            $(Prop::$p => $dst.$g.$f$([$i])? = $src.$g.$f$([$i])?.clone(),)*
        }
    };
}

macro_rules! same_fields {
    ($prop:expr, $a:expr, $b:expr; $($p:ident => $w:ident.$g:ident.$f:ident $([$i:expr])?,)*) => {
        match $prop {
            $(Prop::$p => $a.$g.$f$([$i])? == $b.$g.$f$([$i])?,)*
        }
    };
}

macro_rules! fields {
    ($go:ident, $prop:expr, $dst:expr, $src:expr) => { $go!($prop, $dst, $src;
        Color => w.text.color, FontFamily => w.text.font_family, FontSize => w.text.font_size,
        FontWeight => w.text.font_weight, FontStyle => w.text.font_style, LineHeight => w.text.line_height,
        TextAlign => w.text.text_align, TextTransform => w.text.text_transform, WhiteSpaceCollapse => w.text.white_space_collapse,
        TextWrapMode => w.text.text_wrap_mode, TextWrapStyle => w.text.text_wrap_style, TextSpacingTrim => w.text.text_spacing_trim, Hyphens => w.text.hyphens, TextJustify => w.text.text_justify, LineBreak => w.text.line_break, TextAlignLast => w.text.text_align_last, FontVariationSettings => w.text.font_variations,
        FontFeatureSettings => w.text.font_features, FontKerning => w.text.font_kerning, FontVariantLigatures => w.text.font_ligatures,
        FontVariantNumeric => w.text.font_numeric, FontVariantCaps => w.text.font_caps,
        WordBreak => w.text.word_break, OverflowWrap => w.text.overflow_wrap, LetterSpacing => w.text.letter_spacing,
        WordSpacing => w.text.word_spacing, TextIndent => w.text.text_indent, ListStyleType => w.text.list_style_type,
        ListStylePosition => w.text.list_style_position, Visibility => w.text.visibility, Direction => w.text.direction,
        WritingMode => w.text.writing_mode, TextOrientation => w.text.text_orientation, TextCombineUpright => w.text.text_combine, TextDecorationSkipInk => w.text.text_decoration_skip_ink,
        Cursor => w.text.cursor, BorderCollapse => w.text.border_collapse, BorderSpacingX => w.text.border_spacing[0],
        BorderSpacingY => w.text.border_spacing[1], CaptionSide => w.text.caption_side, EmptyCells => w.text.empty_cells,
        Fill => w.text.fill, Stroke => w.text.stroke, StrokeWidth => w.text.stroke_width,
        FillOpacity => w.text.fill_opacity, StrokeOpacity => w.text.stroke_opacity,
        StrokeLinecap => w.text.stroke_linecap, StrokeLinejoin => w.text.stroke_linejoin,
        StrokeMiterlimit => w.text.stroke_miterlimit, StrokeDasharray => w.text.stroke_dasharray,
        StrokeDashoffset => w.text.stroke_dashoffset, FillRule => w.text.fill_rule, ClipRule => w.text.clip_rule,
        TextAnchor => w.text.text_anchor, DominantBaseline => w.text.dominant_baseline,
        StopColor => w.boxs.stop_color, StopOpacity => w.boxs.stop_opacity,
        ImageRendering => w.text.image_rendering, FontSynthesisWeight => w.text.font_synthesis_weight,
        FontSynthesisStyle => w.text.font_synthesis_style,
        BlockEllipsis => w.text.block_ellipsis, Quotes => w.text.quotes, TabSize => w.text.tab_size,
        TextShadow => w.text.text_shadow, ListStyleImage => w.text.list_style_image, PointerEvents => w.text.pointer_events, WebkitTextFillColor => w.text.text_fill,
        OutlineWidth => w.border.outline_width, OutlineStyle => w.border.outline_style, OutlineColor => w.border.outline_color,
        OutlineOffset => w.border.outline_offset, ObjectFit => w.border.object_fit, ObjectPosition => w.border.object_position,
        BorderImageSource => w.border.border_image_source, BorderImageSlice => w.border.border_image_slice, BorderImageWidth => w.border.border_image_width,
        BorderImageOutset => w.border.border_image_outset, BorderImageRepeat => w.border.border_image_repeat,
        Display => w.boxs.display, Position => w.boxs.position, Float => w.boxs.float, Clear => w.boxs.clear,
        BoxSizing => w.boxs.box_sizing, OverflowX => w.boxs.overflow_x, OverflowY => w.boxs.overflow_y,
        ZIndex => w.boxs.z_index, Opacity => w.boxs.opacity, VerticalAlign => w.boxs.vertical_align,
        TextDecorationLine => w.boxs.text_decoration_line, TextDecorationStyle => w.boxs.text_decoration_style,
        TextDecorationColor => w.boxs.text_decoration_color, TextDecorationThickness => w.boxs.text_decoration_thickness, TextUnderlineOffset => w.text.text_underline_offset, TableLayout => w.boxs.table_layout,
        TextOverflow => w.boxs.text_overflow, MaxLines => w.boxs.max_lines, Continue => w.boxs.cont,
        WebkitBoxOrient => w.boxs.box_orient_vertical, Content => w.boxs.content, AspectRatio => w.boxs.aspect_ratio,
        CounterReset => w.boxs.counter_reset, CounterIncrement => w.boxs.counter_increment,
        ScrollbarWidth => w.boxs.scrollbar_width, ContentVisibility => w.boxs.content_visibility, Contain => w.boxs.contain,
        ContainerType => w.boxs.container_type, ContainerName => w.boxs.container_name, Isolation => w.boxs.isolation, MixBlendMode => w.boxs.mix_blend_mode, Zoom => w.boxs.zoom,
        CounterSet => w.boxs.counter_set, UserSelect => w.boxs.user_select, Appearance => w.boxs.appearance,
        Width => w.size.width, Height => w.size.height, MinWidth => w.size.min_width, MinHeight => w.size.min_height,
        MaxWidth => w.size.max_width, MaxHeight => w.size.max_height,
        ContainIntrinsicWidth => w.size.intrinsic[0], ContainIntrinsicHeight => w.size.intrinsic[1],
        MarginTop => w.size.margin[0], MarginRight => w.size.margin[1], MarginBottom => w.size.margin[2],
        MarginLeft => w.size.margin[3],
        PaddingTop => w.size.padding[0], PaddingRight => w.size.padding[1], PaddingBottom => w.size.padding[2],
        PaddingLeft => w.size.padding[3],
        Top => w.size.inset[0], Right => w.size.inset[1], Bottom => w.size.inset[2], Left => w.size.inset[3],
        BorderTopWidth => w.border.width[0], BorderRightWidth => w.border.width[1],
        BorderBottomWidth => w.border.width[2], BorderLeftWidth => w.border.width[3],
        BorderTopStyle => w.border.style[0], BorderRightStyle => w.border.style[1],
        BorderBottomStyle => w.border.style[2], BorderLeftStyle => w.border.style[3],
        BorderTopColor => w.border.color[0], BorderRightColor => w.border.color[1],
        BorderBottomColor => w.border.color[2], BorderLeftColor => w.border.color[3],
        BorderTopLeftRadius => w.border.radius[0], BorderTopRightRadius => w.border.radius[1],
        BorderBottomRightRadius => w.border.radius[2], BorderBottomLeftRadius => w.border.radius[3],
        BackgroundColor => w.border.background_color,
        BackgroundImage => w.border.background_image, BackgroundPositionX => w.border.background_position[0], BackgroundPositionY => w.border.background_position[1],
        BackgroundAttachment => w.border.background_attachment,
        BackgroundSize => w.border.background_size, BackgroundRepeat => w.border.background_repeat,
        BackgroundOrigin => w.border.background_origin, BackgroundClip => w.border.background_clip,
        MaskImage => w.border.mask_image, MaskPosition => w.border.mask_position, MaskSize => w.border.mask_size,
        MaskRepeat => w.border.mask_repeat, MaskOrigin => w.border.mask_origin, MaskClip => w.border.mask_clip,
        MaskComposite => w.border.mask_composite, ClipPath => w.border.clip_path, Clip => w.border.clip, BoxShadow => w.border.box_shadow,
        Transform => w.border.transform, TransformOrigin => w.border.transform_origin,
        TransformBox => w.border.transform_box, Translate => w.border.translate, Rotate => w.border.rotate,
        Scale => w.border.scale, Perspective => w.border.perspective, PerspectiveOrigin => w.border.perspective_origin,
        TransformStyle => w.border.transform_style, BackfaceVisibility => w.border.backface_visibility,
        Filter => w.border.filter, BackdropFilter => w.border.backdrop_filter,
        FlexDirection => w.flex.direction, FlexWrap => w.flex.wrap, FlexGrow => w.flex.grow, FlexShrink => w.flex.shrink,
        FlexBasis => w.flex.basis, JustifyContent => w.flex.justify_content, AlignItems => w.flex.align_items,
        AlignSelf => w.flex.align_self, AlignContent => w.flex.align_content, JustifyItems => w.flex.justify_items,
        JustifySelf => w.flex.justify_self, Order => w.flex.order, RowGap => w.flex.row_gap, ColumnGap => w.flex.column_gap,
        ColumnCount => w.flex.col_count, ColumnWidth => w.flex.col_width, ColumnRuleWidth => w.flex.rule_width,
        ColumnRuleStyle => w.flex.rule_style, ColumnRuleColor => w.flex.rule_color, ColumnSpan => w.flex.col_span_all,
        ColumnFill => w.flex.col_fill_auto, BreakInside => w.flex.avoid_inside,
        ScrollbarColor => w.flex.thumb, ScrollbarGutter => w.flex.gutter, OverflowClipMargin => w.flex.clip_margin,
        GridTemplateColumns => w.grid.template_columns, GridTemplateRows => w.grid.template_rows,
        GridTemplateAreas => w.grid.template_areas, GridAutoColumns => w.grid.auto_columns,
        GridAutoRows => w.grid.auto_rows, GridAutoFlow => w.grid.auto_flow, GridRowStart => w.grid.row_start,
        GridRowEnd => w.grid.row_end, GridColumnStart => w.grid.column_start, GridColumnEnd => w.grid.column_end,
        GridLanesDirection => w.grid.lanes, GridLanesPack => w.grid.lanes_dense, FitTolerance => w.grid.tolerance,
        AnimationName => w.motion.names, AnimationDuration => w.motion.durations, AnimationTimingFunction => w.motion.easings,
        AnimationDelay => w.motion.delays, AnimationIterationCount => w.motion.counts, AnimationDirection => w.motion.directions,
        AnimationFillMode => w.motion.fills, AnimationPlayState => w.motion.plays, AnimationTimeline => w.motion.timelines,
        AnimationRangeStart => w.motion.range_starts, AnimationRangeEnd => w.motion.range_ends,
        TransitionProperty => w.motion.props, TransitionDuration => w.motion.prop_durations,
        TransitionTimingFunction => w.motion.prop_easings, TransitionDelay => w.motion.prop_delays,
        TransitionBehavior => w.motion.behaviors,
    ) };
}

// 計算値が同じか
fn same_field(prop: Prop, a: &Work, b: &Work) -> bool {
    fields!(same_fields, prop, a, b) && (prop != Prop::TransformOrigin || a.border.origin_z == b.border.origin_z)
}

fn copy_field(prop: Prop, dst: &mut Work, src: &Work) {
    fields!(copy_fields, prop, dst, src);
    if prop == Prop::TransformOrigin {
        dst.border.origin_z = src.border.origin_z;
    }
    // 色を写したら、currentcolor の印は外す（写し元は決まった色を持っている）
    match prop {
        Prop::BorderTopColor => dst.border.current &= !1,
        Prop::BorderRightColor => dst.border.current &= !2,
        Prop::BorderBottomColor => dst.border.current &= !4,
        Prop::BorderLeftColor => dst.border.current &= !8,
        Prop::OutlineColor => dst.border.current &= !16,
        Prop::TextDecorationColor => dst.boxs.decoration_current = false,
        _ => {}
    }
}

/// プロパティと同じ意味の SVG の属性
const PRESENTATION: [Atom; 29] = [
    k::CLIP_RULE, k::COLOR, k::CURSOR, k::DIRECTION, k::DISPLAY, k::DOMINANT_BASELINE, k::FILL, k::FILL_OPACITY, k::FILL_RULE,
    k::FONT_FAMILY, k::FONT_SIZE, k::FONT_STYLE, k::FONT_WEIGHT, k::IMAGE_RENDERING, k::LETTER_SPACING, k::OPACITY,
    k::POINTER_EVENTS, k::STOP_COLOR, k::STOP_OPACITY, k::STROKE, k::STROKE_DASHARRAY, k::STROKE_DASHOFFSET, k::STROKE_LINECAP,
    k::STROKE_LINEJOIN, k::STROKE_MITERLIMIT, k::STROKE_OPACITY, k::STROKE_WIDTH, k::TEXT_ANCHOR, k::VISIBILITY,
];

// 形の並びの番号に、コンテナの大きさを混ぜるときの印
const SIZED: u32 = 1 << 30;

// start から外へ、条件に合うコンテナを探す
fn container_of(doc: &Document, s: &Styles, start: u32, axes: u8, name: Option<&str>) -> Option<u32> {
    let mut n = start;
    while n != NONE {
        let id = s.node_style.get(n as usize).copied().unwrap_or(NONE);
        let found = if id != NONE {
            let b = &s.boxs.items[s.ids.items[id as usize].boxs as usize];
            b.container_type & axes == axes
                && name.is_none_or(|name| s.arena.words.get(b.container_name).iter().any(|&w| s.arena.strs.get(w) == name))
        } else {
            // 計算している途中の要素は、前に並べたときのもの
            s.containers.known.get(&n).is_some_and(|k| k.kind & axes == axes && name.is_none_or(|name| k.names.iter().any(|x| x == name)))
        };
        if found {
            return Some(n);
        }
        n = doc.flat_parent_raw(n);
    }
    None
}

// コンテナ n の大きさ。まだ並べていなければ、外側のコンテナか画面の大きさとみなす
fn container_size(doc: &Document, s: &Styles, units: &Units, n: u32) -> (i32, i32) {
    let mut at = n;
    while at != NONE {
        if let Some(k) = s.containers.known.get(&at) {
            return (k.width, if at == n && k.kind & CONTAINER_SIZE == CONTAINER_SIZE { k.height } else { units.vh });
        }
        at = doc.flat_parent_raw(at);
    }
    (units.vw, units.vh)
}

// start から外へ見て、@container の条件 cond（と、その外側の条件）が当てはまるか
fn holds(c: &Cascade, doc: &Document, s: &Styles, units: &Units, cond: u32, start: u32, memo: &mut BTreeMap<(u32, u32), bool>) -> bool {
    if cond == NONE {
        return true;
    }
    if let Some(&v) = memo.get(&(cond, start)) {
        return v;
    }
    let q = &c.conds[cond as usize];
    let ok = q.any.iter().any(|a| container_of(doc, s, start, a.axes, a.name).is_some_and(|n| {
        let (width, height) = container_size(doc, s, units, n);
        let id = s.node_style.get(n as usize).copied().unwrap_or(NONE);
        let em = if id == NONE { units.rem } else { s.text.items[s.ids.items[id as usize].text as usize].font_size };
        q.matches(a, &Container { width, height, units: Units { em, ..*units } }, &c.env)
    }));
    let ok = ok && holds(c, doc, s, units, q.parent, start, memo);
    memo.insert((cond, start), ok);
    ok
}

/// (範囲, 要素, shadow host) → 要素が入っている範囲の根と、そこまでの段数（近い順）
#[derive(Default)]
struct RangeMemo {
    roots: BTreeMap<(u32, u32, u32), Rc<[(u32, u32)]>>,
    /// 範囲が、祖先の形だけでは決まらない
    alone: bool,
}

// 要素 el が入っている、範囲 range の根
fn range_roots(c: &Cascade, m: &mut Matcher, memo: &mut RangeMemo, range: u32, el: u32) -> Rc<[(u32, u32)]> {
    let r = &c.ranges[range as usize];
    // 分かっている祖先まで上がって、そこから下りてくる
    let mut path = Vec::new();
    let mut roots: Rc<[(u32, u32)]> = Rc::new([]);
    let mut at = el;
    while at != NONE {
        if let Some(known) = memo.roots.get(&(range, at, m.host)) {
            roots = known.clone();
            break;
        }
        path.push(at);
        at = m.up(at);
    }
    let implicit = if r.rule.start == NO_LIST && r.owner != NONE { m.up(r.owner) } else { NONE };
    memo.alone |= r.rule.start == NO_LIST;
    while let Some(n) = path.pop() {
        let deps = core::mem::take(&mut m.deps);
        let starts = match r.rule.start {
            NO_LIST if r.owner == NONE => n == m.root,
            NO_LIST => n == implicit,
            list if r.parent == NONE => m.matches_list(list, n, NONE),
            list => range_roots(c, m, memo, r.parent, n).iter().any(|p| m.matches_list(list, n, p.0)),
        };
        let mut next: Vec<(u32, u32)> = Vec::with_capacity(roots.len() + starts as usize);
        if starts {
            next.push((n, 0));
        }
        next.extend(roots.iter().map(|&(root, far)| (root, far + 1)));
        if r.rule.end != NO_LIST {
            next.retain(|p| !m.matches_list(r.rule.end, n, p.0));
        }
        memo.alone |= m.deps != 0;
        m.deps |= deps;
        roots = next.into();
        memo.roots.insert((range, n, m.host), roots.clone());
    }
    roots
}

impl<'a> Computer<'a> {
    // start から外へ見た、cqw と cqh の基準
    fn container_units(&self, start: u32) -> (i32, i32) {
        let of = |axes: u8| container_of(self.doc, &self.styles, start, axes, None).map(|n| container_size(self.doc, &self.styles, &self.units, n));
        (of(CONTAINER_INLINE).map_or(self.units.vw, |s| s.0), of(CONTAINER_SIZE).map_or(self.units.vh, |s| s.1))
    }

    fn new(c: &'a Cascade<'a>, doc: &'a Document) -> Computer<'a> {
        Computer::with_styles(c, doc, Styles::new(doc.len()))
    }

    fn with_styles(c: &'a Cascade<'a>, doc: &'a Document, styles: Styles) -> Computer<'a> {
        let env = &c.env;
        Computer {
            dims: c.dims.get(),
            dims_known: BTreeMap::new(),
            plain: 0,
            c,
            sheets: c.sheets,
            doc,
            styles,
            info: Vec::new(),
            classes: Vec::new(),
            xlat: Vec::new(),
            root: NONE,
            units: Units {
                em: 16 * PX,
                rem: 16 * PX,
                lh: 16 * PX * 6 / 5,
                rlh: 16 * PX * 6 / 5,
                vw: env.width.min(1 << 24) as i32 * PX,
                vh: env.height.min(1 << 24) as i32 * PX,
                cqw: env.width.min(1 << 24) as i32 * PX,
                cqh: env.height.min(1 << 24) as i32 * PX,
                fam: 0,
                weight: 400,
                italic: false,
                ch: -1,
                ic: -1,
                ex: -1,
                cap: -1,
            },
            bloom: alloc::vec![0; 1 << BLOOM_BITS],
            matched: Vec::new(),
            matched_pseudo: [const { Vec::new() }; KEPT],
            on_top: false,
            winners: [EMPTY_DECL; PROP_COUNT],
            winner_level: [0; PROP_COUNT],
            stamp: [0; PROP_COUNT],
            generation: 0,
            touched: Vec::new(),
            flow: Flow::default(),
            customs: Vec::new(),
            current: Color::BLACK,
            match_cache: MatchCache::new(),
            keybuf: Vec::new(),
            results: StyleResults::new(),
            local_results: StyleResults::new(),
            shape_table: Table::new(),
            shape_reps: Vec::new(),
            chains: Interner::new(),
            chain_cache: Vec::new(),
            local_decls: Vec::new(),
            inline_important: Vec::new(),
            local_blocks: alloc::vec![(0, 0, 0)],
            local_texts: Texts::new(),
            inline_strs: StrInterner::new(),
            inline_blocks: Vec::new(),
            hint_keys: ListInterner::new(),
            hint_blocks: Vec::new(),
            custom_keys: ListInterner::new(),
            custom_results: Vec::new(),
            custom_bases: Vec::new(),
            pending_keys: ListInterner::new(),
            pending_results: Vec::new(),
            refs_memo: Memo::new(),
            refs_ranges: Vec::new(),
            refs: Vec::new(),
            tk: Tokens::new(),
            buf: String::new(),
            ops: Vec::new(),
            scratch: Arena::new(),
            trees: Vec::new(),
            resume: false,
            visited: Vec::new(),
            pseudo_seq: Vec::new(),
            prior: Vec::new(),
            old_pseudo: Vec::new(),
            prev: None,
            explicit: Vec::new(),
            cq: c.sheets.cq,
            cond_memo: BTreeMap::new(),
            range_memo: RangeMemo::default(),
            still: false,
        }
    }

    // 要素ごとの下ごしらえ: 名前・ID・クラスをスタイルシート側のアトムにし、状態の印をつける
    fn prepare(&mut self, states: &States) {
        let doc = self.doc;
        let atoms = &self.sheets.atoms;
        let dynamic = doc.atoms().len() - STATIC_COUNT as usize;
        self.xlat = (0..dynamic)
            .map(|i| atoms.get(doc.atoms().name(Atom(STATIC_COUNT + i as u32))).map_or(u32::MAX, |a| a.as_u32()))
            .collect();
        self.info = alloc::vec![ElemInfo::default(); doc.len()];
        let mut class_memo = Memo::new();
        let mut class_ranges: Vec<(&str, u32, u16)> = Vec::new();
        for i in 0..doc.len() {
            let n = NodeId(i as u32);
            if doc.kind(n) != NodeKind::Element {
                continue;
            }
            let tag = doc.tag(n);
            let mut e = ElemInfo {
                tag: if tag.is_static() { tag.as_u32() } else { self.xlat[(tag.as_u32() - STATIC_COUNT) as usize] },
                id: 0,
                class_start: self.classes.len() as u32,
                class_count: 0,
                flags: E_ELEMENT
                    | match doc.namespace(n) {
                        Namespace::Html => E_HTML,
                        Namespace::Svg => E_SVG,
                        Namespace::MathMl => E_MATHML,
                    Namespace::Other => 0,
                    },
            };
            for a in doc.attrs(n) {
                match a.name {
                    k::ID => e.id = atoms.get(doc.attr_value(a)).map_or(0, |a| a.as_u32()),
                    k::CLASS => {
                        // 同じ文字列の class 属性は、前に引いた結果をそのまま指す
                        let value = doc.attr_value(a);
                        let key = hash_of(value);
                        if let Some(&(same, start, count)) = class_memo.get(key).map(|i| &class_ranges[i as usize])
                            && same == value
                        {
                            (e.class_start, e.class_count) = (start, count);
                            continue;
                        }
                        e.class_start = self.classes.len() as u32;
                        for c in value.split_ascii_whitespace() {
                            if let Some(a) = atoms.get(c)
                                && e.class_count < u16::MAX
                            {
                                self.classes.push(a.as_u32());
                                e.class_count += 1;
                            }
                        }
                        class_memo.insert(key, class_ranges.len() as u32);
                        class_ranges.push((value, e.class_start, e.class_count));
                    }
                    k::HREF if matches!(tag, k::A | k::AREA) && e.flags & E_HTML != 0 => e.flags |= E_LINK,
                    _ => {}
                }
            }
            self.info[i] = e;
        }
        // 最初・最後の子要素に印をつける（:first-child などを照合なしで判定できる）
        for i in 0..doc.len() {
            if self.info[i].flags & E_ELEMENT == 0 {
                continue;
            }
            let (mut p, mut n) = (doc.prev_of(i as u32), doc.next_of(i as u32));
            while p != crate::dom::NONE && self.info[p as usize].flags & E_ELEMENT == 0 {
                p = doc.prev_of(p);
            }
            while n != crate::dom::NONE && self.info[n as usize].flags & E_ELEMENT == 0 {
                n = doc.next_of(n);
            }
            if p == crate::dom::NONE {
                self.info[i].flags |= E_FIRST;
            }
            if n == crate::dom::NONE {
                self.info[i].flags |= E_LAST;
            }
        }
        self.fill_trees();
        self.mark_states(states);
    }

    // 木の根の表を作る
    fn fill_trees(&mut self) {
        let doc = self.doc;
        if doc.has_shadows() {
            self.trees = alloc::vec![NONE; doc.len()];
            for i in 0..doc.len() as u32 {
                if doc.is_alive(NodeId(i)) {
                    self.tree_of(i);
                }
            }
        }
    }

    // n の木の根。たどった途中のノードの分も表に入れる
    fn tree_of(&mut self, n: u32) -> u32 {
        let mut top = n;
        while self.trees[top as usize] == NONE && self.doc.parent_of(top) != crate::dom::NONE {
            top = self.doc.parent_of(top);
        }
        let root = if self.trees[top as usize] == NONE { top } else { self.trees[top as usize] };
        let mut m = n;
        loop {
            self.trees[m as usize] = root;
            if m == top {
                return root;
            }
            m = self.doc.parent_of(m);
        }
    }

    // 木の根 root に当てるスタイルシートの範囲
    fn scope_of(&self, root: u32) -> u16 {
        if self.doc.host_of(root) == NONE { 0 } else { self.sheets.scopes.get(&root).copied().unwrap_or(SCOPE_NONE) }
    }

    // 要素の属する木・持っている shadow の木の範囲と、slot に入っているか
    fn scope_key(&self, el: u32) -> (u16, u16, bool) {
        if self.trees.is_empty() {
            return (0, 0, false);
        }
        let shadow = self.doc.shadow_raw(el);
        (
            self.scope_of(self.trees[el as usize]),
            if shadow == NONE { 0 } else { self.scope_of(shadow) },
            self.doc.slot_raw(el) != NONE,
        )
    }

    fn bloom_keys(&self, el: u32, mut f: impl FnMut(u16)) {
        let e = &self.info[el as usize];
        if e.tag != u32::MAX {
            f(bloom_pos(KEY_TAG, e.tag));
        }
        if e.id != 0 {
            f(bloom_pos(KEY_ID, e.id));
        }
        for &c in &self.classes[e.class_start as usize..e.class_start as usize + e.class_count as usize] {
            f(bloom_pos(KEY_CLASS, c));
        }
    }

    // 全要素を文書順にたどる（再帰しない）
    fn run(&mut self) {
        let doc = self.doc;
        let mut root = doc.first_child_raw(crate::dom::ROOT);
        while root != crate::dom::NONE && self.info[root as usize].flags & E_ELEMENT == 0 {
            root = doc.next_of(root);
        }
        if root == crate::dom::NONE {
            return;
        }
        self.root = root;
        self.info[root as usize].flags |= E_ROOT;
        self.walk(root, NONE, NONE, None);
        self.styles.pseudo.sort_unstable();
        self.styles.mark_pseudo();
        self.styles.apply_zoom();
        self.styles.apply_axes();
        self.styles.stats.shapes = self.shape_reps.len() as u32;
        self.styles.stats.chains = self.chains.items.len() as u32;
    }

    // start とその子孫を計算する。祖先のブルームフィルタは呼び出し側が用意しておく。
    // `old` があれば、start のスタイルが old のままのとき子孫は計算しない（継承する値が変わらないので）
    fn walk(&mut self, start: u32, parent_style: u32, parent_chain: u32, old: Option<u32>) -> u32 {
        let doc = self.doc;
        let (style, _, _, chain) = self.element(start, parent_style, &[], parent_chain);
        if old.is_some_and(|old| self.styles.inherits_same(old, style, &self.explicit)) {
            return style;
        }
        let mut stack: Vec<Frame> = Vec::new();
        self.enter(start, style, chain, &mut stack);
        while let Some(f) = stack.last_mut() {
            let node = f.next_child;
            if node == crate::dom::NONE {
                let done = stack.pop().unwrap_or_else(|| unreachable!());
                // 祖先の印を外す
                let mut keys = [0u16; 64];
                let mut n = 0;
                self.bloom_keys(done.node, |p| {
                    if n < keys.len() {
                        keys[n] = p;
                        n += 1;
                    }
                });
                for &p in &keys[..n] {
                    let c = &mut self.bloom[p as usize];
                    if *c != u8::MAX {
                        *c -= 1;
                    }
                }
                continue;
            }
            f.next_child = doc.flat_next_raw(node);
            if self.info[node as usize].flags & E_ELEMENT == 0 {
                continue;
            }
            let (parent_style, recent, parent_chain) = (f.style, f.recent, f.chain);
            let (style, deps, pseudo, chain) = self.element(node, parent_style, &recent, parent_chain);
            // 兄弟の位置や子に頼らずに決まったスタイルは、後の兄弟が使い回せる
            if deps & (DEP_SIBLING | DEP_CHILDREN) == 0
                && let Some(f) = stack.last_mut()
            {
                f.recent.copy_within(0..RECENT - 1, 1);
                f.recent[0] = (node, pseudo, chain);
            }
            self.enter(node, style, chain, &mut stack);
        }
        style
    }

    // 子へ降りる。display: none の中は計算しない
    fn enter(&mut self, node: u32, style: u32, chain: u32, stack: &mut Vec<Frame>) {
        let first = self.doc.flat_first_raw(node);
        let ids = self.styles.ids.items[style as usize];
        if first == crate::dom::NONE {
            return;
        }
        if self.styles.boxs.items[ids.boxs as usize].display == Display::None {
            if self.resume {
                self.clear_below(node);
            }
            return;
        }
        // コンテナの中のスタイルは、その大きさでも変わる
        let chain = match self.styles.containers.known.get(&node) {
            Some(k) => {
                let c = self.chains.intern(&(chain | SIZED, k.width as u32));
                self.chains.intern(&(c | SIZED, k.height as u32))
            }
            None => chain,
        };
        let mut keys = [0u16; 64];
        let mut n = 0;
        self.bloom_keys(node, |p| {
            if n < keys.len() {
                keys[n] = p;
                n += 1;
            }
        });
        for &p in &keys[..n] {
            let c = &mut self.bloom[p as usize];
            *c = c.saturating_add(1);
        }
        stack.push(Frame { node, next_child: first, style, recent: [(NONE, [NONE; KEPT], NONE); RECENT], chain });
    }

    // 文書側の属性名がスタイルに影響しうるか。0: しない / 1: あるかどうかだけ / 2: 値も
    #[inline]
    fn attr_matters(&self, name: Atom) -> u8 {
        let a = if name.is_static() { name.as_u32() } else { self.xlat[(name.as_u32() - STATIC_COUNT) as usize] };
        self.c.attrs_used.get(a as usize).copied().unwrap_or(0)
    }

    // 要素の「形」のハッシュ（表を引くためのもの。同じかどうかは can_share で確かめる）
    fn signature(&self, el: u32) -> u64 {
        let e = &self.info[el as usize];
        let mut h = FxHasher(0);
        h.write_u64((self.doc.tag_of(el) as u64) << 32 | (e.flags as u64) << 8);
        h.write_u64(e.id as u64 | (e.class_count as u64) << 32);
        for &c in &self.classes[e.class_start as usize..e.class_start as usize + e.class_count as usize] {
            h.write_u32(c);
        }
        let doc = self.doc;
        if !self.trees.is_empty() {
            let (own, shadow, slotted) = self.scope_key(el);
            h.write_u64((own as u64) << 32 | (shadow as u64) << 8 | slotted as u64);
        }
        // ホストが渡した状態（設定されていないものと、何もないものは別）
        if !doc.estates.is_empty() {
            h.write_u64(doc.estates.get(&el).map_or(u64::MAX, |s| s.0 as u64));
        }
        if !doc.cstates.is_empty() {
            for name in doc.cstates.get(&el).into_iter().flatten() {
                h.write(name.as_bytes());
                h.write_u64(0);
            }
        }
        for a in doc.attrs_of(el) {
            match self.attr_matters(a.name) {
                0 => {}
                1 => h.write_u64(a.name.as_u32() as u64 | 1 << 62),
                _ => {
                    h.write_u64(a.name.as_u32() as u64 | 2 << 62);
                    h.write(doc.attr_value(a).as_bytes());
                }
            }
        }
        h.0 ^ h.0 >> 29
    }

    // 要素の「形」の番号。名前・印・ID・クラス・スタイルに影響しうる属性が同じ要素は、同じ番号になる。
    // 形が同じ要素は、その要素だけを見るセレクタの照合結果が同じになる
    fn shape(&mut self, el: u32) -> u32 {
        let h = self.signature(el);
        if let Some(i) = self.shape_table.find(h, |i| self.can_share(el, self.shape_reps[i as usize])) {
            return i;
        }
        let id = self.shape_reps.len() as u32;
        self.shape_reps.push(el);
        self.shape_table.insert(h, id);
        id
    }

    // el と other の形が同じか
    fn can_share(&self, el: u32, other: u32) -> bool {
        let (a, b) = (&self.info[el as usize], &self.info[other as usize]);
        if a.tag != b.tag || a.flags != b.flags || a.id != b.id || a.class_count != b.class_count {
            return false;
        }
        let ca = &self.classes[a.class_start as usize..a.class_start as usize + a.class_count as usize];
        let cb = &self.classes[b.class_start as usize..b.class_start as usize + b.class_count as usize];
        if ca != cb || self.doc.tag_of(el) != self.doc.tag_of(other) || self.scope_key(el) != self.scope_key(other) {
            return false;
        }
        // スタイルに影響しうる属性（セレクタが参照するもの、見た目の指定に使うもの）が同じこと
        let doc = self.doc;
        if (!doc.estates.is_empty() && doc.estates.get(&el) != doc.estates.get(&other))
            || (!doc.cstates.is_empty() && doc.cstates.get(&el) != doc.cstates.get(&other))
            || (!doc.picks.is_empty() && doc.picks.get(&el).map(|p| &p.size) != doc.picks.get(&other).map(|p| &p.size))
        {
            return false;
        }
        let (xa, xb) = (doc.attrs_of(el), doc.attrs_of(other));
        if xa.is_empty() && xb.is_empty() {
            return true;
        }
        let mut count = 0;
        for p in xa {
            let kind = self.attr_matters(p.name);
            if kind == 0 {
                continue;
            }
            count += 1;
            if !xb.iter().any(|q| q.name == p.name && (kind == 1 || doc.attr_value(q) == doc.attr_value(p))) {
                return false;
            }
        }
        xb.iter().filter(|q| self.attr_matters(q.name) != 0).count() == count
    }

    // ::before / ::after の一覧に足す。差分更新中は、何番目の計算で作ったかも覚える
    #[inline]
    fn push_pseudo(&mut self, el: u32, which: u8, id: u32) {
        self.styles.pseudo.push((el, which, id));
        if self.resume {
            self.pseudo_seq.push(self.visited.len() as u32 - 1);
        }
    }

    fn reuse(&mut self, el: u32, style: u32, pseudo: [u32; KEPT]) {
        self.styles.node_style[el as usize] = style;
        for (which, &id) in pseudo.iter().enumerate() {
            if id != NONE {
                self.push_pseudo(el, KEPT_PSEUDO[which] as u8, id);
            }
        }
        self.styles.stats.shared += 1;
    }

    // 1 つの要素のスタイルを決める。(スタイルの番号, 照合が頼ったもの, ::before と ::after のスタイル, 根からの形の番号)
    fn element(
        &mut self,
        el: u32,
        parent_style: u32,
        recent: &[(u32, [u32; KEPT], u32)],
        parent_chain: u32,
    ) -> (u32, u32, [u32; KEPT], u32) {
        self.styles.stats.elements += 1;
        let before = if self.styles.motions.is_some() { self.before(el) } else { NONE };
        let moving = self.moving(el);
        if self.resume {
            self.visited.push(el);
            self.prior.push((el, self.styles.node_style[el as usize]));
        }
        // 形の同じ兄弟を最近計算していれば、その結果を使う
        let recent = if self.plain & 2 != 0 || moving { &[] } else { recent };
        for &(other, pseudo, chain) in recent {
            if other == NONE {
                break;
            }
            if !self.can_share(el, other) {
                continue;
            }
            let style = self.styles.node_style[other as usize];
            if self.moves_any(el, before, style, &pseudo) {
                continue;
            }
            self.reuse(el, style, pseudo);
            // 一覧には元の要素だけを残す
            return (style, DEP_SIBLING, pseudo, chain);
        }
        // 根からの形の並びが同じで、親のスタイルも同じ要素を前に計算していれば、その結果を使う
        let shape = self.shape(el);
        let chain = self.chains.intern(&(parent_chain, shape));
        if self.chain_cache.len() <= chain as usize {
            self.chain_cache.resize(chain as usize + 1, (NONE, NONE, [NONE; KEPT]));
        }
        let (for_parent, style, pseudo) = self.chain_cache[chain as usize];
        if style != NONE && for_parent == parent_style && self.plain & 1 == 0 && !self.moves_any(el, before, style, &pseudo) {
            self.reuse(el, style, pseudo);
            return (style, 0, pseudo, chain);
        }
        let mut deps = self.collect(el);
        self.hints(el);
        self.inline_style(el);
        if self.cq {
            (self.units.cqw, self.units.cqh) = self.container_units(self.doc.flat_parent_raw(el));
        }
        let mut matched = core::mem::take(&mut self.matched);
        self.on_top = self.doc.top_layer(NodeId(el)).is_some();
        let mut style = self.style_for(&mut matched, parent_style, 0);
        if self.moves(el, 0, before, style) {
            style = self.animate(el, 0, before, style, parent_style, &mut matched);
            deps |= DEP_SIBLING;
        }
        self.matched = matched;
        self.styles.node_style[el as usize] = style;
        if self.cq && self.styles.boxs.items[self.styles.ids.items[style as usize].boxs as usize].container_type != 0 {
            (self.units.cqw, self.units.cqh) = self.container_units(el);
            deps |= DEP_SIBLING;
        }
        let mut pseudo_ids = [NONE; KEPT];
        for which in 0..KEPT {
            if self.matched_pseudo[which].is_empty() {
                continue;
            }
            let kind = KEPT_PSEUDO[which];
            // ::marker は項目の印があるとき、::placeholder は入力欄だけ、::-webkit-scrollbar はスクロールする箱だけ
            let wanted = match kind {
                Pseudo::Marker => {
                    let ids = self.styles.ids.items[style as usize];
                    self.styles.boxs.items[ids.boxs as usize].display == Display::ListItem
                }
                Pseudo::Placeholder => {
                    let info = self.info[el as usize];
                    info.flags & E_HTML != 0 && matches!(Atom(info.tag), k::INPUT | k::TEXTAREA)
                }
                Pseudo::Backdrop => self.doc.top_layer(NodeId(el)).is_some(),
                Pseudo::Scrollbar => {
                    let b = &self.styles.boxs.items[self.styles.ids.items[style as usize].boxs as usize];
                    let scrolls = |o: Overflow| matches!(o, Overflow::Auto | Overflow::Scroll);
                    scrolls(b.overflow_x) || scrolls(b.overflow_y)
                }
                _ => true,
            };
            if !wanted {
                continue;
            }
            let mut m = core::mem::take(&mut self.matched_pseudo[which]);
            let mut id = self.style_for(&mut m, style, kind as u8);
            let before = self.before_pseudo(el, before, kind as u8);
            if self.moves(el, kind as u8, before, id) {
                id = self.animate(el, kind as u8, before, id, style, &mut m);
                deps |= DEP_SIBLING;
            }
            m.clear();
            self.matched_pseudo[which] = m;
            let ids = self.styles.ids.items[id as usize];
            let b = &self.styles.boxs.items[ids.boxs as usize];
            let none = matches!(kind, Pseudo::Before | Pseudo::After)
                && (b.display == Display::None || b.content == 0 || self.styles.arena.contents.get(b.content) == [ContentItem::None]);
            if !none {
                self.push_pseudo(el, kind as u8, id);
                pseudo_ids[which] = id;
            }
        }
        if deps == 0 {
            self.chain_cache[chain as usize] = (parent_style, style, pseudo_ids);
        }
        (style, deps, pseudo_ids, chain)
    }

    // ::part() で指せる名前。(shadow host, その外側から見た名前) を、自分の木（:host::part()）、外側の木の順に並べる
    fn parts(&self, el: u32) -> Vec<(u32, Vec<&'a str>)> {
        let doc = self.doc;
        let mut out = Vec::new();
        let Some(part) = doc.attrs_of(el).iter().find(|a| a.name == k::PART) else { return out };
        let mut names: Vec<&str> = doc.attr_value(part).split_ascii_whitespace().collect();
        let mut host = doc.host_of(self.trees[el as usize]);
        if host != NONE {
            out.push((host, names.clone()));
        }
        while host != NONE && !names.is_empty() && out.len() < 16 {
            out.push((host, names.clone()));
            // exportparts="内側の名前: 外側の名前, 同じ名前"
            let exports = doc.attrs_of(host).iter().find(|a| doc.atoms().name(a.name) == "exportparts").map_or("", |a| doc.attr_value(a));
            names = exports
                .split(',')
                .filter_map(|e| {
                    let (inner, outer) = e.split_once(':').unwrap_or((e, e));
                    names.contains(&inner.trim()).then_some(outer.trim())
                })
                .collect();
            host = doc.host_of(self.trees[host as usize]);
        }
        out
    }

    // 当てはまる規則を集める
    // 差分更新のために、:has() の結果を覚えておく
    fn log_has(&mut self) {
        self.match_cache.has_log = self.c.deps.uses_has().then(Default::default);
    }

    // el を起点に調べたことのある :has() のうち、結果が変わったもの
    fn has_changes(&mut self, el: u32) -> Vec<u32> {
        let info = Info::Dense { info: &self.info, classes: &self.classes };
        Matcher::new(self.doc, info, &self.sheets.selectors, &self.sheets.texts, &self.xlat, self.root, &mut self.match_cache).has_changes(el)
    }

    fn collect(&mut self, el: u32) -> u32 {
        let c = self.c;
        self.matched.clear();
        self.matched_pseudo.iter_mut().for_each(Vec::clear);
        let info = self.info[el as usize];
        let parts = if self.trees.is_empty() || c.special[PART].is_empty() { Vec::new() } else { self.parts(el) };
        let mut m = Matcher::new(
            self.doc,
            Info::Dense { info: &self.info, classes: &self.classes },
            &self.sheets.selectors,
            &self.sheets.texts,
            &self.xlat,
            self.root,
            &mut self.match_cache,
        );
        m.subject = el;
        let mut tested = 0u32;
        let mut rejected = 0u32;
        let mut sized = false;
        // 同じ形のほかの要素と、@scope の範囲が違うかもしれないか
        let mut alone = false;
        // ::before と ::after は、content を設定する規則が当てはまったときだけ作る
        let mut has_content = [false; 2];
        let bloom = &self.bloom;
        let mut scope = 0;
        let mut visit = |m: &mut Matcher, cands: &[Cand], ctx: u32, scope: u16, matched: &mut Vec<Matched>, pseudo: &mut [Vec<Matched>; KEPT]| {
            for cand in cands {
                // 要る印がない、または祖先に要るものがなければ、照合しなくても当てはまらないと分かる
                if info.flags & cand.need != cand.need
                    || (cand.scope != scope && cand.scope != SCOPE_ANY)
                    || cand.hashes.iter().any(|&h| h != NO_HASH && bloom[h as usize] == 0)
                {
                    rejected += 1;
                    continue;
                }
                let e = &c.entries[cand.entry as usize];
                let out = match e.pseudo {
                    0 => &mut *matched,
                    p => match KEPT_PSEUDO.iter().position(|&k| k as u8 == p) {
                        Some(which) => &mut pseudo[which],
                        None => continue,
                    },
                };
                tested += 1;
                let sel = &c.sheets.selectors.sels[e.sel as usize];
                let comps = c.sheets.selectors.comps(sel);
                let mut near = 0;
                if e.range == NONE {
                    if !m.matches(comps, sel.start, el, NONE) {
                        continue;
                    }
                } else {
                    // いちばん近い根から試す
                    let roots = range_roots(c, m, &mut self.range_memo, e.range, el);
                    alone |= self.range_memo.alone;
                    match roots.iter().find(|r| m.matches(comps, sel.start, el, r.0)) {
                        Some(r) => near = u32::MAX - r.1,
                        None => continue,
                    }
                }
                if e.cond != NONE {
                    // 擬似要素は、元の要素もコンテナになる
                    let start = if e.pseudo == 0 { self.doc.flat_parent_raw(el) } else { el };
                    sized |= e.pseudo != 0;
                    if !holds(c, self.doc, &self.styles, &self.units, e.cond, start, &mut self.cond_memo) {
                        continue;
                    }
                }
                if matches!(e.pseudo, 1 | 2) && e.content {
                    has_content[e.pseudo as usize - 1] = true;
                }
                let b = c.sheets.blocks[e.block as usize];
                for (important, count) in [(false, b.normal), (true, b.important)] {
                    if count > 0 {
                        let level = match (e.ua, important) {
                            (true, false) => 0,
                            (true, true) => UA_IMPORTANT,
                            _ => c.level(ctx, e.rank as u32, important),
                        };
                        out.push(Matched { level, spec: e.spec, near, order: e.order, block: e.block, important, ua: e.ua });
                    }
                }
            }
        };
        let (matched, pseudo) = (&mut self.matched, &mut self.matched_pseudo);
        if !self.trees.is_empty() {
            let doc = self.doc;
            let scope_at = |root: u32| {
                if doc.host_of(root) == NONE { 0 } else { c.sheets.scopes.get(&root).copied().unwrap_or(SCOPE_NONE) }
            };
            let tree = self.trees[el as usize];
            scope = scope_at(tree);
            // 自分の shadow の中の :host
            let shadow = doc.shadow_raw(el);
            if shadow != NONE {
                let inner = scope_at(shadow);
                m.host = el;
                visit(&mut m, c.special(HOST, inner), CTX_HOST, inner, matched, pseudo);
            }
            // 入っている slot（その slot がさらに別の slot に入っていれば、それも）の ::slotted()
            let (mut slot, mut depth) = (doc.slot_raw(el), 0);
            while slot != NONE && depth < 8 {
                let root = self.trees[slot as usize];
                let inner = scope_at(root);
                (m.host, m.via) = (doc.host_of(root), slot);
                visit(&mut m, c.special(SLOTTED, inner), CTX_SLOT + (depth == 0) as u32, inner, matched, pseudo);
                slot = doc.slot_raw(slot);
                depth += 1;
            }
            // 自分の木の :host::part() と、外側の木の ::part()
            for (i, (host, names)) in parts.iter().enumerate() {
                let root = if i == 0 { tree } else { self.trees[*host as usize] };
                let at = scope_at(root);
                (m.host, m.via, m.parts) = (doc.host_of(root), *host, names);
                let ctx = if i == 0 { CTX_OWN } else { (CTX_PART + i as u32 - 1).min(CTXS - 1) };
                visit(&mut m, c.special(PART, at), ctx, at, matched, pseudo);
            }
            (m.host, m.via, m.parts) = (doc.host_of(tree), NONE, &[]);
        }
        let list = |range: (u32, u32)| &c.list[range.0 as usize..(range.0 + range.1) as usize];
        if info.id != 0
            && let Some(&r) = c.by_id.get(info.id as usize)
        {
            visit(&mut m, list(r), CTX_OWN, scope, matched, pseudo);
        }
        for i in 0..info.class_count as usize {
            let a = self.classes[info.class_start as usize + i];
            if let Some(&r) = c.by_class.get(a as usize) {
                visit(&mut m, list(r), CTX_OWN, scope, matched, pseudo);
            }
        }
        if let Some(&r) = c.by_tag.get(info.tag as usize) {
            visit(&mut m, list(r), CTX_OWN, scope, matched, pseudo);
        }
        visit(&mut m, list(c.universal), CTX_OWN, scope, matched, pseudo);
        for a in self.doc.attrs_of(el) {
            let name =
                if a.name.is_static() { a.name.as_u32() } else { self.xlat[(a.name.as_u32() - STATIC_COUNT) as usize] };
            if let Some(&r) = c.by_attr.get(name as usize)
                && r.1 != 0
            {
                visit(&mut m, list(r), CTX_OWN, scope, matched, pseudo);
            }
        }
        for which in 0..2 {
            if !has_content[which] {
                self.matched_pseudo[which].clear();
            }
        }
        let st = &mut self.styles.stats;
        st.matched += tested;
        st.rejected += rejected;
        st.by_sibling += (m.deps & DEP_SIBLING != 0) as u32;
        st.by_children += (m.deps & DEP_CHILDREN != 0) as u32;
        st.by_ancestor += (m.deps & DEP_ANCESTOR != 0) as u32;
        m.deps | if sized || alone { DEP_SIBLING } else { 0 }
    }

    // 通常の宣言は local_decls に直接書き、後ろに !important の宣言を並べる
    fn finish_local_block(&mut self, start: usize) -> u32 {
        let id = self.local_blocks.len() as u32;
        let normal = self.local_decls.len() - start;
        self.local_blocks.push((start as u32, normal as u32, self.inline_important.len() as u32));
        self.local_decls.append(&mut self.inline_important);
        id | LOCAL
    }

    fn block(&self, id: u32) -> (&[Decl], &[Decl]) {
        Self::block_from(self.sheets, &self.local_blocks, &self.local_decls, id)
    }

    fn block_from<'b>(
        sheets: &'b StyleSheets,
        blocks: &[(u32, u32, u32)],
        decls: &'b [Decl],
        id: u32,
    ) -> (&'b [Decl], &'b [Decl]) {
        if id & LOCAL == 0 {
            return sheets.block(id);
        }
        let (s, n, i) = blocks[(id & !LOCAL) as usize];
        let (s, n, i) = (s as usize, n as usize, i as usize);
        (&decls[s..s + n], &decls[s + n..s + n + i])
    }

    fn text(&self, id: u32) -> &str {
        if id & LOCAL == 0 { self.sheets.texts.get(id) } else { self.local_texts.get(id & !LOCAL) }
    }

    // 宣言の並び（style 属性など）を解釈して、計算時のブロックにする
    fn parse_declarations(&mut self, css: &str) -> u32 {
        let mut tk = core::mem::replace(&mut self.tk, Tokens::new());
        tk.tokenize(css);
        let start = self.local_decls.len();
        let mut i = 0;
        while let Some(item) = syntax::next_item(css, &tk, &mut i, tk.toks.len(), Mode::Declarations) {
            if let Item::Decl { name, value, important: imp } = item {
                let mut p = DeclParser {
                    src: css,
                    tk: &tk,
                    texts: &mut self.local_texts,
                    tag: LOCAL,
                    out: if imp { &mut self.inline_important } else { &mut self.local_decls },
                    scratch: &mut self.scratch,
                    ops: &mut self.ops,
                    names: &mut LocalNames { atoms: &self.sheets.atoms, extra: &mut self.styles.local_names },
                    unsupported: None,
                    quirks: self.sheets.quirks,
                };
                p.declaration(tk.text(css, &tk.toks[name]), value.0, value.1);
            }
        }
        self.tk = tk;
        if self.local_decls.len() == start && self.inline_important.is_empty() { 0 } else { self.finish_local_block(start) }
    }

    // 宣言の並びを解釈した結果（なければ 0）。同じ文字列なら使い回す
    fn text_block(&mut self, css: &str) -> u32 {
        let id = self.inline_strs.intern(css) as usize;
        if self.inline_blocks.len() <= id {
            self.inline_blocks.resize(id + 1, NONE);
        }
        if self.inline_blocks[id] == NONE {
            if css.contains("cq") {
                (self.cq, self.styles.cq) = (true, true);
            }
            self.inline_blocks[id] = self.parse_declarations(css);
        }
        self.inline_blocks[id]
    }

    fn inline_style(&mut self, el: u32) {
        let doc = self.doc;
        let Some(css) = doc.attrs_of(el).iter().find(|a| a.name == k::STYLE).map(|a| doc.attr_value(a)) else { return };
        if css.is_empty() {
            return;
        }
        let block = self.text_block(css);
        if block == 0 {
            return;
        }
        let c = self.c;
        let (normal, important) = self.block(block);
        let (n, i) = (!normal.is_empty(), !important.is_empty());
        if n {
            self.matched.push(Matched {
                level: c.level(CTX_OWN, c.layers, false),
                spec: u32::MAX,
                near: 0,
                order: u32::MAX,
                block,
                important: false,
                ua: false,
            });
        }
        if i {
            self.matched.push(Matched {
                level: c.level(CTX_OWN, c.layers, true),
                spec: u32::MAX,
                near: 0,
                order: u32::MAX,
                block,
                important: true,
                ua: false,
            });
        }
    }

    // 属性による見た目の指定（width、bgcolor など）。作成者のどの規則よりも弱い
    // セルの入っている表
    fn hint_table(&self, el: u32) -> Option<NodeId> {
        let doc = self.doc;
        let mut n = NodeId(el);
        for _ in 0..3 {
            n = doc.parent(n)?;
            if doc.is_html(n, k::TABLE) {
                return Some(n);
            }
        }
        None
    }

    // CSS の文字列で書いた見た目の指定
    fn hint_css(&mut self, css: &str) {
        if css.is_empty() {
            return;
        }
        let block = self.text_block(css);
        if block != 0 {
            self.matched.push(Matched { level: 1, spec: 0, near: 0, order: 1, block, important: false, ua: false });
        }
    }

    // SVG の属性のうち、プロパティと同じ意味のもの（presentation attributes。単位のない長さは px）と、svg の width・height
    fn svg_hints(&mut self, el: u32, svg: bool) {
        let doc = self.doc;
        let mut css = String::new();
        for a in doc.attrs_of(el) {
            let length = match a.name {
                k::WIDTH | k::HEIGHT if svg => true,
                k::FONT_SIZE | k::LETTER_SPACING | k::WORD_SPACING => true,
                a if PRESENTATION.contains(&a) => false,
                _ => continue,
            };
            let v = doc.attr_value(a).trim();
            if v.is_empty() || v.contains([';', '{', '}', '!']) {
                continue;
            }
            css.push_str(a.name.builtin());
            css.push(':');
            css.push_str(v);
            if length && v.ends_with(|c: char| c.is_ascii_digit() || c == '.') {
                css.push_str("px");
            }
            css.push(';');
        }
        self.hint_css(&css);
    }

    fn hints(&mut self, el: u32) {
        let doc = self.doc;
        let attrs = doc.attrs_of(el);
        let info = self.info[el as usize];
        let tag = Atom(info.tag);
        if info.flags & E_SVG != 0 {
            return if attrs.is_empty() { () } else { self.svg_hints(el, tag == k::SVG) };
        }
        // <source> の width と height は、選ばれている間 img のものの代わりになる
        let given = if tag == k::IMG { doc.picks.get(&el).and_then(|p| p.size.as_ref()) } else { None };
        if info.flags & E_HTML == 0 || (attrs.is_empty() && given.is_none() && !matches!(tag, k::TABLE | k::TD | k::TH)) {
            return;
        }
        let replaced = matches!(tag, k::IMG | k::IFRAME | k::VIDEO | k::EMBED | k::OBJECT)
            || (tag == k::INPUT && doc.attr(NodeId(el), k::TYPE).is_some_and(|t| t.eq_ignore_ascii_case("image")));
        let sized = replaced || matches!(tag, k::TABLE | k::TD | k::TH | k::COL | k::COLGROUP | k::HR);
        let tall = replaced || matches!(tag, k::TABLE | k::TD | k::TH | k::TR | k::THEAD | k::TBODY | k::TFOOT);
        let group = matches!(tag, k::THEAD | k::TBODY | k::TFOOT);
        let cell = matches!(tag, k::TD | k::TH);
        let colored = cell || group || matches!(tag, k::TR | k::BODY | k::TABLE);
        let text_aligned = matches!(tag, k::P | k::H1 | k::H2 | k::H3 | k::H4 | k::H5 | k::H6);
        let aligned = cell || group || text_aligned || matches!(tag, k::TR | k::DIV | k::CAPTION);
        if !(sized || tall || colored || aligned || matches!(tag, k::FONT | k::A | k::AREA)) {
            return;
        }
        let mut out: Vec<Decl> = Vec::new();
        // 数の少ないものは、CSS の文字列にして読む
        let mut css = String::new();
        let mut push = |prop: Prop, kind: Vk, v: i32, x: u32| out.push(Decl { prop: prop as u16, kind, aux: 0, v, x });
        let int = |s: &str| -> Option<i32> {
            let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '+');
            let digits = s.bytes().take_while(|c| c.is_ascii_digit()).count();
            (digits > 0).then(|| s[..digits].parse().unwrap_or(1 << 20).min(1 << 20))
        };
        let table = if cell { self.hint_table(el) } else { None };
        match tag {
            k::TABLE => push(Prop::TextAlign, Vk::Kw, if self.sheets.quirks { TextAlign::Start as i32 } else { TA_TABLE }, 0),
            k::TH => push(Prop::TextAlign, Vk::Kw, TA_TH, 0),
            k::A | k::AREA if doc.attr(NodeId(el), k::HREF).is_some() => {
                let root = doc.children(doc.root()).find(|&n| doc.is_html(n, k::HTML));
                let body = root.and_then(|r| doc.children(r).find(|&n| doc.is_html(n, k::BODY)));
                let c = body.and_then(|b| doc.attr(b, k::LINK)).and_then(legacy_color);
                if let Some(c) = c {
                    push(Prop::Color, Vk::Color, 0, c);
                }
            }
            _ => {}
        }
        if let Some(t) = table {
            if let Some(n) = doc.attr(t, k::CELLPADDING).and_then(int) {
                for p in [Prop::PaddingTop, Prop::PaddingRight, Prop::PaddingBottom, Prop::PaddingLeft] {
                    push(p, Vk::Px, n.min(1 << 15) * PX, 0);
                }
            }
            let rules = doc.attr(t, k::RULES).map_or(Atom::EMPTY, lower_atom);
            let sides: &[usize] = match rules {
                k::NONE | k::GROUPS | k::ROWS => &[],
                k::COLS => &[1, 3],
                k::ALL => &[0, 1, 2, 3],
                _ if doc.attr(t, k::BORDER).is_some_and(|b| int(b) != Some(0)) => &[0, 1, 2, 3],
                _ => &[],
            };
            let style = if matches!(rules, k::COLS | k::ALL) { LineStyle::Solid } else { LineStyle::Inset };
            for &i in sides {
                push(BORDER_WIDTHS[i], Vk::Px, PX, 0);
                push(BORDER_STYLES[i], Vk::Kw, style as i32, 0);
            }
        }
        // 読む前から、縦横比を属性から決める
        if matches!(tag, k::IMG | k::VIDEO | k::INPUT) && replaced {
            let value = |name| match given {
                Some(g) => g[(name == k::HEIGHT) as usize].as_deref(),
                None => doc.attr(NodeId(el), name),
            };
            let side = |name| match value(name).and_then(dimension) {
                Some((Vk::Px, n)) if n > 0 => Some(n),
                _ => None,
            };
            if let (Some(w), Some(h)) = (side(k::WIDTH), side(k::HEIGHT)) {
                css = format!("aspect-ratio:auto {}/{};", w as f64 / PX as f64, h as f64 / PX as f64);
            }
        }
        if let Some(g) = given {
            for (v, p) in g.iter().zip([Prop::Width, Prop::Height]) {
                if let Some((kind, n)) = v.as_deref().and_then(dimension) {
                    push(p, kind, n, 0);
                }
            }
        }
        for a in attrs {
            let v = doc.attr_value(a);
            match a.name {
                k::WIDTH | k::HEIGHT if given.is_some() => {}
                k::WIDTH if sized => {
                    if let Some((kind, n)) = dimension(v).filter(|d| d.1 > 0 || !matches!(tag, k::TABLE | k::TD | k::TH | k::COL)) {
                        push(Prop::Width, kind, n, 0);
                    }
                }
                k::HEIGHT if tall => {
                    if let Some((kind, n)) = dimension(v).filter(|d| d.1 > 0 || !cell) {
                        push(Prop::Height, kind, n, 0);
                    }
                }
                k::BGCOLOR if colored => {
                    if let Some(c) = legacy_color(v) {
                        push(Prop::BackgroundColor, Vk::Color, 0, c);
                    }
                }
                k::BACKGROUND if colored && !v.trim().is_empty() => {
                    css.push_str("background-image:url(\"");
                    for c in v.trim().chars() {
                        match c {
                            '"' => css.push_str("%22"),
                            '\\' => css.push_str("%5C"),
                            '\n' | '\r' => {}
                            c => css.push(c),
                        }
                    }
                    css.push_str("\");");
                }
                k::TEXT if tag == k::BODY => {
                    if let Some(c) = legacy_color(v) {
                        push(Prop::Color, Vk::Color, 0, c);
                    }
                }
                k::MARGINWIDTH | k::LEFTMARGIN | k::RIGHTMARGIN | k::MARGINHEIGHT | k::TOPMARGIN | k::BOTTOMMARGIN if tag == k::BODY => {
                    let Some(n) = int(v) else { continue };
                    if matches!(a.name, k::MARGINWIDTH | k::LEFTMARGIN) {
                        push(Prop::MarginLeft, Vk::Px, n * PX, 0);
                    }
                    if matches!(a.name, k::MARGINWIDTH | k::RIGHTMARGIN) {
                        push(Prop::MarginRight, Vk::Px, n * PX, 0);
                    }
                    if matches!(a.name, k::MARGINHEIGHT | k::TOPMARGIN) {
                        push(Prop::MarginTop, Vk::Px, n * PX, 0);
                    }
                    if matches!(a.name, k::MARGINHEIGHT | k::BOTTOMMARGIN) {
                        push(Prop::MarginBottom, Vk::Px, n * PX, 0);
                    }
                }
                k::COLOR if matches!(tag, k::FONT | k::HR) => {
                    if let Some(c) = legacy_color(v) {
                        push(Prop::Color, Vk::Color, 0, c);
                    }
                }
                k::FACE if tag == k::FONT && !v.contains([';', '{', '}', '!']) => {
                    css.push_str("font-family:");
                    css.push_str(v);
                    css.push(';');
                }
                k::SIZE if tag == k::FONT => {
                    let s = v.trim();
                    let n: i32 = s.trim_start_matches(['+', '-']).parse().unwrap_or(3);
                    let n = if s.starts_with('+') {
                        3 + n
                    } else if s.starts_with('-') {
                        3 - n
                    } else {
                        n
                    };
                    // 1〜7 が x-small〜xxx-large に当たる
                    push(Prop::FontSize, Vk::Kw, n.clamp(1, 7), 0);
                }
                k::NOSHADE if tag == k::HR => {
                    for p in BORDER_STYLES {
                        push(p, Vk::Kw, LineStyle::Solid as i32, 0);
                    }
                }
                k::SIZE if tag == k::HR => {
                    let Some(n) = int(v) else { continue };
                    if doc.attr(NodeId(el), k::COLOR).is_some() || doc.attr(NodeId(el), k::NOSHADE).is_some() {
                        for p in BORDER_WIDTHS {
                            push(p, Vk::Px, n * PX / 2, 0);
                        }
                    } else if n <= 1 {
                        push(Prop::BorderBottomWidth, Vk::Px, 0, 0);
                    } else {
                        push(Prop::Height, Vk::Px, (n - 2) * PX, 0);
                    }
                }
                k::ALIGN if tag == k::HR => match lower_atom(v.trim()) {
                    k::LEFT => css.push_str("margin-left:0;margin-right:auto;"),
                    k::RIGHT => css.push_str("margin-left:auto;margin-right:0;"),
                    _ => {}
                },
                k::ALIGN if replaced => css.push_str(match lower_atom(v.trim()) {
                    k::LEFT => "float:left;",
                    k::RIGHT => "float:right;",
                    k::TOP => "vertical-align:top;",
                    k::TEXTTOP => "vertical-align:text-top;",
                    k::ABSMIDDLE | k::ABSCENTER | k::MIDDLE | k::CENTER => "vertical-align:middle;",
                    k::BOTTOM | k::BASELINE => "vertical-align:baseline;",
                    _ => "",
                }),
                k::HSPACE if replaced => {
                    if let Some((kind, n)) = dimension(v) {
                        push(Prop::MarginLeft, kind, n, 0);
                        push(Prop::MarginRight, kind, n, 0);
                    }
                }
                k::VSPACE if replaced => {
                    if let Some((kind, n)) = dimension(v) {
                        push(Prop::MarginTop, kind, n, 0);
                        push(Prop::MarginBottom, kind, n, 0);
                    }
                }
                k::ALIGN if aligned => {
                    let ta = match lower_atom(v.trim()) {
                        k::LEFT if text_aligned => Some(TextAlign::Left),
                        k::RIGHT if text_aligned => Some(TextAlign::Right),
                        k::CENTER if text_aligned => Some(TextAlign::Center),
                        // 子の箱も寄せる
                        k::LEFT => Some(TextAlign::WebkitLeft),
                        k::RIGHT => Some(TextAlign::WebkitRight),
                        k::CENTER | k::MIDDLE => Some(TextAlign::WebkitCenter),
                        k::JUSTIFY => Some(TextAlign::Justify),
                        _ => None,
                    };
                    if tag == k::CAPTION && v.trim().eq_ignore_ascii_case("bottom") {
                        css.push_str("caption-side:bottom;");
                    } else if let Some(ta) = ta {
                        push(Prop::TextAlign, Vk::Kw, ta as i32, 0);
                    }
                }
                k::VALIGN if cell || group || matches!(tag, k::TR | k::COL | k::COLGROUP) => {
                    let va = match lower_atom(v.trim()) {
                        k::TOP => Some(6),
                        k::MIDDLE => Some(5),
                        k::BOTTOM => Some(7),
                        k::BASELINE => Some(0),
                        _ => None,
                    };
                    if let Some(va) = va {
                        push(Prop::VerticalAlign, Vk::Kw, va, 0);
                    }
                }
                k::NOWRAP if cell => push(Prop::TextWrapMode, Vk::Kw, TextWrapMode::Nowrap as i32, 0),
                k::CELLSPACING if tag == k::TABLE => {
                    if let Some(n) = int(v) {
                        push(Prop::BorderSpacingX, Vk::Px, n.min(1 << 15) * PX, 0);
                        push(Prop::BorderSpacingY, Vk::Px, n.min(1 << 15) * PX, 0);
                    }
                }
                k::BORDERCOLOR if tag == k::TABLE => {
                    if let Some(c) = legacy_color(v) {
                        for p in [Prop::BorderTopColor, Prop::BorderRightColor, Prop::BorderBottomColor, Prop::BorderLeftColor] {
                            push(p, Vk::Color, 0, c);
                        }
                    }
                }
                k::BORDER if replaced || tag == k::TABLE => {
                    // 値のない border は 1。画像の数でない値は効かない
                    let n = int(v).unwrap_or((tag == k::TABLE) as i32);
                    if n > 0 {
                        let style = if tag == k::TABLE { LineStyle::Outset } else { LineStyle::Solid };
                        for i in 0..4 {
                            push(BORDER_WIDTHS[i], Vk::Px, n.min(1000) * PX, 0);
                            push(BORDER_STYLES[i], Vk::Kw, style as i32, 0);
                        }
                    }
                }
                _ => {}
            }
        }
        self.hint_css(&css);
        if out.is_empty() {
            return;
        }
        // 同じ内容の指定は 1 つのブロックにまとめる
        let mut key = core::mem::take(&mut self.keybuf);
        key.clear();
        for d in &out {
            key.push((d.prop as u64) << 40 | (d.kind as u64) << 32 | d.v as u32 as u64);
            key.push((d.aux as u64) << 32 | d.x as u64);
        }
        let id = self.hint_keys.intern(&key) as usize;
        self.keybuf = key;
        if self.hint_blocks.len() <= id {
            self.hint_blocks.resize(id + 1, NONE);
        }
        if self.hint_blocks[id] == NONE {
            let start = self.local_decls.len();
            self.local_decls.extend_from_slice(&out);
            self.hint_blocks[id] = self.finish_local_block(start);
        }
        let block = self.hint_blocks[id];
        self.matched.push(Matched { level: 1, spec: 0, near: 0, order: 0, block, important: false, ua: false });
    }

    // 当てはまった宣言ブロックの並びから、スタイルを決める
    fn style_for(&mut self, matched: &mut [Matched], parent_style: u32, pseudo: u8) -> u32 {
        // 優先度の低い順に並べる
        if matched.len() > 1 {
            matched.sort_unstable_by_key(|m| (m.level, m.spec, m.near, m.order));
        }
        // 親のスタイルと、当てはまったブロックの並びが同じなら、結果も同じ
        let mut key = core::mem::take(&mut self.keybuf);
        key.clear();
        key.push(parent_style as u64 | (pseudo as u64) << 40);
        if self.cq {
            key.push((self.units.cqw as u64) << 32 | self.units.cqh as u64);
        }
        for m in matched.iter() {
            key.push((m.block as u64) << 32 | (m.level as u64 & 0x7FFF_FFFF) << 1 | m.important as u64);
        }
        let local = matched.iter().any(|m| m.block & LOCAL != 0);
        let results = if local { &mut self.local_results } else { &mut self.results };
        let kid = results.keys.intern(&key) as usize;
        self.keybuf = key;
        if results.ids.len() <= kid {
            results.ids.resize(kid + 1, NONE);
        }
        let known = results.ids[kid];
        if known != NONE && self.plain & 4 == 0 {
            self.styles.stats.reused += 1;
            return known;
        }
        self.styles.stats.cascaded += 1;
        let id = self.cascade(matched, parent_style, pseudo);
        let results = if local { &mut self.local_results } else { &mut self.results };
        results.ids[kid] = id;
        id
    }

    // revert / revert-layer: そのプロパティの、より低い段の宣言を探す
    fn fallback(&self, matched: &[Matched], prop: u16, below: u32, ua_only: bool) -> Option<(Decl, u32)> {
        for m in matched.iter().rev() {
            if m.level >= below || (ua_only && !m.ua) {
                continue;
            }
            let (normal, important) = self.block(m.block);
            let decls = if m.important { important } else { normal };
            if let Some(d) = decls.iter().rev().map(|&d| physical(d, self.flow)).find(|d| d.prop == prop) {
                return Some((d, m.level));
            }
        }
        None
    }

    // プロパティごとに勝つ宣言を選ぶ。書く向きで辺が決まる宣言があれば true
    fn pick(&mut self, matched: &[Matched]) -> bool {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp = [0; PROP_COUNT];
            self.generation = 1;
        }
        self.touched.clear();
        self.customs.clear();
        let mut logical = false;
        for m in matched {
            // 宣言を保持する領域と、勝者の表は独立している。インライン宣言もコピーせずに読む。
            let (normal, important) = Self::block_from(self.sheets, &self.local_blocks, &self.local_decls, m.block);
            let decls = if m.important { important } else { normal };
            for &d in decls {
                if d.prop == PROP_CUSTOM {
                    self.customs.push((d.x, d.v as u32));
                } else {
                    logical |= d.prop & LOGICAL != 0;
                    let d = physical(d, self.flow);
                    let p = d.prop as usize;
                    if p >= PROP_COUNT {
                        continue;
                    }
                    if self.stamp[p] != self.generation {
                        self.stamp[p] = self.generation;
                        self.touched.push(d.prop);
                    }
                    self.winners[p] = d;
                    self.winner_level[p] = m.level;
                }
            }
        }
        // revert と revert-layer を、より低い段の宣言に置き換える
        for t in 0..self.touched.len() {
            let p = self.touched[t] as usize;
            let mut guard = 0;
            while self.winners[p].kind == Vk::Wide
                && matches!(self.winners[p].v, WIDE_REVERT | WIDE_REVERT_LAYER)
                && guard < 64
            {
                guard += 1;
                let ua_only = self.winners[p].v == WIDE_REVERT;
                match self.fallback(matched, p as u16, self.winner_level[p], ua_only) {
                    Some((d, level)) => {
                        self.winners[p] = d;
                        self.winner_level[p] = level;
                    }
                    None => {
                        self.winners[p].v = super::props::WIDE_UNSET;
                        self.winner_level[p] = 0;
                    }
                }
            }
        }
        logical
    }

    fn cascade(&mut self, matched: &[Matched], parent_style: u32, pseudo: u8) -> u32 {
        let parent = if parent_style == NONE { 0 } else { self.styles.ids.items[parent_style as usize].text };
        let inherited = (self.styles.text.items[parent as usize].direction, self.styles.text.items[parent as usize].writing_mode);
        self.flow = Flow::default();
        if self.pick(matched) {
            // 書く向きで辺が変わる宣言がある。横書きで左から右でなければ、読み替えて選び直す
            let chosen = |p: Prop, inherited: u8| {
                let d = self.winners[p as usize];
                match d.kind {
                    _ if self.stamp[p as usize] != self.generation => inherited,
                    Vk::Kw => d.v as u8,
                    Vk::Wide if d.v == WIDE_INITIAL => 0,
                    _ => inherited,
                }
            };
            let direction = Direction::from_u8(chosen(Prop::Direction, inherited.0 as u8));
            let mode = WritingMode::from_u8(chosen(Prop::WritingMode, inherited.1 as u8));
            self.flow = Flow { axes: mode.axes(), rtl: direction == Direction::Rtl };
            if !self.flow.plain() {
                self.pick(matched);
            }
        }
        let is_root = parent_style == NONE;
        let parent_ids = if is_root {
            StyleIds { text: 0, boxs: 0, size: 0, border: 0, flex: 0, grid: 0, motion: 0 }
        } else {
            self.styles.ids.items[parent_style as usize]
        };
        let parent_text = self.styles.text.items[parent_ids.text as usize].clone();
        let parent_display = self.styles.boxs.items[parent_ids.boxs as usize].display;

        // カスタムプロパティ
        let base = self.custom_base(parent_text.custom, is_root);
        let custom = if self.customs.is_empty() { base } else { self.custom_set(parent_text.custom, base) };

        // var() を含む値を置き換える
        for t in 0..self.touched.len() {
            let p = self.touched[t] as usize;
            if self.winners[p].kind == Vk::Pending {
                let d = self.winners[p];
                self.winners[p] = match self.resolve_pending(d, custom) {
                    Some(r) => r,
                    // 置き換えられなければ、指定がなかったものとして扱う
                    None => Decl { prop: d.prop, kind: Vk::Wide, aux: 0, v: super::props::WIDE_UNSET, x: 0 },
                };
            }
        }

        let mut dirty = 0u8;
        for &p in &self.touched {
            dirty |= 1 << group_of(p);
        }
        let mut w = Work {
            text: parent_text.clone(),
            boxs: BoxStyle::initial(),
            size: SizeStyle::initial(),
            border: BorderStyle::initial(),
            flex: FlexStyle::initial(),
            grid: GridStyle::initial(),
            motion: MotionStyle::initial(),
        };
        w.text.custom = custom;
        let zoom = Prop::Zoom as usize;
        if self.stamp[zoom] == self.generation {
            let own = match self.winners[zoom] {
                Decl { kind: Vk::Num, v, .. } => v,
                Decl { kind: Vk::Wide, v: WIDE_INHERIT, .. } => self.styles.boxs.items[parent_ids.boxs as usize].zoom,
                _ => ONE,
            };
            // 0 になるほど小さい倍率と、桁があふれるほど大きい倍率は端に丸める
            w.text.zoom = ((parent_text.zoom as i64 * own as i64) >> 16).clamp(ONE as i64 / 1024, ONE as i64 * 1024) as i32;
        }
        // inherit のために、親のグループを必要になったら取り出す
        let mut parent_work: Option<Work> = None;
        let initial_text = TextStyle::initial();

        // 文字まわりを先に決める（em と currentcolor の基準になる）。font-size が最初
        let mut units = self.units;
        units.em = parent_text.font_size;
        (units.fam, units.weight, units.italic) = (parent_text.font_family, parent_text.font_weight, parent_text.font_style != FontStyle::Normal);
        if is_root {
            units.rem = 16 * PX;
        }
        let touched = core::mem::take(&mut self.touched);
        let font_size = Prop::FontSize as u16;
        if self.stamp[font_size as usize] == self.generation {
            let d = self.winners[font_size as usize];
            self.apply_text(&mut w.text, &d, &parent_text, &initial_text, &units);
            w.text.font_default |= d.kind == Vk::Wide && d.v == WIDE_INITIAL;
        }
        let family = Prop::FontFamily as u16;
        if self.stamp[family as usize] == self.generation {
            let d = self.winners[family as usize];
            self.apply_text(&mut w.text, &d, &parent_text, &initial_text, &units);
        }
        // 太さと斜体も先に（ch・ic を解くフォントが決まる）
        for p in [Prop::FontWeight, Prop::FontStyle] {
            if self.stamp[p as usize] == self.generation {
                let d = self.winners[p as usize];
                self.apply_text(&mut w.text, &d, &parent_text, &initial_text, &units);
            }
        }
        if w.text.font_default {
            // 大きさのキーワードは、標準のフォントでの大きさから決める
            let keyword = self.stamp[font_size as usize] == self.generation && {
                let d = &self.winners[font_size as usize];
                d.kind == Vk::Kw && d.v < 8 || d.kind == Vk::Wide && d.v == WIDE_INITIAL
            };
            let mono = |s: &Self, id: u32| matches!(s.styles.font_family(id), [Family::Monospace]);
            let from = !keyword && mono(self, parent_text.font_family);
            let to = mono(self, w.text.font_family);
            if from != to {
                let size = w.text.font_size as i64;
                w.text.font_size = if to { size * 13 / 16 } else { size * 16 / 13 } as i32;
            }
        }
        units.em = w.text.font_size;
        (units.fam, units.weight, units.italic) = (w.text.font_family, w.text.font_weight, w.text.font_style != FontStyle::Normal);
        if is_root {
            units.rem = w.text.font_size;
            self.units.rem = w.text.font_size;
        }
        // 次に color（currentcolor を混ぜる色の基準になる。color 自身の中では親の色）
        self.current = parent_text.color;
        let text_color = Prop::Color as u16;
        if self.stamp[text_color as usize] == self.generation {
            let d = self.winner(text_color);
            self.apply_text(&mut w.text, &d, &parent_text, &initial_text, &units);
        }
        self.current = w.text.color;
        for &p in &touched {
            if p != font_size && p != family && p != text_color && p != Prop::FontWeight as u16 && p != Prop::FontStyle as u16 && group_of(p) == G_TEXT {
                let mut d = self.winner(p);
                if is_root && PROPS[p as usize] == Prop::TextAlign && d.v == TA_MATCH {
                    d.v = TextAlign::Start as i32; // 見る親がない
                }
                self.apply_text(&mut w.text, &d, &parent_text, &initial_text, &units);
            }
        }
        // lh は、この要素の line-height
        units.lh = line_height(&w.text);
        if is_root {
            units.rlh = units.lh;
            self.units.rlh = units.lh;
        }
        let text_id = if dirty & 1 == 0 && custom == parent_text.custom && w.text.zoom == parent_text.zoom && !is_root {
            parent_ids.text
        } else {
            self.styles.text.intern(&w.text)
        };

        // 継承しないグループ
        let authored = dirty & (1 << G_BORDER) != 0 && touched.iter().any(|&p| !matches!(self.winner_level[p as usize], 0 | UA_IMPORTANT) && frames(PROPS[p as usize]));
        if dirty & !1 != 0 {
            for &p in &touched {
                let g = group_of(p);
                if g == G_TEXT {
                    continue;
                }
                let d = self.winner(p);
                if d.kind == Vk::Wide {
                    if d.v == WIDE_INHERIT && !is_root {
                        if !self.explicit.contains(&p) {
                            self.explicit.push(p);
                        }
                        let pw = parent_work.get_or_insert_with(|| Work {
                            text: parent_text.clone(),
                            boxs: self.styles.boxs.items[parent_ids.boxs as usize].clone(),
                            size: self.styles.size.items[parent_ids.size as usize].clone(),
                            border: self.styles.border.items[parent_ids.border as usize].clone(),
                            flex: self.styles.flex.items[parent_ids.flex as usize].clone(),
                            grid: self.styles.grid.items[parent_ids.grid as usize].clone(),
                            motion: self.styles.motion.items[parent_ids.motion as usize].clone(),
                        });
                        copy_field(PROPS[p as usize], &mut w, pw);
                    }
                    continue;
                }
                match g {
                    G_BOX => self.apply_box(&mut w.boxs, &d, &units),
                    G_SIZE => self.apply_size(&mut w.size, &d, &units),
                    G_BORDER => self.apply_border(&mut w.border, &d, &units, w.text.color),
                    G_FLEX => self.apply_flex(&mut w.flex, &d, &units),
                    G_GRID => self.apply_grid(&mut w.grid, &d, &units),
                    _ => self.apply_motion(&mut w.motion, &d, &units),
                }
            }
        }
        self.touched = touched;
        w.border.authored = authored && w.boxs.appearance != Appearance::None;
        w.border.pale = !authored;

        // 箱の種類の調整
        let mut boxs = w.boxs;
        if boxs.display != Display::None && boxs.display != Display::Contents {
            // トップレイヤーの箱は、流れから外れる
            if pseudo == 0 && boxs.position != Position::Fixed && self.on_top {
                boxs.position = Position::Absolute;
            }
            if matches!(boxs.position, Position::Absolute | Position::Fixed) {
                boxs.float = Float::None;
            }
            let blockify = boxs.float != Float::None
                || matches!(boxs.position, Position::Absolute | Position::Fixed)
                || is_root
                || (pseudo == 0
                    && (parent_display.is_flex() || parent_display.is_grid()));
            if blockify {
                boxs.was_inline = matches!(boxs.position, Position::Absolute | Position::Fixed)
                    && matches!(boxs.display, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineGridLanes | Display::InlineTable | Display::Ruby | Display::RubyText);
                boxs.display = match boxs.display {
                    Display::Inline | Display::InlineBlock | Display::Ruby | Display::RubyText => Display::Block,
                    Display::InlineFlex => Display::Flex,
                    Display::InlineGrid => Display::Grid,
                    Display::InlineGridLanes => Display::GridLanes,
                    Display::InlineTable => Display::Table,
                    Display::TableRowGroup
                    | Display::TableHeaderGroup
                    | Display::TableFooterGroup
                    | Display::TableRow
                    | Display::TableCell
                    | Display::TableColumnGroup
                    | Display::TableColumn
                    | Display::TableCaption => Display::Block,
                    d => d,
                };
            } else if boxs.display == Display::Inline && w.text.writing_mode != parent_text.writing_mode {
                // 親と向きの違う行内の箱は、行内のブロックになる（CSS Writing Modes 4 §3.1）
                boxs.display = Display::InlineBlock;
            }
        }
        let boxs = finish_box(boxs, w.text.color);
        w.border.finish(w.text.color);
        let ids = StyleIds {
            text: text_id,
            boxs: self.styles.boxs.intern(&boxs),
            size: if dirty & (1 << G_SIZE) != 0 { self.styles.size.intern(&w.size) } else { 0 },
            border: if dirty & (1 << G_BORDER) != 0 { self.styles.border.intern(&w.border) } else { 0 },
            flex: if dirty & (1 << G_FLEX) != 0 { self.styles.flex.intern(&w.flex) } else { 0 },
            grid: if dirty & (1 << G_GRID) != 0 { self.styles.grid.intern(&w.grid) } else { 0 },
            motion: if dirty & (1 << G_MOTION) != 0 { self.styles.motion.intern(&w.motion) } else { 0 },
        };
        self.styles.ids.intern(&ids)
    }

    // ---- カスタムプロパティと var() ----

    fn custom_name(&self, name: &str) -> Option<u32> {
        match self.sheets.atoms.get(name) {
            Some(a) => Some(a.as_u32()),
            None => {
                // 計算時に現れた名前
                self.styles.local_names.find(name).map(|i| 0x4000_0000 | i)
            }
        }
    }

    // text の中の var() を置き換えて out に書く。lookup は名前から値を返す（Err は「まだ決まっていない」）
    fn substitute(
        &self,
        text: &str,
        set: &[(u32, u32)],
        pending: &[u32],
        out: &mut String,
        depth: u32,
    ) -> Result<bool, ()> {
        const MAX_LEN: usize = 1 << 16;
        if depth > 16 {
            return Ok(false);
        }
        let mut tk = Tokens::new();
        tk.tokenize(text);
        let toks = &tk.toks;
        let mut copied = 0usize;
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if t.kind != Tk::Function {
                i += 1;
                continue;
            }
            let name = lower_atom(tk.text(text, t));
            if name == k::ENV {
                let close = (t.c as usize).min(toks.len());
                out.push_str(&text[copied..t.start as usize]);
                let a = skip_ws(toks, i + 1, close);
                let Some(area) = toks.get(a).filter(|t| a < close && t.kind == Tk::Ident) else { return Ok(false) };
                let mut comma = a + 1;
                while comma < close && toks[comma].kind != Tk::Comma {
                    comma = next(toks, comma, close);
                }
                if tk.text(text, area).starts_with("safe-area-inset-") {
                    out.push_str("/**/0px/**/"); // 画面の端は欠けていない
                } else if comma < close {
                    let hi = if close < toks.len() { toks[close].start as usize } else { text.len() };
                    let fb = text.get(toks[comma].end as usize..hi).unwrap_or("");
                    if !self.substitute(fb, set, pending, out, depth + 1)? {
                        return Ok(false);
                    }
                } else {
                    return Ok(false);
                }
                copied = if close < toks.len() { toks[close].end as usize } else { text.len() };
                i = close + 1;
                continue;
            }
            if name != k::VAR {
                i += 1;
                continue;
            }
            let close = (t.c as usize).min(toks.len());
            out.push_str(&text[copied..t.start as usize]);
            let a = skip_ws(toks, i + 1, close);
            if a >= close || toks[a].kind != Tk::Ident {
                return Ok(false);
            }
            let var = tk.text(text, &toks[a]);
            if !var.starts_with("--") {
                return Ok(false);
            }
            let id = self.custom_name(var);
            if let Some(id) = id
                && pending.contains(&id)
            {
                return Err(());
            }
            let found = id.and_then(|id| set.binary_search_by_key(&id, |e| e.0).ok().map(|k| set[k].1));
            let after = skip_ws(toks, a + 1, close);
            let has_fallback = after < close && toks[after].kind == Tk::Comma;
            if after < close && !has_fallback {
                return Ok(false);
            }
            // 隣のトークンとくっつかないように、コメントで区切る
            out.push_str("/**/");
            match found {
                Some(v) => {
                    let s = self.styles.arena.strs.get(v);
                    out.push_str(s);
                }
                None if has_fallback => {
                    let lo = toks[after].end as usize;
                    let hi = if close < toks.len() { toks[close].start as usize } else { text.len() };
                    let fb = text.get(lo..hi).unwrap_or("");
                    if !self.substitute(fb, set, pending, out, depth + 1)? {
                        return Ok(false);
                    }
                }
                None => return Ok(false),
            }
            out.push_str("/**/");
            if out.len() > MAX_LEN {
                return Ok(false);
            }
            copied = if close < toks.len() { toks[close].end as usize } else { text.len() };
            i = close + 1;
        }
        out.push_str(text.get(copied..).unwrap_or(""));
        Ok(out.len() <= MAX_LEN)
    }

    // 何も宣言されていない要素の組。@property で登録されたもののうち、継承しないもの（根ではすべて）を初期値にする
    fn custom_base(&mut self, parent: u32, is_root: bool) -> u32 {
        if self.c.registered.is_empty() {
            return parent;
        }
        let at = (parent as usize) * 2 + is_root as usize;
        if self.custom_bases.len() <= at {
            self.custom_bases.resize(at + 2, NONE);
        }
        if self.custom_bases[at] != NONE {
            return self.custom_bases[at];
        }
        let mut set = self.styles.custom.get(parent).to_vec();
        let registered = &self.c.registered;
        for r in registered.values() {
            if is_root || !r.inherits {
                let initial = self.initial_of(r);
                put_custom(&mut set, r.name, initial);
            }
        }
        let id = self.styles.custom.intern(&set);
        self.custom_bases[at] = id;
        id
    }

    // 登録された初期値（styles の文字列の番号）
    fn initial_of(&mut self, r: &Registered) -> Option<u32> {
        (r.initial != NONE).then(|| {
            let text = self.sheets.texts.get(r.initial).trim();
            match registered::computed(self.sheets.texts.get(r.syntax), text) {
                Some(v) => self.styles.arena.strs.intern(&v),
                None => self.styles.arena.strs.intern(text),
            }
        })
    }

    // この要素のカスタムプロパティの組を作る（何も宣言されていないときの組 base に、宣言されたものを重ねる）
    fn custom_set(&mut self, parent: u32, base: u32) -> u32 {
        // 親の組と宣言の並びが同じなら、前に作った組を使う
        let mut key = core::mem::take(&mut self.keybuf);
        key.clear();
        key.push((base as u64) << 32 | parent as u64);
        for &(name, text) in &self.customs {
            key.push((name as u64) << 32 | text as u64);
        }
        let kid = self.custom_keys.intern(&key) as usize;
        self.keybuf = key;
        if self.custom_results.len() <= kid {
            self.custom_results.resize(kid + 1, NONE);
        }
        let known = self.custom_results[kid];
        if known != NONE && self.plain & 8 == 0 {
            return known;
        }
        let id = self.build_custom_set(parent, base);
        self.custom_results[kid] = id;
        id
    }

    fn build_custom_set(&mut self, parent: u32, base: u32) -> u32 {
        let mut set: Vec<(u32, u32)> = self.styles.custom.get(base).to_vec();
        let of = |set: &[(u32, u32)], name: u32| set.binary_search_by_key(&name, |e| e.0).ok().map(|i| set[i].1);
        // 後の宣言が勝つ。名前の順に並べて、同じ名前は最後のものだけ残す
        let mut declared: Vec<(u32, u32)> = self.customs.clone();
        declared.sort_by_key(|e| e.0);
        let mut kept = 0;
        for k in 0..declared.len() {
            if k + 1 < declared.len() && declared[k + 1].0 == declared[k].0 {
                continue;
            }
            declared[kept] = declared[k];
            kept += 1;
        }
        declared.truncate(kept);
        // var() を含まないものは、そのまま値になる
        let mut waiting: Vec<(u32, u32)> = Vec::new();
        for &(name, text) in &declared {
            let s = self.text(text).trim();
            if s.eq_ignore_ascii_case("inherit") {
                let v = of(self.styles.custom.get(parent), name);
                if parent != base {
                    put_custom(&mut set, name, v);
                }
                continue;
            }
            // 低い段の値には戻せないので、revert も unset とみなす
            if matches!(lower_atom(s), k::UNSET | k::REVERT | k::REVERT_LAYER) {
                continue;
            }
            let r = self.c.registered.get(&name).copied();
            if s.eq_ignore_ascii_case("initial") {
                let v = r.and_then(|r| self.initial_of(&r));
                put_custom(&mut set, name, v);
            } else if s
                .as_bytes()
                .windows(4)
                .any(|w| w.eq_ignore_ascii_case(b"var(") || w.eq_ignore_ascii_case(b"env("))
            {
                // 決まるまでは「値なし」にしておく
                put_custom(&mut set, name, None);
                waiting.push((name, text));
            } else if r.is_none_or(|r| registered::valid(self.sheets.texts.get(r.syntax), s, false)) {
                let v = {
                    let mut buf = core::mem::take(&mut self.buf);
                    buf.clear();
                    match r.and_then(|r| registered::computed(self.sheets.texts.get(r.syntax), self.text(text))) {
                        Some(v) => buf.push_str(&v),
                        None => buf.push_str(self.text(text).trim()),
                    }
                    let v = self.styles.arena.strs.intern(&buf);
                    self.buf = buf;
                    v
                };
                put_custom(&mut set, name, Some(v));
            }
        }
        // ほかのプロパティを参照するものは、参照先を先に決める。参照が循環しているものは値なしになる。
        // 強連結成分を、参照される側から順に取り出す（Tarjan の方法。再帰しない）
        let n = waiting.len();
        let mut ranges: Vec<(u32, u32)> = Vec::with_capacity(n);
        for &(_, text) in &waiting {
            ranges.push(self.pending_refs(text));
        }
        const UNSEEN: u32 = u32::MAX;
        let mut index = alloc::vec![UNSEEN; n];
        let mut low = alloc::vec![0u32; n];
        let mut on_stack = alloc::vec![false; n];
        let mut self_ref = alloc::vec![false; n];
        let mut members: Vec<u32> = Vec::new();
        let mut call: Vec<(u32, u32)> = Vec::new(); // (項目, 次に見る参照)
        let mut counter = 0u32;
        let mut out = String::new();
        let mut src = String::new();
        for root in 0..n {
            if index[root] != UNSEEN {
                continue;
            }
            call.push((root as u32, 0));
            while let Some(&(v, pos)) = call.last() {
                let v = v as usize;
                if index[v] == UNSEEN {
                    index[v] = counter;
                    low[v] = counter;
                    counter += 1;
                    members.push(v as u32);
                    on_stack[v] = true;
                }
                // まだ見ていない参照先があれば、先にそちらへ
                let (rs, rn) = ranges[v];
                let mut pos = pos;
                let mut descend = None;
                while pos < rn {
                    let name = self.refs[(rs + pos) as usize];
                    pos += 1;
                    let Ok(w) = waiting.binary_search_by_key(&name, |e| e.0) else { continue };
                    if w == v {
                        self_ref[v] = true;
                    } else if index[w] == UNSEEN {
                        descend = Some(w as u32);
                        break;
                    } else if on_stack[w] {
                        low[v] = low[v].min(index[w]);
                    }
                }
                if let Some(top) = call.last_mut() {
                    top.1 = pos;
                }
                if let Some(w) = descend {
                    call.push((w, 0));
                    continue;
                }
                call.pop();
                if let Some(&(p, _)) = call.last() {
                    low[p as usize] = low[p as usize].min(low[v]);
                }
                if low[v] != index[v] {
                    continue;
                }
                // v を根とする強連結成分が決まった
                let mut size = 0;
                while let Some(w) = members.pop() {
                    on_stack[w as usize] = false;
                    size += 1;
                    if w as usize == v {
                        break;
                    }
                }
                if size > 1 || self_ref[v] {
                    continue; // 循環。値なしのまま
                }
                let (name, text) = waiting[v];
                src.clear();
                src.push_str(self.text(text).trim());
                out.clear();
                if self.substitute(&src, &set, &[], &mut out, 0) == Ok(true) {
                    let r = self.c.registered.get(&name);
                    if r.is_none_or(|r| registered::valid(self.sheets.texts.get(r.syntax), &out, false)) {
                        let plain = r.and_then(|r| registered::computed(self.sheets.texts.get(r.syntax), &out));
                        let value = self.styles.arena.strs.intern(plain.as_deref().unwrap_or(out.trim()));
                        put_custom(&mut set, name, Some(value));
                    }
                }
                // 置き換えられないか型に合わないものは、宣言がなかったことになる
                if self.c.registered.contains_key(&name) && of(&set, name).is_none() {
                    put_custom(&mut set, name, of(self.styles.custom.get(base), name));
                }
            }
        }
        self.styles.custom.intern(&set)
    }

    // var() を含む値が参照するカスタムプロパティの名前（値の文字列ごとに 1 回だけ調べる）
    fn pending_refs(&mut self, text: u32) -> (u32, u32) {
        if let Some(i) = self.refs_memo.get(text as u64) {
            return self.refs_ranges[i as usize];
        }
        let src = String::from(self.text(text));
        let mut tk = core::mem::replace(&mut self.tk, Tokens::new());
        tk.tokenize(&src);
        let start = self.refs.len() as u32;
        for (i, t) in tk.toks.iter().enumerate() {
            if t.kind == Tk::Function && lower_atom(tk.text(&src, t)) == k::VAR {
                let a = skip_ws(&tk.toks, i + 1, tk.toks.len());
                if let Some(name) = tk.toks.get(a).filter(|t| t.kind == Tk::Ident) {
                    // まだ番号のない名前は、どの組にもない
                    let id = self.custom_name(tk.text(&src, name)).unwrap_or(u32::MAX);
                    self.refs.push(id);
                }
            }
        }
        self.tk = tk;
        let range = (start, self.refs.len() as u32 - start);
        self.refs_memo.insert(text as u64, self.refs_ranges.len() as u32);
        self.refs_ranges.push(range);
        range
    }

    // var() を含む宣言を、置き換えてから解釈する
    fn resolve_pending(&mut self, d: Decl, custom: u32) -> Option<Decl> {
        // 結果は、参照するカスタムプロパティの値だけで決まる。値が同じなら前の結果を使う
        let (rs, rn) = self.pending_refs(d.x);
        let mut key = core::mem::take(&mut self.keybuf);
        key.clear();
        key.push((d.x as u64) << 32 | d.v as u32 as u64);
        {
            let set = self.styles.custom.get(custom);
            for &name in &self.refs[rs as usize..(rs + rn) as usize] {
                let v = set.binary_search_by_key(&name, |e| e.0).map_or(u32::MAX, |i| set[i].1);
                key.push(v as u64);
            }
        }
        let kid = self.pending_keys.intern(&key) as usize;
        self.keybuf = key;
        if self.pending_results.len() <= kid {
            self.pending_results.resize(kid + 1, (NONE, 0));
        }
        let known = self.pending_results[kid];
        let range = match Some(known).filter(|r| r.0 != NONE && self.plain & 16 == 0) {
            Some(r) => r,
            None => {
                let src = self.text(d.x);
                let set = self.styles.custom.get(custom);
                let mut out = String::new();
                let ok = self.substitute(src, set, &[], &mut out, 0) == Ok(true);
                let start = self.local_decls.len() as u32;
                if ok {
                    let mut tk = core::mem::replace(&mut self.tk, Tokens::new());
                    tk.tokenize(&out);
                    let mut decls = Vec::new();
                    let (lo, hi) = trim(&tk.toks, 0, tk.toks.len());
                    let mut p = DeclParser {
                        src: &out,
                        tk: &tk,
                        texts: &mut self.local_texts,
                        tag: LOCAL,
                        out: &mut decls,
                        scratch: &mut self.scratch,
                        ops: &mut self.ops,
                        names: &mut LocalNames { atoms: &self.sheets.atoms, extra: &mut self.styles.local_names },
                        unsupported: None,
                        quirks: false,
                    };
                    // 置き換えた結果が initial などのこともある
                    let name = if d.v as u16 & 0x8000 != 0 {
                        super::props_gen::SHORTHAND_NAMES[(d.v as u16 & 0x7FFF) as usize]
                    } else {
                        super::props_gen::PROP_NAMES[d.v as usize - 1]
                    };
                    if lo < hi {
                        p.declaration(name, lo, hi);
                    }
                    self.tk = tk;
                    // 置き換えた結果にさらに var() が残ることはない
                    decls.retain(|d| d.kind != Vk::Pending);
                    self.local_decls.extend_from_slice(&decls);
                }
                let range = (start, self.local_decls.len() as u32 - start);
                self.pending_results[kid] = range;
                range
            }
        };
        let flow = Flow::from_code(d.aux);
        let found = self.local_decls[range.0 as usize..(range.0 + range.1) as usize].iter().find(|r| {
            let own = r.prop & !LOGICAL;
            own == d.prop && d.aux == 0 || d.aux != 0 && flow.physical(own) == Some(d.prop)
        })?;
        Some(Decl { prop: d.prop, ..*found })
    }

    // ---- 値を計算値にする ----

    // 勝った宣言。currentcolor を混ぜる色は、ここで求める
    fn winner(&mut self, p: u16) -> Decl {
        let d = self.winners[p as usize];
        if d.kind != Vk::Raw || !is_color(PROPS[p as usize]) {
            return d;
        }
        let current = self.current;
        let c = self.with_raw(d.x, &Units::DEFAULT, |cx, hi| value::resolve_color(cx.src, cx.tk, 0, hi, Some(current)));
        match c {
            Some(value::ColorValue::Rgba(c)) => Decl { kind: Vk::Color, x: c.0, ..d },
            // SVG の url(..) は、そのまま持つ
            None if matches!(PROPS[p as usize], Prop::Fill | Prop::Stroke) => d,
            _ => Decl { kind: Vk::CurrentColor, ..d },
        }
    }

    // 計算時に解釈する値（文字列）を、トークンにして f に渡す
    /// ch・ic を、このフォントの寸法で解く Units にする（口がなければそのまま）
    fn font_units(&mut self, units: &Units) -> Units {
        let Some(mut hook) = self.dims else { return *units };
        self.styles.font_units = true;
        let key = (units.fam, units.weight, units.italic, units.em);
        let (ch, ic, ex, cap) = match self.dims_known.get(&key) {
            Some(&v) => v,
            None => {
                let mut names: Vec<&str> = Vec::new();
                for f in self.styles.font_family(units.fam) {
                    match *f {
                        Family::Named(n) => names.push(self.styles.string(n)),
                        _ => break,
                    }
                }
                let mono = font_is_mono(&self.styles, units.fam);
                let q = FontQuery { names: &names, mono, weight: units.weight, italic: units.italic, size: units.em };
                // 口は with_dims の間だけ有効（Computer はその中でだけ動く）
                let d = unsafe { hook.as_mut()(&q) };
                self.dims_known.insert(key, (d.ch, d.ic, d.ex, d.cap));
                (d.ch, d.ic, d.ex, d.cap)
            }
        };
        Units { ch, ic, ex, cap, ..*units }
    }

    fn with_raw<T>(&mut self, id: u32, units: &Units, f: impl FnOnce(&mut Cx, usize) -> Option<T>) -> Option<T> {
        let mut buf = core::mem::take(&mut self.buf);
        buf.clear();
        buf.push_str(self.text(id));
        let filled;
        let units = if self.dims.is_some() && mentions_font_unit(&buf) {
            filled = self.font_units(units);
            &filled
        } else {
            units
        };
        let mut tk = core::mem::replace(&mut self.tk, Tokens::new());
        tk.tokenize(&buf);
        let r = {
            let mut cx = Cx { src: &buf, tk: &tk, units, current: Some(self.current), arena: &mut self.styles.arena, ops: &mut self.ops };
            f(&mut cx, tk.toks.len())
        };
        self.tk = tk;
        self.buf = buf;
        r
    }

    fn len(&mut self, d: &Decl, units: &Units) -> Option<Len> {
        Some(match d.kind {
            Vk::Kw => match d.v {
                L_AUTO => Len::Auto,
                L_NONE => Len::None,
                L_NORMAL => Len::Normal,
                L_CONTENT => Len::Content,
                L_MIN_CONTENT => Len::MinContent,
                L_MAX_CONTENT => Len::MaxContent,
                L_FIT_CONTENT => Len::FitContent,
                L_STRETCH => Len::Stretch,
                _ => return None,
            },
            Vk::Px => Len::Px(d.v),
            Vk::Rel => {
                let unit = UNITS[d.aux as usize % UNITS.len()];
                let units = if matches!(unit, Unit::Ch | Unit::Ic | Unit::Ex | Unit::Cap) { self.font_units(units) } else { *units };
                Len::Px(units.resolve(unit, d.v))
            }
            Vk::Pct => Len::Percent(d.v),
            Vk::Raw => return self.with_raw(d.x, units, |cx, hi| cx.size(0, hi)),
            _ => return None,
        })
    }

    fn px(&mut self, d: &Decl, units: &Units) -> Option<i32> {
        match self.len(d, units)? {
            Len::Px(v) => Some(v),
            Len::Normal => Some(0),
            _ => None,
        }
    }

    fn number(&mut self, d: &Decl, units: &Units) -> Option<i32> {
        match d.kind {
            Vk::Num => Some(d.v),
            Vk::Raw => self.with_raw(d.x, units, |cx, hi| cx.number_or_percent(0, hi)),
            _ => None,
        }
    }

    fn apply_text(&mut self, t: &mut TextStyle, d: &Decl, parent: &TextStyle, initial: &TextStyle, units: &Units) {
        let prop = PROPS[d.prop as usize];
        if d.kind == Vk::Wide {
            // 継承するプロパティなので、inherit と unset は親の値のまま
            if d.v == WIDE_INITIAL {
                let mut w = Work {
                    text: core::mem::replace(t, initial.clone()),
                    boxs: BoxStyle::initial(),
                    size: SizeStyle::initial(),
                    border: BorderStyle::initial(),
                    flex: FlexStyle::initial(),
                    grid: GridStyle::initial(),
                    motion: MotionStyle::initial(),
                };
                let src = Work {
                    text: initial.clone(),
                    boxs: BoxStyle::initial(),
                    size: SizeStyle::initial(),
                    border: BorderStyle::initial(),
                    flex: FlexStyle::initial(),
                    grid: GridStyle::initial(),
                    motion: MotionStyle::initial(),
                };
                copy_field(prop, &mut w, &src);
                *t = w.text;
            }
            return;
        }
        let kw = d.v as u8;
        match prop {
            Prop::Color => {
                if d.kind == Vk::Color {
                    t.color = Color(d.x);
                }
            }
            Prop::FontFamily => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.font_family(0, hi)) {
                    t.font_family = id;
                }
            }
            Prop::FontSize => {
                const SIZES: [i32; 8] = [9, 10, 13, 16, 18, 24, 32, 48];
                let base = parent.font_size as i64;
                let size = match d.kind {
                    Vk::Kw if d.v < 8 => SIZES[d.v as usize] * PX,
                    Vk::Kw if d.v == 8 => (base * 6 / 5) as i32,
                    Vk::Kw => (base * 5 / 6) as i32,
                    Vk::Pct => value::percent_of(d.v, parent.font_size),
                    _ => match self.len(d, units) {
                        Some(Len::Px(v)) => v,
                        Some(Len::Percent(p)) => value::percent_of(p, parent.font_size),
                        Some(Len::Calc(id)) => value::eval(self.styles.arena.calcs.get(id), parent.font_size),
                        _ => return,
                    },
                };
                t.font_size = size.clamp(0, 1 << 24);
                t.font_default = match d.kind {
                    Vk::Kw if d.v < 8 => true,
                    Vk::Kw | Vk::Pct => parent.font_default,
                    Vk::Rel if matches!(UNITS[d.aux as usize % UNITS.len()], Unit::Em | Unit::Ex | Unit::Ch) => parent.font_default,
                    _ => false,
                };
            }
            Prop::FontWeight => {
                t.font_weight = match (d.kind, d.v) {
                    (Vk::Int, v) => v.clamp(1, 1000) as u16,
                    (Vk::Kw, 0) => match parent.font_weight {
                        0..=349 => 400,
                        350..=549 => 700,
                        _ => 900,
                    },
                    (Vk::Kw, _) => match parent.font_weight {
                        0..=549 => 100,
                        550..=749 => 400,
                        _ => 700,
                    },
                    _ => return,
                }
            }
            Prop::FontStyle => t.font_style = FontStyle::from_u8(kw),
            Prop::LineHeight => {
                t.line_height = match d.kind {
                    Vk::Kw => LineHeight::Normal,
                    Vk::Num => LineHeight::Number(d.v.max(0)),
                    Vk::Pct => LineHeight::Length(value::percent_of(d.v, t.font_size)),
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.number(0, hi)) {
                        Some(n) => LineHeight::Number(n.max(0)),
                        None => match self.len(d, units) {
                            Some(Len::Px(v)) => LineHeight::Length(v),
                            Some(Len::Percent(p)) => LineHeight::Length(value::percent_of(p, t.font_size)),
                            _ => return,
                        },
                    },
                    _ => match self.len(d, units) {
                        Some(Len::Px(v)) => LineHeight::Length(v.max(0)),
                        _ => return,
                    },
                }
            }
            Prop::TextAlign => {
                let rtl = parent.direction == Direction::Rtl;
                let parent = parent.text_align;
                t.text_align = match d.v {
                    TA_MATCH => match (parent, rtl) {
                        (TextAlign::Start, false) | (TextAlign::End, true) => TextAlign::Left,
                        (TextAlign::Start, true) | (TextAlign::End, false) => TextAlign::Right,
                        (p, _) => p,
                    },
                    TA_TH if parent == TextAlign::Start => TextAlign::Center,
                    TA_TABLE if matches!(parent, TextAlign::WebkitLeft | TextAlign::WebkitRight | TextAlign::WebkitCenter) => TextAlign::Start,
                    TA_TH | TA_TABLE => parent,
                    _ => TextAlign::from_u8(kw),
                }
            }
            Prop::TextTransform => t.text_transform = TextTransform::from_u8(kw),
            Prop::WhiteSpaceCollapse => t.white_space_collapse = WhiteSpaceCollapse::from_u8(kw),
            Prop::TextWrapMode => t.text_wrap_mode = TextWrapMode::from_u8(kw),
            Prop::TextWrapStyle => t.text_wrap_style = TextWrapStyle::from_u8(kw),
            Prop::TextSpacingTrim => t.text_spacing_trim = TextSpacingTrim::from_u8(kw),
            Prop::Hyphens => t.hyphens = Hyphens::from_u8(kw),
            Prop::TextJustify => t.text_justify = TextJustify::from_u8(kw),
            Prop::LineBreak => t.line_break = LineBreak::from_u8(kw),
            Prop::TextAlignLast => t.text_align_last = TextAlignLast::from_u8(kw),
            Prop::FontVariationSettings => {
                t.font_variations = match d.kind {
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.font_variations(0, hi)) {
                        Some(id) => id,
                        None => return,
                    },
                    _ => 0,
                }
            }
            Prop::FontFeatureSettings => {
                t.font_features = match d.kind {
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.font_features(0, hi)) {
                        Some(id) => id,
                        None => return,
                    },
                    _ => 0,
                }
            }
            Prop::FontKerning => t.font_kerning = FontKerning::from_u8(kw),
            Prop::FontVariantLigatures => t.font_ligatures = d.v as u8,
            Prop::FontVariantNumeric => t.font_numeric = d.v as u8,
            Prop::FontVariantCaps => t.font_caps = FontCaps::from_u8(kw),
            Prop::WordBreak => t.word_break = WordBreak::from_u8(kw),
            Prop::OverflowWrap => t.overflow_wrap = OverflowWrap::from_u8(kw),
            Prop::TextUnderlineOffset => t.text_underline_offset = self.len(d, units).unwrap_or(Len::Auto),
            Prop::LetterSpacing => t.letter_spacing = self.px(d, units).unwrap_or(t.letter_spacing),
            Prop::WordSpacing => t.word_spacing = self.px(d, units).unwrap_or(t.word_spacing),
            Prop::TextIndent => t.text_indent = self.len(d, units).unwrap_or(t.text_indent),
            Prop::ListStyleType => {
                t.list_style_string = 0;
                if d.kind == Vk::Kw {
                    t.list_style_type = ListStyleType::from_u8(kw);
                } else if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.string_value(0, hi)) {
                    (t.list_style_type, t.list_style_string) = (ListStyleType::Decimal, id + 1);
                }
            }
            Prop::ListStyleImage | Prop::TextShadow | Prop::Quotes => {
                let id = if d.kind == Vk::Raw {
                    let p = PROPS[d.prop as usize];
                    let id = self.with_raw(d.x, units, |cx, hi| match p {
                        Prop::ListStyleImage => cx.images(0, hi),
                        Prop::TextShadow => cx.shadows(0, hi),
                        _ => cx.quotes(0, hi),
                    });
                    let Some(id) = id else { return };
                    id
                } else {
                    0
                };
                match PROPS[d.prop as usize] {
                    Prop::ListStyleImage => t.list_style_image = id,
                    Prop::TextShadow => t.text_shadow = id,
                    _ => t.quotes = id,
                }
            }
            Prop::TabSize => {
                t.tab_size = if d.kind == Vk::Num { TabSize::Spaces(d.v) } else { self.px(d, units).map_or(t.tab_size, TabSize::Length) }
            }
            Prop::PointerEvents => t.pointer_events = PointerEvents::from_u8(kw),
            Prop::WebkitTextFillColor => match d.kind {
                Vk::Color => t.text_fill = Some(Color(d.x)),
                Vk::CurrentColor => t.text_fill = None,
                _ => {}
            },
            Prop::ListStylePosition => t.list_style_position = ListStylePosition::from_u8(kw),
            Prop::Visibility => t.visibility = Visibility::from_u8(kw),
            Prop::ImageRendering => t.image_rendering = ImageRendering::from_u8(kw),
            Prop::FontSynthesisWeight => t.font_synthesis_weight = FontSynthesis::from_u8(kw),
            Prop::FontSynthesisStyle => t.font_synthesis_style = FontSynthesis::from_u8(kw),
            Prop::BlockEllipsis => {
                t.block_ellipsis = if d.kind == Vk::Kw {
                    d.v as u32
                } else if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.string_value(0, hi)) {
                    id + 2
                } else {
                    return;
                }
            }
            Prop::Direction => t.direction = Direction::from_u8(kw),
            Prop::WritingMode => t.writing_mode = WritingMode::from_u8(kw),
            Prop::TextOrientation => t.text_orientation = TextOrientation::from_u8(kw),
            Prop::TextCombineUpright => t.text_combine = TextCombine::from_u8(kw),
            Prop::TextDecorationSkipInk => t.text_decoration_skip_ink = SkipInk::from_u8(kw),
            Prop::Cursor => t.cursor = Cursor::from_u8(kw),
            Prop::BorderCollapse => t.border_collapse = BorderCollapse::from_u8(kw),
            Prop::BorderSpacingX => t.border_spacing[0] = self.px(d, units).unwrap_or(t.border_spacing[0]),
            Prop::BorderSpacingY => t.border_spacing[1] = self.px(d, units).unwrap_or(t.border_spacing[1]),
            Prop::CaptionSide => t.caption_side = CaptionSide::from_u8(kw),
            Prop::EmptyCells => t.empty_cells = EmptyCells::from_u8(kw),
            p @ (Prop::Fill | Prop::Stroke) => {
                let v = match d.kind {
                    Vk::Kw => SvgPaint::None,
                    Vk::Color => SvgPaint::Color(Color(d.x)),
                    Vk::CurrentColor => SvgPaint::Current,
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.svg_url(0, hi)) {
                        Some(id) => SvgPaint::Url(id),
                        None => return,
                    },
                    _ => return,
                };
                if p == Prop::Fill {
                    t.fill = v;
                } else {
                    t.stroke = v;
                }
            }
            Prop::StrokeWidth => {
                if let Some(Len::Px(v)) = self.len(d, units) {
                    t.stroke_width = v.max(0);
                }
            }
            p @ (Prop::FillOpacity | Prop::StrokeOpacity) => {
                if let Some(v) = self.number(d, units) {
                    if p == Prop::FillOpacity {
                        t.fill_opacity = v.clamp(0, ONE);
                    } else {
                        t.stroke_opacity = v.clamp(0, ONE);
                    }
                }
            }
            Prop::StrokeLinecap => t.stroke_linecap = StrokeLinecap::from_u8(kw),
            Prop::StrokeLinejoin => t.stroke_linejoin = StrokeLinejoin::from_u8(kw),
            Prop::StrokeMiterlimit => t.stroke_miterlimit = self.number(d, units).unwrap_or(t.stroke_miterlimit),
            Prop::StrokeDasharray => {
                t.stroke_dasharray = match d.kind {
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.dash_array(0, hi)) {
                        Some(id) => id,
                        None => return,
                    },
                    _ => 0,
                }
            }
            Prop::StrokeDashoffset => t.stroke_dashoffset = self.len(d, units).unwrap_or(t.stroke_dashoffset),
            Prop::FillRule => t.fill_rule = FillRule::from_u8(kw),
            Prop::ClipRule => t.clip_rule = FillRule::from_u8(kw),
            Prop::TextAnchor => t.text_anchor = TextAnchor::from_u8(kw),
            Prop::DominantBaseline => t.dominant_baseline = DominantBaseline::from_u8(kw),
            _ => {}
        }
    }

    fn integer(&mut self, d: &Decl, units: &Units) -> Option<i32> {
        match d.kind {
            Vk::Int => Some(d.v),
            Vk::Raw => self.with_raw(d.x, units, |cx, hi| cx.integer(0, hi)),
            _ => None,
        }
    }

    fn apply_box(&mut self, b: &mut BoxStyle, d: &Decl, units: &Units) {
        let kw = d.v as u8;
        match PROPS[d.prop as usize] {
            Prop::Display => {
                b.display = Display::from_u8(kw);
                b.webkit_box = d.aux;
            }
            Prop::MaxLines => b.max_lines = MaxLines { lines: d.v as u32, auto: d.aux != 0 },
            Prop::Continue => b.cont = Continue::from_u8(kw),
            Prop::WebkitBoxOrient => b.box_orient_vertical = d.v != 0,
            Prop::Position => b.position = Position::from_u8(kw),
            Prop::Float => b.float = Float::from_u8(kw),
            Prop::Clear => b.clear = Clear::from_u8(kw),
            Prop::BoxSizing => b.box_sizing = BoxSizing::from_u8(kw),
            Prop::OverflowX => b.overflow_x = Overflow::from_u8(kw),
            Prop::OverflowY => b.overflow_y = Overflow::from_u8(kw),
            Prop::ZIndex => b.z_index = self.integer(d, units),
            Prop::Opacity => {
                if let Some(v) = self.number(d, units) {
                    b.opacity = v.clamp(0, ONE);
                }
            }
            Prop::StopColor => match d.kind {
                Vk::Color => b.stop_color = Color(d.x),
                Vk::CurrentColor => b.stop_color = self.current,
                _ => {}
            },
            Prop::StopOpacity => b.stop_opacity = self.number(d, units).map_or(b.stop_opacity, |v| v.clamp(0, ONE)),
            Prop::VerticalAlign => {
                b.vertical_align = if d.kind == Vk::Kw {
                    VerticalAlign::from_u8(kw)
                } else {
                    match self.len(d, units) {
                        Some(l) => VerticalAlign::Length(l),
                        None => return,
                    }
                }
            }
            Prop::TextDecorationLine => b.text_decoration_line = d.v as u8,
            Prop::TextDecorationThickness => b.text_decoration_thickness = self.len(d, units).unwrap_or(Len::Auto),
            Prop::TextDecorationStyle => b.text_decoration_style = TextDecorationStyle::from_u8(kw),
            Prop::TextDecorationColor => match d.kind {
                Vk::Color => {
                    b.text_decoration_color = Color(d.x);
                    b.decoration_current = false;
                }
                Vk::CurrentColor => b.decoration_current = true,
                _ => {}
            },
            Prop::TableLayout => b.table_layout = TableLayout::from_u8(kw),
            Prop::UserSelect => b.user_select = UserSelect::from_u8(kw),
            Prop::Appearance => b.appearance = Appearance::from_u8(kw),
            Prop::TextOverflow => {
                if let Some(v) = self.with_raw(d.x, units, |cx, hi| cx.text_overflow(0, hi)) {
                    b.text_overflow = v;
                }
            }
            Prop::Content => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.content(0, hi)) {
                    b.content = id;
                }
            }
            Prop::AspectRatio => {
                if let Some(r) = self.with_raw(d.x, units, |cx, hi| cx.aspect_ratio(0, hi)) {
                    b.aspect_ratio = r;
                }
            }
            Prop::ScrollbarWidth => b.scrollbar_width = ScrollbarWidth::from_u8(kw),
            Prop::ContentVisibility => b.content_visibility = ContentVisibility::from_u8(kw),
            Prop::Contain => b.contain = d.v as u8,
            Prop::ContainerType => b.container_type = d.v as u8,
            Prop::ContainerName => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.container_name(0, hi)) {
                    b.container_name = id;
                }
            }
            Prop::Isolation => b.isolation = Isolation::from_u8(kw),
            Prop::Zoom if d.kind == Vk::Num => b.zoom = d.v,
            Prop::MixBlendMode => b.mix_blend_mode = Blend::from_u8(kw),
            p @ (Prop::CounterReset | Prop::CounterIncrement | Prop::CounterSet) => {
                // 省いた値は、increment なら 1、それ以外は 0
                let default = (p == Prop::CounterIncrement) as i32;
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.counters(0, hi, default)) {
                    match p {
                        Prop::CounterReset => b.counter_reset = id,
                        Prop::CounterIncrement => b.counter_increment = id,
                        _ => b.counter_set = id,
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_size(&mut self, s: &mut SizeStyle, d: &Decl, units: &Units) {
        let Some(v) = self.len(d, units) else { return };
        let p = d.prop;
        let side = |first: Prop| (p - first as u16) as usize;
        match PROPS[p as usize] {
            Prop::Width => s.width = v,
            Prop::Height => s.height = v,
            Prop::MinWidth => s.min_width = v,
            Prop::MinHeight => s.min_height = v,
            Prop::MaxWidth => s.max_width = v,
            Prop::MaxHeight => s.max_height = v,
            Prop::ContainIntrinsicWidth => s.intrinsic[0] = v,
            Prop::ContainIntrinsicHeight => s.intrinsic[1] = v,
            Prop::MarginTop | Prop::MarginRight | Prop::MarginBottom | Prop::MarginLeft => {
                s.margin[side(Prop::MarginTop)] = v
            }
            Prop::PaddingTop | Prop::PaddingRight | Prop::PaddingBottom | Prop::PaddingLeft => {
                s.padding[side(Prop::PaddingTop)] = v
            }
            Prop::Top | Prop::Right | Prop::Bottom | Prop::Left => s.inset[side(Prop::Top)] = v,
            _ => {}
        }
    }

    fn apply_border(&mut self, b: &mut BorderStyle, d: &Decl, units: &Units, color: Color) {
        let p = d.prop;
        let side = |first: Prop| (p - first as u16) as usize;
        match PROPS[p as usize] {
            Prop::BorderTopWidth | Prop::BorderRightWidth | Prop::BorderBottomWidth | Prop::BorderLeftWidth => {
                if let Some(v) = self.px(d, units) {
                    b.width[side(Prop::BorderTopWidth)] = v.max(0);
                }
            }
            Prop::BorderTopStyle | Prop::BorderRightStyle | Prop::BorderBottomStyle | Prop::BorderLeftStyle => {
                b.style[side(Prop::BorderTopStyle)] = LineStyle::from_u8(d.v as u8)
            }
            Prop::BorderTopColor | Prop::BorderRightColor | Prop::BorderBottomColor | Prop::BorderLeftColor => {
                let i = side(Prop::BorderTopColor);
                match d.kind {
                    Vk::Color => {
                        b.color[i] = Color(d.x);
                        b.current &= !(1 << i);
                    }
                    Vk::CurrentColor => b.current |= 1 << i,
                    _ => {}
                }
            }
            Prop::BorderTopLeftRadius
            | Prop::BorderTopRightRadius
            | Prop::BorderBottomRightRadius
            | Prop::BorderBottomLeftRadius => {
                let i = side(Prop::BorderTopLeftRadius);
                b.radius[i] = match d.kind {
                    Vk::Px => [Len::Px(d.v), Len::Px(d.x as i32)],
                    Vk::Pct => [Len::Percent(d.v), Len::Percent(d.x as i32)],
                    Vk::Raw => {
                        // 「横 縦」か、1 つの値
                        let r = self.with_raw(d.x, units, |cx, hi| {
                            let toks = &cx.tk.toks;
                            let a = skip_ws(toks, 0, hi);
                            if a >= hi {
                                return None;
                            }
                            let mid = next(toks, a, hi);
                            let h = cx.length(a, mid)?;
                            let b = skip_ws(toks, mid, hi);
                            let v = if b < hi { cx.length(b, hi)? } else { h };
                            Some([h, v])
                        });
                        match r {
                            Some(r) => r,
                            None => return,
                        }
                    }
                    _ => match self.len(d, units) {
                        Some(l) => [l, l],
                        None => return,
                    },
                };
            }
            Prop::BackgroundColor => match d.kind {
                Vk::Color => b.background_color = Color(d.x),
                Vk::CurrentColor => b.background_color = color,
                _ => {}
            },
            Prop::Transform | Prop::Translate | Prop::Rotate | Prop::Scale => {
                let p = PROPS[d.prop as usize];
                let id = if d.kind == Vk::Raw {
                    let parsed = self.with_raw(d.x, units, |cx, hi| match p {
                        Prop::Transform => cx.transform_list(0, hi),
                        Prop::Translate => cx.individual(0, hi, 0),
                        Prop::Rotate => cx.individual(0, hi, 1),
                        _ => cx.individual(0, hi, 2),
                    });
                    match parsed {
                        Some(id) => id,
                        None => return,
                    }
                } else {
                    0
                };
                match p {
                    Prop::Transform => b.transform = id,
                    Prop::Translate => b.translate = id,
                    Prop::Rotate => b.rotate = id,
                    _ => b.scale = id,
                }
            }
            p @ (Prop::Filter | Prop::BackdropFilter) => {
                let id = match d.kind {
                    Vk::Raw => match self.with_raw(d.x, units, |cx, hi| cx.filters(0, hi)) {
                        Some(id) => id,
                        None => return,
                    },
                    _ => 0,
                };
                if p == Prop::Filter {
                    b.filter = id;
                } else {
                    b.backdrop_filter = id;
                }
            }
            p @ (Prop::TransformOrigin | Prop::PerspectiveOrigin) => {
                if d.kind == Vk::Raw {
                    let with_z = p == Prop::TransformOrigin;
                    if let Some((pos, z)) = self.with_raw(d.x, units, |cx, hi| cx.origin(0, hi, with_z)) {
                        if with_z {
                            b.transform_origin = pos;
                            b.origin_z = z;
                        } else {
                            b.perspective_origin = pos;
                        }
                    }
                }
            }
            Prop::Perspective => b.perspective = if d.kind == Vk::Kw { 0 } else { self.px(d, units).unwrap_or(0).max(0) },
            Prop::OutlineWidth => b.outline_width = self.px(d, units).unwrap_or(0).max(0),
            Prop::OutlineOffset => b.outline_offset = self.px(d, units).unwrap_or(0),
            Prop::OutlineStyle => b.outline_style = OutlineStyle::from_u8(d.v as u8),
            Prop::OutlineColor => match d.kind {
                Vk::Color => {
                    b.outline_color = Color(d.x);
                    b.current &= !16;
                }
                Vk::CurrentColor => b.current |= 16,
                _ => {}
            },
            Prop::ObjectFit => b.object_fit = ObjectFit::from_u8(d.v as u8),
            Prop::ObjectPosition => {
                if let Some(p) = self.with_raw(d.x, units, |cx, hi| cx.position(0, hi)) {
                    b.object_position = p;
                }
            }
            Prop::BorderImageSource => {
                b.border_image_source = if d.kind == Vk::Raw { self.with_raw(d.x, units, |cx, hi| cx.images(0, hi)).unwrap_or(0) } else { 0 };
            }
            p @ (Prop::BorderImageSlice | Prop::BorderImageWidth | Prop::BorderImageOutset) => {
                let kind = match p {
                    Prop::BorderImageSlice => 0,
                    Prop::BorderImageWidth => 1,
                    _ => 2,
                };
                let id = if d.kind == Vk::Raw { self.with_raw(d.x, units, |cx, hi| cx.border_image_values(0, hi, kind)).unwrap_or(0) } else { 0 };
                match p {
                    Prop::BorderImageSlice => b.border_image_slice = id,
                    Prop::BorderImageWidth => b.border_image_width = id,
                    _ => b.border_image_outset = id,
                }
            }
            Prop::BorderImageRepeat => {
                let word = |v: i32| match v & 15 {
                    1 => BiRepeat::Repeat,
                    2 => BiRepeat::Round,
                    3 => BiRepeat::Space,
                    _ => BiRepeat::Stretch,
                };
                b.border_image_repeat = [word(d.v), word(d.v >> 4)];
            }
            Prop::BackgroundAttachment => b.background_attachment = Attachment::from_u8(d.v as u8),
            Prop::TransformBox => b.transform_box = TransformBox::from_u8(d.v as u8),
            Prop::TransformStyle => b.transform_style = TransformStyle::from_u8(d.v as u8),
            Prop::BackfaceVisibility => b.backface_visibility = BackfaceVisibility::from_u8(d.v as u8),
            // 画像の層。文字列でない値は、一括指定で省かれたもの（初期値）
            p @ (Prop::BackgroundImage
            | Prop::BackgroundPositionX
            | Prop::BackgroundPositionY
            | Prop::BackgroundSize
            | Prop::BackgroundRepeat
            | Prop::BackgroundOrigin
            | Prop::BackgroundClip
            | Prop::MaskImage
            | Prop::MaskPosition
            | Prop::MaskSize
            | Prop::MaskRepeat
            | Prop::MaskOrigin
            | Prop::MaskClip
            | Prop::MaskComposite
            | Prop::ClipPath
            | Prop::Clip
            | Prop::BoxShadow) => {
                let id = if d.kind == Vk::Raw {
                    let parsed = self.with_raw(d.x, units, |cx, hi| match p {
                        Prop::BackgroundImage | Prop::MaskImage => cx.images(0, hi),
                        Prop::MaskPosition => cx.positions(0, hi),
                        // 一括指定から来たものは aux が 1（横と縦の両方が書いてある）
                        Prop::BackgroundPositionX | Prop::BackgroundPositionY => cx.axis_positions(0, hi, p == Prop::BackgroundPositionY, d.aux != 0),
                        Prop::BackgroundSize | Prop::MaskSize => cx.image_sizes(0, hi),
                        Prop::BackgroundOrigin | Prop::BackgroundClip => cx.bg_boxes(0, hi, p == Prop::BackgroundClip),
                        Prop::MaskOrigin | Prop::MaskClip => cx.bg_boxes(0, hi, false),
                        Prop::MaskComposite => cx.composites(0, hi),
                        Prop::ClipPath => cx.clip_path(0, hi),
                        Prop::Clip => cx.clip_rect(0, hi),
                        Prop::BoxShadow => cx.shadows(0, hi),
                        _ => cx.image_repeats(0, hi),
                    });
                    match parsed {
                        Some(id) => id,
                        None => return,
                    }
                } else {
                    0
                };
                *match p {
                    Prop::BackgroundImage => &mut b.background_image,
                    Prop::BackgroundPositionX => &mut b.background_position[0],
                    Prop::BackgroundPositionY => &mut b.background_position[1],
                    Prop::BackgroundSize => &mut b.background_size,
                    Prop::BackgroundRepeat => &mut b.background_repeat,
                    Prop::BackgroundOrigin => &mut b.background_origin,
                    Prop::BackgroundClip => &mut b.background_clip,
                    Prop::MaskImage => &mut b.mask_image,
                    Prop::MaskPosition => &mut b.mask_position,
                    Prop::MaskSize => &mut b.mask_size,
                    Prop::MaskOrigin => &mut b.mask_origin,
                    Prop::MaskClip => &mut b.mask_clip,
                    Prop::MaskComposite => &mut b.mask_composite,
                    Prop::ClipPath => &mut b.clip_path,
                    Prop::Clip => &mut b.clip,
                    Prop::BoxShadow => &mut b.box_shadow,
                    _ => &mut b.mask_repeat,
                } = id;
            }
            _ => {}
        }
    }

    fn apply_motion(&mut self, m: &mut MotionStyle, d: &Decl, units: &Units) {
        let p = PROPS[d.prop as usize];
        if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.motion(p, 0, hi)) {
            *match p {
                Prop::AnimationName => &mut m.names,
                Prop::AnimationDuration => &mut m.durations,
                Prop::AnimationTimingFunction => &mut m.easings,
                Prop::AnimationDelay => &mut m.delays,
                Prop::AnimationIterationCount => &mut m.counts,
                Prop::AnimationDirection => &mut m.directions,
                Prop::AnimationFillMode => &mut m.fills,
                Prop::AnimationPlayState => &mut m.plays,
                Prop::AnimationTimeline => &mut m.timelines,
                Prop::AnimationRangeStart => &mut m.range_starts,
                Prop::AnimationRangeEnd => &mut m.range_ends,
                Prop::TransitionProperty => &mut m.props,
                Prop::TransitionDuration => &mut m.prop_durations,
                Prop::TransitionTimingFunction => &mut m.prop_easings,
                Prop::TransitionDelay => &mut m.prop_delays,
                _ => &mut m.behaviors,
            } = id;
        }
    }

    fn apply_flex(&mut self, f: &mut FlexStyle, d: &Decl, units: &Units) {
        let kw = d.v as u8;
        match PROPS[d.prop as usize] {
            Prop::FlexDirection => f.direction = FlexDirection::from_u8(kw),
            Prop::FlexWrap => f.wrap = FlexWrap::from_u8(kw),
            Prop::FlexGrow => f.grow = self.number(d, units).unwrap_or(f.grow).max(0),
            Prop::FlexShrink => f.shrink = self.number(d, units).unwrap_or(f.shrink).max(0),
            Prop::FlexBasis => f.basis = self.len(d, units).unwrap_or(f.basis),
            Prop::JustifyContent => {
                f.justify_content = Align::from_u8(kw);
                f.mark(d.v, 1);
            }
            Prop::AlignItems => {
                f.align_items = Align::from_u8(kw);
                f.mark(d.v, 2);
            }
            Prop::AlignSelf => {
                f.align_self = Align::from_u8(kw);
                f.mark(d.v, 4);
            }
            Prop::AlignContent => {
                f.align_content = Align::from_u8(kw);
                f.mark(d.v, 8);
            }
            Prop::JustifyItems => {
                f.justify_items = Align::from_u8(kw);
                f.mark(d.v, 16);
            }
            Prop::JustifySelf => {
                f.justify_self = Align::from_u8(kw);
                f.mark(d.v, 32);
            }
            Prop::Order => f.order = self.integer(d, units).unwrap_or(f.order),
            Prop::RowGap => f.row_gap = self.len(d, units).unwrap_or(f.row_gap),
            Prop::ColumnGap => f.column_gap = self.len(d, units).unwrap_or(f.column_gap),
            Prop::ColumnCount => f.col_count = d.v.max(0) as u32,
            Prop::ColumnWidth => f.col_width = self.len(d, units).unwrap_or(f.col_width),
            Prop::ColumnRuleWidth => f.rule_width = self.px(d, units).unwrap_or(f.rule_width).max(0),
            Prop::ColumnRuleStyle => f.rule_style = LineStyle::from_u8(d.v as u8),
            Prop::ColumnRuleColor => match d.kind {
                Vk::Color => f.rule_color = Some(Color(d.x)),
                Vk::CurrentColor => f.rule_color = None,
                _ => {}
            },
            Prop::ColumnSpan => f.col_span_all = d.v != 0,
            Prop::ColumnFill => f.col_fill_auto = d.v != 0,
            Prop::BreakInside => f.avoid_inside = d.v != 0,
            Prop::ScrollbarColor => match d.kind {
                Vk::Color => f.thumb = Some(Color(d.x)),
                _ => f.thumb = None,
            },
            Prop::ScrollbarGutter => f.gutter = d.v as u8,
            Prop::OverflowClipMargin => f.clip_margin = self.px(d, units).unwrap_or(0).max(0),
            _ => {}
        }
    }

    fn apply_grid(&mut self, g: &mut GridStyle, d: &Decl, units: &Units) {
        let prop = PROPS[d.prop as usize];
        if prop == Prop::GridAutoFlow {
            g.auto_flow = GridAutoFlow::from_u8(d.v as u8);
            return;
        }
        match prop {
            Prop::GridLanesDirection => return g.lanes = LanesDirection::from_bits(d.v),
            Prop::GridLanesPack => return g.lanes_dense = d.v != 0,
            Prop::FitTolerance => return g.tolerance = self.len(d, units).unwrap_or(g.tolerance),
            _ => {}
        }
        if d.kind != Vk::Raw {
            return;
        }
        match prop {
            Prop::GridTemplateColumns | Prop::GridTemplateRows => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.track_list(0, hi)) {
                    if prop == Prop::GridTemplateColumns { g.template_columns = id } else { g.template_rows = id }
                }
            }
            Prop::GridTemplateAreas => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.template_areas(0, hi)) {
                    g.template_areas = id;
                }
            }
            Prop::GridAutoColumns | Prop::GridAutoRows => {
                if let Some(id) = self.with_raw(d.x, units, |cx, hi| cx.auto_tracks(0, hi)) {
                    if prop == Prop::GridAutoColumns { g.auto_columns = id } else { g.auto_rows = id }
                }
            }
            _ => {
                if let Some(line) = self.with_raw(d.x, units, |cx, hi| cx.grid_line(0, hi)) {
                    match prop {
                        Prop::GridRowStart => g.row_start = line,
                        Prop::GridRowEnd => g.row_end = line,
                        Prop::GridColumnStart => g.column_start = line,
                        _ => g.column_end = line,
                    }
                }
            }
        }
    }
}

const _: () = {
    // グループ分けは、プロパティの並び順に頼っている
    assert!(INHERITED[Prop::CaptionSide as usize] && !INHERITED[Prop::Display as usize]);
    assert!(matches!(Namespace::Html, Namespace::Html) && DEP_SIBLING != DEP_CHILDREN);
    let _ = (WIDE_INITIAL, E_FOCUS_WITHIN);
};
