//! 映像の流れ: トラックバッファ → H.264 復号 → 表示待ちの列
use crate::time::SEC;
use crate::track::{Codec, Config, GopRef, TrackBuffer};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

pub type Job = Box<dyn FnOnce() + Send>;
/// 仕事を別のスレッドで動かす関数。頼んだ順に動かす
pub type Background = fn(Job);

/// 復号器への頼み
enum Step {
    /// avcC で復号器を作り直す
    Open(Vec<u8>),
    Sample(Arc<[u8]>, i64),
    Flush,
    Reset,
}

/// 復号器から出てきたもの
enum Out {
    Frame(h264::Frame),
    /// 次の設定（VideoPipe::opening）のフレームに変わる
    Opened,
    Error,
    Fatal,
}

/// 復号器と、続けてする頼み
struct Work {
    dec: Option<h264::Decoder>,
    steps: Vec<Step>,
    out: Vec<Out>,
}

impl Work {
    /// skip が立ったら、残りは復号しない
    fn run(&mut self, skip: &AtomicBool) {
        for step in core::mem::take(&mut self.steps) {
            match step {
                Step::Sample(..) | Step::Flush if skip.load(Ordering::Relaxed) => continue,
                Step::Open(avcc) => {
                    self.dec = h264::Decoder::from_avcc(&avcc).ok();
                    self.out.push(if self.dec.is_some() { Out::Opened } else { Out::Fatal });
                }
                Step::Sample(data, pts) => {
                    if self.dec.as_mut().is_some_and(|d| d.decode_sample(&data, pts).is_err()) {
                        self.out.push(Out::Error);
                    }
                }
                Step::Flush => {
                    if let Some(d) = &mut self.dec {
                        d.flush();
                    }
                }
                Step::Reset => {
                    if let Some(d) = &mut self.dec {
                        d.reset();
                    }
                }
            }
            while let Some(f) = self.dec.as_mut().and_then(h264::Decoder::next_frame) {
                self.out.push(Out::Frame(f));
            }
        }
    }
}

/// 別のスレッドに渡した Work。始まるまでは todo に、終わったら done にある
#[derive(Default)]
struct Away {
    todo: Slot,
    done: Slot,
    /// 結果が要らなくなった
    skip: AtomicBool,
}

impl Away {
    fn run(&self) {
        if let Some(mut work) = self.todo.take() {
            work.run(&self.skip);
            self.done.put(work);
        }
    }
}

#[derive(Default)]
struct Slot(AtomicPtr<Work>);

impl Slot {
    fn put(&self, work: Box<Work>) {
        self.0.store(Box::into_raw(work), Ordering::Release);
    }

    fn take(&self) -> Option<Box<Work>> {
        let work = self.0.swap(core::ptr::null_mut(), Ordering::Acquire);
        // SAFETY: put が入れたもの。取り出せるのは 1 度だけ
        (!work.is_null()).then(|| unsafe { Box::from_raw(work) })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.take();
    }
}

/// 復号済みで表示を待つフレーム
pub(crate) struct Decoded {
    pub frame: h264::Frame,
    pub pts: i64,
    pub end: i64,
    pub cfg: Rc<Config>,
}

pub(crate) struct VideoPipe {
    /// 復号器と、まだしていない頼み。別のスレッドで復号している間は None
    work: Option<Box<Work>>,
    away: Option<Arc<Away>>,
    background: Option<Background>,
    /// away の結果は、シークの前のもの
    stale: bool,
    /// 最後に頼んだ設定
    cfg: Option<Rc<Config>>,
    /// 出てくるフレームの設定（先頭）と、その後に頼んだ設定
    opening: VecDeque<Rc<Config>>,
    /// 復号器を 1 度は作った
    opened: bool,
    cur: Option<GopRef>,
    idx: usize,
    /// 渡した標本の (pts, 終わり)
    fed: VecDeque<(i64, i64)>,
    pub queue: VecDeque<Decoded>,
    /// これより前に終わるフレームは出さない（シーク）
    discard_before: i64,
    /// 今の GOP の最後まで渡して flush した
    flushed: bool,
    /// 最後に表示したフレームの (pts, 終わり)
    pub shown: Option<(i64, i64)>,
    errors_in_row: u32,
    pub fatal: bool,
    pub decoded: u64,
    pub dropped: u64,
    pub errors: u64,
}

