//! 動画・音声（HTMLMediaElement / MediaSource / SourceBuffer）
//!
//! 中身は crates/media。ここは JS との橋渡しで、オブジェクトとイベントの順序は js/media.js が持つ。
//! - メディア要素ごとに `media::Player` を 1 つ（最初に触ったときに作る）
//! - MediaSource の実体は、要素につながっている間だけある（外れたら捨てる）
//! - 埋め込み側は画面の更新ごとに `tick` を呼び、返ってきた PCM とフレームを出す

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use engine::NodeId;
use i3engine_js::builtins::{arg, method};
use i3engine_js::{R, Value, Vm};
pub use ::media::{Background, Job};
use ::media::{EndOfStreamError, Error, MediaEvent, MediaSource, Player, PlayerConfig, PlayerError, SourceBufferId, TimeRanges};

use crate::binding::{js_str, node_of, wrap};
use crate::encoding::{bytes_of, dom_error};
use crate::events::{self, Target};
use crate::page;

pub use ::media::{Converter, Filter, Limits, PixelLayout, VideoFrame};

/// 音の出る再生に、利用者の操作が要るか。音を消した動画は、いつでも再生できる
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autoplay {
    Allowed,
    /// この文書が操作を 1 度でも受けたあと。
    /// 同じサイトの前の文書や、出どころが同じ外の文書が受けた操作は、エンジンからは見えない。Chrome のようにそれも数えるアプリは、そのとき Allowed を返す
    AfterActivation,
    /// 操作の直後と、そのとき再生した要素だけ
    Blocked,
}

struct Slot {
    node: NodeId,
    player: Player,
    /// 利用者の操作で再生したか、音を出した
    unlocked: bool,
    /// 仕様の can autoplay flag
    can_autoplay: bool,
    /// つながっている MediaSource の番号
    source: Option<u32>,
}

impl Slot {
    fn playing(&self) -> bool {
        self.source.is_some() && !self.player.paused()
    }
}

#[derive(Default)]
pub(crate) struct State {
    players: Vec<Slot>,
    /// 音声の機器を使っている要素（最初の再生中の要素。なければ、最後に使った要素）
    speaker: Option<NodeId>,
    sources: Vec<Option<Rc<RefCell<MediaSource>>>>,
    /// JS の sourceEvents(番号, [名前, SourceBuffer の番号, ...])
    source_events: Option<Value>,
    /// JS の srcChanged(要素)
    src_changed: Option<Value>,
    limits: Option<Limits>,
    quota: Option<usize>,
}

impl State {
    /// ノードを解放したあと: なくなった要素のプレーヤーを捨てる
    pub(crate) fn forget_dead(&mut self, doc: &engine::Document) {
        if self.players.is_empty() {
            return;
        }
        let mut gone = Vec::new();
        self.players.retain(|s| {
            let keep = doc.is_alive(s.node);
            if !keep {
                gone.extend(s.source);
            }
            keep
        });
        for id in gone {
            self.sources[id as usize] = None;
        }
    }

    /// MediaSource が持つデータのバイト数
    pub(crate) fn memory(&self) -> usize {
        self.sources.iter().flatten().map(|s| s.borrow().memory_used()).sum()
    }

    /// src の変更を知らせる先があるか（メディア要素が 1 度でも使われたか、ではなく JS の準備ができたか）
    pub(crate) fn wants_src(&self) -> bool {
        self.src_changed.is_some()
    }
}

/// 埋め込み側へ: 1 つの要素の、今回出すもの
pub struct Output {
    pub node: NodeId,
    /// 48kHz ステレオ
    pub pcm: Vec<i16>,
    /// 表示が変わったときだけ
    pub frame: Option<VideoFrame>,
    /// 先に音声の出力を止める（シークなど）
    pub stop_audio: bool,
}

/// 対応する解像度などの上限（MediaSource.isTypeSupported の答えが変わる）
pub fn set_limits(vm: &Vm, limits: Limits) {
    page(vm).media.limits = Some(limits);
}

/// MediaSource 1 つが持てるデータの上限（バイト）
pub fn set_quota(vm: &Vm, bytes: usize) {
    page(vm).media.quota = Some(bytes);
}

