//! ArrayBuffer・TypedArray・DataView
//!
//! バイト列はヒープの Bytes セル（[h][len][u8...]）。ArrayBuffer は [bytes][detached]、
//! TypedArray は [buffer][offset(バイト)][length(要素数)][type]、DataView は [buffer][offset][length]。
//! 型ごとのコンストラクタとプロトタイプの表は intr.typed_table。

use super::array::{JoinSeparator, callback, get_at, idx, len_of, merge_sort, push_chars, push_smi, rel, sort_values};
use super::{accessor_key, arg, closure, constant, ctor, data, method, method_sym};
use crate::convert::f64_to_int32;
use crate::heap::{Kind, header};
use crate::shared::{SharedBlock, WaitOutcome};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering as AtomicOrdering};
use crate::object::{Desc, R};
use crate::shape::{self, CONFIGURABLE, ENUMERABLE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::format;
use alloc::vec::Vec;
use core::cmp::Ordering;

const NT: usize = 12;
const NAMES: [&str; NT] = [
    "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array",
    "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array", "Float16Array",
];
const SIZES: [usize; NT] = [1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8, 2];
const T_UINT8: u8 = 1;
const T_CLAMPED: u8 = 2;
const T_INT32: u8 = 5;
const T_UINT32: u8 = 6;
const T_F32: u8 = 7;
const T_F64: u8 = 8;
const T_BIG64: u8 = 9;
const T_BIGU64: u8 = 10;
const T_F16: u8 = 11;

#[inline]
fn is_big(t: u8) -> bool {
    t == T_BIG64 || t == T_BIGU64
}

/// 半精度の値を f64 にする
pub fn f16_to_f64(h: u16) -> f64 {
    let e = ((h >> 10) & 31) as i32;
    let m = (h & 0x3ff) as f64;
    let v = match e {
        0 => libm::ldexp(m, -24),
        31 => {
            if m == 0.0 {
                f64::INFINITY
            } else {
                f64::NAN
            }
        }
        _ => libm::ldexp(1024.0 + m, e - 25),
    };
    if h & 0x8000 != 0 { -v } else { v }
}

/// f64 を半精度へ（最近接偶数丸め。f32 を経由しない）
pub fn f64_to_f16(x: f64) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 48) & 0x8000) as u16;
    let e = ((b >> 52) & 0x7ff) as i32;
    let m = b & ((1u64 << 52) - 1);
    if e == 0x7ff {
        return sign | 0x7c00 | if m != 0 { 0x200 } else { 0 };
    }
    if e == 0 {
        return sign;
    }
    let exp = e - 1023;
    if exp > 15 {
        return sign | 0x7c00;
    }
    if exp >= -14 {
        let mut q = (m >> 42) as u32;
        let rem = m & ((1u64 << 42) - 1);
        let mut he = (exp + 15) as u32;
        let half = 1u64 << 41;
        if rem > half || (rem == half && q & 1 == 1) {
            q += 1;
            if q == 1024 {
                q = 0;
                he += 1;
            }
        }
        if he >= 31 {
            return sign | 0x7c00;
        }
        return sign | ((he << 10) | q) as u16;
    }
    if exp < -25 {
        return sign;
    }
    let full = m | (1u64 << 52);
    let shift = (28 - exp) as u32;
    let mut q = full >> shift;
    let rem = full & ((1u64 << shift) - 1);
    let half = 1u64 << (shift - 1);
    if rem > half || (rem == half && q & 1 == 1) {
        q += 1;
    }
    sign | q as u16
}

// 表の位置
const TB_PROTO: u32 = 0;
const TB_CTOR: u32 = NT as u32;
const TB_ARRAYBUFFER: u32 = 2 * NT as u32;
const TB_TYPEDARRAY: u32 = TB_ARRAYBUFFER + 1;
const TB_DATAVIEW: u32 = TB_ARRAYBUFFER + 2;
const TB_SAB: u32 = TB_ARRAYBUFFER + 3;
const TB_SABP: u32 = TB_ARRAYBUFFER + 4;
const TB_WAITERS: u32 = TB_ARRAYBUFFER + 5;
const TB_SIZE: usize = TB_ARRAYBUFFER as usize + 6;

fn table(vm: &mut Vm) -> Value {
    vm.intr.typed_table
}
fn tb(vm: &mut Vm, i: u32) -> Value {
    let t = table(vm);
    vm.array_get(t, i)
}

// ---- バイトの読み書き ----

/// アドレスで指すバイト列（ヒープの中でも共有メモリでも）
#[inline]
pub fn mem(p: usize, n: usize) -> &'static [u8] {
    if n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(p as *const u8, n) } }
}

#[inline]
#[allow(clippy::mut_from_ref)]
pub fn mem_mut(p: usize, n: usize) -> &'static mut [u8] {
    if n == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(p as *mut u8, n) } }
}

const B_SHARED: u32 = 1;

/// バッファのデータの先頭アドレス
#[inline]
fn buf_base(vm: &Vm, buf: Value) -> usize {
    let b = vm.fixed(buf, 0);
    if vm.heap.flags(b) & B_SHARED != 0 {
        unsafe { (vm.heap.ptr(b.off() + 8) as *const usize).read() }
    } else {
        vm.heap.ptr(b.off() + 8) as usize
    }
}

fn rb<const N: usize>(p: usize) -> [u8; N] {
    let mut a = [0u8; N];
    a.copy_from_slice(mem(p, N));
    a
}

fn decode(t: u8, b: &[u8]) -> f64 {
    match t {
        0 => b[0] as i8 as f64,
        1 | 2 => b[0] as f64,
        3 => i16::from_le_bytes([b[0], b[1]]) as f64,
        4 => u16::from_le_bytes([b[0], b[1]]) as f64,
        5 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        6 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        7 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        T_F16 => f16_to_f64(u16::from_le_bytes([b[0], b[1]])),
        _ => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
    }
}

fn clamp8(n: f64) -> u8 {
    if n.is_nan() || n <= 0.0 {
        0
    } else if n >= 255.0 {
        255
    } else {
        let f = libm::floor(n);
        let d = n - f;
        let r = if d < 0.5 {
            f
        } else if d > 0.5 {
            f + 1.0
        } else if (f as u32) % 2 == 0 {
            f
        } else {
            f + 1.0
        };
        r as u8
    }
}

/// 数を型のバイト列（リトルエンディアン）にする
fn encode(t: u8, n: f64) -> [u8; 8] {
    let mut o = [0u8; 8];
    match t {
        0 | 1 => o[0] = f64_to_int32(n) as u8,
        2 => o[0] = clamp8(n),
        3 | 4 => o[..2].copy_from_slice(&(f64_to_int32(n) as u16).to_le_bytes()),
        5 | 6 => o[..4].copy_from_slice(&f64_to_int32(n).to_le_bytes()),
        7 => o[..4].copy_from_slice(&(n as f32).to_le_bytes()),
        T_F16 => o[..2].copy_from_slice(&f64_to_f16(n).to_le_bytes()),
        _ => o = n.to_le_bytes(),
    }
    o
}

fn encode_i32(t: u8, x: i32) -> [u8; 8] {
    let mut o = [0u8; 8];
    match t {
        0 | 1 => o[0] = x as u8,
        2 => o[0] = x.clamp(0, 255) as u8,
        3 | 4 => o[..2].copy_from_slice(&(x as u16).to_le_bytes()),
        5 | 6 => o[..4].copy_from_slice(&x.to_le_bytes()),
        7 => o[..4].copy_from_slice(&(x as f32).to_le_bytes()),
        T_F16 => o[..2].copy_from_slice(&f64_to_f16(x as f64).to_le_bytes()),
        _ => o = (x as f64).to_le_bytes(),
    }
    o
}

// ---- BigInt（中身は bigint.rs の関数で読み書きする） ----

fn big_to_u64(vm: &Vm, v: Value) -> u64 {
    super::bigint::to_u64_wrapping(vm, v)
}
fn big_from_u64(vm: &mut Vm, x: u64) -> Value {
    super::bigint::from_u64(vm, x)
}
fn is_bigint(vm: &Vm, v: Value) -> bool {
    v.is_ref() && vm.heap.kind(v) == Kind::BigInt
}

fn to_bigint(vm: &mut Vm, v: Value) -> R<Value> {
    let p = vm.to_primitive(v, crate::convert::Hint::Number)?;
    if is_bigint(vm, p) {
        return Ok(p);
    }
    if p == Value::TRUE || p == Value::FALSE {
        return Ok(super::bigint::from_i64(vm, (p == Value::TRUE) as i64));
    }
    if vm.is_string(p) {
        return match super::bigint::from_string(vm, p) {
            Some(b) => Ok(b),
            None => {
                let s = vm.to_rust(p);
                Err(vm.syntax_error(&format!("Cannot convert {} to a BigInt", s)))
            }
        };
    }
    let d = if vm.is_symbol(p) { "Symbol()".into() } else { vm.to_rust_string(p)? };
    Err(vm.type_error(&format!("Cannot convert {} to a BigInt", d)))
}

// ---- 構造 ----

#[derive(Clone, Copy)]
pub struct View {
    pub data: usize,
    pub len: usize,
    pub t: u8,
}

#[inline]
fn is_ta(vm: &Vm, v: Value) -> bool {
    vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::TypedArray
}

/// ArrayBuffer の欄: [bytes][detached(TRUE)/shared(NULL)][maxByteLength か undefined][byteLength][immutable]
/// TypedArray・DataView の長さが -1 なら、バッファの長さに追従する
const B_MAX: u32 = 2;
const B_LEN: u32 = 3;
const B_IMM: u32 = 4;

#[inline]
fn is_detached(vm: &Vm, buf: Value) -> bool {
    vm.fixed(buf, 1) == Value::TRUE
}

#[inline]
fn is_fixed_len(vm: &Vm, buf: Value) -> bool {
    vm.fixed(buf, B_MAX) == Value::UNDEFINED
}

#[inline]
fn is_immutable(vm: &Vm, buf: Value) -> bool {
    vm.fixed(buf, B_IMM) == Value::TRUE
}

/// (データの位置, 要素数)。範囲外・デタッチなら None
#[inline]
fn span(vm: &Vm, o: Value, size: usize) -> Option<(usize, usize)> {
    let buf = vm.fixed(o, 0);
    if is_detached(vm, buf) {
        return None;
    }
    let off = vm.fixed(o, 1).as_smi() as usize;
    let lf = vm.fixed(o, 2).as_smi();
    let data = buf_base(vm, buf) + off;
    if lf >= 0 && is_fixed_len(vm, buf) {
        return Some((data, lf as usize));
    }
    let bl = vm.fixed(buf, B_LEN).as_smi() as usize;
    if lf < 0 {
        if off > bl {
            return None;
        }
        return Some((data, (bl - off) / size));
    }
    if off + lf as usize * size > bl {
        return None;
    }
    Some((data, lf as usize))
}

#[inline]
fn view_opt(vm: &Vm, o: Value) -> Option<View> {
    let t = vm.fixed(o, 3).as_smi() as u8;
    let (data, len) = span(vm, o, SIZES[t as usize])?;
    Some(View { data, len, t })
}

#[inline]
fn view(vm: &Vm, o: Value) -> View {
    match view_opt(vm, o) {
        Some(v) => v,
        None => View { data: 0, len: 0, t: vm.fixed(o, 3).as_smi() as u8 },
    }
}

/// バッファの現在のバイト数（デタッチなら 0）
pub fn buf_len(vm: &Vm, buf: Value) -> usize {
    if is_detached(vm, buf) { 0 } else { vm.fixed(buf, B_LEN).as_smi() as usize }
}

fn alloc_bytes(vm: &mut Vm, len: usize) -> R<Value> {
    let size = 8 + len;
    if len > (1usize << 30) || size > vm.heap.limit().saturating_sub(vm.heap.used()) {
        vm.gc();
        if len > (1usize << 30) || size > vm.heap.limit().saturating_sub(vm.heap.used()) {
            return Err(vm.range_error("Array buffer allocation failed"));
        }
    }
    let b = vm.alloc(size, header(Kind::Bytes, 0));
    vm.heap.w32(b.off() + 4, len as u32);
    Ok(b)
}

/// max が Some なら伸縮できる（確保は今の長さだけで、伸ばすときに取り直す）
fn new_buffer_max(vm: &mut Vm, proto: Value, len: usize, max: Option<usize>) -> R<Value> {
    let bytes = alloc_bytes(vm, len)?;
    new_buffer_from(vm, proto, bytes, len, max)
}

