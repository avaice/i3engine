//! MediaSource。SourceBuffer を束ね、長さ・状態・メモリの上限を持つ
use crate::mime::{Limits, is_type_supported_with};
use crate::source_buffer::{ParseError, SourceBuffer, SourceBufferId, TrackState};
use crate::time::{INF, SEC, TimeRanges, secs_to_us, us_to_secs};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadyState {
    Closed,
    Open,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndOfStreamError {
    Network,
    Decode,
}

/// DOMException の名前に対応する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidState,
    NotSupported,
    QuotaExceeded,
    /// TypeError（範囲外・NaN など）
    Type,
    NotFound,
    /// append error（SourceBuffer に error・updateend を送る。MediaSource は endOfStream("decode") 済み）
    Parse(ParseError),
}

/// MediaSource・SourceBuffer のイベント
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceEvent {
    SourceOpen,
    SourceEnded,
    SourceClose,
    AddSourceBuffer(SourceBufferId),
    RemoveSourceBuffer(SourceBufferId),
}

impl SourceEvent {
    pub fn name(&self) -> &'static str {
        match self {
            SourceEvent::SourceOpen => "sourceopen",
            SourceEvent::SourceEnded => "sourceended",
            SourceEvent::SourceClose => "sourceclose",
            SourceEvent::AddSourceBuffer(_) => "addsourcebuffer",
            SourceEvent::RemoveSourceBuffer(_) => "removesourcebuffer",
        }
    }
}

/// プレーヤーに伝えること
#[derive(Default)]
pub(crate) struct Notes {
    pub duration_changed: bool,
    pub error: Option<EndOfStreamError>,
}

/// 既定のメモリの上限（映像と音声の合計）
pub const DEFAULT_QUOTA: usize = 24 << 20;

pub struct MediaSource {
    state: ReadyState,
    /// マイクロ秒。None は NaN
    duration: Option<i64>,
    sbs: Vec<SourceBuffer>,
    next_id: u32,
    quota: usize,
    /// 追い出しで残す、再生位置より先の長さ
    keep_ahead: i64,
    events: Vec<SourceEvent>,
    pub(crate) notes: Notes,
    /// 再生位置（プレーヤーが毎回入れる）
    pub(crate) now: i64,
    /// 中身が変わるたびに増える
    pub(crate) serial: u64,
    limits: Limits,
}

impl Default for MediaSource {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaSource {
    pub fn new() -> Self {
        MediaSource {
            state: ReadyState::Closed,
            duration: None,
            sbs: Vec::new(),
            next_id: 1,
            quota: DEFAULT_QUOTA,
            keep_ahead: 10 * SEC,
            events: Vec::new(),
            notes: Notes::default(),
            now: 0,
            serial: 0,
            limits: Limits::default(),
        }
    }

    /// 通常の MP4 または断片化 MP4 を再生可能な状態で開く。
    pub fn from_mp4(data: &[u8], limits: Limits, quota: usize) -> Result<Self, Error> {
        let mut source = Self::new();
        source.set_limits(limits);
        source.set_quota(quota);
        source.open();
        source.add_source_buffer("video/mp4")?;
        source.sbs[0].load_mp4(data, limits, quota)?;
        source.end_of_stream(None)?;
        Ok(source)
    }

    /// MediaSource.isTypeSupported
    pub fn is_type_supported(&self, mime: &str) -> bool {
        is_type_supported_with(mime, &self.limits)
    }
    pub fn set_limits(&mut self, l: Limits) {
        self.limits = l;
    }

    /// 標本の合計の上限（バイト）
    pub fn quota(&self) -> usize {
        self.quota
    }
    pub fn set_quota(&mut self, bytes: usize) {
        self.quota = bytes;
    }
    /// 上限を超えたときに残す、再生位置より先の長さ（秒）
    pub fn set_keep_ahead(&mut self, secs: f64) {
        self.keep_ahead = secs_to_us(secs).max(0);
    }
    /// 今持っている標本の量
    pub fn memory_used(&self) -> usize {
        self.sbs.iter().map(|s| s.bytes()).sum()
    }

    pub fn ready_state(&self) -> ReadyState {
        self.state
    }
    /// duration（秒。未定は NaN）
    pub fn duration(&self) -> f64 {
        self.duration.map_or(f64::NAN, us_to_secs)
    }
    pub(crate) fn duration_us(&self) -> Option<i64> {
        self.duration
    }

    pub fn take_events(&mut self) -> Vec<SourceEvent> {
        core::mem::take(&mut self.events)
    }

    pub fn source_buffers(&self) -> impl Iterator<Item = &SourceBuffer> {
        self.sbs.iter()
    }
    pub fn source_buffer(&self, id: SourceBufferId) -> Option<&SourceBuffer> {
        self.sbs.iter().find(|s| s.id == id)
    }
    fn sb_index(&self, id: SourceBufferId) -> Result<usize, Error> {
        self.sbs.iter().position(|s| s.id == id).ok_or(Error::NotFound)
    }

