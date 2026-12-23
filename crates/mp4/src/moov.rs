//! moov の解析（初期化セグメントと通常の MP4 で共通）
use crate::reader::{Boxes, FourCc, Reader, find};
use crate::table::{SampleTable, StblBoxes};
use crate::{Error, Result};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Other,
}

/// 映像・音声の符号化の設定
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Codec {
    /// avc1 / avc3。`avcc` は avcC の中身（AVCDecoderConfigurationRecord）
    Avc {
        fourcc: FourCc,
        avcc: Vec<u8>,
    },
    /// mp4a。`asc` は AudioSpecificConfig
    Aac {
        /// ASC の audioObjectType（2=LC, 5=SBR, 29=PS）
        object_type: u8,
        asc: Vec<u8>,
        channels: u8,
        /// ASC の標本化周波数（コア）
        sample_rate: u32,
        /// SBR の出力周波数（なければ 0）
        ext_sample_rate: u32,
        sbr: bool,
        ps: bool,
    },
    /// alac。`config` は ALACSpecificConfig（24 バイト以上）
    Alac {
        config: Vec<u8>,
    },
    Other(FourCc),
}

impl Codec {
    /// avcC の (profile_idc, constraint_flags, level_idc)
    pub fn avc_profile(&self) -> Option<(u8, u8, u8)> {
        match self {
            Codec::Avc { avcc, .. } if avcc.len() >= 4 => Some((avcc[1], avcc[2], avcc[3])),
            _ => None,
        }
    }
}

/// 編集リスト 1 項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    /// movie の timescale 単位。0 は最後まで
    pub segment_duration: u64,
    /// media の timescale 単位。-1 は空の編集（提示の遅れ）
    pub media_time: i64,
}

/// mvex/trex の既定値
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trex {
    pub sample_description_index: u32,
    pub duration: u32,
    pub size: u32,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub id: u32,
    pub kind: TrackKind,
    pub timescale: u32,
    pub duration: u64,
    pub codec: Codec,
    /// 画素寸法（映像）
    pub width: u32,
    pub height: u32,
    pub edits: Vec<Edit>,
    pub trex: Trex,
    /// 通常の MP4 の標本表（断片化 MP4 では空）
    pub table: SampleTable,
}

impl Track {
    /// 最初の空でない編集が指す media 時間。提示時刻はこれを引いて使う（なければ 0）
    pub fn edit_media_time(&self) -> i64 {
        self.edits.iter().find(|e| e.media_time >= 0).map_or(0, |e| e.media_time)
    }
}

#[derive(Clone, Debug)]
pub struct Moov {
    pub timescale: u32,
    pub duration: u64,
    pub tracks: Vec<Track>,
    /// mvex を持つ（断片化 MP4）
    pub fragmented: bool,
}

pub fn parse_moov(payload: &[u8]) -> Result<Moov> {
    let mut m = Moov { timescale: 0, duration: 0, tracks: Vec::new(), fragmented: false };
    let mut trex: Vec<(u32, Trex)> = Vec::new();
    for b in Boxes::new(payload) {
        let (ty, p) = b?;
        match &ty {
            b"mvhd" => {
                let mut r = Reader::new(p);
                let (v, _) = r.full()?;
                if v == 1 {
                    r.skip(16)?;
                    m.timescale = r.u32()?;
                    m.duration = r.u64()?;
                } else {
                    r.skip(8)?;
                    m.timescale = r.u32()?;
                    m.duration = r.u32()? as u64;
                }
            }
            b"trak" => {
                if m.tracks.len() >= 64 {
                    return Err(Error::TooLarge);
                }
                m.tracks.push(parse_trak(p)?);
            }
            b"mvex" => {
                m.fragmented = true;
                for c in Boxes::new(p) {
                    let (t, cp) = c?;
                    if &t == b"trex" {
                        let mut r = Reader::new(cp);
                        r.full()?;
                        let id = r.u32()?;
                        let x = Trex {
                            sample_description_index: r.u32()?,
                            duration: r.u32()?,
                            size: r.u32()?,
                            flags: r.u32()?,
                        };
                        trex.push((id, x));
                    }
                }
            }
            _ => {}
        }
    }
    for t in &mut m.tracks {
        if let Some((_, x)) = trex.iter().find(|(id, _)| *id == t.id) {
            t.trex = *x;
        }
    }
    Ok(m)
}

