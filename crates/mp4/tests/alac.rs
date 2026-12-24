//! ALAC の設定の読み取り
use mp4::{Codec, Error, Mp4File};

fn boxed(kind: &[u8], body: &[&[u8]]) -> Vec<u8> {
    let body = body.concat();
    [&(body.len() as u32 + 8).to_be_bytes(), kind, &body].concat()
}

/// 音声の項目の中身だけを変えた MP4 の、符号化の設定
fn codec(children: &[u8]) -> Result<Codec, Error> {
    let entry = boxed(b"alac", &[&[0; 28], children]);
    let stsd = boxed(b"stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1], &entry]);
    let hdlr = boxed(b"hdlr", &[&[0; 8], b"soun", &[0; 13]]);
    let mdia = boxed(b"mdia", &[&hdlr, &boxed(b"minf", &[&boxed(b"stbl", &[&stsd])])]);
    let file = [boxed(b"ftyp", &[b"M4A \0\0\0\0"]), boxed(b"moov", &[&boxed(b"trak", &[&mdia])])].concat();
    Mp4File::open(&file).map(|file| file.tracks()[0].codec.clone())
}

#[test]
fn alac_config() {
    let config: Vec<u8> = (1..=24).collect();
    let alac = boxed(b"alac", &[&[0; 4], &config]);
    assert_eq!(codec(&alac), Ok(Codec::Alac { config: config.clone() }));
    // QuickTime では wave の中にある
    assert_eq!(codec(&boxed(b"wave", &[&alac])), Ok(Codec::Alac { config }));
    // 設定がなくても、ほかのトラックは読めるようにする
    assert_eq!(codec(&boxed(b"alac", &[&[0; 20]])), Ok(Codec::Other(*b"alac")));
    assert_eq!(codec(&[]), Ok(Codec::Other(*b"alac")));
}
