// 文字コードの判定と変換

mod common;

use common::{Json, Rng, random_chunks};
use fetch::encoding::{Decoder, Encoding, LabelError, Source, TextDecoder, bom, label_name, prescan};

fn decode_chunks(encoding: Encoding, chunks: &[&[u8]]) -> String {
    let mut out = String::new();
    let mut decoder = Decoder::new(encoding);
    for chunk in chunks {
        decoder.feed(chunk, &mut |s| out.push_str(s));
    }
    decoder.finish(&mut |s| out.push_str(s));
    out
}

fn decode(encoding: Encoding, input: &[u8]) -> String {
    decode_chunks(encoding, &[input])
}

/// 一度に渡しても、1 バイトずつでも、乱数で区切っても同じ結果になることを確かめて返す
fn decode_all_ways(encoding: Encoding, input: &[u8]) -> String {
    let whole = decode(encoding, input);
    let single: Vec<&[u8]> = input.chunks(1).collect();
    assert_eq!(decode_chunks(encoding, &single), whole, "{encoding:?}: 1 byte at a time");
    let mut rng = Rng(input.len() as u64 + 1);
    for max in [2, 3, 7, 100, 5000] {
        assert_eq!(
            decode_chunks(encoding, &random_chunks(input, &mut rng, max)),
            whole,
            "{encoding:?}: chunks up to {max}"
        );
    }
    whole
}

const ALL: [Encoding; 12] = [
    Encoding::Utf8,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::ShiftJis,
    Encoding::EucJp,
    Encoding::Iso2022Jp,
    Encoding::Windows1252,
    Encoding::EucKr,
    Encoding::Big5,
    Encoding::Gbk,
    Encoding::Gb18030,
    Encoding::XUserDefined,
];

/// 仕様の index ファイルを (番号, 文字) の並びにする
fn index(name: &str) -> Option<Vec<(usize, char)>> {
    let src = common::text(&format!("encoding/{name}"))?;
    Some(
        src.lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let mut cols = l.split('\t');
                let pointer = cols.next().unwrap().trim().parse().unwrap();
                let code = u32::from_str_radix(cols.next().unwrap().trim_start_matches("0x"), 16).unwrap();
                (pointer, char::from_u32(code).unwrap())
            })
            .collect(),
    )
}

#[test]
fn labels() {
    let Some(src) = common::text("encoding/encodings.json") else { return };
    let mut count = 0;
    for group in Json::parse(&src).array() {
        for enc in group.get("encodings").unwrap().array() {
            let name = enc.get("name").unwrap().str().unwrap();
            for label in enc.get("labels").unwrap().array() {
                let label = label.str().unwrap();
                assert_eq!(label_name(label.as_bytes()), Some(name), "{label}");
                assert_eq!(label_name(format!(" \t{}\n", label.to_uppercase()).as_bytes()), Some(name), "{label}");
                match Encoding::for_label(label.as_bytes()) {
                    Ok(encoding) => assert_eq!(encoding.name(), name),
                    Err(e) => assert_eq!(
                        e,
                        LabelError::Unsupported(
                            enc.get("name").map(|_| label_name(label.as_bytes()).unwrap()).unwrap()
                        )
                    ),
                }
                count += 1;
            }
        }
    }
    assert_eq!(count, 228);
    for encoding in ALL {
        assert_eq!(Encoding::for_label(encoding.name().as_bytes()), Ok(encoding));
    }
    assert_eq!(Encoding::for_label(b"latin1"), Ok(Encoding::Windows1252));
    assert_eq!(Encoding::for_label(b"US-ASCII"), Ok(Encoding::Windows1252));
    assert_eq!(Encoding::for_label(b"EUC-KR"), Ok(Encoding::EucKr));
    assert_eq!(Encoding::for_label(b"iso-2022-kr"), Err(LabelError::Unsupported("replacement")));
    for unknown in ["", " ", "utf-9", "utf\u{0}8", "u t f - 8", "a-very-long-label-that-is-not-in-the-table-at-all"] {
        assert_eq!(Encoding::for_label(unknown.as_bytes()), Err(LabelError::Unknown), "{unknown:?}");
    }
}

