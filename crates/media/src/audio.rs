//! 音声の流れ: トラックバッファ → AAC 復号 → ステレオ化 → 48kHz へ変換
use crate::resample::{Resampler, step};
use crate::time::SEC;
use crate::track::{Codec, Config, Frame, GopRef, TrackBuffer};
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec::Vec;

/// これより短い隙間は無音で埋める
const MAX_FILL: i64 = SEC / 2;
/// これより小さいずれは無視する
const TOL: i64 = 2000;

pub(crate) struct AudioPipe {
    dec: Option<aac::Decoder>,
    cfg: Option<Rc<Config>>,
    cur: Option<GopRef>,
    idx: usize,
    /// 復号の前に流して捨てる標本（重ね合わせを整える）
    preroll: Option<Arc<[u8]>>,
    /// 次に変換器へ入れる標本の時刻
    next_us: i64,
    rs: Resampler,
    in_rate: u32,
    /// 変換器の通し番号 0 の時刻
    anchor_us: i64,
    pcm: Vec<i16>,
    /// 終わりを延ばした（これ以上入れない）
    padded: bool,
    pub errors: u64,
    pub fatal: bool,
}

pub(crate) enum Avail {
    Frame(Frame),
    /// まだ来ていない
    Wait,
    /// これ以上ない
    End,
}

impl AudioPipe {
    pub fn new() -> Self {
        AudioPipe {
            dec: None,
            cfg: None,
            cur: None,
            idx: 0,
            preroll: None,
            next_us: 0,
            rs: Resampler::new(),
            in_rate: 0,
            anchor_us: 0,
            pcm: Vec::new(),
            padded: false,
            errors: 0,
            fatal: false,
        }
    }

    /// t から出し直す
    pub fn seek(&mut self, t: i64, tb: &TrackBuffer) {
        self.next_us = t;
        self.anchor_us = t;
        self.rs.reset();
        self.padded = false;
        self.preroll = None;
        if let Some(d) = &mut self.dec {
            d.reset();
        }
        // 遠く先の GOP は取らない（t のデータが後から来たら、そこから探し直す）
        self.cur = tb.gop_for(t).filter(|g| g.borrow().start <= t + MAX_FILL);
        self.idx = 0;
        if let Some(g) = &self.cur {
            let g = g.borrow();
            self.idx = g.frames.iter().position(|f| f.end() > t).unwrap_or(g.frames.len());
            if self.idx > 0 {
                self.preroll = Some(g.frames[self.idx - 1].data.clone());
            } else if let Some(p) = g.frames.first().and_then(|f| f.preroll.clone()) {
                self.preroll = Some(p);
            } else if let Some(first) = g.frames.first() {
                // 前の GOP の最後の標本
                let prev = tb.gop_for(first.pts - 1);
                if let Some(p) = prev
                    && !Rc::ptr_eq(&p, self.cur.as_ref().unwrap())
                    && let Some(l) = p.borrow().frames.last()
                    && (l.end() - first.pts).abs() <= TOL
                {
                    self.preroll = Some(l.data.clone());
                }
            }
        }
    }

    /// 次の標本
    fn next(&mut self, tb: &TrackBuffer, ended: bool) -> Avail {
        loop {
            let Some(cur) = self.cur.clone() else {
                match tb.gop_for(self.next_us) {
                    Some(g) if g.borrow().start <= self.next_us + MAX_FILL => {
                        let t = self.next_us;
                        self.idx = g.borrow().frames.iter().position(|f| f.end() > t).unwrap_or(0);
                        self.cur = Some(g);
                        continue;
                    }
                    Some(_) => return Avail::Wait,
                    None => return if ended { Avail::End } else { Avail::Wait },
                }
            };
            if cur.borrow().replaced {
                let succ = tb.successor(&cur.borrow());
                match succ {
                    Some(s) => self.cur = Some(s),
                    None => {
                        // 置き換わった。今の時刻から探し直す
                        self.cur = None;
                        continue;
                    }
                }
                continue;
            }
            let g = cur.borrow();
            if self.idx < g.frames.len() {
                let f = g.frames[self.idx].clone();
                self.idx += 1;
                if f.end() <= self.next_us - TOL {
                    continue;
                }
                return Avail::Frame(f);
            }
            if tb.is_growing(&cur) && !ended {
                return Avail::Wait;
            }
            let key = g.key_pts;
            drop(g);
            match tb.next_gop(key) {
                Some(n) if n.borrow().start <= self.next_us + MAX_FILL => {
                    self.cur = Some(n);
                    self.idx = 0;
                }
                Some(_) => return Avail::Wait,
                None => return if ended { Avail::End } else { Avail::Wait },
            }
        }
    }