/// 確保済みの bytes（長さ len 以上、len より後ろは 0）をそのまま持つバッファ
fn new_buffer_from(vm: &mut Vm, proto: Value, bytes: Value, len: usize, max: Option<usize>) -> R<Value> {
    vm.roots.push(bytes);
    let s = vm.root_shape(ObjKind::ArrayBuffer, proto, 0);
    let o = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(o, 0, bytes);
    vm.set_fixed(o, 1, Value::FALSE);
    vm.set_fixed(o, B_MAX, max.map_or(Value::UNDEFINED, |m| Value::smi(m as i32)));
    vm.set_fixed(o, B_LEN, Value::smi(len as i32));
    vm.set_fixed(o, B_IMM, Value::FALSE);
    Ok(o)
}

fn new_buffer(vm: &mut Vm, proto: Value, len: usize) -> R<Value> {
    new_buffer_max(vm, proto, len, None)
}

/// SharedArrayBuffer は ArrayBuffer と同じ形で、デタッチの欄が null
fn new_shared_max(vm: &mut Vm, proto: Value, len: usize, max: Option<usize>) -> R<Value> {
    let cap = max.unwrap_or(len);
    if cap > (1usize << 30) {
        return Err(vm.range_error("Array buffer allocation failed"));
    }
    let block = Arc::new(SharedBlock::new(cap));
    shared_with_block(vm, proto, block, len, max)
}

/// データを block に持つ SharedArrayBuffer。セルは [h][len][アドレス]
fn shared_with_block(vm: &mut Vm, proto: Value, block: Arc<SharedBlock>, len: usize, max: Option<usize>) -> R<Value> {
    let bytes = vm.alloc(16, header(Kind::Bytes, B_SHARED));
    vm.heap.w32(bytes.off() + 4, block.cap() as u32);
    unsafe { (vm.heap.ptr(bytes.off() + 8) as *mut usize).write(block.addr()) };
    vm.shared_blocks.push((bytes, block));
    vm.roots.push(bytes);
    let s = vm.root_shape(ObjKind::ArrayBuffer, proto, 0);
    let o = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(o, 0, bytes);
    vm.set_fixed(o, 1, Value::NULL);
    vm.set_fixed(o, B_MAX, max.map_or(Value::UNDEFINED, |m| Value::smi(m as i32)));
    vm.set_fixed(o, B_LEN, Value::smi(len as i32));
    vm.set_fixed(o, B_IMM, Value::FALSE);
    Ok(o)
}

/// SharedArrayBuffer のデータ・長さ・最大長（別の Vm に渡すため）
pub fn shared_info(vm: &Vm, buf: Value) -> Option<(Arc<SharedBlock>, usize, Option<usize>)> {
    if !vm.heap_is_object(buf) || vm.obj_kind(buf) != ObjKind::ArrayBuffer || !is_shared(vm, buf) {
        return None;
    }
    let cell = vm.fixed(buf, 0);
    let block = vm.shared_blocks.iter().find(|(c, _)| *c == cell)?.1.clone();
    let max = if is_fixed_len(vm, buf) { None } else { Some(vm.fixed(buf, B_MAX).as_smi() as usize) };
    Some((block, vm.fixed(buf, B_LEN).as_smi() as usize, max))
}

/// 別の Vm の SharedArrayBuffer と同じデータを指す SharedArrayBuffer
pub fn new_shared_from(vm: &mut Vm, block: Arc<SharedBlock>, len: usize, max: Option<usize>) -> R<Value> {
    let p = tb(vm, TB_SABP);
    shared_with_block(vm, p, block, len, max)
}

fn new_shared(vm: &mut Vm, proto: Value, len: usize) -> R<Value> {
    new_shared_max(vm, proto, len, None)
}

fn is_shared(vm: &Vm, b: Value) -> bool {
    vm.fixed(b, 1) == Value::NULL
}

fn make_ta(vm: &mut Vm, proto: Value, t: u8, buf: Value, offset: usize, len: usize) -> Value {
    vm.roots.push(buf);
    let s = vm.root_shape(ObjKind::TypedArray, proto, 0);
    let o = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(o, 0, buf);
    vm.set_fixed(o, 1, Value::smi(offset as i32));
    vm.set_fixed(o, 2, Value::smi(if len == usize::MAX { -1 } else { len as i32 }));
    vm.set_fixed(o, 3, Value::smi(t as i32));
    o
}

fn alloc_ta(vm: &mut Vm, proto: Value, t: u8, n: usize) -> R<Value> {
    let bytes = n.checked_mul(SIZES[t as usize]).filter(|&b| b < (1 << 30));
    let Some(bytes) = bytes else {
        return Err(vm.range_error(&format!("Invalid typed array length: {}", n)));
    };
    let ap = vm.intr.arraybuffer_proto;
    let buf = new_buffer(vm, ap, bytes)?;
    Ok(make_ta(vm, proto, t, buf, 0, n))
}

// ---- 要素 ----

fn get_value(vm: &mut Vm, v: View, i: usize) -> Value {
    let size = SIZES[v.t as usize];
    value_from_bytes(vm, v.t, mem(v.data + i * size, size))
}

fn value_from_bytes(vm: &mut Vm, t: u8, b: &[u8]) -> Value {
    match t {
        0..=4 => Value::smi(decode(t, b) as i32),
        T_BIG64 => {
            let x = i64::from_le_bytes(b[..8].try_into().unwrap());
            super::bigint::from_i64(vm, x)
        }
        T_BIGU64 => {
            let x = u64::from_le_bytes(b[..8].try_into().unwrap());
            big_from_u64(vm, x)
        }
        _ => {
            let n = decode(t, b);
            vm.number(n)
        }
    }
}

#[inline]
fn load(_vm: &Vm, v: View, i: usize) -> f64 {
    let p = v.data + (i * SIZES[v.t as usize]);
    decode(v.t, mem(p, SIZES[v.t as usize].min(8)))
}

#[inline]
fn put_bytes(_vm: &mut Vm, v: View, i: usize, b: &[u8; 8]) {
    let n = SIZES[v.t as usize];
    let p = v.data + (i * n);
    mem_mut(p, n).copy_from_slice(&b[..n]);
}

/// 値を型の数に直す（呼び出しで例外がありうる）。BigInt の型は u64 のビット
enum Num {
    F(f64),
    I(i32),
    B(u64),
}

fn convert(vm: &mut Vm, t: u8, v: Value) -> R<Num> {
    if is_big(t) {
        let b = to_bigint(vm, v)?;
        return Ok(Num::B(big_to_u64(vm, b)));
    }
    if v.is_smi() {
        return Ok(Num::I(v.as_smi()));
    }
    Ok(Num::F(vm.to_number(v)?))
}

fn write_num(vm: &mut Vm, v: View, i: usize, n: &Num) {
    let b = match *n {
        Num::F(f) => encode(v.t, f),
        Num::I(x) => encode_i32(v.t, x),
        Num::B(x) => x.to_le_bytes(),
    };
    put_bytes(vm, v, i, &b);
}

/// 添字の値を読む。範囲外は None
pub fn is_bigint_array(vm: &Vm, o: Value) -> bool {
    is_big(vm.fixed(o, 3).as_smi() as u8)
}

pub fn get_index(vm: &mut Vm, o: Value, i: u32) -> Option<Value> {
    let v = view(vm, o);
    let i = i as usize;
    if i >= v.len {
        return None;
    }
    // よく使う型は、要素を直接読む
    macro_rules! read {
        ($t:ty) => {
            unsafe { ((v.data + i * size_of::<$t>()) as *const $t).read_unaligned() }
        };
    }
    Some(match v.t {
        0 => Value::smi(read!(i8) as i32),
        1 | 2 => Value::smi(read!(u8) as i32),
        3 => Value::smi(read!(i16) as i32),
        4 => Value::smi(read!(u16) as i32),
        5 => vm.number(read!(i32) as f64),
        7 => vm.number(read!(f32) as f64),
        T_F64 => vm.number(read!(f64)),
        _ => get_value(vm, v, i),
    })
}

/// 添字に書く（値は先に変換する。範囲外は黙って捨てる）
pub fn set_index(vm: &mut Vm, o: Value, i: u32, val: Value) -> R<bool> {
    if is_immutable(vm, vm.fixed(o, 0)) {
        return Ok(false);
    }
    let t = vm.fixed(o, 3).as_smi() as u8;
    let n = convert(vm, t, val)?;
    let v = view(vm, o);
    if (i as usize) < v.len {
        write_num(vm, v, i as usize, &n);
    }
    Ok(true)
}

pub fn get_own(vm: &mut Vm, o: Value, k: Value) -> Option<Desc> {
    if k.is_smi() && k.as_smi() >= 0 {
        let v = get_index(vm, o, k.as_smi() as u32)?;
        let attrs = if is_immutable(vm, vm.fixed(o, 0)) { ENUMERABLE } else { WRITABLE | ENUMERABLE | CONFIGURABLE };
        return Some(Desc::data(v, attrs));
    }
    None
}

/// [[Set]]（添字の形のキー）。通常の OrdinarySet に続けるなら None
pub fn set_exotic(vm: &mut Vm, o: Value, k: Value, v: Value, same: bool) -> R<Option<bool>> {
    if is_immutable(vm, vm.fixed(o, 0)) {
        return Ok(Some(false));
    }
    if same {
        return set(vm, o, k, v).map(Some);
    }
    let valid = k.is_smi() && k.as_smi() >= 0 && (k.as_smi() as usize) < view(vm, o).len;
    Ok(if valid { None } else { Some(true) })
}

pub fn set(vm: &mut Vm, o: Value, k: Value, v: Value) -> R<bool> {
    if k.is_smi() && k.as_smi() >= 0 {
        return set_index(vm, o, k.as_smi() as u32, v);
    }
    // 添字でない数のキー: 変換だけして捨てる
    let t = vm.fixed(o, 3).as_smi() as u8;
    convert(vm, t, v)?;
    Ok(true)
}

pub fn define(vm: &mut Vm, o: Value, k: Value, d: Desc) -> R<bool> {
    if !k.is_smi() || k.as_smi() < 0 || k.as_smi() as usize >= view(vm, o).len {
        return Ok(false);
    }
    if is_immutable(vm, vm.fixed(o, 0)) {
        // 読み取り専用で、今の値と同じ指定だけ通る
        if d.configurable == Some(true) || d.enumerable == Some(false) || d.is_accessor() || d.writable == Some(true) {
            return Ok(false);
        }
        if let Some(v) = d.value {
            let cur = get_index(vm, o, k.as_smi() as u32).unwrap_or(Value::UNDEFINED);
            return Ok(vm.same_value(v, cur));
        }
        return Ok(true);
    }
    if d.configurable == Some(false) || d.enumerable == Some(false) || d.is_accessor() || d.writable == Some(false) {
        return Ok(false);
    }
    if let Some(v) = d.value {
        set_index(vm, o, k.as_smi() as u32, v)?;
    }
    Ok(true)
}

/// ArrayBuffer・TypedArray・DataView の中身（ヒープの位置とバイト数）。範囲外・デタッチは長さ 0
pub fn bytes_loc(vm: &Vm, v: Value) -> Option<(u32, usize)> {
    let (p, n) = bytes_ptr(vm, v)?;
    if n == 0 {
        return Some((0, 0));
    }
    let base = vm.heap.ptr(0) as usize;
    // 共有メモリはヒープの外にあるので位置では表せない
    (p >= base && p - base <= u32::MAX as usize).then(|| ((p - base) as u32, n))
}

/// ArrayBuffer・TypedArray・DataView の中身（アドレスとバイト数）。範囲外・デタッチは長さ 0
pub fn bytes_ptr(vm: &Vm, v: Value) -> Option<(usize, usize)> {
    if !vm.heap_is_object(v) {
        return None;
    }
    match vm.obj_kind(v) {
        ObjKind::ArrayBuffer => {
            let n = buf_len(vm, v);
            Some((if n == 0 { 0 } else { buf_base(vm, v) }, n))
        }
        ObjKind::TypedArray => {
            let t = vm.fixed(v, 3).as_smi() as usize;
            Some(span(vm, v, SIZES[t]).map_or((0, 0), |(d, n)| (d, n * SIZES[t])))
        }
        ObjKind::DataView => Some(span(vm, v, 1).unwrap_or((0, 0))),
        _ => None,
    }
}

/// IsArrayBufferViewOutOfBounds（TypedArray・DataView。デタッチも範囲外）。ほかの値は false
pub fn is_view_out_of_bounds(vm: &Vm, v: Value) -> bool {
    if !vm.heap_is_object(v) {
        return false;
    }
    match vm.obj_kind(v) {
        ObjKind::TypedArray => span(vm, v, SIZES[vm.fixed(v, 3).as_smi() as usize]).is_none(),
        ObjKind::DataView => span(vm, v, 1).is_none(),
        _ => false,
    }
}