pub(crate) struct Params {
    /// 表示待ちの列の長さ
    pub queue: usize,
    /// 再生位置よりどれだけ先まで復号しておくか
    pub lead: i64,
    /// 参照フレームがこれ以上遅れたら次のキーフレームへ飛ぶ
    pub late: i64,
    /// これ以上データが来ない（endOfStream 済み）
    pub ended: bool,
}

impl VideoPipe {
    pub fn new(background: Option<Background>) -> Self {
        VideoPipe {
            work: Some(Box::new(Work { dec: None, steps: Vec::new(), out: Vec::new() })),
            away: None,
            background,
            stale: false,
            cfg: None,
            opening: VecDeque::new(),
            opened: false,
            cur: None,
            idx: 0,
            fed: VecDeque::new(),
            queue: VecDeque::new(),
            discard_before: i64::MIN,
            flushed: false,
            shown: None,
            errors_in_row: 0,
            fatal: false,
            decoded: 0,
            dropped: 0,
            errors: 0,
        }
    }

    /// 復号器に頼む。別のスレッドに出さないなら、すぐにする
    fn ask(&mut self, step: Step) {
        let Some(work) = &mut self.work else { return };
        work.steps.push(step);
        if self.background.is_none() {
            work.run(&AtomicBool::new(false));
            self.collect();
        }
    }

    /// 頼みを別のスレッドに渡す
    fn send(&mut self) {
        let Some(background) = self.background else { return };
        let Some(work) = self.work.take_if(|work| !work.steps.is_empty()) else { return };
        let away = Arc::new(Away::default());
        away.todo.put(work);
        self.away = Some(away.clone());
        background(Box::new(move || away.run()));
    }

    /// 別のスレッドから戻っていれば、結果を受け取る。まだなら false
    fn receive(&mut self) -> bool {
        let Some(away) = &self.away else { return true };
        let Some(work) = away.done.take() else { return false };
        self.away = None;
        self.work = Some(work);
        self.collect();
        if core::mem::take(&mut self.stale) {
            self.ask(Step::Reset);
        }
        true
    }

    /// t の直前のキーフレームから出し直す
    pub fn seek(&mut self, t: i64, tb: &TrackBuffer) {
        if let Some(away) = &self.away {
            away.skip.store(true, Ordering::Relaxed);
            self.stale = true;
        }
        self.ask(Step::Reset);
        self.queue.clear();
        self.fed.clear();
        self.shown = None;
        self.flushed = false;
        self.discard_before = t;
        // 遠く先の GOP は取らない（t のデータが後から来たら、そこから探し直す）
        self.cur = tb.gop_for(t).filter(|g| g.borrow().start <= t + SEC / 2);
        self.idx = 0;
    }

    fn ensure_decoder(&mut self, cfg: &Rc<Config>) -> bool {
        if self.cfg.as_ref().is_some_and(|c| Rc::ptr_eq(c, cfg)) {
            return true;
        }
        let Codec::Avc { avcc, .. } = &cfg.codec else { return false };
        // 前の設定で復号したものを出し切る
        self.ask(Step::Flush);
        self.cfg = Some(cfg.clone());
        self.opening.push_back(cfg.clone());
        self.ask(Step::Open(avcc.clone()));
        !self.fatal
    }

