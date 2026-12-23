// テスト補助: テストデータの場所、通常の MP4 → fMP4、プレーヤーを模擬の時計と音声機器で回す
#![allow(dead_code)]
use media::*;
use mp4::{Codec, Mp4File, TrackKind};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

pub fn crate_data(krate: &str, name: &str) -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(krate).join("testdata").join(name);
    std::fs::read(p).ok()
}

/// テストデータがなければ None（呼び出し側で飛ばす）
pub fn need(krate: &str, name: &str) -> Option<Vec<u8>> {
    let d = crate_data(krate, name);
    if d.is_none() {
        eprintln!("{krate}/{name} がないのでスキップ（crates/{krate}/tools/gen_testdata.sh で作る）");
    }
    d
}

pub struct Lcg(pub u64);
impl Lcg {
    pub fn next(&mut self, m: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % m.max(1)
    }
}

fn bx(ty: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(ty);
    v.extend_from_slice(payload);
    v
}
fn full(ty: &[u8; 4], ver: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut p = vec![ver, (flags >> 16) as u8, (flags >> 8) as u8, flags as u8];
    p.extend_from_slice(body);
    bx(ty, &p)
}
fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

pub struct MuxSample {
    pub dts: i64,
    pub pts: i64,
    pub dur: u32,
    pub key: bool,
    pub data: Vec<u8>,
}

pub struct MuxTrack {
    pub id: u32,
    pub video: bool,
    pub timescale: u32,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub edit: Option<i64>,
    pub samples: Vec<MuxSample>,
}

/// 通常の MP4 からトラックを読み出す
pub fn read_tracks(data: &[u8], video: bool, audio: bool) -> Vec<MuxTrack> {
    let f = Mp4File::open(data).unwrap();
    let mut out = vec![];
    for (ti, t) in f.tracks().iter().enumerate() {
        let is_v = t.kind == TrackKind::Video;
        if !(is_v && video || t.kind == TrackKind::Audio && audio) {
            continue;
        }
        let mut samples = vec![];
        let mut buf = vec![];
        for i in 0..t.table.len() {
            let info = t.table.info(i).unwrap();
            f.read_sample(data, ti, i, &mut buf).unwrap();
            samples.push(MuxSample {
                dts: info.dts,
                pts: info.pts,
                dur: info.duration,
                key: info.keyframe,
                data: buf.clone(),
            });
        }
        out.push(MuxTrack {
            id: out.len() as u32 + 1,
            video: is_v,
            timescale: t.timescale,
            codec: t.codec.clone(),
            width: t.width,
            height: t.height,
            edit: t.edits.iter().find(|e| e.media_time >= 0).map(|e| e.media_time),
            samples,
        });
    }
    out
}

