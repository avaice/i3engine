//! SourceBuffer。fMP4 を任意の位置で区切って受け、標本をトラックバッファに入れる（mode は segments）
use crate::avc::{is_disposable, parse_avcc};
use crate::mime::Limits;
use crate::time::{INF, TimeRanges, ticks_to_us};
use crate::track::{Codec, Config, Frame, TrackBuffer};
use alloc::rc::Rc;
use alloc::sync::Arc;
use mp4::{Demuxer, Event, Moov, Mp4File, Sample, TrackKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceBufferId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendMode {
    Segments,
    Sequence,
}

/// 追加の失敗の原因（どれも JS では append error として扱う）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// 箱の構造が壊れている
    Malformed,
    /// 対応していない符号化（初期化セグメント）
    Unsupported,
    /// 2 回目以降の初期化セグメントのトラック構成が違う
    TrackMismatch,
    /// 初期化セグメントの前にメディアセグメントが来た
    NoInit,
}

pub(crate) struct TrackState {
    id: u32,
    timescale: u32,
    /// 編集リストの開始（トラックの時間単位）
    shift: i64,
    pub cfg: Rc<Config>,
    pub buf: TrackBuffer,
    last_dts: Option<i64>,
    last_dur: i64,
    need_rap: bool,
    /// append window の前で落とした最後の音声フレーム（次のフレームの復号の下準備に使う）
    preroll: Option<Arc<[u8]>>,
}

impl TrackState {
    fn reset(&mut self) {
        self.last_dts = None;
        self.last_dur = 0;
        self.need_rap = true;
        self.buf.close();
    }
}

/// 1 回の append で起きたこと
#[derive(Default)]
pub(crate) struct AppendResult {
    /// 初期化セグメントを読んだ（中の長さ。なければ None）
    pub init: Option<Option<i64>>,
    pub highest_end: Option<i64>,
}

pub struct SourceBuffer {
    pub(crate) id: SourceBufferId,
    demux: Demuxer,
    pub(crate) video: Option<TrackState>,
    pub(crate) audio: Option<TrackState>,
    pub(crate) got_init: bool,
    offset: i64,
    window: (i64, i64),
    /// 最後に足した標本の終わり（追い出しで守る）
    pub(crate) last_end: Option<i64>,
}

impl SourceBuffer {
    pub(crate) fn new(id: SourceBufferId) -> Self {
        SourceBuffer {
            id,
            demux: Demuxer::new(),
            video: None,
            audio: None,
            got_init: false,
            offset: 0,
            window: (0, INF),
            last_end: None,
        }
    }