/// 範囲外・デタッチなら None
pub fn length_checked(vm: &Vm, o: Value) -> Option<u32> {
    view_opt(vm, o).map(|v| v.len as u32)
}

/// 凍結できない TypedArray（要素がある、または伸縮できるバッファの上にある）。イミュータブルなら要素は元から読み取り専用
pub fn cannot_freeze(vm: &Vm, o: Value) -> bool {
    let buf = vm.fixed(o, 0);
    if is_immutable(vm, buf) {
        return false;
    }
    !is_fixed_len(vm, buf) || view(vm, o).len > 0
}

pub fn length(vm: &mut Vm, o: Value) -> u32 {
    view(vm, o).len as u32
}

// ---- 初期化 ----

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let tag = vm.atoms.sym_to_string_tag;
    let sp = vm.atoms.sym_species;

    let tap = vm.new_plain_with(op, 0);
    vm.intr.typedarray_proto = tap;
    vm.mark_prototype(tap);
    let tbl = vm.alloc_array(TB_SIZE);
    for i in 0..TB_SIZE as u32 {
        vm.array_set(tbl, i, Value::UNDEFINED);
    }
    vm.intr.typed_table = tbl;

    // ArrayBuffer
    let abp = vm.new_plain_with(op, 0);
    vm.intr.arraybuffer_proto = abp;
    vm.mark_prototype(abp);
    let abc = ctor(vm, "ArrayBuffer", 1, arraybuffer_ctor, abp);
    vm.array_set(tbl, TB_ARRAYBUFFER, abc);
    method(vm, abc, "isView", 1, is_view);
    accessor_key(vm, abc, sp, "get [Symbol.species]", Some(species_getter), None);
    getter(vm, abp, "byteLength", "get byteLength", ab_byte_length);
    getter(vm, abp, "maxByteLength", "get maxByteLength", ab_max_byte_length);
    getter(vm, abp, "resizable", "get resizable", ab_resizable);
    getter(vm, abp, "detached", "get detached", ab_detached);
    getter(vm, abp, "immutable", "get immutable", ab_immutable);
    method(vm, abp, "resize", 1, ab_resize);
    method(vm, abp, "slice", 2, ab_slice);
    method(vm, abp, "sliceToImmutable", 2, ab_slice_immutable);
    method(vm, abp, "transfer", 0, ab_transfer);
    method(vm, abp, "transferToFixedLength", 0, ab_transfer_fixed);
    method(vm, abp, "transferToImmutable", 0, ab_transfer_immutable);
    let n = vm.new_str("ArrayBuffer");
    vm.put(abp, tag, n, CONFIGURABLE);

    // SharedArrayBuffer（スレッドはないので、中身は ArrayBuffer と同じ）
    let sbp = vm.new_plain_with(op, 0);
    vm.mark_prototype(sbp);
    vm.array_set(tbl, TB_SABP, sbp);
    let sbc = ctor(vm, "SharedArrayBuffer", 1, sab_ctor, sbp);
    vm.array_set(tbl, TB_SAB, sbc);
    accessor_key(vm, sbc, sp, "get [Symbol.species]", Some(species_getter), None);
    getter(vm, sbp, "byteLength", "get byteLength", sab_byte_length);
    getter(vm, sbp, "maxByteLength", "get maxByteLength", sab_max_byte_length);
    getter(vm, sbp, "growable", "get growable", sab_growable);
    method(vm, sbp, "grow", 1, sab_grow);
    method(vm, sbp, "slice", 2, sab_slice);
    let n = vm.new_str("SharedArrayBuffer");
    vm.put(sbp, tag, n, CONFIGURABLE);

    init_atomics(vm);

    // DataView
    let dvp = vm.new_plain_with(op, 0);
    vm.intr.dataview_proto = dvp;
    vm.mark_prototype(dvp);
    let dvc = ctor(vm, "DataView", 1, dataview_ctor, dvp);
    vm.array_set(tbl, TB_DATAVIEW, dvc);
    getter(vm, dvp, "buffer", "get buffer", dv_buffer);
    getter(vm, dvp, "byteLength", "get byteLength", dv_byte_length);
    getter(vm, dvp, "byteOffset", "get byteOffset", dv_byte_offset);
    let n = vm.new_str("DataView");
    vm.put(dvp, tag, n, CONFIGURABLE);
    const DV: [(&str, &str, u8); 11] = [
        ("getInt8", "setInt8", 0),
        ("getUint8", "setUint8", 1),
        ("getInt16", "setInt16", 3),
        ("getUint16", "setUint16", 4),
        ("getInt32", "setInt32", 5),
        ("getUint32", "setUint32", 6),
        ("getFloat16", "setFloat16", 11),
        ("getFloat32", "setFloat32", 7),
        ("getFloat64", "setFloat64", 8),
        ("getBigInt64", "setBigInt64", 9),
        ("getBigUint64", "setBigUint64", 10),
    ];
    for (g, s, t) in DV {
        let f = closure(vm, g, 1, dv_get, Value::smi(t as i32));
        vm.put_str(dvp, g, f, WRITABLE | CONFIGURABLE);
        let f = closure(vm, s, 2, dv_set, Value::smi(t as i32));
        vm.put_str(dvp, s, f, WRITABLE | CONFIGURABLE);
    }

    // %TypedArray%
    let tac = ctor(vm, "TypedArray", 0, abstract_ctor, tap);
    let g = vm.global;
    let k = vm.intern_str("TypedArray");
    let _ = vm.delete(g, k);
    vm.array_set(tbl, TB_TYPEDARRAY, tac);
    method(vm, tac, "from", 1, ta_from);
    method(vm, tac, "of", 0, ta_of);
    accessor_key(vm, tac, sp, "get [Symbol.species]", Some(species_getter), None);
    getter(vm, tap, "buffer", "get buffer", ta_buffer);
    getter(vm, tap, "byteLength", "get byteLength", ta_byte_length);
    getter(vm, tap, "byteOffset", "get byteOffset", ta_byte_offset);
    getter(vm, tap, "length", "get length", ta_length);
    accessor_key(vm, tap, tag, "get [Symbol.toStringTag]", Some(ta_tag), None);
    method(vm, tap, "at", 1, ta_at);
    method(vm, tap, "copyWithin", 2, ta_copy_within);
    method(vm, tap, "entries", 0, ta_entries);
    method(vm, tap, "every", 1, ta_every);
    method(vm, tap, "fill", 1, ta_fill);
    method(vm, tap, "filter", 1, ta_filter);
    method(vm, tap, "find", 1, ta_find);
    method(vm, tap, "findIndex", 1, ta_find_index);
    method(vm, tap, "findLast", 1, ta_find_last);
    method(vm, tap, "findLastIndex", 1, ta_find_last_index);
    method(vm, tap, "forEach", 1, ta_for_each);
    method(vm, tap, "includes", 1, ta_includes);
    method(vm, tap, "indexOf", 1, ta_index_of);
    method(vm, tap, "join", 1, ta_join);
    method(vm, tap, "keys", 0, ta_keys);
    method(vm, tap, "lastIndexOf", 1, ta_last_index_of);
    method(vm, tap, "map", 1, ta_map);
    method(vm, tap, "reduce", 1, ta_reduce);
    method(vm, tap, "reduceRight", 1, ta_reduce_right);
    method(vm, tap, "reverse", 0, ta_reverse);
    method(vm, tap, "set", 1, ta_set);
    method(vm, tap, "slice", 2, ta_slice);
    method(vm, tap, "some", 1, ta_some);
    method(vm, tap, "sort", 1, ta_sort);
    method(vm, tap, "subarray", 2, ta_subarray);
    method(vm, tap, "toLocaleString", 0, ta_to_locale_string);
    method(vm, tap, "toReversed", 0, ta_to_reversed);
    method(vm, tap, "toSorted", 1, ta_to_sorted);
    method(vm, tap, "with", 2, ta_with);
    let values = method(vm, tap, "values", 0, ta_values);
    let ik = vm.atoms.sym_iterator;
    vm.put(tap, ik, values, WRITABLE | CONFIGURABLE);
    let ap = vm.intr.array_proto;
    let tsk = vm.atoms.to_string;
    if let Ok(f) = vm.get(ap, tsk, ap) {
        vm.put(tap, tsk, f, WRITABLE | CONFIGURABLE);
    }

    // 型ごと
    for t in 0..NT as u32 {
        let p = vm.new_plain_with(tap, 0);
        vm.mark_prototype(p);
        vm.array_set(tbl, TB_PROTO + t, p);
        let c = ctor(vm, NAMES[t as usize], 3, ta_ctor, p);
        vm.set_fixed(c, 1, Value::smi(t as i32));
        vm.array_set(tbl, TB_CTOR + t, c);
        let _ = vm.set_prototype_of(c, tac);
        let b = Value::smi(SIZES[t as usize] as i32);
        constant(vm, c, "BYTES_PER_ELEMENT", b);
        constant(vm, p, "BYTES_PER_ELEMENT", b);
    }
}

fn getter(vm: &mut Vm, o: Value, key: &str, name: &'static str, f: crate::vm::NativeFn) {
    let k = vm.intern_str(key);
    accessor_key(vm, o, k, name, Some(f), None);
}

fn species_getter(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

fn abstract_ctor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("Abstract class TypedArray not directly constructable"))
}

// ---- ArrayBuffer ----

fn this_buffer(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::ArrayBuffer && !is_shared(vm, this) {
        return Ok(this);
    }
    let d = vm.describe(this);
    Err(vm.type_error(&format!("Method ArrayBuffer.prototype.{} called on incompatible receiver {}", what, d)))
}

fn this_shared(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::ArrayBuffer && is_shared(vm, this) {
        return Ok(this);
    }
    let d = vm.describe(this);
    Err(vm.type_error(&format!("Method SharedArrayBuffer.prototype.{} called on incompatible receiver {}", what, d)))
}

/// GetArrayBufferMaxByteLengthOption
fn max_option(vm: &mut Vm, options: Value) -> R<Option<usize>> {
    if !vm.heap_is_object(options) {
        return Ok(None);
    }
    let k = vm.intern_str("maxByteLength");
    let m = vm.get(options, k, options)?;
    if m == Value::UNDEFINED {
        return Ok(None);
    }
    Ok(Some(vm.to_index(m)?))
}

fn buffer_ctor_common(vm: &mut Vm, args: &[Value], shared: bool) -> R<Value> {
    let len = vm.to_index(arg(args, 0))?;
    let max = max_option(vm, arg(args, 1))?;
    if let Some(m) = max {
        if len > m {
            return Err(vm.range_error("Invalid array buffer max length"));
        }
    }
    let nt = vm.native_new_target;
    let proto = if shared {
        vm.proto_from_ctor(nt, |vm| vm.array_get(vm.intr.typed_table, TB_SABP))?
    } else {
        vm.proto_from_ctor(nt, |vm| vm.intr.arraybuffer_proto)?
    };
    if let Some(m) = max {
        // 確保は伸ばすときなので、ヒープに載りうる大きさまでを上限にする
        if m > (1usize << 30).min(vm.heap.limit()) {
            return Err(vm.range_error("Array buffer allocation failed"));
        }
    }
    if len > (1usize << 30) {
        return Err(vm.range_error("Array buffer allocation failed"));
    }
    if shared { new_shared_max(vm, proto, len, max) } else { new_buffer_max(vm, proto, len, max) }
}

fn sab_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor SharedArrayBuffer requires 'new'"));
    }
    buffer_ctor_common(vm, args, true)
}

fn sab_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_shared(vm, this, "byteLength")?;
    Ok(Value::smi(buf_len(vm, b) as i32))
}
fn sab_max_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_shared(vm, this, "maxByteLength")?;
    let m = vm.fixed(b, B_MAX);
    Ok(if m == Value::UNDEFINED { Value::smi(buf_len(vm, b) as i32) } else { m })
}
fn sab_growable(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_shared(vm, this, "growable")?;
    Ok(Value::bool(!is_fixed_len(vm, b)))
}
fn sab_grow(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let b = this_shared(vm, this, "grow")?;
    if is_fixed_len(vm, b) {
        return Err(vm.type_error("Method SharedArrayBuffer.prototype.grow called on a non-growable SharedArrayBuffer"));
    }
    let n = vm.to_index(arg(args, 0))?;
    if n > vm.fixed(b, B_MAX).as_smi() as usize || n < buf_len(vm, b) {
        return Err(vm.range_error("Invalid array buffer length"));
    }
    set_buf_len(vm, b, n)?;
    Ok(Value::UNDEFINED)
}
fn sab_slice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let b = this_shared(vm, this, "slice")?;
    slice_buffer(vm, b, args, true)
}

