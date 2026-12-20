//! WebP の可逆圧縮（VP8L）。仕様は "WebP Lossless Bitstream Specification"

use alloc::vec::Vec;

use crate::{Error, zeroed};

/// 下位ビットから読む
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    val: u64,
    /// `val` に入っているビット数
    n: u32,
    /// データの終わりを超えて足した 0 のバイト数
    over: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, pos: 0, val: 0, n: 0, over: 0 }
    }

    /// 32 ビット以上を持っている状態にする
    #[inline(always)]
    fn fill(&mut self) {
        if self.n >= 32 {
            return;
        }
        if let Some(next) = self.data.get(self.pos..self.pos + 4) {
            self.val |= (u32::from_le_bytes([next[0], next[1], next[2], next[3]]) as u64) << self.n;
            self.pos += 4;
            self.n += 32;
            return;
        }
        while self.n < 32 {
            let byte = match self.data.get(self.pos) {
                Some(&b) => b,
                None => {
                    self.over = self.over.saturating_add(1);
                    0
                }
            };
            self.pos += 1;
            self.val |= (byte as u64) << self.n;
            self.n += 8;
        }
    }

    /// `count`（32 以下）ビットを読む
    #[inline(always)]
    fn read(&mut self, count: u32) -> u32 {
        self.fill();
        let v = self.val & ((1u64 << count) - 1);
        self.val >>= count;
        self.n -= count;
        v as u32
    }

    /// データの終わりを超えて読んだ
    fn truncated(&self) -> bool {
        self.over as u64 * 8 > self.n as u64
    }
}

/// 符号 1 つ分の表の場所。表の 1 要素は「上位 16 ビット = 値、下位 8 ビット = 読み進めるビット数」。
/// ビット数が `root` より大きい要素は下位の表への案内（値 = 下位の表の位置、ビット数 - root = 下位の表の添字の幅）
#[derive(Clone, Copy, Default)]
struct Code {
    start: u32,
    root: u32,
}

const ROOT_BITS: u32 = 8;
const MAX_LEN: usize = 15;
/// 符号の表の要素数の上限（全部の組の合計）
const MAX_TABLE: usize = 1 << 22;

/// 符号長の並びから表を作って `table` のうしろに足す
fn build(lengths: &[u8], sorted: &mut Vec<u16>, table: &mut Vec<u32>) -> Option<Code> {
    let mut count = [0u32; MAX_LEN + 1];
    for &len in lengths {
        count[len as usize & 15] += 1;
    }
    count[0] = 0;
    let used: u32 = count.iter().sum();
    let start = table.len();
    if start > MAX_TABLE {
        return None;
    }
    if used == 1 {
        // 1 つだけなら、1 ビットも読まずにその値
        let symbol = lengths.iter().position(|&len| len != 0)?;
        table.push((symbol as u32) << 16);
        return Some(Code { start: start as u32, root: 0 });
    }
    // 符号の木がちょうど埋まっていること
    let filled: u32 = (1..=MAX_LEN).map(|len| count[len] << (MAX_LEN - len)).sum();
    if used == 0 || filled != 1 << MAX_LEN {
        return None;
    }

    // 符号長の短い順（同じ長さなら値の小さい順）に並べる
    let mut offset = [0u32; MAX_LEN + 2];
    for len in 1..=MAX_LEN {
        offset[len + 1] = offset[len] + count[len];
    }
    sorted.clear();
    sorted.resize(used as usize, 0);
    for (symbol, &len) in lengths.iter().enumerate() {
        if len != 0 {
            sorted[offset[len as usize] as usize] = symbol as u16;
            offset[len as usize] += 1;
        }
    }

    let max_len = (1..=MAX_LEN).rev().find(|&len| count[len] != 0)? as u32;
    let root = max_len.min(ROOT_BITS);
    let mask = (1u32 << root) - 1;
    table.resize(start + (1 << root), 0);
    // key は符号をビット逆順にしたもの（下位ビットから読むので）
    let (mut key, mut next) = (0u32, 0);
    let (mut low, mut sub, mut sub_bits) = (u32::MAX, 0usize, 0u32);
    for len in 1..=max_len {
        while count[len as usize] > 0 {
            let symbol = (sorted[next] as u32) << 16;
            next += 1;
            if len <= root {
                for slot in table[start..start + (1 << root)].iter_mut().skip(key as usize).step_by(1 << len) {
                    *slot = symbol | len;
                }
            } else {
                if key & mask != low {
                    // この上位ビットで始まる符号のうち、一番長いものが入る大きさの下位の表
                    let (mut longest, mut left) = (len, 1i64 << (len - root));
                    while (longest as usize) < MAX_LEN {
                        left -= count[longest as usize] as i64;
                        if left <= 0 {
                            break;
                        }
                        longest += 1;
                        left <<= 1;
                    }
                    sub_bits = longest - root;
                    sub = table.len();
                    table.resize(sub + (1 << sub_bits), 0);
                    low = key & mask;
                    table[start + low as usize] = ((sub - start) as u32) << 16 | (sub_bits + root);
                }
                let size = 1usize << sub_bits;
                for slot in table[sub..sub + size].iter_mut().skip((key >> root) as usize).step_by(1 << (len - root)) {
                    *slot = symbol | (len - root);
                }
            }
            count[len as usize] -= 1;
            // ビット逆順のまま 1 を足す
            let mut step = 1u32 << (len - 1);
            while key & step != 0 {
                step >>= 1;
            }
            if step != 0 {
                key = (key & (step - 1)) + step;
            }
        }
    }
    Some(Code { start: start as u32, root })
}

