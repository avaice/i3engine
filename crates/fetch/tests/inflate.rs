// 展開: Python の zlib と Mac の gzip で作ったデータを展開して、元と突き合わせる

mod common;

use common::{Rng, random_chunks};
use fetch::inflate::{Format, Inflate, InflateError, adler32, crc32, decompress};

/// 区切って渡して展開する。戻り値は（出力、読んだバイト数、結果）
fn inflate_chunks(format: Format, chunks: &[&[u8]]) -> (Vec<u8>, usize, Result<(), InflateError>) {
    let mut out = Vec::new();
    let mut used = 0;
    let mut inflate = Inflate::new(format);
    for chunk in chunks {
        match inflate.feed(chunk, &mut |data| out.extend_from_slice(data)) {
            Ok(n) => used += n,
            Err(e) => return (out, used, Err(e)),
        }
    }
    let result = inflate.finish();
    (out, used, result)
}

/// 呼び出し側のバッファへ少しずつ出す
fn inflate_read(format: Format, data: &[u8], in_step: usize, out_step: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    let mut inflate = Inflate::new(format);
    let mut buf = vec![0; out_step];
    let mut pos = 0;
    loop {
        let end = (pos + in_step).min(data.len());
        let (used, written) = inflate.read(&data[pos..end], &mut buf)?;
        out.extend_from_slice(&buf[..written]);
        pos += used;
        if used == 0 && written == 0 && end == data.len() {
            break;
        }
    }
    inflate.finish()?;
    Ok(out)
}

fn formats(name: &str) -> &'static [Format] {
    match name.rsplit('.').next().unwrap() {
        "gz" => &[Format::Gzip],
        "zz" => &[Format::Zlib, Format::Auto],
        "df" => &[Format::Raw, Format::Auto],
        _ => &[],
    }
}

fn vectors() -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let names = common::list("inflate");
    names
        .iter()
        .filter(|n| !n.ends_with(".bin"))
        .map(|n| {
            let source = format!("inflate/{}.bin", n.split('.').next().unwrap());
            (n.clone(), common::data(&format!("inflate/{n}")).unwrap(), common::data(&source).unwrap())
        })
        .collect()
}

#[test]
fn checksums() {
    assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
    assert_eq!(crc32(0, b""), 0);
    assert_eq!(adler32(1, b"Wikipedia"), 0x11E6_0398);
    assert_eq!(adler32(adler32(1, b"Wiki"), b"pedia"), 0x11E6_0398);
    let mut rng = Rng(5);
    let data = rng.bytes(100_000);
    let (mut c, mut a) = (0, 1);
    for chunk in random_chunks(&data, &mut rng, 300) {
        c = crc32(c, chunk);
        a = adler32(a, chunk);
    }
    assert_eq!((c, a), (crc32(0, &data), adler32(1, &data)));
}

#[test]
fn all_vectors() {
    let vectors = vectors();
    let mut count = 0;
    for (name, data, expect) in &vectors {
        for &format in formats(name) {
            let (out, used, result) = inflate_chunks(format, &[data]);
            assert_eq!(result, Ok(()), "{name} {format:?}");
            assert!(out == *expect, "{name} {format:?}: output differs");
            assert_eq!(used, data.len(), "{name} {format:?}");
            assert!(decompress(format, data, expect.len()).as_ref() == Some(expect), "{name}");
            if !expect.is_empty() {
                assert!(decompress(format, data, expect.len() - 1).is_none(), "{name}: limit");
            }

            // 乱数で区切る
            let mut rng = Rng(count + 1);
            for max in [3, 100, 70_000] {
                let (out, used, result) = inflate_chunks(format, &random_chunks(data, &mut rng, max));
                assert!(
                    result == Ok(()) && out == *expect && used == data.len(),
                    "{name} {format:?} chunks up to {max}"
                );
            }
            // 呼び出し側のバッファへ出す
            for (in_step, out_step) in [(usize::MAX, 1 << 20), (1000, 77), (5, 100_000), (64, 300)] {
                let out = inflate_read(format, data, in_step.min(data.len().max(1)), out_step);
                assert!(out.as_ref() == Ok(expect), "{name} {format:?} read {in_step}/{out_step}");
            }
            count += 1;
        }
    }
    common::note(&format!("inflate: {count} streams from {} files", vectors.len()));
}