fn arraybuffer_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor ArrayBuffer requires 'new'"));
    }
    buffer_ctor_common(vm, args, false)
}

fn is_view(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = arg(args, 0);
    Ok(Value::bool(vm.heap_is_object(a) && matches!(vm.obj_kind(a), ObjKind::TypedArray | ObjKind::DataView)))
}

fn ab_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "byteLength")?;
    Ok(Value::smi(buf_len(vm, b) as i32))
}
fn ab_max_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "maxByteLength")?;
    if is_detached(vm, b) {
        return Ok(Value::smi(0));
    }
    let m = vm.fixed(b, B_MAX);
    Ok(if m == Value::UNDEFINED { Value::smi(buf_len(vm, b) as i32) } else { m })
}
fn ab_resizable(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "resizable")?;
    Ok(Value::bool(!is_fixed_len(vm, b)))
}
fn ab_detached(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "detached")?;
    Ok(Value::bool(is_detached(vm, b)))
}
fn ab_immutable(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "immutable")?;
    Ok(Value::bool(is_immutable(vm, b)))
}

fn ab_resize(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "resize")?;
    if is_fixed_len(vm, b) || is_immutable(vm, b) {
        return Err(vm.type_error("Method ArrayBuffer.prototype.resize called on incompatible receiver"));
    }
    let n = vm.to_index(arg(args, 0))?;
    if is_detached(vm, b) {
        return Err(vm.type_error("Cannot perform ArrayBuffer.prototype.resize on a detached ArrayBuffer"));
    }
    if n > vm.fixed(b, B_MAX).as_smi() as usize {
        return Err(vm.range_error("ArrayBuffer.prototype.resize: Invalid length parameter"));
    }
    set_buf_len(vm, b, n)?;
    Ok(Value::UNDEFINED)
}

/// bytes の確保サイズ
fn bytes_cap(vm: &Vm, bytes: Value) -> usize {
    vm.heap.r32(bytes.off() + 4) as usize
}

/// 長さを変える。足りなければ倍々で取り直し、大きく余れば取り直して縮める。外れた部分は 0 にしておく
/// （SharedArrayBuffer は縮まない。古い bytes は参照が残る間だけ生きる）
fn set_buf_len(vm: &mut Vm, b: Value, n: usize) -> R<()> {
    let cur = vm.fixed(b, B_LEN).as_smi() as usize;
    let bytes = vm.fixed(b, 0);
    let cap = bytes_cap(vm, bytes);
    if n > cap {
        let max = vm.fixed(b, B_MAX).as_smi() as usize;
        vm.roots.push(b);
        let nb = alloc_bytes(vm, (cap * 2).clamp(n, max.max(n))).or_else(|_| alloc_bytes(vm, n));
        vm.roots.pop();
        let nb = nb?;
        let (src, dst) = (vm.fixed(b, 0).off() + 8, nb.off() + 8);
        unsafe { core::ptr::copy_nonoverlapping(vm.heap.ptr(src), vm.heap.ptr(dst), cur) };
        vm.set_fixed(b, 0, nb);
    } else if n < cur {
        mem_mut(buf_base(vm, b) + n, cur - n).fill(0);
        if n * 4 < cap && !is_shared(vm, b) {
            vm.roots.push(b);
            let nb = alloc_bytes(vm, n);
            vm.roots.pop();
            if let Ok(nb) = nb {
                let (src, dst) = (vm.fixed(b, 0).off() + 8, nb.off() + 8);
                unsafe { core::ptr::copy_nonoverlapping(vm.heap.ptr(src), vm.heap.ptr(dst), n) };
                vm.set_fixed(b, 0, nb);
            }
        }
    }
    vm.set_fixed(b, B_LEN, Value::smi(n as i32));
    Ok(())
}

/// デタッチ。確保した bytes は手放す
pub fn detach(vm: &mut Vm, b: Value) {
    vm.set_fixed(b, 0, Value::NULL);
    vm.set_fixed(b, 1, Value::TRUE);
    vm.set_fixed(b, B_LEN, Value::smi(0));
}

/// ArrayBufferCopyAndDetach。mode: 0 伸縮性を保つ、1 固定長、2 イミュータブル
fn copy_and_detach(vm: &mut Vm, this: Value, new_len: Value, mode: u8, what: &str) -> R<Value> {
    let b = this_buffer(vm, this, what)?;
    let nl = if new_len == Value::UNDEFINED { None } else { Some(vm.to_index(new_len)?) };
    if is_immutable(vm, b) {
        return Err(vm.type_error("Cannot detach an immutable ArrayBuffer"));
    }
    if is_detached(vm, b) {
        return Err(vm.type_error(&format!("Cannot perform ArrayBuffer.prototype.{} on a detached ArrayBuffer", what)));
    }
    let cur = buf_len(vm, b);
    let n = nl.unwrap_or(cur);
    let max = if mode == 0 && !is_fixed_len(vm, b) { Some(vm.fixed(b, B_MAX).as_smi() as usize) } else { None };
    if let Some(m) = max {
        if n > m {
            return Err(vm.range_error("Invalid array buffer length"));
        }
    }
    if n > (1usize << 30) {
        return Err(vm.range_error("Array buffer allocation failed"));
    }
    let ap = vm.intr.arraybuffer_proto;
    let bytes = vm.fixed(b, 0);
    let cap = bytes_cap(vm, bytes);
    let nb = if n <= cap && n * 4 >= cap {
        // 確保をそのまま移す。縮めるなら外れた部分を 0 にする
        if n < cur {
            vm.heap.bytes_mut(bytes.off() + 8 + n as u32, cur - n).fill(0);
        }
        new_buffer_from(vm, ap, bytes, n, max)?
    } else {
        let nb = new_buffer_max(vm, ap, n, max)?;
        let c = cur.min(n);
        if c > 0 {
            let src = vm.fixed(b, 0).off() + 8;
            let dst = vm.fixed(nb, 0).off() + 8;
            unsafe { core::ptr::copy_nonoverlapping(vm.heap.ptr(src), vm.heap.ptr(dst), c) };
        }
        nb
    };
    if mode == 2 {
        vm.set_fixed(nb, B_IMM, Value::TRUE);
    }
    detach(vm, b);
    Ok(nb)
}

fn ab_transfer(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    copy_and_detach(vm, this, arg(args, 0), 0, "transfer")
}
fn ab_transfer_fixed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    copy_and_detach(vm, this, arg(args, 0), 1, "transferToFixedLength")
}
fn ab_transfer_immutable(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    copy_and_detach(vm, this, arg(args, 0), 2, "transferToImmutable")
}

fn ab_slice_immutable(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "sliceToImmutable")?;
    if is_detached(vm, b) {
        return Err(vm.type_error("Cannot perform ArrayBuffer.prototype.sliceToImmutable on a detached ArrayBuffer"));
    }
    let len = buf_len(vm, b) as u64;
    let first = rel(vm, arg(args, 0), len, 0)?;
    let fin = rel(vm, arg(args, 1), len, len)?;
    if is_detached(vm, b) {
        return Err(vm.type_error("Cannot perform ArrayBuffer.prototype.sliceToImmutable on a detached ArrayBuffer"));
    }
    let n = fin.saturating_sub(first) as usize;
    if (buf_len(vm, b) as u64) < fin.max(first) {
        return Err(vm.range_error("Invalid array buffer length"));
    }
    let ap = vm.intr.arraybuffer_proto;
    let nb = new_buffer(vm, ap, n)?;
    if n > 0 {
        let src = buf_base(vm, b) + first as usize;
        let dst = buf_base(vm, nb);
        unsafe { core::ptr::copy_nonoverlapping((src) as *mut u8, (dst) as *mut u8, n) };
    }
    vm.set_fixed(nb, B_IMM, Value::TRUE);
    Ok(nb)
}

/// SpeciesConstructor
pub fn species_constructor(vm: &mut Vm, o: Value, default: Value) -> R<Value> {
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

fn ab_slice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let b = this_buffer(vm, this, "slice")?;
    slice_buffer(vm, b, args, false)
}

fn slice_buffer(vm: &mut Vm, b: Value, args: &[Value], shared: bool) -> R<Value> {
    if is_detached(vm, b) {
        return Err(vm.type_error("Cannot perform ArrayBuffer.prototype.slice on a detached ArrayBuffer"));
    }
    let len = buf_len(vm, b) as u64;
    let first = rel(vm, arg(args, 0), len, 0)?;
    let fin = rel(vm, arg(args, 1), len, len)?;
    let n = fin.saturating_sub(first) as usize;
    let default = tb(vm, if shared { TB_SAB } else { TB_ARRAYBUFFER });
    let c = species_constructor(vm, b, default)?;
    let nb = if c == default {
        if shared {
            let sp = tb(vm, TB_SABP);
            new_shared(vm, sp, n)?
        } else {
            let ap = vm.intr.arraybuffer_proto;
            new_buffer(vm, ap, n)?
        }
    } else {
        let lv = idx(vm, n as u64);
        let r = vm.construct(c, &[lv], c)?;
        if !vm.heap_is_object(r) || vm.obj_kind(r) != ObjKind::ArrayBuffer || is_shared(vm, r) != shared {
            return Err(vm.type_error("Method ArrayBuffer.prototype.slice called on incompatible receiver"));
        }
        if is_detached(vm, r) {
            return Err(vm.type_error("Species constructor returned a detached ArrayBuffer"));
        }
        if is_immutable(vm, r) {
            return Err(vm.type_error("Species constructor returned an immutable ArrayBuffer"));
        }
        if r == b {
            return Err(vm.type_error("ArrayBuffer subclass returned this from species constructor"));
        }
        if buf_len(vm, r) < n {
            return Err(vm.type_error("Species constructor returned a too small ArrayBuffer"));
        }
        r
    };
    if is_detached(vm, b) {
        return Err(vm.type_error("Cannot perform ArrayBuffer.prototype.slice on a detached ArrayBuffer"));
    }
    let cur = buf_len(vm, b) as u64;
    if first < cur {
        let cnt = (n as u64).min(cur - first) as usize;
        if cnt > 0 {
            let src = buf_base(vm, b) + first as usize;
            let dst = buf_base(vm, nb);
            unsafe { core::ptr::copy((src) as *mut u8, (dst) as *mut u8, cnt) };
        }
    }
    Ok(nb)
}

// ---- DataView ----

fn dataview_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor DataView requires 'new'"));
    }
    let buf = arg(args, 0);
    if !vm.heap_is_object(buf) || vm.obj_kind(buf) != ObjKind::ArrayBuffer {
        return Err(vm.type_error("First argument to DataView constructor must be an ArrayBuffer"));
    }
    let off = vm.to_index(arg(args, 1))?;
    if is_detached(vm, buf) {
        return Err(vm.type_error("Cannot perform DataView on a detached ArrayBuffer"));
    }
    let blen = buf_len(vm, buf);
    if off > blen {
        return Err(vm.range_error(&format!("Start offset {} is outside the bounds of the buffer", off)));
    }
    let l = arg(args, 2);
    let len = if l == Value::UNDEFINED {
        if is_fixed_len(vm, buf) { Some(blen - off) } else { None }
    } else {
        let n = vm.to_index(l)?;
        if off as u64 + n as u64 > blen as u64 {
            return Err(vm.range_error(&format!("Invalid DataView length {}", n)));
        }
        Some(n)
    };
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.dataview_proto)?;
    if is_detached(vm, buf) {
        return Err(vm.type_error("Cannot perform DataView on a detached ArrayBuffer"));
    }
    let blen = buf_len(vm, buf);
    if off > blen || len.is_some_and(|n| off as u64 + n as u64 > blen as u64) {
        return Err(vm.range_error("Invalid DataView length"));
    }
    vm.roots.push(buf);
    let s = vm.root_shape(ObjKind::DataView, proto, 0);
    let o = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(o, 0, buf);
    vm.set_fixed(o, 1, Value::smi(off as i32));
    vm.set_fixed(o, 2, Value::smi(len.map_or(-1, |n| n as i32)));
    vm.set_fixed(o, 3, Value::smi(0));
    Ok(o)
}

fn this_dv(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::DataView {
        return Ok(this);
    }
    let d = vm.describe(this);
    Err(vm.type_error(&format!("Method DataView.prototype.{} called on incompatible receiver {}", what, d)))
}

fn dv_buffer(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_dv(vm, this, "buffer")?;
    Ok(vm.fixed(d, 0))
}
fn dv_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_dv(vm, this, "byteLength")?;
    Ok(Value::smi(span(vm, d, 1).map_or(0, |(_, n)| n as i32)))
}
fn dv_byte_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_dv(vm, this, "byteOffset")?;
    Ok(if span(vm, d, 1).is_some() { vm.fixed(d, 1) } else { Value::smi(0) })
}

