//! RegExp
//!
//! RegExp オブジェクト: `[matcher: vm.regexps の番号(Smi)][source: 文字列]`、lastIndex はインラインのスロット 0
//! （書き込めて列挙しない）。素の RegExp（形が標準で prototype の exec が元のまま）は、exec の結果の
//! オブジェクトを作らずに直接回す。
//!
//! regexp_ctor の data（固定フィールド 1）に Array を持つ: `[コンパイル済みの表, 直前の入力, その UTF-16 版, "exec", exec]`。
//! 表は null プロトタイプの辞書で、キーは "フラグ/パターン"、値は vm.regexps の番号。

use super::string::{Sb, get_method, is_regexp, substitute};
use super::{accessor, accessor_key, arg, ctor, iter_result, method, method_sym, native};
use crate::object::R;
use crate::shape::{self, ACCESSOR, CONFIGURABLE, DEFAULT, ObjKind, WRITABLE};
use crate::string::Chars;
use crate::value::Value;
use crate::vm::{NativeFn, Vm};
use alloc::boxed::Box;
use alloc::vec::Vec;

type Caps = Vec<Option<(usize, usize)>>;

const C_TABLE: u32 = 0;
const C_INPUT: u32 = 1;
const C_WIDE: u32 = 2;
const C_EXEC_KEY: u32 = 3;
const C_EXEC_FN: u32 = 4;
/// 旧式の静的プロパティが有効な RegExp（[[LegacyFeaturesEnabled]]）の印。fixed 0 の上位に載せる
const LEGACY_BIT: i32 = 1 << 24;

pub(super) fn is_legacy(vm: &Vm, rx: Value) -> bool {
    vm.fixed(rx, 0).as_smi() & LEGACY_BIT != 0
}

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 0);
    vm.intr.regexp_proto = proto;
    let c = ctor(vm, "RegExp", 2, regexp_ctor, proto);
    vm.intr.regexp_ctor = c;

    let table = vm.new_plain_with(Value::NULL, 0);
    vm.to_dict(table);
    let cache = vm.alloc_array(7);
    for i in 0..7 {
        vm.array_set(cache, i, Value::UNDEFINED);
    }
    vm.array_set(cache, C_TABLE, table);
    vm.set_fixed(c, 1, cache);

    let sp = vm.atoms.sym_species;
    accessor_key(vm, c, sp, "[Symbol.species]", Some(species_getter), None);

    method(vm, c, "escape", 1, escape);
    let exec_fn = method(vm, proto, "exec", 1, exec);
    let key = vm.intern_str("exec");
    vm.array_set(cache, C_EXEC_KEY, key);
    vm.array_set(cache, C_EXEC_FN, exec_fn);
    super::regexp_legacy::init(vm, c);
    method(vm, proto, "test", 1, test);
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "compile", 2, compile_m);
    accessor(vm, proto, "dotAll", Some(get_dot_all), None);
    accessor(vm, proto, "flags", Some(get_flags), None);
    accessor(vm, proto, "global", Some(get_global), None);
    accessor(vm, proto, "hasIndices", Some(get_has_indices), None);
    accessor(vm, proto, "ignoreCase", Some(get_ignore_case), None);
    accessor(vm, proto, "multiline", Some(get_multiline), None);
    accessor(vm, proto, "source", Some(get_source), None);
    accessor(vm, proto, "sticky", Some(get_sticky), None);
    accessor(vm, proto, "unicode", Some(get_unicode), None);
    accessor(vm, proto, "unicodeSets", Some(get_unicode_sets), None);
    let k = vm.atoms.sym_match;
    method_sym(vm, proto, k, "[Symbol.match]", 1, rx_match);
    let k = vm.atoms.sym_match_all;
    method_sym(vm, proto, k, "[Symbol.matchAll]", 1, rx_match_all);
    let k = vm.atoms.sym_replace;
    method_sym(vm, proto, k, "[Symbol.replace]", 2, rx_replace);
    let k = vm.atoms.sym_search;
    method_sym(vm, proto, k, "[Symbol.search]", 1, rx_search);
    let k = vm.atoms.sym_split;
    method_sym(vm, proto, k, "[Symbol.split]", 2, rx_split);

    // %RegExpStringIteratorPrototype%
    let ip = vm.intr.iterator_proto;
    let rsip = vm.new_plain_with(ip, 0);
    vm.intr.regexp_string_iterator_proto = rsip;
    method(vm, rsip, "next", 0, string_iter_next);
    let tag = vm.new_str("RegExp String Iterator");
    let k = vm.atoms.sym_to_string_tag;
    vm.put(rsip, k, tag, CONFIGURABLE);
}

// ---- 内部の表現 ----

#[inline]
fn is_rx(vm: &Vm, v: Value) -> bool {
    vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::RegExp
}

#[inline]
fn rx_id(vm: &Vm, rx: Value) -> usize {
    (vm.fixed(rx, 0).as_smi() & (LEGACY_BIT - 1)) as usize
}

fn rx_flags(vm: &Vm, rx: Value) -> ::regexp::Flags {
    vm.regexps[rx_id(vm, rx)].as_ref().unwrap().flags()
}

pub(super) fn cache(vm: &Vm) -> Value {
    vm.fixed(vm.intr.regexp_ctor, 1)
}

fn this_obj(vm: &mut Vm, this: Value, name: &str) -> R<Value> {
    if vm.heap_is_object(this) {
        return Ok(this);
    }
    let d = vm.describe(this);
    Err(vm.type_error(&alloc::format!("Method RegExp.prototype.{} called on incompatible receiver {}", name, d)))
}

fn is_native(vm: &Vm, v: Value, f: NativeFn) -> bool {
    vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Native && {
        let i = vm.native_index_of(v);
        vm.natives[i].f as usize == f as usize
    }
}

/// 空の部分は共有し、そうでなければ切り出す
fn sub(vm: &mut Vm, s: Value, a: usize, b: usize) -> Value {
    if a >= b { vm.atoms.empty } else { vm.substring(s, a, b) }
}

fn caps_value(vm: &mut Vm, s: Value, c: Option<(usize, usize)>) -> Value {
    match c {
        Some((a, b)) => sub(vm, s, a, b),
        None => Value::UNDEFINED,
    }
}