    /// 復号器から出てきたフレームを列に入れる
    fn collect(&mut self) {
        let Some(work) = &mut self.work else { return };
        for out in core::mem::take(&mut work.out) {
            let f = match out {
                Out::Frame(_) if self.stale => continue,
                Out::Frame(f) => f,
                Out::Opened => {
                    // 初めの設定より前に出てくるフレームはない
                    if core::mem::replace(&mut self.opened, true) {
                        self.opening.pop_front();
                    }
                    continue;
                }
                Out::Error => {
                    self.errors += 1;
                    self.errors_in_row += 1;
                    self.fatal |= self.errors_in_row > 60;
                    continue;
                }
                Out::Fatal => {
                    self.fatal = true;
                    continue;
                }
            };
            let Some(cfg) = self.opening.front().cloned() else { continue };
            let pts = f.pts;
            let end = match self.fed.iter().position(|e| e.0 == pts) {
                Some(i) => self.fed.remove(i).unwrap().1,
                None => pts + SEC / 30,
            };
            self.errors_in_row = 0;
            if end <= self.discard_before {
                continue;
            }
            // 飛んだあとに出てきた古いものは捨てる
            if self.queue.back().is_some_and(|b| b.pts >= pts) || self.shown.is_some_and(|s| s.0 >= pts) {
                continue;
            }
            self.queue.push_back(Decoded { frame: f, pts, end, cfg });
        }
        while self.fed.len() > 64 {
            self.fed.pop_front();
        }
    }

    /// 次の GOP に移る。移れなければ false
    fn advance(&mut self, tb: &TrackBuffer, now: i64, ended: bool) -> bool {
        let Some(cur) = self.cur.clone() else {
            let t = now.max(self.discard_before);
            match tb.gop_for(t) {
                Some(g) if g.borrow().start <= t + SEC / 2 => {
                    self.cur = Some(g);
                    self.idx = 0;
                    self.flushed = false;
                    self.ask(Step::Reset);
                    return true;
                }
                _ => return false,
            }
        };
        if cur.borrow().replaced
            && let Some(s) = tb.successor(&cur.borrow())
        {
            self.cur = Some(s);
            return true;
        }
        let (len, key, end) = {
            let g = cur.borrow();
            (g.frames.len(), g.key_pts, g.end)
        };
        if self.idx < len {
            return true;
        }
        if tb.is_growing(&cur) && !ended {
            return false;
        }
        match tb.next_gop(key) {
            Some(n) => {
                let (nstart, same) = {
                    let g = n.borrow();
                    (g.start, self.cfg.as_ref().is_some_and(|c| Rc::ptr_eq(c, &g.config)))
                };
                // 続いている GOP か、もう再生位置が隙間を越えている
                let contiguous = nstart <= end + tb.max_dur.max(SEC / 100);
                if contiguous || now + SEC / 10 >= nstart {
                    if !contiguous || !same {
                        self.flush();
                    }
                    self.cur = Some(n);
                    self.idx = 0;
                    self.flushed = false;
                    return true;
                }
                self.flush();
                false
            }
            None => {
                self.flush();
                false
            }
        }
    }

    fn flush(&mut self) {
        if !self.flushed {
            self.flushed = true;
            self.ask(Step::Flush);
        }
    }

    /// 遅れているとき、t より前の最後のキーフレームか次のキーフレームへ飛ぶ
    fn jump(&mut self, tb: &TrackBuffer, now: i64) {
        let Some(cur) = self.cur.clone() else { return };
        let key = cur.borrow().key_pts;
        let target = match tb.gop_for(now) {
            Some(g) if g.borrow().key_pts > key && g.borrow().key_pts <= now => Some(g),
            _ => tb.next_gop(key),
        };
        let Some(t) = target else { return };
        let skipped = cur.borrow().frames.len().saturating_sub(self.idx);
        self.dropped += skipped as u64;
        self.ask(Step::Reset);
        self.cur = Some(t);
        self.idx = 0;
        self.flushed = false;
    }

