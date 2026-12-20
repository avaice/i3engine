//! CAVLC の符号表と残差ブロックの復号
use crate::Error;
use crate::bits::BitReader;
use crate::tables::*;
use alloc::vec::Vec;

#[derive(Clone, Copy, Default)]
struct Ent {
    len: u8,
    sub_bits: u8,
    sym: u16,
}

/// 2 段の符号表
pub struct Vlc {
    l1: Vec<Ent>,
    sub: Vec<Ent>,
    bits: u32,
}

impl Vlc {
    /// `codes`: (符号, 長さ, 値)
    fn build(codes: &[(u32, u8, u16)], bits: u32) -> Vlc {
        let maxlen = codes.iter().map(|c| c.1 as u32).max().unwrap_or(1);
        let bits = bits.min(maxlen);
        let mut l1 = alloc::vec![Ent::default(); 1 << bits];
        let mut sub: Vec<Ent> = Vec::new();
        for &(code, len, sym) in codes.iter().filter(|c| c.1 as u32 <= bits) {
            let base = (code << (bits - len as u32)) as usize;
            for e in &mut l1[base..base + (1 << (bits - len as u32))] {
                *e = Ent { len, sub_bits: 0, sym };
            }
        }
        for prefix in 0..(1u32 << bits) {
            let group: Vec<&(u32, u8, u16)> = codes
                .iter()
                .filter(|c| c.1 as u32 > bits && (c.0 >> (c.1 as u32 - bits)) == prefix)
                .collect();
            if group.is_empty() {
                continue;
            }
            let sb = group.iter().map(|c| c.1 as u32 - bits).max().unwrap();
            let start = sub.len();
            sub.resize(start + (1 << sb), Ent::default());
            for &&(code, len, sym) in &group {
                let rl = len as u32 - bits;
                let low = code & ((1 << rl) - 1);
                let base = (low << (sb - rl)) as usize;
                for e in &mut sub[start + base..start + base + (1 << (sb - rl))] {
                    *e = Ent { len: rl as u8, sub_bits: 0, sym };
                }
            }
            l1[prefix as usize] = Ent { len: 0, sub_bits: sb as u8, sym: start as u16 };
        }
        Vlc { l1, sub, bits }
    }

    /// 1 つ読む。符号が無ければ `u16::MAX`
    #[inline]
    fn read(&self, r: &mut BitReader) -> u16 {
        let w = r.peek32();
        let e = self.l1[(w >> (32 - self.bits)) as usize];
        if e.sub_bits == 0 {
            if e.len == 0 {
                return u16::MAX;
            }
            r.skip(e.len as u32);
            e.sym
        } else {
            let idx = ((w << self.bits) >> (32 - e.sub_bits as u32)) as usize;
            let e2 = self.sub[e.sym as usize + idx];
            if e2.len == 0 {
                return u16::MAX;
            }
            r.skip(self.bits + e2.len as u32);
            e2.sym
        }
    }
}

pub struct Tables {
    token: [Vlc; 4],
    cdc_token: Vlc,
    tz: [Vlc; 15],
    cdc_tz: [Vlc; 3],
    run: [Vlc; 7],
}

impl Tables {
    pub fn new() -> Tables {
        let token = core::array::from_fn(|t| {
            let codes: Vec<_> = (0..68)
                .filter(|&i| COEFF_TOKEN_LEN[t][i] != 0)
                .map(|i| (COEFF_TOKEN_BITS[t][i] as u32, COEFF_TOKEN_LEN[t][i], i as u16))
                .collect();
            Vlc::build(&codes, 8)
        });
        let cdc: Vec<_> =
            (0..20).filter(|&i| CDC_TOKEN_LEN[i] != 0).map(|i| (CDC_TOKEN_BITS[i] as u32, CDC_TOKEN_LEN[i], i as u16)).collect();
        let tz = core::array::from_fn(|k| {
            let codes: Vec<_> = (0..16)
                .filter(|&i| TOTAL_ZEROS_LEN[k][i] != 0)
                .map(|i| (TOTAL_ZEROS_BITS[k][i] as u32, TOTAL_ZEROS_LEN[k][i], i as u16))
                .collect();
            Vlc::build(&codes, 9)
        });
        let cdc_tz = core::array::from_fn(|k| {
            let codes: Vec<_> = (0..4)
                .filter(|&i| CDC_ZEROS_LEN[k][i] != 0)
                .map(|i| (CDC_ZEROS_BITS[k][i] as u32, CDC_ZEROS_LEN[k][i], i as u16))
                .collect();
            Vlc::build(&codes, 3)
        });
        let run = core::array::from_fn(|k| {
            let codes: Vec<_> = (0..16)
                .filter(|&i| RUN_LEN[k][i] != 0)
                .map(|i| (RUN_BITS[k][i] as u32, RUN_LEN[k][i], i as u16))
                .collect();
            Vlc::build(&codes, 8)
        });
        Tables { token, cdc_token: Vlc::build(&cdc, 8), tz, cdc_tz, run }
    }
}