fn trak(t: &MuxTrack) -> Vec<u8> {
    let mut tkhd = vec![0u8; 80];
    tkhd[8..12].copy_from_slice(&be32(t.id));
    tkhd[72..76].copy_from_slice(&be32(t.width << 16));
    tkhd[76..80].copy_from_slice(&be32(t.height << 16));
    let mut mdhd = vec![0u8; 20];
    mdhd[8..12].copy_from_slice(&be32(t.timescale));
    let mut hdlr = vec![0u8; 21];
    hdlr[4..8].copy_from_slice(if t.video { b"vide" } else { b"soun" });
    let entry = match &t.codec {
        Codec::Avc { avcc, .. } => {
            let mut e = vec![0u8; 78];
            e[7] = 1;
            e[24..26].copy_from_slice(&(t.width as u16).to_be_bytes());
            e[26..28].copy_from_slice(&(t.height as u16).to_be_bytes());
            e.extend(bx(b"avcC", avcc));
            bx(b"avc1", &e)
        }
        Codec::Aac { asc, channels, sample_rate, .. } => {
            let mut e = vec![0u8; 28];
            e[7] = 1;
            e[17] = *channels;
            e[19] = 16;
            e[24..26].copy_from_slice(&((*sample_rate).min(65535) as u16).to_be_bytes());
            let mut dsi = vec![0x05, asc.len() as u8];
            dsi.extend_from_slice(asc);
            let mut dcd = vec![0x04, (13 + dsi.len()) as u8, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            dcd.extend(dsi);
            let mut es = vec![0x03, (3 + dcd.len() + 3) as u8, 0, 1, 0];
            es.extend(dcd);
            es.extend([0x06, 0x01, 0x02]);
            e.extend(full(b"esds", 0, 0, &es));
            bx(b"mp4a", &e)
        }
        Codec::Alac { .. } | Codec::Other(_) => panic!(),
    };
    let mut stsd = be32(1).to_vec();
    stsd.extend(entry);
    let mut stbl = full(b"stsd", 0, 0, &stsd);
    stbl.extend(full(b"stts", 0, 0, &be32(0)));
    stbl.extend(full(b"stsc", 0, 0, &be32(0)));
    stbl.extend(full(b"stsz", 0, 0, &[0; 8]));
    stbl.extend(full(b"stco", 0, 0, &be32(0)));
    let minf = bx(b"stbl", &stbl);
    let mut mdia = full(b"mdhd", 0, 0, &mdhd);
    mdia.extend(full(b"hdlr", 0, 0, &hdlr));
    mdia.extend(bx(b"minf", &minf));
    let mut tr = full(b"tkhd", 0, 3, &tkhd);
    if let Some(m) = t.edit {
        let mut el = be32(1).to_vec();
        el.extend(be32(0));
        el.extend((m as i32).to_be_bytes());
        el.extend(be32(0x10000));
        tr.extend(bx(b"edts", &full(b"elst", 0, 0, &el)));
    }
    tr.extend(bx(b"mdia", &mdia));
    bx(b"trak", &tr)
}

/// 初期化セグメント
pub fn init_segment(tracks: &[MuxTrack]) -> Vec<u8> {
    let mut mvhd = vec![0u8; 96];
    mvhd[8..12].copy_from_slice(&be32(1000));
    mvhd[16..20].copy_from_slice(&be32(0x10000));
    mvhd[92..96].copy_from_slice(&be32(tracks.len() as u32 + 1));
    let mut moov = full(b"mvhd", 0, 0, &mvhd);
    let mut mvex = vec![];
    for t in tracks {
        moov.extend(trak(t));
        let mut x = be32(t.id).to_vec();
        x.extend(be32(1));
        x.extend([0; 12]);
        mvex.extend(full(b"trex", 0, 0, &x));
    }
    moov.extend(bx(b"mvex", &mvex));
    let mut out = bx(b"ftyp", b"iso6\0\0\0\0iso6mp41");
    out.extend(bx(b"moov", &moov));
    out
}

/// メディアセグメント 1 つ（各トラックの標本の範囲）
pub fn media_segment(tracks: &[MuxTrack], ranges: &[(usize, usize)], seq: u32) -> Vec<u8> {
    let build = |offs: &[i32]| -> Vec<u8> {
        let mut moof = full(b"mfhd", 0, 0, &be32(seq));
        for (k, t) in tracks.iter().enumerate() {
            let (a, b) = ranges[k];
            if a >= b {
                continue;
            }
            let ss = &t.samples[a..b];
            let mut traf = full(b"tfhd", 0, 0x20000, &be32(t.id));
            traf.extend(full(b"tfdt", 1, 0, &(ss[0].dts as u64).to_be_bytes()));
            let mut tr = be32(ss.len() as u32).to_vec();
            tr.extend(offs[k].to_be_bytes());
            for s in ss {
                tr.extend(be32(s.dur));
                tr.extend(be32(s.data.len() as u32));
                tr.extend(be32(if s.key { 0x0200_0000 } else { 0x0101_0000 }));
                tr.extend(((s.pts - s.dts) as i32).to_be_bytes());
            }
            traf.extend(full(b"trun", 1, 0xf01, &tr));
            moof.extend(bx(b"traf", &traf));
        }
        bx(b"moof", &moof)
    };
    let size = build(&vec![0; tracks.len()]).len();
    let mut offs = vec![];
    let mut pos = size + 8;
    let mut mdat = vec![];
    for (k, t) in tracks.iter().enumerate() {
        offs.push(pos as i32);
        let (a, b) = ranges[k];
        for s in &t.samples[a..b] {
            mdat.extend_from_slice(&s.data);
            pos += s.data.len();
        }
    }
    let mut out = build(&offs);
    out.extend(bx(b"mdat", &mdat));
    out
}

pub type Muxed = (Vec<MuxTrack>, Vec<u8>, Vec<Vec<u8>>);

/// 通常の MP4 を fMP4（トラック, 初期化, セグメント）にする。テストデータがなければ None
pub fn mux(krate: &str, name: &str, video: bool, audio: bool) -> Option<Muxed> {
    let d = need(krate, name)?;
    let t = read_tracks(&d, video, audio);
    let init = init_segment(&t);
    let segs = segments(&t);
    Some((t, init, segs))
}

/// 映像のキーフレーム（なければ約 1 秒）ごとに切ったセグメントの列
pub fn segments(tracks: &[MuxTrack]) -> Vec<Vec<u8>> {
    let secs = |t: &MuxTrack, i: usize| t.samples[i].dts as f64 / t.timescale as f64;
    let mut bounds: Vec<f64> = vec![];
    if let Some(v) = tracks.iter().find(|t| t.video) {
        for i in 0..v.samples.len() {
            if v.samples[i].key {
                bounds.push(secs(v, i));
            }
        }
    } else {
        let a = &tracks[0];
        let end = secs(a, a.samples.len() - 1);
        let mut t = 0.0;
        while t <= end {
            bounds.push(t);
            t += 1.0;
        }
    }
    bounds[0] = f64::NEG_INFINITY;
    bounds.push(f64::INFINITY);
    let mut out = vec![];
    for w in 0..bounds.len() - 1 {
        let ranges: Vec<(usize, usize)> = tracks
            .iter()
            .map(|t| {
                let a = (0..t.samples.len()).find(|&i| secs(t, i) >= bounds[w]).unwrap_or(t.samples.len());
                let b = (0..t.samples.len()).find(|&i| secs(t, i) >= bounds[w + 1]).unwrap_or(t.samples.len());
                (a, b)
            })
            .collect();
        if ranges.iter().all(|(a, b)| a >= b) {
            continue;
        }
        out.push(media_segment(tracks, &ranges, w as u32 + 1));
    }
    out
}

/// h264 を直接呼んで、標本を表示順のフレームにする
pub fn decode_video(avcc: &[u8], samples: &[MuxSample]) -> Vec<h264::Frame> {
    let mut d = h264::Decoder::from_avcc(avcc).unwrap();
    let mut out = vec![];
    for s in samples {
        let _ = d.decode_sample(&s.data, s.pts);
        while let Some(f) = d.next_frame() {
            out.push(f);
        }
    }
    d.flush();
    while let Some(f) = d.next_frame() {
        out.push(f);
    }
    out
}

/// aac を直接呼んで PCM にする（インターリーブ、元のチャンネル数）
pub fn decode_audio(asc: &[u8], samples: &[MuxSample]) -> (Vec<i16>, usize, u32) {
    let mut d = aac::Decoder::new(asc).unwrap();
    let mut pcm = vec![];
    for s in samples {
        d.decode(&s.data, &mut pcm).unwrap();
    }
    (pcm, d.channels(), d.sample_rate())
}

pub fn to_stereo(pcm: &[i16], ch: usize) -> Vec<i16> {
    if ch == 2 {
        return pcm.to_vec();
    }
    pcm.chunks(ch).flat_map(|s| [s[0], s[0]]).collect()
}

/// 16 ビット PCM の WAV（チャンネル数, 周波数, 標本）
pub fn read_wav(d: &[u8]) -> (usize, u32, Vec<i16>) {
    let mut p = 12;
    let (mut ch, mut rate) = (0, 0);
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let n = u32::from_le_bytes(d[p + 4..p + 8].try_into().unwrap()) as usize;
        let body = &d[p + 8..(p + 8 + n).min(d.len())];
        if id == b"fmt " {
            ch = u16::from_le_bytes([body[2], body[3]]) as usize;
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
        } else if id == b"data" {
            return (ch, rate, body.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect());
        }
        p += 8 + n + (n & 1);
    }
    panic!("no data chunk")
}

