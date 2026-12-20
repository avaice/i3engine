//! BigInt（任意精度）
//!
//! セル: [h][limbs の数 | 符号 << 31][u64 × limbs]。大きさは下位の limb から。0 は limbs が 0 個。

use super::{arg, constant, ctor, method};
use crate::bytecode::Op;
use crate::convert::Hint;
use crate::heap::{Kind, header};
use crate::object::R;
use crate::shape::ObjKind;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// これより大きい BigInt は作らない（ビット数）
const MAX_BITS: usize = 1 << 26;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 4);
    vm.intr.bigint_proto = proto;
    let c = ctor(vm, "BigInt", 1, bigint_ctor, proto);
    method(vm, c, "asIntN", 2, as_int_n);
    method(vm, c, "asUintN", 2, as_uint_n);
    method(vm, proto, "toLocaleString", 0, to_locale_string);
    method(vm, proto, "toString", 0, proto_to_string);
    method(vm, proto, "valueOf", 0, proto_value_of);
    let tag = vm.atoms.sym_to_string_tag;
    let s = vm.new_str("BigInt");
    vm.put(proto, tag, s, crate::shape::CONFIGURABLE);
    let _ = constant;
}

// ---- 大きさ（符号なし）の計算。u64 の並び（下位から）、正規化（最上位の 0 なし）----

pub(crate) fn trim(v: &mut Vec<u64>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

pub(crate) fn cmp_mag(a: &[u64], b: &[u64]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for i in (0..a.len()).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    Ordering::Equal
}

pub(crate) fn add_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut r = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for i in 0..a.len() {
        let y = if i < b.len() { b[i] } else { 0 };
        let (s1, c1) = a[i].overflowing_add(y);
        let (s2, c2) = s1.overflowing_add(carry);
        r.push(s2);
        carry = (c1 | c2) as u64;
    }
    if carry != 0 {
        r.push(carry);
    }
    r
}

/// a >= b であること
pub(crate) fn sub_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut r = Vec::with_capacity(a.len());
    let mut borrow = 0u64;
    for i in 0..a.len() {
        let y = if i < b.len() { b[i] } else { 0 };
        let (d1, b1) = a[i].overflowing_sub(y);
        let (d2, b2) = d1.overflowing_sub(borrow);
        r.push(d2);
        borrow = (b1 | b2) as u64;
    }
    trim(&mut r);
    r
}

pub(crate) fn mul_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut r = vec![0u64; a.len() + b.len()];
    for i in 0..a.len() {
        let mut carry = 0u128;
        let x = a[i] as u128;
        for j in 0..b.len() {
            let t = x * b[j] as u128 + r[i + j] as u128 + carry;
            r[i + j] = t as u64;
            carry = t >> 64;
        }
        r[i + b.len()] = carry as u64;
    }
    trim(&mut r);
    r
}

/// a = a * m + add
pub(crate) fn mul_small_add(a: &mut Vec<u64>, m: u64, add: u64) {
    let mut carry = add as u128;
    for x in a.iter_mut() {
        let t = *x as u128 * m as u128 + carry;
        *x = t as u64;
        carry = t >> 64;
    }
    if carry != 0 {
        a.push(carry as u64);
    }
}

/// (商, 余り)
pub(crate) fn divrem_small(a: &[u64], d: u64) -> (Vec<u64>, u64) {
    let mut q = vec![0u64; a.len()];
    let mut rem = 0u128;
    for i in (0..a.len()).rev() {
        let cur = (rem << 64) | a[i] as u128;
        q[i] = (cur / d as u128) as u64;
        rem = cur % d as u128;
    }
    trim(&mut q);
    (q, rem as u64)
}

pub(crate) fn bit_len(a: &[u64]) -> usize {
    match a.last() {
        None => 0,
        Some(&t) => a.len() * 64 - t.leading_zeros() as usize,
    }
}

