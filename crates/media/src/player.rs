//! プレーヤー（HTMLMediaElement の再生部分）。時計・復号の進め方・イベント
use crate::audio::AudioPipe;
use crate::avc::Matrix;
use crate::color::{Converter, Filter, PixelLayout, Yuv};
use crate::media_source::{EndOfStreamError, MediaSource, ReadyState as SourceState};
use crate::resample::OUT_RATE;
use crate::time::{INF, SEC, TimeRanges, secs_to_us, us_to_secs};
use crate::track::Codec;
use crate::video::{Background, Params, VideoPipe};
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

/// HTMLMediaElement.readyState
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReadyState {
    HaveNothing = 0,
    HaveMetadata = 1,
    HaveCurrentData = 2,
    HaveFutureData = 3,
    HaveEnoughData = 4,
}

/// MediaError.code
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaErrorCode {
    Aborted = 1,
    Network = 2,
    Decode = 3,
    SrcNotSupported = 4,
}

/// HTMLMediaElement のイベント
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaEvent {
    LoadStart,
    Emptied,
    DurationChange,
    LoadedMetadata,
    LoadedData,
    CanPlay,
    CanPlayThrough,
    Play,
    Playing,
    Pause,
    Waiting,
    Seeking,
    Seeked,
    TimeUpdate,
    Ended,
    Progress,
    RateChange,
    VolumeChange,
    Resize,
    Error,
}

impl MediaEvent {
    pub fn name(&self) -> &'static str {
        match self {
            MediaEvent::LoadStart => "loadstart",
            MediaEvent::Emptied => "emptied",
            MediaEvent::DurationChange => "durationchange",
            MediaEvent::LoadedMetadata => "loadedmetadata",
            MediaEvent::LoadedData => "loadeddata",
            MediaEvent::CanPlay => "canplay",
            MediaEvent::CanPlayThrough => "canplaythrough",
            MediaEvent::Play => "play",
            MediaEvent::Playing => "playing",
            MediaEvent::Pause => "pause",
            MediaEvent::Waiting => "waiting",
            MediaEvent::Seeking => "seeking",
            MediaEvent::Seeked => "seeked",
            MediaEvent::TimeUpdate => "timeupdate",
            MediaEvent::Ended => "ended",
            MediaEvent::Progress => "progress",
            MediaEvent::RateChange => "ratechange",
            MediaEvent::VolumeChange => "volumechange",
            MediaEvent::Resize => "resize",
            MediaEvent::Error => "error",
        }
    }
}

/// 設定の誤り（DOMException に対応）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerError {
    /// 範囲外（volume）
    IndexSize,
    /// 対応していない値（負の playbackRate など）
    NotSupported,
    InvalidState,
}

#[derive(Clone, Copy, Debug)]
pub struct PlayerConfig {
    /// 1 回の tick で復号する映像の最大フレーム数
    pub max_decode_per_tick: usize,
    /// 音声を出力の列に先に入れておく長さ（ms）
    pub audio_ahead_ms: u32,
    /// 復号済みで表示を待たせるフレーム数
    pub video_queue: usize,
    /// 再生位置よりどれだけ先まで映像を復号しておくか（ms）
    pub video_lead_ms: u32,
    /// 参照フレームがこれ以上遅れたら次のキーフレームへ飛ぶ（ms）
    pub late_ms: u32,
    /// 先にこれだけあれば HAVE_ENOUGH_DATA（ms）
    pub enough_ms: u32,
    /// 先にこれだけあれば HAVE_FUTURE_DATA（ms）
    pub future_ms: u32,
    /// 映像を別のスレッドで復号する。None なら tick の中で復号する
    pub background: Option<Background>,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        PlayerConfig {
            max_decode_per_tick: 3,
            audio_ahead_ms: 400,
            video_queue: 8,
            video_lead_ms: 300,
            late_ms: 200,
            enough_ms: 1000,
            future_ms: 100,
            background: None,
        }
    }
}

/// 表示するフレーム（YUV 4:2:0。Y のストライドは width、U・V は width / 2 の切り上げ）
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// 表示時刻（秒）
    pub time: f64,
    pub matrix: Matrix,
    pub full_range: bool,
    /// 画素の縦横比
    pub sar: (u32, u32),
}

