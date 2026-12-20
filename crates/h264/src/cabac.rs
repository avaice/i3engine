//! CABAC の算術復号エンジン
use crate::tables::{CABAC_INIT_I, CABAC_INIT_PB0, CABAC_INIT_PB1, CABAC_INIT_PB2, RANGE_LPS, TRANS_LPS};

const fn build_next() -> ([u8; 128], [u8; 128]) {
    let mut m = [0u8; 128];
    let mut l = [0u8; 128];
    let mut s = 0;
    while s < 64 {
        let mut mps = 0;
        while mps < 2 {
            let i = s * 2 + mps;
            let nm = if s < 62 { s + 1 } else { s };
            m[i] = (nm * 2 + mps) as u8;
            l[i] = if s == 0 { (TRANS_LPS[0] as usize * 2 + (1 - mps)) as u8 } else { (TRANS_LPS[s] as usize * 2 + mps) as u8 };
            mps += 1;
        }
        s += 1;
    }
    (m, l)
}
static NEXT: ([u8; 128], [u8; 128]) = build_next();

pub struct Cabac<'a> {
    d: &'a [u8],
    pos: usize,
    range: u32,
    value: u32,
    s: i32,
    /// 文脈の状態: (pStateIdx << 1) | valMPS
    pub st: [u8; 1024],
}

