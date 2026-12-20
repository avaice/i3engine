// Brotli（RFC 7932）の展開。WOFF2 の表を戻すのに使う。全体が手元にあるものを一度に展開する
use alloc::vec;
use alloc::vec::Vec;

use crate::brotli_tables::{PREFIX_SUFFIX, TRANSFORMS};

static DICTIONARY: &[u8; 122_784] = include_bytes!("brotli_dict.bin");
static CONTEXT: &[u8; 2048] = include_bytes!("brotli_ctx.bin");

const DICT_OFFSETS: [u32; 25] = [
    0, 0, 0, 0, 0, 4096, 9216, 21504, 35840, 44032, 53248, 63488, 74752, 87040, 93696, 100864, 104704, 106752, 108928,
    113536, 115968, 118528, 119872, 121280, 122016,
];
const DICT_BITS: [u8; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

const INSERT_BASE: [u32; 24] =
    [0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210, 22594];
const INSERT_EXTRA: [u8; 24] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24];
const COPY_BASE: [u32; 24] =
    [2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118];
const COPY_EXTRA: [u8; 24] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24];
const BLOCK_BASE: [u32; 26] = [
    1, 5, 9, 13, 17, 25, 33, 41, 49, 65, 81, 97, 113, 145, 177, 209, 241, 305, 369, 497, 753, 1265, 2289, 4337, 8433,
    16625,
];
const BLOCK_EXTRA: [u8; 26] = [2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12, 13, 24];

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u64,
    count: u32,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        while self.count < n {
            let b = *self.data.get(self.at)?;
            self.at += 1;
            self.hold |= (b as u64) << self.count;
            self.count += 8;
        }
        let v = (self.hold & ((1u64 << n) - 1)) as u32;
        self.hold >>= n;
        self.count -= n;
        Some(v)
    }

    fn bit(&mut self) -> Option<u32> {
        self.read(1)
    }

    // 次のバイトの境目まで進める（読み捨てるビットは 0 でなければならない）
    fn align(&mut self) -> Option<()> {
        let rest = self.count % 8;
        if self.read(rest)? != 0 {
            return None;
        }
        Some(())
    }

    // 境目にいるとき、n バイトを取り出す
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        // 先読みしたバイトを戻す
        let back = (self.count / 8) as usize;
        self.at -= back;
        self.hold = 0;
        self.count = 0;
        let s = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
}