fn str_has(vm: &mut Vm, s: Value, c: u8) -> bool {
    let c = c as u16;
    let ch = vm.chars(s);
    (0..ch.len()).any(|i| ch.at(i) == c)
}

// ---- コンパイルと表 ----

/// (pattern, flags) → vm.regexps の番号。同じものは使い回す
pub(crate) fn compile(vm: &mut Vm, pattern: Value, flags: Value) -> R<usize> {
    let mut sb = Sb::new();
    sb.push_value(vm, flags);
    sb.push(b'/' as u16);
    sb.push_value(vm, pattern);
    let key = sb.finish(vm);
    let key = vm.intern(key);
    let table = vm.array_get(cache(vm), C_TABLE);
    let found = vm.get(table, key, table)?;
    if found != Value::UNDEFINED {
        return Ok(found.as_smi() as usize);
    }
    let p16 = vm.chars(pattern).to_vec();
    let fl = vm.to_rust(flags);
    if ::regexp::Flags::parse(&fl).is_none() {
        return Err(vm.syntax_error(&alloc::format!("Invalid flags supplied to RegExp constructor '{}'", fl)));
    }
    match ::regexp::Regex::new(&p16, &fl) {
        Ok(re) => {
            vm.regexps.push(Some(Box::new(re)));
            let id = vm.regexps.len() - 1;
            vm.put(table, key, Value::smi(id as i32), DEFAULT);
            Ok(id)
        }
        Err(e) => {
            let src = vm.to_rust(pattern);
            Err(vm.syntax_error(&alloc::format!("Invalid regular expression: /{}/{}: {}", src, fl, e.message())))
        }
    }
}

fn new_regexp(vm: &mut Vm, proto: Value, id: usize, source: Value, legacy: bool) -> Value {
    let sh = vm.root_shape(ObjKind::RegExp, proto, 1);
    let o = vm.new_object(sh);
    vm.set_fixed(o, 0, Value::smi(id as i32 | if legacy { LEGACY_BIT } else { 0 }));
    vm.set_fixed(o, 1, source);
    let k = vm.atoms.last_index;
    vm.put(o, k, Value::smi(0), WRITABLE);
    o
}

fn to_string_or_empty(vm: &mut Vm, v: Value) -> R<Value> {
    if v == Value::UNDEFINED { Ok(vm.atoms.empty) } else { vm.to_string(v) }
}

/// RegExpCreate（P と F は ToString 前の値）
/// RegExp.escape（文字列をそのまま照合するパターンにする）
fn escape(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = arg(args, 0);
    if !vm.is_string(s) {
        return Err(vm.type_error("RegExp.escape requires a string"));
    }
    let u = vm.chars(s).to_vec();
    let mut sb = Sb::new();
    // \xHH か \uHHHH
    fn hex(sb: &mut Sb, prefix: u8, n: u16, digits: u32) {
        sb.push(b'\\' as u16);
        sb.push(prefix as u16);
        for i in (0..digits).rev() {
            sb.push(b"0123456789abcdef"[((n >> (4 * i)) & 15) as usize] as u16);
        }
    }
    let mut i = 0;
    while i < u.len() {
        let c = u[i];
        let first = i == 0;
        i += 1;
        let ch = if c < 128 { c as u8 } else { 0 };
        // 先頭の英数字は、前の \0 や \c などとつながらないように
        if first && ch != 0 && ch.is_ascii_alphanumeric() {
            hex(&mut sb, b'x', c, 2);
            continue;
        }
        // 対になったサロゲートはそのまま
        if (0xd800..0xdc00).contains(&c) && i < u.len() && (0xdc00..0xe000).contains(&u[i]) {
            sb.push(c);
            sb.push(u[i]);
            i += 1;
            continue;
        }
        if ch != 0 && b"^$\\.*+?()[]{}|/".contains(&ch) {
            sb.push(b'\\' as u16);
            sb.push(c);
        } else if let Some(e) = match c {
            9 => Some(b't'),
            10 => Some(b'n'),
            11 => Some(b'v'),
            12 => Some(b'f'),
            13 => Some(b'r'),
            _ => None,
        } {
            sb.push(b'\\' as u16);
            sb.push(e as u16);
        } else if (ch != 0 && b",-=<>#&!%:;@~'`\"".contains(&ch))
            || matches!(c, 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
        {
            if c <= 0xff {
                hex(&mut sb, b'x', c, 2);
            } else {
                hex(&mut sb, b'u', c, 4);
            }
        } else if (0xd800..0xe000).contains(&c) {
            hex(&mut sb, b'u', c, 4);
        } else {
            sb.push(c);
        }
    }
    Ok(sb.finish(vm))
}

pub fn regexp_create(vm: &mut Vm, pattern: Value, flags: Value) -> R<Value> {
    let p = to_string_or_empty(vm, pattern)?;
    let f = to_string_or_empty(vm, flags)?;
    let id = compile(vm, p, f)?;
    let proto = vm.intr.regexp_proto;
    Ok(new_regexp(vm, proto, id, p, true))
}

/// /pattern/flags のリテラル
pub fn create(vm: &mut Vm, pattern: Value, flags: Value) -> R<Value> {
    let id = compile(vm, pattern, flags)?;
    let proto = vm.intr.regexp_proto;
    Ok(new_regexp(vm, proto, id, pattern, true))
}

fn regexp_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (nt, callee) = (vm.native_new_target, vm.native_callee);
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let is_new = this == Value::HOLE;
    let pattern_is_regexp = is_regexp(vm, pattern)?;
    if !is_new && pattern_is_regexp && flags == Value::UNDEFINED {
        let ck = vm.atoms.constructor;
        let pc = vm.get(pattern, ck, pattern)?;
        if pc == callee {
            return Ok(pattern);
        }
    }
    let (p, f);
    if is_rx(vm, pattern) {
        p = vm.fixed(pattern, 1);
        f = if flags == Value::UNDEFINED { flags_string(vm, pattern) } else { flags };
    } else if pattern_is_regexp {
        let sk = vm.key_from_str("source");
        p = vm.get(pattern, sk, pattern)?;
        f = if flags == Value::UNDEFINED {
            let fk = vm.key_from_str("flags");
            vm.get(pattern, fk, pattern)?
        } else {
            flags
        };
    } else {
        p = pattern;
        f = flags;
    }
    let target = if is_new { nt } else { callee };
    let proto = vm.proto_from_ctor(target, |vm| vm.intr.regexp_proto)?;
    let p = to_string_or_empty(vm, p)?;
    let f = to_string_or_empty(vm, f)?;
    let id = compile(vm, p, f)?;
    Ok(new_regexp(vm, proto, id, p, target == vm.intr.regexp_ctor))
}