/// 残差ブロックを読む。`nc` は隣接ブロックの係数の数から決めた値（色差 DC は -1）。
/// `max_coeff` は 4（色差 DC）・15・16。`out` に（ブロック内の位置、値）を入れ、個数を返す
pub fn residual_block(
    r: &mut BitReader,
    t: &Tables,
    nc: i32,
    max_coeff: usize,
    out: &mut [(u8, i32)],
) -> Result<usize, Error> {
    let sym = if nc < 0 {
        t.cdc_token.read(r)
    } else if nc < 2 {
        t.token[0].read(r)
    } else if nc < 4 {
        t.token[1].read(r)
    } else if nc < 8 {
        t.token[2].read(r)
    } else {
        t.token[3].read(r)
    };
    if sym == u16::MAX {
        return Err(Error::Invalid);
    }
    let tc = (sym >> 2) as usize;
    let t1 = (sym & 3) as usize;
    if tc == 0 {
        return Ok(0);
    }
    if tc > max_coeff || t1 > tc {
        return Err(Error::Invalid);
    }
    let mut levels = [0i32; 16];
    let mut suffix_len = if tc > 10 && t1 < 3 { 1 } else { 0 };
    for i in 0..tc {
        if i < t1 {
            levels[i] = 1 - 2 * r.read(1) as i32;
            continue;
        }
        let prefix = r.peek32().leading_zeros();
        if prefix > 25 || r.overrun() {
            return Err(Error::Invalid);
        }
        r.skip(prefix + 1);
        let mut code = (prefix.min(15) << suffix_len) as i32;
        if suffix_len > 0 || prefix >= 14 {
            let size = if prefix == 14 && suffix_len == 0 {
                4
            } else if prefix >= 15 {
                prefix - 3
            } else {
                suffix_len
            };
            if size > 0 {
                code += r.read(size) as i32;
            }
        }
        if prefix >= 15 && suffix_len == 0 {
            code += 15;
        }
        if prefix >= 16 {
            code += (1 << (prefix - 3)) - 4096;
        }
        if i == t1 && t1 < 3 {
            code += 2;
        }
        let level = if code & 1 == 0 { (code + 2) >> 1 } else { (-code - 1) >> 1 };
        if suffix_len == 0 {
            suffix_len = 1;
        }
        if level.abs() > (3 << (suffix_len - 1)) && suffix_len < 6 {
            suffix_len += 1;
        }
        levels[i] = level;
    }
    let mut zeros_left = 0usize;
    if tc < max_coeff {
        let tz = if max_coeff == 4 { t.cdc_tz[tc - 1].read(r) } else { t.tz[tc - 1].read(r) };
        if tz == u16::MAX || tz as usize + tc > max_coeff {
            return Err(Error::Invalid);
        }
        zeros_left = tz as usize;
    }
    let mut pos = tc + zeros_left - 1;
    for i in 0..tc {
        out[i] = (pos as u8, levels[i]);
        if i + 1 < tc {
            let mut run = 0;
            if zeros_left > 0 {
                let v = t.run[zeros_left.min(7) - 1].read(r);
                if v == u16::MAX || v as usize > zeros_left {
                    return Err(Error::Invalid);
                }
                run = v as usize;
                zeros_left -= run;
            }
            pos -= 1 + run;
        }
    }
    Ok(tc)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 符号表が完全な前置符号になっていること（Kraft の和が 1 以下で、前置関係がない）
    fn check_prefix(codes: &[(u32, u8)]) {
        let mut sum = 0u64;
        for (i, &(c, l)) in codes.iter().enumerate() {
            sum += 1u64 << (32 - l as u32);
            for (j, &(c2, l2)) in codes.iter().enumerate() {
                if i != j && l <= l2 {
                    assert_ne!(c2 >> (l2 - l), c, "prefix clash {i} {j}");
                }
            }
        }
        assert!(sum <= 1u64 << 32);
    }

    #[test]
    fn tables_are_prefix_codes() {
        for t in 0..3 {
            let v: Vec<_> = (0..68).filter(|&i| COEFF_TOKEN_LEN[t][i] != 0).map(|i| (COEFF_TOKEN_BITS[t][i] as u32, COEFF_TOKEN_LEN[t][i])).collect();
            assert_eq!(v.len(), 62, "table {t}");
            check_prefix(&v);
        }
        let v: Vec<_> = (0..20).filter(|&i| CDC_TOKEN_LEN[i] != 0).map(|i| (CDC_TOKEN_BITS[i] as u32, CDC_TOKEN_LEN[i])).collect();
        assert_eq!(v.len(), 14);
        check_prefix(&v);
        for k in 0..15 {
            let v: Vec<_> = (0..16).filter(|&i| TOTAL_ZEROS_LEN[k][i] != 0).map(|i| (TOTAL_ZEROS_BITS[k][i] as u32, TOTAL_ZEROS_LEN[k][i])).collect();
            assert_eq!(v.len(), 16 - k, "tz {k}");
            check_prefix(&v);
        }
        for k in 0..3 {
            let v: Vec<_> = (0..4).filter(|&i| CDC_ZEROS_LEN[k][i] != 0).map(|i| (CDC_ZEROS_BITS[k][i] as u32, CDC_ZEROS_LEN[k][i])).collect();
            assert_eq!(v.len(), 4 - k);
            check_prefix(&v);
        }
        for k in 0..7 {
            let v: Vec<_> = (0..16).filter(|&i| RUN_LEN[k][i] != 0).map(|i| (RUN_BITS[k][i] as u32, RUN_LEN[k][i])).collect();
            assert_eq!(v.len(), if k < 6 { k + 2 } else { 15 });
            check_prefix(&v);
        }
    }

    #[test]
    fn fixed_length_token() {
        // nC >= 8: 6 ビット固定長。TotalCoeff=3 T1=2 → 0010 10
        let t = Tables::new();
        let mut data = alloc::vec![0b0010_1000u8, 0];
        data.extend_from_slice(&[0; 16]);
        let mut r = BitReader::new(&data, 2);
        assert_eq!(t.token[3].read(&mut r), 3 * 4 + 2);
        assert_eq!(r.pos(), 6);
    }

    #[test]
    fn single_coefficient() {
        // TC=1,T1=1: coeff_token "01"、符号 '0'(+1)、total_zeros は表から引く
        let t = Tables::new();
        for tz in 0..15usize {
            let (code, len) = (TOTAL_ZEROS_BITS[0][tz], TOTAL_ZEROS_LEN[0][tz]);
            let mut bits: Vec<u8> = alloc::vec![0, 1, 0];
            for i in (0..len).rev() {
                bits.push(((code as u32 >> i) & 1) as u8);
            }
            let mut data = alloc::vec![0u8; 4];
            for (i, b) in bits.iter().enumerate() {
                data[i / 8] |= b << (7 - i % 8);
            }
            data.extend_from_slice(&[0; 16]);
            let mut r = BitReader::new(&data, 4);
            let mut out = [(0u8, 0i32); 16];
            let n = residual_block(&mut r, &t, 0, 16, &mut out).unwrap();
            assert_eq!((n, out[0]), (1, (tz as u8, 1)));
            assert_eq!(r.pos(), bits.len());
        }
    }
}