    pub fn id(&self) -> SourceBufferId {
        self.id
    }
    pub fn mode(&self) -> AppendMode {
        AppendMode::Segments
    }
    /// timestampOffset（秒）
    pub fn timestamp_offset(&self) -> f64 {
        crate::time::us_to_secs(self.offset)
    }
    pub fn append_window_start(&self) -> f64 {
        crate::time::us_to_secs(self.window.0)
    }
    pub fn append_window_end(&self) -> f64 {
        crate::time::us_to_secs(self.window.1)
    }
    pub fn has_video(&self) -> bool {
        self.video.is_some()
    }
    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }
    /// 持っている標本の量（バイト。管理の分を含む）
    pub fn bytes(&self) -> usize {
        self.tracks().map(|t| t.buf.bytes).sum()
    }

    pub(crate) fn tracks(&self) -> impl Iterator<Item = &TrackState> {
        self.video.iter().chain(self.audio.iter())
    }
    fn tracks_mut(&mut self) -> impl Iterator<Item = &mut TrackState> {
        self.video.iter_mut().chain(self.audio.iter_mut())
    }

    /// buffered（各トラックの共通部分。マイクロ秒）
    pub fn buffered_us(&self) -> TimeRanges {
        let mut it = self.tracks();
        let Some(first) = it.next() else { return TimeRanges::new() };
        let mut r = first.buf.buffered();
        for t in it {
            r = r.intersect(&t.buf.buffered());
        }
        r
    }

    pub(crate) fn highest_end(&self) -> Option<i64> {
        self.tracks().filter_map(|t| t.buf.highest_end()).max()
    }

    pub(crate) fn set_offset(&mut self, us: i64) {
        self.offset = us;
    }
    pub(crate) fn set_window(&mut self, w: (i64, i64)) {
        self.window = w;
    }
    pub(crate) fn window(&self) -> (i64, i64) {
        self.window
    }

    /// パーサを初期状態に戻す（abort・append error）
    pub(crate) fn reset_parser(&mut self) {
        self.demux.abort_segment();
        for t in self.tracks_mut() {
            t.reset();
        }
    }

    pub(crate) fn abort(&mut self) {
        self.reset_parser();
        self.window = (0, INF);
    }

    pub(crate) fn remove(&mut self, s: i64, e: i64) {
        for t in self.tracks_mut() {
            if t.buf.remove_range(s, e, false) {
                t.need_rap = true;
                t.last_dts = None;
            }
        }
    }

    pub(crate) fn append(&mut self, data: &[u8]) -> Result<AppendResult, ParseError> {
        self.append_with_limits(data, None)
    }

    fn append_with_limits(&mut self, data: &[u8], limits: Option<Limits>) -> Result<AppendResult, ParseError> {
        let mut res = AppendResult::default();
        let r = self.demux.push(data);
        while let Some(ev) = self.demux.next_event() {
            match ev {
                Event::Init => {
                    let result = self.demux.moov().ok_or(ParseError::Malformed)
                        .and_then(|moov| Self::configure(moov, &mut self.video, &mut self.audio, self.got_init, limits, &mut res));
                    if let Err(e) = result {
                        self.reset_parser();
                        return Err(e);
                    }
                    self.got_init = true;
                }
                Event::Sample(s) => {
                    if !self.got_init {
                        self.reset_parser();
                        return Err(ParseError::NoInit);
                    }
                    self.on_sample(s, &mut res);
                }
                Event::Fragment { .. } => {
                    if !self.got_init {
                        self.reset_parser();
                        return Err(ParseError::NoInit);
                    }
                }
            }
        }
        if r.is_err() {
            self.reset_parser();
            return Err(ParseError::Malformed);
        }
        Ok(res)
    }

    pub(crate) fn load_mp4(&mut self, data: &[u8], limits: Limits, quota: usize) -> Result<(), crate::Error> {
        use crate::Error;
        let file = Mp4File::open(data).map_err(|_| Error::Parse(ParseError::Malformed))?;
        let mut res = AppendResult::default();
        if file.moov.fragmented {
            for chunk in data.chunks(64 << 10) {
                self.append_with_limits(chunk, Some(limits)).map_err(Error::Parse)?;
                if self.bytes() > quota {
                    return Err(Error::QuotaExceeded);
                }
            }
            self.demux.finish().map_err(|_| Error::Parse(ParseError::Malformed))?;
        } else {
            Self::configure(&file.moov, &mut self.video, &mut self.audio, false, Some(limits), &mut res)
                .map_err(Error::Parse)?;
            self.got_init = true;
            for kind in [TrackKind::Video, TrackKind::Audio] {
                let Some((index, track)) = file.tracks().iter().enumerate().find(|(_, t)| t.kind == kind) else { continue };
                for i in 0..track.table.len() {
                    let s = track.table.info(i).ok_or(Error::Parse(ParseError::Malformed))?;
                    if self.bytes() + s.size as usize + crate::track::FRAME_OVERHEAD > quota {
                        return Err(Error::QuotaExceeded);
                    }
                    let mut bytes = alloc::vec::Vec::new();
                    file.read_sample(data, index, i, &mut bytes).map_err(|_| Error::Parse(ParseError::Malformed))?;
                    self.on_sample(Sample {
                        track_id: track.id, dts: s.dts, pts: s.pts, duration: s.duration,
                        keyframe: s.keyframe, data: bytes,
                    }, &mut res);
                }
            }
        }
        if self.video.as_ref().is_none_or(|track| track.buf.gops.is_empty()) {
            return Err(Error::NotSupported);
        }
        Ok(())
    }

    fn configure(
        moov: &Moov,
        video: &mut Option<TrackState>,
        audio: &mut Option<TrackState>,
        got_init: bool,
        limits: Option<Limits>,
        res: &mut AppendResult,
    ) -> Result<(), ParseError> {
        let v = moov.tracks.iter().find(|t| t.kind == TrackKind::Video);
        let a = moov.tracks.iter().find(|t| t.kind == TrackKind::Audio);
        if v.is_none() && a.is_none() {
            return Err(ParseError::Unsupported);
        }
        if got_init && (v.is_some() != video.is_some() || a.is_some() != audio.is_some()) {
            return Err(ParseError::TrackMismatch);
        }
        let mut new_v = None;
        if let Some(t) = v {
            let mp4::Codec::Avc { avcc, .. } = &t.codec else { return Err(ParseError::Unsupported) };
            let info = parse_avcc(avcc).ok_or(ParseError::Unsupported)?;
            if !matches!(info.profile, 66 | 77 | 100) {
                return Err(ParseError::Unsupported);
            }
            if limits.is_some_and(|l| {
                info.level > l.max_level || info.width.max(info.height) > l.max_long || info.width.min(info.height) > l.max_short
            }) {
                return Err(ParseError::Unsupported);
            }
            new_v = Some((t.id, t.timescale, t.edit_media_time(), Codec::Avc { avcc: avcc.clone(), info }));
        }
        let mut new_a = None;
        if let Some(t) = a {
            let mp4::Codec::Aac { asc, .. } = &t.codec else { return Err(ParseError::Unsupported) };
            let ok = aac::parse_asc(asc).is_ok_and(|c| {
                c.object_type == 2 && !c.frame_length_flag && !c.depends_on_core_coder && c.channels > 0
            });
            if !ok {
                return Err(ParseError::Unsupported);
            }
            new_a = Some((t.id, t.timescale, t.edit_media_time(), Codec::Aac { asc: asc.clone() }));
        }
        if moov.tracks.iter().any(|t| t.timescale == 0 && t.kind != TrackKind::Other) {
            return Err(ParseError::Malformed);
        }
        res.init = Some(if moov.duration > 0 && moov.timescale > 0 {
            Some(ticks_to_us(moov.duration as i64, moov.timescale))
        } else {
            None
        });
        for (slot, new, audio) in [(video, new_v, false), (audio, new_a, true)] {
            let Some((id, ts, shift, codec)) = new else { continue };
            match slot {
                Some(st) => {
                    st.id = id;
                    st.timescale = ts;
                    st.shift = shift;
                    let same = match (&st.cfg.codec, &codec) {
                        (Codec::Avc { avcc: a, .. }, Codec::Avc { avcc: b, .. }) => a == b,
                        (Codec::Aac { asc: a }, Codec::Aac { asc: b }) => a == b,
                        _ => false,
                    };
                    if !same {
                        st.cfg = Rc::new(Config { codec });
                    }
                    st.reset();
                }
                None => {
                    *slot = Some(TrackState {
                        id,
                        timescale: ts,
                        shift,
                        cfg: Rc::new(Config { codec }),
                        buf: TrackBuffer::new(audio),
                        last_dts: None,
                        last_dur: 0,
                        need_rap: true,
                        preroll: None,
                    });
                }
            }
        }
        Ok(())
    }

    fn on_sample(&mut self, s: Sample, res: &mut AppendResult) {
        let is_audio = self.audio.as_ref().is_some_and(|t| t.id == s.track_id);
        let is_video = !is_audio && self.video.as_ref().is_some_and(|t| t.id == s.track_id);
        if !is_audio && !is_video {
            return;
        }
        let off = self.offset;
        let st = if is_audio { self.audio.as_ref().unwrap() } else { self.video.as_ref().unwrap() };
        let ts = st.timescale;
        let p = s.pts.wrapping_sub(st.shift);
        let pts = ticks_to_us(p, ts).saturating_add(off);
        let dts = ticks_to_us(s.dts.wrapping_sub(st.shift), ts).saturating_add(off);
        let end = ticks_to_us(p.saturating_add(s.duration as i64), ts).saturating_add(off);
        let dur = (end - pts).max(1);
        let end = pts + dur;
        // 不連続なら、全トラックをキーフレーム待ちにする
        if let Some(ld) = st.last_dts
            && (dts < ld || dts - ld > 2 * st.last_dur)
        {
            for t in self.tracks_mut() {
                t.reset();
            }
        }
        let (ws, we) = self.window;
        let st = if is_audio { self.audio.as_mut().unwrap() } else { self.video.as_mut().unwrap() };
        let mut trim = 0;
        if pts < ws || end > we {
            if is_audio && pts < ws && end > ws && end <= we {
                trim = ws - pts;
            } else {
                st.preroll = if is_audio && end <= ws { Some(Arc::from(s.data)) } else { None };
                st.need_rap = true;
                st.buf.close();
                return;
            }
        }
        let preroll = if trim > 0 { st.preroll.take() } else { None };
        st.preroll = None;
        let key = is_audio || s.keyframe;
        if st.need_rap {
            if !key {
                return;
            }
            st.need_rap = false;
        }
        let disposable = match &st.cfg.codec {
            Codec::Avc { info, .. } => !key && is_disposable(&s.data, info.len_size),
            Codec::Aac { .. } => false,
        };
        let f = Frame { data: Arc::from(s.data), pts, dur, key, disposable, trim, preroll };
        let cfg = st.cfg.clone();
        if !st.buf.push(f, &cfg) {
            st.need_rap = true;
            return;
        }
        st.last_dts = Some(dts);
        st.last_dur = dur;
        res.highest_end = Some(res.highest_end.map_or(end, |h| h.max(end)));
        self.last_end = Some(end);
    }
}
