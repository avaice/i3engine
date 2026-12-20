//! Kingy のブラウザ用の画像の読み込み。PNG・JPEG・GIF・WebP を 0xAARRGGBB の画素にする
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod gif;
mod jpeg;
mod png;
mod shrink;
mod webp;

use alloc::vec::Vec;

/// 読む画像の画素数（縮める前）の上限
pub const MAX_PIXELS: u64 = 1 << 25;
/// 読む画像の一辺の上限
pub const MAX_SIDE: u32 = 16384;
/// `decode` が使う、メモリの上限（バイト）
pub const MEMORY: usize = 128 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    WebP,
    /// この部品では読まない（別の部品の担当）
    Svg,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// 読めない種類（SVG を含む）か、読めない方式
    Unsupported,
    /// 壊れているか、途中で切れている
    Broken,
    /// `MAX_PIXELS`・`MAX_SIDE` を超えているか、読むのに要るメモリが上限を超える
    TooLarge,
}

pub struct Image {
    /// 1 画素 = 0xAARRGGBB（AA = 255 で不透明。乗算済みではない）。`width * height` 個
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// 縮める前の大きさ
    pub full_width: u32,
    pub full_height: u32,
    /// 全画素が不透明
    pub opaque: bool,
}

/// 先頭のバイトから種類を見分ける
pub fn kind(bytes: &[u8]) -> Kind {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Kind::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Kind::Jpeg
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Kind::Gif
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Kind::WebP
    } else if is_svg(bytes) {
        Kind::Svg
    } else {
        Kind::Unknown
    }
}

fn is_svg(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(bytes.len());
    let head = &bytes[start..bytes.len().min(start + 4096)];
    if head.starts_with(b"<svg") {
        return true;
    }
    // XML 宣言・コメント・DOCTYPE のあとに <svg が来る
    (head.starts_with(b"<?xml") || head.starts_with(b"<!")) && head.windows(4).any(|w| w == b"<svg")
}

/// 画素を読まずに大きさだけを返す（JPEG は EXIF の向きを直したあとの大きさ）
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (width, height) = match kind(bytes) {
        Kind::Png => png::size(bytes)?,
        Kind::Jpeg => jpeg::size(bytes)?,
        Kind::Gif => gif::size(bytes)?,
        Kind::WebP => webp::size(bytes)?,
        Kind::Svg | Kind::Unknown => return None,
    };
    (width > 0 && height > 0).then_some((width, height))
}

/// 画素まで読む。`fit` に表示する大きさを渡すと、幅と高さのそれぞれを、それを下回らない一番小さい大きさに縮めて返す
/// （元より大きくはしない）。アニメーションは最初の 1 枚
pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Image, Error> {
    decode_within(bytes, fit, MEMORY)
}

/// `decode` と同じ。`memory(bytes, fit)` が `limit` バイトを超えるなら、読まずに `TooLarge` を返す
pub fn decode_within(bytes: &[u8], fit: Option<(u32, u32)>, limit: usize) -> Result<Image, Error> {
    let kind = kind(bytes);
    if matches!(kind, Kind::Svg | Kind::Unknown) {
        return Err(Error::Unsupported);
    }
    let (width, height) = size(bytes).ok_or(Error::Broken)?;
    if width > MAX_SIDE || height > MAX_SIDE || width as u64 * height as u64 > MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    if memory(bytes, fit).ok_or(Error::Broken)? > limit as u64 {
        return Err(Error::TooLarge);
    }
    let image = match kind {
        Kind::Png => png::decode(bytes, fit),
        Kind::Jpeg => jpeg::decode(bytes, fit),
        Kind::Gif => gif::decode(bytes, fit),
        _ => webp::decode(bytes, fit),
    }?;
    debug_assert_eq!(image.pixels.len(), image.width as usize * image.height as usize);
    Ok(image)
}

/// 画素を読まずに、`decode(bytes, fit)` が読み始める前に断らないかを見て、大きさ（`size` と同じ）を返す。
/// 断るなら None（中身が壊れているかは、読むまで分からない）
pub fn probe(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<(u32, u32)> {
    let kind = kind(bytes);
    let (width, height) = size(bytes)?;
    if width > MAX_SIDE || height > MAX_SIDE || width as u64 * height as u64 > MAX_PIXELS || memory(bytes, fit)? > MEMORY as u64 {
        return None;
    }
    if kind == Kind::Jpeg && !jpeg::supported(bytes) {
        return None;
    }
    Some((width, height))
}

/// 読んでいる間に使うメモリ（結果の画素を含む）の見積もり。バイト。一辺が `MAX_SIDE` を超える画像は `u64::MAX`
pub fn memory(bytes: &[u8], fit: Option<(u32, u32)>) -> Option<u64> {
    let (width, height) = size(bytes)?;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Some(u64::MAX);
    }
    match kind(bytes) {
        Kind::Png => png::memory(bytes, fit),
        Kind::Jpeg => jpeg::memory(bytes, fit),
        Kind::Gif => gif::memory(bytes, fit),
        Kind::WebP => webp::memory(bytes, fit),
        Kind::Svg | Kind::Unknown => None,
    }
}

/// 大きさが 0 のベクタを、確保に失敗してもパニックしない形で作る
pub(crate) fn zeroed<T: Clone + Default>(len: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| Error::TooLarge)?;
    v.resize(len, T::default());
    Ok(v)
}
