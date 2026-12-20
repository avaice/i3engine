//! MSB から読むビット列。終端を越えたら 0 を返し、`overrun` で分かる
pub struct Bits<'a> {
    data: &'a [u8],
    pub pos: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }
    pub fn overrun(&self) -> bool {
        self.pos > self.data.len() * 8
    }
    pub fn bits_left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.pos)
    }
    /// 次の n ビット（n <= 25）。進めない
    #[inline(always)]
    pub fn peek(&self, n: u32) -> u32 {
        let byte = self.pos >> 3;
        let v = if byte + 4 <= self.data.len() {
            u32::from_be_bytes([self.data[byte], self.data[byte + 1], self.data[byte + 2], self.data[byte + 3]])
        } else {
            let mut v = 0u32;
            for i in 0..4 {
                v = (v << 8) | self.data.get(byte + i).copied().unwrap_or(0) as u32;
            }
            v
        };
        if n == 0 { 0 } else { (v << (self.pos & 7)) >> (32 - n) }
    }
    #[inline(always)]
    pub fn skip(&mut self, n: u32) {
        self.pos += n as usize;
    }
    #[inline(always)]
    pub fn read(&mut self, n: u32) -> u32 {
        if n > 25 {
            let hi = self.read(n - 16);
            return (hi << 16) | self.read(16);
        }
        let v = self.peek(n);
        self.pos += n as usize;
        v
    }
    #[inline(always)]
    pub fn bit(&mut self) -> bool {
        self.read(1) != 0
    }
    pub fn align(&mut self) {
        self.pos = (self.pos + 7) & !7;
    }
}