/// DataView の (データの位置) を返す。範囲外は RangeError、デタッチ・範囲外のビューは TypeError
fn dv_pos(vm: &mut Vm, d: Value, n: usize, size: usize) -> R<usize> {
    let Some((data, len)) = span(vm, d, 1) else {
        return Err(vm.type_error("Cannot perform DataView operation on a detached or out-of-bounds DataView"));
    };
    if n as u64 + size as u64 > len as u64 {
        return Err(vm.range_error("Offset is outside the bounds of the DataView"));
    }
    Ok(data + n)
}

fn dv_get(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = data(vm).as_smi() as u8;
    let d = this_dv(vm, this, "get")?;
    let size = SIZES[t as usize];
    let n = vm.to_index(arg(args, 0))?;
    let little = vm.to_boolean(arg(args, 1));
    let p = dv_pos(vm, d, n, size)?;
    let mut b = [0u8; 8];
    b[..size].copy_from_slice(mem(p, size));
    if !little {
        b[..size].reverse();
    }
    Ok(match t {
        0..=4 => Value::smi(decode(t, &b) as i32),
        T_BIG64 => super::bigint::from_i64(vm, i64::from_le_bytes(b)),
        T_BIGU64 => big_from_u64(vm, u64::from_le_bytes(b)),
        _ => {
            let n = decode(t, &b);
            vm.number(n)
        }
    })
}

fn dv_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = data(vm).as_smi() as u8;
    let d = this_dv(vm, this, "set")?;
    if is_immutable(vm, vm.fixed(d, 0)) {
        return Err(vm.type_error("Cannot write to an immutable ArrayBuffer"));
    }
    let size = SIZES[t as usize];
    // 位置の検査より先に位置と値を変換する
    let n = vm.to_index(arg(args, 0))?;
    let num = convert(vm, t, arg(args, 1))?;
    let little = vm.to_boolean(arg(args, 2));
    let p = dv_pos(vm, d, n, size)?;
    let mut b = match num {
        Num::F(f) => encode(t, f),
        Num::I(x) => encode_i32(t, x),
        Num::B(x) => x.to_le_bytes(),
    };
    if !little {
        b[..size].reverse();
    }
    mem_mut(p, size).copy_from_slice(&b[..size]);
    Ok(Value::UNDEFINED)
}

// ---- TypedArray の生成 ----

fn ta_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let callee = vm.native_callee;
    let t = vm.fixed(callee, 1).as_smi() as u8;
    if this != Value::HOLE {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", NAMES[t as usize])));
    }
    let nt = vm.native_new_target;
    let a0 = arg(args, 0);
    // 数の引数は ToIndex を先にする（プロトタイプの取得より前）
    let n = if vm.heap_is_object(a0) { 0 } else { vm.to_index(a0)? };
    let mut proto = tb(vm, TB_PROTO + t as u32);
    if vm.heap_is_object(nt) && nt != callee {
        let pk = vm.atoms.prototype;
        let p = vm.get(nt, pk, nt)?;
        if vm.heap_is_object(p) {
            proto = p;
        } else if vm.multi_realm {
            let realm = vm.function_realm(nt)?;
            proto = vm.with_realm(realm, |vm| tb(vm, TB_PROTO + t as u32));
        }
    }
    if !vm.heap_is_object(a0) {
        if n > (1 << 30) {
            return Err(vm.range_error(&format!("Invalid typed array length: {}", n)));
        }
        return alloc_ta(vm, proto, t, n);
    }
    match vm.obj_kind(a0) {
        ObjKind::ArrayBuffer => from_buffer(vm, proto, t, a0, arg(args, 1), arg(args, 2)),
        ObjKind::TypedArray => {
            let Some(sv) = view_opt(vm, a0) else {
                return Err(vm.type_error("Cannot construct a typed array from a detached or out-of-bounds typed array"));
            };
            if is_big(sv.t) != is_big(t) {
                return Err(vm.type_error("Cannot mix BigInt and other types, use explicit conversions"));
            }
            let a = alloc_ta(vm, proto, t, sv.len)?;
            let dv = view(vm, a);
            copy_elems(vm, dv, view(vm, a0), sv.len);
            Ok(a)
        }
        _ => from_object(vm, proto, t, a0),
    }
}

fn from_buffer(vm: &mut Vm, proto: Value, t: u8, buf: Value, off: Value, len: Value) -> R<Value> {
    let size = SIZES[t as usize];
    let name = NAMES[t as usize];
    let o = vm.to_index(off)?;
    if o % size != 0 {
        return Err(vm.range_error(&format!("start offset of {} should be a multiple of {}", name, size)));
    }
    let new_len = if len == Value::UNDEFINED { None } else { Some(vm.to_index(len)?) };
    if is_detached(vm, buf) {
        return Err(vm.type_error("Cannot perform Construct on a detached ArrayBuffer"));
    }
    let blen = buf_len(vm, buf);
    let n = match new_len {
        None if !is_fixed_len(vm, buf) => {
            if o > blen {
                return Err(vm.range_error(&format!("Start offset {} is outside the bounds of the buffer", o)));
            }
            usize::MAX
        }
        None => {
            if blen % size != 0 {
                return Err(vm.range_error(&format!("byte length of {} should be a multiple of {}", name, size)));
            }
            if o > blen {
                return Err(vm.range_error(&format!("Start offset {} is outside the bounds of the buffer", o)));
            }
            (blen - o) / size
        }
        Some(l) => {
            if o as u64 + l as u64 * size as u64 > blen as u64 {
                return Err(vm.range_error(&format!("Invalid typed array length: {}", l)));
            }
            l
        }
    };
    Ok(make_ta(vm, proto, t, buf, o, n))
}

fn from_object(vm: &mut Vm, proto: Value, t: u8, src: Value) -> R<Value> {
    let ik = vm.atoms.sym_iterator;
    let using = vm.get_v(src, ik)?;
    let base = vm.roots.len();
    let mut list: Vec<Value> = Vec::new();
    if !using.is_nullish() {
        if !vm.is_callable(using) {
            let d = vm.describe(using);
            return Err(vm.type_error(&format!("{} is not a function", d)));
        }
        list = super::iterator::iterable_to_list_with(vm, src, using)?;
        for &v in list.iter() {
            vm.roots.push(v);
        }
    } else {
        let n = len_of(vm, src)?;
        if n > (1 << 30) {
            return Err(vm.range_error(&format!("Invalid typed array length: {}", n)));
        }
        for k in 0..n {
            match get_at(vm, src, k) {
                Ok(v) => {
                    vm.roots.push(v);
                    list.push(v);
                }
                Err(e) => {
                    vm.roots.truncate(base);
                    return Err(e);
                }
            }
        }
    }
    let r = (|| {
        let a = alloc_ta(vm, proto, t, list.len())?;
        vm.roots.push(a);
        for (i, &v) in list.iter().enumerate() {
            let n = convert(vm, t, v)?;
            let w = view(vm, a);
            write_num(vm, w, i, &n);
        }
        Ok(a)
    })();
    vm.roots.truncate(base);
    r
}

/// 要素を n 個コピー（型が違えば変換。BigInt どうしは 64 ビットそのまま）
fn copy_elems(vm: &mut Vm, dst: View, src: View, n: usize) {
    if n == 0 {
        return;
    }
    if dst.t == src.t || (is_big(dst.t) && is_big(src.t)) || (dst.t == T_UINT8 && src.t == T_CLAMPED) || (dst.t == T_CLAMPED && src.t == T_UINT8) {
        unsafe { core::ptr::copy((src.data) as *mut u8, (dst.data) as *mut u8, n * SIZES[dst.t as usize]) };
        return;
    }
    let tmp: Vec<f64> = (0..n).map(|i| load(vm, src, i)).collect();
    for (i, &x) in tmp.iter().enumerate() {
        let b = encode(dst.t, x);
        put_bytes(vm, dst, i, &b);
    }
}

// ---- TypedArray.prototype ----

fn this_ta(vm: &mut Vm, this: Value, what: &str) -> R<View> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    match view_opt(vm, this) {
        Some(v) => Ok(v),
        None => {
            let buf = vm.fixed(this, 0);
            if is_detached(vm, buf) {
                Err(vm.type_error(&format!("Cannot perform %TypedArray%.prototype.{} on a detached ArrayBuffer", what)))
            } else {
                Err(vm.type_error(&format!("Cannot perform %TypedArray%.prototype.{} on an out-of-bounds typed array", what)))
            }
        }
    }
}

/// 書き込む操作の検証（イミュータブルなバッファは TypeError）
fn this_ta_mut(vm: &mut Vm, this: Value, what: &str) -> R<View> {
    let v = this_ta(vm, this, what)?;
    if is_immutable(vm, vm.fixed(this, 0)) {
        return Err(vm.type_error(&format!("Cannot perform %TypedArray%.prototype.{} on an immutable ArrayBuffer", what)));
    }
    Ok(v)
}

fn ta_buffer(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    Ok(vm.fixed(this, 0))
}
fn ta_byte_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    let v = view(vm, this);
    Ok(Value::smi((v.len * SIZES[v.t as usize]) as i32))
}
fn ta_byte_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    if view_opt(vm, this).is_none() {
        return Ok(Value::smi(0));
    }
    Ok(vm.fixed(this, 1))
}
fn ta_length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    Ok(Value::smi(view(vm, this).len as i32))
}
fn ta_tag(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Ok(Value::UNDEFINED);
    }
    let t = vm.fixed(this, 3).as_smi() as usize;
    Ok(vm.new_str(NAMES[t]))
}

fn ta_at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "at")?;
    let n = vm.to_integer_or_infinity(arg(args, 0))?;
    let k = if n >= 0.0 { n } else { v.len as f64 + n };
    let v = view(vm, this);
    if k < 0.0 || k >= v.len as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(get_value(vm, v, k as usize))
}

/// Get(O, k): 今の長さの外なら undefined
fn get_el(vm: &mut Vm, o: Value, k: usize) -> Value {
    let v = view(vm, o);
    if k >= v.len { Value::UNDEFINED } else { get_value(vm, v, k) }
}

/// 検証つきで種類・長さを取る callback 系の共通の準備
fn cb_prep(vm: &mut Vm, this: Value, args: &[Value], what: &str) -> R<(View, Value)> {
    let v = this_ta(vm, this, what)?;
    let f = callback(vm, arg(args, 0))?;
    Ok((v, f))
}

fn ta_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, "forEach")?;
    for k in 0..v.len {
        let x = get_el(vm, this, k);
        vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
    }
    Ok(Value::UNDEFINED)
}

fn ta_every(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, "every")?;
    for k in 0..v.len {
        let x = get_el(vm, this, k);
        let r = vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
        if !vm.to_boolean(r) {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}

fn ta_some(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, "some")?;
    for k in 0..v.len {
        let x = get_el(vm, this, k);
        let r = vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
        if vm.to_boolean(r) {
            return Ok(Value::TRUE);
        }
    }
    Ok(Value::FALSE)
}

fn find_impl(vm: &mut Vm, this: Value, args: &[Value], what: &str, rev: bool, want_idx: bool) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, what)?;
    for i in 0..v.len {
        let k = if rev { v.len - 1 - i } else { i };
        let x = get_el(vm, this, k);
        let r = vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
        if vm.to_boolean(r) {
            return Ok(if want_idx { Value::smi(k as i32) } else { x });
        }
    }
    Ok(if want_idx { Value::smi(-1) } else { Value::UNDEFINED })
}
fn ta_find(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "find", false, false)
}
fn ta_find_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "findIndex", false, true)
}
fn ta_find_last(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "findLast", true, false)
}
fn ta_find_last_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "findLastIndex", true, true)
}

fn reduce_impl(vm: &mut Vm, this: Value, args: &[Value], what: &str, right: bool) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, what)?;
    let mut i = 0;
    let pos = |i: usize| if right { v.len - 1 - i } else { i };
    let mut acc;
    if args.len() >= 2 {
        acc = args[1];
    } else {
        if v.len == 0 {
            return Err(vm.type_error("Reduce of empty array with no initial value"));
        }
        acc = get_value(vm, v, pos(0));
        i = 1;
    }
    while i < v.len {
        let k = pos(i);
        i += 1;
        let x = get_el(vm, this, k);
        acc = vm.call(f, Value::UNDEFINED, &[acc, x, Value::smi(k as i32), this])?;
    }
    Ok(acc)
}
fn ta_reduce(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    reduce_impl(vm, this, args, "reduce", false)
}
fn ta_reduce_right(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    reduce_impl(vm, this, args, "reduceRight", true)
}