impl<'a> Cabac<'a> {
    pub fn new(d: &'a [u8]) -> Cabac<'a> {
        Cabac { d, pos: 0, range: 510, value: 0, s: 0, st: [0; 1024] }
    }

    /// バイト位置 `pos` から算術復号を（再）開始する
    pub fn start(&mut self, pos: usize) {
        let b = |i: usize| self.d.get(i).copied().unwrap_or(0) as u32;
        self.value = b(pos) << 16 | b(pos + 1) << 8 | b(pos + 2);
        self.pos = pos + 3;
        self.s = 15;
        self.range = 510;
    }

    /// 文脈の初期化（I スライスなら `idc` は None）
    pub fn init_contexts(&mut self, idc: Option<u32>, qp: i32) {
        let t = match idc {
            None => &CABAC_INIT_I,
            Some(0) => &CABAC_INIT_PB0,
            Some(1) => &CABAC_INIT_PB1,
            _ => &CABAC_INIT_PB2,
        };
        let qp = qp.clamp(0, 51);
        for i in 0..1024 {
            let (m, n) = (t[i][0] as i32, t[i][1] as i32);
            let pre = (((m * qp) >> 4) + n).clamp(1, 126);
            self.st[i] = if pre <= 63 { ((63 - pre) << 1) as u8 } else { (((pre - 64) << 1) | 1) as u8 };
        }
    }

    #[inline(always)]
    fn refill(&mut self) {
        let b0 = self.d.get(self.pos).copied().unwrap_or(0) as u32;
        let b1 = self.d.get(self.pos + 1).copied().unwrap_or(0) as u32;
        self.value = (self.value << 16) | (b0 << 8) | b1;
        self.pos += 2;
        self.s += 16;
    }

    #[inline(always)]
    pub fn decision(&mut self, ctx: usize) -> u32 {
        if self.s < 8 {
            self.refill();
        }
        let st = self.st[ctx] as usize;
        let rlps = RANGE_LPS[st >> 1][((self.range >> 6) & 3) as usize] as u32;
        self.range -= rlps;
        let scaled = self.range << self.s;
        if self.value < scaled {
            self.st[ctx] = NEXT.0[st];
            if self.range < 256 {
                self.range <<= 1;
                self.s -= 1;
            }
            (st & 1) as u32
        } else {
            self.value -= scaled;
            self.st[ctx] = NEXT.1[st];
            let sh = rlps.leading_zeros() - 23;
            self.range = rlps << sh;
            self.s -= sh as i32;
            (st & 1) as u32 ^ 1
        }
    }

    #[inline(always)]
    pub fn bypass(&mut self) -> u32 {
        if self.s < 8 {
            self.refill();
        }
        self.s -= 1;
        let scaled = self.range << self.s;
        if self.value >= scaled {
            self.value -= scaled;
            1
        } else {
            0
        }
    }

    #[inline]
    pub fn terminate(&mut self) -> bool {
        if self.s < 8 {
            self.refill();
        }
        self.range -= 2;
        let scaled = self.range << self.s;
        if self.value >= scaled {
            true
        } else {
            if self.range < 256 {
                self.range <<= 1;
                self.s -= 1;
            }
            false
        }
    }

    /// 終端（PCM の直前）の後に、PCM サンプルが始まるバイト位置
    pub fn pcm_pos(&self) -> usize {
        let bits = self.pos as i64 * 8 - self.s as i64;
        ((bits + 7) >> 3) as usize
    }

    /// 読み込んだ位置が末尾を大きく越えたか
    pub fn overrun(&self) -> bool {
        self.pos > self.d.len() + 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// 規格 9.3.4.2 のエンコーダ（テスト用）
    struct Enc {
        low: u32,
        range: u32,
        outstanding: u32,
        first: bool,
        bits: Vec<u8>,
        st: [u8; 1024],
    }
    impl Enc {
        fn new() -> Enc {
            Enc { low: 0, range: 510, outstanding: 0, first: true, bits: Vec::new(), st: [0; 1024] }
        }
        fn put(&mut self, b: u8) {
            if self.first {
                self.first = false;
            } else {
                self.bits.push(b);
            }
            while self.outstanding > 0 {
                self.bits.push(1 - b);
                self.outstanding -= 1;
            }
        }
        fn renorm(&mut self) {
            while self.range < 256 {
                if self.low < 256 {
                    self.put(0);
                } else if self.low >= 512 {
                    self.low -= 512;
                    self.put(1);
                } else {
                    self.low -= 256;
                    self.outstanding += 1;
                }
                self.range <<= 1;
                self.low <<= 1;
            }
        }
        fn encode(&mut self, ctx: usize, bin: u32) {
            let st = self.st[ctx] as usize;
            let rlps = RANGE_LPS[st >> 1][((self.range >> 6) & 3) as usize] as u32;
            self.range -= rlps;
            if bin != (st & 1) as u32 {
                self.low += self.range;
                self.range = rlps;
                self.st[ctx] = NEXT.1[st];
            } else {
                self.st[ctx] = NEXT.0[st];
            }
            self.renorm();
        }
        fn bypass(&mut self, bin: u32) {
            self.low <<= 1;
            if bin != 0 {
                self.low += self.range;
            }
            if self.low >= 1024 {
                self.put(1);
                self.low -= 1024;
            } else if self.low < 512 {
                self.put(0);
            } else {
                self.low -= 512;
                self.outstanding += 1;
            }
        }
        fn terminate(&mut self, bin: u32) {
            self.range -= 2;
            if bin != 0 {
                self.low += self.range;
                self.range = 2;
                self.renorm();
                self.put(((self.low >> 9) & 1) as u8);
                let v = ((self.low >> 7) & 3) | 1;
                self.bits.push((v >> 1) as u8 & 1);
                self.bits.push(v as u8 & 1);
            } else {
                self.renorm();
            }
        }
        fn bytes(&self) -> Vec<u8> {
            let mut v = Vec::new();
            for c in self.bits.chunks(8) {
                let mut b = 0u8;
                for (i, &x) in c.iter().enumerate() {
                    b |= x << (7 - i);
                }
                v.push(b);
            }
            v
        }
    }

    fn lcg(s: &mut u32) -> u32 {
        *s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        *s >> 8
    }

    #[test]
    fn roundtrip_with_reference_encoder() {
        let mut seed = 12345u32;
        for trial in 0..20u32 {
            let mut e = Enc::new();
            let mut init = Cabac::new(&[]);
            init.init_contexts(Some(trial % 3), 20 + trial as i32);
            e.st = init.st;
            let mut ops = Vec::new();
            for _ in 0..3000 {
                let kind = lcg(&mut seed) % 10;
                let ctx = (lcg(&mut seed) % 64) as usize;
                let bin = if lcg(&mut seed) % 100 < 70 { 0 } else { 1 };
                match kind {
                    0 => {
                        e.bypass(bin);
                        ops.push((1u8, 0usize, bin));
                    }
                    1 if lcg(&mut seed) % 5 == 0 => {
                        e.terminate(0);
                        ops.push((2, 0, 0));
                    }
                    _ => {
                        e.encode(ctx, bin);
                        ops.push((0, ctx, bin));
                    }
                }
            }
            e.terminate(1);
            let mut data = e.bytes();
            let end = data.len();
            data.extend_from_slice(&[0; 8]);
            let mut dec = Cabac::new(&data);
            dec.st = init.st;
            dec.start(0);
            for (i, &(k, ctx, bin)) in ops.iter().enumerate() {
                let got = match k {
                    0 => dec.decision(ctx),
                    1 => dec.bypass(),
                    _ => dec.terminate() as u32,
                };
                assert_eq!(got, bin, "trial {trial} op {i}");
            }
            assert!(dec.terminate());
            assert_eq!(dec.pcm_pos(), end, "pcm position");
        }
    }

    #[test]
    fn context_init_known() {
        let mut c = Cabac::new(&[]);
        c.init_contexts(None, 26);
        // ctx 0: m=20 n=-15, qp 26 → (20*26>>4) - 15 = 17 → 63-17=46, MPS 0
        assert_eq!(c.st[0], 46 << 1);
    }
}
