//! ハフマン復号の表（先頭 10 ビットで引き、長い符号は二分探索）
use crate::bits::Bits;
use crate::tables::*;
use alloc::vec::Vec;

const FAST: u32 = 10;

pub struct Table {
    fast: Vec<u16>,
    /// (長さ, 符号, 記号) の長さ順
    slow: Vec<(u8, u32, u16)>,
    max_len: u32,
}

impl Table {
    pub fn build(codes: impl Iterator<Item = u32>, bits: &[u8]) -> Table {
        let mut fast = alloc::vec![0u16; 1 << FAST];
        let mut slow = Vec::new();
        let mut max_len = 0;
        for (sym, (c, &l)) in codes.zip(bits).enumerate() {
            let l = l as u32;
            max_len = max_len.max(l);
            if l <= FAST {
                let lo = (c << (FAST - l)) as usize;
                for e in &mut fast[lo..lo + (1 << (FAST - l))] {
                    *e = ((l as u16) << 9) | sym as u16;
                }
            } else {
                slow.push((l as u8, c, sym as u16));
            }
        }
        slow.sort_unstable();
        Table { fast, slow, max_len }
    }

    #[inline(always)]
    pub fn decode(&self, br: &mut Bits) -> Option<usize> {
        let e = self.fast[br.peek(FAST) as usize];
        if e != 0 {
            br.skip((e >> 9) as u32);
            return Some((e & 0x1ff) as usize);
        }
        let mut l = FAST + 1;
        while l <= self.max_len {
            let c = br.peek(l);
            if let Ok(i) = self.slow.binary_search_by(|&(sl, sc, _)| (sl as u32, sc).cmp(&(l, c))) {
                br.skip(l);
                return Some(self.slow[i].2 as usize);
            }
            l += 1;
        }
        None
    }
}

pub struct Huff {
    sf: Table,
    spec: [Table; 11],
}

impl Huff {
    pub fn new() -> Huff {
        let spec = core::array::from_fn(|i| Table::build(SPEC_CODES[i].iter().map(|&c| c as u32), SPEC_BITS[i]));
        Huff { sf: Table::build(SF_CODES.iter().copied(), &SF_BITS), spec }
    }
    /// スケールファクタの差分（-60..60）
    pub fn scalefactor(&self, br: &mut Bits) -> Option<i32> {
        self.sf.decode(br).map(|i| i as i32 - 60)
    }
    /// スペクトルの符号語（book は 1..=11）。記号の番号を返す
    #[inline(always)]
    pub fn spectral(&self, book: u8, br: &mut Bits) -> Option<usize> {
        self.spec[book as usize - 1].decode(br)
    }
}