/// コンストラクタが返した TypedArray の検証（ValidateTypedArray と書き込み可能か）
fn validate_created(vm: &mut Vm, r: Value, need_mut: bool) -> R<View> {
    if !is_ta(vm, r) {
        return Err(vm.type_error("this is not a typed array."));
    }
    let Some(v) = view_opt(vm, r) else {
        return Err(vm.type_error("Constructor returned a detached or out-of-bounds typed array"));
    };
    if need_mut && is_immutable(vm, vm.fixed(r, 0)) {
        return Err(vm.type_error("Constructor returned a typed array backed by an immutable ArrayBuffer"));
    }
    Ok(v)
}

/// TypedArraySpeciesCreate（引数は長さ 1 つだけ）
fn species_create_len(vm: &mut Vm, ex: Value, n: usize) -> R<Value> {
    let t = vm.fixed(ex, 3).as_smi() as u8;
    let default = tb(vm, TB_CTOR + t as u32);
    let c = species_constructor(vm, ex, default)?;
    if c == default {
        let p = tb(vm, TB_PROTO + t as u32);
        return alloc_ta(vm, p, t, n);
    }
    let lv = idx(vm, n as u64);
    let r = vm.construct(c, &[lv], c)?;
    let rv = validate_created(vm, r, true)?;
    if is_big(rv.t) != is_big(t) {
        return Err(vm.type_error("Content type mismatch"));
    }
    if rv.len < n {
        return Err(vm.type_error("Species constructor returned a too small typed array"));
    }
    Ok(r)
}

fn ta_map(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, "map")?;
    let a = species_create_len(vm, this, v.len)?;
    vm.roots.push(a);
    let r = (|| {
        for k in 0..v.len {
            let x = get_el(vm, this, k);
            let m = vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
            set_index(vm, a, k as u32, m)?;
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn ta_filter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (v, f) = cb_prep(vm, this, args, "filter")?;
    let base = vm.roots.len();
    let mut kept: Vec<Value> = Vec::new();
    let r = (|| {
        for k in 0..v.len {
            let x = get_el(vm, this, k);
            vm.roots.push(x);
            let m = vm.call(f, arg(args, 1), &[x, Value::smi(k as i32), this])?;
            if vm.to_boolean(m) {
                kept.push(x);
            }
        }
        let a = species_create_len(vm, this, kept.len())?;
        for (i, &x) in kept.iter().enumerate() {
            set_index(vm, a, i as u32, x)?;
        }
        Ok(a)
    })();
    vm.roots.truncate(base);
    r
}

fn ta_fill(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta_mut(vm, this, "fill")?;
    let n = convert(vm, v.t, arg(args, 0))?;
    let k = rel(vm, arg(args, 1), v.len as u64, 0)? as usize;
    let fin = rel(vm, arg(args, 2), v.len as u64, v.len as u64)? as usize;
    let v = this_ta(vm, this, "fill")?;
    let fin = fin.min(v.len);
    if k >= fin {
        return Ok(this);
    }
    let size = SIZES[v.t as usize];
    let b = match n {
        Num::F(f) => encode(v.t, f),
        Num::I(x) => encode_i32(v.t, x),
        Num::B(x) => x.to_le_bytes(),
    };
    let p = v.data + (k * size);
    let bytes = mem_mut(p, (fin - k) * size);
    if size == 1 {
        bytes.fill(b[0]);
    } else {
        for c in bytes.chunks_exact_mut(size) {
            c.copy_from_slice(&b[..size]);
        }
    }
    Ok(this)
}

fn ta_copy_within(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta_mut(vm, this, "copyWithin")?;
    let len = v.len as u64;
    let to = rel(vm, arg(args, 0), len, 0)?;
    let from = rel(vm, arg(args, 1), len, 0)?;
    let fin = rel(vm, arg(args, 2), len, len)?;
    let count = fin.saturating_sub(from).min(len - to.min(len));
    if count > 0 {
        let v = this_ta(vm, this, "copyWithin")?;
        let size = SIZES[v.t as usize] as u64;
        let limit = v.len as u64 * size;
        let (mut fb, mut tb) = (from * size, to * size);
        let mut n = count * size;
        if fb + n <= limit && tb + n <= limit {
            unsafe { core::ptr::copy((v.data + fb as usize) as *mut u8, (v.data + tb as usize) as *mut u8, n as usize) };
            return Ok(this);
        }
        let back = fb < tb && tb < fb + n;
        if back {
            fb += n - 1;
            tb += n - 1;
        }
        while n > 0 {
            if fb < limit && tb < limit {
                let b = mem(v.data + fb as usize, 1)[0];
                mem_mut(v.data + tb as usize, 1)[0] = b;
            }
            if back {
                fb = fb.wrapping_sub(1);
                tb = tb.wrapping_sub(1);
            } else {
                fb += 1;
                tb += 1;
            }
            n -= 1;
        }
    }
    Ok(this)
}

fn ta_reverse(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let v = this_ta_mut(vm, this, "reverse")?;
    let size = SIZES[v.t as usize];
    let bytes = mem_mut(v.data, v.len * size);
    if size == 1 {
        bytes.reverse();
    } else {
        let n = v.len;
        for i in 0..n / 2 {
            for b in 0..size {
                bytes.swap(i * size + b, (n - 1 - i) * size + b);
            }
        }
    }
    Ok(this)
}

fn ta_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    if is_immutable(vm, vm.fixed(this, 0)) {
        return Err(vm.type_error("Cannot perform %TypedArray%.prototype.set on an immutable ArrayBuffer"));
    }
    let off = vm.to_integer_or_infinity(arg(args, 1))?;
    if off < 0.0 {
        return Err(vm.range_error("offset is out of bounds"));
    }
    let tv = this_ta(vm, this, "set")?;
    let src = arg(args, 0);
    if is_ta(vm, src) {
        let Some(sv) = view_opt(vm, src) else {
            return Err(vm.type_error("Cannot perform %TypedArray%.prototype.set on a detached or out-of-bounds source"));
        };
        if is_big(sv.t) != is_big(tv.t) {
            return Err(vm.type_error("Cannot mix BigInt and other types, use explicit conversions"));
        }
        if off + sv.len as f64 > tv.len as f64 {
            return Err(vm.range_error("offset is out of bounds"));
        }
        let dv = View { data: tv.data + off as usize * SIZES[tv.t as usize], len: sv.len, t: tv.t };
        copy_elems(vm, dv, sv, sv.len);
        return Ok(Value::UNDEFINED);
    }
    let s = vm.to_object(src)?;
    let n = len_of(vm, s)?;
    if off + n as f64 > tv.len as f64 {
        return Err(vm.range_error("offset is out of bounds"));
    }
    let off = off as u64;
    for k in 0..n {
        let x = get_at(vm, s, k)?;
        set_index(vm, this, (off + k) as u32, x)?;
    }
    Ok(Value::UNDEFINED)
}

fn ta_slice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "slice")?;
    let len = v.len as u64;
    let k = rel(vm, arg(args, 0), len, 0)? as usize;
    let fin = rel(vm, arg(args, 1), len, len)? as usize;
    let count = fin.saturating_sub(k);
    let a = species_create_len(vm, this, count)?;
    if count > 0 {
        vm.roots.push(a);
        let r = (|| {
            let v = this_ta(vm, this, "slice")?;
            let dv = view(vm, a);
            let fin = fin.min(v.len);
            if k < fin {
                let n = fin - k;
                if is_big(v.t) != is_big(dv.t) {
                    return Err(vm.type_error("Cannot mix BigInt and other types, use explicit conversions"));
                }
                if v.t == dv.t {
                    // 同じ型は先頭から 1 バイトずつ写す（同じバッファでもその順序で動く）
                    let nb = (n * SIZES[v.t as usize]).min(dv.len * SIZES[v.t as usize]);
                    let src = v.data + (k * SIZES[v.t as usize]);
                    for i in 0..nb {
                        let b = mem(src + i, 1)[0];
                        mem_mut(dv.data + i, 1)[0] = b;
                    }
                } else {
                    let sv = View { data: v.data + (k * SIZES[v.t as usize]), len: n, t: v.t };
                    copy_elems(vm, dv, sv, n.min(dv.len));
                }
            }
            Ok(())
        })();
        vm.roots.pop();
        r?;
    }
    Ok(a)
}

fn ta_subarray(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !is_ta(vm, this) {
        return Err(vm.type_error("this is not a typed array."));
    }
    let v = view(vm, this);
    let src_len = v.len as u64;
    let b = rel(vm, arg(args, 0), src_len, 0)? as usize;
    let size = SIZES[v.t as usize];
    let off = vm.fixed(this, 1).as_smi() as usize + b * size;
    let buf = vm.fixed(this, 0);
    let tracking = vm.fixed(this, 2).as_smi() < 0;
    let ov = Value::smi(off as i32);
    let end = arg(args, 1);
    let nv = if tracking && end == Value::UNDEFINED {
        Value::UNDEFINED
    } else {
        let e = rel(vm, end, src_len, src_len)? as usize;
        idx(vm, e.saturating_sub(b) as u64)
    };
    let default = tb(vm, TB_CTOR + v.t as u32);
    let c = species_constructor(vm, this, default)?;
    if c == default {
        let p = tb(vm, TB_PROTO + v.t as u32);
        return from_buffer(vm, p, v.t, buf, ov, nv);
    }
    let r = if nv == Value::UNDEFINED { vm.construct(c, &[buf, ov], c)? } else { vm.construct(c, &[buf, ov, nv], c)? };
    let rv = validate_created(vm, r, false)?;
    if is_big(rv.t) != is_big(v.t) {
        return Err(vm.type_error("Content type mismatch"));
    }
    Ok(r)
}

fn index_search(vm: &mut Vm, this: Value, args: &[Value], what: &str, mode: u8) -> R<Value> {
    // mode 0 indexOf、1 lastIndexOf、2 includes
    let v = this_ta(vm, this, what)?;
    let len = v.len;
    let none = if mode == 2 { Value::FALSE } else { Value::smi(-1) };
    if len == 0 {
        return Ok(none);
    }
    let (from, to): (usize, usize);
    let nd = vm.to_integer_or_infinity(arg(args, 1))?;
    if mode == 1 {
        let n = if args.len() > 1 { nd } else { len as f64 - 1.0 };
        let s = if n >= 0.0 { n.min(len as f64 - 1.0) } else { len as f64 + n };
        if s < 0.0 {
            return Ok(none);
        }
        from = 0;
        to = s as usize + 1;
    } else {
        if nd >= len as f64 {
            return Ok(none);
        }
        from = if nd >= 0.0 { nd as usize } else { (len as f64 + nd).max(0.0) as usize };
        to = len;
    }
    let v = view(vm, this);
    let needle = arg(args, 0);
    // 縮んだ・デタッチされた後の添字は undefined として読める（includes だけ）
    if mode == 2 && needle == Value::UNDEFINED && to > from.max(v.len) {
        return Ok(Value::TRUE);
    }
    let to = to.min(v.len);
    let found: Option<usize> = if is_big(v.t) {
        if !is_bigint(vm, needle) {
            None
        } else {
            let x = super::bigint::to_i128(vm, needle).unwrap_or(i128::MAX);
            let get = |i: usize| -> i128 {
                let b = u64::from_le_bytes(rb::<8>(v.data + (i * 8)));
                if v.t == T_BIG64 { b as i64 as i128 } else { b as i128 }
            };
            if mode == 1 { (from..to).rev().find(|&i| get(i) == x) } else { (from..to).find(|&i| get(i) == x) }
        }
    } else if !vm.is_number(needle) {
        None
    } else {
        let x = vm.num(needle);
        if v.t <= T_CLAMPED && needle.is_smi() && (0..256).contains(&needle.as_smi()) && v.t != 0 {
            let bytes = &mem(v.data, v.len)[from.min(to)..to];
            let b = x as u8;
            if mode == 1 { bytes.iter().rposition(|&c| c == b).map(|p| p + from) } else { bytes.iter().position(|&c| c == b).map(|p| p + from) }
        } else {
            let eq = |y: f64| y == x || (mode == 2 && x.is_nan() && y.is_nan());
            if mode == 1 { (from..to).rev().find(|&i| eq(load(vm, v, i))) } else { (from..to).find(|&i| eq(load(vm, v, i))) }
        }
    };
    Ok(match (mode, found) {
        (2, f) => Value::bool(f.is_some()),
        (_, Some(i)) => Value::smi(i as i32),
        _ => none,
    })
}
fn ta_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    index_search(vm, this, args, "indexOf", 0)
}
fn ta_last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    index_search(vm, this, args, "lastIndexOf", 1)
}
fn ta_includes(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    index_search(vm, this, args, "includes", 2)
}

