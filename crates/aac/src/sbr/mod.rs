//! HE-AAC の帯域複製（SBR、4.6.18）とパラメトリックステレオ
// 規格の数値をそのまま書く
#![allow(clippy::excessive_precision)]
mod freq;
mod hf;
mod parse;
mod ps;
mod ps_tables;
mod qmf;
mod tables;

use crate::bits::Bits;
use crate::fft::C;
use crate::{FRAME_LEN, Stats};
use alloc::boxed::Box;
use alloc::vec::Vec;
use hf::{HISTORY, Hf, High, Low, OVERLAP, SLOTS};
use parse::{ElementData, Huff};
use ps::Ps;
use qmf::{Analysis, AnalysisState, Synthesis, SynthesisState};

/// 1 チャンネルの状態
struct Channel {
    analysis: AnalysisState,
    low: Low,
    hf: Hf,
    /// 前のフレームから入り込んだ高音域と、その最初の帯域、段の数
    tail: [[C; 64]; OVERLAP],
    tail_start: usize,
    tail_slots: usize,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            analysis: AnalysisState::new(),
            low: [[C::ZERO; 32]; HISTORY + SLOTS],
            hf: Hf::new(),
            tail: [[C::ZERO; 64]; OVERLAP],
            tail_start: 32,
            tail_slots: 0,
        }
    }
}

/// SCE・CPE・LFE ごとの状態
struct Element {
    data: ElementData,
    channels: Vec<Channel>,
    ps: Option<Box<Ps>>,
    /// このフレームの高音域を作れる
    ready: bool,
}

pub struct Sbr {
    /// SBR の周波数（コアの 2 倍）
    rate: u32,
    huff: Huff,
    analysis: Analysis,
    synthesis: Synthesis,
    out_len: usize,
    elements: Vec<Element>,
    /// モノラルをパラメトリックステレオで 2 チャンネルにする
    stereo: bool,
    synths: Vec<SynthesisState>,
    /// チャンネルごとの出力
    pcm: Vec<f32>,
    work: Box<[High; 2]>,
}

impl Sbr {
    /// `half`: 出力をコアの周波数のままにする
    pub fn new(core_rate: u32, half: bool, ps: bool, channels: usize) -> Sbr {
        let mut s = Sbr {
            rate: core_rate * 2,
            huff: Huff::new(),
            analysis: Analysis::new(),
            synthesis: Synthesis::new(if half { 32 } else { 64 }),
            out_len: if half { FRAME_LEN } else { 2 * FRAME_LEN },
            elements: Vec::new(),
            stereo: false,
            synths: Vec::new(),
            pcm: Vec::new(),
            work: Box::new([[[C::ZERO; 64]; SLOTS + OVERLAP]; 2]),
        };
        s.set_outputs(channels);
        if ps && channels == 1 {
            s.stereo = true;
            s.set_outputs(2);
        }
        s
    }

    fn set_outputs(&mut self, n: usize) {
        self.synths.resize_with(n, SynthesisState::new);
        self.pcm.resize(n * self.out_len, 0.0);
    }

    pub fn frame_len(&self) -> usize {
        self.out_len
    }
    pub fn channels(&self) -> usize {
        self.synths.len()
    }
    /// `frame_len` ずつ、チャンネルの順に並ぶ
    pub fn pcm(&self) -> &[f32] {
        &self.pcm
    }

    pub fn reset(&mut self) {
        for e in &mut self.elements {
            e.channels.iter_mut().for_each(|c| *c = Channel::new());
            e.data.lose_sync();
            if let Some(p) = &mut e.ps {
                p.reset();
            }
        }
        self.synths.iter_mut().for_each(|s| *s = SynthesisState::new());
    }

    fn element(&mut self, i: usize, channels: usize) -> &mut Element {
        while self.elements.len() <= i {
            self.elements.push(Element { data: ElementData::new(), channels: Vec::new(), ps: None, ready: false });
        }
        let e = &mut self.elements[i];
        if e.channels.len() != channels {
            *e = Element {
                data: ElementData::new(),
                channels: (0..channels).map(|_| Channel::new()).collect(),
                ps: None,
                ready: false,
            };
        }
        e
    }