fn species_getter(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

fn flags_string(vm: &mut Vm, rx: Value) -> Value {
    let s = rx_flags(vm, rx).to_string();
    vm.new_str(&s)
}

// ---- lastIndex ----

fn std_shape(vm: &Vm, rx: Value) -> bool {
    let s = vm.shape_of(rx);
    let h = &vm.heap;
    shape::proto(h, s) == vm.intr.regexp_proto
        && !shape::is_dict(h, s)
        && shape::count(h, s) == 1
        && shape::key(h, s) == vm.atoms.last_index
        && shape::info(h, s).0 == WRITABLE
}

/// 素の RegExp か（標準の形で、prototype の exec が元のまま）
fn pristine(vm: &mut Vm, rx: Value) -> bool {
    if !is_rx(vm, rx) || !std_shape(vm, rx) {
        return false;
    }
    let c = cache(vm);
    let (key, f) = (vm.array_get(c, C_EXEC_KEY), vm.array_get(c, C_EXEC_FN));
    let rp = vm.intr.regexp_proto;
    match vm.find_own(rp, key) {
        Some((loc, attrs)) if attrs & ACCESSOR == 0 => vm.read_loc(rp, key, loc) == f,
        _ => false,
    }
}

fn slot_offset(vm: &Vm, rx: Value) -> u32 {
    rx.off() + shape::inline_offset(&vm.heap, vm.shape_of(rx), 0).unwrap()
}

fn get_last_index(vm: &mut Vm, rx: Value) -> R<f64> {
    let v = if std_shape(vm, rx) {
        vm.heap.rv(slot_offset(vm, rx))
    } else {
        let k = vm.atoms.last_index;
        vm.get(rx, k, rx)?
    };
    if v.is_smi() && v.as_smi() >= 0 {
        return Ok(v.as_smi() as f64);
    }
    vm.to_length(v)
}

fn set_last_index_v(vm: &mut Vm, rx: Value, v: Value) -> R<()> {
    if std_shape(vm, rx) {
        let at = slot_offset(vm, rx);
        vm.heap.wv(at, v);
        return Ok(());
    }
    let k = vm.atoms.last_index;
    vm.put_value(rx, k, v, true)
}

fn set_last_index(vm: &mut Vm, rx: Value, n: usize) -> R<()> {
    let v = vm.number(n as f64);
    set_last_index_v(vm, rx, v)
}

/// AdvanceStringIndex
fn advance(vm: &mut Vm, s: Value, i: usize, unicode: bool) -> usize {
    if !unicode {
        return i + 1;
    }
    let len = vm.str_len(s);
    if i + 1 >= len {
        return i + 1;
    }
    let c = vm.chars(s);
    if (0xd800..0xdc00).contains(&c.at(i)) && (0xdc00..0xe000).contains(&c.at(i + 1)) { i + 2 } else { i + 1 }
}

/// 空の文字列に合ったとき、lastIndex を次の文字に進める
fn pass_empty(vm: &mut Vm, rx: Value, s: Value, unicode: bool) -> R<()> {
    let i = get_last_index(vm, rx)?;
    // lastIndex は 2^53 - 1 まであり、32 ビットの usize に収まらない
    let next = if i < vm.str_len(s) as f64 { advance(vm, s, i as usize, unicode) as f64 } else { i + 1.0 };
    let v = vm.number(next);
    set_last_index_v(vm, rx, v)
}

// ---- 照合 ----

/// 入力の UTF-16 版（Str2 のセル）。Latin1 は広げ、直前の 1 件を覚えておく
fn wide(vm: &mut Vm, s: Value) -> Value {
    let f = vm.flatten(s);
    if vm.heap.kind(f) == crate::heap::Kind::Str2 {
        return f;
    }
    let c = cache(vm);
    if vm.array_get(c, C_INPUT) == f {
        return vm.array_get(c, C_WIDE);
    }
    let n = vm.str_len(f);
    let w = vm.alloc_str2(n);
    unsafe {
        let src = vm.heap.ptr(f.off() + 12) as *const u8;
        let dst = vm.heap.ptr(w.off() + 12) as *mut u16;
        for i in 0..n {
            *dst.add(i) = *src.add(i) as u16;
        }
    }
    let c = cache(vm);
    vm.array_set(c, C_INPUT, f);
    vm.array_set(c, C_WIDE, w);
    w
}

// Vm::stop が立つと、途中でやめてスクリプトを打ち切る
fn exec_raw(vm: &mut Vm, id: usize, w: Value, start: usize, caps: &mut [Option<(usize, usize)>]) -> R<bool> {
    let len = vm.str_len(w);
    let input = vm.heap.u16s(w.off() + 12, len);
    let re = vm.regexps[id].as_ref().unwrap();
    let found = re.exec_until(input, start, caps, &mut vm.regexp_scratch, vm.stop.as_deref());
    found.ok_or_else(|| vm.abort())
}

/// RegExpBuiltinExec の照合の部分（lastIndex を仕様どおりに読み書きする）
fn regexp_match(vm: &mut Vm, rx: Value, s: Value) -> R<Option<Caps>> {
    let id = rx_id(vm, rx);
    let flags = rx_flags(vm, rx);
    let sticky_or_global = flags.global || flags.sticky;
    let li = get_last_index(vm, rx)?;
    let len = vm.str_len(s);
    let start = if sticky_or_global { li } else { 0.0 };
    if start > len as f64 {
        if sticky_or_global {
            set_last_index(vm, rx, 0)?;
        }
        return Ok(None);
    }
    let w = wide(vm, s);
    let n = vm.regexps[id].as_ref().unwrap().capture_count();
    let mut caps: Caps = alloc::vec![None; n];
    if exec_raw(vm, id, w, start as usize, &mut caps)? {
        super::regexp_legacy::record(vm, rx, s, &caps);
        if sticky_or_global {
            let e = caps[0].unwrap().1;
            set_last_index(vm, rx, e)?;
        }
        Ok(Some(caps))
    } else {
        if sticky_or_global {
            set_last_index(vm, rx, 0)?;
        }
        Ok(None)
    }
}

/// groups オブジェクト（名前つきの捕獲がなければ undefined）。vals[i] は捕獲 i の値
fn make_groups(vm: &mut Vm, names: &[(Vec<u16>, usize)], vals: &[Value]) -> Value {
    if names.is_empty() {
        return Value::UNDEFINED;
    }
    let g = vm.new_plain_with(Value::NULL, names.len().min(64) as u32);
    for (i, (name, _)) in names.iter().enumerate() {
        // 同名のグループが複数あるときは最初の名前の位置に、捕獲されたグループの値を入れる
        if names[..i].iter().any(|(n, _)| n == name) {
            continue;
        }
        let v = names
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, idx)| vals[*idx])
            .find(|v| !v.is_undefined())
            .unwrap_or(Value::UNDEFINED);
        let ns = vm.new_str16(name);
        let k = vm.str_key(ns);
        vm.put(g, k, v, DEFAULT);
    }
    g
}

