// SVG を PNG にする
//   cargo run --release --example png -- <出力フォルダ> <長い辺の画素数> <SVG>...

use std::path::Path;

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend(data);
    let crc = crc32(&out[start..]);
    out.extend(crc.to_be_bytes());
}

// 圧縮しない deflate で包んだ RGBA の PNG
fn png(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for row in pixels.chunks(width as usize) {
        raw.push(0);
        for &pixel in row {
            raw.extend([(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8, (pixel >> 24) as u8]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(0xFFFF).peekable();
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
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, long, files @ ..] = args.as_slice() else {
        eprintln!("usage: png <出力フォルダ> <長い辺の画素数> <SVG>...");
        std::process::exit(2);
    };
    let long: u32 = long.parse().expect("長い辺の画素数");
    std::fs::create_dir_all(dir).unwrap();
    for file in files {
        let bytes = std::fs::read(file).unwrap();
        let stem = Path::new(file).file_stem().unwrap().to_string_lossy();
        let Some(image) = svg::Svg::parse(&bytes) else {
            println!("{stem}: SVG ではない");
            continue;
        };
        let (width, height) = image.size();
        let scale = long as f32 / width.max(height) as f32;
        let (out_width, out_height) =
            (((width as f32 * scale).round() as u32).max(1), ((height as f32 * scale).round() as u32).max(1));
        let start = std::time::Instant::now();
        let Some((pixels, skipped)) = image.render(out_width, out_height, 0xFF00_0000) else {
            println!("{stem}: {width}x{height} 描けない");
            continue;
        };
        let elapsed = start.elapsed();
        std::fs::write(format!("{dir}/{stem}.png"), png(out_width, out_height, &pixels)).unwrap();
        let note: String = skipped
            .fields()
            .iter()
            .filter(|(_, count)| *count > 0)
            .map(|(name, count)| format!(" {name}={count}"))
            .collect();
        println!("{stem}: {width}x{height} -> {out_width}x{out_height} {:.2}ms{note}", elapsed.as_secs_f64() * 1e3);
    }
}
