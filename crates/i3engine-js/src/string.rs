//! 文字列。Latin1 で収まれば 1 バイト、そうでなければ UTF-16。連結はロープにして、読むときに平らにする
//!
//! ```text
//! Str1 / Str2: [h][len][hash][文字...]
//! Cons:        [h][len][hash][left][right]（平らにしたら left が平らな文字列、right は空）
//! ```
//! hash が 0 ならまだ計算していない。キーとして使う文字列はすべて intern する（同じ内容なら同じセル）

use crate::heap::{Kind, header};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec::Vec;

/// フラグ: intern 済み
pub const INTERNED: u32 = 1;
/// フラグ: 配列の添字（"0"〜"1073741823"）。hash の代わりに添字の値を持つ
pub const INDEX: u32 = 2;

/// 文字列の中身を借りる
pub enum Chars<'a> {
    Latin1(&'a [u8]),
    Utf16(&'a [u16]),
}

impl<'a> Chars<'a> {
    /// a..b の部分
    pub fn part(&self, a: usize, b: usize) -> Chars<'a> {
        match *self {
            Chars::Latin1(x) => Chars::Latin1(&x[a..b]),
            Chars::Utf16(x) => Chars::Utf16(&x[a..b]),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Chars::Latin1(b) => b.len(),
            Chars::Utf16(u) => u.len(),
        }
    }
    #[inline]
    pub fn at(&self, i: usize) -> u16 {
        match self {
            Chars::Latin1(b) => b[i] as u16,
            Chars::Utf16(u) => u[i],
        }
    }
    pub fn to_vec(&self) -> Vec<u16> {
        match self {
            Chars::Latin1(b) => b.iter().map(|&c| c as u16).collect(),
            Chars::Utf16(u) => u.to_vec(),
        }
    }
    pub fn eq(&self, other: &Chars) -> bool {
        match (self, other) {
            (Chars::Latin1(a), Chars::Latin1(b)) => a == b,
            (Chars::Utf16(a), Chars::Utf16(b)) => a == b,
            _ => self.len() == other.len() && (0..self.len()).all(|i| self.at(i) == other.at(i)),
        }
    }
}

/// FNV-1a を UTF-16 のコード単位で回す（1 バイトと 2 バイトで同じ値になる）
pub fn hash_chars(c: &Chars) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    match c {
        Chars::Latin1(b) => {
            for &x in b.iter() {
                h = (h ^ x as u32).wrapping_mul(0x0100_0193);
            }
        }
        Chars::Utf16(u) => {
            for &x in u.iter() {
                h = (h ^ x as u32).wrapping_mul(0x0100_0193);
            }
        }
    }
    if h == 0 { 1 } else { h }
}

/// Smi に収まらない配列の添字（2^30 .. 2^32-2）
pub fn big_array_index(c: &Chars) -> Option<u32> {
    let n = c.len();
    if n != 10 || c.at(0) == b'0' as u16 {
        return None;
    }
    let mut v: u64 = 0;
    for i in 0..n {
        let d = c.at(i).wrapping_sub(b'0' as u16);
        if d > 9 {
            return None;
        }
        v = v * 10 + d as u64;
    }
    (v > crate::value::SMI_MAX as u64 && v < u32::MAX as u64).then_some(v as u32)
}

/// 配列の添字か（先頭の 0 なし、Smi に収まる）
pub fn array_index(c: &Chars) -> Option<u32> {
    let n = c.len();
    if n == 0 || n > 10 {
        return None;
    }
    let first = c.at(0);
    if first == b'0' as u16 {
        return (n == 1).then_some(0);
    }
    let mut v: u64 = 0;
    for i in 0..n {
        let d = c.at(i).wrapping_sub(b'0' as u16);
        if d > 9 {
            return None;
        }
        v = v * 10 + d as u64;
    }
    (v <= crate::value::SMI_MAX as u64).then_some(v as u32)
}

impl Vm {
    pub fn is_string(&self, v: Value) -> bool {
        v.is_ref() && matches!(self.heap.kind(v), Kind::Str1 | Kind::Str2 | Kind::Cons)
    }

    #[inline]
    pub fn str_len(&self, s: Value) -> usize {
        self.heap.r32(s.off() + 4) as usize
    }

