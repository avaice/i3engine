//! ビット読み出し（RBSP 用。末尾に 0 のパディングを足したバッファを渡す）

pub struct BitReader<'a> {
    d: &'a [u8],
    pos: usize,
    end: usize,
}

/// パディングの長さ
pub const PAD: usize = 16;

impl<'a> BitReader<'a> {
    /// `d` は末尾に `PAD` バイト以上の 0 を持つこと。`len` は本体のバイト数
    pub fn new(d: &'a [u8], len: usize) -> Self {
        debug_assert!(d.len() >= len + PAD);
        BitReader { d, pos: 0, end: len * 8 }
    }
    #[inline]
    pub fn pos(&self) -> usize {
        self.pos
    }
    #[inline]
    pub fn set_pos(&mut self, p: usize) {
        self.pos = p;
    }
    /// 末尾を越えて読んだか
    #[inline]
    pub fn overrun(&self) -> bool {
        self.pos > self.end
    }
    /// 本体のバイト数
    pub fn len(&self) -> usize {
        self.end / 8
    }
    #[inline]
    #[allow(dead_code)]
    pub fn bits_left(&self) -> usize {
        self.end.saturating_sub(self.pos)
    }
    #[inline]
    pub fn data(&self) -> &'a [u8] {
        self.d
    }
    /// 次の 32 ビットを読み進めずに返す
    #[inline]
    pub fn peek32(&self) -> u32 {
        let i = self.pos >> 3;
        if i + 8 > self.d.len() {
            return 0;
        }
        let v = u64::from_be_bytes([
            self.d[i],
            self.d[i + 1],
            self.d[i + 2],
            self.d[i + 3],
            self.d[i + 4],
            self.d[i + 5],
            self.d[i + 6],
            self.d[i + 7],
        ]);
        (v << (self.pos & 7) >> 32) as u32
    }
    /// n ビット（0..=32）を読まずに返す
    #[inline]
    pub fn peek(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { self.peek32() >> (32 - n) }
    }
    #[inline]
    pub fn skip(&mut self, n: u32) {
        self.pos += n as usize;
    }
    #[inline]
    pub fn read(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.pos += n as usize;
        v
    }
    #[inline]
    pub fn bit(&mut self) -> bool {
        self.read(1) != 0
    }
    /// ue(v)。壊れていれば大きな値を返す
    #[inline]
    pub fn ue(&mut self) -> u32 {
        let w = self.peek32();
        let lz = w.leading_zeros();
        if lz >= 16 {
            return self.ue_long();
        }
        let len = 2 * lz + 1;
        self.pos += len as usize;
        (w >> (32 - len)) - 1
    }
    #[cold]
    fn ue_long(&mut self) -> u32 {
        let mut lz = 0u32;
        while lz < 32 && self.pos <= self.end && !self.bit() {
            lz += 1;
        }
        if lz >= 32 || self.pos > self.end {
            self.pos = self.end + 1;
            return u32::MAX;
        }
        let v = self.read(lz);
        ((1u64 << lz) - 1 + v as u64).min(u32::MAX as u64) as u32
    }
    #[inline]
    pub fn se(&mut self) -> i32 {
        let k = self.ue();
        if k == u32::MAX {
            return 0;
        }
        if k & 1 != 0 { ((k >> 1) + 1) as i32 } else { -((k >> 1) as i32) }
    }
    /// te(v)（範囲 max）
    #[inline]
    pub fn te(&mut self, max: u32) -> u32 {
        if max > 1 { self.ue() } else { 1 - self.read(1) }
    }
    /// バイト境界か
    #[inline]
    #[allow(dead_code)]
    pub fn aligned(&self) -> bool {
        self.pos & 7 == 0
    }
    /// more_rbsp_data(): 末尾の stop bit より前に読むデータがあるか
    pub fn more_rbsp_data(&self) -> bool {
        if self.pos >= self.end {
            return false;
        }
        // 最後の 1 のビットを探す
        let mut i = self.end / 8;
        while i > 0 && self.d[i - 1] == 0 {
            i -= 1;
        }
        if i == 0 {
            return false;
        }
        let last = self.d[i - 1];
        let stop = (i - 1) * 8 + 7 - last.trailing_zeros() as usize;
        self.pos < stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn buf(b: &[u8]) -> alloc::vec::Vec<u8> {
        let mut v = b.to_vec();
        v.extend_from_slice(&[0; PAD]);
        v
    }
    #[test]
    fn read_bits() {
        let v = buf(&[0b1010_1100, 0xFF, 0x00, 0x81]);
        let mut r = BitReader::new(&v, 4);
        assert_eq!(r.read(3), 0b101);
        assert_eq!(r.read(5), 0b01100);
        assert_eq!(r.read(8), 0xFF);
        assert_eq!(r.peek(8), 0);
        assert_eq!(r.read(16), 0x0081);
        assert!(!r.overrun());
        r.read(1);
        assert!(r.overrun());
    }
    #[test]
    fn exp_golomb() {
        // 1 | 010 | 011 | 00100 | 00101 | 00110 | 00111
        let v = buf(&[0b1010_0110, 0b0100_0010, 0b1001_1000, 0b1110_0000]);
        let mut r = BitReader::new(&v, 4);
        assert_eq!(r.ue(), 0);
        assert_eq!(r.ue(), 1);
        assert_eq!(r.ue(), 2);
        assert_eq!(r.ue(), 3);
        assert_eq!(r.ue(), 4);
        assert_eq!(r.ue(), 5);
        assert_eq!(r.ue(), 6);
        let mut r = BitReader::new(&v, 4);
        assert_eq!(r.se(), 0);
        assert_eq!(r.se(), 1);
        assert_eq!(r.se(), -1);
        assert_eq!(r.se(), 2);
        assert_eq!(r.se(), -2);
    }
    #[test]
    fn long_ue() {
        // 19 個の 0、1、19 ビットの 0
        let mut v = alloc::vec![0u8; 6];
        v[2] = 0x10; // ビット 20 が 1
        v[3] = 0x00;
        v[4] = 0x00;
        v[5] = 0x01;
        let v = buf(&v);
        let mut r = BitReader::new(&v, 6);
        assert_eq!(r.ue(), (1 << 19) - 1);
    }
    #[test]
    fn overrun_ue() {
        let v = buf(&[0, 0, 0, 0]);
        let mut r = BitReader::new(&v, 4);
        assert_eq!(r.ue(), u32::MAX);
        assert!(r.overrun());
    }
    #[test]
    fn more_data() {
        let v = buf(&[0b1100_0000]);
        let mut r = BitReader::new(&v, 1);
        assert!(r.more_rbsp_data());
        r.read(1);
        assert!(!r.more_rbsp_data());
    }
}
