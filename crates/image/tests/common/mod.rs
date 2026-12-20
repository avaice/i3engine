// テスト用: 取得した画像の場所、正解の画素（BMP・PAM）の読み込み、PNG の書き出し、乱数
#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testdata")
}

/// `dir` の中の、拡張子が `exts` のどれかのファイル（名前順）。フォルダがなければ空
pub fn files(dir: &str, exts: &[&str]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(testdata().join(dir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e)))
        .collect();
    found.sort();
    if found.is_empty() {
        eprintln!("{dir}: skipped (run tools/fetch-testdata.sh)");
    }
    found
}

pub fn name(path: &Path) -> String {
    path.strip_prefix(testdata()).unwrap_or(path).display().to_string()
}

/// 正解の画素。0xAARRGGBB
pub struct Reference {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

/// `<画像>.<ext>` の正解を読む。なければ（正解を作る側が読めなかった画像も）None
pub fn reference(image: &Path, ext: &str) -> Option<Reference> {
    let mut path = image.as_os_str().to_owned();
    path.push(".");
    path.push(ext);
    let bytes = std::fs::read(path).ok()?;
    if ext == "bmp" { read_bmp(&bytes) } else { read_pam(&bytes) }
}

/// 無圧縮の BMP（24・32 ビット）
pub fn read_bmp(b: &[u8]) -> Option<Reference> {
    if b.len() < 54 || &b[..2] != b"BM" {
        return None;
    }
    let u32_at = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let offset = u32_at(10) as usize;
    let (width, height) = (u32_at(18) as i32, u32_at(22) as i32);
    let bits = u16::from_le_bytes([b[28], b[29]]) as usize;
    let compression = u32_at(30);
    if !(bits == 24 || bits == 32) || !(compression == 0 || compression == 3) || width <= 0 || height == 0 {
        return None;
    }
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let stride = (w * bits / 8 + 3) & !3;
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = if height < 0 { y } else { h - 1 - y };
        let line = b.get(offset + row * stride..offset + row * stride + w * bits / 8)?;
        for p in line.chunks_exact(bits / 8) {
            let a = if bits == 32 { p[3] } else { 255 };
            pixels.push(u32::from_le_bytes([p[0], p[1], p[2], a]));
        }
    }
    Some(Reference { width: w as u32, height: h as u32, pixels })
}

/// PAM（P7）。深さ 1〜4、最大値 255
pub fn read_pam(b: &[u8]) -> Option<Reference> {
    let end = b.windows(7).position(|w| w == b"ENDHDR\n")? + 7;
    let header = std::str::from_utf8(&b[..end]).ok()?;
    let field =
        |key: &str| -> Option<usize> { header.lines().find_map(|line| line.strip_prefix(key)?.trim().parse().ok()) };
    let (w, h, depth) = (field("WIDTH ")?, field("HEIGHT ")?, field("DEPTH ")?);
    if field("MAXVAL ")? != 255 || !(1..=4).contains(&depth) {
        return None;
    }
    let data = b.get(end..end + w * h * depth)?;
    let pixels = data
        .chunks_exact(depth)
        .map(|p| match depth {
            1 => u32::from_be_bytes([255, p[0], p[0], p[0]]),
            2 => u32::from_be_bytes([p[1], p[0], p[0], p[0]]),
            3 => u32::from_be_bytes([255, p[0], p[1], p[2]]),
            _ => u32::from_be_bytes([p[3], p[0], p[1], p[2]]),
        })
        .collect();
    Some(Reference { width: w as u32, height: h as u32, pixels })
}

/// 画素の差。戻り値は（チャンネルごとの差の最大、平均）。透明度が両方 0 の画素の色は比べない
pub fn diff(a: &[u32], b: &[u32]) -> (u32, f64) {
    assert_eq!(a.len(), b.len());
    let (mut max, mut sum) = (0, 0u64);
    for (&p, &q) in a.iter().zip(b) {
        if p >> 24 == 0 && q >> 24 == 0 {
            continue;
        }
        for shift in [0, 8, 16, 24] {
            let d = (p >> shift & 0xFF).abs_diff(q >> shift & 0xFF);
            max = max.max(d);
            sum += d as u64;
        }
    }
    (max, sum as f64 / (a.len() * 4) as f64)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = crc >> 1 ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// 無圧縮の PNG（RGBA 8 ビット）にする
pub fn png(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(pixels.len() * 4 + height as usize);
    for row in pixels.chunks_exact(width as usize) {
        raw.push(0);
        for p in row {
            raw.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(blocks.peek().is_none() as u8);
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend((b << 16 | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(body);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend(width.to_be_bytes());
    ihdr.extend(height.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    out
}

/// 再現できる乱数（xorshift）
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}
