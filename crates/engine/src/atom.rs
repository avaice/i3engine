// タグ名・属性名を小さな整数（アトム）にする

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::atoms_gen::{BUCKET_BITS, DISP, KEYS, LENS, NAMES, SLOT_BITS, SLOTS, STATIC_COUNT};

/// 名前の番号。同じ `Atoms` の中では、同じ名前は必ず同じ番号になる
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Atom(pub(crate) u32);

impl Atom {
    /// 組み込みのアトムの文字列（ほかは空）
    pub fn builtin(self) -> &'static str {
        NAMES.get(self.0 as usize).copied().unwrap_or("")
    }

    /// 空の名前
    pub const EMPTY: Atom = Atom(0);

    /// あらかじめ番号が決まっている名前を引く（文書に関係なく使える）
    pub fn from_static(name: &str) -> Option<Atom> {
        let b = name.as_bytes();
        lookup_static(b, pack(b), hash(b))
    }

    /// あらかじめ番号が決まっている名前か
    pub fn is_static(self) -> bool {
        self.0 < STATIC_COUNT
    }

    pub fn as_u32(self) -> u32 {
        self.0
    }
}

/// 名前の先頭 8 バイトを 1 つの整数に詰める（リトルエンディアン）
#[inline]
pub(crate) fn pack(b: &[u8]) -> u64 {
    if let Some(head) = b.first_chunk::<8>() {
        return u64::from_le_bytes(*head);
    }
    let mut key = 0;
    for (i, &c) in b.iter().enumerate() {
        key |= (c as u64) << (i * 8);
    }
    key
}

