// 色のついた字（COLR の版 0 と CPAL）。輪郭を、奥から順に色を変えて重ねる
use crate::sfnt::{Table, be16, be32};

#[derive(Clone, Copy)]
pub(crate) struct Color {
    pub colr: Table,
    pub cpal: Table,
}

impl Color {
    /// gid の層の (始まり, 数)。色のない字なら None
    pub fn layers(&self, d: &[u8], gid: u16) -> Option<(usize, usize)> {
        let at = self.colr.at;
        let list = at + be32(d, at + 4)? as usize;
        let (mut lo, mut hi) = (0, be16(d, at + 2)? as usize);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let r = list + mid * 6;
            let g = be16(d, r)?;
            if g == gid {
                return Some((be16(d, r + 2)? as usize, be16(d, r + 4)? as usize));
            }
            if g < gid { lo = mid + 1 } else { hi = mid }
        }
        None
    }

    /// i 番目の層の (字の番号, 色 0xAARRGGBB)。None の色は字の色
    pub fn layer(&self, d: &[u8], i: usize) -> Option<(u16, Option<u32>)> {
        let at = self.colr.at;
        if i >= be16(d, at + 12)? as usize {
            return None;
        }
        let r = at + be32(d, at + 8)? as usize + i * 4;
        let (gid, entry) = (be16(d, r)?, be16(d, r + 2)?);
        if entry == 0xFFFF {
            return Some((gid, None));
        }
        let cpal = self.cpal.at;
        if entry >= be16(d, cpal + 2)? {
            return None;
        }
        // 最初の組の色。青・緑・赤・不透明度の順
        let c = cpal + be32(d, cpal + 8)? as usize + (be16(d, cpal + 12)? as usize + entry as usize) * 4;
        Some((gid, Some(be32(d, c)?.swap_bytes())))
    }
}
