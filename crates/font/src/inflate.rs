// zlib（RFC 1950）の展開。WOFF の表を戻すのに使う。全体が手元にあるものを一度に展開する
use alloc::vec::Vec;

const MAX_BITS: usize = 15;

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u32,
    count: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Option<()> {
        while self.count < n {
            let b = *self.data.get(self.at)?;
            self.at += 1;
            self.hold |= (b as u32) << self.count;
            self.count += 8;
        }
        Some(())
    }

    fn take(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        self.need(n)?;
        let v = self.hold & ((1u32 << n) - 1);
        self.hold >>= n;
        self.count -= n;
        Some(v)
    }
}

// 正準ハフマン符号（puff.c と同じ、個数と並びで引く形）
struct Huffman {
    count: [u16; MAX_BITS + 1],
    symbol: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Option<Huffman> {
        let mut count = [0u16; MAX_BITS + 1];
        for &l in lengths {
            count[l as usize] += 1;
        }
        let mut left = 1i32;
        for len in 1..=MAX_BITS {
            left = (left << 1) - count[len] as i32;
            if left < 0 {
                return None;
            }
        }
        let mut offs = [0u16; MAX_BITS + 2];
        for len in 1..=MAX_BITS {
            offs[len + 1] = offs[len] + count[len];
        }
        let mut symbol = alloc::vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbol[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Some(Huffman { count, symbol })
    }

    fn decode(&self, bits: &mut Bits) -> Option<usize> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..=MAX_BITS {
            code |= bits.take(1)? as i32;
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

const LEN_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] =
    [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn codes(bits: &mut Bits, out: &mut Vec<u8>, max: usize, lit: &Huffman, dist: &Huffman) -> Option<()> {
    loop {
        let sym = lit.decode(bits)?;
        match sym {
            0..=255 => {
                if out.len() >= max {
                    return None;
                }
                out.push(sym as u8);
            }
            256 => return Some(()),
            _ => {
                let s = sym - 257;
                let len = *LEN_BASE.get(s)? as usize + bits.take(*LEN_EXTRA.get(s)? as u32)? as usize;
                let d = dist.decode(bits)?;
                let distance = *DIST_BASE.get(d)? as usize + bits.take(*DIST_EXTRA.get(d)? as u32)? as usize;
                if distance > out.len() || out.len() + len > max {
                    return None;
                }
                for _ in 0..len {
                    out.push(out[out.len() - distance]);
                }
            }
        }
    }
}

/// zlib で包まれたデータを展開する。max バイトを超えたら None
pub fn zlib(data: &[u8], max: usize) -> Option<Vec<u8>> {
    if data.len() < 2 || data[0] & 0x0F != 8 || (((data[0] as u32) << 8) | data[1] as u32) % 31 != 0 {
        return None;
    }
    let mut bits = Bits { data, at: 2, hold: 0, count: 0 };
    let mut out = Vec::new();
    loop {
        let last = bits.take(1)?;
        match bits.take(2)? {
            0 => {
                bits.hold = 0;
                bits.count = 0;
                let head = data.get(bits.at..bits.at + 4)?;
                let len = u16::from_le_bytes([head[0], head[1]]) as usize;
                if u16::from_le_bytes([head[2], head[3]]) != !(len as u16) {
                    return None;
                }
                bits.at += 4;
                if out.len() + len > max {
                    return None;
                }
                out.extend_from_slice(data.get(bits.at..bits.at + len)?);
                bits.at += len;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                let lit = Huffman::new(&l)?;
                let dist = Huffman::new(&[5u8; 30])?;
                codes(&mut bits, &mut out, max, &lit, &dist)?;
            }
            2 => {
                let nlen = bits.take(5)? as usize + 257;
                let ndist = bits.take(5)? as usize + 1;
                let ncode = bits.take(4)? as usize + 4;
                const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut l = [0u8; 320];
                for &o in ORDER.iter().take(ncode) {
                    l[o] = bits.take(3)? as u8;
                }
                let cl = Huffman::new(&l[..19])?;
                let mut lens = [0u8; 320];
                let mut i = 0;
                while i < nlen + ndist {
                    let sym = cl.decode(&mut bits)?;
                    if sym < 16 {
                        lens[i] = sym as u8;
                        i += 1;
                    } else {
                        let (prev, rep) = match sym {
                            16 => (*lens.get(i.checked_sub(1)?)?, 3 + bits.take(2)? as usize),
                            17 => (0, 3 + bits.take(3)? as usize),
                            _ => (0, 11 + bits.take(7)? as usize),
                        };
                        if i + rep > nlen + ndist {
                            return None;
                        }
                        lens[i..i + rep].fill(prev);
                        i += rep;
                    }
                }
                let lit = Huffman::new(&lens[..nlen])?;
                let dist = Huffman::new(&lens[nlen..nlen + ndist])?;
                codes(&mut bits, &mut out, max, &lit, &dist)?;
            }
            _ => return None,
        }
        if last == 1 {
            return Some(out);
        }
    }
}