    /// 列が足りるまで復号する。復号した数を返す
    pub fn pump(&mut self, tb: &TrackBuffer, now: i64, budget: usize, p: &Params) -> usize {
        if !self.receive() {
            return 0;
        }
        let mut used = 0;
        let mut guard = 0;
        while !self.fatal && used < budget {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            // 別のスレッドに出すときは、頼んだ分がまだ列にない
            let asked = if self.background.is_some() { used } else { 0 };
            if self.queue.len() + asked >= p.queue {
                break;
            }
            if self.queue.back().is_some_and(|b| b.pts > now + p.lead) {
                break;
            }
            if !self.advance(tb, now, p.ended) {
                break;
            }
            let cur = self.cur.clone().unwrap();
            let f = {
                let g = cur.borrow();
                if self.idx >= g.frames.len() {
                    continue;
                }
                g.frames[self.idx].clone()
            };
            let target = now.max(self.discard_before);
            // 表示に間に合わない参照されないフレームは復号しない
            if f.disposable && f.end() <= target {
                if f.end() <= self.discard_before {
                    // シークの途中（数えない）
                } else {
                    self.dropped += 1;
                }
                self.idx += 1;
                continue;
            }
            // 参照フレームも大きく遅れているなら飛ぶ
            if !f.key && f.end() + p.late < now && self.discard_before < now - p.late {
                self.jump(tb, now);
                continue;
            }
            let cfg = cur.borrow().config.clone();
            if !self.ensure_decoder(&cfg) {
                break;
            }
            self.idx += 1;
            self.fed.push_back((f.pts, f.end()));
            self.ask(Step::Sample(f.data, f.pts));
            self.decoded += 1;
            used += 1;
        }
        self.send();
        used
    }

    /// 今表示すべきフレーム（前と変わったときだけ）
    pub fn take(&mut self, now: i64) -> Option<Decoded> {
        while self.queue.len() >= 2 && self.queue[1].pts <= now {
            self.queue.pop_front();
            self.dropped += 1;
        }
        if self.queue.front()?.pts > now {
            return None;
        }
        let f = self.queue.pop_front()?;
        self.shown = Some((f.pts, f.end));
        Some(f)
    }

    /// t のフレームを出せる状態か（シークの完了の判定）
    pub fn ready_at(&self, t: i64) -> bool {
        if self.fatal {
            return true;
        }
        if self.shown.is_some_and(|(s, e)| s <= t && t < e) {
            return true;
        }
        if self.queue.iter().any(|f| f.pts > t || f.end > t) {
            return true;
        }
        // データの終わりまで出し切った
        self.flushed && self.away.is_none() && self.shown.is_some()
    }
}

impl Drop for VideoPipe {
    fn drop(&mut self) {
        if let Some(away) = &self.away {
            away.skip.store(true, Ordering::Relaxed);
            away.todo.take(); // まだ始まっていなければ、データをすぐに放す
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static HELD: Mutex<Vec<Job>> = Mutex::new(Vec::new());

    /// 捨てた動画の、まだ始まっていない仕事は、標本のデータを持ち続けない
    #[test]
    fn drop_frees_waiting_samples() {
        let mut pipe = VideoPipe::new(Some(|job| HELD.lock().unwrap().push(job)));
        let data: Arc<[u8]> = Arc::from([0u8; 4]);
        pipe.ask(Step::Sample(data.clone(), 0));
        pipe.send();
        assert_eq!(Arc::strong_count(&data), 2);
        drop(pipe);
        assert_eq!(Arc::strong_count(&data), 1);
        for job in HELD.lock().unwrap().drain(..) {
            job();
        }
    }

    /// 結果が要らなくなったら、残りの標本を復号しない
    #[test]
    fn skip_leaves_samples() {
        let run = |skip| {
            let sample = || Step::Sample(Arc::from([0, 0, 0, 9]), 0); // 長さが足りないので、復号するとエラーになる
            let open = Step::Open(Vec::from([1, 66, 0, 30, 0xff, 0xe0, 0]));
            let mut work = Work { dec: None, steps: Vec::from([open, sample(), sample()]), out: Vec::new() };
            work.run(&AtomicBool::new(skip));
            assert!(work.steps.is_empty());
            work.out
        };
        assert!(matches!(run(false)[..], [Out::Opened, Out::Error, Out::Error]));
        assert!(matches!(run(true)[..], [Out::Opened]));
    }
}