    /// 1 バイトの文字列を確保する（中身は呼び出し側が書く）
    pub fn alloc_str1(&mut self, len: usize) -> Value {
        let s = self.alloc(12 + len, header(Kind::Str1, 0));
        self.heap.w32(s.off() + 4, len as u32);
        s
    }
    pub fn alloc_str2(&mut self, len: usize) -> Value {
        let s = self.alloc(12 + 2 * len, header(Kind::Str2, 0));
        self.heap.w32(s.off() + 4, len as u32);
        s
    }

    pub fn new_str(&mut self, text: &str) -> Value {
        if text.is_ascii() {
            let s = self.alloc_str1(text.len());
            self.heap.bytes_mut(s.off() + 12, text.len()).copy_from_slice(text.as_bytes());
            return s;
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        self.new_str16(&units)
    }

    pub fn new_str16(&mut self, units: &[u16]) -> Value {
        if units.iter().all(|&c| c < 256) {
            let s = self.alloc_str1(units.len());
            let out = self.heap.bytes_mut(s.off() + 12, units.len());
            for (o, &c) in out.iter_mut().zip(units) {
                *o = c as u8;
            }
            return s;
        }
        let s = self.alloc_str2(units.len());
        self.heap.u16s_mut(s.off() + 12, units.len()).copy_from_slice(units);
        s
    }

    pub fn new_latin1(&mut self, bytes: &[u8]) -> Value {
        let s = self.alloc_str1(bytes.len());
        self.heap.bytes_mut(s.off() + 12, bytes.len()).copy_from_slice(bytes);
        s
    }

    /// 平らにしてから中身を借りる
    pub fn chars(&mut self, s: Value) -> Chars<'_> {
        let s = self.flatten(s);
        self.flat_chars(s)
    }