    /// `i` 番目の要素（`channels` チャンネル）に付いた、`end` ビット目までの拡張データを読む
    pub fn read(&mut self, br: &mut Bits, end: usize, i: usize, channels: usize, mono: bool) {
        self.element(i, channels);
        let e = &mut self.elements[i];
        e.ready = e.data.read(br, end, &self.huff, self.rate, channels == 2, mono.then_some(&mut e.ps));
        if e.ps.is_some() && !self.stereo {
            self.stereo = true;
            self.set_outputs(2);
            // 右はここまで左と同じだった
            self.synths[1] = self.synths[0].clone();
        }
    }

    /// 全要素の低音域 `core`（1024 ずつ、チャンネルの順）から出力を作る。`elements` は要素ごとのチャンネル数
    pub fn run(&mut self, core: &[f32], elements: &[u8], stats: &mut Stats) {
        let mut ch = 0;
        for (i, &n) in elements.iter().enumerate() {
            let n = n as usize;
            self.element(i, n);
            let e = &mut self.elements[i];
            let ready = core::mem::take(&mut e.ready);
            stats.sbr += ready as u64;
            if !ready {
                e.data.lose_sync();
            }
            for (k, c) in e.channels.iter_mut().enumerate() {
                let pcm = &core[(ch + k) * FRAME_LEN..][..FRAME_LEN];
                c.low.copy_within(SLOTS.., 0);
                self.analysis.run(&mut c.analysis, pcm, &mut c.low[HISTORY..]);
                let [left, right] = &mut *self.work;
                c.assemble(ready.then_some(&e.data), k, left);
                let mut put = |to: usize, x: &High| {
                    let out = &mut self.pcm[to * self.out_len..][..self.out_len];
                    self.synthesis.run(&mut self.synths[to], &x[..SLOTS], out);
                };
                if self.stereo {
                    match &mut e.ps {
                        Some(ps) => {
                            ps.run(left, right);
                            stats.ps += 1;
                            put(0, left);
                            put(1, right);
                        }
                        None => {
                            put(0, left);
                            put(1, left);
                        }
                    }
                } else {
                    put(ch + k, left);
                }
            }
            ch += n;
        }
    }
}

impl Channel {
    /// 低音域と高音域を並べて `x` に置く。最後の `OVERLAP` 段は低音域だけ
    fn assemble(&mut self, data: Option<&ElementData>, ch: usize, x: &mut High) {
        *x = [[C::ZERO; 64]; SLOTS + OVERLAP];
        // 帯域の境目が上がったとき、前のフレームの低音域は前の境目まで
        for row in &mut self.low[..HISTORY] {
            row[self.tail_start..].fill(C::ZERO);
        }
        let mut kx = 32;
        let mut end = SLOTS;
        if let Some(d) = data
            && let (Some(h), Some(b)) = (&d.header, &d.bands)
        {
            if d.reset {
                self.hf.reset();
            }
            let c = &d.channels[ch];
            self.hf.run(h, b, c, &self.low, x);
            kx = b.kx;
            end = 2 * c.grid.edges[c.grid.envelopes] as usize;
        }
        // 前のフレームの高音域が続いている段は、帯域の境目も前のもの
        let mut tail = [[C::ZERO; 64]; OVERLAP];
        tail.copy_from_slice(&x[SLOTS..]);
        for (l, row) in x.iter_mut().enumerate() {
            let old = l < self.tail_slots;
            if old {
                *row = self.tail[l];
            }
            let kx = if old { self.tail_start } else { kx };
            row[..kx].copy_from_slice(&self.low[l + HISTORY - OVERLAP][..kx]);
            if l >= SLOTS {
                row[kx..].fill(C::ZERO);
            }
        }
        self.tail = tail;
        self.tail_start = kx;
        self.tail_slots = end - SLOTS;
    }
}
