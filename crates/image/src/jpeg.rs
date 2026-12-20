//! JPEG: 展開は zune-jpeg。ここでは大きさと EXIF の向きを読み、画素の並びを直す

use alloc::vec::Vec;

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::shrink::{self, Output};
use crate::{Error, Image, MAX_SIDE, zeroed};

struct Header {
    width: u32,
    height: u32,
    /// EXIF の向き（1〜8）
    orientation: u8,
    /// SOF の種類（0xC0 = ベースライン、0xC2 = プログレッシブ）
    sof: u8,
    /// 全部の成分の標本の数が、画素数の何倍か（1/16 単位）
    samples_16: u32,
}

/// SOF まで区切りをたどる
fn header(bytes: &[u8]) -> Option<Header> {
    let mut orientation = 1;
    let mut pos = 2;
    loop {
        // 区切りの前の 0xFF の詰め物は飛ばす
        while *bytes.get(pos)? == 0xFF && *bytes.get(pos + 1)? == 0xFF {
            pos += 1;
        }
        if bytes[pos] != 0xFF {
            return None;
        }
        let marker = bytes[pos + 1];
        pos += 2;
        match marker {
            0xD8 | 0x01 | 0xD0..=0xD7 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let len = u16::from_be_bytes([*bytes.get(pos)?, *bytes.get(pos + 1)?]) as usize;
        if len < 2 {
            return None;
        }
        let body = bytes.get(pos + 2..pos + len);
        match marker {
            // SOF0〜SOF15（DHT・JPG・DAC を除く）
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let body = body?;
                let height = u16::from_be_bytes([*body.get(1)?, *body.get(2)?]) as u32;
                let width = u16::from_be_bytes([*body.get(3)?, *body.get(4)?]) as u32;
                // 成分ごとに（番号、横と縦の標本の比、量子化の表）
                let count = *body.get(5)? as usize;
                let factors = body.get(6..6 + count * 3)?;
                let (mut max_h, mut max_v, mut total) = (1, 1, 0);
                for c in factors.chunks_exact(3) {
                    let (h, v) = ((c[1] >> 4) as u32, (c[1] & 15) as u32);
                    (max_h, max_v, total) = (max_h.max(h), max_v.max(v), total + h * v);
                }
                let samples_16 = (total * 16).div_ceil(max_h * max_v);
                return Some(Header { width, height, orientation, sof: marker, samples_16 });
            }
            0xE1 => {
                if let Some(found) = body.and_then(|b| b.strip_prefix(b"Exif\0\0")).and_then(exif_orientation) {
                    orientation = found;
                }
            }
            _ => {}
        }
        pos += len;
    }
}

/// TIFF の最初の IFD から向き（タグ 0x0112）を探す
fn exif_orientation(tiff: &[u8]) -> Option<u8> {
    let big = match tiff.get(..4)? {
        b"MM\0\x2A" => true,
        b"II\x2A\0" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let b = [*tiff.get(at)?, *tiff.get(at + 1)?];
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let u32_at = |at: usize| {
        let b = [*tiff.get(at)?, *tiff.get(at + 1)?, *tiff.get(at + 2)?, *tiff.get(at + 3)?];
        Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count {
        let entry = ifd.checked_add(2 + i * 12)?;
        if u16_at(entry)? == 0x0112 {
            let value = u16_at(entry + 8)?;
            return (u16_at(entry + 2)? == 3 && (1..=8).contains(&value)).then_some(value as u8);
        }
    }
    None
}

pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let h = header(bytes)?;
    Some(if h.orientation >= 5 { (h.height, h.width) } else { (h.width, h.height) })
}

/// 読むのに要るメモリ: RGB の全画素（zune-jpeg は縮めながら読めない）+ 結果。
/// プログレッシブは全部の係数（1 つ 2 バイト）、向きを回すなら結果がもう 1 枚
pub fn memory(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<u64> {
    let head = header(bytes)?;
    let pixels = head.width as u64 * head.height as u64;
    let output = shrink::output_bytes(head.width, head.height, fit);
    let coefficients = if head.sof == 0xC2 { pixels * head.samples_16 as u64 / 8 } else { 0 };
    Some(pixels * 3 + coefficients + output * if head.orientation >= 5 { 2 } else { 1 })
}

/// decode が読める符号か（ハフマン符号の 8 ビットだけを読む。算術符号、可逆、12 ビットは読めない）
pub fn supported(bytes: &[u8]) -> bool {
    header(bytes).is_some_and(|head| matches!(head.sof, 0xC0..=0xC2))
}

pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Image, Error> {
    let head = header(bytes).ok_or(Error::Broken)?;
    if !supported(bytes) {
        return Err(Error::Unsupported);
    }
    let options = DecoderOptions::default()
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Error::Broken)?;
    let info = decoder.info().ok_or(Error::Broken)?;
    let (width, height) = (info.width as u32, info.height as u32);
    if (width, height) != (head.width, head.height) || width == 0 || height == 0 {
        return Err(Error::Broken);
    }
    if decoder.output_colorspace() != Some(ColorSpace::RGB) {
        return Err(Error::Unsupported);
    }
    let len =
        decoder.output_buffer_size().filter(|&n| n == width as usize * height as usize * 3).ok_or(Error::Broken)?;
    let mut rgb: Vec<u8> = zeroed(len)?;
    decoder.decode_into(&mut rgb).map_err(|_| Error::Broken)?;
    drop(decoder);

    let swap = head.orientation >= 5;
    // 縮める大きさは向きを直す前の縦横で考える
    let fit = fit.map(|(w, h)| if swap { (h, w) } else { (w, h) });
    let mut output = Output::new(width, height, fit, false)?;
    let mut row: Vec<u32> = zeroed(width as usize)?;
    for line in rgb.chunks_exact(width as usize * 3) {
        for (p, c) in row.iter_mut().zip(line.chunks_exact(3)) {
            *p = 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        }
        output.push(&row);
    }
    let image = output.finish();
    drop(rgb);
    orient(image, head.orientation)
}

/// EXIF の向きのとおりに回す・裏返す
fn orient(mut image: Image, orientation: u8) -> Result<Image, Error> {
    let (w, h) = (image.width as usize, image.height as usize);
    match orientation {
        2 => image.pixels.chunks_exact_mut(w).for_each(|row| row.reverse()),
        3 => image.pixels.reverse(),
        4 => {
            image.pixels.reverse();
            image.pixels.chunks_exact_mut(w).for_each(|row| row.reverse());
        }
        5..=8 => {
            // 出力は h × w。出力の (x, y) に来る元の画素を引く
            let mut out: Vec<u32> = Vec::new();
            out.try_reserve_exact(w * h).map_err(|_| Error::TooLarge)?;
            let src = &image.pixels;
            for y in 0..w {
                for x in 0..h {
                    let (sx, sy) = match orientation {
                        5 => (y, x),
                        6 => (y, h - 1 - x),
                        7 => (w - 1 - y, h - 1 - x),
                        _ => (w - 1 - y, x),
                    };
                    out.push(src[sy * w + sx]);
                }
            }
            image.pixels = out;
            (image.width, image.height) = (image.height, image.width);
            (image.full_width, image.full_height) = (image.full_height, image.full_width);
        }
        _ => {}
    }
    Ok(image)
}