    /// 平らな文字列の中身
    pub fn flat_chars(&self, s: Value) -> Chars<'_> {
        let len = self.str_len(s);
        match self.heap.kind(s) {
            Kind::Str1 => Chars::Latin1(self.heap.bytes(s.off() + 12, len)),
            Kind::Str2 => Chars::Utf16(self.heap.u16s(s.off() + 12, len)),
            _ => {
                let left = self.heap.rv(s.off() + 12);
                self.flat_chars(left)
            }
        }
    }

    /// ロープなら平らにする。結果は平らな文字列（Str1 か Str2）
    pub fn flatten(&mut self, s: Value) -> Value {
        if self.heap.kind(s) != Kind::Cons {
            return s;
        }
        let right = self.heap.rv(s.off() + 16);
        if right.0 == 0 {
            return self.heap.rv(s.off() + 12);
        }
        let len = self.str_len(s);
        let wide = self.is_wide(s);
        let flat = if wide { self.alloc_str2(len) } else { self.alloc_str1(len) };
        // 再帰せず、右から積んでいく
        let mut stack = alloc::vec![s];
        let mut pos = len;
        while let Some(t) = stack.pop() {
            match self.heap.kind(t) {
                Kind::Cons => {
                    let l = self.heap.rv(t.off() + 12);
                    let r = self.heap.rv(t.off() + 16);
                    if r.0 == 0 {
                        stack.push(l);
                    } else {
                        stack.push(l);
                        stack.push(r);
                    }
                }
                _ => {
                    let n = self.str_len(t);
                    pos -= n;
                    self.copy_into(flat, pos, t, wide);
                }
            }
        }
        self.heap.wv(s.off() + 12, flat);
        self.heap.w32(s.off() + 16, 0);
        flat
    }

    fn is_wide(&self, s: Value) -> bool {
        match self.heap.kind(s) {
            Kind::Str1 => false,
            Kind::Str2 => true,
            _ => {
                // Cons は作るときに幅を flags に持つ
                self.heap.flags(s) & 4 != 0
            }
        }
    }

    fn copy_into(&mut self, dst: Value, pos: usize, src: Value, wide: bool) {
        let n = self.str_len(src);
        let (d, s) = (dst.off() + 12, src.off() + 12);
        match (wide, self.heap.kind(src)) {
            (false, _) => unsafe {
                core::ptr::copy_nonoverlapping(self.heap.ptr(s), self.heap.ptr(d).add(pos), n);
            },
            (true, Kind::Str2) => unsafe {
                core::ptr::copy_nonoverlapping(self.heap.ptr(s), self.heap.ptr(d).add(pos * 2), n * 2);
            },
            (true, _) => {
                for i in 0..n {
                    let c = self.heap.bytes(s, n)[i] as u16;
                    self.heap.u16s_mut(d, pos + n)[pos + i] = c;
                }
            }
        }
    }

    pub fn concat(&mut self, a: Value, b: Value) -> Value {
        let (la, lb) = (self.str_len(a), self.str_len(b));
        if la == 0 {
            return b;
        }
        if lb == 0 {
            return a;
        }
        let len = la + lb;
        assert!(len < (1 << 30), "string too long");
        let wide = self.is_wide(a) || self.is_wide(b);
        if len < 13 {
            // 短いものはすぐ平らにする（ロープの方が大きい）
            let (fa, fb) = (self.flatten(a), self.flatten(b));
            let s = if wide { self.alloc_str2(len) } else { self.alloc_str1(len) };
            self.copy_into(s, 0, fa, wide);
            self.copy_into(s, la, fb, wide);
            return s;
        }
        let s = self.alloc(20, header(Kind::Cons, if wide { 4 } else { 0 }));
        self.heap.w32(s.off() + 4, len as u32);
        self.heap.wv(s.off() + 12, a);
        self.heap.wv(s.off() + 16, b);
        s
    }

    pub fn substring(&mut self, s: Value, from: usize, to: usize) -> Value {
        let s = self.flatten(s);
        let len = to - from;
        if from == 0 && to == self.str_len(s) {
            return s;
        }
        if len == 1 {
            let c = self.flat_chars(s).at(from);
            return self.char_string(c);
        }
        match self.heap.kind(s) {
            Kind::Str1 => {
                let t = self.alloc_str1(len);
                unsafe { core::ptr::copy_nonoverlapping(self.heap.ptr(s.off() + 12 + from as u32), self.heap.ptr(t.off() + 12), len) };
                t
            }
            _ => {
                let narrow = self.heap.u16s(s.off() + 12, to)[from..].iter().all(|&c| c < 256);
                if narrow {
                    let t = self.alloc_str1(len);
                    for i in 0..len {
                        let c = self.heap.u16s(s.off() + 12, to)[from + i] as u8;
                        self.heap.bytes_mut(t.off() + 12, len)[i] = c;
                    }
                    t
                } else {
                    let t = self.alloc_str2(len);
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            self.heap.ptr(s.off() + 12 + 2 * from as u32),
                            self.heap.ptr(t.off() + 12),
                            len * 2,
                        )
                    };
                    t
                }
            }
        }
    }

    /// 1 文字の文字列（Latin1 は使い回す）
    pub fn char_string(&mut self, c: u16) -> Value {
        if c < 256 {
            let cached = self.single_chars[c as usize];
            if cached.0 != 0 {
                return cached;
            }
            let s = self.new_latin1(&[c as u8]);
            let s = self.intern(s);
            self.single_chars[c as usize] = s;
            return s;
        }
        self.new_str16(&[c])
    }

    /// 内容のハッシュ（Map のキーなど）
    pub fn str_hash(&mut self, s: Value) -> u32 {
        if self.heap.flags(s) & INDEX != 0 {
            return StringTable::hash_of(&self.heap, s);
        }
        let h = self.heap.r32(s.off() + 8);
        if h != 0 {
            return h;
        }
        let flat = self.flatten(s);
        let h = hash_chars(&self.flat_chars(flat));
        self.heap.w32(s.off() + 8, h);
        if flat != s {
            self.heap.w32(flat.off() + 8, h);
        }
        h
    }

    pub fn str_eq(&mut self, a: Value, b: Value) -> bool {
        if a == b {
            return true;
        }
        if self.str_len(a) != self.str_len(b) {
            return false;
        }
        let (fa, fb) = (self.heap.flags(a), self.heap.flags(b));
        if fa & INTERNED != 0 && fb & INTERNED != 0 {
            return false;
        }
        let (a, b) = (self.flatten(a), self.flatten(b));
        // 添字の文字列は、hash の欄が添字なので比べない
        if (fa | fb) & INDEX == 0 {
            let (ha, hb) = (self.heap.r32(a.off() + 8), self.heap.r32(b.off() + 8));
            if ha != 0 && hb != 0 && ha != hb {
                return false;
            }
        }
        self.flat_chars(a).eq(&self.flat_chars(b))
    }

    pub fn str_cmp(&mut self, a: Value, b: Value) -> core::cmp::Ordering {
        let (a, b) = (self.flatten(a), self.flatten(b));
        let (ca, cb) = (self.flat_chars(a), self.flat_chars(b));
        let n = ca.len().min(cb.len());
        for i in 0..n {
            let (x, y) = (ca.at(i), cb.at(i));
            if x != y {
                return x.cmp(&y);
            }
        }
        ca.len().cmp(&cb.len())
    }

    pub fn str_eq_ascii(&mut self, s: Value, text: &str) -> bool {
        let c = self.chars(s);
        c.len() == text.len() && text.bytes().enumerate().all(|(i, b)| c.at(i) == b as u16)
    }

    /// Rust の文字列にする（単独のサロゲートは U+FFFD）
    pub fn to_rust(&mut self, s: Value) -> String {
        match self.chars(s) {
            Chars::Latin1(b) => b.iter().map(|&c| c as char).collect(),
            Chars::Utf16(u) => char::decode_utf16(u.iter().copied()).map(|r| r.unwrap_or('\u{fffd}')).collect(),
        }
    }

    // ---- intern ----

    /// 同じ内容の intern 済みの文字列を返す（なければ s を登録する）
    pub fn intern(&mut self, s: Value) -> Value {
        if self.heap.flags(s) & INTERNED != 0 {
            return s;
        }
        let s = self.flatten(s);
        if self.heap.flags(s) & INTERNED != 0 {
            return s;
        }
        let (hash, index) = {
            let c = self.flat_chars(s);
            (hash_chars(&c), array_index(&c))
        };
        if let Some(found) = self.strings.find(&self.heap, s, hash) {
            return found;
        }
        let (flags, h) = match index {
            Some(i) => (INTERNED | INDEX, i),
            None => (INTERNED, hash),
        };
        self.heap.set_flags(s, flags);
        // 添字の文字列は hash の欄に添字を持つので、表の位置は別に計算する
        self.heap.w32(s.off() + 8, h);
        self.strings.insert(&self.heap, s, hash);
        s
    }

    pub fn intern_str(&mut self, text: &str) -> Value {
        let s = self.new_str(text);
        self.intern(s)
    }

    /// キー（intern 済みの文字列）が Smi に収まらない配列の添字なら、その値
    pub fn big_index(&self, key: Value) -> Option<u32> {
        if !key.is_ref()
            || !matches!(self.heap.kind(key), Kind::Str1 | Kind::Str2)
            || self.heap.r32(key.off() + 4) != 10
        {
            return None;
        }
        let c = self.flat_chars(key);
        big_array_index(&c)
    }

    /// intern 済みの文字列が配列の添字なら、その値
    #[inline]
    pub fn index_of_key(&self, s: Value) -> Option<u32> {
        (self.heap.flags(s) & INDEX != 0).then(|| self.heap.r32(s.off() + 8))
    }
}