impl VideoFrame {
    pub fn yuv(&self) -> Yuv<'_> {
        Yuv {
            width: self.width as usize,
            height: self.height as usize,
            y: &self.y,
            u: &self.u,
            v: &self.v,
            y_stride: self.width as usize,
            c_stride: (self.width as usize).div_ceil(2),
        }
    }

    /// この行列・レンジ用の変換器
    pub fn converter(&self, layout: PixelLayout) -> Converter {
        Converter::new(self.matrix, self.full_range, layout)
    }

    /// `dw`×`dh` に拡大縮小して書く（変換器を毎回作る。続けて使うなら `converter` を持っておく）
    pub fn convert(&self, dst: &mut [u32], stride: usize, dw: usize, dh: usize, layout: PixelLayout, filter: Filter) {
        self.converter(layout).convert(&self.yuv(), dst, stride, dw, dh, filter);
    }
}

/// getVideoPlaybackQuality
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaybackQuality {
    pub total_video_frames: u64,
    pub dropped_video_frames: u64,
    pub corrupted_video_frames: u64,
}

/// tick の結果
#[derive(Default)]
pub struct Tick {
    /// 出力の列の後ろに足す PCM（48kHz・ステレオ・i16 インターリーブ）
    pub pcm: Vec<i16>,
    /// 表示を変えるフレーム
    pub frame: Option<VideoFrame>,
    pub events: Vec<MediaEvent>,
    /// 出力の列に残っている音を捨てる（一時停止・シーク）。pcm より先に行う
    pub stop_audio: bool,
}

/// 音量や速さが変わらなくなってから、先に出した音を作り直すまでの時間
const REMIX_MS: u64 = 50;
/// 再生の位置が無いとき、この距離の先に区間があれば飛ぶ
const GAP_JUMP: i64 = SEC / 2;

pub struct Player {
    cfg: PlayerConfig,
    ms: Option<Rc<RefCell<MediaSource>>>,
    ready: ReadyState,
    paused: bool,
    ended: bool,
    seeking: bool,
    /// 利用者のシーク（false は内部の位置合わせ）
    seek_notify: bool,
    /// 次の tick で復号の位置を合わせ直す
    reposition: bool,
    reposition_audio: bool,
    /// 先に出した音を、今の音量と速さで作り直す時刻
    remix_at: Option<u64>,
    /// 再生しているが、音の機器はほかの要素が使っている
    unheard: bool,
    now: u64,
    time: i64,
    rate: f64,
    volume: f64,
    muted: bool,
    looping: bool,
    video: Option<VideoPipe>,
    audio: Option<AudioPipe>,
    /// 出力した音声の標本数と、その時刻の印
    out_total: u64,
    marks: VecDeque<(u64, i64)>,
    wall: Option<(u64, i64)>,
    events: Vec<MediaEvent>,
    error: Option<MediaErrorCode>,
    last_timeupdate: u64,
    last_progress: u64,
    ms_serial: u64,
    video_size: (u32, u32),
    sar: (u32, u32),
    stall_since: Option<u64>,
    loaded_data: bool,
    corrupted: u64,
    /// advance で進めている間、スクリプトに見せておく (time, video_size)。次の tick で今の値に合わせる
    official: Option<(i64, (u32, u32))>,
}

impl Player {
    pub fn new(cfg: PlayerConfig) -> Self {
        Player {
            cfg,
            ms: None,
            ready: ReadyState::HaveNothing,
            paused: true,
            ended: false,
            seeking: false,
            seek_notify: false,
            reposition: false,
            reposition_audio: false,
            remix_at: None,
            unheard: false,
            now: 0,
            time: 0,
            rate: 1.0,
            volume: 1.0,
            muted: false,
            looping: false,
            video: None,
            audio: None,
            out_total: 0,
            marks: VecDeque::new(),
            wall: None,
            events: Vec::new(),
            error: None,
            last_timeupdate: 0,
            last_progress: 0,
            ms_serial: 0,
            video_size: (0, 0),
            sar: (1, 1),
            stall_since: None,
            loaded_data: false,
            corrupted: 0,
            official: None,
        }
    }

    pub fn config(&self) -> &PlayerConfig {
        &self.cfg
    }
    pub fn set_config(&mut self, c: PlayerConfig) {
        self.cfg = c;
    }