/// 符号を 1 つ読む。15 ビット以上を持っていること
#[inline(always)]
fn symbol(bits: &mut Bits, table: &[u32], code: Code) -> u32 {
    let mut entry = table[code.start as usize + (bits.val as u32 & ((1 << code.root) - 1)) as usize];
    let mut used = entry & 0xFF;
    if used > code.root {
        bits.val >>= code.root;
        bits.n -= code.root;
        let index = (entry >> 16) + (bits.val as u32 & ((1 << (used - code.root)) - 1));
        entry = table[code.start as usize + index as usize];
        used = entry & 0xFF;
    }
    bits.val >>= used;
    bits.n -= used;
    entry >> 16
}

const CODE_LENGTH_ORDER: [u8; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// 作業用のバッファ（確保し直さないように使い回す）
#[derive(Default)]
struct Scratch {
    lengths: Vec<u8>,
    sorted: Vec<u16>,
    small: Vec<u32>,
}

/// 符号 1 つの定義を読んで表を作る。`alphabet` は値の種類の数
fn read_code(bits: &mut Bits, alphabet: usize, s: &mut Scratch, table: &mut Vec<u32>) -> Option<Code> {
    s.lengths.clear();
    s.lengths.resize(alphabet, 0);
    if bits.read(1) == 1 {
        // 値が 1 つか 2 つだけの符号
        let two = bits.read(1) == 1;
        let first = if bits.read(1) == 1 { bits.read(8) } else { bits.read(1) };
        *s.lengths.get_mut(first as usize)? = 1;
        if two {
            *s.lengths.get_mut(bits.read(8) as usize)? = 1;
        }
    } else {
        let mut code_lengths = [0u8; 19];
        let count = 4 + bits.read(4) as usize;
        for &at in &CODE_LENGTH_ORDER[..count] {
            code_lengths[at as usize] = bits.read(3) as u8;
        }
        s.small.clear();
        let code = build(&code_lengths, &mut s.sorted, &mut s.small)?;
        let mut budget = if bits.read(1) == 1 {
            let n = 2 + 2 * bits.read(3);
            let max = 2 + bits.read(n) as usize;
            if max > alphabet {
                return None;
            }
            max
        } else {
            alphabet
        };
        let (mut at, mut prev) = (0, 8u8);
        while at < alphabet && budget > 0 {
            budget -= 1;
            bits.fill();
            let len = symbol(bits, &s.small, code);
            if len < 16 {
                s.lengths[at] = len as u8;
                at += 1;
                if len != 0 {
                    prev = len as u8;
                }
            } else {
                let (extra, base, value) = match len {
                    16 => (2, 3, prev),
                    17 => (3, 3, 0),
                    _ => (7, 11, 0),
                };
                let repeat = base + bits.read(extra) as usize;
                s.lengths.get_mut(at..at + repeat)?.fill(value);
                at += repeat;
            }
        }
    }
    if bits.truncated() {
        return None;
    }
    build(&s.lengths, &mut s.sorted, table)
}

/// 近くの画素を指す距離の符号（1〜120）→ (横, 縦)
#[rustfmt::skip]
const DISTANCE_MAP: [(i8, i8); 120] = [
    (0, 1),  (1, 0),  (1, 1),  (-1, 1), (0, 2),  (2, 0),  (1, 2),
    (-1, 2), (2, 1),  (-2, 1), (2, 2),  (-2, 2), (0, 3),  (3, 0),
    (1, 3),  (-1, 3), (3, 1),  (-3, 1), (2, 3),  (-2, 3), (3, 2),
    (-3, 2), (0, 4),  (4, 0),  (1, 4),  (-1, 4), (4, 1),  (-4, 1),
    (3, 3),  (-3, 3), (2, 4),  (-2, 4), (4, 2),  (-4, 2), (0, 5),
    (3, 4),  (-3, 4), (4, 3),  (-4, 3), (5, 0),  (1, 5),  (-1, 5),
    (5, 1),  (-5, 1), (2, 5),  (-2, 5), (5, 2),  (-5, 2), (4, 4),
    (-4, 4), (3, 5),  (-3, 5), (5, 3),  (-5, 3), (0, 6),  (6, 0),
    (1, 6),  (-1, 6), (6, 1),  (-6, 1), (2, 6),  (-2, 6), (6, 2),
    (-6, 2), (4, 5),  (-4, 5), (5, 4),  (-5, 4), (3, 6),  (-3, 6),
    (6, 3),  (-6, 3), (0, 7),  (7, 0),  (1, 7),  (-1, 7), (5, 5),
    (-5, 5), (7, 1),  (-7, 1), (4, 6),  (-4, 6), (6, 4),  (-6, 4),
    (2, 7),  (-2, 7), (7, 2),  (-7, 2), (3, 7),  (-3, 7), (7, 3),
    (-7, 3), (5, 6),  (-5, 6), (6, 5),  (-6, 5), (8, 0),  (4, 7),
    (-4, 7), (7, 4),  (-7, 4), (8, 1),  (8, 2),  (6, 6),  (-6, 6),
    (8, 3),  (5, 7),  (-5, 7), (7, 5),  (-7, 5), (8, 4),  (6, 7),
    (-6, 7), (7, 6),  (-7, 6), (8, 5),  (7, 7),  (-7, 7), (8, 6),
    (8, 7),
];

/// 長さ・距離の符号から値を読む（符号の番号 + 追加のビット）
#[inline(always)]
fn prefix_value(bits: &mut Bits, prefix: u32) -> usize {
    if prefix < 4 {
        return prefix as usize + 1;
    }
    let extra = (prefix - 2) >> 1;
    let offset = (2 + (prefix & 1) as usize) << extra;
    offset + bits.read(extra) as usize + 1
}

const fn div_round_up(n: usize, bits: u32) -> usize {
    (n + (1 << bits) - 1) >> bits
}

/// 画像データ（変換を戻す前の画素）を読む。`top`: 本体（場所ごとに符号の組を切り替えられる）
fn image_data(bits: &mut Bits, width: usize, height: usize, top: bool, s: &mut Scratch) -> Result<Vec<u32>, Error> {
    let cache_bits = if bits.read(1) == 1 {
        let n = bits.read(4);
        if !(1..=11).contains(&n) {
            return Err(Error::Broken);
        }
        n
    } else {
        0
    };

    // 場所 → 符号の組の番号
    let (mut prefix_bits, mut prefix_width, mut entropy) = (0, 0, Vec::new());
    let mut group_count = 1;
    if top && bits.read(1) == 1 {
        prefix_bits = bits.read(3) + 2;
        prefix_width = div_round_up(width, prefix_bits);
        entropy = image_data(bits, prefix_width, div_round_up(height, prefix_bits), false, s)?;
        group_count = 0;
        for p in &mut entropy {
            *p = *p >> 8 & 0xFFFF;
            group_count = group_count.max(*p as usize + 1);
        }
    }
    // 使われる組だけ表を作る（番号は 65536 まであるので）
    let mut mapping: Vec<u32> = Vec::new();
    let mut used_count = group_count;
    if !entropy.is_empty() {
        mapping = zeroed(group_count)?;
        used_count = 0;
        for p in &mut entropy {
            let slot = &mut mapping[*p as usize];
            if *slot == 0 {
                used_count += 1;
                *slot = used_count as u32;
            }
            *p = *slot - 1;
        }
    }

    let cache_size = if cache_bits > 0 { 1usize << cache_bits } else { 0 };
    let alphabets = [256 + 24 + cache_size, 256, 256, 256, 40];
    let mut table: Vec<u32> = Vec::new();
    let mut groups: Vec<[Code; 5]> = zeroed(used_count)?;
    let mut unused: Vec<u32> = Vec::new();
    for index in 0..group_count {
        let slot = if mapping.is_empty() { Some(index) } else { (mapping[index] as usize).checked_sub(1) };
        for (i, &alphabet) in alphabets.iter().enumerate() {
            match slot {
                Some(slot) => groups[slot][i] = read_code(bits, alphabet, s, &mut table).ok_or(Error::Broken)?,
                None => {
                    unused.clear();
                    read_code(bits, alphabet, s, &mut unused).ok_or(Error::Broken)?;
                }
            }
        }
    }
    drop(unused);
    drop(mapping);

    let total = width * height;
    let mut data: Vec<u32> = zeroed(total)?;
    let mut cache: Vec<u32> = zeroed(cache_size)?;
    let hash_shift = 32 - cache_bits;
    let insert = |cache: &mut [u32], p: u32| {
        if cache_bits > 0 {
            cache[(p.wrapping_mul(0x1E35_A7BD) >> hash_shift) as usize] = p;
        }
    };
    let block_mask = if entropy.is_empty() { usize::MAX } else { (1 << prefix_bits) - 1 };
    let group_at = |x: usize, y: usize| {
        if entropy.is_empty() { 0 } else { entropy[(y >> prefix_bits) * prefix_width + (x >> prefix_bits)] as usize }
    };

    let (mut pos, mut x, mut y) = (0, 0, 0);
    let mut group = groups[group_at(0, 0)];
    while pos < total {
        if x & block_mask == 0 {
            group = groups[group_at(x, y)];
        }
        bits.fill();
        let green = symbol(bits, &table, group[0]);
        if green < 256 {
            let red = symbol(bits, &table, group[1]);
            bits.fill();
            let blue = symbol(bits, &table, group[2]);
            let alpha = symbol(bits, &table, group[3]);
            let p = alpha << 24 | red << 16 | green << 8 | blue;
            data[pos] = p;
            insert(&mut cache, p);
        } else if green < 256 + 24 {
            let length = prefix_value(bits, green - 256);
            bits.fill();
            let code = symbol(bits, &table, group[4]);
            let code = prefix_value(bits, code);
            let distance = if code > 120 {
                code - 120
            } else {
                let (dx, dy) = DISTANCE_MAP[code - 1];
                (dx as isize + dy as isize * width as isize).max(1) as usize
            };
            if distance > pos || length > total - pos {
                return Err(Error::Broken);
            }
            for i in pos..pos + length {
                let p = data[i - distance];
                data[i] = p;
                insert(&mut cache, p);
            }
            pos += length;
            x += length;
            while x >= width {
                x -= width;
                y += 1;
            }
            if pos < total {
                group = groups[group_at(x, y)];
            }
            if bits.truncated() {
                return Err(Error::Broken);
            }
            continue;
        } else {
            // 最近の色から（符号の種類の数で、番号は範囲に収まっている）
            let p = *cache.get(green as usize - 280).ok_or(Error::Broken)?;
            data[pos] = p;
            insert(&mut cache, p);
        }
        pos += 1;
        x += 1;
        if x == width {
            x = 0;
            y += 1;
            if bits.truncated() {
                return Err(Error::Broken);
            }
        }
    }
    if bits.truncated() {
        return Err(Error::Broken);
    }
    Ok(data)
}

enum Transform {
    /// ブロックごとの予測の種類（緑に入っている）
    Predictor {
        bits: u32,
        data: Vec<u32>,
        width: usize,
    },
    /// ブロックごとの色の変換の係数
    Color {
        bits: u32,
        data: Vec<u32>,
        width: usize,
    },
    SubtractGreen,
    /// 色の表。`bits` > 0 なら 1 画素に 2・4・8 個の番号が詰めてある。`width` は詰める前の幅
    Palette {
        bits: u32,
        table: Vec<u32>,
        width: usize,
    },
}

/// チャンネルごとに足す（桁上がりは捨てる）
#[inline(always)]
fn add(a: u32, b: u32) -> u32 {
    let ag = (a & 0xFF00_FF00).wrapping_add(b & 0xFF00_FF00) & 0xFF00_FF00;
    let rb = (a & 0x00FF_00FF).wrapping_add(b & 0x00FF_00FF) & 0x00FF_00FF;
    ag | rb
}

/// チャンネルごとの平均（切り捨て）
#[inline(always)]
fn avg(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xFEFE_FEFE) >> 1).wrapping_add(a & b)
}

