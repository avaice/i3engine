//! canPlayType・MediaSource.isTypeSupported
use mp4::parse_mime;

/// isTypeSupported で受ける映像の上限（YouTube は width・height・framerate 付きで問い合わせて画質を選ぶ）
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// 長辺・短辺の上限（縦長の動画は入れ替えて比べる）
    pub max_long: u32,
    pub max_short: u32,
    pub max_fps: u32,
    /// level_idc の上限（40 = 4.0）
    pub max_level: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_long: 1280, max_short: 720, max_fps: 30, max_level: 40 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Video,
    Audio,
}

fn hex2(s: &str) -> Option<u8> {
    if s.len() != 2 { None } else { u8::from_str_radix(s, 16).ok() }
}

/// 1 つのコーデック文字列。対応なら Some(種類)
fn codec(c: &str, lim: &Limits) -> Option<Kind> {
    let l = c.trim();
    let lower = |p: &str| l.len() >= p.len() && l[..p.len()].eq_ignore_ascii_case(p);
    if lower("avc1.") || lower("avc3.") {
        let rest = &l[5..];
        let (p, _, lv) = (hex2(rest.get(0..2)?)?, hex2(rest.get(2..4)?)?, hex2(rest.get(4..6)?)?);
        if rest.len() != 6 || !matches!(p, 66 | 77 | 100) || lv == 0 || lv > lim.max_level {
            return None;
        }
        return Some(Kind::Video);
    }
    if l.eq_ignore_ascii_case("mp4a.40.2") || l.eq_ignore_ascii_case("mp4a.40.02") {
        return Some(Kind::Audio);
    }
    None
}

/// HTMLMediaElement.canPlayType。"" / "maybe" / "probably"
pub fn can_play_type(mime: &str) -> &'static str {
    check(mime, &Limits { max_long: u32::MAX, max_short: u32::MAX, max_fps: u32::MAX, max_level: 40 }, false)
}

/// MediaSource.isTypeSupported（既定の上限で）
pub fn is_type_supported(mime: &str) -> bool {
    is_type_supported_with(mime, &Limits::default())
}

/// MediaSource.isTypeSupported。codecs のない "video/mp4" も true（Chrome と同じ）
pub fn is_type_supported_with(mime: &str, lim: &Limits) -> bool {
    !check(mime, lim, true).is_empty()
}

fn param(mime: &str, key: &str) -> Option<u64> {
    for p in mime.split(';').skip(1) {
        let Some((k, v)) = p.split_once('=') else { continue };
        if k.trim().eq_ignore_ascii_case(key) {
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            // 小数（framerate=29.97）は整数部を切り上げる
            let (i, f) = v.split_once('.').unwrap_or((v, ""));
            let n: u64 = i.parse().ok()?;
            return Some(if f.bytes().any(|b| b != b'0') { n + 1 } else { n });
        }
    }
    None
}

fn check(mime: &str, lim: &Limits, mse: bool) -> &'static str {
    let Some(m) = parse_mime(mime) else { return "" };
    let video_ok = match m.essence.as_str() {
        "video/mp4" => true,
        "audio/mp4" => false,
        _ => return "",
    };
    if mse {
        let (w, h) = (param(mime, "width").unwrap_or(0), param(mime, "height").unwrap_or(0));
        let (long, short) = (w.max(h), w.min(h));
        if long > lim.max_long as u64 || short > lim.max_short as u64 {
            return "";
        }
        if param(mime, "framerate").unwrap_or(0) > lim.max_fps as u64 {
            return "";
        }
    }
    if m.codecs.is_empty() {
        return "maybe";
    }
    for c in &m.codecs {
        match codec(c, lim) {
            Some(Kind::Video) if !video_ok => return "",
            Some(_) => {}
            None => return "",
        }
    }
    "probably"
}