/// intern した文字列の表（弱い: GC で死んだものは消す）
pub struct StringTable {
    slots: Vec<u32>,
    count: usize,
    /// 消した跡の数
    removed: usize,
}

const TOMBSTONE: u32 = 2;

impl StringTable {
    pub fn new() -> StringTable {
        StringTable { slots: alloc::vec![0; 1024], count: 0, removed: 0 }
    }

    fn hash_of(heap: &crate::heap::Heap, s: Value) -> u32 {
        if heap.flags(s) & INDEX != 0 {
            // 添字は hash の欄が添字なので、計算し直す
            let len = heap.r32(s.off() + 4) as usize;
            let c = match heap.kind(s) {
                Kind::Str1 => Chars::Latin1(heap.bytes(s.off() + 12, len)),
                _ => Chars::Utf16(heap.u16s(s.off() + 12, len)),
            };
            hash_chars(&c)
        } else {
            heap.r32(s.off() + 8)
        }
    }

    fn find(&self, heap: &crate::heap::Heap, s: Value, hash: u32) -> Option<Value> {
        let mask = self.slots.len() - 1;
        let mut i = hash as usize & mask;
        let len = heap.r32(s.off() + 4) as usize;
        let want = match heap.kind(s) {
            Kind::Str1 => Chars::Latin1(heap.bytes(s.off() + 12, len)),
            _ => Chars::Utf16(heap.u16s(s.off() + 12, len)),
        };
        loop {
            let e = self.slots[i];
            if e == 0 {
                return None;
            }
            if e != TOMBSTONE {
                let t = Value(e);
                if heap.r32(t.off() + 4) as usize == len {
                    let have = match heap.kind(t) {
                        Kind::Str1 => Chars::Latin1(heap.bytes(t.off() + 12, len)),
                        _ => Chars::Utf16(heap.u16s(t.off() + 12, len)),
                    };
                    if have.eq(&want) {
                        return Some(t);
                    }
                }
            }
            i = (i + 1) & mask;
        }
    }