#[inline(always)]
fn select(l: u32, t: u32, tl: u32) -> u32 {
    // 予測値（L + T - TL）との距離は、L からは |T - TL|、T からは |L - TL|
    let dist = |a: u32, b: u32| (0..4).map(|i| (a >> (i * 8) & 0xFF).abs_diff(b >> (i * 8) & 0xFF)).sum::<u32>();
    if dist(t, tl) < dist(l, tl) { l } else { t }
}

#[inline(always)]
fn clamp_add_subtract_full(l: u32, t: u32, tl: u32) -> u32 {
    let ch = |shift: u32| {
        let v = (l >> shift & 0xFF) as i32 + (t >> shift & 0xFF) as i32 - (tl >> shift & 0xFF) as i32;
        (v.clamp(0, 255) as u32) << shift
    };
    ch(0) | ch(8) | ch(16) | ch(24)
}

#[inline(always)]
fn clamp_add_subtract_half(a: u32, b: u32) -> u32 {
    let ch = |shift: u32| {
        let (a, b) = ((a >> shift & 0xFF) as i32, (b >> shift & 0xFF) as i32);
        ((a + (a - b) / 2).clamp(0, 255) as u32) << shift
    };
    ch(0) | ch(8) | ch(16) | ch(24)
}

/// 予測の変換を戻す。その場で、左上から順に
fn unpredict(pixels: &mut [u32], width: usize, bits: u32, modes: &[u32], modes_width: usize) {
    let Some(first) = pixels.get_mut(..width) else { return };
    first[0] = add(first[0], 0xFF00_0000);
    for x in 1..width {
        first[x] = add(first[x], first[x - 1]);
    }
    let rows = pixels.len() / width;
    for y in 1..rows {
        let (done, rest) = pixels.split_at_mut(y * width);
        // up[i] は cur[i] の真上。右端の画素の「右上」は、この行の左端になる
        let up = &done[(y - 1) * width..];
        let cur = &mut rest[..width];
        cur[0] = add(cur[0], up[0]);
        let mode_row = &modes[(y >> bits) * modes_width..];
        let mut x = 1;
        while x < width {
            let end = (((x >> bits) + 1) << bits).min(width);
            let mode = mode_row[x >> bits] >> 8 & 0xF;
            // 右上を見る種類は、行の右端だけ別に扱う
            let tr = |cur: &[u32], x: usize| if x + 1 < width { up[x + 1] } else { cur[0] };
            macro_rules! each {
                (|$l:ident, $x:ident, $cur:ident| $pred:expr) => {
                    for $x in x..end {
                        let $l = cur[$x - 1];
                        let pred = {
                            let $cur = &*cur;
                            $pred
                        };
                        cur[$x] = add(cur[$x], pred);
                    }
                };
            }
            match mode {
                0 | 14 | 15 => each!(|_l, _x, _c| 0xFF00_0000),
                1 => each!(|l, _x, _c| l),
                2 => each!(|_l, x, _c| up[x]),
                3 => each!(|_l, x, c| tr(c, x)),
                4 => each!(|_l, x, _c| up[x - 1]),
                5 => each!(|l, x, c| avg(avg(l, tr(c, x)), up[x])),
                6 => each!(|l, x, _c| avg(l, up[x - 1])),
                7 => each!(|l, x, _c| avg(l, up[x])),
                8 => each!(|_l, x, _c| avg(up[x - 1], up[x])),
                9 => each!(|_l, x, c| avg(up[x], tr(c, x))),
                10 => each!(|l, x, c| avg(avg(l, up[x - 1]), avg(up[x], tr(c, x)))),
                11 => each!(|l, x, _c| select(l, up[x], up[x - 1])),
                12 => each!(|l, x, _c| clamp_add_subtract_full(l, up[x], up[x - 1])),
                _ => each!(|l, x, _c| clamp_add_subtract_half(avg(l, up[x]), up[x - 1])),
            }
            x = end;
        }
    }
}