/// tick を呼ぶ必要があるか（何かがつながっている）
pub fn active(vm: &Vm) -> bool {
    page(vm).media.players.iter().any(|s| s.source.is_some())
}

pub fn has_video_controls(doc: &engine::Document, node: NodeId) -> bool {
    doc.is_html(node, engine::names::VIDEO) && doc.attr(node, engine::names::CONTROLS).is_some()
}

/// ユーザーエージェントが描く動画コントロールの状態。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlState {
    pub time: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub ended: bool,
    pub muted: bool,
}

pub fn control_states(vm: &Vm) -> Vec<(NodeId, ControlState)> {
    let p = page(vm);
    p.media.players.iter()
        .filter(|s| s.source.is_some() && s.player.error().is_none() && has_video_controls(&p.doc, s.node))
        .map(|s| {
            let duration = s.player.duration();
            (s.node, ControlState {
                time: s.player.current_time(),
                duration: (duration.is_finite() && duration > 0.0).then_some(duration),
                paused: s.player.paused(),
                ended: s.player.ended(),
                muted: s.player.muted(),
            })
        })
        .collect()
}

pub enum ControlAction {
    TogglePlayback,
    ToggleMute,
    SeekFraction(f64),
    SeekBy(f64),
}

/// 利用者がコントロールを使った。マウスのように、その入力を `input::pointer_down` に渡していないときは、
/// 文書への操作として数えるように、前に `input::activate` を呼ぶ
pub fn control(vm: &Vm, node: NodeId, action: ControlAction) -> bool {
    let p = page(vm);
    if !has_video_controls(&p.doc, node) {
        return false;
    }
    let Some(s) = p.media.players.iter_mut().find(|s| s.node == node && s.source.is_some()) else { return false };
    let player = &mut s.player;
    if player.error().is_some() {
        return false;
    }
    match action {
        ControlAction::TogglePlayback if player.paused() => {
            s.unlocked = true;
            s.can_autoplay = false;
            player.set_loop(p.doc.attr(node, engine::names::LOOP).is_some());
            player.play();
        }
        ControlAction::TogglePlayback => {
            s.can_autoplay = false;
            player.pause();
        }
        ControlAction::ToggleMute => {
            player.set_muted(!player.muted());
            s.unlocked |= !silent(s);
        }
        ControlAction::SeekFraction(position) => {
            let duration = player.duration();
            if !duration.is_finite() || duration <= 0.0 {
                return false;
            }
            player.seek(position.clamp(0.0, 1.0) * duration);
        }
        ControlAction::SeekBy(delta) => player.seek(player.current_time() + delta),
    }
    true
}

/// 再生を進める。画面の更新ごとに呼ぶ。`audio_queued` は音声の出力待ちの標本数（ステレオ 1 組で 1。機器がなければ None）。
/// 全要素の音とフレームを `put` へ渡してから、イベントを送る（イベントの処理の間に `advance` が続きを出せる）
pub fn tick(vm: &mut Vm, now_ms: u64, audio_queued: Option<usize>, mut put: impl FnMut(Output)) {
    vm.note_stack();
    crate::dom::housekeeping(vm);
    let mut ticked = Vec::new();
    let media = &mut page(vm).media;
    let (last, speaker) = (media.speaker, media.players.iter().find(|s| s.playing()).map(|s| s.node));
    let passed = speaker.is_some() && last.is_some() && speaker != last;
    for s in media.players.iter_mut().filter(|s| s.source.is_some()) {
        let speaks = speaker == Some(s.node);
        let t = s.player.tick(now_ms, audio_queued.filter(|_| speaks).map(|queued| if passed { 0 } else { queued }));
        // 列の音を捨てるのは、いま使う要素だけ（前の要素の残りも捨てる）。いなければ、最後に使った要素
        let stop_audio = if speaks { t.stop_audio || passed } else { t.stop_audio && speaker.is_none() && last == Some(s.node) };
        if !t.pcm.is_empty() || t.frame.is_some() || stop_audio {
            put(Output { node: s.node, pcm: t.pcm, frame: t.frame, stop_audio });
        }
        ticked.push((s.node, s.source, t.events));
    }
    media.speaker = speaker.or(last);
    for (node, source, events) in ticked {
        let p = page(vm);
        let waiting = p.media.players.iter().any(|s| s.node == node && s.can_autoplay && s.player.paused());
        if waiting && events.contains(&MediaEvent::CanPlayThrough) && p.doc.attr(node, engine::names::AUTOPLAY).is_some() && may_play(vm, node) {
            start(vm, node);
        }
        if let Some(id) = source {
            flush_source_events(vm, id);
        }
        for e in events {
            if !page(vm).doc.is_alive(node) {
                break;
            }
            events::fire(vm, Target::Node(node), e.name(), false, false);
            events::checkpoint(vm);
        }
    }
}