fn group_names(vm: &Vm, id: usize) -> Vec<(Vec<u16>, usize)> {
    vm.regexps[id].as_ref().unwrap().group_names().to_vec()
}

fn make_result(vm: &mut Vm, rx: Value, s: Value, caps: &Caps) -> Value {
    let id = rx_id(vm, rx);
    let flags = rx_flags(vm, rx);
    let arr = vm.new_array(0);
    let mut vals: Vec<Value> = Vec::with_capacity(caps.len());
    for &c in caps.iter() {
        let v = caps_value(vm, s, c);
        vm.array_push(arr, v);
        vals.push(v);
    }
    let (ik, ink, gk) = (vm.atoms.index, vm.atoms.input, vm.atoms.groups);
    vm.put(arr, ik, Value::smi(caps[0].unwrap().0 as i32), DEFAULT);
    vm.put(arr, ink, s, DEFAULT);
    let names = group_names(vm, id);
    let groups = make_groups(vm, &names, &vals);
    vm.put(arr, gk, groups, DEFAULT);
    if flags.has_indices {
        let ind = vm.new_array(0);
        let mut ivals: Vec<Value> = Vec::with_capacity(caps.len());
        for &c in caps.iter() {
            let v = match c {
                Some((a, b)) => {
                    let pair = [Value::smi(a as i32), Value::smi(b as i32)];
                    vm.array_from(&pair)
                }
                None => Value::UNDEFINED,
            };
            vm.array_push(ind, v);
            ivals.push(v);
        }
        let ig = make_groups(vm, &names, &ivals);
        vm.put(ind, gk, ig, DEFAULT);
        let dk = vm.atoms.indices;
        vm.put(arr, dk, ind, DEFAULT);
    }
    arr
}

fn builtin_exec(vm: &mut Vm, rx: Value, s: Value) -> R<Value> {
    match regexp_match(vm, rx, s)? {
        Some(caps) => Ok(make_result(vm, rx, s, &caps)),
        None => Ok(Value::NULL),
    }
}

/// RegExpExec（exec プロパティを見る）
fn regexp_exec(vm: &mut Vm, rx: Value, s: Value) -> R<Value> {
    let key = vm.array_get(cache(vm), C_EXEC_KEY);
    let exec = vm.get(rx, key, rx)?;
    if vm.is_callable(exec) {
        if is_native(vm, exec, self::exec) && is_rx(vm, rx) {
            return builtin_exec(vm, rx, s);
        }
        let r = vm.call(exec, rx, &[s])?;
        if !vm.heap_is_object(r) && r != Value::NULL {
            return Err(vm.type_error("object null is not a function"));
        }
        return Ok(r);
    }
    if !is_rx(vm, rx) {
        let d = vm.describe(rx);
        return Err(vm.type_error(&alloc::format!("Method RegExp.prototype.exec called on incompatible receiver {}", d)));
    }
    builtin_exec(vm, rx, s)
}

fn exec(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !is_rx(vm, this) {
        let d = vm.describe(this);
        return Err(vm.type_error(&alloc::format!("Method RegExp.prototype.exec called on incompatible receiver {}", d)));
    }
    let s = vm.to_string(arg(args, 0))?;
    builtin_exec(vm, this, s)
}

fn test(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "test")?;
    let s = vm.to_string(arg(args, 0))?;
    if pristine(vm, rx) {
        return Ok(Value::bool(regexp_match(vm, rx, s)?.is_some()));
    }
    let r = regexp_exec(vm, rx, s)?;
    Ok(Value::bool(r != Value::NULL))
}

// ---- toString・source・flags ----