    pub(crate) fn video_track(&self) -> Option<&TrackState> {
        self.sbs.iter().find_map(|s| s.video.as_ref())
    }
    pub(crate) fn audio_track(&self) -> Option<&TrackState> {
        self.sbs.iter().find_map(|s| s.audio.as_ref())
    }
    /// すべての SourceBuffer が初期化セグメントを受けた
    pub(crate) fn has_metadata(&self) -> bool {
        !self.sbs.is_empty() && self.sbs.iter().all(|s| s.got_init)
    }

    pub(crate) fn open(&mut self) {
        if self.state == ReadyState::Closed {
            self.state = ReadyState::Open;
            self.events.push(SourceEvent::SourceOpen);
        }
    }

    pub(crate) fn close(&mut self) {
        if self.state != ReadyState::Closed {
            self.state = ReadyState::Closed;
            self.duration = None;
            for s in self.sbs.drain(..) {
                self.events.push(SourceEvent::RemoveSourceBuffer(s.id));
            }
            self.events.push(SourceEvent::SourceClose);
            self.serial += 1;
        }
    }

    fn reopen(&mut self) {
        if self.state == ReadyState::Ended {
            self.state = ReadyState::Open;
            self.events.push(SourceEvent::SourceOpen);
        }
    }

    pub fn add_source_buffer(&mut self, mime: &str) -> Result<SourceBufferId, Error> {
        if mime.trim().is_empty() {
            return Err(Error::Type);
        }
        if !self.is_type_supported(mime) {
            return Err(Error::NotSupported);
        }
        if self.state != ReadyState::Open {
            return Err(Error::InvalidState);
        }
        if self.sbs.len() >= 2 {
            return Err(Error::QuotaExceeded);
        }
        let id = SourceBufferId(self.next_id);
        self.next_id += 1;
        self.sbs.push(SourceBuffer::new(id));
        self.events.push(SourceEvent::AddSourceBuffer(id));
        Ok(id)
    }

    pub fn remove_source_buffer(&mut self, id: SourceBufferId) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        self.sbs.remove(i);
        self.events.push(SourceEvent::RemoveSourceBuffer(id));
        self.serial += 1;
        Ok(())
    }

    /// duration の設定（秒）
    pub fn set_duration(&mut self, secs: f64) -> Result<(), Error> {
        if secs.is_nan() || secs < 0.0 {
            return Err(Error::Type);
        }
        if self.state != ReadyState::Open {
            return Err(Error::InvalidState);
        }
        let d = secs_to_us(secs);
        if let Some(h) = self.highest_pts()
            && d < h
        {
            return Err(Error::InvalidState);
        }
        self.change_duration(d);
        Ok(())
    }

    fn change_duration(&mut self, d: i64) {
        if self.duration != Some(d) {
            self.duration = Some(d);
            self.notes.duration_changed = true;
        }
    }

    fn highest_pts(&self) -> Option<i64> {
        let mut h: Option<i64> = None;
        for s in &self.sbs {
            for t in s.tracks() {
                if let Some(g) = t.buf.gops.last() {
                    let m = g.borrow().frames.iter().map(|f| f.pts).max();
                    h = h.max(m);
                }
            }
        }
        h
    }

    /// 全 SourceBuffer の中で最も遅い標本の終わり
    pub(crate) fn highest_end(&self) -> Option<i64> {
        self.sbs.iter().filter_map(|s| s.highest_end()).max()
    }

    pub fn end_of_stream(&mut self, err: Option<EndOfStreamError>) -> Result<(), Error> {
        if self.state != ReadyState::Open {
            return Err(Error::InvalidState);
        }
        self.end_inner(err);
        Ok(())
    }

    fn end_inner(&mut self, err: Option<EndOfStreamError>) {
        self.state = ReadyState::Ended;
        self.events.push(SourceEvent::SourceEnded);
        match err {
            None => {
                if let Some(h) = self.highest_end() {
                    self.change_duration(h);
                }
            }
            Some(e) => self.notes.error = Some(e),
        }
        self.serial += 1;
    }

    fn check_open(&mut self) -> Result<(), Error> {
        match self.state {
            ReadyState::Closed => Err(Error::InvalidState),
            ReadyState::Ended => {
                self.reopen();
                Ok(())
            }
            ReadyState::Open => Ok(()),
        }
    }

    /// SourceBuffer.appendBuffer。同期で最後まで処理する
    pub fn append(&mut self, id: SourceBufferId, data: &[u8]) -> Result<(), Error> {
        if self.state == ReadyState::Closed {
            return Err(Error::InvalidState);
        }
        let i = self.sb_index(id)?;
        self.check_open()?;
        let total = self.memory_used();
        if total + data.len() > self.quota {
            self.evict(i, total + data.len() - self.quota);
            if self.memory_used() + data.len() > self.quota {
                return Err(Error::QuotaExceeded);
            }
        }
        self.serial += 1;
        match self.sbs[i].append(data) {
            Ok(r) => {
                if let Some(d) = r.init
                    && self.duration.is_none()
                {
                    self.change_duration(d.unwrap_or(INF));
                }
                if let Some(h) = r.highest_end
                    && self.duration.is_none_or(|d| h > d)
                {
                    self.change_duration(h);
                }
                Ok(())
            }
            Err(e) => {
                self.end_inner(Some(EndOfStreamError::Decode));
                Err(Error::Parse(e))
            }
        }
    }