/// スクリプトが続けて動いている間に、再生中の音とフレームだけを進める。JS を動かさず、JS のヒープにも触らないので、
/// インタプリタの途中から呼べる。イベントは次の `tick` が出す
pub fn advance(page: &mut crate::Page, now_ms: u64, audio_queued: Option<usize>) -> Vec<Output> {
    let mut out = Vec::new();
    let media = &mut page.media;
    for (i, s) in media.players.iter_mut().filter(|s| s.playing()).enumerate() {
        if i == 0 && *media.speaker.get_or_insert(s.node) != s.node {
            continue; // 音の機器を使う要素が替わった。次の tick が切り替える
        }
        let t = s.player.advance(now_ms, audio_queued.filter(|_| i == 0));
        if !t.pcm.is_empty() || t.frame.is_some() {
            out.push(Output { node: s.node, pcm: t.pcm, frame: t.frame, stop_audio: false });
        }
    }
    out
}

// ---- 補助 ----

fn throw(vm: &mut Vm, e: Error, what: &str) -> Value {
    let (name, msg) = match e {
        Error::InvalidState => ("InvalidStateError", "The object is in an invalid state."),
        Error::NotSupported => ("NotSupportedError", "The type provided is not supported."),
        Error::QuotaExceeded => ("QuotaExceededError", "The SourceBuffer is full, and cannot free space to append additional buffers."),
        Error::NotFound => ("NotFoundError", "The SourceBuffer provided is not contained in this MediaSource."),
        Error::Type => return vm.type_error(&alloc::format!("Failed to execute '{}': The provided value is out of range.", what)),
        Error::Parse(_) => ("InvalidStateError", "The data could not be parsed."),
    };
    dom_error(vm, &alloc::format!("Failed to execute '{}': {}", what, msg), name)
}

fn source(vm: &mut Vm, v: Value) -> R<Rc<RefCell<MediaSource>>> {
    let id = vm.to_number(v)?;
    let s = &page(vm).media.sources;
    if id >= 0.0 {
        if let Some(Some(rc)) = s.get(id as usize) {
            return Ok(rc.clone());
        }
    }
    Err(dom_error(vm, "The MediaSource's readyState is not 'open'.", "InvalidStateError"))
}

fn sb_id(vm: &mut Vm, v: Value) -> R<SourceBufferId> {
    Ok(SourceBufferId(vm.to_number(v)? as u32))
}

/// 要素のプレーヤー（なければ作る）
fn slot(vm: &mut Vm, v: Value) -> R<&'static mut Slot> {
    let Some(node) = node_of(vm, v) else { return Err(vm.type_error("Illegal invocation")) };
    Ok(slot_of(vm, node))
}

/// muted 属性の付け外しの前に呼ぶ。属性が効くのは、要素ができたときだけ
pub(crate) fn muted_will_change(vm: &mut Vm, el: NodeId) {
    let doc = &page(vm).doc;
    if doc.is_html(el, engine::names::VIDEO) || doc.is_html(el, engine::names::AUDIO) {
        slot_of(vm, el);
    }
}

fn slot_of(vm: &mut Vm, node: NodeId) -> &'static mut Slot {
    let p = page(vm);
    let m = &mut p.media;
    let i = match m.players.iter().position(|s| s.node == node) {
        Some(i) => i,
        None => {
            let mut player = Player::new(PlayerConfig { background: p.embedder.background(), ..PlayerConfig::default() });
            if p.doc.attr(node, engine::names::MUTED).is_some() {
                player.set_muted(true);
            }
            m.players.push(Slot { node, player, unlocked: false, can_autoplay: true, source: None });
            m.players.len() - 1
        }
    };
    &mut m.players[i]
}