fn parse_trak(p: &[u8]) -> Result<Track> {
    let mut t = Track {
        id: 0,
        kind: TrackKind::Other,
        timescale: 0,
        duration: 0,
        codec: Codec::Other([0; 4]),
        width: 0,
        height: 0,
        edits: Vec::new(),
        trex: Trex::default(),
        table: SampleTable::default(),
    };
    for b in Boxes::new(p) {
        let (ty, c) = b?;
        match &ty {
            b"tkhd" => {
                let mut r = Reader::new(c);
                let (v, _) = r.full()?;
                if v == 1 {
                    r.skip(16)?;
                    t.id = r.u32()?;
                    r.skip(4 + 8)?;
                } else {
                    r.skip(8)?;
                    t.id = r.u32()?;
                    r.skip(4 + 4)?;
                }
                // 表示寸法（16.16）。stsd に寸法がなければこれを使う
                r.skip(8 + 2 + 2 + 2 + 2 + 36)?;
                let w = r.u32()? >> 16;
                let h = r.u32()? >> 16;
                if t.width == 0 {
                    t.width = w;
                    t.height = h;
                }
            }
            b"edts" => {
                if let Some(e) = find(c, b"elst")? {
                    let mut r = Reader::new(e);
                    let (v, _) = r.full()?;
                    let n = r.u32()? as usize;
                    let per = if v == 1 { 20 } else { 12 };
                    if n.checked_mul(per).is_none_or(|x| x > r.left()) {
                        return Err(Error::Malformed("elst"));
                    }
                    for _ in 0..n {
                        let (d, mt) =
                            if v == 1 { (r.u64()?, r.u64()? as i64) } else { (r.u32()? as u64, r.i32()? as i64) };
                        r.skip(4)?;
                        t.edits.push(Edit { segment_duration: d, media_time: mt });
                    }
                }
            }
            b"mdia" => parse_mdia(c, &mut t)?,
            _ => {}
        }
    }
    Ok(t)
}