#[test]
fn one_byte_at_a_time() {
    let mut count = 0;
    for (name, data, expect) in &vectors() {
        // 大きいものは時間がかかるので、圧縮後 700KB までに絞る
        if data.len() > 700_000 {
            continue;
        }
        for &format in formats(name) {
            let single: Vec<&[u8]> = data.chunks(1).collect();
            let (out, used, result) = inflate_chunks(format, &single);
            assert!(result == Ok(()) && out == *expect && used == data.len(), "{name} {format:?}");
            let out = inflate_read(format, data, 1, 1);
            assert!(out.as_ref() == Ok(expect), "{name} {format:?} read 1/1");
            count += 1;
        }
    }
    common::note(&format!("inflate one byte at a time: {count} streams"));
}

#[test]
fn cut_anywhere() {
    // 小さいものは、2 つに分ける位置をすべて試す
    let mut count = 0;
    for (name, data, expect) in &vectors() {
        if data.len() > 400 {
            continue;
        }
        for &format in formats(name) {
            for cut in 0..=data.len() {
                let (out, used, result) = inflate_chunks(format, &[&data[..cut], &data[cut..]]);
                assert!(result == Ok(()) && out == *expect && used == data.len(), "{name} {format:?} cut at {cut}");
                count += 1;
            }
        }
    }
    // 大きいものは、先頭 200 バイトまでの各位置で分ける（ヘッダと符号表のあたり）
    for name in ["mixed.l6.gz", "mixed.l9.zz", "mixed.l1.df", "mixed.fixed.gz", "mixed.flush.gz"] {
        let source = format!("inflate/{}.bin", name.split('.').next().unwrap());
        let (Some(data), Some(expect)) = (common::data(&format!("inflate/{name}")), common::data(&source)) else {
            return;
        };
        for cut in 0..200 {
            let (out, _, result) = inflate_chunks(formats(name)[0], &[&data[..cut], &data[cut..]]);
            assert!(result == Ok(()) && out == expect, "{name} cut at {cut}");
            count += 1;
        }
    }
    common::note(&format!("inflate cut anywhere: {count} cuts"));
}

#[test]
fn stops_at_end_of_stream() {
    // うしろに別のデータが続いていても、圧縮データの終わりで読むのをやめる
    for (name, data, expect) in &vectors() {
        if data.len() > 200_000 {
            continue;
        }
        let mut joined = data.clone();
        joined.extend_from_slice(b"HTTP/1.1 200 OK\r\nnext response follows here\r\n\r\n");
        for &format in formats(name) {
            // 生の DEFLATE を 2 バイトで見分けるときは、短すぎるデータで 1 バイト読みすぎることがある
            if format == Format::Auto && data.len() < 2 {
                continue;
            }
            let (out, used, result) = inflate_chunks(format, &[&joined]);
            assert!(result == Ok(()) && out == *expect, "{name} {format:?}");
            assert_eq!(used, data.len(), "{name} {format:?}");
            let single: Vec<&[u8]> = joined.chunks(1).collect();
            let (out, used, result) = inflate_chunks(format, &single);
            assert!(result == Ok(()) && out == *expect, "{name} {format:?}");
            assert_eq!(used, data.len(), "{name} {format:?} one byte at a time");
        }
    }
}

#[test]
fn truncated() {
    let mut rng = Rng(11);
    let mut count = 0;
    for (name, data, expect) in &vectors() {
        // 小さいものは全位置、大きいものは乱数で選んだ位置で切る
        let cuts: Vec<usize> = if data.len() <= 300 {
            (0..data.len()).collect()
        } else {
            (0..30).map(|_| rng.below(data.len())).collect()
        };
        for &format in formats(name) {
            for &cut in &cuts {
                let (out, _, result) = inflate_chunks(format, &[&data[..cut]]);
                assert!(result.is_err(), "{name} {format:?} cut at {cut}: {result:?}");
                // 切れる前までは正しく出ている
                if result == Err(InflateError::Truncated) {
                    assert!(expect.starts_with(&out), "{name} {format:?} cut at {cut}");
                }
                count += 1;
            }
        }
    }
    common::note(&format!("inflate truncated: {count} cuts"));
}

#[test]
fn corrupted() {
    let mut rng = Rng(21);
    let (mut count, mut rejected) = (0, 0);
    for (name, data, expect) in &vectors() {
        if data.is_empty() || data.len() > 700_000 {
            continue;
        }
        for &format in formats(name) {
            for round in 0..40 {
                let mut bad = data.clone();
                let at = if round < 20 { rng.below(bad.len().min(64)) } else { rng.below(bad.len()) };
                match round % 3 {
                    0 => bad[at] ^= 1 << rng.below(8),
                    1 => bad[at] = rng.next() as u8,
                    _ => {
                        bad.remove(at);
                    }
                }
                if bad == *data {
                    continue;
                }
                let (out, _, result) = inflate_chunks(format, &random_chunks(&bad, &mut rng, 5000));
                count += 1;
                match result {
                    Err(_) => rejected += 1,
                    // 検査値のある形式で通るのは、gzip ヘッダの時刻など中身に関係しない所を変えたときだけ
                    Ok(()) if format == Format::Gzip || format == Format::Zlib => {
                        assert!(out == *expect, "{name} {format:?}: corrupted data accepted")
                    }
                    Ok(()) => {}
                }
            }
        }
    }
    common::note(&format!("inflate corrupted: {rejected}/{count} rejected, no wrong output accepted"));
}

