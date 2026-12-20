//! PNG: 展開は zune-png。ここでは大きさを読み、画素の並びを直す

use alloc::vec::Vec;

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_png::PngDecoder;

use crate::shrink::{self, Output};
use crate::{Error, Image, MAX_SIDE, zeroed};

pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let be = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some((be(16)?, be(20)?))
}

/// 読むのに要るメモリ: 圧縮データの写し + 展開した行 + 画素の並び（zune-png の中）+ 結果
pub fn memory(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<u64> {
    let (width, height) = size(bytes)?;
    let (depth, color) = (*bytes.get(24)?, *bytes.get(25)?);
    // （ファイルの中の 1 画素の値の数、読んだあとの値の数。tRNS があるものとして数える）
    let (stored, decoded) = match color {
        0 => (1, 2),
        2 => (3, 4),
        3 => (1, 4),
        4 => (2, 2),
        6 => (4, 4),
        _ => return None,
    };
    let pixels = width as u64 * height as u64 * if depth == 16 { 2 } else { 1 };
    Some(bytes.len() as u64 + pixels * (stored + decoded) + shrink::output_bytes(width, height, fit))
}

pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Image, Error> {
    let options = DecoderOptions::default()
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize)
        .png_set_decode_animated(false);
    let mut decoder = PngDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Error::Broken)?;
    let (width, height) = decoder.dimensions().ok_or(Error::Broken)?;
    if size(bytes) != Some((width as u32, height as u32)) || width == 0 || height == 0 {
        return Err(Error::Broken);
    }
    let (width, height) = (width as u32, height as u32);
    let color = decoder.colorspace().ok_or(Error::Broken)?;
    let wide = decoder.depth() == Some(zune_core::bit_depth::BitDepth::Sixteen);
    // 1 画素のバイト数
    let step = color.num_components() * if wide { 2 } else { 1 };
    let len =
        decoder.output_buffer_size().filter(|&n| n == width as usize * height as usize * step).ok_or(Error::Broken)?;
    let mut raw: Vec<u8> = zeroed(len)?;
    decoder.decode_into(&mut raw).map_err(|_| Error::Broken)?;
    drop(decoder);

    // 16 ビットは上位バイトが先。8 ビットへは丸めて落とす
    let s = |p: &[u8], i: usize| -> u32 {
        if wide { (((p[i * 2] as u32) << 8 | p[i * 2 + 1] as u32) * 255 + 32895) >> 16 } else { p[i] as u32 }
    };
    let pack: &dyn Fn(&[u8]) -> u32 = match color {
        ColorSpace::Luma => &|p| 0xFF00_0000 | (s(p, 0) * 0x01_0101),
        ColorSpace::LumaA => &|p| s(p, 1) << 24 | (s(p, 0) * 0x01_0101),
        ColorSpace::RGB => &|p| 0xFF00_0000 | s(p, 0) << 16 | s(p, 1) << 8 | s(p, 2),
        ColorSpace::RGBA => &|p| s(p, 3) << 24 | s(p, 0) << 16 | s(p, 1) << 8 | s(p, 2),
        _ => return Err(Error::Unsupported),
    };
    let mut output = Output::new(width, height, fit, color.has_alpha())?;
    let mut row: Vec<u32> = zeroed(width as usize)?;
    for line in raw.chunks_exact(width as usize * step) {
        for (p, c) in row.iter_mut().zip(line.chunks_exact(step)) {
            *p = pack(c);
        }
        output.push(&row);
    }
    Ok(output.finish())
}