fn join_ta(vm: &mut Vm, this: Value, len: usize, sep: &[u16], locale: bool) -> R<Value> {
    let mut buf: Vec<u16> = Vec::new();
    let lk = if locale { vm.intern_str("toLocaleString") } else { Value::UNDEFINED };
    for k in 0..len {
        if k > 0 {
            buf.extend_from_slice(sep);
        }
        let x = get_el(vm, this, k);
        if x == Value::UNDEFINED {
            continue;
        }
        if x.is_smi() && !locale {
            push_smi(&mut buf, x.as_smi());
            continue;
        }
        let s = if locale {
            let f = vm.get_v(x, lk)?;
            let r = vm.call(f, x, &[])?;
            vm.to_string(r)?
        } else {
            vm.to_string(x)?
        };
        push_chars(vm, &mut buf, s);
    }
    Ok(vm.new_str16(&buf))
}

fn ta_join(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "join")?;
    let s = arg(args, 0);
    let sep = JoinSeparator::from_value(vm, s)?;
    join_ta(vm, this, v.len, sep.as_slice(), false)
}
fn ta_to_locale_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "toLocaleString")?;
    join_ta(vm, this, v.len, &[b',' as u16], true)
}

fn num_cmp(a: &f64, b: &f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else if a == b {
        if *a == 0.0 { b.is_sign_negative().cmp(&a.is_sign_negative()) } else { Ordering::Equal }
    } else if a.is_nan() {
        if b.is_nan() { Ordering::Equal } else { Ordering::Greater }
    } else {
        Ordering::Less
    }
}

/// v の要素を並べて dst（同じ長さ・型）へ書く
fn sort_into(vm: &mut Vm, v: View, dst_obj: Value, cmp: Value) -> R<()> {
    if cmp == Value::UNDEFINED {
        let dst = view(vm, dst_obj);
        if is_big(v.t) {
            let mut xs: Vec<i128> = (0..v.len)
                .map(|i| {
                    let b = u64::from_le_bytes(rb::<8>(v.data + (i * 8)));
                    if v.t == T_BIG64 { b as i64 as i128 } else { b as i128 }
                })
                .collect();
            xs.sort();
            for (i, x) in xs.iter().enumerate() {
                put_bytes(vm, dst, i, &(*x as u64).to_le_bytes());
            }
        } else {
            let mut xs: Vec<f64> = (0..v.len).map(|i| load(vm, v, i)).collect();
            xs.sort_by(num_cmp);
            for (i, &x) in xs.iter().enumerate() {
                let b = encode(dst.t, x);
                put_bytes(vm, dst, i, &b);
            }
        }
        return Ok(());
    }
    let base = vm.roots.len();
    let mut vals: Vec<Value> = Vec::with_capacity(v.len);
    for i in 0..v.len {
        let x = get_value(vm, v, i);
        vm.roots.push(x);
        vals.push(x);
    }
    let r = merge_sort(vm, &mut vals, &mut |vm, a, b| {
        let r = vm.call(cmp, Value::UNDEFINED, &[a, b])?;
        let n = if r.is_smi() { r.as_smi() as f64 } else { vm.to_number(r)? };
        Ok(n > 0.0)
    });
    if r.is_ok() {
        let t = vm.fixed(dst_obj, 3).as_smi() as u8;
        for (i, &x) in vals.iter().enumerate() {
            let n = convert(vm, t, x)?;
            let dst = view(vm, dst_obj);
            if i < dst.len {
                write_num(vm, dst, i, &n);
            }
        }
    }
    vm.roots.truncate(base);
    r
}

fn check_cmp(vm: &mut Vm, cmp: Value) -> R<()> {
    if cmp != Value::UNDEFINED && !vm.is_callable(cmp) {
        return Err(vm.type_error("The comparison function must be either a function or undefined"));
    }
    Ok(())
}

fn ta_sort(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cmp = arg(args, 0);
    check_cmp(vm, cmp)?;
    let v = this_ta_mut(vm, this, "sort")?;
    sort_into(vm, v, this, cmp)?;
    Ok(this)
}

fn ta_to_sorted(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cmp = arg(args, 0);
    check_cmp(vm, cmp)?;
    let v = this_ta(vm, this, "toSorted")?;
    let p = tb(vm, TB_PROTO + v.t as u32);
    let a = alloc_ta(vm, p, v.t, v.len)?;
    vm.roots.push(a);
    let r = sort_into(vm, v, a, cmp);
    vm.roots.pop();
    r?;
    Ok(a)
}

fn ta_to_reversed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "toReversed")?;
    let p = tb(vm, TB_PROTO + v.t as u32);
    let a = alloc_ta(vm, p, v.t, v.len)?;
    let dv = view(vm, a);
    let size = SIZES[v.t as usize];
    for i in 0..v.len {
        let src = v.data + (v.len - 1 - i) * size;
        mem_mut(dv.data + i * size, size).copy_from_slice(mem(src, size));
    }
    Ok(a)
}

fn ta_with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let v = this_ta(vm, this, "with")?;
    let r = vm.to_integer_or_infinity(arg(args, 0))?;
    let n = convert(vm, v.t, arg(args, 1))?;
    let k = if r >= 0.0 { r } else { v.len as f64 + r };
    let v2 = view(vm, this);
    if k < 0.0 || k >= v2.len as f64 {
        return Err(vm.range_error("Invalid typed array index"));
    }
    let p = tb(vm, TB_PROTO + v.t as u32);
    let a = alloc_ta(vm, p, v.t, v.len)?;
    let dv = view(vm, a);
    if v2.len >= v.len {
        copy_elems(vm, dv, v2, v.len);
        // 引数の変換でバッファが伸びると、k が結果の長さを超えることがある
        if (k as usize) < v.len {
            write_num(vm, dv, k as usize, &n);
        }
        return Ok(a);
    }
    // 縮んだ分は undefined を書く（BigInt なら TypeError）
    vm.roots.push(a);
    let r = (|| {
        for i in 0..v.len {
            let x = get_el(vm, this, i);
            let m = if i == k as usize { None } else { Some(convert(vm, v.t, x)?) };
            let dv = view(vm, a);
            write_num(vm, dv, i, m.as_ref().unwrap_or(&n));
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn ta_values(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_ta(vm, this, "values")?;
    Ok(super::iterator::new_iterator(vm, this, 0))
}
fn ta_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_ta(vm, this, "keys")?;
    Ok(super::iterator::new_iterator(vm, this, 1))
}
fn ta_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_ta(vm, this, "entries")?;
    Ok(super::iterator::new_iterator(vm, this, 2))
}

// ---- from・of ----

/// TypedArrayCreate(C, [n])
fn create_len(vm: &mut Vm, c: Value, n: usize) -> R<Value> {
    if !vm.is_constructor(c) {
        let d = vm.describe(c);
        return Err(vm.type_error(&format!("{} is not a constructor", d)));
    }
    for t in 0..NT as u32 {
        if tb(vm, TB_CTOR + t) == c {
            let p = tb(vm, TB_PROTO + t);
            return alloc_ta(vm, p, t as u8, n);
        }
    }
    let lv = idx(vm, n as u64);
    let r = vm.construct(c, &[lv], c)?;
    if validate_created(vm, r, true)?.len < n {
        return Err(vm.type_error("Species constructor returned a too small typed array"));
    }
    Ok(r)
}

fn ta_from(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let c = this;
    if !vm.is_constructor(c) {
        let d = vm.describe(c);
        return Err(vm.type_error(&format!("{} is not a constructor", d)));
    }
    let src = arg(args, 0);
    let mapfn = arg(args, 1);
    let this_arg = arg(args, 2);
    let mapping = mapfn != Value::UNDEFINED;
    if mapping {
        callback(vm, mapfn)?;
    }
    let base = vm.roots.len();
    let mut list: Vec<Value> = Vec::new();
    let ik = vm.atoms.sym_iterator;
    let using = if src.is_nullish() { Value::UNDEFINED } else { vm.get_v(src, ik)? };
    let mut like = Value::UNDEFINED;
    let len;
    if !using.is_nullish() {
        if !vm.is_callable(using) {
            let d = vm.describe(using);
            return Err(vm.type_error(&format!("{} is not a function", d)));
        }
        list = super::iterator::iterable_to_list_with(vm, src, using)?;
        for &v in list.iter() {
            vm.roots.push(v);
        }
        len = list.len();
    } else {
        let s = vm.to_object(src)?;
        vm.roots.push(s);
        like = s;
        len = len_of(vm, s)? as usize;
    }
    let r = (|| {
        let a = create_len(vm, c, len)?;
        vm.roots.push(a);
        for k in 0..len {
            let v = if like != Value::UNDEFINED { get_at(vm, like, k as u64)? } else { list[k] };
            let v = if mapping { vm.call(mapfn, this_arg, &[v, Value::smi(k as i32)])? } else { v };
            let key = Value::smi(k as i32);
            vm.put_value(a, key, v, true)?;
        }
        Ok(a)
    })();
    vm.roots.truncate(base);
    r
}

fn ta_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = create_len(vm, this, args.len())?;
    vm.roots.push(a);
    let r = (|| {
        for (k, &v) in args.iter().enumerate() {
            vm.put_value(a, Value::smi(k as i32), v, true)?;
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

#[allow(dead_code)]
fn _keep() {
    let _ = (shape::DEFAULT, method_sym, sort_values, T_UINT32, T_INT32, T_F32, T_F64);
}

// ---- Atomics（スレッドはないので、ふつうの読み書きと同じ） ----

/// 整数の TypedArray か（waitable なら Int32Array / BigInt64Array だけ）
fn atomic_view(vm: &mut Vm, ta: Value, waitable: bool, write: bool) -> R<View> {
    if !is_ta(vm, ta) {
        return Err(vm.type_error("Argument is not a typed array"));
    }
    let t = vm.fixed(ta, 3).as_smi() as u8;
    let ok = if waitable { t == T_INT32 || t == T_BIG64 } else { !matches!(t, T_CLAMPED | T_F32 | T_F64 | T_F16) };
    if !ok {
        return Err(vm.type_error("Invalid atomic access: not an integer typed array"));
    }
    let Some(v) = view_opt(vm, ta) else {
        return Err(vm.type_error("Cannot perform Atomics operation on a detached or out-of-bounds typed array"));
    };
    if write && is_immutable(vm, vm.fixed(ta, 0)) {
        return Err(vm.type_error("Cannot perform Atomics operation on an immutable ArrayBuffer"));
    }
    Ok(v)
}

fn atomic_index(vm: &mut Vm, v: View, i: Value) -> R<usize> {
    let idx = vm.to_index(i)?;
    if idx >= v.len {
        return Err(vm.range_error("Invalid atomic access index"));
    }
    Ok(idx)
}

/// 引数の変換でバッファの大きさが変わりうるので、アクセスの直前に確かめ直す（RevalidateAtomicAccess）
fn atomic_revalidate(vm: &mut Vm, ta: Value, i: usize, write: bool) -> R<View> {
    let v = atomic_view(vm, ta, false, write)?;
    if i >= v.len {
        return Err(vm.range_error("Invalid atomic access index"));
    }
    Ok(v)
}

/// 書く値を変換する。(ビット, 戻り値にする値)
fn atomic_operand(vm: &mut Vm, t: u8, v: Value) -> R<(u64, Value)> {
    if is_big(t) {
        let b = to_bigint(vm, v)?;
        return Ok((big_to_u64(vm, b), b));
    }
    let n = vm.to_integer_or_infinity(v)?;
    let b = encode(t, n);
    let mut raw = [0u8; 8];
    raw[..4].copy_from_slice(&b[..4]);
    let n = if n == 0.0 { 0.0 } else { n };
    Ok((u64::from_le_bytes(raw), vm.number(n)))
}

fn at_load(p: usize, size: usize) -> u64 {
    unsafe {
        match size {
            1 => AtomicU8::from_ptr(p as *mut u8).load(AtomicOrdering::SeqCst) as u64,
            2 => AtomicU16::from_ptr(p as *mut u16).load(AtomicOrdering::SeqCst) as u64,
            4 => AtomicU32::from_ptr(p as *mut u32).load(AtomicOrdering::SeqCst) as u64,
            _ => AtomicU64::from_ptr(p as *mut u64).load(AtomicOrdering::SeqCst),
        }
    }
}

fn at_store(p: usize, size: usize, x: u64) {
    unsafe {
        match size {
            1 => AtomicU8::from_ptr(p as *mut u8).store(x as u8, AtomicOrdering::SeqCst),
            2 => AtomicU16::from_ptr(p as *mut u16).store(x as u16, AtomicOrdering::SeqCst),
            4 => AtomicU32::from_ptr(p as *mut u32).store(x as u32, AtomicOrdering::SeqCst),
            _ => AtomicU64::from_ptr(p as *mut u64).store(x, AtomicOrdering::SeqCst),
        }
    }
}

/// old と等しければ new を書く。戻りは直前の値
fn at_cas(p: usize, size: usize, old: u64, new: u64) -> Result<u64, u64> {
    unsafe {
        let o = AtomicOrdering::SeqCst;
        match size {
            1 => AtomicU8::from_ptr(p as *mut u8).compare_exchange(old as u8, new as u8, o, o).map(u64::from).map_err(u64::from),
            2 => AtomicU16::from_ptr(p as *mut u16).compare_exchange(old as u16, new as u16, o, o).map(u64::from).map_err(u64::from),
            4 => AtomicU32::from_ptr(p as *mut u32).compare_exchange(old as u32, new as u32, o, o).map(u64::from).map_err(u64::from),
            _ => AtomicU64::from_ptr(p as *mut u64).compare_exchange(old, new, o, o),
        }
    }
}

fn size_mask(size: usize) -> u64 {
    if size == 8 { u64::MAX } else { (1u64 << (size * 8)) - 1 }
}

fn atomic_raw(_vm: &Vm, v: View, i: usize) -> u64 {
    let n = SIZES[v.t as usize];
    at_load(v.data + i * n, n)
}

fn atomic_rmw(vm: &mut Vm, args: &[Value], f: fn(u64, u64) -> u64) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, false, true)?;
    let i = atomic_index(vm, v, arg(args, 1))?;
    let (x, _) = atomic_operand(vm, v.t, arg(args, 2))?;
    let v = atomic_revalidate(vm, ta, i, true)?;
    let size = SIZES[v.t as usize];
    let p = v.data + i * size;
    let old = loop {
        let old = at_load(p, size);
        if at_cas(p, size, old, f(old, x) & size_mask(size)).is_ok() {
            break old;
        }
    };
    Ok(value_from_bytes(vm, v.t, &old.to_le_bytes()))
}

fn atomics_add(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, u64::wrapping_add)
}
fn atomics_sub(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, u64::wrapping_sub)
}
fn atomics_and(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, |a, b| a & b)
}
fn atomics_or(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, |a, b| a | b)
}
fn atomics_xor(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, |a, b| a ^ b)
}
fn atomics_exchange(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    atomic_rmw(vm, args, |_, b| b)
}

