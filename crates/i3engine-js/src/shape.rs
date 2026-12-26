//! 形（hidden class）。同じ順に同じプロパティを足したオブジェクトは同じ形を共有し、値だけを持つ
//!
//! ```text
//!  0 h         flags: DICT など
//!  4 proto     プロトタイプ
//!  8 parent    1 つ前の形（根なら 0）
//! 12 key       この形で足したキー（根なら 0）
//! 16 info      属性 (8) | スロット番号 (24)
//! 20 count     プロパティの数
//! 24 layout    種類 (8) | 固定フィールド数 (8) | インラインのスロット数 (8)
//! 28 table     キーを引く表（Array。作るのは引くのが遅いときだけ）
//! 32 trans     子の形の一覧（弱い Array）
//! ```
//!
//! オブジェクト: `[h=形][props][elems][固定フィールド × F][インライン × N]`。
//! スロット番号 i < N はインライン、それ以上は props の i - N 番目

use crate::heap::{ARRAY_WEAK, Heap, Kind, header};
use crate::value::Value;

pub const SHAPE_SIZE: usize = 40;

/// 形のフラグ: 辞書モード（props がハッシュ表。形はそのオブジェクト専用）
pub const DICT: u32 = 1;
/// プロパティを足せない（preventExtensions）
pub const NOT_EXTENSIBLE: u32 = 2;
/// プロトタイプとして使われている（変更されたら IC を捨てる目印）
pub const PROTOTYPE: u32 = 4;
/// 呼び出せる（関数）
pub const CALLABLE: u32 = 8;
/// new できる
pub const CONSTRUCTOR: u32 = 16;
/// 鎖をたどって引かれた回数（2 ビット。wants_table）
const LOOKUP_ONE: u32 = 64;
const LOOKUPS: u32 = 192;
/// 添字や名前のプロパティを外（Vm::host_hooks）が持つ Host オブジェクト（NodeList・Storage など）
pub const EXOTIC: u32 = 32;
/// [[IsHTMLDDA]]（Annex B.3.6）
pub const HTMLDDA: u32 = 256;

// 属性
pub const WRITABLE: u32 = 1;
pub const ENUMERABLE: u32 = 2;
pub const CONFIGURABLE: u32 = 4;
/// 値は Accessor セル
pub const ACCESSOR: u32 = 8;
/// 値はオブジェクトから計算する（関数の length・name、配列の length）。スロットは使わない
pub const NATIVE: u32 = 16;
pub const DEFAULT: u32 = WRITABLE | ENUMERABLE | CONFIGURABLE;

/// オブジェクトの種類
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum ObjKind {
    Plain = 0,
    Array,
    /// [code][env][home][fields: クラスのフィールドを初期化する関数]
    Function,
    /// [native 番号][data]
    Native,
    /// [target][this][args]
    Bound,
    Error,
    /// [primitive]: Boolean・Number・String・Symbol・BigInt の包み
    Primitive,
    /// [time]
    Date,
    /// [matcher][lastIndex は通常のプロパティ]
    RegExp,
    /// [table]
    Map,
    Set,
    WeakMap,
    WeakSet,
    /// [target]
    WeakRef,
    /// [state][result][reactions]
    Promise,
    /// [target][handler]
    Proxy,
    /// [bytes][detached][maxByteLength][byteLength][immutable]
    ArrayBuffer,
    /// [buffer][offset][length][type]
    TypedArray,
    DataView,
    /// [state][saved frame][async 関数なら Promise]
    Generator,
    /// [state][saved frame][queue]
    AsyncGenerator,
    /// [mapped env][code]
    Arguments,
    /// [iterated][index][kind]
    Iterator,
    Namespace,
    /// 外から作る（DOM など）。[host 番号][data]
    Host,
    FinalizationRegistry,
    /// [realm の番号]
    ShadowRealm,
    /// [target][realm の番号]: ShadowRealm をまたぐ関数
    Wrapped,
    /// [slots: Bytes]。Temporal の各型
    Temporal,
    /// JSON.rawJSON の結果
    RawJson,
    /// [廃棄の入れ物（廃棄済みなら undefined）]
    DisposableStack,
    AsyncDisposableStack,
    /// [config: Bytes][追加の値]。Intl の各クラス
    Intl,
}

