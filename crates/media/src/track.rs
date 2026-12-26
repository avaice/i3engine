//! トラックバッファ。符号化されたままの標本を、キーフレーム単位（GOP）で表示時刻順に持つ
use crate::avc::AvcInfo;
use crate::time::{SEC, TimeRanges};
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::RefCell;

/// 標本 1 つあたりの管理の大きさ（上限の計算用。Rc・Vec・割り当ての余り）
pub const FRAME_OVERHEAD: usize = 64;
/// 音声は全部がキーフレームなので、この数ずつまとめる
const AUDIO_GOP: usize = 64;

#[derive(Debug)]
pub enum Codec {
    Avc { avcc: Vec<u8>, info: AvcInfo },
    Aac { asc: Vec<u8> },
}

/// 初期化セグメントの設定。変わるたびに作り直す
#[derive(Debug)]
pub struct Config {
    pub codec: Codec,
}

#[derive(Clone)]
pub struct Frame {
    pub data: Arc<[u8]>,
    pub pts: i64,
    pub dur: i64,
    pub key: bool,
    /// 参照されないピクチャ（落としてよい）
    pub disposable: bool,
    /// 先頭から捨てる時間（音声で append window に切られた分）
    pub trim: i64,
    /// 復号の前に流す前のフレーム（append window で落としたもの）
    pub preroll: Option<Arc<[u8]>>,
}

impl Frame {
    pub fn end(&self) -> i64 {
        self.pts + self.dur
    }
    pub fn start(&self) -> i64 {
        self.pts + self.trim
    }
    fn bytes(&self) -> usize {
        self.data.len() + self.preroll.as_ref().map_or(0, |p| p.len()) + FRAME_OVERHEAD
    }
}

pub struct Gop {
    /// 復号順
    pub frames: Vec<Frame>,
    pub config: Rc<Config>,
    pub key_pts: i64,
    pub start: i64,
    pub end: i64,
    bytes: usize,
    /// 一覧から外された（持っている側のために中身は残す）
    pub replaced: bool,
}

pub type GopRef = Rc<RefCell<Gop>>;

impl Gop {
    fn new(frames: Vec<Frame>, config: Rc<Config>) -> GopRef {
        let key_pts = frames[0].pts;
        let start = frames.iter().map(|f| f.start()).min().unwrap_or(key_pts);
        let end = frames.iter().map(|f| f.end()).max().unwrap_or(key_pts);
        let bytes = frames.iter().map(|f| f.bytes()).sum();
        Rc::new(RefCell::new(Gop { frames, config, key_pts, start, end, bytes, replaced: false }))
    }
}

pub struct TrackBuffer {
    /// key_pts の昇順
    pub gops: Vec<GopRef>,
    open: Option<GopRef>,
    pub bytes: usize,
    /// 見た中で最も長い標本（区間をつなぐ許容）
    pub max_dur: i64,
    audio: bool,
    /// 中身が変わるたびに増える
    pub serial: u64,
}

impl TrackBuffer {
    pub fn new(audio: bool) -> Self {
        TrackBuffer { gops: Vec::new(), open: None, bytes: 0, max_dur: 0, audio, serial: 0 }
    }

    fn is_open(&self, g: &GopRef) -> bool {
        self.open.as_ref().is_some_and(|o| Rc::ptr_eq(o, g))
    }

    /// 続きを足す GOP を閉じる（不連続・初期化セグメント・abort）
    pub fn close(&mut self) {
        self.open = None;
    }

    /// 1 標本を足す。重なる古い標本は先に取り除く。足せなければ false
    pub fn push(&mut self, f: Frame, cfg: &Rc<Config>) -> bool {
        self.remove_range(f.pts, f.end().max(f.pts + 1), true);
        self.max_dur = self.max_dur.max(f.dur.min(SEC / 4));
        self.serial += 1;
        let cont = match &self.open {
            Some(o) => {
                let g = o.borrow();
                if !Rc::ptr_eq(&g.config, cfg) {
                    false
                } else if !f.key {
                    true
                } else {
                    self.audio && g.frames.len() < AUDIO_GOP && (f.pts - g.end).abs() <= SEC / 1000
                }
            }
            None => false,
        };
        if cont {
            let o = self.open.clone().unwrap();
            let mut g = o.borrow_mut();
            g.start = g.start.min(f.start());
            g.end = g.end.max(f.end());
            g.bytes += f.bytes();
            self.bytes += f.bytes();
            g.frames.push(f);
            return true;
        }
        if !f.key {
            return false;
        }
        self.bytes += f.bytes();
        let key = f.pts;
        let g = Gop::new(alloc::vec![f], cfg.clone());
        let i = self.gops.partition_point(|x| x.borrow().key_pts <= key);
        self.gops.insert(i, g.clone());
        self.open = Some(g);
        true
    }

