//! 断片化 MP4 の逐次解析。appendBuffer のように任意の長さで渡せる
use crate::moov::{Moov, Track, parse_moov};
use crate::reader::{Boxes, Reader};
use crate::{Error, MAX_MOOF, MAX_MOOF_SAMPLES, MAX_MOOV, MAX_SAMPLE, Result};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// 標本 1 つ。時間はトラックの timescale 単位（編集リストは未適用）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub track_id: u32,
    pub dts: i64,
    pub pts: i64,
    pub duration: u32,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// 初期化セグメントを読み終えた（`Demuxer::tracks` が使える）
    Init,
    /// moof を読んだ（連番）
    Fragment {
        sequence: u32,
    },
    Sample(Sample),
}

struct Pending {
    offset: u64,
    size: u32,
    track_id: u32,
    dts: i64,
    pts: i64,
    duration: u32,
    key: bool,
}

#[derive(Clone, Copy)]
enum State {
    Header,
    Collect { moof: bool, remaining: u64 },
    Mdat { end: u64 },
    Skip { remaining: u64 },
}

pub struct Demuxer {
    state: State,
    /// 次に読むバイトの通し位置
    pos: u64,
    hdr: [u8; 16],
    hdr_len: usize,
    /// 現在の箱の先頭位置
    box_start: u64,
    acc: Vec<u8>,
    moov: Option<Moov>,
    next_dts: Vec<(u32, i64)>,
    pending: VecDeque<Pending>,
    cur: Vec<u8>,
    events: VecDeque<Event>,
    poisoned: bool,
}

impl Default for Demuxer {
    fn default() -> Self {
        Self::new()
    }
}

impl Demuxer {
    pub fn new() -> Self {
        Demuxer {
            state: State::Header,
            pos: 0,
            hdr: [0; 16],
            hdr_len: 0,
            box_start: 0,
            acc: Vec::new(),
            moov: None,
            next_dts: Vec::new(),
            pending: VecDeque::new(),
            cur: Vec::new(),
            events: VecDeque::new(),
            poisoned: false,
        }
    }

    pub fn moov(&self) -> Option<&Moov> {
        self.moov.as_ref()
    }
    pub fn tracks(&self) -> &[Track] {
        self.moov.as_ref().map_or(&[], |m| &m.tracks)
    }
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// 途中のセグメントを捨てて、次のセグメントの先頭から読み直す（初期化済みの情報は残す）
    pub fn abort_segment(&mut self) {
        self.state = State::Header;
        self.hdr_len = 0;
        self.acc = Vec::new();
        self.pending.clear();
        self.cur = Vec::new();
        self.events.clear();
        self.poisoned = false;
    }