impl ObjKind {
    /// 種類ごとの固定フィールドの数
    pub const fn fixed(self) -> u32 {
        match self {
            ObjKind::Plain | ObjKind::Namespace | ObjKind::RawJson => 0,
            ObjKind::Error => 1,
            ObjKind::Array => 1,
            ObjKind::Function => 4,
            ObjKind::Native | ObjKind::Host => 2,
            ObjKind::Bound => 3,
            ObjKind::Primitive | ObjKind::Date | ObjKind::WeakRef => 1,
            ObjKind::RegExp => 2,
            ObjKind::Map | ObjKind::Set | ObjKind::WeakMap | ObjKind::WeakSet => 1,
            ObjKind::Promise => 3,
            ObjKind::Proxy => 2,
            ObjKind::ArrayBuffer => 5,
            ObjKind::TypedArray | ObjKind::DataView => 4,
            ObjKind::Generator => 3,
            ObjKind::AsyncGenerator => 3,
            ObjKind::Arguments => 2,
            ObjKind::Iterator => 3,
            ObjKind::FinalizationRegistry => 2,
            ObjKind::ShadowRealm => 1,
            ObjKind::Wrapped => 2,
            ObjKind::Temporal => 1,
            ObjKind::Intl => 2,
            ObjKind::DisposableStack | ObjKind::AsyncDisposableStack => 1,
        }
    }
}

// ---- フィールドの読み書き ----

#[inline(always)]
pub fn proto(h: &Heap, s: Value) -> Value {
    h.rv(s.off() + 4)
}
#[inline(always)]
pub fn parent(h: &Heap, s: Value) -> Value {
    h.rv(s.off() + 8)
}
#[inline(always)]
pub fn key(h: &Heap, s: Value) -> Value {
    h.rv(s.off() + 12)
}
#[inline(always)]
pub fn info(h: &Heap, s: Value) -> (u32, u32) {
    let i = h.r32(s.off() + 16);
    (i & 0xff, i >> 8)
}
#[inline(always)]
pub fn count(h: &Heap, s: Value) -> u32 {
    h.r32(s.off() + 20)
}
#[inline(always)]
pub fn obj_kind(h: &Heap, s: Value) -> ObjKind {
    unsafe { core::mem::transmute(h.r32(s.off() + 24) as u8) }
}
#[inline(always)]
pub fn fixed(h: &Heap, s: Value) -> u32 {
    (h.r32(s.off() + 24) >> 8) & 0xff
}
/// ふつうのオブジェクトの中に取るプロパティの場所の数。セルは 8 バイト単位なので、奇数なら余りが出ない
pub const INLINE_MIN: u32 = 5;
pub const INLINE_MAX: u32 = 41;

/// n 個のプロパティを持つ見込みのオブジェクトの中に取る場所の数
pub fn inline_for(n: u32) -> u32 {
    n.clamp(INLINE_MIN, INLINE_MAX) | 1
}

#[inline(always)]
pub fn inline_cap(h: &Heap, s: Value) -> u32 {
    (h.r32(s.off() + 24) >> 16) & 0xff
}
#[inline(always)]
pub fn table(h: &Heap, s: Value) -> Value {
    h.rv(s.off() + 28)
}
#[inline(always)]
pub fn transitions(h: &Heap, s: Value) -> Value {
    h.rv(s.off() + 32)
}
#[inline(always)]
pub fn flags(h: &Heap, s: Value) -> u32 {
    h.flags(s)
}
#[inline(always)]
pub fn is_dict(h: &Heap, s: Value) -> bool {
    h.flags(s) & DICT != 0
}

/// オブジェクトの大きさ（バイト）
#[inline(always)]
pub fn instance_size(h: &Heap, s: Value) -> usize {
    crate::heap::align8(4 * (3 + fixed(h, s) + inline_cap(h, s)) as usize)
}

/// 固定フィールド i の位置（オブジェクトの先頭から）
#[inline(always)]
pub const fn fixed_offset(i: u32) -> u32 {
    12 + 4 * i
}

/// スロット i がインラインならその位置
#[inline(always)]
pub fn inline_offset(h: &Heap, s: Value, slot: u32) -> Option<u32> {
    (slot < inline_cap(h, s)).then(|| 12 + 4 * (fixed(h, s) + slot))
}

pub fn children(h: &Heap, s: Value, out: &mut impl FnMut(Value)) {
    out(proto(h, s));
    out(parent(h, s));
    out(key(h, s));
    out(table(h, s));
    // 遷移の一覧そのものは生かすが、中身は弱い（heap が ARRAY_WEAK を見てたどらない）
    out(transitions(h, s));
}