fn escape_source(src: &[u16]) -> Vec<u16> {
    if src.is_empty() {
        return "(?:)".encode_utf16().collect();
    }
    let mut out = Vec::with_capacity(src.len());
    let mut in_class = false;
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        match c {
            0x5c => {
                out.push(c);
                if i + 1 < src.len() {
                    i += 1;
                    match src[i] {
                        0x0a => out.extend("n".encode_utf16()),
                        0x0d => out.extend("r".encode_utf16()),
                        0x2028 => out.extend("u2028".encode_utf16()),
                        0x2029 => out.extend("u2029".encode_utf16()),
                        x => out.push(x),
                    }
                }
            }
            0x5b => {
                in_class = true;
                out.push(c);
            }
            0x5d => {
                in_class = false;
                out.push(c);
            }
            0x2f if !in_class => out.extend("\\/".encode_utf16()),
            0x0a => out.extend("\\n".encode_utf16()),
            0x0d => out.extend("\\r".encode_utf16()),
            0x2028 => out.extend("\\u2028".encode_utf16()),
            0x2029 => out.extend("\\u2029".encode_utf16()),
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

fn flag_get(vm: &mut Vm, this: Value, name: &str, f: fn(&::regexp::Flags) -> bool) -> R<Value> {
    if is_rx(vm, this) {
        let fl = rx_flags(vm, this);
        return Ok(Value::bool(f(&fl)));
    }
    if this == vm.intr.regexp_proto {
        return Ok(Value::UNDEFINED);
    }
    Err(vm.type_error(&alloc::format!("RegExp.prototype.{} getter called on non-RegExp object", name)))
}

macro_rules! flag_getter {
    ($fname:ident, $field:ident, $name:expr) => {
        fn $fname(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
            flag_get(vm, this, $name, |f| f.$field)
        }
    };
}
flag_getter!(get_dot_all, dot_all, "dotAll");
flag_getter!(get_global, global, "global");
flag_getter!(get_has_indices, has_indices, "hasIndices");
flag_getter!(get_ignore_case, ignore_case, "ignoreCase");
flag_getter!(get_multiline, multiline, "multiline");
flag_getter!(get_sticky, sticky, "sticky");
flag_getter!(get_unicode, unicode, "unicode");
flag_getter!(get_unicode_sets, unicode_sets, "unicodeSets");

fn get_source(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if is_rx(vm, this) {
        let src = vm.fixed(this, 1);
        let v = vm.chars(src).to_vec();
        let e = escape_source(&v);
        return Ok(vm.new_str16(&e));
    }
    if this == vm.intr.regexp_proto {
        return Ok(vm.new_str("(?:)"));
    }
    Err(vm.type_error("RegExp.prototype.source getter called on non-RegExp object"))
}

fn get_flags(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        let d = vm.describe(this);
        return Err(vm.type_error(&alloc::format!("RegExp.prototype.flags getter called on non-object {}", d)));
    }
    if pristine(vm, this) {
        return Ok(flags_string(vm, this));
    }
    let mut sb = Sb::new();
    for (name, ch) in [
        ("hasIndices", b'd'),
        ("global", b'g'),
        ("ignoreCase", b'i'),
        ("multiline", b'm'),
        ("dotAll", b's'),
        ("unicode", b'u'),
        ("unicodeSets", b'v'),
        ("sticky", b'y'),
    ] {
        let k = vm.key_from_str(name);
        let v = vm.get(this, k, this)?;
        if vm.to_boolean(v) {
            sb.push(ch as u16);
        }
    }
    Ok(sb.finish(vm))
}

fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "toString")?;
    let sk = vm.key_from_str("source");
    let src = vm.get(rx, sk, rx)?;
    let src = vm.to_string(src)?;
    let fk = vm.key_from_str("flags");
    let fl = vm.get(rx, fk, rx)?;
    let fl = vm.to_string(fl)?;
    let mut sb = Sb::new();
    sb.push(b'/' as u16);
    sb.push_value(vm, src);
    sb.push(b'/' as u16);
    sb.push_value(vm, fl);
    Ok(sb.finish(vm))
}

fn compile_m(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !is_rx(vm, this) {
        let d = vm.describe(this);
        return Err(vm.type_error(&alloc::format!("Method RegExp.prototype.compile called on incompatible receiver {}", d)));
    }
    if !is_legacy(vm, this) {
        return Err(vm.type_error("RegExp.prototype.compile cannot be used on this RegExp"));
    }
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let (p, f) = if is_rx(vm, pattern) {
        if flags != Value::UNDEFINED {
            return Err(vm.type_error("Invalid flags supplied to RegExp constructor"));
        }
        (vm.fixed(pattern, 1), flags_string(vm, pattern))
    } else {
        (pattern, flags)
    };
    let p = to_string_or_empty(vm, p)?;
    let f = to_string_or_empty(vm, f)?;
    let id = compile(vm, p, f)?;
    vm.set_fixed(this, 0, Value::smi(id as i32 | LEGACY_BIT));
    vm.set_fixed(this, 1, p);
    set_last_index(vm, this, 0)?;
    Ok(this)
}

fn species_constructor(vm: &mut Vm, o: Value, default: Value) -> R<Value> {
    let ck = vm.atoms.constructor;
    let c = vm.get(o, ck, o)?;
    if c == Value::UNDEFINED {
        return Ok(default);
    }
    if !vm.heap_is_object(c) {
        return Err(vm.type_error("The .constructor property is not an object"));
    }
    let sk = vm.atoms.sym_species;
    let s = vm.get(c, sk, c)?;
    if s.is_nullish() {
        return Ok(default);
    }
    if vm.is_constructor(s) {
        return Ok(s);
    }
    Err(vm.type_error("object.constructor[Symbol.species] is not a constructor"))
}

// ---- Symbol.match ----

fn rx_match(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "@@match")?;
    let s = vm.to_string(arg(args, 0))?;
    if pristine(vm, rx) {
        let flags = rx_flags(vm, rx);
        if !flags.global {
            return builtin_exec(vm, rx, s);
        }
        let unicode = flags.unicode || flags.unicode_sets;
        set_last_index(vm, rx, 0)?;
        let out = vm.new_array(0);
        let mut n = 0;
        while let Some(caps) = regexp_match(vm, rx, s)? {
            let (a, b) = caps[0].unwrap();
            let m = sub(vm, s, a, b);
            vm.array_push(out, m);
            n += 1;
            if a == b {
                let nx = advance(vm, s, b, unicode);
                set_last_index(vm, rx, nx)?;
            }
        }
        return Ok(if n == 0 { Value::NULL } else { out });
    }
    let fk = vm.key_from_str("flags");
    let flags = vm.get(rx, fk, rx)?;
    let flags = vm.to_string(flags)?;
    if !str_has(vm, flags, b'g') {
        return regexp_exec(vm, rx, s);
    }
    let unicode = str_has(vm, flags, b'u') || str_has(vm, flags, b'v');
    set_last_index(vm, rx, 0)?;
    let out = vm.new_array(0);
    let mut n = 0;
    loop {
        let r = regexp_exec(vm, rx, s)?;
        if r == Value::NULL {
            break;
        }
        let z = vm.get(r, Value::smi(0), r)?;
        let m = vm.to_string(z)?;
        vm.array_push(out, m);
        n += 1;
        if vm.str_len(m) == 0 {
            pass_empty(vm, rx, s, unicode)?;
        }
    }
    Ok(if n == 0 { Value::NULL } else { out })
}

// ---- Symbol.matchAll ----

