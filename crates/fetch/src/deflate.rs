//! DEFLATE（RFC 1951）、zlib（RFC 1950）、gzip（RFC 1952）の逐次圧縮。固定ハフマンの 1 ブロックにする

use alloc::vec;
use alloc::vec::Vec;

use crate::inflate::{Format, adler32, crc32};

const WINDOW: usize = 32 * 1024;
const HASH: usize = 1 << 15;
const NONE: u32 = u32::MAX;
/// 同じ並びを探して戻る回数の上限
const DEPTH: usize = 48;
const MIN: usize = 3;
const MAX: usize = 258;

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];

pub struct Deflate {
    format: Format,
    out: Vec<u8>,
    acc: u64,
    bits: u32,
    check: u32,
    total: u32,
    /// 直近の 32KB と、これから圧縮する分
    buf: Vec<u8>,
    head: Vec<u32>,
    prev: Vec<u32>,
}

impl Deflate {
    /// Auto は zlib として包む
    pub fn new(format: Format) -> Deflate {
        let out = match format {
            Format::Raw => Vec::new(),
            Format::Zlib | Format::Auto => vec![0x78, 0x9C],
            Format::Gzip => vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 255],
        };
        let check = if format == Format::Gzip { 0 } else { 1 };
        let mut d = Deflate { format, out, acc: 0, bits: 0, check, total: 0, buf: Vec::new(), head: vec![NONE; HASH], prev: Vec::new() };
        d.put(1, 1); // 最後のブロック
        d.put(1, 2); // 固定ハフマン
        d
    }

    fn put(&mut self, value: u32, n: u32) {
        self.acc |= (value as u64) << self.bits;
        self.bits += n;
        while self.bits >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    // ハフマン符号は上のビットから並べる
    fn code(&mut self, code: u32, n: u32) {
        self.put(code.reverse_bits() >> (32 - n), n);
    }

    fn symbol(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xC0 + s - 280, 8),
        }
    }

    fn copy(&mut self, len: usize, dist: usize) {
        let i = LEN_BASE.partition_point(|&b| b as usize <= len) - 1;
        self.symbol(257 + i as u32);
        self.put((len - LEN_BASE[i] as usize) as u32, LEN_EXTRA[i] as u32);
        let i = DIST_BASE.partition_point(|&b| b as usize <= dist) - 1;
        self.code(i as u32, 5);
        self.put((dist - DIST_BASE[i] as usize) as u32, (i as u32 / 2).saturating_sub(1));
    }

    fn hash(&self, i: usize) -> usize {
        let b = &self.buf[i..i + 3];
        ((u32::from_le_bytes([b[0], b[1], b[2], 0])).wrapping_mul(0x9E37_79B1) >> 17) as usize
    }

    fn insert(&mut self, i: usize) {
        if i + MIN <= self.buf.len() {
            let h = self.hash(i);
            self.prev[i] = self.head[h];
            self.head[h] = i as u32;
        }
    }

    // i から始まる並びと同じ、前の並びの（長さ、距離）
    fn longest(&self, i: usize) -> (usize, usize) {
        let limit = (self.buf.len() - i).min(MAX);
        if limit < MIN {
            return (0, 0);
        }
        let mut best = (0, 0);
        let mut at = self.head[self.hash(i)];
        for _ in 0..DEPTH {
            if at == NONE || i - at as usize > WINDOW {
                break;
            }
            let from = at as usize;
            let n = (0..limit).take_while(|&k| self.buf[from + k] == self.buf[i + k]).count();
            if n > best.0 {
                best = (n, i - from);
                if n == limit {
                    break;
                }
            }
            at = self.prev[from];
        }
        best
    }

    /// data を圧縮する
    pub fn feed(&mut self, data: &[u8]) {
        for data in data.chunks(1 << 20) {
            self.check = if self.format == Format::Gzip { crc32(self.check, data) } else { adler32(self.check, data) };
            self.total = self.total.wrapping_add(data.len() as u32);
            // 参照されない古い分を捨てる
            if self.buf.len() > WINDOW * 4 {
                let cut = self.buf.len() - WINDOW;
                self.buf.drain(..cut);
                self.prev.drain(..cut);
                let back = |v: &mut u32| *v = if *v == NONE || (*v as usize) < cut { NONE } else { *v - cut as u32 };
                self.prev.iter_mut().for_each(back);
                self.head.iter_mut().for_each(back);
            }
            let mut i = self.buf.len();
            self.buf.extend_from_slice(data);
            self.prev.resize(self.buf.len(), NONE);
            while i < self.buf.len() {
                let (len, dist) = self.longest(i);
                let n = if len >= MIN {
                    self.copy(len, dist);
                    len
                } else {
                    self.symbol(self.buf[i] as u32);
                    1
                };
                (i..i + n).for_each(|k| self.insert(k));
                i += n;
            }
        }
    }

    /// ここまでにできた分を取り出す
    pub fn take(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.out)
    }

    /// 終わりを書いて、残りを取り出す
    pub fn finish(&mut self) -> Vec<u8> {
        self.symbol(256);
        if self.bits > 0 {
            self.put(0, 8 - self.bits);
        }
        match self.format {
            Format::Raw => {}
            Format::Zlib | Format::Auto => self.out.extend(self.check.to_be_bytes()),
            Format::Gzip => {
                self.out.extend(self.check.to_le_bytes());
                self.out.extend(self.total.to_le_bytes());
            }
        }
        self.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inflate::decompress;

    #[test]
    fn round_trip() {
        let mut seed = 1u32;
        let mut noise = |n: usize, m: u32| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    ((seed >> 16) % m) as u8
                })
                .collect()
        };
        let cases = [Vec::new(), b"a".to_vec(), vec![7; 100_000], b"abcabcabcabc".repeat(5000), noise(300_000, 256), noise(300_000, 3)];
        for data in &cases {
            for format in [Format::Raw, Format::Zlib, Format::Gzip] {
                for step in [1000, 70_000, usize::MAX] {
                    let mut d = Deflate::new(format);
                    let mut out = Vec::new();
                    for part in data.chunks(step) {
                        d.feed(part);
                        out.extend(d.take());
                    }
                    out.extend(d.finish());
                    assert_eq!(decompress(format, &out, 1 << 20).as_ref(), Some(data));
                }
            }
        }
    }
}
