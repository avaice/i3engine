//! WebP: 入れ物（RIFF）を読み、非可逆（VP8）・可逆（VP8L）・透明度（ALPH）を組み合わせる

mod lossless;
mod lossy;
#[rustfmt::skip]
mod tables;

use alloc::vec::Vec;

use crate::shrink::{self, Output};
use crate::{Error, Image, MAX_PIXELS, zeroed};

#[derive(Default)]
struct Parts<'a> {
    /// VP8X の画面の大きさ
    canvas: Option<(u32, u32)>,
    /// アニメーションの最初の 1 枚の位置と大きさ
    frame: Option<(u32, u32, u32, u32)>,
    vp8: Option<&'a [u8]>,
    vp8l: Option<&'a [u8]>,
    alph: Option<&'a [u8]>,
}

/// チャンクを 1 つ読む。戻り値は（名前、中身、残り）。中身が途中で切れていれば、あるだけを返す
fn chunk(data: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let head = data.get(..8)?;
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let body = &data[8..];
    let end = size.min(body.len());
    // 中身は偶数バイトに詰めてある
    let next = (size.saturating_add(size & 1)).min(body.len());
    Some((&head[..4], &body[..end], &body[next..]))
}

fn u24(b: &[u8], at: usize) -> u32 {
    b[at] as u32 | (b[at + 1] as u32) << 8 | (b[at + 2] as u32) << 16
}

fn parts(bytes: &[u8]) -> Option<Parts<'_>> {
    let mut parts = Parts::default();
    let mut rest = bytes.get(12..)?;
    let mut in_frame = false;
    while let Some((name, body, next)) = chunk(rest) {
        rest = next;
        match name {
            b"VP8X" if parts.canvas.is_none() && !in_frame => {
                if body.len() < 10 {
                    return None;
                }
                parts.canvas = Some((u24(body, 4) + 1, u24(body, 7) + 1));
            }
            b"ALPH" => parts.alph = Some(body),
            b"VP8 " => {
                parts.vp8 = Some(body);
                break;
            }
            b"VP8L" => {
                parts.vp8l = Some(body);
                break;
            }
            b"ANMF" if parts.canvas.is_some() && !in_frame => {
                if body.len() < 16 {
                    return None;
                }
                parts.frame = Some((u24(body, 0) * 2, u24(body, 3) * 2, u24(body, 6) + 1, u24(body, 9) + 1));
                // 最初の 1 枚の中身を続けて読む
                rest = &body[16..];
                in_frame = true;
            }
            _ => {}
        }
    }
    (parts.vp8.is_some() || parts.vp8l.is_some()).then_some(parts)
}

pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let parts = parts(bytes)?;
    if parts.canvas.is_some() {
        return parts.canvas;
    }
    match (parts.vp8, parts.vp8l) {
        (Some(data), _) => lossy::size(data),
        (_, Some(data)) => lossless::size(data),
        _ => None,
    }
}