fn silent(s: &Slot) -> bool {
    s.player.muted() || s.player.volume() == 0.0
}

/// 今の音量で再生してよいか（HTML の allowed to play）
fn may_play(vm: &mut Vm, node: NodeId) -> bool {
    let policy = page(vm).embedder.autoplay();
    let used = match policy {
        Autoplay::Allowed => return true,
        Autoplay::AfterActivation => crate::input::has_been_active(vm),
        Autoplay::Blocked => crate::input::active(vm),
    };
    let video = page(vm).doc.is_html(node, engine::names::VIDEO);
    let s = slot_of(vm, node);
    used || s.unlocked || video && silent(s)
}

/// 再生を始める。直前に may_play を確かめる
fn start(vm: &mut Vm, node: NodeId) {
    let active = crate::input::active(vm);
    let s = slot_of(vm, node);
    s.unlocked |= active;
    s.can_autoplay = false;
    s.player.play();
}

fn ranges(vm: &mut Vm, r: &TimeRanges) -> Value {
    let a = vm.new_array(0);
    vm.roots.push(a);
    for i in 0..r.len() {
        for t in [r.start(i), r.end(i)] {
            let n = vm.number(t.unwrap_or(0.0));
            vm.array_push(a, n);
        }
    }
    vm.roots.pop();
    a
}

/// MediaSource にたまったイベントを JS へ渡す（JS がタスクにして配る）
fn flush_source_events(vm: &mut Vm, id: u32) {
    let m = &page(vm).media;
    let (Some(f), Some(Some(rc))) = (m.source_events, m.sources.get(id as usize)) else { return };
    let ev = rc.borrow_mut().take_events();
    if ev.is_empty() {
        return;
    }
    let a = vm.new_array(0);
    vm.roots.push(a);
    for e in ev {
        let n = vm.intern_str(e.name());
        vm.array_push(a, n);
        let sb = match e {
            ::media::SourceEvent::AddSourceBuffer(s) | ::media::SourceEvent::RemoveSourceBuffer(s) => s.0 as i32,
            _ => -1,
        };
        vm.array_push(a, Value::smi(sb));
    }
    if let Err(e) = vm.call(f, Value::UNDEFINED, &[Value::smi(id as i32), a]) {
        events::report_exception(vm, e);
    }
    vm.roots.pop();
}

/// メディア要素の src が変わった（dom.rs の属性の通り道から）
pub(crate) fn src_changed(vm: &mut Vm, el: NodeId) {
    let Some(f) = page(vm).media.src_changed else { return };
    let w = wrap(vm, el);
    vm.roots.push(w);
    if let Err(e) = vm.call(f, Value::UNDEFINED, &[w]) {
        events::report_exception(vm, e);
    }
    vm.roots.pop();
}

pub(crate) fn start_files(vm: &mut Vm) {
    let p = page(vm);
    if !p.url.starts_with("file:") {
        return;
    }
    let nodes: Vec<_> = p.doc.descendants(p.doc.root()).filter(|&node| {
        p.doc.is_html(node, engine::names::VIDEO) && p.doc.attr(node, engine::names::SRC)
            .filter(|src| !src.trim().is_empty())
            .and_then(|src| crate::reflect::resolve_url(vm, src))
            .is_some_and(|url| url.starts_with("file:"))
    }).collect();
    for node in nodes {
        src_changed(vm, node);
    }
}

// ---- JS から: 種類の判定 ----

fn can_play(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = vm.to_rust_string(arg(args, 0))?;
    Ok(js_str(vm, ::media::can_play_type(&t)))
}

fn type_supported(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = vm.to_rust_string(arg(args, 0))?;
    let ok = match &page(vm).media.limits {
        Some(l) => ::media::is_type_supported_with(&t, l),
        None => ::media::is_type_supported(&t),
    };
    Ok(Value::bool(ok))
}

// ---- JS から: メディア要素 ----

