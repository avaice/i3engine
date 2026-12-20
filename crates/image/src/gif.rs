//! GIF（最初の 1 枚）。LZW、パレット、透過色、インターレース

use alloc::vec::Vec;

use crate::shrink::{self, Output};
use crate::{Error, Image, zeroed};

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn u16(&mut self) -> Option<u32> {
        Some(self.u8()? as u32 | (self.u8()? as u32) << 8)
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let found = self.bytes.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(found)
    }

    /// 0 の長さで終わる小さなブロックの並びを飛ばす
    fn skip_blocks(&mut self) -> Option<()> {
        loop {
            let len = self.u8()? as usize;
            if len == 0 {
                return Some(());
            }
            self.take(len)?;
        }
    }
}

struct Frame<'a> {
    /// 画面（論理スクリーン）の大きさ。0 なら最初の絵の大きさ
    width: u32,
    height: u32,
    left: u32,
    top: u32,
    frame_width: u32,
    frame_height: u32,
    palette: &'a [u8],
    transparent: Option<u8>,
    interlaced: bool,
    /// LZW の最小の符号長から始まるデータ
    data: Reader<'a>,
}

/// 最初の絵の手前まで読む
fn frame(bytes: &[u8]) -> Option<Frame<'_>> {
    let mut r = Reader { bytes, pos: 6 };
    let (width, height) = (r.u16()?, r.u16()?);
    let flags = r.u8()?;
    r.take(2)?;
    let mut palette: &[u8] = &[];
    if flags & 0x80 != 0 {
        palette = r.take(3 << ((flags & 7) + 1))?;
    }
    let mut transparent = None;
    loop {
        match r.u8()? {
            0x21 => {
                if r.u8()? == 0xF9 {
                    // 描き方の指定。この次の絵に効く
                    let len = r.u8()? as usize;
                    let body = r.take(len)?;
                    if len >= 4 {
                        transparent = (body[0] & 1 != 0).then_some(body[3]);
                    }
                }
                r.skip_blocks()?;
            }
            0x2C => {
                let (left, top, frame_width, frame_height) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
                let flags = r.u8()?;
                if flags & 0x80 != 0 {
                    palette = r.take(3 << ((flags & 7) + 1))?;
                }
                let (width, height) =
                    if width == 0 || height == 0 { (left + frame_width, top + frame_height) } else { (width, height) };
                return Some(Frame {
                    width,
                    height,
                    left,
                    top,
                    frame_width,
                    frame_height,
                    palette,
                    transparent,
                    interlaced: flags & 0x40 != 0,
                    data: r,
                });
            }
            _ => return None,
        }
    }
}

pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut r = Reader { bytes, pos: 6 };
    let (width, height) = (r.u16()?, r.u16()?);
    if width > 0 && height > 0 {
        return Some((width, height));
    }
    let f = frame(bytes)?;
    Some((f.width, f.height))
}

const MAX_CODES: usize = 4096;

/// LZW を解いて、色の番号を `out` に左上から順に入れる。戻り値は入れた数（データが途中で切れていれば少ない）
fn lzw(r: &mut Reader, out: &mut [u8]) -> Option<usize> {
    let min = r.u8()? as u32;
    if !(1..=8).contains(&min) {
        return None;
    }
    let clear = 1usize << min;
    let end = clear + 1;
    // 符号 → （手前の符号、最後の 1 バイト、長さ、最初の 1 バイト）
    let mut prefix = [0u16; MAX_CODES];
    let mut suffix = [0u8; MAX_CODES];
    let mut length = [0u16; MAX_CODES];
    let mut first = [0u8; MAX_CODES];
    for code in 0..clear {
        (suffix[code], length[code], first[code]) = (code as u8, 1, code as u8);
    }

    let (mut next, mut size) = (clear + 2, min + 1);
    let mut prev: Option<usize> = None;
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut block = 0; // 今の小さなブロックの残り
    let mut pos = 0;
    while pos < out.len() {
        while bits < size {
            if block == 0 {
                block = match r.u8() {
                    Some(len) if len > 0 => len as usize,
                    _ => return Some(pos),
                };
            }
            let Some(byte) = r.u8() else { return Some(pos) };
            block -= 1;
            acc |= (byte as u32) << bits;
            bits += 8;
        }
        let code = (acc & ((1 << size) - 1)) as usize;
        acc >>= size;
        bits -= size;

        if code == clear {
            (next, size, prev) = (clear + 2, min + 1, None);
            continue;
        }
        if code == end {
            break;
        }
        let Some(before) = prev else {
            if code >= clear {
                break;
            }
            out[pos] = code as u8;
            pos += 1;
            prev = Some(code);
            continue;
        };
        if code > next || (code == next && next == MAX_CODES) {
            break;
        }
        if next < MAX_CODES {
            // 表に足す。まだ表にない符号（code == next）は「手前の列 + その最初の 1 バイト」
            let tail = if code == next { first[before] } else { first[code] };
            (prefix[next], suffix[next], length[next], first[next]) =
                (before as u16, tail, length[before] + 1, first[before]);
            next += 1;
            if next == 1 << size && size < 12 {
                size += 1;
            }
        }
        // うしろから書く
        let len = length[code] as usize;
        let mut at = code;
        for i in (0..len).rev() {
            if let Some(slot) = out.get_mut(pos + i) {
                *slot = suffix[at];
            }
            at = prefix[at] as usize;
        }
        pos = (pos + len).min(out.len());
        prev = Some(code);
    }
    Some(pos)
}

/// 読むのに要るメモリ: 絵の色の番号（1 画素 1 バイト）+ 結果
pub fn memory(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<u64> {
    let f = frame(bytes)?;
    Some(f.frame_width as u64 * f.frame_height as u64 + shrink::output_bytes(f.width, f.height, fit))
}

pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Image, Error> {
    let mut f = frame(bytes).ok_or(Error::Broken)?;
    let (fw, fh) = (f.frame_width as usize, f.frame_height as usize);
    let mut indices: Vec<u8> = zeroed(fw * fh)?;
    let filled = lzw(&mut f.data, &mut indices).ok_or(Error::Broken)?;

    // インターレース: 表示の行 → データの中で何番目の行か
    let mut stored: Vec<u32> = Vec::new();
    if f.interlaced {
        stored = zeroed(fh)?;
        let mut n = 0;
        for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
            for y in (start..fh).step_by(step) {
                stored[y] = n;
                n += 1;
            }
        }
    }

    let mut colors = [0u32; 256];
    for (color, rgb) in colors.iter_mut().zip(f.palette.chunks_exact(3)) {
        *color = 0xFF00_0000 | (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32;
    }
    if let Some(index) = f.transparent {
        colors[index as usize] = 0;
    }

    // 絵の外と、データが届いていない所は透明
    let mut output = Output::new(f.width, f.height, fit, true)?;
    let mut row: Vec<u32> = zeroed(f.width as usize)?;
    for y in 0..f.height as usize {
        row.fill(0);
        if y >= f.top as usize && y - (f.top as usize) < fh {
            let line = y - f.top as usize;
            let start = if f.interlaced { stored[line] as usize } else { line } * fw;
            let end = (start + fw).min(filled);
            if start < end {
                for (p, &index) in row.iter_mut().skip(f.left as usize).zip(&indices[start..end]) {
                    *p = colors[index as usize];
                }
            }
        }
        output.push(&row);
    }
    Ok(output.finish())
}