// 正準ハフマン符号。符号の最初のビットが上位
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
    single: Option<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Option<Huffman> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        let used = lengths.len() - count[0] as usize;
        if used == 0 {
            return None;
        }
        if used == 1 {
            let s = lengths.iter().position(|&l| l != 0)?;
            return Some(Huffman { count, symbol: Vec::new(), single: Some(s as u16) });
        }
        count[0] = 0;
        let mut left = 1i32;
        for len in 1..16 {
            left = (left << 1) - count[len] as i32;
            if left < 0 {
                return None;
            }
        }
        if left != 0 {
            return None;
        }
        let mut offs = [0u16; 17];
        for len in 1..16 {
            offs[len + 1] = offs[len] + count[len];
        }
        let mut symbol = vec![0u16; used];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbol[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Some(Huffman { count, symbol, single: None })
    }

    fn decode(&self, bits: &mut Bits) -> Option<usize> {
        if let Some(s) = self.single {
            return Some(s as usize);
        }
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.bit()? as i32;
            let count = self.count[len] as i32;
            if code - count < first {
                return self.symbol.get((index + (code - first)) as usize).map(|&s| s as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

// 1 〜 11 ビットの符号語を、可変長の数にする（NBLTYPES などに使う）
fn var_len(bits: &mut Bits) -> Option<u32> {
    if bits.bit()? == 0 {
        return Some(1);
    }
    let n = bits.read(3)?;
    Some((1 << n) + bits.read(n)? + 1)
}

fn read_code(bits: &mut Bits, size: usize) -> Option<Huffman> {
    let skip = bits.read(2)?;
    let mut lengths = vec![0u8; size];
    if skip == 1 {
        let nsym = bits.read(2)? as usize + 1;
        let width = usize::BITS - (size - 1).leading_zeros();
        let mut syms = [0usize; 4];
        for s in syms.iter_mut().take(nsym) {
            *s = bits.read(width)? as usize;
            if *s >= size {
                return None;
            }
        }
        for i in 0..nsym {
            if syms[..i].contains(&syms[i]) {
                return None;
            }
        }
        match nsym {
            1 => lengths[syms[0]] = 1,
            2 => {
                lengths[syms[0]] = 1;
                lengths[syms[1]] = 1;
            }
            3 => {
                lengths[syms[0]] = 1;
                lengths[syms[1]] = 2;
                lengths[syms[2]] = 2;
            }
            _ => {
                if bits.bit()? == 0 {
                    for &s in &syms {
                        lengths[s] = 2;
                    }
                } else {
                    lengths[syms[0]] = 1;
                    lengths[syms[1]] = 2;
                    lengths[syms[2]] = 3;
                    lengths[syms[3]] = 3;
                }
            }
        }
        return Huffman::new(&lengths);
    }
    // 符号長の符号の長さ
    const ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut cl = [0u8; 18];
    let (mut space, mut used) = (32i32, 0);
    for &o in ORDER.iter().skip(skip as usize) {
        let v = if bits.bit()? == 0 {
            if bits.bit()? == 0 { 0 } else { 3 }
        } else if bits.bit()? == 0 {
            4
        } else if bits.bit()? == 0 {
            2
        } else if bits.bit()? == 0 {
            1
        } else {
            5
        };
        cl[o] = v;
        if v != 0 {
            space -= 32 >> v;
            used += 1;
            if space <= 0 {
                break;
            }
        }
    }
    if used != 1 && space != 0 {
        return None;
    }
    let code = Huffman::new(&cl)?;
    let (mut symbol, mut prev, mut repeat, mut repeat_len, mut space) = (0usize, 8u8, 0u32, 0u8, 32768i32);
    while symbol < size && space > 0 {
        let c = code.decode(bits)? as u8;
        if c < 16 {
            repeat = 0;
            lengths[symbol] = c;
            symbol += 1;
            if c != 0 {
                prev = c;
                space -= 32768 >> c;
            }
        } else {
            let extra = if c == 16 { 2 } else { 3 };
            let new_len = if c == 16 { prev } else { 0 };
            if repeat_len != new_len {
                repeat = 0;
                repeat_len = new_len;
            }
            let old = repeat;
            if repeat > 0 {
                repeat = (repeat - 2) << extra;
            }
            repeat += bits.read(extra)? + 3;
            let delta = (repeat - old) as usize;
            if symbol + delta > size {
                return None;
            }
            lengths[symbol..symbol + delta].fill(repeat_len);
            symbol += delta;
            if repeat_len != 0 {
                space -= (delta as i32) << (15 - repeat_len);
            }
        }
    }
    if space != 0 {
        return None;
    }
    Huffman::new(&lengths)
}

// 文脈の割り当て（context map）を読む
fn read_map(bits: &mut Bits, trees: usize, size: usize) -> Option<Vec<u8>> {
    let mut map = vec![0u8; size];
    if trees < 2 {
        return Some(map);
    }
    let rle_max = if bits.bit()? == 1 { bits.read(4)? as usize + 1 } else { 0 };
    let code = read_code(bits, trees + rle_max)?;
    let mut i = 0;
    while i < size {
        let sym = code.decode(bits)?;
        if sym == 0 {
            i += 1;
        } else if sym <= rle_max {
            let run = (1usize << sym) + bits.read(sym as u32)? as usize;
            if i + run > size {
                return None;
            }
            i += run;
        } else {
            map[i] = (sym - rle_max) as u8;
            i += 1;
        }
    }
    if bits.bit()? == 1 {
        // 逆 move-to-front
        let mut mtf: [u8; 256] = core::array::from_fn(|i| i as u8);
        for m in map.iter_mut() {
            let at = *m as usize;
            let v = mtf[at];
            mtf.copy_within(0..at, 1);
            mtf[0] = v;
            *m = v;
        }
    }
    Some(map)
}

// ブロックの種類の切り替え（literal・insert&copy・distance それぞれ）
struct Block {
    types: u32,
    type_code: Option<Huffman>,
    len_code: Option<Huffman>,
    cur: u32,
    prev: u32,
    left: u32,
}

impl Block {
    fn new(bits: &mut Bits) -> Option<Block> {
        let types = var_len(bits)?;
        let mut b = Block { types, type_code: None, len_code: None, cur: 0, prev: 1, left: u32::MAX };
        if types >= 2 {
            b.type_code = Some(read_code(bits, types as usize + 2)?);
            b.len_code = Some(read_code(bits, 26)?);
            b.left = b.read_len(bits)?;
        }
        Some(b)
    }

    fn read_len(&self, bits: &mut Bits) -> Option<u32> {
        let s = self.len_code.as_ref()?.decode(bits)?;
        BLOCK_BASE.get(s)?.checked_add(bits.read(BLOCK_EXTRA[s] as u32)?)
    }

    fn switch(&mut self, bits: &mut Bits) -> Option<()> {
        let s = self.type_code.as_ref()?.decode(bits)? as u32;
        let new = match s {
            0 => self.prev,
            1 => (self.cur + 1) % self.types,
            _ => s - 2,
        };
        if new >= self.types {
            return None;
        }
        self.prev = self.cur;
        self.cur = new;
        self.left = self.read_len(bits)?;
        Some(())
    }

    fn next(&mut self, bits: &mut Bits) -> Option<u32> {
        if self.left == 0 {
            self.switch(bits)?;
        }
        self.left -= 1;
        Some(self.cur)
    }
}

fn transform(out: &mut Vec<u8>, word: &[u8], index: usize) {
    let t = &TRANSFORMS[index * 3..index * 3 + 3];
    let emit = |out: &mut Vec<u8>, at: u8| {
        for &b in PREFIX_SUFFIX[at as usize..].iter().take_while(|&&b| b != 0) {
            out.push(b);
        }
    };
    emit(out, t[0]);
    let kind = t[1] as usize;
    let skip = if kind >= 12 { (kind - 11).min(word.len()) } else { 0 };
    let mut body = &word[skip..];
    if kind <= 9 {
        body = &body[..body.len().saturating_sub(kind)];
    }
    let start = out.len();
    out.extend_from_slice(body);
    let upper = |s: &mut [u8]| -> usize {
        // 先頭 1 文字の大文字化（UTF-8 の先頭バイトで長さを決める）
        if s.is_empty() {
            return 0;
        }
        if s[0] < 0xC0 {
            if s[0].is_ascii_lowercase() {
                s[0] ^= 32;
            }
            1
        } else if s[0] < 0xE0 {
            if s.len() > 1 {
                s[1] ^= 32;
            }
            2
        } else {
            if s.len() > 2 {
                s[2] ^= 5;
            }
            3
        }
    };
    if kind == 10 {
        upper(&mut out[start..]);
    } else if kind == 11 {
        let mut i = start;
        while i < out.len() {
            i += upper(&mut out[i..]).max(1);
        }
    }
    emit(out, t[2]);
}

/// Brotli のデータを展開する。max バイトを超えるか、壊れていれば None
pub fn decompress(data: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut bits = Bits { data, at: 0, hold: 0, count: 0 };
    let wbits = if bits.bit()? == 0 {
        16
    } else {
        let n = bits.read(3)?;
        if n != 0 {
            17 + n
        } else {
            match bits.read(3)? {
                0 => 17,
                1 => return None,
                m => 8 + m,
            }
        }
    };
    let window = (1usize << wbits) - 16;
    let mut out: Vec<u8> = Vec::new();
    let mut ring = [16i32, 15, 11, 4]; // 古い順（最後が直前の距離）
    loop {
        let last = bits.bit()? == 1;
        if last && bits.bit()? == 1 {
            break;
        }
        let nibbles = match bits.read(2)? {
            0 => 4,
            1 => 5,
            2 => 6,
            _ => 0,
        };
        if nibbles == 0 {
            // メタデータ。読み飛ばす
            if bits.bit()? != 0 {
                return None;
            }
            let n = bits.read(2)? as usize;
            let mut len = 0usize;
            for i in 0..n {
                let b = bits.read(8)? as usize;
                if i + 1 == n && n > 1 && b == 0 {
                    return None;
                }
                len |= b << (8 * i);
            }
            if n > 0 {
                len += 1;
            }
            bits.align()?;
            bits.bytes(len)?;
            if last {
                break;
            }
            continue;
        }
        let mut mlen = 0usize;
        for i in 0..nibbles {
            let v = bits.read(4)? as usize;
            if i + 1 == nibbles && nibbles > 4 && v == 0 {
                return None;
            }
            mlen |= v << (4 * i);
        }
        mlen += 1;
        if out.len() + mlen > max {
            return None;
        }
        if !last && bits.bit()? == 1 {
            bits.align()?;
            out.extend_from_slice(bits.bytes(mlen)?);
            continue;
        }
        // 圧縮されたメタブロック
        let mut lit = Block::new(&mut bits)?;
        let mut cmd = Block::new(&mut bits)?;
        let mut dst = Block::new(&mut bits)?;
        let npostfix = bits.read(2)?;
        let ndirect = (bits.read(4)? << npostfix) as usize;
        let mut modes = Vec::with_capacity(lit.types as usize);
        for _ in 0..lit.types {
            modes.push(bits.read(2)? as usize);
        }
        let ntrees_l = var_len(&mut bits)? as usize;
        let cmap = read_map(&mut bits, ntrees_l, lit.types as usize * 64)?;
        let ntrees_d = var_len(&mut bits)? as usize;
        let dmap = read_map(&mut bits, ntrees_d, dst.types as usize * 4)?;
        let mut lit_trees = Vec::with_capacity(ntrees_l);
        for _ in 0..ntrees_l {
            lit_trees.push(read_code(&mut bits, 256)?);
        }
        let mut cmd_trees = Vec::with_capacity(cmd.types as usize);
        for _ in 0..cmd.types {
            cmd_trees.push(read_code(&mut bits, 704)?);
        }
        let dsize = 16 + ndirect + (48 << npostfix);
        let mut dist_trees = Vec::with_capacity(ntrees_d);
        for _ in 0..ntrees_d {
            dist_trees.push(read_code(&mut bits, dsize)?);
        }
        let end = out.len() + mlen;
        while out.len() < end {
            let t = cmd.next(&mut bits)?;
            let sym = cmd_trees.get(t as usize)?.decode(&mut bits)?;
            let cell = sym >> 6;
            let (io, co) = if cell < 2 { (0usize, cell * 8) } else {
                ([0usize, 0, 8, 8, 0, 16, 8, 16, 16][cell - 2], [0usize, 8, 0, 8, 16, 0, 16, 8, 16][cell - 2])
            };
            let icode = io + ((sym >> 3) & 7);
            let ccode = co + (sym & 7);
            let ins = INSERT_BASE[icode] as usize + bits.read(INSERT_EXTRA[icode] as u32)? as usize;
            let copy = COPY_BASE[ccode] as usize + bits.read(COPY_EXTRA[ccode] as u32)? as usize;
            if out.len() + ins > end {
                return None;
            }
            for _ in 0..ins {
                let bt = lit.next(&mut bits)? as usize;
                let n = out.len();
                let p1 = if n >= 1 { out[n - 1] as usize } else { 0 };
                let p2 = if n >= 2 { out[n - 2] as usize } else { 0 };
                let m = modes[bt] * 512;
                let ctx = (CONTEXT[m + p1] | CONTEXT[m + 256 + p2]) as usize;
                let tree = *cmap.get(bt * 64 + ctx)? as usize;
                out.push(lit_trees.get(tree)?.decode(&mut bits)? as u8);
            }
            if out.len() >= end {
                break;
            }
            let dcode = if sym < 128 {
                0
            } else {
                let bt = dst.next(&mut bits)? as usize;
                let ctx = if copy > 4 { 3 } else { copy - 2 };
                let tree = *dmap.get(bt * 4 + ctx)? as usize;
                dist_trees.get(tree)?.decode(&mut bits)?
            };
            let distance: i64 = if dcode < 16 {
                let (back, delta): (usize, i64) = match dcode {
                    0 => (0, 0),
                    1 => (1, 0),
                    2 => (2, 0),
                    3 => (3, 0),
                    4..=9 => (0, [-1, 1, -2, 2, -3, 3][dcode - 4]),
                    _ => (1, [-1, 1, -2, 2, -3, 3][dcode - 10]),
                };
                ring[3 - back] as i64 + delta
            } else if dcode < 16 + ndirect {
                (dcode - 15) as i64
            } else {
                let k = dcode - ndirect - 16;
                let nbits = 1 + (k >> (npostfix + 1));
                let hcode = k >> npostfix;
                let lcode = k & ((1 << npostfix) - 1);
                let offset = ((2 + (hcode & 1)) << nbits) - 4;
                let extra = bits.read(nbits as u32)? as usize;
                (((offset + extra) << npostfix) + lcode + ndirect + 1) as i64
            };
            if distance <= 0 {
                return None;
            }
            let distance = distance as usize;
            let max_distance = out.len().min(window);
            if distance > max_distance {
                // 組み込みの辞書
                if !(4..=24).contains(&copy) {
                    return None;
                }
                let id = distance - max_distance - 1;
                let nb = DICT_BITS[copy] as u32;
                let (index, word) = (id >> nb, id & ((1 << nb) - 1));
                if index >= 121 {
                    return None;
                }
                let at = DICT_OFFSETS[copy] as usize + word * copy;
                let w = DICTIONARY.get(at..at + copy)?;
                let before = out.len();
                transform(&mut out, w, index);
                if out.len() > end || out.len() - before == 0 && false {
                    return None;
                }
            } else {
                if dcode != 0 {
                    ring.rotate_left(1);
                    ring[3] = distance as i32;
                }
                if out.len() + copy > end {
                    return None;
                }
                let from = out.len() - distance;
                for i in 0..copy {
                    out.push(out[from + i]);
                }
            }
        }
        if out.len() != end {
            return None;
        }
        if last {
            break;
        }
    }
    Some(out)
}
