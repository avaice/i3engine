// 組にした絵を、形（clip-path）とマスクの層（mask-image）で切り抜く
use alloc::vec::Vec;

use layout::Item;

use crate::raster::Bounds;
use crate::warp::Pair;
use crate::{Pass, screen};

fn times(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32 + 127) / 255) as u8
}

impl Pass<'_> {
    /// at の Masked が残す濃さを、area（画面の座標）の画素ごとに出す。(dx, dy) はページの座標に足すと画面の座標になる量
    pub(crate) fn cover(&mut self, at: usize, area: Bounds, (dx, dy): (i64, i64)) -> Option<Vec<u8>> {
        let Item::Masked { rect, start, len, even, layers } = self.list.entries.get(at)?.item else { return None };
        if area.is_empty() {
            return None;
        }
        let (w, h) = ((area.x1 - area.x0) as usize, (area.y1 - area.y0) as usize);
        let mut cover = None;
        if len > 0 {
            let d = self.list.text.get(start as usize..(start + len) as usize)?;
            let at = screen(rect, dx, dy);
            let (mut x, mut y, mut scale) = ((at.x0 - area.x0) as f32, (at.y0 - area.y0) as f32, 1.0);
            let mut path = d;
            if let Some((place, rest)) = d.strip_prefix('*').and_then(|d| d.split_once('*')) {
                let mut v = place.split(' ').map(|v| v.parse::<f32>().unwrap_or(0.0));
                scale = v.next().unwrap_or(1.0);
                x += v.next().unwrap_or(0.0);
                y += v.next().unwrap_or(0.0);
                path = rest;
            }
            cover = svg::coverage(path, even, scale, (x, y), w as u32, h as u32);
        }
        if layers > 0 {
            let mut sum: Option<Vec<u8>> = None;
            let end = (at + 1 + layers as usize).min(self.list.entries.len());
            let mut i = at + 1;
            while i < end {
                let Item::MaskLayer { len, op } = self.list.entries[i].item else { break };
                let to = (i + 1 + len as usize).min(end);
                let layer = self.layer(i + 1..to, area, (dx, dy), w, h)?;
                sum = Some(match sum {
                    None => layer,
                    Some(mut below) => {
                        for (b, l) in below.iter_mut().zip(&layer) {
                            let (s, d) = (*l, *b);
                            *b = match op {
                                0 => s + times(d, 255 - s),
                                1 => times(s, 255 - d),
                                2 => times(s, d),
                                _ => times(s, 255 - d).saturating_add(times(d, 255 - s)),
                            };
                        }
                        below
                    }
                });
                i = to;
            }
            let sum = sum?;
            match &mut cover {
                Some(c) => c.iter_mut().zip(&sum).for_each(|(c, &s)| *c = times(*c, s)),
                None => cover = Some(sum),
            }
        }
        cover
    }

    // 1 つの層を描いた濃さ
    fn layer(&mut self, range: core::ops::Range<usize>, area: Bounds, (dx, dy): (i64, i64), w: usize, h: usize) -> Option<Vec<u8>> {
        let mut pair = Pair::new(w, h)?;
        let all = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
        let at = |v: i64| v.clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32;
        let (x0, y0) = (at(dx - area.x0 as i64), at(dy - area.y0 as i64));
        let mut scratch = crate::Corners::default();
        for buffer in [&mut pair.black, &mut pair.white] {
            let mut sub = Pass {
                list: self.list,
                index: self.index,
                faces: &mut *self.faces,
                images: &mut *self.images,
                found: &mut *self.found,
                corners: &mut scratch,
                pixels: &mut buffer[..],
                width: w,
                height: h,
                area: Bounds { x0, y0, x1: x0.saturating_add(w as i32), y1: y0.saturating_add(h as i32) },
                scroll: (0, 0),
                focus: None,
                selection: &[],
                ground: 0xFF_FFFF,
                persp: None,
                space: None,
                twin: None,
                apart: true,
                hidden: None,
            };
            let mut skip = 0usize;
            for i in range.clone() {
                if i <= skip && skip != 0 {
                    continue;
                }
                sub.each(i, all, &mut skip);
            }
        }
        let g = |c: u32| (c >> 8 & 255) as u8;
        Some(pair.black.iter().zip(&pair.white).map(|(&b, &w)| 255 - g(w).saturating_sub(g(b))).collect())
    }
}

/// 描いたものを、濃さの分だけ残して、写しておいた画素に戻す
pub fn mix(pixels: &mut [u32], width: usize, at: Bounds, saved: &[u32], cover: &[u8], alpha: u32) {
    if at.is_empty() || at.x0 < 0 || at.y0 < 0 || at.x1 as usize > width {
        return;
    }
    let n = (at.x1 - at.x0) as usize;
    for (i, y) in (at.y0 as usize..at.y1 as usize).enumerate() {
        let from = y * width + at.x0 as usize;
        let range = i * n..(i + 1) * n;
        let (Some(row), Some(old), Some(cover)) = (pixels.get_mut(from..from + n), saved.get(range.clone()), cover.get(range)) else { return };
        for ((p, &o), &c) in row.iter_mut().zip(old).zip(cover) {
            let a = if alpha >= 255 { c as u32 } else { c as u32 * alpha / 255 };
            *p = match a {
                0 => o,
                255 => *p,
                _ => blend(*p, o, a),
            };
        }
    }
}

// a（0〜255）の割合で p を o に重ねる
fn blend(p: u32, o: u32, a: u32) -> u32 {
    let one = |s: u32| (((p >> s & 255) * a + (o >> s & 255) * (255 - a) + 127) / 255) << s;
    one(16) | one(8) | one(0)
}

/// 黒地と白地の絵を、濃さの分だけ残す
pub fn cut(pair: &mut Pair, cover: &[u8]) {
    for ((b, w), &c) in pair.black.iter_mut().zip(&mut pair.white).zip(cover) {
        if c != 255 {
            (*b, *w) = (blend(*b, 0, c as u32), blend(*w, 0xFF_FFFF, c as u32));
        }
    }
}