/// ours の中で reference（ステレオ）が始まる位置を探す（左チャンネルの差の和が最小）
pub fn find_lag(ours: &[i16], reference: &[i16], max_lag: usize) -> usize {
    let n_ref = reference.len() / 2;
    let start =
        (0..n_ref).find(|&i| reference[i * 2].unsigned_abs() > 1000).unwrap_or(0).min(n_ref.saturating_sub(3000));
    let win = 2048.min(n_ref - start);
    let mut best = (u64::MAX, 0);
    for lag in 0..=max_lag {
        if (start + lag + win) * 2 > ours.len() {
            break;
        }
        let mut e = 0u64;
        for i in start..start + win {
            e += (ours[(i + lag) * 2] as i64 - reference[i * 2] as i64).unsigned_abs();
            if e >= best.0 {
                break;
            }
        }
        if e < best.0 {
            best = (e, lag);
        }
    }
    best.1
}

/// ours の lag 以降と reference の (一致した数, 最大誤差, SNR dB)
pub fn compare_at(ours: &[i16], reference: &[i16], lag: usize) -> (usize, i32, f64) {
    let n = (reference.len()).min(ours.len().saturating_sub(lag * 2));
    let (mut max, mut sig, mut noise) = (0, 0f64, 0f64);
    for i in 0..n {
        let d = (ours[lag * 2 + i] as i32 - reference[i] as i32).abs();
        max = max.max(d);
        sig += (reference[i] as f64).powi(2);
        noise += (d as f64).powi(2);
    }
    (n / 2, max, if noise == 0.0 { f64::INFINITY } else { 10.0 * (sig / noise).log10() })
}