    /// 上限を超える分を捨てる: 再生位置より前 → 足している区間より先の古い区間 → ほかの SourceBuffer の前
    fn evict(&mut self, i: usize, mut over: usize) {
        let now = self.now;
        let keep_ahead = self.keep_ahead;
        let sb = &mut self.sbs[i];
        let keep = sb.last_end.and_then(|e| sb.buffered_us().find(e - 1));
        let mut tracks: Vec<&mut TrackState> = sb.video.iter_mut().chain(sb.audio.iter_mut()).collect();
        for t in tracks.iter_mut() {
            over = over.saturating_sub(t.buf.evict_before(now, over));
        }
        for t in tracks.iter_mut() {
            over = over.saturating_sub(t.buf.evict_after(now.saturating_add(keep_ahead), keep, over));
        }
        for (k, s) in self.sbs.iter_mut().enumerate() {
            if k == i {
                continue;
            }
            for t in s.video.iter_mut().chain(s.audio.iter_mut()) {
                over = over.saturating_sub(t.buf.evict_before(now, over));
            }
        }
        self.serial += 1;
    }

    /// SourceBuffer.remove（秒）
    pub fn remove(&mut self, id: SourceBufferId, start: f64, end: f64) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        let dur = self.duration.ok_or(Error::Type)?;
        if start.is_nan() || end.is_nan() || start < 0.0 || secs_to_us(start) > dur || end <= start {
            return Err(Error::Type);
        }
        self.check_open()?;
        self.sbs[i].remove(secs_to_us(start), secs_to_us(end));
        self.serial += 1;
        Ok(())
    }

    /// SourceBuffer.abort
    pub fn abort(&mut self, id: SourceBufferId) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        if self.state != ReadyState::Open {
            return Err(Error::InvalidState);
        }
        self.sbs[i].abort();
        Ok(())
    }

    /// SourceBuffer.timestampOffset の設定（秒）
    pub fn set_timestamp_offset(&mut self, id: SourceBufferId, secs: f64) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        if !secs.is_finite() {
            return Err(Error::Type);
        }
        self.check_open()?;
        self.sbs[i].set_offset(secs_to_us(secs));
        Ok(())
    }

    /// SourceBuffer.appendWindowStart の設定（秒）
    pub fn set_append_window_start(&mut self, id: SourceBufferId, secs: f64) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        let (_, e) = self.sbs[i].window();
        let s = secs_to_us(secs);
        if secs.is_nan() || secs < 0.0 || s >= e {
            return Err(Error::Type);
        }
        self.sbs[i].set_window((s, e));
        Ok(())
    }

    /// SourceBuffer.appendWindowEnd の設定（秒。Infinity 可）
    pub fn set_append_window_end(&mut self, id: SourceBufferId, secs: f64) -> Result<(), Error> {
        let i = self.sb_index(id)?;
        let (s, _) = self.sbs[i].window();
        let e = secs_to_us(secs);
        if secs.is_nan() || e <= s {
            return Err(Error::Type);
        }
        self.sbs[i].set_window((s, e));
        Ok(())
    }

    /// SourceBuffer.mode の設定。"segments" だけ
    pub fn set_mode(&mut self, id: SourceBufferId, sequence: bool) -> Result<(), Error> {
        self.sb_index(id)?;
        if sequence { Err(Error::NotSupported) } else { Ok(()) }
    }

    fn track_ranges(&self, t: &TrackState) -> TimeRanges {
        let mut r = t.buf.buffered();
        if self.state == ReadyState::Ended
            && let Some(h) = self.highest_end()
        {
            r.extend_last(h);
        }
        r
    }

    /// SourceBuffer.buffered（マイクロ秒）
    pub fn buffered_us(&self, id: SourceBufferId) -> TimeRanges {
        let Some(sb) = self.source_buffer(id) else { return TimeRanges::new() };
        self.sb_ranges(sb)
    }

    fn sb_ranges(&self, sb: &SourceBuffer) -> TimeRanges {
        let mut it = sb.tracks();
        let Some(first) = it.next() else { return TimeRanges::new() };
        let mut r = self.track_ranges(first);
        for t in it {
            r = r.intersect(&self.track_ranges(t));
        }
        r
    }

    /// HTMLMediaElement.buffered（全 SourceBuffer の共通部分。マイクロ秒）
    pub fn media_buffered_us(&self) -> TimeRanges {
        let mut it = self.sbs.iter();
        let Some(first) = it.next() else { return TimeRanges::new() };
        let mut r = self.sb_ranges(first);
        for s in it {
            r = r.intersect(&self.sb_ranges(s));
        }
        r
    }
}