/// 形のセルを初期化する（確保は呼び出し側）
pub fn init(h: &mut Heap, s: Value, kind: ObjKind, proto: Value, inline: u32, flags: u32) {
    init_fixed(h, s, kind, proto, kind.fixed(), inline, flags)
}

/// 固定フィールドの数が種類で決まらない形
pub fn init_fixed(h: &mut Heap, s: Value, kind: ObjKind, proto: Value, fixed: u32, inline: u32, flags: u32) {
    let o = s.off();
    h.w32(o, header(Kind::Shape, flags));
    h.wv(o + 4, proto);
    h.w32(o + 24, kind as u32 | fixed << 8 | inline.min(255) << 16);
}

/// 子の形として、親の中身を写して key を足したものを作る
pub fn init_child(h: &mut Heap, child: Value, parent: Value, key: Value, attrs: u32, slot: u32) {
    let (p, c) = (parent.off(), child.off());
    let flags = h.flags(parent) & !(PROTOTYPE | LOOKUPS);
    h.w32(c, header(Kind::Shape, flags));
    h.wv(c + 4, proto(h, parent));
    h.wv(c + 8, parent);
    h.wv(c + 12, key);
    h.w32(c + 16, attrs | slot << 8);
    // count はスロットを使うプロパティの数（NATIVE はスロットを使わない）
    h.w32(c + 20, count(h, parent) + (attrs & NATIVE == 0) as u32);
    h.w32(c + 24, h.r32(p + 24));
}

/// 遷移の一覧から (key, attrs) の子を探す
pub fn find_transition(h: &Heap, s: Value, key: Value, attrs: u32) -> Option<Value> {
    let t = transitions(h, s);
    if !t.is_ref() || t.0 == 0 {
        return None;
    }
    let len = h.r32(t.off() + 4);
    for i in 0..len {
        let c = h.rv(t.off() + 8 + 4 * i);
        if c.is_ref() && c.0 != 0 && self::key(h, c) == key && info(h, c).0 == attrs {
            return Some(c);
        }
    }
    None
}

/// key を持つか。(スロット番号, 属性)
pub fn lookup(h: &Heap, s: Value, key: Value) -> Option<(u32, u32)> {
    let t = table(h, s);
    if t.0 != 0 {
        return lookup_table(h, t, key);
    }
    let mut c = s;
    while c.0 != 0 && self::key(h, c).0 != 0 {
        if self::key(h, c) == key {
            let (attrs, slot) = info(h, c);
            return Some((slot, attrs));
        }
        c = parent(h, c);
    }
    None
}

/// 表: [cap, (key, info) × cap]。open addressing
fn lookup_table(h: &Heap, t: Value, key: Value) -> Option<(u32, u32)> {
    let cap = h.r32(t.off() + 8) >> 1;
    let mut i = hash_key(h, key) & (cap - 1);
    loop {
        let k = h.rv(t.off() + 12 + 8 * i);
        if k == key {
            let info = h.r32(t.off() + 16 + 8 * i) >> 1;
            return Some((info >> 8, info & 0xff));
        }
        if k.0 == 0 {
            return None;
        }
        i = (i + 1) & (cap - 1);
    }
}

/// 表を作る必要があるか（鎖が長いのに何度も引かれた）。
/// 1 回通るだけの途中の形に表を持たせないよう、フラグの 2 ビットで引かれた回数を数える
pub fn wants_table(h: &mut Heap, s: Value) -> bool {
    if table(h, s).0 != 0 || count(h, s) <= 8 {
        return false;
    }
    let f = h.flags(s);
    if f & LOOKUPS == LOOKUPS {
        return true;
    }
    h.set_flags(s, f + LOOKUP_ONE);
    false
}

fn table_cap(h: &Heap, s: Value) -> u32 {
    ((count(h, s) + 4) * 2).next_power_of_two()
}

/// 表の Array の長さ
pub fn table_len(h: &Heap, s: Value) -> u32 {
    1 + 2 * table_cap(h, s)
}

/// 確保した Array に表を書き込む
pub fn fill_table(h: &mut Heap, s: Value, t: Value) {
    let cap = table_cap(h, s);
    h.wv(t.off() + 8, Value::smi(cap as i32));
    let mut c = s;
    while c.0 != 0 && key(h, c).0 != 0 {
        let k = key(h, c);
        let mut i = hash_key(h, k) & (cap - 1);
        while h.r32(t.off() + 12 + 8 * i) != 0 {
            i = (i + 1) & (cap - 1);
        }
        let (attrs, slot) = info(h, c);
        h.wv(t.off() + 12 + 8 * i, k);
        h.wv(t.off() + 16 + 8 * i, Value::smi((slot << 8 | attrs) as i32));
        c = parent(h, c);
    }
    h.wv(s.off() + 28, t);
}