/// プレーヤーを模擬の時計と音声機器（48kHz で鳴らし続ける列）で回す
pub struct Sim {
    pub p: Player,
    pub ms: Rc<RefCell<MediaSource>>,
    pub now: u64,
    /// 出力の列に残っている標本数（ステレオ 1 組で 1）
    pub queued: usize,
    pub device: bool,
    pub frames: Vec<VideoFrame>,
    /// 出力した PCM（stop_audio のたびに区切る）
    pub pcm: Vec<Vec<i16>>,
    pub events: Vec<MediaEvent>,
    /// 鳴った（列から出ていった）標本の総数
    pub played: u64,
    /// 鳴らすものがなくて途切れた標本数
    pub underrun: u64,
    started: bool,
    /// 表示したフレームの (表示時の currentTime, フレームの時刻)
    pub shown_at: Vec<(f64, f64)>,
    pub keep_frames: bool,
}

impl Sim {
    pub fn new(cfg: PlayerConfig) -> Sim {
        let ms = Rc::new(RefCell::new(MediaSource::new()));
        let mut p = Player::new(cfg);
        p.attach(ms.clone());
        Sim {
            p,
            ms,
            now: 1000,
            queued: 0,
            device: true,
            frames: vec![],
            pcm: vec![vec![]],
            events: vec![],
            played: 0,
            underrun: 0,
            started: false,
            shown_at: vec![],
            keep_frames: true,
        }
    }

    pub fn add(&self, mime: &str) -> SourceBufferId {
        self.ms.borrow_mut().add_source_buffer(mime).unwrap()
    }

    pub fn append(&self, id: SourceBufferId, d: &[u8]) -> Result<(), Error> {
        self.ms.borrow_mut().append(id, d)
    }

    /// 乱数の大きさに区切って追加する
    pub fn append_chunked(&self, id: SourceBufferId, d: &[u8], rng: &mut Lcg, max: usize) {
        let mut p = 0;
        while p < d.len() {
            let n = (1 + rng.next(max)).min(d.len() - p);
            self.append(id, &d[p..p + n]).unwrap();
            p += n;
        }
    }

    pub fn tick(&mut self, dt: u64) {
        self.now += dt;
        if self.device && self.started {
            let c = (dt * 48) as usize;
            // 終わり際（最後の 0.2 秒）は数えない
            if c > self.queued && !self.p.ended() && self.p.current_time() < self.p.duration() - 0.2 {
                self.underrun += (c - self.queued) as u64;
            }
            self.played += c.min(self.queued) as u64;
            self.queued = self.queued.saturating_sub(c);
        }
        let t = self.p.tick(self.now, if self.device { Some(self.queued) } else { None });
        if t.stop_audio {
            self.queued = 0;
            self.pcm.push(vec![]);
            self.started = false;
        }
        if !t.pcm.is_empty() {
            self.started = true;
            self.queued += t.pcm.len() / 2;
            self.pcm.last_mut().unwrap().extend_from_slice(&t.pcm);
        }
        if let Some(f) = t.frame {
            self.shown_at.push((self.p.current_time(), f.time));
            if self.keep_frames {
                self.frames.push(f);
            }
        }
        self.events.extend(t.events);
    }

    /// 条件が満たされるまで回す（最大 `limit` ms）
    pub fn run_until(&mut self, dt: u64, limit: u64, mut f: impl FnMut(&Sim) -> bool) -> bool {
        let end = self.now + limit;
        while self.now < end {
            self.tick(dt);
            if f(self) {
                return true;
            }
        }
        false
    }

    pub fn has(&self, e: MediaEvent) -> bool {
        self.events.contains(&e)
    }
    pub fn count(&self, e: MediaEvent) -> usize {
        self.events.iter().filter(|x| **x == e).count()
    }
}

/// フレームが同じ画素か
pub fn same_frame(a: &VideoFrame, b: &h264::Frame) -> bool {
    a.width == b.width && a.height == b.height && a.y == b.y && a.u == b.u && a.v == b.v
}

/// 基準 YUV の i 番目と同じか
pub fn same_as_yuv(a: &VideoFrame, yuv: &[u8], i: usize) -> bool {
    let (w, h) = (a.width as usize, a.height as usize);
    let fs = w * h + 2 * (w / 2) * (h / 2);
    let Some(r) = yuv.get(i * fs..(i + 1) * fs) else { return false };
    let c = (w / 2) * (h / 2);
    a.y == r[..w * h] && a.u == r[w * h..w * h + c] && a.v == r[w * h + c..]
}

pub fn avcc_of(t: &MuxTrack) -> &[u8] {
    match &t.codec {
        Codec::Avc { avcc, .. } => avcc,
        _ => panic!(),
    }
}
pub fn asc_of(t: &MuxTrack) -> &[u8] {
    match &t.codec {
        Codec::Aac { asc, .. } => asc,
        _ => panic!(),
    }
}
