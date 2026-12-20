//! NAL ユニットの切り出しとエミュレーション防止バイトの除去
use crate::bits::PAD;
use alloc::vec::Vec;

/// Annex B のスタートコード（00 00 01）で区切った NAL ユニットを順に返す
pub struct AnnexB<'a> {
    d: &'a [u8],
    pos: usize,
}

impl<'a> AnnexB<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        let mut a = AnnexB { d, pos: 0 };
        a.pos = a.find_start(0).map(|p| p + 3).unwrap_or(d.len());
        a
    }
    fn find_start(&self, from: usize) -> Option<usize> {
        let d = self.d;
        let mut i = from;
        while i + 3 <= d.len() {
            if d[i + 2] > 1 {
                i += 3;
            } else if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 {
                return Some(i);
            } else {
                i += 1;
            }
        }
        None
    }
}

impl<'a> Iterator for AnnexB<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<&'a [u8]> {
        if self.pos >= self.d.len() {
            return None;
        }
        let start = self.pos;
        let (end, next) = match self.find_start(start) {
            Some(p) => (p, p + 3),
            None => (self.d.len(), self.d.len()),
        };
        self.pos = next;
        let mut e = end;
        // 次のスタートコードの前の 0（trailing_zero_8bits / 4 バイトのスタートコード）
        while e > start && self.d[e - 1] == 0 {
            e -= 1;
        }
        Some(&self.d[start..e])
    }
}

/// エミュレーション防止バイトを除いて `out` に入れる（末尾に PAD バイトの 0 を足す）。戻り値は本体の長さ
pub fn unescape(src: &[u8], out: &mut Vec<u8>) -> usize {
    out.clear();
    out.reserve(src.len() + PAD);
    let mut zeros = 0;
    for &b in src {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    let n = out.len();
    out.resize(n + PAD, 0);
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annexb_split() {
        let d = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9];
        let v: Vec<&[u8]> = AnnexB::new(&d).collect();
        assert_eq!(v, [&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 9][..]]);
    }
    #[test]
    fn unescape_works() {
        let mut o = Vec::new();
        let n = unescape(&[1, 0, 0, 3, 1, 0, 0, 3, 0, 0, 3], &mut o);
        assert_eq!(&o[..n], &[1, 0, 0, 1, 0, 0, 0, 0]);
    }
}
