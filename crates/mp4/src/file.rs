//! 通常の MP4。全体またはランダムアクセスの読み出しから moov を読む
use crate::moov::{Moov, Track, parse_moov};
use crate::{Error, MAX_MOOV, Result};
use alloc::vec::Vec;

/// ランダムアクセスできる入力
pub trait Source {
    fn len(&self) -> u64;
    /// `off` から読めるだけ読んで、読んだ長さを返す
    fn read_at(&self, off: u64, buf: &mut [u8]) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Source for [u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> usize {
        if off >= <[u8]>::len(self) as u64 {
            return 0;
        }
        let s = &self[off as usize..];
        let n = s.len().min(buf.len());
        buf[..n].copy_from_slice(&s[..n]);
        n
    }
}

impl Source for Vec<u8> {
    fn len(&self) -> u64 {
        Vec::len(self) as u64
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> usize {
        self.as_slice().read_at(off, buf)
    }
}

impl<T: Source + ?Sized> Source for &T {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> usize {
        (**self).read_at(off, buf)
    }
}

pub struct Mp4File {
    pub moov: Moov,
}

impl Mp4File {
    /// 先頭から箱を辿って moov を探して読む（mdat は読まない）
    pub fn open<S: Source + ?Sized>(src: &S) -> Result<Mp4File> {
        let len = src.len();
        let mut off = 0u64;
        while off + 8 <= len {
            let mut h = [0u8; 16];
            let n = src.read_at(off, &mut h);
            if n < 8 {
                return Err(Error::Truncated);
            }
            let s32 = u32::from_be_bytes([h[0], h[1], h[2], h[3]]);
            let (hl, size) = match s32 {
                1 => {
                    if n < 16 {
                        return Err(Error::Truncated);
                    }
                    (16u64, u64::from_be_bytes(h[8..16].try_into().unwrap()))
                }
                0 => (8, len - off),
                s => (8, s as u64),
            };
            if size < hl || size > len - off {
                return Err(Error::Malformed("box size"));
            }
            if &h[4..8] == b"moov" {
                let pl = size - hl;
                if pl > MAX_MOOV {
                    return Err(Error::TooLarge);
                }
                let mut buf = alloc::vec![0u8; pl as usize];
                if src.read_at(off + hl, &mut buf) != buf.len() {
                    return Err(Error::Truncated);
                }
                return Ok(Mp4File { moov: parse_moov(&buf)? });
            }
            off += size;
        }
        Err(Error::Malformed("no moov"))
    }

    pub fn tracks(&self) -> &[Track] {
        &self.moov.tracks
    }

    /// 標本の中身を `buf` に読む（`buf` は置き換える）
    pub fn read_sample<S: Source + ?Sized>(&self, src: &S, track: usize, i: usize, buf: &mut Vec<u8>) -> Result<()> {
        let info = self.moov.tracks.get(track).and_then(|t| t.table.info(i)).ok_or(Error::Malformed("no sample"))?;
        if info.size > crate::MAX_SAMPLE || info.offset.checked_add(info.size as u64).is_none_or(|e| e > src.len()) {
            return Err(Error::Malformed("sample outside file"));
        }
        buf.clear();
        buf.resize(info.size as usize, 0);
        if src.read_at(info.offset, buf) != buf.len() {
            return Err(Error::Truncated);
        }
        Ok(())
    }
}