fn rx_match_all(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "@@matchAll")?;
    let s = vm.to_string(arg(args, 0))?;
    let default = vm.intr.regexp_ctor;
    let c = species_constructor(vm, rx, default)?;
    let fk = vm.key_from_str("flags");
    let flags = vm.get(rx, fk, rx)?;
    let flags = vm.to_string(flags)?;
    let matcher = vm.construct(c, &[rx, flags], c)?;
    let li = get_last_index(vm, rx)?;
    let liv = vm.number(li);
    set_last_index_v(vm, matcher, liv)?;
    let mut bits = 0;
    if str_has(vm, flags, b'g') {
        bits |= 1;
    }
    if str_has(vm, flags, b'u') || str_has(vm, flags, b'v') {
        bits |= 2;
    }
    vm.roots.push(matcher);
    let proto = vm.intr.regexp_string_iterator_proto;
    let sh = vm.root_shape(ObjKind::Iterator, proto, 0);
    let it = vm.new_object(sh);
    vm.roots.pop();
    vm.set_fixed(it, 0, matcher);
    vm.set_fixed(it, 1, s);
    vm.set_fixed(it, 2, Value::smi(bits));
    Ok(it)
}

fn string_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this)
        || vm.obj_kind(this) != ObjKind::Iterator
        || vm.shape_proto(this) != vm.intr.regexp_string_iterator_proto
    {
        let d = vm.describe(this);
        return Err(vm.type_error(&alloc::format!(
            "Method RegExp String Iterator.prototype.next called on incompatible receiver {}",
            d
        )));
    }
    let bits = vm.fixed(this, 2).as_smi();
    if bits & 4 != 0 {
        return Ok(iter_result(vm, Value::UNDEFINED, true));
    }
    let (matcher, s) = (vm.fixed(this, 0), vm.fixed(this, 1));
    let r = regexp_exec(vm, matcher, s)?;
    if r == Value::NULL {
        vm.set_fixed(this, 2, Value::smi(bits | 4));
        return Ok(iter_result(vm, Value::UNDEFINED, true));
    }
    if bits & 1 == 0 {
        vm.set_fixed(this, 2, Value::smi(bits | 4));
        return Ok(iter_result(vm, r, false));
    }
    let z = vm.get(r, Value::smi(0), r)?;
    let m = vm.to_string(z)?;
    if vm.str_len(m) == 0 {
        pass_empty(vm, matcher, s, bits & 2 != 0)?;
    }
    Ok(iter_result(vm, r, false))
}

impl Vm {
    fn shape_proto(&self, o: Value) -> Value {
        shape::proto(&self.heap, self.shape_of(o))
    }
}

// ---- Symbol.search ----

fn rx_search(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "@@search")?;
    let s = vm.to_string(arg(args, 0))?;
    let lk = vm.atoms.last_index;
    let prev = vm.get(rx, lk, rx)?;
    if !vm.same_value(prev, Value::smi(0)) {
        set_last_index(vm, rx, 0)?;
    }
    let result = if pristine(vm, rx) {
        match regexp_match(vm, rx, s)? {
            Some(caps) => {
                let cur = vm.get(rx, lk, rx)?;
                if !vm.same_value(cur, prev) {
                    set_last_index_v(vm, rx, prev)?;
                }
                return Ok(Value::smi(caps[0].unwrap().0 as i32));
            }
            None => Value::NULL,
        }
    } else {
        regexp_exec(vm, rx, s)?
    };
    let cur = vm.get(rx, lk, rx)?;
    if !vm.same_value(cur, prev) {
        vm.put_value(rx, lk, prev, true)?;
    }
    if result == Value::NULL {
        return Ok(Value::smi(-1));
    }
    let ik = vm.atoms.index;
    vm.get(result, ik, result)
}

// ---- Symbol.replace ----

fn rx_replace(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "@@replace")?;
    let s = vm.to_string(arg(args, 0))?;
    let rv = arg(args, 1);
    let functional = vm.is_callable(rv);
    let rv = if functional { rv } else { vm.to_string(rv)? };
    if pristine(vm, rx) {
        return replace_fast(vm, rx, s, rv, functional);
    }
    replace_generic(vm, rx, s, rv, functional)
}

fn mk_named<'a, F: Fn(&[u16]) -> Option<Chars<'a>>>(f: F) -> F {
    f
}

fn as_dyn<'n, 'a, F: Fn(&[u16]) -> Option<Chars<'a>>>(f: &'n F) -> &'n (dyn Fn(&[u16]) -> Option<Chars<'a>> + 'n) {
    f
}

fn has_dollar(t: &[u16]) -> bool {
    t.contains(&(b'$' as u16))
}

fn replace_fast(vm: &mut Vm, rx: Value, s: Value, rv: Value, functional: bool) -> R<Value> {
    let id = rx_id(vm, rx);
    let flags = rx_flags(vm, rx);
    let global = flags.global;
    let unicode = flags.unicode || flags.unicode_sets;
    if global {
        set_last_index(vm, rx, 0)?;
    }
    let mut matches: Vec<Caps> = Vec::new();
    while let Some(caps) = regexp_match(vm, rx, s)? {
        let (a, b) = caps[0].unwrap();
        matches.push(caps);
        if !global {
            break;
        }
        if a == b {
            let nx = advance(vm, s, b, unicode);
            set_last_index(vm, rx, nx)?;
        }
    }
    if matches.is_empty() {
        return Ok(s);
    }
    let w = wide(vm, s);
    let len = vm.str_len(s);
    let names = group_names(vm, id);
    let tpl: Vec<u16> = if functional { Vec::new() } else { vm.chars(rv).to_vec() };
    let simple = !has_dollar(&tpl);
    let mut sb = Sb::with_capacity(len);
    let mut next = 0;
    for caps in matches.iter() {
        let (ms, me) = caps[0].unwrap();
        if ms < next {
            continue;
        }
        sb.push_u16s(&vm.heap.u16s(w.off() + 12, len)[next..ms]);
        if functional {
            let base = vm.roots.len();
            for &c in caps.iter() {
                let v = caps_value(vm, s, c);
                vm.roots.push(v);
            }
            vm.roots.push(Value::smi(ms as i32));
            vm.roots.push(s);
            if !names.is_empty() {
                let vals: Vec<Value> = vm.roots[base..base + caps.len()].to_vec();
                let g = make_groups(vm, &names, &vals);
                vm.roots.push(g);
            }
            let cargs: Vec<Value> = vm.roots[base..].to_vec();
            let r = vm.call(rv, Value::UNDEFINED, &cargs);
            vm.roots.truncate(base);
            let r = r?;
            let r = vm.to_string(r)?;
            sb.push_value(vm, r);
        } else if simple {
            sb.push_u16s(&tpl);
        } else {
            let sl = vm.heap.u16s(w.off() + 12, len);
            let capv: Vec<Option<Chars>> =
                caps[1..].iter().map(|c| c.map(|(a, b)| Chars::Utf16(&sl[a..b]))).collect();
            let named = mk_named(|name: &[u16]| {
                let i = names.iter().find(|(n, i)| n.as_slice() == name && caps[*i].is_some()).map(|e| e.1);
                i.and_then(|i| caps[i]).map(|(a, b)| Chars::Utf16(&sl[a..b]))
            });
            let nref = if names.is_empty() { None } else { Some(as_dyn(&named)) };
            substitute(&mut sb, &tpl, &Chars::Utf16(sl), ms, me, &capv, nref);
        }
        next = me;
        if sb.len() > super::string::MAX_LEN {
            return Err(vm.range_error("Invalid string length"));
        }
    }
    sb.push_u16s(&vm.heap.u16s(w.off() + 12, len)[next..]);
    Ok(sb.finish(vm))
}