#[test]
fn jis0208_exhaustive() {
    let Some(index) = index("index-jis0208.txt") else { return };
    let mut mapped = vec![None; 11280];
    for &(pointer, c) in &index {
        mapped[pointer] = Some(c);
    }
    // Shift_JIS: 2 バイトの組すべて
    let mut checked = 0;
    for lead in (0x81..=0x9Fu8).chain(0xE0..=0xFC) {
        for trail in 0..=0xFFu8 {
            let got = decode(Encoding::ShiftJis, &[lead, trail]);
            let expect = if matches!(trail, 0x40..=0x7E | 0x80..=0xFC) {
                let pointer = (lead - if lead < 0xA0 { 0x81 } else { 0xC1 }) as usize * 188
                    + (trail - if trail < 0x7F { 0x40 } else { 0x41 }) as usize;
                match mapped[pointer] {
                    Some(c) => c.to_string(),
                    None if (8836..=10715).contains(&pointer) => {
                        char::from_u32(0xE000 + (pointer - 8836) as u32).unwrap().to_string()
                    }
                    None if trail < 0x80 => format!("\u{FFFD}{}", trail as char),
                    None => "\u{FFFD}".into(),
                }
            } else if trail < 0x80 {
                format!("\u{FFFD}{}", trail as char)
            } else {
                "\u{FFFD}".into()
            };
            assert_eq!(got, expect, "Shift_JIS {lead:02X} {trail:02X}");
            checked += 1;
        }
    }
    // EUC-JP と ISO-2022-JP: 94×94 のすべて
    for row in 0..94u8 {
        for cell in 0..94u8 {
            let c = mapped[row as usize * 94 + cell as usize];
            let expect = c.map_or("\u{FFFD}".to_string(), |c| c.to_string());
            assert_eq!(decode(Encoding::EucJp, &[0xA1 + row, 0xA1 + cell]), expect, "EUC-JP {row} {cell}");
            let jis = [0x1B, b'$', b'B', 0x21 + row, 0x21 + cell, 0x1B, b'(', b'B'];
            assert_eq!(decode(Encoding::Iso2022Jp, &jis), expect, "ISO-2022-JP {row} {cell}");
            checked += 2;
        }
    }
    common::note(&format!("jis0208: {} index entries, {checked} byte sequences checked", index.len()));
}

#[test]
fn jis0212_exhaustive() {
    let Some(index) = index("index-jis0212.txt") else { return };
    let mut mapped = vec![None; 94 * 94];
    for &(pointer, c) in &index {
        mapped[pointer] = Some(c);
    }
    for row in 0..94u8 {
        for cell in 0..94u8 {
            let expect = mapped[row as usize * 94 + cell as usize].map_or("\u{FFFD}".to_string(), |c| c.to_string());
            assert_eq!(decode(Encoding::EucJp, &[0x8F, 0xA1 + row, 0xA1 + cell]), expect, "EUC-JP 8F {row} {cell}");
        }
    }
    common::note(&format!("jis0212: {} index entries, {} byte sequences checked", index.len(), 94 * 94));
}