fn atomics_load(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, false, false)?;
    let i = atomic_index(vm, v, arg(args, 1))?;
    let v = atomic_revalidate(vm, ta, i, false)?;
    let raw = atomic_raw(vm, v, i);
    Ok(value_from_bytes(vm, v.t, &raw.to_le_bytes()))
}

fn atomics_store(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, false, true)?;
    let i = atomic_index(vm, v, arg(args, 1))?;
    let (x, ret) = atomic_operand(vm, v.t, arg(args, 2))?;
    let v = atomic_revalidate(vm, ta, i, true)?;
    let size = SIZES[v.t as usize];
    at_store(v.data + i * size, size, x & size_mask(size));
    Ok(ret)
}

fn atomics_compare_exchange(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, false, true)?;
    let i = atomic_index(vm, v, arg(args, 1))?;
    let (expected, _) = atomic_operand(vm, v.t, arg(args, 2))?;
    let (repl, _) = atomic_operand(vm, v.t, arg(args, 3))?;
    let v = atomic_revalidate(vm, ta, i, true)?;
    let size = SIZES[v.t as usize];
    let mask = size_mask(size);
    let old = match at_cas(v.data + i * size, size, expected & mask, repl & mask) {
        Ok(o) | Err(o) => o,
    };
    Ok(value_from_bytes(vm, v.t, &old.to_le_bytes()))
}

fn atomics_is_lock_free(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let n = vm.to_integer_or_infinity(arg(args, 0))?;
    Ok(Value::bool(n == 1.0 || n == 2.0 || n == 4.0 || n == 8.0))
}

fn atomics_notify(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, true, false)?;
    let i = atomic_index(vm, v, arg(args, 1))?;
    let count = if arg(args, 2) == Value::UNDEFINED {
        f64::INFINITY
    } else {
        vm.to_integer_or_infinity(arg(args, 2))?.max(0.0)
    };
    let buf = vm.fixed(ta, 0);
    if !is_shared(vm, buf) {
        return Ok(Value::smi(0));
    }
    let pos = vm.fixed(ta, 1).as_smi() as usize + i * SIZES[v.t as usize];
    let mut n = wake_waiters(vm, buf, pos, count)?;
    if let Some(bl) = vm.blocker.clone() {
        let rest = count - n as f64;
        if rest >= 1.0 {
            let key = buf_base(vm, buf) + pos;
            n += bl.notify(key, if rest >= usize::MAX as f64 { usize::MAX } else { rest as usize });
        }
    }
    Ok(Value::smi(n.min(i32::MAX as usize) as i32))
}

/// waitAsync で待っている Promise の一覧 [promise][buffer][byte 位置] の繰り返し
fn wake_waiters(vm: &mut Vm, buf: Value, pos: usize, count: f64) -> R<usize> {
    let tbl = table(vm);
    let old = vm.array_get(tbl, TB_WAITERS);
    if old == Value::UNDEFINED {
        return Ok(0);
    }
    let n = vm.array_len(old) / 3;
    let mut woken: Vec<Value> = Vec::new();
    let mut keep: Vec<Value> = Vec::new();
    for k in 0..n {
        let (p, b, q) = (vm.array_get(old, k * 3), vm.array_get(old, k * 3 + 1), vm.array_get(old, k * 3 + 2));
        if b == buf && q.as_smi() as usize == pos && (woken.len() as f64) < count {
            woken.push(p);
        } else {
            keep.extend_from_slice(&[p, b, q]);
        }
    }
    if woken.is_empty() {
        return Ok(0);
    }
    let base = vm.roots.len();
    vm.roots.extend(woken.iter().copied());
    vm.roots.extend(keep.iter().copied());
    let nl = vm.alloc_array(keep.len());
    for (i, &x) in keep.iter().enumerate() {
        vm.array_set(nl, i as u32, x);
    }
    let tbl = table(vm);
    vm.array_set(tbl, TB_WAITERS, nl);
    let mut r = Ok(());
    for &p in woken.iter() {
        let ok = vm.new_str("ok");
        r = super::promise::resolve_promise(vm, p, ok);
        if r.is_err() {
            break;
        }
    }
    vm.roots.truncate(base);
    r?;
    Ok(woken.len())
}

fn add_waiter(vm: &mut Vm, promise: Value, buf: Value, pos: usize) {
    let base = vm.roots.len();
    vm.roots.push(promise);
    vm.roots.push(buf);
    let tbl = table(vm);
    let old = vm.array_get(tbl, TB_WAITERS);
    let n = if old == Value::UNDEFINED { 0 } else { vm.array_len(old) } as usize;
    let nl = vm.alloc_array(n + 3);
    let tbl = table(vm);
    let old = vm.array_get(tbl, TB_WAITERS);
    for i in 0..n as u32 {
        let x = vm.array_get(old, i);
        vm.array_set(nl, i, x);
    }
    vm.array_set(nl, n as u32, promise);
    vm.array_set(nl, n as u32 + 1, buf);
    vm.array_set(nl, n as u32 + 2, Value::smi(pos as i32));
    vm.array_set(tbl, TB_WAITERS, nl);
    vm.roots.truncate(base);
}

fn atomics_wait_async(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, true, false)?;
    let buf = vm.fixed(ta, 0);
    if !is_shared(vm, buf) {
        return Err(vm.type_error("Atomics.waitAsync requires a shared typed array"));
    }
    let i = atomic_index(vm, v, arg(args, 1))?;
    let (x, _) = atomic_operand(vm, v.t, arg(args, 2))?;
    let q = vm.to_number(arg(args, 3))?;
    let t = if q.is_nan() { f64::INFINITY } else { q.max(0.0) };
    let mask = if SIZES[v.t as usize] == 8 { u64::MAX } else { u32::MAX as u64 };
    let v = view(vm, ta);
    let res = vm.new_plain();
    vm.roots.push(res);
    let r = (|| {
        let (is_async, value) = if atomic_raw(vm, v, i) != x & mask {
            (false, vm.new_str("not-equal"))
        } else if t == 0.0 {
            (false, vm.new_str("timed-out"))
        } else {
            let p = super::promise::new_promise(vm);
            vm.roots.push(p);
            let pos = vm.fixed(ta, 1).as_smi() as usize + i * SIZES[v.t as usize];
            add_waiter(vm, p, buf, pos);
            vm.roots.pop();
            (true, p)
        };
        vm.roots.push(value);
        vm.put_str(res, "async", Value::bool(is_async), shape::DEFAULT);
        vm.put_str(res, "value", value, shape::DEFAULT);
        vm.roots.pop();
        Ok(res)
    })();
    vm.roots.pop();
    r
}

fn atomics_pause(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let n = arg(args, 0);
    if n != Value::UNDEFINED {
        let ok = vm.is_number(n) && {
            let f = vm.num(n);
            f.is_finite() && libm::trunc(f) == f
        };
        if !ok {
            return Err(vm.type_error("Atomics.pause argument must be an integral Number"));
        }
    }
    Ok(Value::UNDEFINED)
}

fn atomics_wait(vm: &mut Vm, _t: Value, args: &[Value]) -> R<Value> {
    let ta = arg(args, 0);
    let v = atomic_view(vm, ta, true, false)?;
    let buf = vm.fixed(ta, 0);
    if !is_shared(vm, buf) {
        return Err(vm.type_error("Atomics.wait requires a shared typed array"));
    }
    let i = atomic_index(vm, v, arg(args, 1))?;
    let (x, _) = atomic_operand(vm, v.t, arg(args, 2))?;
    let q = vm.to_number(arg(args, 3))?;
    let Some(bl) = vm.blocker.clone() else {
        return Err(vm.type_error("Atomics.wait cannot be called in this context"));
    };
    let t = if q.is_nan() { f64::INFINITY } else { q.max(0.0) };
    let v = view(vm, ta);
    let size = SIZES[v.t as usize];
    let mask = size_mask(size);
    let key = v.data + i * size;
    let r = bl.wait(key, &mut || at_load(key, size) == x & mask, if t.is_finite() { Some(t) } else { None });
    Ok(vm.new_str(match r {
        WaitOutcome::NotEqual => "not-equal",
        WaitOutcome::Ok => "ok",
        WaitOutcome::TimedOut => "timed-out",
    }))
}

fn init_atomics(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let a = vm.new_plain_with(op, 14);
    let g = vm.global;
    vm.put_str(g, "Atomics", a, WRITABLE | CONFIGURABLE);
    let tag = vm.atoms.sym_to_string_tag;
    let s = vm.new_str("Atomics");
    vm.put(a, tag, s, CONFIGURABLE);
    for (name, n, f) in [
        ("add", 3, atomics_add as crate::vm::NativeFn),
        ("and", 3, atomics_and),
        ("compareExchange", 4, atomics_compare_exchange),
        ("exchange", 3, atomics_exchange),
        ("isLockFree", 1, atomics_is_lock_free),
        ("load", 2, atomics_load),
        ("notify", 3, atomics_notify),
        ("or", 3, atomics_or),
        ("store", 3, atomics_store),
        ("sub", 3, atomics_sub),
        ("pause", 0, atomics_pause),
        ("wait", 4, atomics_wait),
        ("waitAsync", 4, atomics_wait_async),
        ("xor", 3, atomics_xor),
    ] {
        method(vm, a, name, n, f);
    }
}

// ---- base64.rs 用 ----

pub fn uint8_ctor(vm: &mut Vm) -> Value {
    tb(vm, TB_CTOR + T_UINT8 as u32)
}

pub fn uint8_proto(vm: &mut Vm) -> Value {
    tb(vm, TB_PROTO + T_UINT8 as u32)
}

/// Uint8Array なら (データの位置, 長さ, デタッチ済みか)
pub fn uint8_view(vm: &Vm, o: Value) -> Option<(usize, usize, bool)> {
    if !is_ta(vm, o) || vm.fixed(o, 3).as_smi() as u8 != T_UINT8 {
        return None;
    }
    let v = view(vm, o);
    Some((v.data, v.len, vm.fixed(vm.fixed(o, 0), 1) == Value::TRUE))
}

/// 新しい Uint8Array とデータの位置
pub fn new_uint8(vm: &mut Vm, n: usize) -> R<(Value, usize)> {
    let p = uint8_proto(vm);
    let o = alloc_ta(vm, p, T_UINT8, n)?;
    Ok((o, view(vm, o).data))
}