    /// video.src = URL.createObjectURL(mediaSource)。MediaSource は open になる
    pub fn attach(&mut self, ms: Rc<RefCell<MediaSource>>) {
        self.detach();
        ms.borrow_mut().open();
        self.ms = Some(ms);
        self.events.push(MediaEvent::LoadStart);
    }

    /// src を外す。MediaSource は closed になる
    pub fn detach(&mut self) -> Option<Rc<RefCell<MediaSource>>> {
        let ms = self.ms.take()?;
        ms.borrow_mut().close();
        let had = self.ready != ReadyState::HaveNothing;
        let cfg = self.cfg;
        let (rate, volume, muted, looping) = (self.rate, self.volume, self.muted, self.looping);
        let mut events = core::mem::take(&mut self.events);
        *self = Player::new(cfg);
        self.rate = rate;
        self.volume = volume;
        self.muted = muted;
        self.looping = looping;
        if had {
            events.push(MediaEvent::Emptied);
        }
        self.events = events;
        Some(ms)
    }

    pub fn media_source(&self) -> Option<&Rc<RefCell<MediaSource>>> {
        self.ms.as_ref()
    }

    pub fn ready_state(&self) -> ReadyState {
        self.ready
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn ended(&self) -> bool {
        self.ended
    }
    pub fn seeking(&self) -> bool {
        self.seeking && self.seek_notify
    }
    pub fn error(&self) -> Option<MediaErrorCode> {
        self.error
    }
    /// currentTime（秒）
    pub fn current_time(&self) -> f64 {
        us_to_secs(self.current_time_us())
    }
    pub fn current_time_us(&self) -> i64 {
        self.official.map_or(self.time, |o| o.0)
    }
    /// duration（秒。未定は NaN）
    pub fn duration(&self) -> f64 {
        match &self.ms {
            Some(ms) if self.ready >= ReadyState::HaveMetadata => ms.borrow().duration(),
            _ => f64::NAN,
        }
    }
    pub fn playback_rate(&self) -> f64 {
        self.rate
    }
    pub fn volume(&self) -> f64 {
        self.volume
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn looping(&self) -> bool {
        self.looping
    }
    pub fn set_loop(&mut self, on: bool) {
        self.looping = on;
    }
    /// videoWidth・videoHeight（画素）
    pub fn video_size(&self) -> (u32, u32) {
        self.official.map_or(self.video_size, |o| o.1)
    }
    /// 画素の縦横比を入れた表示の大きさ
    pub fn display_size(&self) -> (u32, u32) {
        let (w, h) = self.video_size();
        let (a, b) = self.sar;
        if a > b { ((w as u64 * a as u64 / b as u64) as u32, h) } else { (w, (h as u64 * b as u64 / a as u64) as u32) }
    }

    /// HTMLMediaElement.buffered（マイクロ秒）
    pub fn buffered(&self) -> TimeRanges {
        self.ms.as_ref().map_or_else(TimeRanges::new, |m| m.borrow().media_buffered_us())
    }

    /// HTMLMediaElement.seekable（マイクロ秒）
    pub fn seekable(&self) -> TimeRanges {
        let mut r = TimeRanges::new();
        if let Some(ms) = &self.ms
            && self.ready >= ReadyState::HaveMetadata
        {
            let ms = ms.borrow();
            match ms.duration_us() {
                Some(d) if d < INF => r.add(0, d, 0),
                _ => {
                    let b = ms.media_buffered_us();
                    if let Some(e) = b.last_end() {
                        r.add(0, e, 0);
                    }
                }
            }
        }
        r
    }

    pub fn quality(&self) -> PlaybackQuality {
        let (d, x) = self.video.as_ref().map_or((0, 0), |v| (v.decoded, v.dropped));
        PlaybackQuality { total_video_frames: d + x, dropped_video_frames: x, corrupted_video_frames: self.corrupted }
    }

    pub fn play(&mut self) {
        if self.error.is_some() || self.ms.is_none() {
            return;
        }
        if self.ended {
            self.start_seek(0, true);
        }
        if self.paused {
            self.paused = false;
            self.wall = None;
            self.events.push(MediaEvent::Play);
            if self.ready >= ReadyState::HaveFutureData && !self.seeking {
                self.events.push(MediaEvent::Playing);
            } else {
                self.events.push(MediaEvent::Waiting);
            }
        }
    }

    pub fn pause(&mut self) {
        if !self.paused {
            self.paused = true;
            self.reposition_audio = true;
            self.official = None;
            self.events.push(MediaEvent::TimeUpdate);
            self.events.push(MediaEvent::Pause);
        }
    }

    /// currentTime の設定
    pub fn seek(&mut self, secs: f64) {
        if secs.is_nan() {
            return;
        }
        let mut t = secs_to_us(secs).max(0);
        if self.ready == ReadyState::HaveNothing {
            // 既定の再生開始位置として覚えておく
            self.time = t;
            return;
        }
        if let Some(ms) = &self.ms
            && let Some(d) = ms.borrow().duration_us()
        {
            t = t.min(d);
        }
        self.start_seek(t, true);
    }

    fn start_seek(&mut self, t: i64, notify: bool) {
        self.seek_notify = notify || (self.seeking && self.seek_notify);
        self.time = t;
        self.official = None;
        self.seeking = true;
        self.ended = false;
        self.reposition = true;
        if notify {
            self.events.push(MediaEvent::Seeking);
        }
    }

    pub fn set_playback_rate(&mut self, r: f64) -> Result<(), PlayerError> {
        if !r.is_finite() || r < 0.0 || r > 16.0 {
            return Err(PlayerError::NotSupported);
        }
        if r != self.rate {
            self.rate = r;
            self.wall = None;
            self.remix();
            self.events.push(MediaEvent::RateChange);
        }
        Ok(())
    }

    pub fn set_volume(&mut self, v: f64) -> Result<(), PlayerError> {
        if !(0.0..=1.0).contains(&v) {
            return Err(PlayerError::IndexSize);
        }
        if v != self.volume {
            self.volume = v;
            self.remix();
            self.events.push(MediaEvent::VolumeChange);
        }
        Ok(())
    }

    pub fn set_muted(&mut self, m: bool) {
        if m != self.muted {
            self.muted = m;
            self.remix();
            self.events.push(MediaEvent::VolumeChange);
        }
    }

    /// 先に出力の列へ入れた音も、今の音量と速さで作り直す。作り直すと音が少し切れるので、続けて変わる間は待つ
    fn remix(&mut self) {
        self.remix_at = Some(self.now + REMIX_MS);
    }

    fn set_ready(&mut self, new: ReadyState) {
        let old = self.ready;
        if new == old {
            return;
        }
        self.ready = new;
        use ReadyState::*;
        if old < HaveCurrentData && new >= HaveCurrentData && !self.loaded_data {
            self.loaded_data = true;
            self.events.push(MediaEvent::LoadedData);
        }
        if old >= HaveFutureData && new < HaveFutureData && !self.paused && !self.ended {
            self.events.push(MediaEvent::TimeUpdate);
            self.events.push(MediaEvent::Waiting);
        }
        if old < HaveFutureData && new >= HaveFutureData {
            self.events.push(MediaEvent::CanPlay);
            if !self.paused {
                self.events.push(MediaEvent::Playing);
            }
        }
        if old < HaveEnoughData && new == HaveEnoughData {
            self.events.push(MediaEvent::CanPlayThrough);
        }
    }

    fn fail(&mut self, code: MediaErrorCode) {
        if self.error.is_none() {
            self.error = Some(code);
            self.events.push(MediaEvent::Error);
            self.reposition_audio = true;
        }
    }

    fn mark_time(&self, played: u64) -> Option<i64> {
        let first = *self.marks.front()?;
        if played <= first.0 {
            return Some(first.1);
        }
        let mut prev = first;
        for &m in self.marks.iter().skip(1) {
            if played <= m.0 {
                if m.0 == prev.0 {
                    return Some(m.1);
                }
                let k = (played - prev.0) as i128;
                return Some(prev.1 + ((m.1 - prev.1) as i128 * k / (m.0 - prev.0) as i128) as i64);
            }
            prev = m;
        }
        Some(prev.1)
    }

    /// 呼び出し側が定期的に（画面の更新ごとなど）呼ぶ。
    /// `audio_queued` は出力の列に残っている標本数（48kHz のステレオ 1 組で 1）。音声の機器がなければ None
    pub fn tick(&mut self, now_ms: u64, audio_queued: Option<usize>) -> Tick {
        let mut out = Tick::default();
        self.now = now_ms;
        self.official = None;
        if let Some(rc) = self.ms.clone() {
            let mut ms = rc.borrow_mut();
            self.step(&mut ms, now_ms, audio_queued, &mut out);
            ms.now = self.time;
        }
        out.events = core::mem::take(&mut self.events);
        out
    }

    /// スクリプトが続けて動いている間に呼ぶ。再生中の音とフレームだけを進める。
    /// スクリプトから見える値（currentTime・readyState など）は変えず、イベントも出さない。どちらも次の tick で追いつく
    pub fn advance(&mut self, now_ms: u64, audio_queued: Option<usize>) -> Tick {
        let mut out = Tick::default();
        let playing = !self.paused && !self.seeking && !self.ended && self.error.is_none() && self.ready >= ReadyState::HaveFutureData;
        // 音の機器を使う要素が替わったときも、次の tick に任せる
        let passed = if audio_queued.is_some() { self.unheard } else { self.out_total > 0 };
        if !playing || passed || self.reposition || self.reposition_audio || self.rate <= 0.0 {
            return out;
        }
        let Some(rc) = self.ms.clone() else { return out };
        let Ok(mut ms) = rc.try_borrow_mut() else { return out };
        let ahead = ms.media_buffered_us().find(self.time).map_or(0, |(_, end)| end - self.time);
        if ahead < self.cfg.future_ms as i64 * 1000 {
            return out;
        }
        self.official.get_or_insert((self.time, self.video_size));
        let src_ended = ms.ready_state() == SourceState::Ended;
        self.run_clock(&ms, now_ms, audio_queued, src_ended, ms.duration_us().unwrap_or(INF), &mut out);
        self.run_video(&ms, self.time, src_ended, &mut out);
        self.apply_volume(&mut out);
        ms.now = self.time;
        out
    }

    fn apply_volume(&self, out: &mut Tick) {
        if !out.pcm.is_empty() && (self.muted || self.volume < 1.0) {
            let g = if self.muted { 0 } else { (self.volume * 32768.0) as i32 };
            for s in out.pcm.iter_mut() {
                *s = ((*s as i32 * g) >> 15) as i16;
            }
        }
    }

    fn step(&mut self, ms: &mut MediaSource, now: u64, mut queued: Option<usize>, out: &mut Tick) {
        let notes = core::mem::take(&mut ms.notes);
        if notes.duration_changed {
            self.events.push(MediaEvent::DurationChange);
        }
        if let Some(e) = notes.error {
            let code = match e {
                _ if self.ready == ReadyState::HaveNothing => MediaErrorCode::SrcNotSupported,
                EndOfStreamError::Network => MediaErrorCode::Network,
                EndOfStreamError::Decode => MediaErrorCode::Decode,
            };
            self.fail(code);
        }
        if self.error.is_some() {
            // 出力の列に残った音を止める（一度だけ）
            if core::mem::take(&mut self.reposition_audio) && self.out_total > 0 {
                out.stop_audio = true;
                self.out_total = 0;
                self.marks.clear();
            }
            return;
        }
        if self.ready == ReadyState::HaveNothing {
            if !ms.has_metadata() {
                return;
            }
            if let Some(Codec::Avc { info, .. }) = ms.video_track().map(|t| &t.cfg.codec) {
                self.video_size = (info.width, info.height);
                self.sar = info.sar;
            }
            self.ready = ReadyState::HaveMetadata;
            self.events.push(MediaEvent::LoadedMetadata);
            let t = self.time;
            let notify = self.seeking && self.seek_notify;
            self.start_seek(t, notify);
        }
        // トラックの有無に合わせる
        match (ms.video_track().is_some(), self.video.is_some()) {
            (true, false) => {
                self.video = Some(VideoPipe::new(self.cfg.background));
                self.reposition = true;
            }
            (false, true) => self.video = None,
            _ => {}
        }
        match (ms.audio_track().is_some(), self.audio.is_some()) {
            (true, false) => {
                self.audio = Some(AudioPipe::new());
                self.reposition = true;
            }
            (false, true) => self.audio = None,
            _ => {}
        }
        let src_ended = ms.ready_state() == SourceState::Ended;
        let duration = ms.duration_us().unwrap_or(INF);
        let buffered = ms.media_buffered_us();
        // 区間の手前の小さな隙間は飛ぶ（先頭、または 1 秒止まったとき）
        if buffered.find(self.time).is_none()
            && let Some((s, _)) = buffered.next_after(self.time)
            && s - self.time <= GAP_JUMP
        {
            let at_start = buffered.first_start().is_some_and(|f| f > self.time);
            let stuck = self.stall_since.is_some_and(|st| now.saturating_sub(st) >= 1000);
            if at_start || stuck {
                self.time = s;
                self.reposition = true;
                self.stall_since = None;
            }
        }
        // 最後へシークしたときは、終了時刻より前の最後の映像を出す。
        let seek_to_end = src_ended && self.seeking && self.time >= duration;
        let end_frame_time = if seek_to_end {
            ms.video_track().and_then(|track| track.buf.highest_end()).map(|end| end - 1)
        } else {
            None
        };
        if self.remix_at.is_some_and(|at| at <= now) {
            self.remix_at = None;
            self.reposition_audio |= !self.paused && queued.is_some(); // ほかのときは、列に音がない
        }
        // 音の機器をほかの要素に渡したら、列の音を自分のものとして数えない。戻ってきたら、今の位置から出す
        if !self.paused {
            if queued.is_none() {
                self.out_total = 0;
                self.marks.clear();
            } else if self.unheard {
                self.reposition_audio = true;
            }
            self.unheard = queued.is_none();
        }
        if self.reposition || self.reposition_audio {
            if self.reposition
                && let (Some(v), Some(t)) = (self.video.as_mut(), ms.video_track())
            {
                v.seek(end_frame_time.unwrap_or(self.time), &t.buf);
            }
            // 再生中に音だけを作り直すときは、いま鳴っている所から続ける
            if !self.reposition
                && !self.paused
                && let Some(t) = queued.and_then(|q| self.mark_time(self.out_total.saturating_sub(q as u64)))
            {
                self.time = self.time.max(t);
            }
            if let (Some(a), Some(t)) = (self.audio.as_mut(), ms.audio_track()) {
                a.seek(self.time, &t.buf);
            }
            if !self.marks.is_empty() || self.out_total > 0 {
                out.stop_audio = true;
                queued = queued.map(|_| 0);
            }
            self.marks.clear();
            self.out_total = 0;
            self.wall = None;
            self.reposition = false;
            self.reposition_audio = false;
            self.remix_at = None;
        }
        // 時計
        let playing = !self.paused && !self.seeking && !self.ended && self.ready >= ReadyState::HaveFutureData;
        if playing && self.rate > 0.0 {
            self.run_clock(ms, now, queued, src_ended, duration, out);
        } else {
            self.wall = None;
        }
        if self.audio.as_ref().is_some_and(|a| a.fatal) || self.video.as_ref().is_some_and(|v| v.fatal) {
            self.fail(MediaErrorCode::Decode);
            out.stop_audio |= self.out_total > 0;
            return;
        }
        // 映像
        let video_time = end_frame_time.unwrap_or(self.time);
        self.run_video(ms, video_time, src_ended, out);
        // シークの完了
        if self.seeking {
            let has_data = buffered.find(self.time).is_some() || (src_ended && self.time >= duration);
            let video_ok = (seek_to_end && end_frame_time.is_none()) || self.video.as_ref().is_none_or(|v| v.ready_at(video_time));
            if has_data && video_ok {
                self.seeking = false;
                if self.seek_notify {
                    self.seek_notify = false;
                    self.events.push(MediaEvent::TimeUpdate);
                    self.events.push(MediaEvent::Seeked);
                    self.last_timeupdate = now;
                }
            }
        }
        // readyState
        let rs = if self.seeking {
            ReadyState::HaveMetadata
        } else {
            match buffered.find(self.time) {
                Some((_, e)) => {
                    let ahead = e - self.time;
                    let to_end = src_ended && ms.highest_end().is_some_and(|h| e >= h);
                    if to_end || ahead >= self.cfg.enough_ms as i64 * 1000 {
                        ReadyState::HaveEnoughData
                    } else if ahead >= self.cfg.future_ms as i64 * 1000 {
                        ReadyState::HaveFutureData
                    } else {
                        ReadyState::HaveCurrentData
                    }
                }
                None if src_ended && self.time >= duration => ReadyState::HaveEnoughData,
                None => ReadyState::HaveMetadata,
            }
        };
        if !self.ended {
            self.set_ready(rs);
        }
        // 終わり
        if src_ended && !self.ended && !self.seeking && self.time >= duration {
            if self.looping {
                self.start_seek(0, true);
            } else {
                self.time = duration;
                self.ended = true;
                self.events.push(MediaEvent::TimeUpdate);
                if !self.paused {
                    self.paused = true;
                    self.events.push(MediaEvent::Pause);
                }
                self.events.push(MediaEvent::Ended);
            }
        }
        // 止まっている時間
        if !self.paused && !self.ended && self.ready < ReadyState::HaveFutureData {
            self.stall_since.get_or_insert(now);
        } else {
            self.stall_since = None;
        }
        if playing && now.saturating_sub(self.last_timeupdate) >= 250 {
            self.last_timeupdate = now;
            self.events.push(MediaEvent::TimeUpdate);
        }
        if ms.serial != self.ms_serial && now.saturating_sub(self.last_progress) >= 350 {
            self.ms_serial = ms.serial;
            self.last_progress = now;
            self.events.push(MediaEvent::Progress);
        }
        self.apply_volume(out);
    }

    /// 時計を進めて、出力の列に音を足す
    fn run_clock(&mut self, ms: &MediaSource, now: u64, queued: Option<usize>, src_ended: bool, duration: i64, out: &mut Tick) {
        let q = queued.map(|q| q as u64);
        let audio_live = self.audio.as_ref().is_some_and(|a| !a.finished()) || !self.marks.is_empty();
        let mut used_audio = false;
        if let (Some(q), true, Some(t)) = (q, audio_live && self.audio.is_some(), ms.audio_track()) {
            let played = self.out_total.saturating_sub(q);
            let drained = self.audio.as_ref().is_some_and(|a| a.finished()) && played >= self.out_total;
            if !drained {
                used_audio = true;
                if let Some(t) = self.mark_time(played)
                    && t > self.time
                {
                    self.time = t;
                }
                while self.marks.len() > 2 && self.marks[1].0 <= played {
                    self.marks.pop_front();
                }
                let target = OUT_RATE as u64 * self.cfg.audio_ahead_ms as u64 / 1000;
                let want = target.saturating_sub(q) as usize;
                let a = self.audio.as_mut().unwrap();
                if want > 0 {
                    let t0 = a.time();
                    let n = a.produce(&t.buf, src_ended, &mut out.pcm, want, self.rate);
                    if n > 0 {
                        if self.marks.back() != Some(&(self.out_total, t0)) {
                            self.marks.push_back((self.out_total, t0));
                        }
                        self.out_total += n as u64;
                        self.marks.push_back((self.out_total, a.time()));
                    }
                }
                self.wall = Some((now, self.time));
            } else {
                self.marks.clear();
            }
        }
        if !used_audio {
            let (wm, wt) = *self.wall.get_or_insert((now, self.time));
            let t = wt + ((now.saturating_sub(wm)) as f64 * 1000.0 * self.rate) as i64;
            if t > self.time {
                self.time = t;
            }
        }
        if src_ended && self.time > duration {
            self.time = duration;
        }
    }

    /// 映像を復号して、time に表示するフレームを出す
    fn run_video(&mut self, ms: &MediaSource, video_time: i64, src_ended: bool, out: &mut Tick) {
        if let (Some(v), Some(t)) = (self.video.as_mut(), ms.video_track()) {
            let p = Params {
                queue: self.cfg.video_queue.max(1),
                lead: self.cfg.video_lead_ms as i64 * 1000,
                late: self.cfg.late_ms as i64 * 1000,
                ended: src_ended,
            };
            v.pump(&t.buf, video_time, self.cfg.max_decode_per_tick, &p);
            if let Some(d) = v.take(video_time) {
                let (sar, matrix, full_range) = match &d.cfg.codec {
                    Codec::Avc { info, .. } => (info.sar, info.matrix, info.full_range),
                    _ => ((1, 1), Matrix::Bt601, false),
                };
                let f = d.frame;
                if (f.width, f.height) != self.video_size {
                    self.video_size = (f.width, f.height);
                    self.sar = sar;
                    self.events.push(MediaEvent::Resize);
                }
                out.frame = Some(VideoFrame {
                    width: f.width,
                    height: f.height,
                    y: f.y,
                    u: f.u,
                    v: f.v,
                    time: us_to_secs(d.pts),
                    matrix,
                    full_range,
                    sar,
                });
            }
        }
    }
}
