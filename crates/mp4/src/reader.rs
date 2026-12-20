//! 境界を検査するバイト列の読み取り
use crate::{Error, Result};

#[allow(dead_code)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

#[allow(dead_code)]
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    pub fn left(&self) -> usize {
        self.data.len() - self.pos
    }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.left() {
            return Err(Error::Malformed("truncated"));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.bytes(n).map(|_| ())
    }
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.pos..];
        self.pos = self.data.len();
        s
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> Result<u64> {
        let b = self.bytes(8)?;
        Ok(u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }
    /// version/flags（version, flags）
    pub fn full(&mut self) -> Result<(u8, u32)> {
        let v = self.u32()?;
        Ok(((v >> 24) as u8, v & 0xff_ffff))
    }
}

pub type FourCc = [u8; 4];

/// 箱の列挙。(種類, 中身) を返す
pub struct Boxes<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Boxes<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Boxes { data, pos: 0 }
    }
}

impl<'a> Iterator for Boxes<'a> {
    type Item = Result<(FourCc, &'a [u8])>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.data.len() {
            return None;
        }
        let rest = &self.data[self.pos..];
        if rest.len() < 8 {
            self.pos = self.data.len();
            return Some(Err(Error::Malformed("box header")));
        }
        let size32 = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let ty = [rest[4], rest[5], rest[6], rest[7]];
        let (hdr, size) = match size32 {
            1 => {
                if rest.len() < 16 {
                    self.pos = self.data.len();
                    return Some(Err(Error::Malformed("box header")));
                }
                let s =
                    u64::from_be_bytes([rest[8], rest[9], rest[10], rest[11], rest[12], rest[13], rest[14], rest[15]]);
                (16usize, s)
            }
            0 => (8usize, rest.len() as u64),
            s => (8usize, s as u64),
        };
        if size < hdr as u64 || size > rest.len() as u64 {
            self.pos = self.data.len();
            return Some(Err(Error::Malformed("box size")));
        }
        let size = size as usize;
        self.pos += size;
        Some(Ok((ty, &rest[hdr..size])))
    }
}

/// 子の箱から最初の指定種類を探す
pub fn find<'a>(data: &'a [u8], ty: &[u8; 4]) -> Result<Option<&'a [u8]>> {
    for b in Boxes::new(data) {
        let (t, p) = b?;
        if &t == ty {
            return Ok(Some(p));
        }
    }
    Ok(None)
}