    fn ensure_decoder(&mut self, cfg: &Rc<Config>) -> bool {
        if self.cfg.as_ref().is_some_and(|c| Rc::ptr_eq(c, cfg)) && self.dec.is_some() {
            return true;
        }
        let Codec::Aac { asc } = &cfg.codec else { return false };
        match aac::Decoder::new(asc) {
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

    fn decode_into(&mut self, f: &Frame) -> bool {
        self.decode_raw(&f.data)
    }

    fn decode_raw(&mut self, data: &[u8]) -> bool {
        let d = self.dec.as_mut().unwrap();
        self.pcm.clear();
        if d.decode(data, &mut self.pcm).is_err() {
            self.errors += 1;
            self.pcm.clear();
            self.pcm.resize(d.frame_len() * d.channels(), 0);
            return false;
        }
        true
    }

    /// 復号した 1 フレームをステレオにして変換器に入れる
    fn feed(&mut self, f: &Frame) {
        let d = self.dec.as_ref().unwrap();
        let ch = d.channels().max(1);
        let n = self.pcm.len() / ch;
        // HE-AAC の周波数は、復号して初めて分かることがある
        let rate = d.sample_rate();
        if rate != self.in_rate {
            // 周波数が変わったら、今の時刻から数え直す
            self.anchor_us = self.next_us;
            self.rs.reset();
            self.in_rate = rate;
        }
        if n == 0 || self.in_rate == 0 {
            return;
        }
        let rate = self.in_rate as i64;
        let start = f.pts;
        // 隙間は無音で埋める。長すぎる隙間は時刻を飛ばす
        if start > self.next_us + TOL {
            if start - self.next_us > MAX_FILL {
                self.anchor_us += start - self.next_us;
            } else {
                let gap = ((start - self.next_us) as i128 * rate as i128 / SEC as i128) as usize;
                for _ in 0..gap {
                    self.rs.push([0, 0]);
                }
            }
            self.next_us = start;
        }
        // 重なり・append window で切られた分は捨てる
        let from = self.next_us.max(start + f.trim);
        // 時刻はマイクロ秒に切り捨ててあるので、標本の数は四捨五入で求める
        let skip = if from > start {
            (((from - start) as i128 * rate as i128 + SEC as i128 / 2) / SEC as i128) as usize
        } else {
            0
        };
        for i in skip.min(n)..n {
            let s = &self.pcm[i * ch..i * ch + ch];
            self.rs.push(to_stereo(s));
        }
        // 変換器の通し番号から時刻を決め直す（丸めの積み重ねを避ける）
        let fed = self.rs.pushed();
        self.next_us = self.anchor_us + (fed as i128 * SEC as i128 / rate as i128) as i64;
    }

    /// 出力の通し番号（32.32）の時刻
    pub fn time_at(&self, pos: u64) -> i64 {
        if self.in_rate == 0 {
            return self.anchor_us;
        }
        self.anchor_us + ((pos as u128 * SEC as u128 / self.in_rate as u128) >> 32) as i64
    }

    /// 次に出す標本の時刻
    pub fn time(&self) -> i64 {
        self.time_at(self.rs.position())
    }

    /// 最大 `max` 標本（48kHz ステレオ）を `out` に足す。出した数を返す
    pub fn produce(&mut self, tb: &TrackBuffer, ended: bool, out: &mut Vec<i16>, max: usize, rate: f64) -> usize {
        let mut n = 0;
        let mut guard = 0;
        while n < max && !self.fatal {
            if self.in_rate != 0 {
                n += self.rs.run(out, max - n, step(self.in_rate, rate));
                if n >= max {
                    break;
                }
            }
            if self.padded {
                break;
            }
            guard += 1;
            if guard > 4096 {
                break;
            }
            match self.next(tb, ended) {
                Avail::Frame(f) => {
                    let cfg = { self.cur.as_ref().unwrap().borrow().config.clone() };
                    if !self.ensure_decoder(&cfg) {
                        break;
                    }
                    if let Some(p) = self.preroll.take() {
                        self.decode_raw(&p);
                    }
                    self.decode_into(&f);
                    self.feed(&f);
                }
                Avail::Wait => break,
                Avail::End => {
                    self.rs.pad_end();
                    self.padded = true;
                }
            }
        }
        n
    }

    /// これ以上出せない（終わりまで出した）
    pub fn finished(&self) -> bool {
        self.padded
    }
}

/// 1 標本の全チャンネル → ステレオ（AAC の並び: C L R Ls Rs LFE …）
fn to_stereo(s: &[i16]) -> [i16; 2] {
    match s.len() {
        1 => [s[0], s[0]],
        2 => [s[0], s[1]],
        n => {
            // 中央・後ろを 0.707 で混ぜ、全体を下げて割れないようにする
            let c = s[0] as i32;
            let (mut l, mut r) = (s[1] as i32 * 2 + c * 1414 / 1000, s[2] as i32 * 2 + c * 1414 / 1000);
            let mut k = 3;
            while k + 1 < n && k < 7 {
                l += s[k] as i32 * 1414 / 1000;
                r += s[k + 1] as i32 * 1414 / 1000;
                k += 2;
            }
            let div = if n > 3 { 5 } else { 4 };
            [(l * 2 / (div * 2)).clamp(-32768, 32767) as i16, (r * 2 / (div * 2)).clamp(-32768, 32767) as i16]
        }
    }
}