fn parse_mdia(p: &[u8], t: &mut Track) -> Result<()> {
    for b in Boxes::new(p) {
        let (ty, c) = b?;
        match &ty {
            b"mdhd" => {
                let mut r = Reader::new(c);
                let (v, _) = r.full()?;
                if v == 1 {
                    r.skip(16)?;
                    t.timescale = r.u32()?;
                    t.duration = r.u64()?;
                } else {
                    r.skip(8)?;
                    t.timescale = r.u32()?;
                    t.duration = r.u32()? as u64;
                }
            }
            b"hdlr" => {
                let mut r = Reader::new(c);
                r.full()?;
                r.skip(4)?;
                t.kind = match r.bytes(4)? {
                    b"vide" => TrackKind::Video,
                    b"soun" => TrackKind::Audio,
                    _ => TrackKind::Other,
                };
            }
            b"minf" => {
                if let Some(stbl) = find(c, b"stbl")? {
                    parse_stbl(stbl, t)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_stbl(p: &[u8], t: &mut Track) -> Result<()> {
    let mut sb = StblBoxes::default();
    for b in Boxes::new(p) {
        let (ty, c) = b?;
        match &ty {
            b"stsd" => parse_stsd(c, t)?,
            b"stts" => sb.stts = Some(c),
            b"ctts" => sb.ctts = Some(c),
            b"stsc" => sb.stsc = Some(c),
            b"stsz" => sb.stsz = Some(c),
            b"stco" => sb.stco = Some(c),
            b"co64" => sb.co64 = Some(c),
            b"stss" => sb.stss = Some(c),
            _ => {}
        }
    }
    t.table = SampleTable::build(&sb)?;
    Ok(())
}

fn parse_stsd(p: &[u8], t: &mut Track) -> Result<()> {
    let mut r = Reader::new(p);
    r.full()?;
    let n = r.u32()?;
    if n == 0 {
        return Ok(());
    }
    // 最初の項目だけ使う
    let Some(e) = Boxes::new(&p[8..]).next() else { return Ok(()) };
    let (fourcc, ep) = e?;
    match t.kind {
        TrackKind::Video => {
            if ep.len() < 78 {
                return Err(Error::Malformed("visual entry"));
            }
            t.width = u16::from_be_bytes([ep[24], ep[25]]) as u32;
            t.height = u16::from_be_bytes([ep[26], ep[27]]) as u32;
            t.codec = match &fourcc {
                b"avc1" | b"avc3" => {
                    let avcc = find(&ep[78..], b"avcC")?.ok_or(Error::Malformed("no avcC"))?;
                    if avcc.len() < 7 {
                        return Err(Error::Malformed("avcC"));
                    }
                    Codec::Avc { fourcc, avcc: avcc.to_vec() }
                }
                _ => Codec::Other(fourcc),
            };
        }
        TrackKind::Audio => {
            if ep.len() < 28 {
                return Err(Error::Malformed("audio entry"));
            }
            let ver = u16::from_be_bytes([ep[8], ep[9]]);
            let ch = u16::from_be_bytes([ep[16], ep[17]]);
            let rate = u16::from_be_bytes([ep[24], ep[25]]) as u32;
            let skip = match ver {
                1 => 44,
                2 => 64,
                _ => 28,
            };
            t.codec = match &fourcc {
                b"mp4a" if ep.len() >= skip => parse_mp4a(&ep[skip..], ch as u8, rate)?,
                b"alac" if ep.len() >= skip => parse_alac(&ep[skip..])?.unwrap_or(Codec::Other(fourcc)),
                _ => Codec::Other(fourcc),
            };
        }
        TrackKind::Other => t.codec = Codec::Other(fourcc),
    }
    Ok(())
}

fn parse_alac(children: &[u8]) -> Result<Option<Codec>> {
    let mut alac = find(children, b"alac")?;
    if alac.is_none()
        && let Some(w) = find(children, b"wave")?
    {
        alac = find(w, b"alac")?;
    }
    // 先頭 4 バイトは版とフラグ
    let config = alac.and_then(|b| b.get(4..)).filter(|c| c.len() >= 24);
    Ok(config.map(|config| Codec::Alac { config: config.to_vec() }))
}

fn parse_mp4a(children: &[u8], entry_ch: u8, entry_rate: u32) -> Result<Codec> {
    let mut esds = find(children, b"esds")?;
    if esds.is_none()
        && let Some(w) = find(children, b"wave")?
    {
        esds = find(w, b"esds")?;
    }
    let esds = esds.ok_or(Error::Malformed("no esds"))?;
    let asc = parse_esds(esds)?;
    let mut c = parse_asc(&asc);
    let channels = if c.channels != 0 { c.channels } else { entry_ch };
    let sample_rate = if c.rate != 0 { c.rate } else { entry_rate };
    Ok(Codec::Aac {
        object_type: c.aot,
        asc,
        channels,
        sample_rate,
        ext_sample_rate: core::mem::take(&mut c.ext_rate),
        sbr: c.sbr,
        ps: c.ps,
    })
}

/// 記述子の長さ（1〜4 バイト）
fn desc_len(r: &mut Reader) -> Result<usize> {
    let mut n = 0usize;
    for _ in 0..4 {
        let b = r.u8()?;
        n = (n << 7) | (b & 0x7f) as usize;
        if b & 0x80 == 0 {
            break;
        }
    }
    Ok(n)
}

fn parse_esds(p: &[u8]) -> Result<Vec<u8>> {
    let mut r = Reader::new(p);
    r.full()?;
    // ES_Descriptor (0x03)
    if r.u8()? != 0x03 {
        return Err(Error::Malformed("esds tag"));
    }
    desc_len(&mut r)?;
    r.skip(2)?;
    let fl = r.u8()?;
    if fl & 0x80 != 0 {
        r.skip(2)?;
    }
    if fl & 0x40 != 0 {
        let n = r.u8()? as usize;
        r.skip(n)?;
    }
    if fl & 0x20 != 0 {
        r.skip(2)?;
    }
    // DecoderConfigDescriptor (0x04)
    if r.u8()? != 0x04 {
        return Err(Error::Malformed("esds dcd"));
    }
    desc_len(&mut r)?;
    r.skip(13)?;
    // DecoderSpecificInfo (0x05)
    if r.u8()? != 0x05 {
        return Err(Error::Malformed("esds dsi"));
    }
    let n = desc_len(&mut r)?;
    Ok(r.bytes(n)?.to_vec())
}

#[derive(Default)]
struct Asc {
    aot: u8,
    rate: u32,
    channels: u8,
    ext_rate: u32,
    sbr: bool,
    ps: bool,
}

const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
const CHANNELS: [u8; 8] = [0, 1, 2, 3, 4, 5, 6, 8];

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: usize) -> u32 {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = self.d.get(self.pos / 8).copied().unwrap_or(0);
            v = (v << 1) | ((byte >> (7 - self.pos % 8)) & 1) as u32;
            self.pos += 1;
        }
        v
    }
    fn aot(&mut self) -> u8 {
        let a = self.get(5);
        if a == 31 { (32 + self.get(6)).min(255) as u8 } else { a as u8 }
    }
    fn rate(&mut self) -> u32 {
        let i = self.get(4);
        if i == 15 { self.get(24) } else { RATES.get(i as usize).copied().unwrap_or(0) }
    }
}

/// AudioSpecificConfig を読む（読めない部分は 0 のまま）
fn parse_asc(asc: &[u8]) -> Asc {
    let mut b = Bits { d: asc, pos: 0 };
    let mut c = Asc { aot: b.aot(), ..Asc::default() };
    c.rate = b.rate();
    c.channels = CHANNELS[b.get(4) as usize & 7];
    if c.aot == 5 || c.aot == 29 {
        c.sbr = true;
        c.ps = c.aot == 29;
        c.ext_rate = b.rate();
        c.aot = b.aot();
    } else if asc.len() * 8 >= b.pos + 16 + 3 {
        // 後ろに付く暗黙の SBR 表明（0x2b7）
        // GASpecificConfig（LC）は 3 ビット
        if matches!(c.aot, 1..=4) {
            b.pos += 3;
            if b.get(11) == 0x2b7 && b.aot() == 5 {
                c.sbr = b.get(1) == 1;
                if c.sbr {
                    c.ext_rate = b.rate();
                    // さらに後ろの PS の表明（0x548）
                    if asc.len() * 8 >= b.pos + 12 && b.get(11) == 0x548 {
                        c.ps = b.get(1) == 1;
                    }
                }
            }
        }
    }
    c
}