/// meAttach(要素) → 新しい MediaSource の番号
fn me_attach(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    me_detach(vm, Value::UNDEFINED, args)?;
    let mut ms = MediaSource::new();
    let m = &mut page(vm).media;
    if let Some(l) = m.limits {
        ms.set_limits(l);
    }
    if let Some(q) = m.quota {
        ms.set_quota(q);
    }
    attach(vm, arg(args, 0), ms)
}

fn me_load_file(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let url = vm.to_rust_string(arg(args, 1))?;
    let p = page(vm);
    if !p.url.starts_with("file:") || !url.starts_with("file:") {
        return Ok(Value::FALSE);
    }
    let m = &mut p.media;
    let limits = m.limits.unwrap_or_default();
    let quota = m.quota.unwrap_or(::media::DEFAULT_QUOTA);
    let Some(bytes) = p.embedder.read_media_file(&url) else { return Ok(Value::FALSE) };
    let Ok(source) = MediaSource::from_mp4(&bytes, limits, quota) else { return Ok(Value::FALSE) };
    attach(vm, arg(args, 0), source)?;
    Ok(Value::TRUE)
}

fn attach(vm: &mut Vm, el: Value, ms: MediaSource) -> R<Value> {
    let s = slot(vm, el)?;
    let m = &mut page(vm).media;
    let rc = Rc::new(RefCell::new(ms));
    let id = match m.sources.iter().position(|s| s.is_none()) {
        Some(i) => {
            m.sources[i] = Some(rc.clone());
            i
        }
        None => {
            m.sources.push(Some(rc.clone()));
            m.sources.len() - 1
        }
    } as u32;
    s.player.attach(rc);
    s.can_autoplay = true;
    s.source = Some(id);
    Ok(Value::smi(id as i32))
}

/// meDetach(要素): MediaSource を閉じて捨てる。閉じた番号（なければ -1）
fn me_detach(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = slot(vm, arg(args, 0))?;
    let Some(id) = s.source.take() else { return Ok(Value::smi(-1)) };
    s.player.detach();
    flush_source_events(vm, id);
    page(vm).media.sources[id as usize] = None;
    Ok(Value::smi(id as i32))
}

/// meMayPlay(要素) → 再生してよいか
fn me_may_play(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let node = slot(vm, arg(args, 0))?.node;
    Ok(Value::bool(may_play(vm, node)))
}

/// mePlay(要素) → 再生したか。meMayPlay のあとでページのコードが音を出せるので、始める直前にも確かめる
fn me_play(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let node = slot(vm, arg(args, 0))?.node;
    let ok = may_play(vm, node);
    if ok {
        start(vm, node);
    }
    Ok(Value::bool(ok))
}

fn me_pause(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = slot(vm, arg(args, 0))?;
    s.can_autoplay = false;
    s.player.pause();
    Ok(Value::UNDEFINED)
}

/// meGet(要素, 何)
fn me_get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let which = vm.to_number(arg(args, 1))? as u32;
    let p = &slot(vm, arg(args, 0))?.player;
    let v = match which {
        0 => p.current_time(),
        1 => p.duration(),
        2 => return Ok(Value::bool(p.paused())),
        3 => return Ok(Value::bool(p.ended())),
        4 => return Ok(Value::bool(p.seeking())),
        5 => p.ready_state() as u32 as f64,
        6 => p.video_size().0 as f64,
        7 => p.video_size().1 as f64,
        8 => p.error().map_or(0.0, |e| e as u32 as f64),
        9 => p.playback_rate(),
        10 => p.volume(),
        11 => return Ok(Value::bool(p.muted())),
        _ => 0.0,
    };
    Ok(vm.number(v))
}

