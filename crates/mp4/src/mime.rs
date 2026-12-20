//! MIME 文字列（`video/mp4; codecs="avc1.4d401f, mp4a.40.2"`）の解釈と対応の判定
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MimeType {
    /// `video/mp4` など（小文字）
    pub essence: String,
    pub codecs: Vec<String>,
}

pub fn parse_mime(s: &str) -> Option<MimeType> {
    let mut parts = s.split(';');
    let essence = parts.next()?.trim();
    if essence.is_empty() || !essence.contains('/') {
        return None;
    }
    let mut codecs = Vec::new();
    for p in parts {
        let p = p.trim();
        let Some((k, v)) = p.split_once('=') else { continue };
        if !k.trim().eq_ignore_ascii_case("codecs") {
            continue;
        }
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
        for c in v.split(',') {
            let c = c.trim();
            if !c.is_empty() {
                codecs.push(String::from(c));
            }
        }
    }
    Some(MimeType { essence: essence.to_ascii_lowercase(), codecs })
}

fn hex2(s: &str) -> Option<u8> {
    if s.len() != 2 {
        return None;
    }
    u8::from_str_radix(s, 16).ok()
}

/// 1 つのコーデック文字列が対応か（avc1/avc3 は profile 66/77/100・level 4.1 まで、AAC は LC/SBR/PS）
fn codec_ok(c: &str) -> (bool, bool) {
    // (対応, 映像か)
    let lower = c.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("avc1.").or_else(|| lower.strip_prefix("avc3.")) {
        if rest.len() != 6 || !rest.is_ascii() {
            return (false, true);
        }
        let (Some(p), Some(_cs), Some(l)) = (hex2(&rest[0..2]), hex2(&rest[2..4]), hex2(&rest[4..6])) else {
            return (false, true);
        };
        return (matches!(p, 66 | 77 | 100) && (10..=41).contains(&l), true);
    }
    match lower.as_str() {
        "mp4a.40.2" | "mp4a.40.02" | "mp4a.40.5" | "mp4a.40.05" | "mp4a.40.29" => (true, false),
        _ => (
            false,
            lower.starts_with("avc")
                || lower.starts_with("hev")
                || lower.starts_with("vp")
                || lower.starts_with("av01"),
        ),
    }
}

/// `MediaSource.isTypeSupported` 用
pub fn is_type_supported(s: &str) -> bool {
    let Some(m) = parse_mime(s) else { return false };
    let video_ok = m.essence == "video/mp4";
    if !video_ok && m.essence != "audio/mp4" {
        return false;
    }
    for c in &m.codecs {
        let (ok, is_video) = codec_ok(c);
        if !ok || (is_video && !video_ok) {
            return false;
        }
    }
    true
}