pub(crate) fn shl_mag(a: &[u64], n: usize) -> Vec<u64> {
    if a.is_empty() {
        return Vec::new();
    }
    let (limbs, bits) = (n / 64, (n % 64) as u32);
    let mut r = vec![0u64; limbs];
    if bits == 0 {
        r.extend_from_slice(a);
    } else {
        let mut carry = 0u64;
        for &x in a {
            r.push(x << bits | carry);
            carry = x >> (64 - bits);
        }
        if carry != 0 {
            r.push(carry);
        }
    }
    r
}

pub(crate) fn shr_mag(a: &[u64], n: usize) -> Vec<u64> {
    let (limbs, bits) = (n / 64, (n % 64) as u32);
    if limbs >= a.len() {
        return Vec::new();
    }
    let src = &a[limbs..];
    let mut r = Vec::with_capacity(src.len());
    for i in 0..src.len() {
        let lo = src[i] >> bits;
        let hi = if bits != 0 && i + 1 < src.len() { src[i + 1] << (64 - bits) } else { 0 };
        r.push(lo | hi);
    }
    trim(&mut r);
    r
}

/// Knuth の算法 D
pub(crate) fn divrem_mag(a: &[u64], b: &[u64]) -> (Vec<u64>, Vec<u64>) {
    if cmp_mag(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if b.len() == 1 {
        let (q, r) = divrem_small(a, b[0]);
        return (q, if r == 0 { Vec::new() } else { vec![r] });
    }
    let s = b[b.len() - 1].leading_zeros() as usize;
    let v = {
        let mut t = shl_mag(b, s);
        t.truncate(b.len());
        t
    };
    let mut u = shl_mag(a, s);
    u.resize(a.len() + 1, 0);
    let n = v.len();
    let m = u.len() - n - 1;
    let mut q = vec![0u64; m + 1];
    let base: u128 = 1 << 64;
    for j in (0..=m).rev() {
        let num = ((u[j + n] as u128) << 64) | u[j + n - 1] as u128;
        let mut qhat = num / v[n - 1] as u128;
        let mut rhat = num % v[n - 1] as u128;
        while qhat >= base || qhat * v[n - 2] as u128 > ((rhat << 64) | u[j + n - 2] as u128) {
            qhat -= 1;
            rhat += v[n - 1] as u128;
            if rhat >= base {
                break;
            }
        }
        let mut k = 0u64;
        let mut borrow = 0u64;
        for i in 0..n {
            let p = qhat * v[i] as u128 + k as u128;
            k = (p >> 64) as u64;
            let (d1, b1) = u[i + j].overflowing_sub(p as u64);
            let (d2, b2) = d1.overflowing_sub(borrow);
            u[i + j] = d2;
            borrow = (b1 | b2) as u64;
        }
        let (d1, b1) = u[j + n].overflowing_sub(k);
        let (d2, b2) = d1.overflowing_sub(borrow);
        u[j + n] = d2;
        if b1 | b2 {
            qhat -= 1;
            let mut carry = 0u128;
            for i in 0..n {
                let t = u[i + j] as u128 + v[i] as u128 + carry;
                u[i + j] = t as u64;
                carry = t >> 64;
            }
            u[j + n] = u[j + n].wrapping_add(carry as u64);
        }
        q[j] = qhat as u64;
    }
    trim(&mut q);
    u.truncate(n);
    trim(&mut u);
    let r = shr_mag(&u, s);
    (q, r)
}

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// 大きさを radix 進の文字列に（符号なし、0 は "0"）
pub(crate) fn mag_to_radix(a: &[u64], radix: u32) -> Vec<u8> {
    if a.is_empty() {
        return vec![b'0'];
    }
    let mut out: Vec<u8> = Vec::new();
    if radix.is_power_of_two() {
        let bits = radix.trailing_zeros() as usize;
        let total = bit_len(a);
        let mut pos = 0;
        while pos < total {
            let mut d = 0u32;
            for k in 0..bits {
                let p = pos + k;
                if p < total && (a[p / 64] >> (p % 64)) & 1 == 1 {
                    d |= 1 << k;
                }
            }
            out.push(DIGITS[d as usize]);
            pos += bits;
        }
        while out.len() > 1 && out.last() == Some(&b'0') {
            out.pop();
        }
        out.reverse();
        return out;
    }
    // radix^k が u64 に収まる最大の k
    let mut chunk = radix as u64;
    let mut k = 1;
    while let Some(n) = chunk.checked_mul(radix as u64) {
        chunk = n;
        k += 1;
    }
    let mut cur = a.to_vec();
    while !cur.is_empty() {
        let (q, mut r) = divrem_small(&cur, chunk);
        cur = q;
        for _ in 0..k {
            out.push(DIGITS[(r % radix as u64) as usize]);
            r /= radix as u64;
            if cur.is_empty() && r == 0 {
                break;
            }
        }
    }
    while out.len() > 1 && out.last() == Some(&b'0') {
        out.pop();
    }
    out.reverse();
    out
}

/// radix 進の数字の並び（検証済み）から大きさを作る
pub(crate) fn mag_from_digits(digits: &[u8], radix: u32) -> Vec<u64> {
    let mut chunk = radix as u64;
    let mut k = 1;
    while let Some(n) = chunk.checked_mul(radix as u64) {
        chunk = n;
        k += 1;
    }
    let mut r: Vec<u64> = Vec::new();
    let mut i = 0;
    while i < digits.len() {
        let end = (i + k).min(digits.len());
        let mut m = 1u64;
        let mut v = 0u64;
        for &d in &digits[i..end] {
            v = v * radix as u64 + (d as char).to_digit(radix).unwrap() as u64;
            m *= radix as u64;
        }
        mul_small_add(&mut r, m, v);
        i = end;
    }
    trim(&mut r);
    r
}

/// 大きさを f64 に（最近接偶数丸め）
pub(crate) fn mag_to_f64(a: &[u64]) -> f64 {
    let l = bit_len(a);
    if l <= 64 {
        return if a.is_empty() { 0.0 } else { a[0] as f64 };
    }
    if l > 1024 {
        return f64::INFINITY;
    }
    let top = shr_mag(a, l - 64);
    let mut t = top[0];
    // 下位に 1 があれば最下位ビットに印を付ける（64 ビットは 53 + 2 より十分広い）
    let low_zero = {
        let shift = l - 64;
        let (limbs, bits) = (shift / 64, shift % 64);
        a[..limbs].iter().all(|&x| x == 0) && (bits == 0 || a[limbs] & ((1u64 << bits) - 1) == 0)
    };
    if !low_zero {
        t |= 1;
    }
    libm::ldexp(t as f64, (l - 64) as i32)
}

// ---- 符号つき ----

#[derive(Clone, Debug)]
pub struct Big {
    pub neg: bool,
    pub mag: Vec<u64>,
}

impl Big {
    pub fn zero() -> Big {
        Big { neg: false, mag: Vec::new() }
    }
    pub fn new(neg: bool, mut mag: Vec<u64>) -> Big {
        trim(&mut mag);
        let neg = neg && !mag.is_empty();
        Big { neg, mag }
    }
    pub fn from_i64(x: i64) -> Big {
        Big::new(x < 0, vec![x.unsigned_abs()])
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn from_f64(x: f64) -> Big {
        // x は整数の値の有限な数
        let bits = x.to_bits();
        let exp = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & ((1u64 << 52) - 1);
        if exp == 0 {
            return Big::zero();
        }
        let mant = frac | 1 << 52;
        let shift = exp - 1075;
        let mag = if shift >= 0 { shl_mag(&[mant], shift as usize) } else { vec![mant >> (-shift).min(63)] };
        Big::new(x < 0.0, mag)
    }
    pub fn to_f64(&self) -> f64 {
        let m = mag_to_f64(&self.mag);
        if self.neg { -m } else { m }
    }
    pub fn cmp(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
    pub fn negated(&self) -> Big {
        Big::new(!self.neg, self.mag.clone())
    }
    pub fn add(&self, o: &Big) -> Big {
        if self.neg == o.neg {
            return Big::new(self.neg, add_mag(&self.mag, &o.mag));
        }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Equal => Big::zero(),
            Ordering::Greater => Big::new(self.neg, sub_mag(&self.mag, &o.mag)),
            Ordering::Less => Big::new(o.neg, sub_mag(&o.mag, &self.mag)),
        }
    }
    pub fn sub(&self, o: &Big) -> Big {
        self.add(&o.negated())
    }
    pub fn mul(&self, o: &Big) -> Big {
        Big::new(self.neg != o.neg, mul_mag(&self.mag, &o.mag))
    }
    /// 0 で割らないこと
    pub fn divrem(&self, o: &Big) -> (Big, Big) {
        let (q, r) = divrem_mag(&self.mag, &o.mag);
        (Big::new(self.neg != o.neg, q), Big::new(self.neg, r))
    }
    /// 2 の補数で n 個の limb に
    fn twos(&self, n: usize) -> Vec<u64> {
        let mut v = self.mag.clone();
        v.resize(n, 0);
        if self.neg {
            for x in v.iter_mut() {
                *x = !*x;
            }
            for x in v.iter_mut() {
                let (s, c) = x.overflowing_add(1);
                *x = s;
                if !c {
                    break;
                }
            }
        }
        v
    }
    fn from_twos(mut v: Vec<u64>) -> Big {
        let neg = v.last().is_some_and(|&t| t >> 63 == 1);
        if neg {
            for x in v.iter_mut() {
                *x = !*x;
            }
            for x in v.iter_mut() {
                let (s, c) = x.overflowing_add(1);
                *x = s;
                if !c {
                    break;
                }
            }
        }
        Big::new(neg, v)
    }
    pub fn bitop(&self, o: &Big, op: Op) -> Big {
        let n = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (self.twos(n), o.twos(n));
        let r: Vec<u64> = a
            .iter()
            .zip(b.iter())
            .map(|(&x, &y)| match op {
                Op::BitAnd => x & y,
                Op::BitOr => x | y,
                _ => x ^ y,
            })
            .collect();
        Big::from_twos(r)
    }
    /// 算術右シフト（負の数は切り下げ）
    pub fn shr(&self, n: usize) -> Big {
        if self.neg {
            let m1 = sub_mag(&self.mag, &[1]);
            let r = shr_mag(&m1, n);
            Big::new(true, add_mag(&r, &[1]))
        } else {
            Big::new(false, shr_mag(&self.mag, n))
        }
    }
    pub fn shl(&self, n: usize) -> Big {
        Big::new(self.neg, shl_mag(&self.mag, n))
    }
    pub fn to_radix_string(&self, radix: u32) -> Vec<u8> {
        let mut d = mag_to_radix(&self.mag, radix);
        if self.neg {
            d.insert(0, b'-');
        }
        d
    }
}

fn read(vm: &Vm, v: Value) -> Big {
    let w = vm.heap.r32(v.off() + 4);
    let n = (w & 0x7fff_ffff) as usize;
    let neg = w >> 31 != 0;
    let mut mag = Vec::with_capacity(n);
    for i in 0..n {
        let b = vm.heap.bytes(v.off() + 8 + 8 * i as u32, 8);
        mag.push(u64::from_le_bytes(b.try_into().unwrap()));
    }
    Big { neg, mag }
}

pub fn make(vm: &mut Vm, b: &Big) -> Value {
    let n = b.mag.len();
    let cell = vm.alloc(8 + 8 * n, header(Kind::BigInt, 0));
    vm.heap.w32(cell.off() + 4, n as u32 | (b.neg as u32) << 31);
    for (i, &x) in b.mag.iter().enumerate() {
        vm.heap.bytes_mut(cell.off() + 8 + 8 * i as u32, 8).copy_from_slice(&x.to_le_bytes());
    }
    cell
}

#[inline]
fn is_big(vm: &Vm, v: Value) -> bool {
    v.is_ref() && vm.heap.kind(v) == Kind::BigInt
}

pub fn from_i64(vm: &mut Vm, x: i64) -> Value {
    if x == 0 {
        let cell = vm.alloc(8, header(Kind::BigInt, 0));
        vm.heap.w32(cell.off() + 4, 0);
        return cell;
    }
    let cell = vm.alloc(16, header(Kind::BigInt, 0));
    vm.heap.w32(cell.off() + 4, 1 | ((x < 0) as u32) << 31);
    vm.heap.bytes_mut(cell.off() + 8, 8).copy_from_slice(&x.unsigned_abs().to_le_bytes());
    cell
}

pub fn from_u64(vm: &mut Vm, x: u64) -> Value {
    let b = Big::new(false, vec![x]);
    make(vm, &b)
}

/// 下位 64 ビット（2 の補数）
/// 128 ビットに収まれば、その値
pub fn to_i128(vm: &Vm, v: Value) -> Option<i128> {
    let b = read(vm, v);
    if b.mag.len() > 1 {
        return None;
    }
    let m = b.mag.first().copied().unwrap_or(0) as i128;
    Some(if b.neg { -m } else { m })
}

/// 128 ビットに収まれば、その値（2 本の桁まで読む）
pub fn to_i128_wide(vm: &Vm, v: Value) -> Option<i128> {
    let b = read(vm, v);
    if b.mag.len() > 2 {
        return None;
    }
    let lo = b.mag.first().copied().unwrap_or(0) as u128;
    let hi = b.mag.get(1).copied().unwrap_or(0) as u128;
    let m = hi << 64 | lo;
    if m > i128::MAX as u128 {
        return None;
    }
    Some(if b.neg { -(m as i128) } else { m as i128 })
}

pub fn from_i128(vm: &mut Vm, x: i128) -> Value {
    let m = x.unsigned_abs();
    let (lo, hi) = (m as u64, (m >> 64) as u64);
    let mut mag = vec![lo];
    if hi != 0 {
        mag.push(hi);
    }
    make(vm, &Big::new(x < 0, mag))
}

pub fn to_u64_wrapping(vm: &Vm, v: Value) -> u64 {
    let b = read(vm, v);
    let lo = b.mag.first().copied().unwrap_or(0);
    if b.neg { lo.wrapping_neg() } else { lo }
}

pub fn to_i64_wrapping(vm: &Vm, v: Value) -> i64 {
    to_u64_wrapping(vm, v) as i64
}

pub fn to_f64(vm: &Vm, v: Value) -> f64 {
    read(vm, v).to_f64()
}

pub fn is_zero(vm: &Vm, v: Value) -> bool {
    vm.heap.r32(v.off() + 4) & 0x7fff_ffff == 0
}

pub fn to_string(vm: &mut Vm, v: Value, radix: u32) -> Value {
    let b = read(vm, v);
    let d = b.to_radix_string(radix);
    vm.new_latin1(&d)
}

pub fn cmp(vm: &mut Vm, a: Value, b: Value) -> Ordering {
    read(vm, a).cmp(&read(vm, b))
}

pub fn cmp_f64(vm: &mut Vm, a: Value, n: f64) -> Option<Ordering> {
    let x = read(vm, a);
    cmp_big_f64(&x, n)
}

fn cmp_big_f64(x: &Big, n: f64) -> Option<Ordering> {
    if n.is_nan() {
        return None;
    }
    if n == f64::INFINITY {
        return Some(Ordering::Less);
    }
    if n == f64::NEG_INFINITY {
        return Some(Ordering::Greater);
    }
    let t = libm::trunc(n);
    let c = x.cmp(&Big::from_f64(t));
    if c != Ordering::Equal {
        return Some(c);
    }
    let frac = n - t;
    Some(if frac > 0.0 {
        Ordering::Less
    } else if frac < 0.0 {
        Ordering::Greater
    } else {
        Ordering::Equal
    })
}

fn is_ws(c: u16) -> bool {
    crate::string::is_js_space(c) || c == 0x0a || c == 0x0d
}

/// StringToBigInt。文字列として正しくなければ None
pub fn from_string(vm: &mut Vm, s: Value) -> Option<Value> {
    let c = vm.chars(s);
    let n = c.len();
    let (mut a, mut b) = (0, n);
    while a < b && is_ws(c.at(a)) {
        a += 1;
    }
    while b > a && is_ws(c.at(b - 1)) {
        b -= 1;
    }
    let mut t: Vec<u8> = Vec::with_capacity(b - a);
    for i in a..b {
        let ch = c.at(i);
        if ch > 127 {
            return None;
        }
        t.push(ch as u8);
    }
    let big = parse_big(&t, false)?;
    Some(make(vm, &big))
}

/// 文字列から。literal のときは _ を許し、符号を許さない
fn parse_big(t: &[u8], literal: bool) -> Option<Big> {
    if t.is_empty() {
        return if literal { None } else { Some(Big::zero()) };
    }
    let (radix, body, neg) = if t.len() > 2 && t[0] == b'0' && matches!(t[1], b'x' | b'X' | b'o' | b'O' | b'b' | b'B') {
        let r = match t[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            _ => 2,
        };
        (r, &t[2..], false)
    } else {
        match t[0] {
            b'-' if !literal => (10, &t[1..], true),
            b'+' if !literal => (10, &t[1..], false),
            _ => (10, t, false),
        }
    };
    if body.is_empty() {
        return None;
    }
    let mut digits: Vec<u8> = Vec::with_capacity(body.len());
    for &d in body {
        if d == b'_' && literal {
            continue;
        }
        if !(d as char).is_digit(radix) {
            return None;
        }
        digits.push(d);
    }
    Some(Big::new(neg, mag_from_digits(&digits, radix)))
}

/// 数値リテラルの文字列（0x/0o/0b と _ を含みうる）
pub fn parse_decimal(vm: &mut Vm, digits: &str) -> Value {
    let t = digits.strip_suffix('n').unwrap_or(digits);
    let big = parse_big(t.as_bytes(), true).unwrap_or_else(Big::zero);
    make(vm, &big)
}

/// 比較演算の BigInt 側。a < b（どちらかが BigInt）
pub fn less_than(vm: &mut Vm, a: Value, b: Value) -> R<Option<bool>> {
    // 文字列は BigInt に直して比べる（直せなければ undefined）
    let (a_big, b_big) = (is_big(vm, a), is_big(vm, b));
    if a_big && b_big {
        return Ok(Some(read(vm, a).cmp(&read(vm, b)) == Ordering::Less));
    }
    if a_big {
        let x = read(vm, a);
        if vm.is_string(b) {
            return Ok(match from_string(vm, b) {
                Some(y) => Some(x.cmp(&read(vm, y)) == Ordering::Less),
                None => None,
            });
        }
        let n = vm.to_number(b)?;
        return Ok(cmp_big_f64(&x, n).map(|o| o == Ordering::Less));
    }
    let y = read(vm, b);
    if vm.is_string(a) {
        return Ok(match from_string(vm, a) {
            Some(x) => Some(read(vm, x).cmp(&y) == Ordering::Less),
            None => None,
        });
    }
    let n = vm.to_number(a)?;
    // n < y  ⇔  y > n
    Ok(cmp_big_f64(&y, n).map(|o| o == Ordering::Greater))
}

fn size_error(vm: &mut Vm) -> Value {
    vm.range_error("Maximum BigInt size exceeded")
}

pub fn arith(vm: &mut Vm, op: Op, a: Value, b: Value) -> R<Value> {
    if !is_big(vm, a) || !is_big(vm, b) {
        return Err(vm.type_error("Cannot mix BigInt and other types, use explicit conversions"));
    }
    if op == Op::UShr {
        return Err(vm.type_error("BigInts have no unsigned right shift, use >> instead"));
    }
    // 64 ビットに収まる足し引き・掛け算の速い道
    let x = read(vm, a);
    let y = read(vm, b);
    let r = match op {
        Op::Add => x.add(&y),
        Op::Sub => x.sub(&y),
        Op::Mul => {
            if bit_len(&x.mag) + bit_len(&y.mag) > MAX_BITS {
                return Err(size_error(vm));
            }
            x.mul(&y)
        }
        Op::Div | Op::Mod => {
            if y.is_zero() {
                return Err(vm.range_error("Division by zero"));
            }
            let (q, m) = x.divrem(&y);
            if op == Op::Div { q } else { m }
        }
        Op::Exp => {
            if y.neg {
                return Err(vm.range_error("Exponent must be non-negative"));
            }
            if y.is_zero() {
                Big::from_i64(1)
            } else if x.is_zero() {
                Big::zero()
            } else if x.mag.len() == 1 && x.mag[0] == 1 {
                // ±1
                if x.neg && y.mag[0] & 1 == 1 { Big::from_i64(-1) } else { Big::from_i64(1) }
            } else {
                if y.mag.len() > 1 || (bit_len(&x.mag) as u128 - 1) * y.mag[0] as u128 > MAX_BITS as u128 {
                    return Err(size_error(vm));
                }
                pow(&x, y.mag[0])
            }
        }
        Op::BitAnd | Op::BitOr | Op::BitXor => x.bitop(&y, op),
        Op::Shl | Op::Shr => {
            let left = (op == Op::Shl) != y.neg;
            let amount = if y.mag.len() > 1 { None } else { Some(y.mag.first().copied().unwrap_or(0) as usize) };
            if left {
                match amount {
                    _ if x.is_zero() => Big::zero(),
                    Some(n) if n + bit_len(&x.mag) <= MAX_BITS => x.shl(n),
                    _ => return Err(size_error(vm)),
                }
            } else {
                match amount {
                    Some(n) => x.shr(n),
                    None => {
                        if x.neg { Big::from_i64(-1) } else { Big::zero() }
                    }
                }
            }
        }
        _ => return Err(vm.type_error("BigInt operation not supported")),
    };
    Ok(make(vm, &r))
}

fn pow(x: &Big, mut e: u64) -> Big {
    let neg = x.neg && e & 1 == 1;
    let mut base = x.mag.clone();
    let mut r: Vec<u64> = vec![1];
    while e > 0 {
        if e & 1 == 1 {
            r = mul_mag(&r, &base);
        }
        e >>= 1;
        if e > 0 {
            base = mul_mag(&base, &base);
        }
    }
    Big::new(neg, r)
}

pub fn negate(vm: &mut Vm, x: Value) -> Value {
    let b = read(vm, x).negated();
    make(vm, &b)
}

pub fn bit_not(vm: &mut Vm, x: Value) -> Value {
    // ~x = -x - 1
    let b = read(vm, x);
    let r = b.negated().sub(&Big::from_i64(1));
    make(vm, &r)
}

// ---- ToBigInt など ----

fn number_text(x: f64) -> String {
    let mut s = String::new();
    crate::string::number_to_string(x, &mut s);
    s
}

/// ToBigInt
pub fn to_bigint(vm: &mut Vm, v: Value) -> R<Value> {
    let p = vm.to_primitive(v, Hint::Number)?;
    if is_big(vm, p) {
        return Ok(p);
    }
    if p == Value::TRUE {
        return Ok(from_i64(vm, 1));
    }
    if p == Value::FALSE {
        return Ok(from_i64(vm, 0));
    }
    if vm.is_string(p) {
        return match from_string(vm, p) {
            Some(b) => Ok(b),
            None => {
                let t = vm.to_rust(p);
                Err(vm.syntax_error(&alloc::format!("Cannot convert {} to a BigInt", t)))
            }
        };
    }
    let d = if p.is_ref() && vm.is_symbol(p) {
        String::from("Symbol()")
    } else if vm.is_number(p) {
        number_text(vm.num(p))
    } else {
        let t = vm.to_string(p)?;
        vm.to_rust(t)
    };
    Err(vm.type_error(&alloc::format!("Cannot convert {} to a BigInt", d)))
}

fn bigint_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this == Value::HOLE || vm.native_new_target != Value::UNDEFINED {
        return Err(vm.type_error("BigInt is not a constructor"));
    }
    let v = arg(args, 0);
    let p = vm.to_primitive(v, Hint::Number)?;
    if vm.is_number(p) {
        let x = vm.num(p);
        if x != libm::trunc(x) || !x.is_finite() {
            let m = alloc::format!(
                "The number {} cannot be converted to a BigInt because it is not an integer",
                number_text(x)
            );
            return Err(vm.range_error(&m));
        }
        let b = Big::from_f64(x);
        return Ok(make(vm, &b));
    }
    to_bigint(vm, p)
}

/// 2^bits で割った余り（0 以上）にして符号なしの値にする
fn wrap_unsigned(vm: &mut Vm, x: &Big, bits: usize) -> R<Big> {
    if !x.neg {
        if bit_len(&x.mag) <= bits {
            return Ok(x.clone());
        }
        let mut m = x.mag.clone();
        m.truncate(bits.div_ceil(64));
        if bits % 64 != 0 {
            if let Some(t) = m.last_mut() {
                *t &= (1u64 << (bits % 64)) - 1;
            }
        }
        return Ok(Big::new(false, m));
    }
    if bits > MAX_BITS {
        return Err(size_error(vm));
    }
    // 2^bits - (|x| mod 2^bits)
    let low = {
        let mut m = x.mag.clone();
        m.truncate(bits.div_ceil(64));
        if bits % 64 != 0 {
            if let Some(t) = m.last_mut() {
                *t &= (1u64 << (bits % 64)) - 1;
            }
        }
        trim(&mut m);
        m
    };
    if low.is_empty() {
        return Ok(Big::zero());
    }
    let pow = shl_mag(&[1], bits);
    Ok(Big::new(false, sub_mag(&pow, &low)))
}

fn bits_arg(vm: &mut Vm, v: Value) -> R<usize> {
    if v == Value::UNDEFINED {
        return Ok(0);
    }
    let n = vm.to_integer_or_infinity(v)?;
    if !(0.0..=9007199254740991.0).contains(&n) {
        return Err(vm.range_error("Invalid value: not (convertible to) a safe integer"));
    }
    Ok(n as usize)
}

fn as_uint_n(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let bits = bits_arg(vm, arg(args, 0))?;
    let b = to_bigint(vm, arg(args, 1))?;
    let x = read(vm, b);
    let r = wrap_unsigned(vm, &x, bits)?;
    Ok(make(vm, &r))
}

fn as_int_n(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let bits = bits_arg(vm, arg(args, 0))?;
    let b = to_bigint(vm, arg(args, 1))?;
    let x = read(vm, b);
    if bits == 0 {
        return Ok(make(vm, &Big::zero()));
    }
    let u = wrap_unsigned(vm, &x, bits)?;
    // u >= 2^(bits-1) なら u - 2^bits
    let r = if bit_len(&u.mag) == bits {
        let pow = Big::new(false, shl_mag(&[1], bits));
        u.sub(&pow)
    } else {
        u
    };
    Ok(make(vm, &r))
}

fn this_bigint(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if is_big(vm, this) {
        return Ok(this);
    }
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Primitive {
        let v = vm.fixed(this, 0);
        if is_big(vm, v) {
            return Ok(v);
        }
    }
    Err(vm.type_error(&alloc::format!("BigInt.prototype.{} requires that 'this' be a BigInt", what)))
}

fn proto_to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_bigint(vm, this, "toString")?;
    let r = arg(args, 0);
    let radix = if r == Value::UNDEFINED { 10.0 } else { vm.to_integer_or_infinity(r)? };
    if !(2.0..=36.0).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    Ok(to_string(vm, x, radix as u32))
}

fn proto_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_bigint(vm, this, "valueOf")
}

fn to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_bigint(vm, this, "toLocaleString")?;
    let s = to_string(vm, x, 10);
    let t = vm.to_rust(s);
    let d = super::intl::numfmt::Dec::parse(&t).unwrap_or_else(super::intl::numfmt::Dec::zero);
    super::intl::numfmt::to_locale_string(vm, d, arg(args, 0), arg(args, 1))
}