    fn insert(&mut self, heap: &crate::heap::Heap, s: Value, hash: u32) {
        if (self.count + self.removed + 1) * 2 > self.slots.len() {
            self.rehash(heap, (self.count * 4).next_power_of_two().max(1024));
        }
        let mask = self.slots.len() - 1;
        let mut i = hash as usize & mask;
        while self.slots[i] != 0 && self.slots[i] != TOMBSTONE {
            i = (i + 1) & mask;
        }
        self.removed -= (self.slots[i] == TOMBSTONE) as usize;
        self.slots[i] = s.0;
        self.count += 1;
    }

    fn rehash(&mut self, heap: &crate::heap::Heap, cap: usize) {
        let old = core::mem::replace(&mut self.slots, alloc::vec![0; cap]);
        (self.count, self.removed) = (0, 0);
        for e in old {
            if e != 0 && e != TOMBSTONE {
                let h = Self::hash_of(heap, Value(e));
                self.insert(heap, Value(e), h);
            }
        }
    }

    /// GC の印つけの後: 印のない文字列を消す
    pub fn prune(&mut self, heap: &crate::heap::Heap) {
        for e in self.slots.iter_mut() {
            if *e != 0 && *e != TOMBSTONE && !heap.is_marked(Value(*e)) {
                *e = TOMBSTONE;
                self.count -= 1;
                self.removed += 1;
            }
        }
        // 作り直すと、すべての文字列に触れる
        let cap = (self.count * 4).next_power_of_two().max(1024);
        if self.removed * 4 > self.slots.len() || cap * 2 < self.slots.len() {
            self.rehash(heap, cap);
        }
    }
}

// ---- 数と文字列の変換 ----

/// Number::toString(10)
pub fn number_to_string(x: f64, out: &mut String) {
    use core::fmt::Write;
    if x.is_nan() {
        out.push_str("NaN");
        return;
    }
    if x == 0.0 {
        out.push('0');
        return;
    }
    if x.is_infinite() {
        out.push_str(if x < 0.0 { "-Infinity" } else { "Infinity" });
        return;
    }
    if x < 0.0 {
        out.push('-');
    }
    let x = x.abs();
    if x < 9007199254740992.0 && x == (x as u64) as f64 {
        let _ = write!(out, "{}", x as u64);
        return;
    }
    // 最短で往復できる桁（Rust の {:e} はそれを出す）
    let mut buf = String::new();
    let _ = write!(buf, "{:e}", x);
    let (mant, exp) = buf.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..n - k {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..-n {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 >= 0 { '+' } else { '-' });
        let _ = write!(out, "{}", (n - 1).abs());
    }
}

pub fn is_js_space(c: u16) -> bool {
    matches!(
        c,
        0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f
            | 0x3000 | 0xfeff
    )
}

/// StringToNumber
pub fn string_to_number(c: &Chars) -> f64 {
    let n = c.len();
    let mut a = 0;
    let mut b = n;
    while a < b && is_js_space(c.at(a)) {
        a += 1;
    }
    while b > a && is_js_space(c.at(b - 1)) {
        b -= 1;
    }
    if a == b {
        return 0.0;
    }
    let mut s = String::with_capacity(b - a);
    for i in a..b {
        let ch = c.at(i);
        if ch > 127 {
            return f64::NAN;
        }
        s.push(ch as u8 as char);
    }
    let bytes = s.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'0' {
        let radix = match bytes[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut v = 0f64;
            for &d in &bytes[2..] {
                let Some(d) = (d as char).to_digit(radix) else { return f64::NAN };
                v = v * radix as f64 + d as f64;
            }
            return v;
        }
    }
    let (sign, body) = match bytes[0] {
        b'-' => (-1.0, &s[1..]),
        b'+' => (1.0, &s[1..]),
        _ => (1.0, &s[..]),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    if !valid_decimal(body.as_bytes()) {
        return f64::NAN;
    }
    sign * body.parse::<f64>().unwrap_or(f64::NAN)
}

/// StrUnsignedDecimalLiteral か（Rust の parse が受け付ける inf などを弾く）
fn valid_decimal(b: &[u8]) -> bool {
    let mut i = 0;
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == b.len()
}