#[test]
fn garbage() {
    let mut rng = Rng(31);
    for round in 0..20_000 {
        let len = rng.below(600);
        let mut data = rng.bytes(len);
        let format = [Format::Raw, Format::Zlib, Format::Gzip, Format::Auto][round % 4];
        // ヘッダを通り抜けて、ブロックの中身まで届くものも混ぜる
        match (format, data.len() >= 12, round % 3) {
            (Format::Gzip, true, 0) => data[..10].copy_from_slice(&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3]),
            (Format::Zlib, true, 0) => data[..2].copy_from_slice(&[0x78, 0x9C]),
            (Format::Raw, true, _) => data[0] = data[0] & !7 | [5, 4, 3, 1][round % 4],
            _ => {}
        }
        let chunks = random_chunks(&data, &mut rng, 50);
        let (out, _, _) = inflate_chunks(format, &chunks);
        assert!(out.len() <= 600 * 258);
    }
}

#[test]
fn handmade() {
    let raw = |data: &[u8]| inflate_chunks(Format::Raw, &[data]);
    // 無圧縮ブロック: 長さと、そのビット反転が合わない
    assert_eq!(raw(&[1, 1, 0, 0, 0, b'a']).2, Err(InflateError::Block));
    assert_eq!(raw(&[1, 1, 0, 0xFE, 0xFF, b'a']), (b"a".to_vec(), 6, Ok(())));
    // ブロックの種類 3
    assert_eq!(raw(&[7, 0]).2, Err(InflateError::Block));
    // 固定ハフマンで、出力の先頭より前を参照する（長さ 3、距離 1）
    assert_eq!(raw(&[0x03, 0x02, 0x00]).2, Err(InflateError::Distance));
    // 固定ハフマンの空のブロック
    assert_eq!(raw(&[3, 0]), (Vec::new(), 2, Ok(())));
    // gzip: 検査値が違う、長さが違う
    let gz = decompress_ok(Format::Gzip, b"hello");
    let mut bad = gz.clone();
    let n = bad.len();
    bad[n - 8] ^= 1;
    assert_eq!(inflate_chunks(Format::Gzip, &[&bad]).2, Err(InflateError::Checksum));
    let mut bad = gz.clone();
    bad[n - 1] ^= 1;
    assert_eq!(inflate_chunks(Format::Gzip, &[&bad]).2, Err(InflateError::Checksum));
    // gzip と zlib のヘッダ
    assert_eq!(inflate_chunks(Format::Gzip, &[b"\x1F\x8C"]).2, Err(InflateError::Header));
    assert_eq!(inflate_chunks(Format::Gzip, &[b"\x1F\x8B\x07"]).2, Err(InflateError::Header));
    assert_eq!(inflate_chunks(Format::Zlib, &[b"\x78\x9D"]).2, Err(InflateError::Header));
    assert_eq!(inflate_chunks(Format::Zlib, &[b"\x78\xBB"]).2, Err(InflateError::Header)); // 辞書つき
    // 誤りのあとは、何を渡しても同じ誤りを返す
    let mut inflate = Inflate::new(Format::Raw);
    assert_eq!(inflate.step(&[7]).err(), Some(InflateError::Block));
    assert_eq!(inflate.step(&[3, 0]).err(), Some(InflateError::Block));
    assert_eq!(inflate.finish(), Err(InflateError::Block));
}

/// テスト用: 固定ハフマンのリテラルだけで gzip を作る
fn decompress_ok(format: Format, text: &[u8]) -> Vec<u8> {
    assert_eq!(format, Format::Gzip);
    let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
    let mut bits: Vec<bool> = vec![true, true, false]; // 最後のブロック、固定ハフマン
    let mut push = |code: u32, len: u32| {
        for i in (0..len).rev() {
            bits.push(code >> i & 1 != 0);
        }
    };
    for &b in text {
        assert!(b < 144);
        push(0x30 + b as u32, 8);
    }
    push(0, 7);
    for chunk in bits.chunks(8) {
        out.push(chunk.iter().enumerate().fold(0, |byte, (i, &bit)| byte | (bit as u8) << i));
    }
    out.extend_from_slice(&crc32(0, text).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    assert_eq!(decompress(format, &out, 1 << 20).as_deref(), Some(text));
    out
}