// key は先頭 8 バイト、rest は 9 バイト目以降。tools/gen.py の name_hash と同じ計算にすること
#[inline]
fn hash_name(key: u64, len: usize, rest: &[u8]) -> u32 {
    let mut x = key ^ (len as u64).wrapping_mul(0xA24B_AED4_963E_E407);
    for &c in rest {
        x = (x ^ c as u64).wrapping_mul(0x0000_0100_0000_01B3);
    }
    (x.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as u32
}

pub(crate) fn hash(b: &[u8]) -> u32 {
    hash_name(pack(b), b.len(), b.get(8..).unwrap_or(&[]))
}

// 固定の表を引く。8 バイト以下の名前は、整数 1 つの比較で済む
#[inline]
fn lookup_static(name: &[u8], key: u64, h: u32) -> Option<Atom> {
    let d = DISP[(h & ((1 << BUCKET_BITS) - 1)) as usize] as u32;
    let slot = (h ^ d.wrapping_mul(0x9E37_79B1)).wrapping_mul(0x85EB_CA6B) >> (32 - SLOT_BITS);
    let id = SLOTS[slot as usize] as usize;
    if KEYS[id] == key && LENS[id] as usize == name.len() && (name.len() <= 8 || NAMES[id].as_bytes() == name) {
        Some(Atom(id as u32))
    } else {
        None
    }
}

const PROBE_LIMIT: usize = 16;
const MAX_ATOMS: u32 = 1 << 30; // 上位 2 ビットは名前空間に使う

/// 名前と番号の対応表。既知の名前は固定の表、未知の名前は解析中に登録する
pub struct Atoms {
    text: String,           // 登録した名前をつなげたもの
    spans: Vec<(u32, u32)>, // 登録した名前の位置と長さ
    table: Vec<u32>,        // 開番地法のハッシュ表（番号 + 1、空きは 0）
    // ハッシュ表で探索が長くなった名前の逃がし先（衝突を狙った入力への備え）
    overflow: BTreeMap<Box<[u8]>, u32>,
    recent: Box<[(u64, u32); 256]>, // 最近引いた短い名前（詰めた整数, 番号）
}

impl Atoms {
    pub(crate) fn new() -> Atoms {
        Atoms {
            text: String::new(),
            spans: Vec::new(),
            table: Vec::new(),
            overflow: BTreeMap::new(),
            recent: Box::new([(0, 0); 256]),
        }
    }

    /// 番号から名前を得る
    pub fn name(&self, atom: Atom) -> &str {
        if atom.0 < STATIC_COUNT {
            return NAMES[atom.0 as usize];
        }
        match self.spans.get((atom.0 - STATIC_COUNT) as usize) {
            Some(&(start, len)) => self.text.get(start as usize..(start + len) as usize).unwrap_or(""),
            None => "",
        }
    }

    /// 名前から番号を得る。この文書に現れていない名前なら None
    pub fn get(&self, name: &str) -> Option<Atom> {
        let b = name.as_bytes();
        let h = hash(b);
        lookup_static(b, pack(b), h).or_else(|| self.find_dynamic(b, h))
    }

    /// 登録済みの名前の数（固定の表を含む）
    pub fn len(&self) -> usize {
        STATIC_COUNT as usize + self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    fn dynamic_name(&self, index: u32) -> &[u8] {
        let (start, len) = self.spans[index as usize];
        &self.text.as_bytes()[start as usize..(start + len) as usize]
    }

    fn find_dynamic(&self, name: &[u8], h: u32) -> Option<Atom> {
        if self.table.is_empty() {
            return None;
        }
        let mask = self.table.len() - 1;
        let mut i = (h.wrapping_mul(0x9E37_79B1) >> 7) as usize & mask;
        for _ in 0..PROBE_LIMIT {
            let v = self.table[i];
            if v == 0 {
                return None;
            }
            if self.dynamic_name(v - 1) == name {
                return Some(Atom(STATIC_COUNT + v - 1));
            }
            i = (i + 1) & mask;
        }
        self.overflow.get(name).map(|&v| Atom(STATIC_COUNT + v))
    }

    /// 名前を番号にする。未知の名前は登録する
    #[inline]
    pub(crate) fn intern(&mut self, name: &[u8]) -> Atom {
        self.intern_key(name, pack(name))
    }

    /// 入力 `input` の `start..end` にある名前を番号にする。写さずに、その場の 8 バイトを読んで引く
    #[inline]
    pub(crate) fn intern_at(&mut self, input: &[u8], start: usize, end: usize) -> Atom {
        let name = &input[start..end];
        let key = match input.get(start..start + 8) {
            Some(w) if end - start < 8 => {
                u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]])
                    & ((1u64 << ((end - start) * 8)) - 1)
            }
            _ => pack(name),
        };
        self.intern_key(name, key)
    }

    #[inline]
    fn intern_key(&mut self, name: &[u8], key: u64) -> Atom {
        // 8 バイト以下の名前は、詰めた整数がそのまま名前を表す（名前に NUL は入らない）。
        // 文書に出てくる名前の種類は少ないので、直前に引いた結果を小さな表に覚えておく
        let short = name.len() == 8 - key.leading_zeros() as usize / 8;
        let slot = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8 as usize;
        if short && self.recent[slot].0 == key {
            return Atom(self.recent[slot].1);
        }
        let atom = self.intern_slow(name, key);
        if short {
            self.recent[slot] = (key, atom.0);
        }
        atom
    }

    fn intern_slow(&mut self, name: &[u8], key: u64) -> Atom {
        let h = hash_name(key, name.len(), name.get(8..).unwrap_or(&[]));
        if let Some(a) = lookup_static(name, key, h) {
            return a;
        }
        self.intern_dynamic(name, h)
    }

    fn intern_dynamic(&mut self, name: &[u8], h: u32) -> Atom {
        if let Some(a) = self.find_dynamic(name, h) {
            return a;
        }
        let index = self.spans.len() as u32;
        if STATIC_COUNT + index >= MAX_ATOMS || self.text.len() + name.len() > u32::MAX as usize / 2 {
            return Atom::EMPTY;
        }
        // 名前は必ず文字の境界で切られているが、念のため確かめる
        let Ok(s) = core::str::from_utf8(name) else { return Atom::EMPTY };
        let start = self.text.len() as u32;
        self.text.push_str(s);
        self.spans.push((start, name.len() as u32));
        if (self.spans.len() + 1) * 2 > self.table.len() {
            self.grow();
        } else {
            self.place(index, h);
        }
        Atom(STATIC_COUNT + index)
    }

    fn place(&mut self, index: u32, h: u32) {
        let mask = self.table.len() - 1;
        let mut i = (h.wrapping_mul(0x9E37_79B1) >> 7) as usize & mask;
        for _ in 0..PROBE_LIMIT {
            if self.table[i] == 0 {
                self.table[i] = index + 1;
                return;
            }
            i = (i + 1) & mask;
        }
        let name: Box<[u8]> = self.dynamic_name(index).into();
        self.overflow.insert(name, index);
    }

    fn grow(&mut self) {
        let size = (self.table.len() * 2).max(64);
        self.table.clear();
        self.table.resize(size, 0);
        self.overflow.clear();
        for index in 0..self.spans.len() as u32 {
            let h = hash(self.dynamic_name(index));
            self.place(index, h);
        }
    }

    pub(crate) fn memory(&self) -> usize {
        self.text.capacity() + self.spans.capacity() * 8 + self.table.capacity() * 4
    }
}