/// テンプレートの $<name> の値を namedCaptures から引いておく
fn named_values(vm: &mut Vm, named: Value, tpl: &[u16]) -> R<Vec<(Vec<u16>, Vec<u16>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < tpl.len() {
        if tpl[i] == b'$' as u16 && tpl[i + 1] == b'<' as u16 {
            if let Some(j) = tpl[i + 2..].iter().position(|&c| c == b'>' as u16) {
                let name = tpl[i + 2..i + 2 + j].to_vec();
                let ns = vm.new_str16(&name);
                let k = vm.str_key(ns);
                let v = vm.get(named, k, named)?;
                let val = if v == Value::UNDEFINED { Vec::new() } else {
                    let sv = vm.to_string(v)?;
                    vm.chars(sv).to_vec()
                };
                out.push((name, val));
                i += 3 + j;
                continue;
            }
        }
        i += 1;
    }
    Ok(out)
}

fn replace_generic(vm: &mut Vm, rx: Value, s: Value, rv: Value, functional: bool) -> R<Value> {
    let fk = vm.key_from_str("flags");
    let flags = vm.get(rx, fk, rx)?;
    let flags = vm.to_string(flags)?;
    let global = str_has(vm, flags, b'g');
    let unicode = str_has(vm, flags, b'u') || str_has(vm, flags, b'v');
    if global {
        set_last_index(vm, rx, 0)?;
    }
    let base = vm.roots.len();
    let r = replace_generic_inner(vm, rx, s, rv, functional, global, unicode);
    vm.roots.truncate(base);
    r
}

fn replace_generic_inner(
    vm: &mut Vm,
    rx: Value,
    s: Value,
    rv: Value,
    functional: bool,
    global: bool,
    unicode: bool,
) -> R<Value> {
    let base = vm.roots.len();
    loop {
        let r = regexp_exec(vm, rx, s)?;
        if r == Value::NULL {
            break;
        }
        vm.roots.push(r);
        if !global {
            break;
        }
        let z = vm.get(r, Value::smi(0), r)?;
        let m = vm.to_string(z)?;
        if vm.str_len(m) == 0 {
            pass_empty(vm, rx, s, unicode)?;
        }
    }
    let results: Vec<Value> = vm.roots[base..].to_vec();
    let len = vm.str_len(s);
    let tpl: Vec<u16> = if functional { Vec::new() } else { vm.chars(rv).to_vec() };
    let mut sb = Sb::with_capacity(len);
    let mut next = 0;
    let lk = vm.atoms.length;
    for &r in results.iter() {
        let l = vm.get(r, lk, r)?;
        let n_caps = (vm.to_length(l)? as usize).saturating_sub(1);
        let z = vm.get(r, Value::smi(0), r)?;
        let matched = vm.to_string(z)?;
        vm.roots.push(matched);
        let mlen = vm.str_len(matched);
        let ik = vm.atoms.index;
        let pv = vm.get(r, ik, r)?;
        let position = vm.to_integer_or_infinity(pv)?.clamp(0.0, len as f64) as usize;
        let cbase = vm.roots.len();
        for n in 1..=n_caps {
            let k = vm.index_key(n as u32);
            let c = vm.get(r, k, r)?;
            let c = if c == Value::UNDEFINED { c } else { vm.to_string(c)? };
            vm.roots.push(c);
        }
        let gk = vm.atoms.groups;
        let named = vm.get(r, gk, r)?;
        vm.roots.push(named);
        let caps: Vec<Value> = vm.roots[cbase..cbase + n_caps].to_vec();
        let replacement: Vec<u16> = if functional {
            let mut a: Vec<Value> = Vec::with_capacity(n_caps + 4);
            a.push(matched);
            a.extend_from_slice(&caps);
            a.push(Value::smi(position as i32));
            a.push(s);
            if named != Value::UNDEFINED {
                a.push(named);
            }
            let rr = vm.call(rv, Value::UNDEFINED, &a)?;
            let rs = vm.to_string(rr)?;
            vm.chars(rs).to_vec()
        } else {
            let named_obj = if named == Value::UNDEFINED { named } else { vm.to_object(named)? };
            let nv = if named_obj == Value::UNDEFINED { Vec::new() } else { named_values(vm, named_obj, &tpl)? };
            let capbufs: Vec<Option<Vec<u16>>> =
                caps.iter().map(|&c| if c == Value::UNDEFINED { None } else { Some(vm.chars(c).to_vec()) }).collect();
            let capv: Vec<Option<Chars>> = capbufs.iter().map(|c| c.as_ref().map(|v| Chars::Utf16(v))).collect();
            let named_fn = mk_named(|name: &[u16]| {
                nv.iter().find(|(n, _)| n.as_slice() == name).map(|(_, v)| Chars::Utf16(v))
            });
            let nref = if named_obj == Value::UNDEFINED { None } else { Some(as_dyn(&named_fn)) };
            let mut out = Sb::new();
            let mv = vm.chars(matched).to_vec();
            let mc = Chars::Utf16(&mv);
            let sc = vm.chars(s);
            let end = (position + mlen).min(len);
            let same = mc.len() == end - position.min(len) && (0..mc.len()).all(|i| mc.at(i) == sc.at(position + i));
            if same {
                substitute(&mut out, &tpl, &sc, position, end, &capv, nref);
            } else {
                // exec が返した matched が元の文字列と食い違うとき: matched を差し込んだ文字列で代用する
                let p = position.min(len);
                let mut v: Vec<u16> = (0..p).map(|i| sc.at(i)).collect();
                v.extend(mc.to_vec());
                v.extend((end..len).map(|i| sc.at(i)));
                substitute(&mut out, &tpl, &Chars::Utf16(&v), p, p + mlen, &capv, nref);
            }
            let sv = out.finish(vm);
            vm.chars(sv).to_vec()
        };
        vm.roots.truncate(cbase);
        if position >= next {
            {
                let sf = vm.flatten(s);
                let c = vm.flat_chars(sf);
                sb.push_chars(&c, next, position);
            }
            sb.push_u16s(&replacement);
            next = position + mlen;
        }
    }
    if next >= len {
        return Ok(sb.finish(vm));
    }
    let sf = vm.flatten(s);
    let c = vm.flat_chars(sf);
    sb.push_chars(&c, next, len);
    Ok(sb.finish(vm))
}

