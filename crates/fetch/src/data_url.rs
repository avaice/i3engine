//! data: URL の本文の取り出し（Fetch Standard の data: URL processor）

use alloc::vec::Vec;

use crate::http::ContentType;
use crate::url::{Url, percent_decode};

/// data: URL の中身
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DataUrl {
    pub content_type: ContentType,
    pub body: Vec<u8>,
}

fn is_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

/// data: URL から種類と本文を取り出す。形が正しくなければ None
pub fn decode(url: &Url) -> Option<DataUrl> {
    if url.scheme() != "data" {
        return None;
    }
    let input = url.without_fragment().as_bytes().strip_prefix(b"data:")?;
    let comma = input.iter().position(|&b| b == b',')?;
    let mut mime = input[..comma].trim_ascii();
    let mut body = percent_decode(&input[comma + 1..]);
    // 種類の末尾が ";base64"（間の空白は許す）なら、本文は base64
    if let Some(rest) =
        mime.len().checked_sub(6).filter(|&n| mime[n..].eq_ignore_ascii_case(b"base64")).map(|n| &mime[..n])
    {
        let spaces = rest.iter().rev().take_while(|&&b| b == b' ').count();
        if let [rest @ .., b';'] = &rest[..rest.len() - spaces] {
            body = base64(&body)?;
            mime = rest;
        }
    }
    let mut full = Vec::new();
    if mime.starts_with(b";") {
        full.extend_from_slice(b"text/plain");
    }
    full.extend_from_slice(mime);
    let content_type = ContentType::parse(&full)
        .unwrap_or_else(|| ContentType { essence: "text/plain".into(), charset: Some("US-ASCII".into()) });
    Some(DataUrl { content_type, body })
}

/// 空白を無視し、末尾の '=' を省いてもよい base64（Infra Standard の forgiving-base64 decode）
pub fn base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut data: Vec<u8> = input.iter().copied().filter(|&b| !is_space(b)).collect();
    // 4 の倍数のときだけ、末尾の '=' を 2 つまで外す
    if data.len() % 4 == 0 {
        for _ in 0..2 {
            if data.last() == Some(&b'=') {
                data.pop();
            }
        }
    }
    if data.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3 + 2);
    let (mut bits, mut count) = (0u32, 0);
    for &b in &data {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | value as u32;
        count += 1;
        if count == 4 {
            out.extend_from_slice(&bits.to_be_bytes()[1..]);
            (bits, count) = (0, 0);
        }
    }
    // 端数のビットは捨てる
    match count {
        2 => out.push((bits >> 4) as u8),
        3 => out.extend_from_slice(&[(bits >> 10) as u8, (bits >> 2) as u8]),
        _ => {}
    }
    Some(out)
}