/// ALPH の中身を、1 画素 1 バイトの透明度にする
fn alpha_plane(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>, Error> {
    let (&head, body) = data.split_first().ok_or(Error::Broken)?;
    let (compression, filter) = (head & 3, head >> 2 & 3);
    let mut plane: Vec<u8> = match compression {
        0 => body.get(..width * height).ok_or(Error::Broken)?.to_vec(),
        1 => {
            // 可逆圧縮の画像の、緑に入っている
            let (pixels, _, _) = lossless::decode(body, Some((width as u32, height as u32)))?;
            pixels.iter().map(|&p| (p >> 8) as u8).collect()
        }
        _ => return Err(Error::Broken),
    };
    if filter == 0 {
        return Ok(plane);
    }
    // 予測との差で入っている。予測は 1: 左、2: 上、3: 左 + 上 - 左上
    for x in 1..width {
        plane[x] = plane[x].wrapping_add(plane[x - 1]);
    }
    for y in 1..height {
        let (done, cur) = plane.split_at_mut(y * width);
        let (up, cur) = (&done[(y - 1) * width..], &mut cur[..width]);
        cur[0] = cur[0].wrapping_add(up[0]);
        for x in 1..width {
            let pred = match filter {
                1 => cur[x - 1],
                2 => up[x],
                _ => (cur[x - 1] as i32 + up[x] as i32 - up[x - 1] as i32).clamp(0, 255) as u8,
            };
            cur[x] = cur[x].wrapping_add(pred);
        }
    }
    Ok(plane)
}

/// 中の 1 枚の大きさ
fn frame_size(parts: &Parts) -> Option<(u32, u32)> {
    match (parts.vp8, parts.vp8l) {
        (Some(data), _) => lossy::size(data),
        (_, Some(data)) => lossless::size(data),
        _ => None,
    }
}

/// 読むのに要るメモリ。可逆は 1 画素 4 バイト（+ 符号の表。多くて 16MB）で、縮めないならそれがそのまま結果になる。
/// 非可逆は Y・U・V の面（16 の倍数に切り上げて 1 画素 1.5 バイト）+ 透明度（可逆で入っていれば、解く間は 1 画素 4 バイト）+ 結果
pub fn memory(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<u64> {
    let parts = parts(bytes)?;
    let (width, height) = frame_size(&parts)?;
    let (canvas_w, canvas_h) = parts.canvas.unwrap_or((width, height));
    let pixels = width as u64 * height as u64;
    let output = shrink::output_bytes(canvas_w, canvas_h, fit);
    Some(if parts.vp8.is_some() {
        let padded = width.next_multiple_of(16) as u64 * height.next_multiple_of(16) as u64;
        // 透明度を先に読むので、解く間のメモリは Y・U・V の面とは重ならない
        let (solving, alpha) = match parts.alph {
            Some(data) if data.first().is_some_and(|head| head & 3 == 1) => (pixels * 5, pixels),
            Some(_) => (pixels, pixels),
            None => (0, 0),
        };
        solving.max(alpha + padded * 3 / 2 + output)
    } else if (canvas_w, canvas_h) == (width, height) && shrink::target(width, height, fit).is_none() {
        pixels * 4
    } else {
        pixels * 4 + output
    })
}

pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Image, Error> {
    let parts = parts(bytes).ok_or(Error::Broken)?;
    let (width, height) = frame_size(&parts).ok_or(Error::Broken)?;
    if width == 0 || height == 0 {
        return Err(Error::Broken);
    }
    let (canvas_w, canvas_h) = parts.canvas.unwrap_or((width, height));
    if canvas_w as u64 * canvas_h as u64 > MAX_PIXELS || width as u64 * height as u64 > MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    let whole = (canvas_w, canvas_h) == (width, height);

    let alpha = match (parts.vp8, parts.alph) {
        (Some(_), Some(data)) => Some(alpha_plane(data, width as usize, height as usize)?),
        _ => None,
    };
    // 1 枚を読む。可逆はそのまま画素に、非可逆は Y・U・V の面に
    let mut frame = None;
    let mut pixels = Vec::new();
    if let Some(data) = parts.vp8 {
        let decoded = lossy::decode(data)?;
        if (decoded.width, decoded.height) != (width, height) {
            return Err(Error::Broken);
        }
        frame = Some(decoded);
    } else {
        let (decoded, w, h) = lossless::decode(parts.vp8l.ok_or(Error::Broken)?, None)?;
        if (w, h) != (width, height) {
            return Err(Error::Broken);
        }
        pixels = decoded;
    }
    let (canvas_w, canvas_h) = parts.canvas.unwrap_or((width, height));
    let (left, top) = match parts.frame {
        Some((left, top, w, h)) => {
            if (w, h) != (width, height) || left + w > canvas_w || top + h > canvas_h {
                return Err(Error::Broken);
            }
            (left as usize, top as usize)
        }
        None if (canvas_w, canvas_h) != (width, height) => return Err(Error::Broken),
        None => (0, 0),
    };
    let (w, h) = (width as usize, height as usize);

    let Some(frame) = frame else {
        if whole {
            let opaque = pixels.iter().fold(!0, |all, &p| all & p) >> 24 == 255;
            return shrink::fit(pixels, width, height, opaque, fit);
        }
        // 画面の一部だけの絵は、まわりを透明にして置く
        let mut output = Output::new(canvas_w, canvas_h, fit, true)?;
        let mut row: Vec<u32> = zeroed(canvas_w as usize)?;
        for y in 0..canvas_h as usize {
            row.fill(0);
            if y >= top && y - top < h {
                row[left..left + w].copy_from_slice(&pixels[(y - top) * w..(y - top + 1) * w]);
            }
            output.push(&row);
        }
        return Ok(output.finish());
    };

    let mut output = Output::new(canvas_w, canvas_h, fit, alpha.is_some() || !whole)?;
    let mut row: Vec<u32> = zeroed(canvas_w as usize)?;
    for y in 0..canvas_h as usize {
        if y >= top && y - top < h {
            let line = &mut row[left..left + w];
            frame.row(y - top, line);
            if let Some(alpha) = &alpha {
                for (p, &a) in line.iter_mut().zip(&alpha[(y - top) * w..]) {
                    *p = *p & 0x00FF_FFFF | (a as u32) << 24;
                }
            }
        } else {
            row.fill(0);
        }
        output.push(&row);
    }
    Ok(output.finish())
}