#[test]
fn single_bytes() {
    let Some(index) = index("index-windows-1252.txt") else { return };
    for (pointer, c) in index {
        assert_eq!(decode(Encoding::Windows1252, &[0x80 + pointer as u8]), c.to_string());
    }
    for b in 0..0x80u8 {
        for encoding in [Encoding::Windows1252, Encoding::ShiftJis, Encoding::EucJp, Encoding::Utf8] {
            assert_eq!(decode(encoding, &[b]), (b as char).to_string());
        }
    }
    // Shift_JIS の 1 バイト: 0x80 はそのまま、半角カナ、割り当てなし
    assert_eq!(decode(Encoding::ShiftJis, &[0x80]), "\u{80}");
    assert_eq!(decode(Encoding::ShiftJis, &[0xA1, 0xDF]), "\u{FF61}\u{FF9F}");
    assert_eq!(decode(Encoding::ShiftJis, &[0xA0, 0xFD, 0xFE, 0xFF]), "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}");
    // EUC-JP の半角カナと、誤ったあとの ASCII の読み直し
    assert_eq!(decode(Encoding::EucJp, &[0x8E, 0xA1, 0x8E, 0xDF]), "\u{FF61}\u{FF9F}");
    assert_eq!(
        decode(Encoding::EucJp, &[0x8E, 0x41, 0x8F, 0x42, 0xA1, 0x43, 0x8F, 0xA1, 0x44]),
        "\u{FFFD}A\u{FFFD}B\u{FFFD}C\u{FFFD}D"
    );
    assert_eq!(decode(Encoding::EucJp, &[0x8E, 0xE0, 0x80, 0xFF, 0xA0]), "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}");
    // 文字の途中で終わる
    assert_eq!(decode(Encoding::ShiftJis, &[0x41, 0x82]), "A\u{FFFD}");
    assert_eq!(decode(Encoding::EucJp, &[0x8F, 0xA1]), "\u{FFFD}");
    assert_eq!(decode(Encoding::Utf8, &[0xE3, 0x81]), "\u{FFFD}");
}

#[test]
fn japanese_page() {
    let Some(expect) = common::text("text/ja.utf8") else { return };
    for (file, encoding) in [
        ("ja.utf8", Encoding::Utf8),
        ("ja.sjis", Encoding::ShiftJis),
        ("ja.euc", Encoding::EucJp),
        ("ja.jis", Encoding::Iso2022Jp),
        ("ja.utf16le", Encoding::Utf16Le),
        ("ja.utf16be", Encoding::Utf16Be),
    ] {
        let data = common::data(&format!("text/{file}")).unwrap();
        // 全体は大きいので、全通りの区切りは先頭だけで試す
        assert!(decode(encoding, &data) == expect, "{file}");
        let mut rng = Rng(7);
        assert!(decode_chunks(encoding, &random_chunks(&data, &mut rng, 4096)) == expect, "{file} in chunks");
        let head = &data[..20000];
        decode_all_ways(encoding, head);
    }
}

/// JS の文字列リテラルの中身を読む
fn js_string(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next().unwrap() {
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
            }
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
            }
            other => out.push(other),
        }
    }
    out
}