    /// 入力の終わり。箱や標本が途中なら Err
    pub fn finish(&self) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if !self.pending.is_empty() {
            return Err(Error::Truncated);
        }
        match self.state {
            State::Header => {
                if self.hdr_len == 0 {
                    Ok(())
                } else {
                    Err(Error::Truncated)
                }
            }
            // 長さ 0（末尾まで）の箱
            State::Mdat { end: u64::MAX } | State::Skip { remaining: u64::MAX } => Ok(()),
            _ => Err(Error::Truncated),
        }
    }

    /// バイト列を渡す。出てきたものは `next_event` で取り出す
    pub fn push(&mut self, data: &[u8]) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let r = self.run(data);
        if r.is_err() {
            self.poisoned = true;
        }
        r
    }

    fn run(&mut self, data: &[u8]) -> Result<()> {
        let mut i = 0usize;
        while i < data.len() {
            match self.state {
                State::Header => {
                    let need = if self.hdr_len < 8 {
                        8
                    } else if u32::from_be_bytes([self.hdr[0], self.hdr[1], self.hdr[2], self.hdr[3]]) == 1 {
                        16
                    } else {
                        8
                    };
                    if self.hdr_len == 0 {
                        self.box_start = self.pos;
                    }
                    let n = (need - self.hdr_len).min(data.len() - i);
                    self.hdr[self.hdr_len..self.hdr_len + n].copy_from_slice(&data[i..i + n]);
                    self.hdr_len += n;
                    i += n;
                    self.pos += n as u64;
                    if self.hdr_len == 8
                        && u32::from_be_bytes([self.hdr[0], self.hdr[1], self.hdr[2], self.hdr[3]]) == 1
                    {
                        continue; // 64 ビット長の続きを読む
                    }
                    if self.hdr_len < need {
                        continue;
                    }
                    self.start_box()?;
                }
                State::Collect { moof, remaining } => {
                    let n = (remaining.min((data.len() - i) as u64)) as usize;
                    self.acc.extend_from_slice(&data[i..i + n]);
                    i += n;
                    self.pos += n as u64;
                    let remaining = remaining - n as u64;
                    if remaining == 0 {
                        self.finish_collect(moof)?;
                    } else {
                        self.state = State::Collect { moof, remaining };
                    }
                }
                State::Mdat { end } => {
                    let n = (end - self.pos).min((data.len() - i) as u64) as usize;
                    let start = self.pos;
                    self.feed(start, &data[i..i + n])?;
                    i += n;
                    self.pos += n as u64;
                    if self.pos >= end {
                        self.state = State::Header;
                    }
                }
                State::Skip { remaining } => {
                    let n = remaining.min((data.len() - i) as u64);
                    i += n as usize;
                    self.pos += n;
                    self.state = if remaining == u64::MAX {
                        State::Skip { remaining } // 末尾まで
                    } else if remaining == n {
                        State::Header
                    } else {
                        State::Skip { remaining: remaining - n }
                    };
                }
            }
        }
        Ok(())
    }

    /// 箱の頭を読み終えたとき
    fn start_box(&mut self) -> Result<()> {
        let size32 = u32::from_be_bytes([self.hdr[0], self.hdr[1], self.hdr[2], self.hdr[3]]);
        let ty = [self.hdr[4], self.hdr[5], self.hdr[6], self.hdr[7]];
        let hl = self.hdr_len as u64;
        let size = match size32 {
            1 => u64::from_be_bytes(self.hdr[8..16].try_into().unwrap()),
            0 => u64::MAX, // 末尾まで
            s => s as u64,
        };
        self.hdr_len = 0;
        if size != u64::MAX && size < hl {
            return Err(Error::Malformed("box size"));
        }
        let payload = if size == u64::MAX { u64::MAX } else { size - hl };
        match &ty {
            b"moov" | b"moof" => {
                let moof = &ty == b"moof";
                if payload == u64::MAX || payload > if moof { MAX_MOOF } else { MAX_MOOV } {
                    return Err(Error::TooLarge);
                }
                if !self.pending.is_empty() {
                    return Err(Error::Malformed("mdat missing"));
                }
                self.acc = Vec::new();
                if payload == 0 {
                    self.finish_collect(moof)?;
                } else {
                    self.state = State::Collect { moof, remaining: payload };
                }
            }
            b"mdat" => {
                let end = if payload == u64::MAX { u64::MAX } else { self.pos.saturating_add(payload) };
                self.state = if end == self.pos { State::Header } else { State::Mdat { end } };
            }
            _ => {
                self.state = if payload == 0 { State::Header } else { State::Skip { remaining: payload } };
            }
        }
        Ok(())
    }

    fn finish_collect(&mut self, moof: bool) -> Result<()> {
        self.state = State::Header;
        let acc = core::mem::take(&mut self.acc);
        if !moof {
            let m = parse_moov(&acc)?;
            self.next_dts = m.tracks.iter().map(|t| (t.id, 0)).collect();
            self.moov = Some(m);
            self.events.push_back(Event::Init);
            return Ok(());
        }
        let moof_pos = self.box_start;
        let mut list = self.parse_moof(&acc, moof_pos)?;
        list.sort_by_key(|p| p.offset);
        self.pending = list.into();
        self.feed(self.pos, &[])
    }

    fn parse_moof(&mut self, p: &[u8], moof_pos: u64) -> Result<Vec<Pending>> {
        let mut list: Vec<Pending> = Vec::new();
        let mut seq = 0u32;
        let mut prev_end = moof_pos;
        let mut first_traf = true;
        for b in Boxes::new(p) {
            let (ty, c) = b?;
            match &ty {
                b"mfhd" => {
                    let mut r = Reader::new(c);
                    r.full()?;
                    seq = r.u32()?;
                }
                b"traf" => {
                    prev_end = self.parse_traf(c, moof_pos, prev_end, first_traf, &mut list)?;
                    first_traf = false;
                }
                _ => {}
            }
        }
        self.events.push_back(Event::Fragment { sequence: seq });
        Ok(list)
    }

    fn parse_traf(
        &mut self,
        p: &[u8],
        moof_pos: u64,
        prev_end: u64,
        first_traf: bool,
        list: &mut Vec<Pending>,
    ) -> Result<u64> {
        let mut track_id = 0u32;
        let mut tf_flags = 0u32;
        let mut base_off = 0u64;
        let (mut d_dur, mut d_size, mut d_flags) = (0u32, 0u32, 0u32);
        let mut have_tfhd = false;
        let mut dts: Option<i64> = None;
        let mut ptr = 0u64;
        let mut empty = false;
        let mut run_dts = 0i64;
        let mut ts_idx = 0usize;
        for b in Boxes::new(p) {
            let (ty, c) = b?;
            match &ty {
                b"tfhd" => {
                    let mut r = Reader::new(c);
                    let (_, f) = r.full()?;
                    tf_flags = f;
                    track_id = r.u32()?;
                    if f & 1 != 0 {
                        base_off = r.u64()?;
                    }
                    if f & 2 != 0 {
                        r.u32()?;
                    }
                    let trex = self.tracks().iter().find(|t| t.id == track_id).map(|t| t.trex).unwrap_or_default();
                    d_dur = if f & 8 != 0 { r.u32()? } else { trex.duration };
                    d_size = if f & 0x10 != 0 { r.u32()? } else { trex.size };
                    d_flags = if f & 0x20 != 0 { r.u32()? } else { trex.flags };
                    empty = f & 0x10000 != 0;
                    have_tfhd = true;
                    ptr = if f & 1 != 0 {
                        base_off
                    } else if f & 0x20000 != 0 || first_traf {
                        moof_pos
                    } else {
                        prev_end
                    };
                    ts_idx = match self.next_dts.iter().position(|(id, _)| *id == track_id) {
                        Some(i) => i,
                        None => {
                            self.next_dts.push((track_id, 0));
                            self.next_dts.len() - 1
                        }
                    };
                    run_dts = self.next_dts[ts_idx].1;
                }
                b"tfdt" => {
                    let mut r = Reader::new(c);
                    let (v, _) = r.full()?;
                    let t = if v == 1 { r.u64()? } else { r.u32()? as u64 };
                    dts = Some(t as i64);
                }
                b"trun" => {
                    if !have_tfhd {
                        return Err(Error::Malformed("trun before tfhd"));
                    }
                    if let Some(t) = dts.take() {
                        run_dts = t;
                    }
                    let mut r = Reader::new(c);
                    let (_, f) = r.full()?;
                    let count = r.u32()? as usize;
                    if list.len().saturating_add(count) > MAX_MOOF_SAMPLES {
                        return Err(Error::TooLarge);
                    }
                    if f & 1 != 0 {
                        let off = r.i32()? as i64;
                        ptr = (base_off_or(tf_flags, base_off, moof_pos, first_traf, prev_end) as i64)
                            .checked_add(off)
                            .filter(|v| *v >= 0)
                            .ok_or(Error::Malformed("data offset"))? as u64;
                    }
                    let first_flags = if f & 4 != 0 { Some(r.u32()?) } else { None };
                    for k in 0..count {
                        let dur = if f & 0x100 != 0 { r.u32()? } else { d_dur };
                        let size = if f & 0x200 != 0 { r.u32()? } else { d_size };
                        let fl = if f & 0x400 != 0 {
                            r.u32()?
                        } else if k == 0 && first_flags.is_some() {
                            first_flags.unwrap_or(0)
                        } else {
                            d_flags
                        };
                        // version 0 は本来符号なしだが、Chrome・ffmpeg と同じく符号付きで読む
                        let cto = if f & 0x800 != 0 { r.i32()? as i64 } else { 0 };
                        if size > MAX_SAMPLE {
                            return Err(Error::TooLarge);
                        }
                        if !empty {
                            list.push(Pending {
                                offset: ptr,
                                size,
                                track_id,
                                dts: run_dts,
                                pts: run_dts.wrapping_add(cto),
                                duration: dur,
                                key: fl & 0x10000 == 0,
                            });
                        }
                        ptr = ptr.checked_add(size as u64).ok_or(Error::Malformed("offset"))?;
                        run_dts = run_dts.wrapping_add(dur as i64);
                    }
                }
                _ => {}
            }
        }
        if have_tfhd && !empty {
            self.next_dts[ts_idx].1 = run_dts;
        }
        Ok(ptr)
    }

    /// mdat の [start, start+chunk.len()) を標本に割り当てる
    fn feed(&mut self, start: u64, chunk: &[u8]) -> Result<()> {
        let end = start + chunk.len() as u64;
        loop {
            let Some(front) = self.pending.front() else { return Ok(()) };
            let size = front.size as usize;
            if self.cur.len() == size {
                let p = self.pending.pop_front().unwrap();
                let data = core::mem::take(&mut self.cur);
                self.events.push_back(Event::Sample(Sample {
                    track_id: p.track_id,
                    dts: p.dts,
                    pts: p.pts,
                    duration: p.duration,
                    keyframe: p.key,
                    data,
                }));
                continue;
            }
            let expected = front.offset + self.cur.len() as u64;
            if chunk.is_empty() {
                return Ok(());
            }
            if expected < start {
                return Err(Error::Malformed("sample outside mdat"));
            }
            if expected >= end {
                return Ok(());
            }
            let n = ((end - expected) as usize).min(size - self.cur.len());
            if self.cur.is_empty() && size <= 1 << 20 {
                self.cur.reserve_exact(size);
            }
            let from = (expected - start) as usize;
            self.cur.extend_from_slice(&chunk[from..from + n]);
        }
    }
}

fn base_off_or(f: u32, base: u64, moof_pos: u64, first: bool, prev_end: u64) -> u64 {
    if f & 1 != 0 {
        base
    } else if f & 0x20000 != 0 || first {
        moof_pos
    } else {
        prev_end
    }
}