/// meSet(要素, 何, 値)
fn me_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let which = vm.to_number(arg(args, 1))? as u32;
    let v = arg(args, 2);
    let n = if which <= 10 { vm.to_number(v)? } else { 0.0 };
    let b = vm.to_boolean(v);
    let s = slot(vm, arg(args, 0))?;
    let node = s.node;
    let p = &mut s.player;
    let r = match which {
        0 => {
            p.seek(n);
            Ok(())
        }
        9 => p.set_playback_rate(n),
        10 => p.set_volume(n),
        11 => {
            p.set_muted(b);
            Ok(())
        }
        12 => {
            p.set_loop(b);
            Ok(())
        }
        _ => Ok(()),
    };
    // 音を消して再生を始めた動画は、操作なしで音を出すと止まる
    if matches!(which, 10 | 11) && !p.paused() {
        if may_play(vm, node) {
            let active = crate::input::active(vm);
            let s = slot_of(vm, node);
            s.unlocked |= active && !silent(s);
        } else {
            slot_of(vm, node).player.pause();
        }
    }
    match r {
        Ok(()) => Ok(Value::UNDEFINED),
        Err(PlayerError::IndexSize) => Err(dom_error(vm, "The volume provided is outside the range [0, 1].", "IndexSizeError")),
        Err(PlayerError::NotSupported) => Err(dom_error(vm, "The provided playback rate is not supported.", "NotSupportedError")),
        Err(PlayerError::InvalidState) => Err(dom_error(vm, "The element is in an invalid state.", "InvalidStateError")),
    }
}

/// meRanges(要素, 0 buffered / 1 seekable) → [開始, 終わり, ...]
fn me_ranges(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let which = vm.to_number(arg(args, 1))? as u32;
    let p = &slot(vm, arg(args, 0))?.player;
    let r = if which == 0 { p.buffered() } else { p.seekable() };
    Ok(ranges(vm, &r))
}

fn me_quality(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let q = slot(vm, arg(args, 0))?.player.quality();
    let a = vm.new_array(0);
    vm.roots.push(a);
    for n in [q.total_video_frames, q.dropped_video_frames, q.corrupted_video_frames] {
        let v = vm.number(n as f64);
        vm.array_push(a, v);
    }
    vm.roots.pop();
    Ok(a)
}

// ---- JS から: MediaSource / SourceBuffer（最初の引数は MediaSource の番号） ----

fn ms_state(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Ok(rc) = source(vm, arg(args, 0)) else { return Ok(Value::smi(0)) };
    let s = rc.borrow().ready_state();
    done(vm, arg(args, 0), Ok(()), "")?;
    Ok(Value::smi(s as i32))
}

fn ms_duration(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Ok(rc) = source(vm, arg(args, 0)) else { return Ok(vm.number(f64::NAN)) };
    let d = rc.borrow().duration();
    Ok(vm.number(d))
}

fn done(vm: &mut Vm, id: Value, r: Result<(), Error>, what: &str) -> R<Value> {
    if let Ok(n) = vm.to_number(id) {
        flush_source_events(vm, n as u32);
    }
    match r {
        Ok(()) => Ok(Value::UNDEFINED),
        Err(e) => Err(throw(vm, e, what)),
    }
}

fn ms_set_duration(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let d = vm.to_number(arg(args, 1))?;
    let r = rc.borrow_mut().set_duration(d);
    done(vm, arg(args, 0), r, "duration")
}

fn ms_add(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let mime = vm.to_rust_string(arg(args, 1))?;
    let r = rc.borrow_mut().add_source_buffer(&mime);
    match r {
        Ok(id) => {
            done(vm, arg(args, 0), Ok(()), "addSourceBuffer")?;
            Ok(Value::smi(id.0 as i32))
        }
        Err(e) => Err(throw(vm, e, "addSourceBuffer' on 'MediaSource")),
    }
}

fn ms_remove_buffer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let r = rc.borrow_mut().remove_source_buffer(sb);
    done(vm, arg(args, 0), r, "removeSourceBuffer' on 'MediaSource")
}

/// msEnd(番号, 0 なし / 1 network / 2 decode)
fn ms_end(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let e = match vm.to_number(arg(args, 1))? as u32 {
        1 => Some(EndOfStreamError::Network),
        2 => Some(EndOfStreamError::Decode),
        _ => None,
    };
    let r = rc.borrow_mut().end_of_stream(e);
    done(vm, arg(args, 0), r, "endOfStream' on 'MediaSource")
}