    /// 表示時刻が [s, e) の標本と、それに依る（次のキーフレームまでの）標本を取り除く
    pub fn remove_range(&mut self, s: i64, e: i64, keep_open: bool) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < self.gops.len() {
            let gr = self.gops[i].clone();
            {
                let g = gr.borrow();
                if g.end <= s
                    || g.start >= e
                    || (keep_open && self.is_open(&gr))
                    || !g.frames.iter().any(|f| f.pts >= s && f.pts < e)
                {
                    i += 1;
                    continue;
                }
            }
            changed = true;
            let mut segs: Vec<Vec<Frame>> = Vec::new();
            let mut cur: Vec<Frame> = Vec::new();
            let mut dropping = false;
            let cfg;
            {
                let g = gr.borrow();
                cfg = g.config.clone();
                for f in &g.frames {
                    if f.pts >= s && f.pts < e {
                        dropping = true;
                        if !cur.is_empty() {
                            segs.push(core::mem::take(&mut cur));
                        }
                    } else if dropping && !f.key {
                    } else {
                        dropping = false;
                        cur.push(f.clone());
                    }
                }
            }
            if !cur.is_empty() {
                segs.push(cur);
            }
            if self.is_open(&gr) {
                self.open = None;
            }
            let old = {
                let mut g = gr.borrow_mut();
                g.replaced = true;
                g.bytes
            };
            self.bytes -= old;
            self.gops.remove(i);
            for seg in segs {
                let ng = Gop::new(seg, cfg.clone());
                self.bytes += ng.borrow().bytes;
                let k = ng.borrow().key_pts;
                let j = self.gops.partition_point(|x| x.borrow().key_pts <= k);
                self.gops.insert(j, ng);
                if j <= i {
                    i += 1;
                }
            }
        }
        if changed {
            self.serial += 1;
        }
        changed
    }

    fn drop_gop(&mut self, i: usize) -> usize {
        let g = self.gops.remove(i);
        if self.is_open(&g) {
            self.open = None;
        }
        let mut b = g.borrow_mut();
        b.replaced = true;
        self.bytes -= b.bytes;
        self.serial += 1;
        b.bytes
    }

    /// t を含む GOP より前の GOP を古い順に捨てる。捨てた量
    pub fn evict_before(&mut self, t: i64, need: usize) -> usize {
        let mut freed = 0;
        while freed < need && !self.gops.is_empty() {
            let (end, key) = {
                let g = self.gops[0].borrow();
                (g.end, g.key_pts)
            };
            // t の再生に使う GOP（key_pts が t 以下で最も遅いもの）から後は残す
            let next_key = self.gops.get(1).map(|n| n.borrow().key_pts);
            if key > t || end > t || next_key.is_none_or(|k| k > t) {
                break;
            }
            freed += self.drop_gop(0);
        }
        freed
    }

    /// 後ろから、`from` 以降に始まる GOP を捨てる（`keep` を含む区間は残す）。捨てた量
    pub fn evict_after(&mut self, from: i64, keep: Option<(i64, i64)>, need: usize) -> usize {
        let mut freed = 0;
        while freed < need {
            let Some(last) = self.gops.last() else { break };
            let (start, key) = {
                let g = last.borrow();
                (g.start, g.key_pts)
            };
            if key < from || keep.is_some_and(|(a, b)| start < b && start >= a) {
                break;
            }
            freed += self.drop_gop(self.gops.len() - 1);
        }
        freed
    }

    pub fn buffered(&self) -> TimeRanges {
        let mut r = TimeRanges::new();
        let tol = self.max_dur;
        for g in &self.gops {
            let g = g.borrow();
            r.add(g.start, g.end, tol);
        }
        r
    }

    /// 最後の標本の終わり
    pub fn highest_end(&self) -> Option<i64> {
        self.gops.iter().map(|g| g.borrow().end).max()
    }

    /// t の再生に使う GOP（key_pts が t 以下で最も遅いもの。t を含まなければ t より後の最初のもの）
    pub fn gop_for(&self, t: i64) -> Option<GopRef> {
        let i = self.gops.partition_point(|x| x.borrow().key_pts <= t);
        if i > 0 && self.gops[i - 1].borrow().end > t {
            return Some(self.gops[i - 1].clone());
        }
        self.gops.get(i).cloned()
    }

    /// key_pts が `key` より後の最初の GOP
    pub fn next_gop(&self, key: i64) -> Option<GopRef> {
        let i = self.gops.partition_point(|x| x.borrow().key_pts <= key);
        self.gops.get(i).cloned()
    }

    /// 置き換えられた GOP の後継（先頭の標本が同じもの）
    pub fn successor(&self, old: &Gop) -> Option<GopRef> {
        let first = old.frames.first()?;
        let i = self.gops.partition_point(|x| x.borrow().key_pts < old.key_pts);
        let g = self.gops.get(i)?;
        let same = g.borrow().frames.first().is_some_and(|f| Arc::ptr_eq(&f.data, &first.data));
        if same { Some(g.clone()) } else { None }
    }

    /// まだ標本が足される GOP か
    pub fn is_growing(&self, g: &GopRef) -> bool {
        self.is_open(g)
    }
}