/// 色の変換を戻す
fn uncolor(pixels: &mut [u32], width: usize, bits: u32, elements: &[u32], elements_width: usize) {
    let delta = |t: u32, c: u32| ((t as u8 as i8 as i32 * c as u8 as i8 as i32) >> 5) as u32;
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let element_row = &elements[(y >> bits) * elements_width..];
        for (block, run) in row.chunks_mut(1 << bits).enumerate() {
            let e = element_row[block];
            let (red_to_blue, green_to_blue, green_to_red) = (e >> 16 & 0xFF, e >> 8 & 0xFF, e & 0xFF);
            for p in run {
                let green = *p >> 8 & 0xFF;
                let red = (*p >> 16).wrapping_add(delta(green_to_red, green)) & 0xFF;
                let blue = p.wrapping_add(delta(green_to_blue, green)).wrapping_add(delta(red_to_blue, red)) & 0xFF;
                *p = *p & 0xFF00_FF00 | red << 16 | blue;
            }
        }
    }
}

/// 画像 1 枚を読む。`size` を渡すと、ヘッダのない流れ（ALPH の中身）として読む。戻り値は（画素、幅、高さ）
pub fn decode(data: &[u8], size: Option<(u32, u32)>) -> Result<(Vec<u32>, u32, u32), Error> {
    let mut bits = Bits::new(data);
    let (width, height) = match size {
        Some(size) => size,
        None => {
            if bits.read(8) != 0x2F {
                return Err(Error::Broken);
            }
            let (width, height) = (bits.read(14) + 1, bits.read(14) + 1);
            bits.read(1); // 透明度を使っているかの印（当てにしない）
            if bits.read(3) != 0 {
                return Err(Error::Unsupported);
            }
            (width, height)
        }
    };
    if width as u64 * height as u64 > crate::MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    let (width, height) = (width as usize, height as usize);
    let mut s = Scratch::default();

    // 変換は読んだ順の逆に戻す。色の表が画素を詰めると、それ以降の幅が変わる
    let mut transforms: Vec<Transform> = Vec::new();
    let mut seen = [false; 4];
    let mut coded_width = width;
    while bits.read(1) == 1 {
        let kind = bits.read(2) as usize;
        if core::mem::replace(&mut seen[kind], true) {
            return Err(Error::Broken);
        }
        transforms.push(match kind {
            0 | 1 => {
                let block = bits.read(3) + 2;
                let sub_width = div_round_up(coded_width, block);
                let data = image_data(&mut bits, sub_width, div_round_up(height, block), false, &mut s)?;
                if kind == 0 {
                    Transform::Predictor { bits: block, data, width: sub_width }
                } else {
                    Transform::Color { bits: block, data, width: sub_width }
                }
            }
            2 => Transform::SubtractGreen,
            _ => {
                let count = bits.read(8) as usize + 1;
                let mut table = image_data(&mut bits, count, 1, false, &mut s)?;
                for i in 1..count {
                    table[i] = add(table[i], table[i - 1]);
                }
                // 表にない番号は透明な黒
                table.resize(256, 0);
                let pack = match count {
                    0..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                let full = coded_width;
                coded_width = div_round_up(coded_width, pack);
                Transform::Palette { bits: pack, table, width: full }
            }
        });
    }

    let mut pixels = image_data(&mut bits, coded_width, height, true, &mut s)?;
    for transform in transforms.iter().rev() {
        match transform {
            Transform::Predictor { bits, data, width: sub_width } => {
                let width = pixels.len() / height;
                unpredict(&mut pixels, width, *bits, data, *sub_width);
            }
            Transform::Color { bits, data, width: sub_width } => {
                let width = pixels.len() / height;
                uncolor(&mut pixels, width, *bits, data, *sub_width);
            }
            Transform::SubtractGreen => {
                for p in &mut pixels {
                    let green = *p >> 8 & 0xFF;
                    *p = *p & 0xFF00_FF00 | (*p & 0x00FF_00FF).wrapping_add(green << 16 | green) & 0x00FF_00FF;
                }
            }
            Transform::Palette { bits: 0, table, .. } => {
                for p in &mut pixels {
                    *p = table[(*p >> 8 & 0xFF) as usize];
                }
            }
            Transform::Palette { bits, table, width: full } => {
                let packed_width = pixels.len() / height;
                let mut out: Vec<u32> = zeroed(full * height)?;
                let (per, each) = (1usize << bits, 8 >> bits);
                let mask = (1u32 << each) - 1;
                for (src, dst) in pixels.chunks_exact(packed_width).zip(out.chunks_exact_mut(*full)) {
                    for (&p, run) in src.iter().zip(dst.chunks_mut(per)) {
                        let packed = p >> 8 & 0xFF;
                        for (i, d) in run.iter_mut().enumerate() {
                            *d = table[(packed >> (i as u32 * each) & mask) as usize];
                        }
                    }
                }
                pixels = out;
            }
        }
    }
    Ok((pixels, width as u32, height as u32))
}

/// ヘッダから大きさを読む
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 5 || data[0] != 0x2F {
        return None;
    }
    let v = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
    Some(((v & 0x3FFF) + 1, (v >> 14 & 0x3FFF) + 1))
}