/// 親の表を、キーを 1 つ足して子に引き継ぐ。
/// 途中の形ごとに表を残すと、プロパティを順に足すオブジェクトで、数の 2 乗のメモリを使う
pub fn pass_table(h: &mut Heap, parent: Value, child: Value) {
    let t = table(h, parent);
    if t.0 == 0 {
        return;
    }
    h.w32(parent.off() + 28, 0);
    let cap = h.r32(t.off() + 8) >> 1;
    if table_cap(h, child) != cap {
        return;
    }
    let k = key(h, child);
    let mut i = hash_key(h, k) & (cap - 1);
    while h.r32(t.off() + 12 + 8 * i) != 0 {
        i = (i + 1) & (cap - 1);
    }
    let (attrs, slot) = info(h, child);
    h.wv(t.off() + 12 + 8 * i, k);
    h.wv(t.off() + 16 + 8 * i, Value::smi((slot << 8 | attrs) as i32));
    h.wv(child.off() + 28, t);
}

/// キーのハッシュ（文字列と Symbol はセルに持つ値）
#[inline]
pub fn hash_key(h: &Heap, key: Value) -> u32 {
    if key.is_smi() {
        return (key.0 >> 1).wrapping_mul(0x9e37_79b9);
    }
    match h.kind(key) {
        Kind::Str1 | Kind::Str2 | Kind::Cons => h.r32(key.off() + 8),
        Kind::Symbol => h.r32(key.off() + 8),
        _ => key.0.wrapping_mul(0x9e37_79b9),
    }
}

/// 子の形を遷移の一覧に足す（一覧の Array は呼び出し側が確保して渡す。足りていれば None）
pub fn transitions_need(h: &Heap, s: Value) -> Option<u32> {
    let t = transitions(h, s);
    if t.0 == 0 {
        return Some(2);
    }
    let len = h.r32(t.off() + 4);
    for i in 0..len {
        if h.r32(t.off() + 8 + 4 * i) == 0 {
            return None;
        }
    }
    Some(len * 2)
}

pub fn add_transition(h: &mut Heap, s: Value, child: Value, grown: Option<Value>) {
    let mut t = transitions(h, s);
    if let Some(g) = grown {
        h.set_flags(g, ARRAY_WEAK);
        if t.0 != 0 {
            let len = h.r32(t.off() + 4);
            for i in 0..len {
                let c = h.r32(t.off() + 8 + 4 * i);
                h.w32(g.off() + 8 + 4 * i, c);
            }
        }
        h.wv(s.off() + 32, g);
        t = g;
    }
    let len = h.r32(t.off() + 4);
    for i in 0..len {
        if h.r32(t.off() + 8 + 4 * i) == 0 {
            h.wv(t.off() + 8 + 4 * i, child);
            return;
        }
    }
}

/// GC の後: 遷移の一覧から死んだ形を消す
pub fn prune_transitions(h: &mut Heap, s: Value) {
    let t = transitions(h, s);
    if t.0 == 0 {
        return;
    }
    let len = h.r32(t.off() + 4);
    for i in 0..len {
        let c = h.rv(t.off() + 8 + 4 * i);
        if c.0 != 0 && !h.is_marked(c) {
            h.w32(t.off() + 8 + 4 * i, 0);
        }
    }
}

/// 列挙できるプロパティがあるか（辞書モードでない形だけ）
pub fn has_enumerable(h: &Heap, s: Value) -> bool {
    let mut c = s;
    while c.0 != 0 && key(h, c).0 != 0 {
        if info(h, c).0 & ENUMERABLE != 0 {
            return true;
        }
        c = parent(h, c);
    }
    false
}

/// キーを足していった順に並べる（列挙の順番）
pub fn keys_in_order(h: &Heap, s: Value, out: &mut alloc::vec::Vec<(Value, u32, u32)>) {
    let start = out.len();
    let mut c = s;
    while c.0 != 0 && key(h, c).0 != 0 {
        let (attrs, slot) = info(h, c);
        out.push((key(h, c), slot, attrs));
        c = parent(h, c);
    }
    out[start..].reverse();
}