fn js_bytes(s: &str) -> Vec<u8> {
    s.split(',')
        .filter(|x| !x.trim().is_empty())
        .map(|x| u8::from_str_radix(x.trim().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

#[test]
fn wpt_iso_2022_jp() {
    let Some(src) = common::text("wpt/iso-2022-jp-decoder.any.js") else { return };
    let mut count = 0;
    for line in src.lines().filter(|l| l.starts_with("decode([")) {
        let (bytes, rest) = line["decode([".len()..].split_once("], \"").unwrap();
        let (expect, _) = rest.split_once("\", \"").unwrap();
        let bytes = js_bytes(bytes);
        assert_eq!(decode_all_ways(Encoding::Iso2022Jp, &bytes), js_string(expect), "{line}");
        count += 1;
    }
    assert!(count >= 30);
    common::note(&format!("wpt iso-2022-jp-decoder: {count}/{count}"));
}

#[test]
fn wpt_utf16_surrogates() {
    let Some(src) = common::text("wpt/textdecoder-utf16-surrogates.any.js") else { return };
    let mut count = 0;
    let mut input = Vec::new();
    for line in src.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("input: [") {
            input = js_bytes(rest.trim_end_matches("],"));
        } else if let Some(rest) = line.strip_prefix("expected: '") {
            let expect = js_string(rest.trim_end_matches("',"));
            assert_eq!(decode_all_ways(Encoding::Utf16Le, &input), expect, "{input:02X?}");
            // 同じ並びをビッグエンディアンでも試す
            let swapped: Vec<u8> = input.chunks(2).flat_map(|p| [p[1], p[0]]).collect();
            assert_eq!(decode_all_ways(Encoding::Utf16Be, &swapped), expect, "{swapped:02X?}");
            count += 1;
        }
    }
    assert_eq!(count, 5);
    assert_eq!(decode(Encoding::Utf16Le, &[0x3D, 0xD8, 0x00, 0xDE, 0x41]), "\u{1F600}\u{FFFD}");
    assert_eq!(decode(Encoding::Utf16Be, &[0xD8, 0x3D, 0xDE]), "\u{FFFD}");
}

#[test]
fn wpt_utf8_errors() {
    // 誤った並びは U+FFFD になり、置き換え方は std の from_utf8_lossy（同じ仕様）と一致する
    let Some(src) = common::text("wpt/textdecoder-fatal.any.js") else { return };
    let mut count = 0;
    for line in src.lines().filter(|l| l.contains("encoding: 'utf-8', input: [")) {
        let bytes = js_bytes(line.split_once("input: [").unwrap().1.split_once(']').unwrap().0);
        let got = decode_all_ways(Encoding::Utf8, &bytes);
        assert!(got.contains('\u{FFFD}'), "{line}");
        assert_eq!(got, String::from_utf8_lossy(&bytes), "{line}");
        count += 1;
    }
    assert!(count >= 30);
    common::note(&format!("wpt textdecoder-fatal (utf-8): {count}/{count}"));
}

#[test]
fn utf8_matches_std() {
    let mut rng = Rng(42);
    for round in 0..3000 {
        // 正しい文字と壊れたバイトを混ぜる
        let mut data = Vec::new();
        for _ in 0..rng.below(40) {
            match rng.below(6) {
                0 => data.push(rng.next() as u8),
                1 => data.extend_from_slice("日本語".as_bytes()),
                2 => data.extend_from_slice("\u{1F600}".as_bytes()),
                3 => data.extend_from_slice(&"é\u{1F600}本".as_bytes()[..rng.below(9)]),
                4 => data.push(0x80 | rng.next() as u8),
                _ => data.extend_from_slice(b"ascii"),
            }
        }
        assert_eq!(
            decode_all_ways(Encoding::Utf8, &data),
            String::from_utf8_lossy(&data),
            "round {round}: {data:02X?}"
        );
    }
}

#[test]
fn random_bytes_split_anywhere() {
    let mut rng = Rng(1);
    for encoding in ALL {
        for _ in 0..300 {
            let len = rng.below(200);
            let mut data = rng.bytes(len);
            // ISO-2022-JP は ESC の並びが出やすいようにする
            if encoding == Encoding::Iso2022Jp {
                for b in &mut data {
                    *b = match *b % 8 {
                        0 => 0x1B,
                        1 => b'$',
                        2 => b'(',
                        3 => b'B',
                        4 => b'J',
                        5 => b'I',
                        6 => b'@',
                        _ => *b,
                    };
                }
            }
            let whole = decode_all_ways(encoding, &data);
            // 2 つに分ける位置をすべて試す
            for cut in 0..=data.len() {
                assert_eq!(
                    decode_chunks(encoding, &[&data[..cut], &data[cut..]]),
                    whole,
                    "{encoding:?} cut at {cut}: {data:02X?}"
                );
            }
        }
    }
}

#[test]
fn html5lib_prescan() {
    let mut total = 0;
    let mut failed = Vec::new();
    for file in ["tests1.dat", "tests2.dat", "test-yahoo-jp.dat"] {
        let Some(src) = common::data(&format!("prescan/{file}")) else { return };
        let src = String::from_utf8_lossy(&src).into_owned();
        for (i, case) in src.split("#data\n").skip(1).enumerate() {
            let (data, expect) = case.split_once("\n#encoding\n").unwrap();
            let expect = expect.trim();
            // テストデータは 1024 バイトより先の <meta> も見る前提なので、全体を走査する
            let got = match bom(data.as_bytes()).map(|(encoding, _)| Ok(encoding)).or_else(|| prescan(data.as_bytes()))
            {
                Some(Ok(encoding)) => encoding.name(),
                Some(Err(name)) => name,
                None => "windows-1252",
            };
            total += 1;
            if label_name(expect.as_bytes()) != Some(got) {
                failed.push(format!("{file} #{i}: expected {expect}, got {got}: {data:?}"));
            }
        }
    }
    common::note(&format!("html5lib encoding: {}/{total}", total - failed.len()));
    for f in &failed {
        common::note(f);
    }
    assert!(failed.is_empty());
}

#[test]
fn prescan_cases() {
    let ok = |s: &str| prescan(s.as_bytes());
    assert_eq!(ok("<meta charset=shift_jis>"), Some(Ok(Encoding::ShiftJis)));
    assert_eq!(ok("<!-- <meta charset=euc-jp> --><META CHARSET='EUC-JP'>"), Some(Ok(Encoding::EucJp)));
    assert_eq!(
        ok("<meta http-equiv=Content-Type content='text/html; charset=iso-2022-jp'>"),
        Some(Ok(Encoding::Iso2022Jp))
    );
    assert_eq!(ok("<meta content='text/html; charset=utf-8'>"), None);
    assert_eq!(ok("<meta charset=utf-16>"), Some(Ok(Encoding::Utf8)));
    assert_eq!(ok("<meta charset=x-user-defined>"), Some(Ok(Encoding::Windows1252)));
    assert_eq!(ok("<meta charset=euc-kr>"), Some(Ok(Encoding::EucKr)));
    assert_eq!(ok("<meta charset=iso-2022-kr>"), Some(Err("replacement")));
    assert_eq!(ok("<meta charset=nope><meta charset=utf-8>"), Some(Ok(Encoding::Utf8)));
    assert_eq!(ok("<p title='<meta charset=euc-jp>'><meta charset=utf-8>"), Some(Ok(Encoding::Utf8)));
    assert_eq!(ok("<?xml version='1.0' encoding='Shift_JIS'?><html>"), Some(Ok(Encoding::ShiftJis)));
    assert_eq!(ok("<meta charset=utf-8"), None);
    assert_eq!(prescan(&[0x3C, 0, 0x3F, 0, 0x78, 0]), Some(Ok(Encoding::Utf16Le)));
    // どこで切れていても止まる
    let src = b"<!DOCTYPE html><html><!-- c --><head><meta name=a content=b><meta http-equiv='content-type' content=\"text/html; charset = 'euc-jp'\">";
    for len in 0..src.len() {
        assert_eq!(prescan(&src[..len]), None, "{len}");
    }
    assert_eq!(prescan(src), Some(Ok(Encoding::EucJp)));
    let mut rng = Rng(9);
    for _ in 0..2000 {
        let len = rng.below(300);
        let noise: Vec<u8> = (0..len).map(|_| b"<>!-/=\"' metacharsetcontentutf-8?x"[rng.below(34)]).collect();
        prescan(&noise);
    }
}

fn text_decode(label: Option<&str>, html: bool, chunks: &[&[u8]]) -> (String, TextDecoder) {
    let mut out = String::new();
    let mut decoder = TextDecoder::new(label.map(str::as_bytes), html);
    for chunk in chunks {
        decoder.feed(chunk, &mut |s| out.push_str(s));
    }
    decoder.finish(&mut |s| out.push_str(s));
    (out, decoder)
}

#[test]
fn text_decoder() {
    assert_eq!(bom(&[0xEF, 0xBB, 0xBF, 0x41]), Some((Encoding::Utf8, 3)));
    // BOM は charset の指定より強く、出力には残らない
    let (out, d) = text_decode(Some("shift_jis"), true, &[b"\xEF\xBB\xBF\xE3\x81\x82"]);
    assert_eq!((out.as_str(), d.encoding(), d.source()), ("あ", Some(Encoding::Utf8), Source::Bom));
    let (out, d) = text_decode(None, false, &[b"\xFF\xFE\x42\x30"]);
    assert_eq!((out.as_str(), d.encoding()), ("あ", Some(Encoding::Utf16Le)));
    let (out, d) = text_decode(None, false, &[b"\xFE\xFF\x30\x42"]);
    assert_eq!((out.as_str(), d.encoding()), ("あ", Some(Encoding::Utf16Be)));
    // charset の指定
    let (out, d) = text_decode(Some("Shift_JIS"), true, &[b"<meta charset=euc-jp>\x82\xA0"]);
    assert_eq!((out.as_str(), d.source()), ("<meta charset=euc-jp>あ", Source::Label));
    // <meta>
    let (out, d) = text_decode(None, true, &[b"<meta charset=euc-jp>\xA4\xA2"]);
    assert_eq!((out.as_str(), d.source()), ("<meta charset=euc-jp>あ", Source::Meta));
    // HTML でなければ <meta> は見ない。UTF-8 として読めれば UTF-8
    let (out, d) = text_decode(None, false, &["/* <meta charset=euc-jp> */ あ".as_bytes()]);
    assert_eq!((out.as_str(), d.source()), ("/* <meta charset=euc-jp> */ あ", Source::Detected));
    // 手がかりがなければ windows-1252
    let (out, d) = text_decode(None, true, &[b"caf\xE9 \x93x\x94"]);
    assert_eq!((out.as_str(), d.source()), ("café \u{201C}x\u{201D}", Source::Fallback));
    // 未対応の文字コード
    let (out, d) = text_decode(Some("hz-gb-2312"), true, &[b"abc"]);
    assert_eq!((out.as_str(), d.unsupported(), d.encoding()), ("abc", Some("replacement"), Some(Encoding::Windows1252)));
    let (_, d) = text_decode(None, true, &[b"<meta charset=iso-2022-kr>"]);
    assert_eq!(d.unsupported(), Some("replacement"));
    // 空
    let (out, d) = text_decode(None, true, &[]);
    assert_eq!((out.as_str(), d.encoding()), ("", Some(Encoding::Windows1252)));

    // 区切り方によらない
    let mut page = b"<!DOCTYPE html><meta charset=Shift_JIS><title>".to_vec();
    for _ in 0..300 {
        page.extend_from_slice(b"\x93\xFA\x96\x7B\x8C\xEA abc ");
    }
    let (whole, _) = text_decode(None, true, &[&page]);
    assert!(whole.contains("日本語 abc 日本語"));
    let single: Vec<&[u8]> = page.chunks(1).collect();
    assert_eq!(text_decode(None, true, &single).0, whole);
    let mut rng = Rng(3);
    for max in [2, 10, 700, 2000] {
        assert_eq!(text_decode(None, true, &random_chunks(&page, &mut rng, max)).0, whole);
    }
}

#[test]
fn korean_and_chinese() {
    let d = |e: Encoding, b: &[u8]| {
        let mut dec = Decoder::new(e);
        let mut s = String::new();
        dec.feed(b, &mut |t| s.push_str(t));
        dec.finish(&mut |t| s.push_str(t));
        s
    };
    assert_eq!(d(Encoding::EucKr, b"a\xC7\xD1"), "a한");
    assert_eq!(d(Encoding::Big5, b"\xA4\xA4\x88\x62"), "中Ê\u{304}");
    assert_eq!(d(Encoding::Gbk, b"\xD6\xD0\x80"), "中€");
    assert_eq!(d(Encoding::Gb18030, b"\x81\x30\x81\x30\x81\x30\x81"), "\u{80}\u{FFFD}");
    assert_eq!(d(Encoding::XUserDefined, b"a\x80\xFF"), "a\u{F780}\u{F7FF}");
    assert_eq!(d(Encoding::for_label(b"latin2").unwrap(), b"\xA1"), "Ą");
}