// ---- Symbol.split ----

fn rx_split(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let rx = this_obj(vm, this, "@@split")?;
    let s = vm.to_string(arg(args, 0))?;
    let limit = arg(args, 1);
    let default = vm.intr.regexp_ctor;
    let c = species_constructor(vm, rx, default)?;
    if c == default && pristine(vm, rx) {
        return split_fast(vm, rx, s, limit);
    }
    let fk = vm.key_from_str("flags");
    let flags = vm.get(rx, fk, rx)?;
    let flags = vm.to_string(flags)?;
    let unicode = str_has(vm, flags, b'u') || str_has(vm, flags, b'v');
    let new_flags = if str_has(vm, flags, b'y') {
        flags
    } else {
        let y = vm.new_str("y");
        vm.concat(flags, y)
    };
    let splitter = vm.construct(c, &[rx, new_flags], c)?;
    let out = vm.new_array(0);
    let lim = if limit == Value::UNDEFINED { u32::MAX } else { vm.to_uint32(limit)? };
    if lim == 0 {
        return Ok(out);
    }
    let size = vm.str_len(s);
    if size == 0 {
        let z = regexp_exec(vm, splitter, s)?;
        if z == Value::NULL {
            vm.array_push(out, s);
        }
        return Ok(out);
    }
    let (mut p, mut q) = (0usize, 0usize);
    let mut count = 0u32;
    while q < size {
        set_last_index(vm, splitter, q)?;
        let z = regexp_exec(vm, splitter, s)?;
        if z == Value::NULL {
            q = advance(vm, s, q, unicode);
            continue;
        }
        let e = (get_last_index(vm, splitter)? as usize).min(size);
        if e == p {
            q = advance(vm, s, q, unicode);
            continue;
        }
        let piece = sub(vm, s, p, q);
        vm.array_push(out, piece);
        count += 1;
        if count == lim {
            return Ok(out);
        }
        p = e;
        let lk = vm.atoms.length;
        let l = vm.get(z, lk, z)?;
        let n_caps = (vm.to_length(l)? as usize).saturating_sub(1);
        for i in 1..=n_caps {
            let k = vm.index_key(i as u32);
            let v = vm.get(z, k, z)?;
            vm.array_push(out, v);
            count += 1;
            if count == lim {
                return Ok(out);
            }
        }
        q = p;
    }
    let piece = sub(vm, s, p, size);
    vm.array_push(out, piece);
    Ok(out)
}

fn split_fast(vm: &mut Vm, rx: Value, s: Value, limit: Value) -> R<Value> {
    let flags = rx_flags(vm, rx);
    let unicode = flags.unicode || flags.unicode_sets;
    let id = if flags.sticky {
        let mut f = flags;
        f.sticky = false;
        let fs = vm.new_str(&f.to_string());
        let src = vm.fixed(rx, 1);
        compile(vm, src, fs)?
    } else {
        rx_id(vm, rx)
    };
    // 分割用の正規表現を決めてから limit を変換する（変換中の compile の影響を受けない）
    let lim = if limit == Value::UNDEFINED { u32::MAX } else { vm.to_uint32(limit)? };
    let out = vm.new_array(0);
    if lim == 0 {
        return Ok(out);
    }
    let size = vm.str_len(s);
    let w = wide(vm, s);
    let ncap = vm.regexps[id].as_ref().unwrap().capture_count();
    let mut caps: Caps = alloc::vec![None; ncap];
    if size == 0 {
        // 空の文字列: 一致すれば []、しなければ [S]
        let sticky_id_ok = exec_raw(vm, id, w, 0, &mut caps)? && caps[0].map(|c| c.0) == Some(0);
        if !sticky_id_ok {
            vm.array_push(out, s);
        }
        return Ok(out);
    }
    let (mut p, mut q) = (0usize, 0usize);
    let mut count = 0u32;
    while q < size {
        for c in caps.iter_mut() {
            *c = None;
        }
        if !exec_raw(vm, id, w, q, &mut caps)? {
            break;
        }
        let (ms, me) = caps[0].unwrap();
        if ms >= size {
            break;
        }
        let e = me.min(size);
        if e == p {
            q = advance(vm, s, ms, unicode);
            continue;
        }
        let piece = sub(vm, s, p, ms);
        vm.array_push(out, piece);
        count += 1;
        if count == lim {
            return Ok(out);
        }
        p = e;
        for i in 1..ncap {
            let v = caps_value(vm, s, caps[i]);
            vm.array_push(out, v);
            count += 1;
            if count == lim {
                return Ok(out);
            }
        }
        q = p;
    }
    let piece = sub(vm, s, p, size);
    vm.array_push(out, piece);
    Ok(out)
}

#[allow(dead_code)]
fn _keep(vm: &mut Vm) {
    let _ = native(vm, "", 0, exec);
    let _ = get_method;
}