/// msAppend(番号, SourceBuffer, データ) → 解析できたか（false なら JS が error を出す）
fn ms_append(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let Some(data) = bytes_of(vm, arg(args, 2)) else {
        return Err(vm.type_error("Failed to execute 'appendBuffer' on 'SourceBuffer': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'."));
    };
    // この間は JS のヒープを確保しない（data は次の確保まで有効）
    let r = rc.borrow_mut().append(sb, data);
    match r {
        Err(Error::Parse(_)) => {
            done(vm, arg(args, 0), Ok(()), "")?;
            Ok(Value::FALSE)
        }
        r => {
            done(vm, arg(args, 0), r, "appendBuffer' on 'SourceBuffer")?;
            Ok(Value::TRUE)
        }
    }
}

fn ms_remove(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let (s, e) = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 3))?);
    let r = rc.borrow_mut().remove(sb, s, e);
    done(vm, arg(args, 0), r, "remove' on 'SourceBuffer")
}

fn ms_abort(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let r = rc.borrow_mut().abort(sb);
    done(vm, arg(args, 0), r, "abort' on 'SourceBuffer")
}

fn ms_buffered(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let r = rc.borrow().buffered_us(sb);
    Ok(ranges(vm, &r))
}

/// msSet(番号, SourceBuffer, 0 timestampOffset / 1 appendWindowStart / 2 appendWindowEnd / 3 mode（sequence なら真）, 値)
fn ms_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let which = vm.to_number(arg(args, 2))? as u32;
    let v = arg(args, 3);
    let r = match which {
        0 => {
            let n = vm.to_number(v)?;
            rc.borrow_mut().set_timestamp_offset(sb, n)
        }
        1 => {
            let n = vm.to_number(v)?;
            rc.borrow_mut().set_append_window_start(sb, n)
        }
        2 => {
            let n = vm.to_number(v)?;
            rc.borrow_mut().set_append_window_end(sb, n)
        }
        _ => {
            let b = vm.to_boolean(v);
            rc.borrow_mut().set_mode(sb, b)
        }
    };
    done(vm, arg(args, 0), r, "SourceBuffer")
}

/// msGet(番号, SourceBuffer, 0 timestampOffset / 1 appendWindowStart / 2 appendWindowEnd)
fn ms_get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rc = source(vm, arg(args, 0))?;
    let sb = sb_id(vm, arg(args, 1))?;
    let which = vm.to_number(arg(args, 2))? as u32;
    let v = {
        let ms = rc.borrow();
        match ms.source_buffer(sb) {
            None => 0.0,
            Some(b) => match which {
                0 => b.timestamp_offset(),
                1 => b.append_window_start(),
                _ => b.append_window_end(),
            },
        }
    };
    Ok(vm.number(v))
}

fn set_hooks(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (a, b) = (arg(args, 0), arg(args, 1));
    vm.persistent.push(a);
    vm.persistent.push(b);
    let m = &mut page(vm).media;
    m.source_events = Some(a);
    m.src_changed = Some(b);
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    let list: &[(&str, u32, fn(&mut Vm, Value, &[Value]) -> R<Value>)] = &[
        ("mediaCanPlay", 1, can_play),
        ("mediaSupported", 1, type_supported),
        ("mediaHooks", 2, set_hooks),
        ("meAttach", 1, me_attach),
        ("meLoadFile", 2, me_load_file),
        ("meDetach", 1, me_detach),
        ("meMayPlay", 1, me_may_play),
        ("mePlay", 1, me_play),
        ("mePause", 1, me_pause),
        ("meGet", 2, me_get),
        ("meSet", 3, me_set),
        ("meRanges", 2, me_ranges),
        ("meQuality", 1, me_quality),
        ("msState", 1, ms_state),
        ("msDuration", 1, ms_duration),
        ("msSetDuration", 2, ms_set_duration),
        ("msAdd", 2, ms_add),
        ("msRemoveBuffer", 2, ms_remove_buffer),
        ("msEnd", 2, ms_end),
        ("msAppend", 3, ms_append),
        ("msRemove", 4, ms_remove),
        ("msAbort", 2, ms_abort),
        ("msBuffered", 2, ms_buffered),
        ("msSet", 4, ms_set),
        ("msGet", 3, ms_get),
    ];
    for &(name, len, f) in list {
        method(vm, n, name, len, f);
    }
    let _ = String::new();
}
