//! 映像の流れ: トラックバッファ → H.264 復号 → 表示待ちの列
use crate::time::SEC;
use crate::track::{Codec, Config, GopRef, TrackBuffer};
use alloc::collections::VecDeque;
use alloc::rc::Rc;

/// 復号済みで表示を待つフレーム
pub(crate) struct Decoded {
    pub frame: h264::Frame,
    pub pts: i64,
    pub end: i64,
    pub cfg: Rc<Config>,
}

pub(crate) struct VideoPipe {
    dec: Option<h264::Decoder>,
    cfg: Option<Rc<Config>>,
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
    pub fn new() -> Self {
        VideoPipe {
            dec: None,
            cfg: None,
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

    /// t の直前のキーフレームから出し直す
    pub fn seek(&mut self, t: i64, tb: &TrackBuffer) {
        if let Some(d) = &mut self.dec {
            d.reset();
        }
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
        if self.cfg.as_ref().is_some_and(|c| Rc::ptr_eq(c, cfg)) && self.dec.is_some() {
            return true;
        }
        // 前の設定で復号したものを出し切る
        if let Some(d) = &mut self.dec {
            d.flush();
            self.collect();
        }
        let Codec::Avc { avcc, .. } = &cfg.codec else { return false };
        match h264::Decoder::from_avcc(avcc) {
            Ok(d) => {
                self.dec = Some(d);
                self.cfg = Some(cfg.clone());
                true
            }
            Err(_) => {
                self.fatal = true;
                false
            }
        }
    }

    /// 復号器から出てきたフレームを列に入れる
    fn collect(&mut self) {
        let Some(d) = &mut self.dec else { return };
        let Some(cfg) = self.cfg.clone() else { return };
        while let Some(f) = d.next_frame() {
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
            self.queue.push_back(Decoded { frame: f, pts, end, cfg: cfg.clone() });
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
                    if let Some(d) = &mut self.dec {
                        d.reset();
                    }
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
            if let Some(d) = &mut self.dec {
                d.flush();
            }
            self.collect();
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
        if let Some(d) = &mut self.dec {
            d.reset();
        }
        self.fed.clear();
        self.cur = Some(t);
        self.idx = 0;
        self.flushed = false;
    }

    /// 列が足りるまで復号する。復号した数を返す
    pub fn pump(&mut self, tb: &TrackBuffer, now: i64, budget: usize, p: &Params) -> usize {
        let mut used = 0;
        let mut guard = 0;
        while !self.fatal && used < budget {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            if self.queue.len() >= p.queue {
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
            let d = self.dec.as_mut().unwrap();
            if d.decode_sample(&f.data, f.pts).is_err() {
                self.errors += 1;
                self.errors_in_row += 1;
                if self.errors_in_row > 60 {
                    self.fatal = true;
                }
            }
            self.decoded += 1;
            used += 1;
            self.collect();
        }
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
        self.flushed && self.shown.is_some()
    }
}
