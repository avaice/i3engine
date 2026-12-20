//! スライスデータの復号: マクロブロックの構文解析・予測・再構成
use crate::Error;
use crate::bits::BitReader;
use crate::cabac::Cabac;
use crate::cavlc::{self, Tables};
use crate::idct;
use crate::inter::{self, Plane};
use crate::intra::{self, Avail};
use crate::pic::Pic;
use crate::ps::{Dequant, Pps, Sps, ZZ4, ZZ8};
use crate::slice::{B, I, P, SliceHeader};
use alloc::boxed::Box;
use alloc::vec::Vec;

pub const K_I4: u8 = 0;
pub const K_I8: u8 = 1;
pub const K_I16: u8 = 2;
pub const K_PCM: u8 = 3;
pub const K_P: u8 = 4;
pub const K_PSKIP: u8 = 5;
pub const K_BSKIP: u8 = 6;
pub const K_BDIRECT: u8 = 7;
pub const K_B: u8 = 8;

const NA: usize = usize::MAX;
const NNZ_NA: u8 = 0x80;

/// デブロックに使うスライスごとの設定
#[derive(Clone, Copy, Default)]
pub struct SliceDb {
    pub idc: u8,
    pub alpha: i8,
    pub beta: i8,
    pub cqp: [i8; 2],
}

/// ピクチャ全体の MB ごとの情報
pub struct MbArrays {
    pub w: usize,
    pub h: usize,
    pub kind: Vec<u8>,
    pub slice: Vec<u16>,
    pub qp: Vec<u8>,
    /// ビット 0-3: 輝度 8x8 の cbp、4-5: 色差の cbp、8-10: DC の coded_block_flag（輝度・Cb・Cr）
    pub cbp: Vec<u16>,
    pub nnz: Vec<[u8; 24]>,
    pub ipred: Vec<[i8; 16]>,
    pub chroma_mode: Vec<u8>,
    /// ビット 0: 8x8 変換、1-2: 動きが一様（縦・横）、4-7: ダイレクト予測の 8x8
    pub flags: Vec<u8>,
    pub mvd: Vec<[[[u8; 2]; 16]; 2]>,
    pub sdb: Vec<SliceDb>,
}

impl MbArrays {
    pub fn new(w: usize, h: usize) -> MbArrays {
        let n = w * h;
        MbArrays {
            w,
            h,
            kind: alloc::vec![0; n],
            slice: alloc::vec![0xFFFF; n],
            qp: alloc::vec![0; n],
            cbp: alloc::vec![0; n],
            nnz: alloc::vec![[0; 24]; n],
            ipred: alloc::vec![[2; 16]; n],
            chroma_mode: alloc::vec![0; n],
            flags: alloc::vec![0; n],
            mvd: alloc::vec![[[[0; 2]; 16]; 2]; n],
            sdb: Vec::new(),
        }
    }
    pub fn begin_picture(&mut self) {
        self.slice.fill(0xFFFF);
        self.sdb.clear();
    }
}

/// 作業用の領域
pub struct Scratch {
    coef_l: [i32; 256],
    coef_c: [[i32; 64]; 2],
    dc_l: [i32; 16],
    dc_c: [[i32; 4]; 2],
    ref_cache: [[i8; 40]; 2],
    mv_cache: [[[i16; 2]; 40]; 2],
    mvd_cache: [[[u8; 2]; 40]; 2],
    refgt0: [[u8; 40]; 2],
    nnz_cache: [[u8; 40]; 3],
    ipred_cache: [i8; 40],
    pred: [[u8; 256]; 2],
    /// 暗黙の重み（w0, w1）[ref0][ref1]
    iw: [[(i16, i16); 32]; 32],
}

impl Scratch {
    pub fn new() -> Box<Scratch> {
        Box::new(Scratch {
            coef_l: [0; 256],
            coef_c: [[0; 64]; 2],
            dc_l: [0; 16],
            dc_c: [[0; 4]; 2],
            ref_cache: [[-2; 40]; 2],
            mv_cache: [[[0; 2]; 40]; 2],
            mvd_cache: [[[0; 2]; 40]; 2],
            refgt0: [[0; 40]; 2],
            nnz_cache: [[0; 40]; 3],
            ipred_cache: [-1; 40],
            pred: [[0; 256]; 2],
            iw: [[(32, 32); 32]; 32],
        })
    }
}

#[inline(always)]
const fn ci(x: i32, y: i32) -> usize {
    ((y + 1) * 8 + x + 1) as usize
}

/// blkIdx（ジグザグ順）→ 4x4 ブロックの位置
const BLK_X: [u8; 16] = [0, 1, 0, 1, 2, 3, 2, 3, 0, 1, 0, 1, 2, 3, 2, 3];
const BLK_Y: [u8; 16] = [0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3];
/// 4x4 ブロックの位置（ラスタ）→ blkIdx
const BLK_IDX: [u8; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];

const QPC_TAB: [u8; 52] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 29, 30, 31, 32, 32,
    33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
];

pub fn chroma_qp(qp: i32, off: i32) -> i32 {
    QPC_TAB[(qp + off).clamp(0, 51) as usize] as i32
}

const CBF_OFF: [usize; 5] = [0, 4, 8, 12, 16];
const SIG_OFF: [usize; 5] = [0, 15, 29, 44, 47];
const ABS_OFF: [usize; 5] = [0, 10, 20, 30, 39];
const SIG8: [u8; 63] = [
    0, 1, 2, 3, 4, 5, 5, 4, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4, 4, 4, 3, 3, 6, 7, 7, 7, 8, 9, 10, 9, 8, 7, 7, 6, 11, 12, 13, 11, 6, 7, 8, 9, 14,
    10, 9, 8, 6, 11, 12, 13, 11, 6, 9, 14, 10, 9, 11, 12, 13, 11, 14, 10, 12,
];
const LAST8: [u8; 63] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4,
    4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8,
];
const CBP_INTRA: [u8; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28, 35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20,
    24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const CBP_INTER: [u8; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45, 46, 17, 18, 20, 24,
    19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];

/// B のサブマクロブロック: 予測方向（1=L0, 2=L1, 3=Bi）と形（0=8x8, 1=8x4, 2=4x8, 3=4x4）
const BSUB_PRED: [u8; 13] = [0, 1, 2, 3, 1, 1, 2, 2, 3, 3, 1, 2, 3];
const BSUB_SHAPE: [u8; 13] = [0, 0, 0, 0, 1, 2, 1, 2, 1, 2, 3, 3, 3];
/// B のマクロブロックタイプ 4..=21 の 2 つの区画の予測方向
const B_PART_PRED: [[u8; 2]; 18] = [
    [1, 1], [1, 1], [2, 2], [2, 2], [1, 2], [1, 2], [2, 1], [2, 1], [1, 3], [1, 3], [2, 3], [2, 3], [3, 1], [3, 1], [3, 2], [3, 2], [3, 3],
    [3, 3],
];

#[derive(Clone, Copy, Default)]
struct Rect {
    x: u8,
    y: u8,
    w: u8,
    h: u8,
}

pub struct SliceDec<'a> {
    pub sps: &'a Sps,
    pub pps: &'a Pps,
    pub h: &'a SliceHeader,
    pub dq: &'a Dequant,
    pub tabs: &'a Tables,
    pub cur: &'a mut Pic,
    pub dpb: &'a [Pic],
    /// 参照リスト（dpb の添字）
    pub rl: [[usize; 33]; 2],
    pub ma: &'a mut MbArrays,
    pub sc: &'a mut Scratch,
    pub slice_num: u16,
    pub cur_poc: i32,
    pub br: BitReader<'a>,
    pub cb: Cabac<'a>,
    pub cabac: bool,
    // 状態
    qp: i32,
    qpc: [i32; 2],
    prev_dqp_nz: bool,
    mbx: usize,
    mby: usize,
    addr: usize,
    na: usize,
    nb: usize,
    nc_: usize,
    nd: usize,
    ia: Avail,
    stype: u8,
    constrained: bool,
    weights_mode: u8,
    // 現在の MB
    kind: u8,
    t8: bool,
    cbp: u32,
    i16mode: u8,
    chroma_mode: u8,
    intra_modes: [i8; 16],
    rects: [Rect; 16],
    n_rects: usize,
    mb_ref: [[i8; 4]; 2],
    no_sub8: bool,
    direct_mask: u8,
    // ダイレクト予測の結果
    dir_ref: [[i8; 4]; 2],
    dir_mv: [[[i16; 2]; 16]; 2],
    dir_ready: bool,
    // 時間ダイレクト
    dsf: [i32; 33],
    l0_ids: [i32; 33],
}

#[inline(always)]
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

impl<'a> SliceDec<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sps: &'a Sps,
        pps: &'a Pps,
        h: &'a SliceHeader,
        dq: &'a Dequant,
        tabs: &'a Tables,
        cur: &'a mut Pic,
        dpb: &'a [Pic],
        rl: [[usize; 33]; 2],
        ma: &'a mut MbArrays,
        sc: &'a mut Scratch,
        slice_num: u16,
        data: &'a [u8],
        len: usize,
    ) -> SliceDec<'a> {
        let cur_poc = cur.poc;
        let mut s = SliceDec {
            sps,
            pps,
            h,
            dq,
            tabs,
            cur,
            dpb,
            rl,
            ma,
            sc,
            slice_num,
            cur_poc,
            br: BitReader::new(data, len),
            cb: Cabac::new(data),
            cabac: pps.cabac,
            qp: h.qp,
            qpc: [0; 2],
            prev_dqp_nz: false,
            mbx: 0,
            mby: 0,
            addr: 0,
            na: NA,
            nb: NA,
            nc_: NA,
            nd: NA,
            ia: Avail { left: false, top: false, tl: false, tr: false },
            stype: h.slice_type,
            constrained: pps.constrained_intra_pred,
            weights_mode: 0,
            kind: 0,
            t8: false,
            cbp: 0,
            i16mode: 0,
            chroma_mode: 0,
            intra_modes: [2; 16],
            rects: [Rect::default(); 16],
            n_rects: 0,
            mb_ref: [[-1; 4]; 2],
            no_sub8: true,
            direct_mask: 0,
            dir_ref: [[-1; 4]; 2],
            dir_mv: [[[0; 2]; 16]; 2],
            dir_ready: false,
            dsf: [0; 33],
            l0_ids: [-1; 33],
        };
        s.br.set_pos(h.data_pos);
        s.update_qpc();
        s
    }

    fn setup_slice(&mut self) {
        let h = self.h;
        self.ma.sdb.push(SliceDb {
            idc: h.deblock_idc as u8,
            alpha: h.alpha_off as i8,
            beta: h.beta_off as i8,
            cqp: [self.pps.chroma_qp_offset[0] as i8, self.pps.chroma_qp_offset[1] as i8],
        });
        self.weights_mode = if self.stype == P && self.pps.weighted_pred {
            1
        } else if self.stype == B {
            self.pps.weighted_bipred as u8
        } else {
            0
        };
        if self.stype == B {
            // 暗黙の重み
            if self.weights_mode == 2 {
                for i0 in 0..self.h.num_ref_idx[0] as usize {
                    for i1 in 0..self.h.num_ref_idx[1] as usize {
                        let p0 = &self.dpb[self.rl[0][i0]];
                        let p1 = &self.dpb[self.rl[1][i1]];
                        let tb = (self.cur_poc - p0.poc).clamp(-128, 127);
                        let td = (p1.poc - p0.poc).clamp(-128, 127);
                        let mut w = (32i16, 32i16);
                        if td != 0 && !p0.long_ref && !p1.long_ref {
                            let tx = (16384 + (td / 2).abs()) / td;
                            let dsf = ((tb * tx + 32) >> 6).clamp(-1024, 1023);
                            let w1 = dsf >> 2;
                            if (-64..=128).contains(&w1) {
                                w = ((64 - w1) as i16, w1 as i16);
                            }
                        }
                        self.sc.iw[i0][i1] = w;
                    }
                }
            }
            // 時間ダイレクト用
            let p1 = &self.dpb[self.rl[1][0]];
            for i0 in 0..self.h.num_ref_idx[0] as usize {
                let p0 = &self.dpb[self.rl[0][i0]];
                self.l0_ids[i0] = p0.id;
                let tb = (self.cur_poc - p0.poc).clamp(-128, 127);
                let td = (p1.poc - p0.poc).clamp(-128, 127);
                self.dsf[i0] = if p0.long_ref || td == 0 {
                    i32::MAX
                } else {
                    let tx = (16384 + (td / 2).abs()) / td;
                    ((tb * tx + 32) >> 6).clamp(-1024, 1023)
                };
            }
        }
    }

    /// スライスデータを復号する
    pub fn decode(&mut self) -> Result<(), Error> {
        self.setup_slice();
        self.sc.coef_l = [0; 256];
        self.sc.coef_c = [[0; 64]; 2];
        self.sc.dc_l = [0; 16];
        self.sc.dc_c = [[0; 4]; 2];
        let total = self.ma.w * self.ma.h;
        let mut addr = self.h.first_mb as usize;
        if addr >= total {
            return Err(Error::Invalid);
        }
        let nl = if self.stype == B { 2 } else { 1 };
        let _ = nl;
        if self.cabac {
            // cabac_alignment_one_bit
            let pos = (self.br.pos() + 7) >> 3;
            self.cb.start(pos);
            let idc = if self.stype == I { None } else { Some(self.h.cabac_init_idc) };
            self.cb.init_contexts(idc, self.h.qp);
            loop {
                if addr >= total {
                    return Err(Error::Invalid);
                }
                self.begin_mb(addr);
                let mut skipped = false;
                if self.stype != I {
                    let inc = (self.na != NA && !is_skip(self.ma.kind[self.na])) as usize
                        + (self.nb != NA && !is_skip(self.ma.kind[self.nb])) as usize;
                    let base = if self.stype == B { 24 } else { 11 };
                    skipped = self.cb.decision(base + inc) != 0;
                }
                if skipped {
                    self.decode_skip()?;
                } else {
                    self.macroblock()?;
                }
                if self.cb.overrun() {
                    return Err(Error::Truncated);
                }
                addr += 1;
                if self.cb.terminate() {
                    break;
                }
            }
        } else {
            loop {
                if self.stype != I {
                    let run = self.br.ue() as usize;
                    if run > total - addr {
                        return Err(Error::Invalid);
                    }
                    for _ in 0..run {
                        self.begin_mb(addr);
                        self.decode_skip()?;
                        addr += 1;
                    }
                    if run > 0 && !self.br.more_rbsp_data() {
                        break;
                    }
                    if addr >= total {
                        break;
                    }
                }
                self.begin_mb(addr);
                self.macroblock()?;
                if self.br.overrun() {
                    return Err(Error::Truncated);
                }
                addr += 1;
                if addr >= total || !self.br.more_rbsp_data() {
                    break;
                }
            }
        }
        Ok(())
    }

    fn begin_mb(&mut self, addr: usize) {
        let w = self.ma.w;
        self.addr = addr;
        self.mbx = addr % w;
        self.mby = addr / w;
        let sn = self.slice_num;
        let ok = |s: &Self, a: usize| s.ma.slice[a] == sn;
        self.na = if self.mbx > 0 && ok(self, addr - 1) { addr - 1 } else { NA };
        self.nb = if self.mby > 0 && ok(self, addr - w) { addr - w } else { NA };
        self.nc_ = if self.mby > 0 && self.mbx + 1 < w && ok(self, addr - w + 1) { addr - w + 1 } else { NA };
        self.nd = if self.mby > 0 && self.mbx > 0 && ok(self, addr - w - 1) { addr - w - 1 } else { NA };
        self.ma.slice[addr] = sn;
        let intra_ok = |s: &Self, a: usize| a != NA && (!s.constrained || s.ma.kind[a] <= K_PCM);
        self.ia = Avail {
            left: intra_ok(self, self.na),
            top: intra_ok(self, self.nb),
            tl: intra_ok(self, self.nd),
            tr: intra_ok(self, self.nc_),
        };
        self.fill_caches();
    }

    fn fill_caches(&mut self) {
        let (na, nb, nc, nd) = (self.na, self.nb, self.nc_, self.nd);
        let nl = if self.stype == B { 2 } else { 1 };
        let sc = &mut *self.sc;
        for l in 0..nl {
            let rc = &mut sc.ref_cache[l];
            let mc = &mut sc.mv_cache[l];
            let g0 = &mut sc.refgt0[l];
            rc.fill(-2);
            g0.fill(0);
            mc.fill([0; 2]);
            if self.cabac {
                sc.mvd_cache[l].fill([0; 2]);
            }
            let gt = |a: usize, i: usize, r: &Pic, ma: &MbArrays| {
                (r.ref_idx[l][a][i] > 0 && (ma.flags[a] >> (4 + i)) & 1 == 0) as u8
            };
            if na != NA {
                for y in 0..4 {
                    let i8 = (y >> 1) * 2 + 1;
                    rc[ci(-1, y as i32)] = self.cur.ref_idx[l][na][i8];
                    mc[ci(-1, y as i32)] = self.cur.mv[l][na][y * 4 + 3];
                    g0[ci(-1, y as i32)] = gt(na, i8, self.cur, self.ma);
                    if self.cabac {
                        sc.mvd_cache[l][ci(-1, y as i32)] = self.ma.mvd[na][l][y * 4 + 3];
                    }
                }
            }
            if nb != NA {
                for x in 0..4 {
                    let i8 = 2 + (x >> 1);
                    rc[ci(x as i32, -1)] = self.cur.ref_idx[l][nb][i8];
                    mc[ci(x as i32, -1)] = self.cur.mv[l][nb][12 + x];
                    g0[ci(x as i32, -1)] = gt(nb, i8, self.cur, self.ma);
                    if self.cabac {
                        sc.mvd_cache[l][ci(x as i32, -1)] = self.ma.mvd[nb][l][12 + x];
                    }
                }
            }
            if nc != NA {
                rc[ci(4, -1)] = self.cur.ref_idx[l][nc][2];
                mc[ci(4, -1)] = self.cur.mv[l][nc][12];
            }
            if nd != NA {
                rc[ci(-1, -1)] = self.cur.ref_idx[l][nd][3];
                mc[ci(-1, -1)] = self.cur.mv[l][nd][15];
            }
        }
        // 係数の数
        for p in 0..3 {
            let c = &mut sc.nnz_cache[p];
            c.fill(NNZ_NA);
            let (n, base) = if p == 0 { (4usize, 0usize) } else { (2, 16 + (p - 1) * 4) };
            if na != NA {
                for y in 0..n {
                    c[ci(-1, y as i32)] = self.ma.nnz[na][base + y * n + n - 1];
                }
            }
            if nb != NA {
                for x in 0..n {
                    c[ci(x as i32, -1)] = self.ma.nnz[nb][base + (n - 1) * n + x];
                }
            }
            for y in 0..n {
                for x in 0..n {
                    c[ci(x as i32, y as i32)] = 0;
                }
            }
        }
        // イントラ予測モード
        // 制約付きイントラ予測では、インターの隣は「使えない」扱い（予測モードは DC）
        let ic = &mut sc.ipred_cache;
        ic.fill(-1);
        let use_n = |a: usize| a != NA && (!self.constrained || self.ma.kind[a] <= K_PCM);
        if use_n(na) {
            for y in 0..4 {
                ic[ci(-1, y)] = self.ma.ipred[na][y as usize * 4 + 3];
            }
        }
        if use_n(nb) {
            for x in 0..4 {
                ic[ci(x, -1)] = self.ma.ipred[nb][12 + x as usize];
            }
        }
        self.dir_ready = false;
    }
}

#[inline(always)]
fn is_skip(k: u8) -> bool {
    k == K_PSKIP || k == K_BSKIP
}

// ---- 構文要素の読み出し ----
impl<'a> SliceDec<'a> {
    /// mb_type。戻り値は (イントラか, 種別)。イントラは I スライスの番号（0..=25）、インターは P/B の番号
    fn read_mb_type(&mut self) -> Result<(bool, u32), Error> {
        if !self.cabac {
            let t = self.br.ue();
            return match self.stype {
                I if t <= 25 => Ok((true, t)),
                P if t < 5 => Ok((false, t)),
                P if t <= 30 => Ok((true, t - 5)),
                B if t < 23 => Ok((false, t)),
                B if t <= 48 => Ok((true, t - 23)),
                _ => Err(Error::Invalid),
            };
        }
        match self.stype {
            I => {
                let inc = (self.na != NA && self.ma.kind[self.na] > K_I8) as usize
                    + (self.nb != NA && self.ma.kind[self.nb] > K_I8) as usize;
                Ok((true, self.cabac_intra_type(3, true, inc)))
            }
            P => {
                if self.cb.decision(14) == 0 {
                    let t = if self.cb.decision(15) == 0 {
                        3 * self.cb.decision(16)
                    } else {
                        2 - self.cb.decision(17)
                    };
                    Ok((false, t))
                } else {
                    Ok((true, self.cabac_intra_type(17, false, 0)))
                }
            }
            _ => {
                let inc = (self.na != NA && !matches!(self.ma.kind[self.na], K_BSKIP | K_BDIRECT)) as usize
                    + (self.nb != NA && !matches!(self.ma.kind[self.nb], K_BSKIP | K_BDIRECT)) as usize;
                if self.cb.decision(27 + inc) == 0 {
                    return Ok((false, 0));
                }
                if self.cb.decision(27 + 3) == 0 {
                    return Ok((false, 1 + self.cb.decision(27 + 5)));
                }
                let mut bits = self.cb.decision(27 + 4) << 3;
                bits |= self.cb.decision(27 + 5) << 2;
                bits |= self.cb.decision(27 + 5) << 1;
                bits |= self.cb.decision(27 + 5);
                Ok(match bits {
                    0..=7 => (false, bits + 3),
                    13 => (true, self.cabac_intra_type(32, false, 0)),
                    14 => (false, 11),
                    15 => (false, 22),
                    _ => (false, ((bits << 1) | self.cb.decision(27 + 5)) - 4),
                })
            }
        }
    }

    fn cabac_intra_type(&mut self, base: usize, intra_slice: bool, inc: usize) -> u32 {
        let st = if intra_slice {
            if self.cb.decision(base + inc) == 0 {
                return 0;
            }
            base + 2
        } else {
            if self.cb.decision(base) == 0 {
                return 0;
            }
            base
        };
        if self.cb.terminate() {
            return 25;
        }
        let s = intra_slice as usize;
        let mut t = 1 + 12 * self.cb.decision(st + 1);
        if self.cb.decision(st + 2) != 0 {
            t += 4 + 4 * self.cb.decision(st + 2 + s);
        }
        t += 2 * self.cb.decision(st + 3 + s);
        t += self.cb.decision(st + 3 + 2 * s);
        t
    }

    fn read_sub_mb_type(&mut self) -> Result<u32, Error> {
        if !self.cabac {
            let t = self.br.ue();
            let max = if self.stype == B { 12 } else { 3 };
            return if t <= max { Ok(t) } else { Err(Error::Invalid) };
        }
        if self.stype == P {
            if self.cb.decision(21) != 0 {
                return Ok(0);
            }
            if self.cb.decision(22) == 0 {
                return Ok(1);
            }
            return Ok(if self.cb.decision(23) != 0 { 2 } else { 3 });
        }
        if self.cb.decision(36) == 0 {
            return Ok(0);
        }
        if self.cb.decision(37) == 0 {
            return Ok(1 + self.cb.decision(39));
        }
        let mut t = 3;
        if self.cb.decision(38) != 0 {
            if self.cb.decision(39) != 0 {
                return Ok(11 + self.cb.decision(39));
            }
            t += 4;
        }
        t += 2 * self.cb.decision(39);
        t += self.cb.decision(39);
        Ok(t)
    }

    fn read_t8_flag(&mut self) -> bool {
        if !self.cabac {
            return self.br.bit();
        }
        let inc = (self.na != NA && self.ma.flags[self.na] & 1 != 0) as usize + (self.nb != NA && self.ma.flags[self.nb] & 1 != 0) as usize;
        self.cb.decision(399 + inc) != 0
    }

    fn read_chroma_mode(&mut self) -> Result<u8, Error> {
        if !self.cabac {
            let v = self.br.ue();
            return if v <= 3 { Ok(v as u8) } else { Err(Error::Invalid) };
        }
        let inc = (self.na != NA && self.ma.chroma_mode[self.na] != 0) as usize + (self.nb != NA && self.ma.chroma_mode[self.nb] != 0) as usize;
        if self.cb.decision(64 + inc) == 0 {
            return Ok(0);
        }
        if self.cb.decision(64 + 3) == 0 {
            return Ok(1);
        }
        Ok(if self.cb.decision(64 + 3) == 0 { 2 } else { 3 })
    }

    /// ref_idx。`x, y` は区画の左上（4x4 単位）
    fn read_ref(&mut self, l: usize, x: i32, y: i32) -> Result<i8, Error> {
        let n = self.h.num_ref_idx[l];
        if n <= 1 {
            return Ok(0);
        }
        let v = if self.cabac {
            let g = &self.sc.refgt0[l];
            let inc = g[ci(x - 1, y)] as usize + 2 * g[ci(x, y - 1)] as usize;
            let mut v = 0u32;
            if self.cb.decision(54 + inc) != 0 {
                v = 1;
                let mut ctx = 54 + 4;
                while self.cb.decision(ctx) != 0 {
                    v += 1;
                    ctx = 54 + 5;
                    if v >= 32 {
                        return Err(Error::Invalid);
                    }
                }
            }
            v
        } else {
            self.br.te(n - 1)
        };
        if v >= n { Err(Error::Invalid) } else { Ok(v as i8) }
    }

    fn read_mvd(&mut self, l: usize, x: i32, y: i32, comp: usize) -> Result<i32, Error> {
        if !self.cabac {
            return Ok(self.br.se());
        }
        let m = &self.sc.mvd_cache[l];
        let sum = m[ci(x - 1, y)][comp] as i32 + m[ci(x, y - 1)][comp] as i32;
        let base = if comp == 0 { 40 } else { 47 };
        let inc = if sum < 3 { 0 } else if sum > 32 { 2 } else { 1 };
        if self.cb.decision(base + inc) == 0 {
            return Ok(0);
        }
        let mut v = 1i32;
        let mut ctx = base + 3;
        while v < 9 && self.cb.decision(ctx) != 0 {
            if v < 4 {
                ctx += 1;
            }
            v += 1;
        }
        if v >= 9 {
            let mut k = 3;
            while self.cb.bypass() != 0 {
                v += 1 << k;
                k += 1;
                if k > 24 {
                    return Err(Error::Invalid);
                }
            }
            while k > 0 {
                k -= 1;
                v += (self.cb.bypass() as i32) << k;
            }
        }
        Ok(if self.cb.bypass() != 0 { -v } else { v })
    }

    fn read_qp_delta(&mut self) -> Result<i32, Error> {
        if !self.cabac {
            let d = self.br.se();
            return if (-26..=25).contains(&d) { Ok(d) } else { Err(Error::Invalid) };
        }
        let mut v = 0i32;
        if self.cb.decision(60 + self.prev_dqp_nz as usize) != 0 {
            v = 1;
            let mut ctx = 62;
            while self.cb.decision(ctx) != 0 {
                v += 1;
                ctx = 63;
                if v > 52 {
                    return Err(Error::Invalid);
                }
            }
        }
        let d = if v & 1 != 0 { (v + 1) >> 1 } else { -(v >> 1) };
        if (-26..=25).contains(&d) { Ok(d) } else { Err(Error::Invalid) }
    }

    fn read_cbp(&mut self) -> Result<u32, Error> {
        if !self.cabac {
            let k = self.br.ue() as usize;
            if k >= 48 {
                return Err(Error::Invalid);
            }
            return Ok(if self.kind <= K_I8 { CBP_INTRA[k] } else { CBP_INTER[k] } as u32);
        }
        let mut cbp = 0u32;
        for b8 in 0..4usize {
            let a = if b8 & 1 != 0 {
                (cbp >> (b8 - 1)) & 1
            } else if self.na != NA {
                (self.ma.cbp[self.na] as u32 >> (b8 + 1)) & 1
            } else {
                1
            };
            let b = if b8 >= 2 {
                (cbp >> (b8 - 2)) & 1
            } else if self.nb != NA {
                (self.ma.cbp[self.nb] as u32 >> (b8 + 2)) & 1
            } else {
                1
            };
            let inc = (a == 0) as usize + 2 * (b == 0) as usize;
            cbp |= self.cb.decision(73 + inc) << b8;
        }
        let ca = if self.na != NA { (self.ma.cbp[self.na] as u32 >> 4) & 3 } else { 0 };
        let cbb = if self.nb != NA { (self.ma.cbp[self.nb] as u32 >> 4) & 3 } else { 0 };
        if self.cb.decision(77 + (ca != 0) as usize + 2 * (cbb != 0) as usize) != 0 {
            let c = 1 + self.cb.decision(77 + 4 + (ca == 2) as usize + 2 * (cbb == 2) as usize);
            cbp |= c << 4;
        }
        Ok(cbp)
    }

    /// イントラ 4x4/8x8 の予測モードを読み、`intra_modes` に入れる（ブロックごとに 4x4 の位置へ複製）
    fn read_intra_modes(&mut self) -> Result<(), Error> {
        let n = if self.t8 { 4 } else { 16 };
        for i in 0..n {
            let (x, y, step) = if self.t8 {
                ((i & 1) as i32 * 2, (i >> 1) as i32 * 2, 2)
            } else {
                (BLK_X[i] as i32, BLK_Y[i] as i32, 1)
            };
            let a = self.sc.ipred_cache[ci(x - 1, y)];
            let b = self.sc.ipred_cache[ci(x, y - 1)];
            let pred = if a < 0 || b < 0 { 2 } else { a.min(b) };
            let (flag, rem) = if self.cabac {
                if self.cb.decision(68) != 0 {
                    (true, 0)
                } else {
                    let r = self.cb.decision(69) | self.cb.decision(69) << 1 | self.cb.decision(69) << 2;
                    (false, r as i8)
                }
            } else if self.br.bit() {
                (true, 0)
            } else {
                (false, self.br.read(3) as i8)
            };
            let mode = if flag { pred } else if rem < pred { rem } else { rem + 1 };
            for dy in 0..step {
                for dx in 0..step {
                    self.sc.ipred_cache[ci(x + dx, y + dy)] = mode;
                    self.intra_modes[((y + dy) * 4 + x + dx) as usize] = mode;
                }
            }
        }
        Ok(())
    }
}

// ---- 残差 ----
#[inline(always)]
fn deq4(level: i32, ls: i32, qd: i32) -> i32 {
    let v = level.wrapping_mul(ls);
    if qd >= 4 { v.wrapping_shl((qd - 4) as u32) } else { v.wrapping_add(1 << (3 - qd)) >> (4 - qd) }
}

#[inline(always)]
fn deq8(level: i32, ls: i32, qd: i32) -> i32 {
    let v = level.wrapping_mul(ls);
    if qd >= 6 { v.wrapping_shl((qd - 6) as u32) } else { v.wrapping_add(1 << (5 - qd)) >> (6 - qd) }
}

impl<'a> SliceDec<'a> {
    fn cbf_inc(&self, cat: usize, plane: usize, bx: i32, by: i32) -> usize {
        let intra = (self.kind <= K_PCM) as usize;
        if cat == 0 || cat == 3 {
            let bit = if cat == 0 { 8 } else { 8 + plane };
            let a = if self.na != NA { (self.ma.cbp[self.na] as usize >> bit) & 1 } else { intra };
            let b = if self.nb != NA { (self.ma.cbp[self.nb] as usize >> bit) & 1 } else { intra };
            a + 2 * b
        } else {
            let c = &self.sc.nnz_cache[plane];
            let f = |v: u8| if v == NNZ_NA { intra } else { (v != 0) as usize };
            f(c[ci(bx - 1, by)]) + 2 * f(c[ci(bx, by - 1)])
        }
    }

    fn nc(&self, plane: usize, x: i32, y: i32) -> i32 {
        let c = &self.sc.nnz_cache[plane];
        let (a, b) = (c[ci(x - 1, y)], c[ci(x, y - 1)]);
        match (a < NNZ_NA, b < NNZ_NA) {
            (true, true) => (a as i32 + b as i32 + 1) >> 1,
            (true, false) => a as i32,
            (false, true) => b as i32,
            _ => 0,
        }
    }

    fn cabac_residual(&mut self, cat: usize, inc: usize, max: usize, out: &mut [(u8, i32)]) -> usize {
        if cat != 5 && self.cb.decision(85 + CBF_OFF[cat] + inc) == 0 {
            return 0;
        }
        let (sig, last, abs) = if cat == 5 { (402, 417, 426) } else { (105 + SIG_OFF[cat], 166 + SIG_OFF[cat], 227 + ABS_OFF[cat]) };
        let mut idx = [0u8; 64];
        let mut n = 0usize;
        let mut i = 0usize;
        let mut done = false;
        while i + 1 < max {
            let (si, li) = if cat == 5 {
                (SIG8[i] as usize, LAST8[i] as usize)
            } else if cat == 3 {
                (i.min(2), i.min(2))
            } else {
                (i, i)
            };
            if self.cb.decision(sig + si) != 0 {
                idx[n] = i as u8;
                n += 1;
                if self.cb.decision(last + li) != 0 {
                    done = true;
                    break;
                }
            }
            i += 1;
        }
        if !done {
            idx[n] = (max - 1) as u8;
            n += 1;
        }
        let (mut gt1, mut eq1) = (0usize, 0usize);
        let cap = 4 - (cat == 3) as usize;
        for k in (0..n).rev() {
            let c1 = abs + if gt1 != 0 { 0 } else { (1 + eq1).min(4) };
            let mut v = 1i32;
            if self.cb.decision(c1) == 0 {
                eq1 += 1;
            } else {
                let cr = abs + 5 + gt1.min(cap);
                v = 2;
                while v < 15 && self.cb.decision(cr) != 0 {
                    v += 1;
                }
                if v >= 15 {
                    let mut kk = 0;
                    while self.cb.bypass() != 0 {
                        v = v.wrapping_add(1 << kk);
                        kk += 1;
                        if kk > 24 {
                            break;
                        }
                    }
                    while kk > 0 {
                        kk -= 1;
                        v = v.wrapping_add((self.cb.bypass() as i32) << kk);
                    }
                }
                gt1 += 1;
            }
            let s = self.cb.bypass();
            out[n - 1 - k] = (idx[k], if s != 0 { -v } else { v });
        }
        // out は高周波から低周波の順にならべ替えず、位置つきで返す
        n
    }

    /// 1 ブロックの係数を読む。戻り値は係数の数（0 なら coded_block_flag = 0）
    fn read_block(&mut self, cat: usize, plane: usize, bx: i32, by: i32, max: usize, out: &mut [(u8, i32)]) -> Result<usize, Error> {
        if self.cabac {
            let inc = self.cbf_inc(cat, plane, bx, by);
            Ok(self.cabac_residual(cat, inc, max, out))
        } else {
            let nc = if cat == 3 { -1 } else if cat == 0 { self.nc(0, 0, 0) } else { self.nc(plane, bx, by) };
            cavlc::residual_block(&mut self.br, self.tabs, nc, max, out)
        }
    }

    fn residual(&mut self) -> Result<(), Error> {
        let intra = self.kind <= K_PCM;
        let (ll, lc) = if intra { (0usize, [1usize, 2]) } else { (3, [4, 5]) };
        let qd = self.qp / 6;
        let qm = (self.qp % 6) as usize;
        let mut out = [(0u8, 0i32); 64];
        let i16 = self.kind == K_I16;
        // 輝度
        if i16 {
            let n = self.read_block(0, 0, 0, 0, 16, &mut out)?;
            if n > 0 {
                self.cbp |= 1 << 8;
                for &(p, v) in &out[..n] {
                    self.sc.dc_l[ZZ4[p as usize] as usize] = v;
                }
                let dc = &mut self.sc.dc_l;
                idct::luma_dc_hadamard(dc);
                let ls = self.dq.d4[ll][qm][0];
                for v in dc.iter_mut() {
                    let t = v.wrapping_mul(ls);
                    *v = if qd >= 6 { t.wrapping_shl((qd - 6) as u32) } else { t.wrapping_add(1 << (5 - qd)) >> (6 - qd) };
                }
                for y in 0..4 {
                    for x in 0..4 {
                        self.sc.coef_l[(y * 4 + x) * 16] = self.sc.dc_l[y * 4 + x];
                    }
                }
                self.sc.dc_l = [0; 16];
            }
        }
        for q in 0..4usize {
            if self.cbp & (1 << q) == 0 {
                continue;
            }
            let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
            if self.t8 {
                let tab = &self.dq.d8[if intra { 0 } else { 1 }][qm];
                if self.cabac {
                    let n = self.cabac_residual(5, 0, 64, &mut out);
                    for &(p, v) in &out[..n] {
                        let z = ZZ8[p as usize] as usize;
                        self.sc.coef_l[q * 64 + z] = deq8(v, tab[z], qd);
                    }
                    for k in 0..4 {
                        self.sc.nnz_cache[0][ci(qx + (k & 1), qy + (k >> 1))] = n as u8;
                    }
                } else {
                    for k in 0..4usize {
                        let (x, y) = (qx + (k & 1) as i32, qy + (k >> 1) as i32);
                        let nc = self.nc(0, x, y);
                        let n = cavlc::residual_block(&mut self.br, self.tabs, nc, 16, &mut out)?;
                        for &(p, v) in &out[..n] {
                            let z = ZZ8[4 * p as usize + k] as usize;
                            self.sc.coef_l[q * 64 + z] = deq8(v, tab[z], qd);
                        }
                        self.sc.nnz_cache[0][ci(x, y)] = n as u8;
                    }
                }
            } else {
                let tab = &self.dq.d4[ll][qm];
                for k in 0..4usize {
                    let (x, y) = (qx + (k & 1) as i32, qy + (k >> 1) as i32);
                    let (cat, max, start) = if i16 { (1, 15, 1) } else { (2, 16, 0) };
                    let n = self.read_block(cat, 0, x, y, max, &mut out)?;
                    let base = (y * 4 + x) as usize * 16;
                    for &(p, v) in &out[..n] {
                        let z = ZZ4[p as usize + start] as usize;
                        self.sc.coef_l[base + z] = deq4(v, tab[z], qd);
                    }
                    self.sc.nnz_cache[0][ci(x, y)] = n as u8;
                }
            }
        }
        // 色差
        let cc = (self.cbp >> 4) & 3;
        if cc != 0 {
            for c in 0..2usize {
                let n = self.read_block(3, 1 + c, 0, 0, 4, &mut out)?;
                if n > 0 {
                    self.cbp |= 1 << (9 + c);
                    for &(p, v) in &out[..n] {
                        self.sc.dc_c[c][p as usize] = v;
                    }
                    let dc = &mut self.sc.dc_c[c];
                    idct::chroma_dc_hadamard(dc);
                    let ls = self.dq.d4[lc[c]][(self.qpc[c] % 6) as usize][0];
                    let qdc = self.qpc[c] / 6;
                    for (b, v) in dc.iter_mut().enumerate() {
                        self.sc.coef_c[c][b * 16] = (v.wrapping_mul(ls).wrapping_shl(qdc as u32)) >> 5;
                        *v = 0;
                    }
                }
            }
        }
        if cc == 2 {
            for c in 0..2usize {
                let tab = &self.dq.d4[lc[c]][(self.qpc[c] % 6) as usize];
                let qdc = self.qpc[c] / 6;
                for b in 0..4usize {
                    let (x, y) = ((b & 1) as i32, (b >> 1) as i32);
                    let n = self.read_block(4, 1 + c, x, y, 15, &mut out)?;
                    for &(p, v) in &out[..n] {
                        let z = ZZ4[p as usize + 1] as usize;
                        self.sc.coef_c[c][b * 16 + z] = deq4(v, tab[z], qdc);
                    }
                    self.sc.nnz_cache[1 + c][ci(x, y)] = n as u8;
                }
            }
        }
        Ok(())
    }
}

// ---- 動きベクトルの予測 ----
impl<'a> SliceDec<'a> {
    /// 区画 (x, y, w) の動きベクトル予測
    fn pred_mv(&self, l: usize, x: i32, y: i32, w: i32, r: i32) -> [i32; 2] {
        let rc = &self.sc.ref_cache[l];
        let mc = &self.sc.mv_cache[l];
        let (ra, rb) = (rc[ci(x - 1, y)] as i32, rc[ci(x, y - 1)] as i32);
        let mut rcn = rc[ci(x + w, y - 1)] as i32;
        let mut mvc = mc[ci(x + w, y - 1)];
        if rcn == -2 {
            rcn = rc[ci(x - 1, y - 1)] as i32;
            mvc = mc[ci(x - 1, y - 1)];
        }
        let (mva, mvb) = (mc[ci(x - 1, y)], mc[ci(x, y - 1)]);
        if ra == -2 && rb == -2 && rcn == -2 {
            // どれも使えない
            return [0, 0];
        }
        if rb == -2 && rcn == -2 {
            return [mva[0] as i32, mva[1] as i32];
        }
        let matches = (ra == r) as u32 + (rb == r) as u32 + (rcn == r) as u32;
        if matches == 1 {
            let m = if ra == r { mva } else if rb == r { mvb } else { mvc };
            return [m[0] as i32, m[1] as i32];
        }
        [
            median(mva[0] as i32, mvb[0] as i32, mvc[0] as i32),
            median(mva[1] as i32, mvb[1] as i32, mvc[1] as i32),
        ]
    }

    /// 16x8 / 8x16 の方向つき予測
    fn pred_mv_dir(&self, l: usize, x: i32, y: i32, w: i32, h: i32, r: i32) -> [i32; 2] {
        let rc = &self.sc.ref_cache[l];
        let mc = &self.sc.mv_cache[l];
        if w == 4 && h == 2 {
            // 16x8
            if y == 0 {
                if rc[ci(x, y - 1)] as i32 == r {
                    let m = mc[ci(x, y - 1)];
                    return [m[0] as i32, m[1] as i32];
                }
            } else if rc[ci(x - 1, y)] as i32 == r {
                let m = mc[ci(x - 1, y)];
                return [m[0] as i32, m[1] as i32];
            }
        } else if w == 2 && h == 4 {
            if x == 0 {
                if rc[ci(x - 1, y)] as i32 == r {
                    let m = mc[ci(x - 1, y)];
                    return [m[0] as i32, m[1] as i32];
                }
            } else {
                let mut rcn = rc[ci(x + w, y - 1)] as i32;
                let mut m = mc[ci(x + w, y - 1)];
                if rcn == -2 {
                    rcn = rc[ci(x - 1, y - 1)] as i32;
                    m = mc[ci(x - 1, y - 1)];
                }
                if rcn == r {
                    return [m[0] as i32, m[1] as i32];
                }
            }
        }
        self.pred_mv(l, x, y, w, r)
    }

    fn fill_rect_mv(&mut self, l: usize, x: i32, y: i32, w: i32, h: i32, r: i8, mv: [i32; 2]) {
        let mv = [mv[0] as i16, mv[1] as i16];
        for yy in y..y + h {
            for xx in x..x + w {
                self.sc.ref_cache[l][ci(xx, yy)] = r;
                self.sc.mv_cache[l][ci(xx, yy)] = mv;
            }
        }
    }

    fn fill_rect_mvd(&mut self, l: usize, x: i32, y: i32, w: i32, h: i32, mvd: [i32; 2]) {
        let v = [mvd[0].unsigned_abs().min(255) as u8, mvd[1].unsigned_abs().min(255) as u8];
        for yy in y..y + h {
            for xx in x..x + w {
                self.sc.mvd_cache[l][ci(xx, yy)] = v;
            }
        }
    }

    fn fill_rect_gt0(&mut self, l: usize, x: i32, y: i32, w: i32, h: i32, r: i8) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.sc.refgt0[l][ci(xx, yy)] = (r > 0) as u8;
            }
        }
    }

    // ---- ダイレクト予測 ----
    fn col_info(&self, cx: usize, cy: usize) -> (i32, [i16; 2], i32) {
        let col = &self.dpb[self.rl[1][0]];
        let a = self.addr;
        let i8 = (cy >> 1) * 2 + (cx >> 1);
        let r0 = col.ref_idx[0][a][i8];
        if r0 >= 0 {
            (r0 as i32, col.mv[0][a][cy * 4 + cx], col.ref_id[0][a][i8])
        } else {
            let r1 = col.ref_idx[1][a][i8];
            if r1 >= 0 { (r1 as i32, col.mv[1][a][cy * 4 + cx], col.ref_id[1][a][i8]) } else { (-1, [0, 0], -1) }
        }
    }

    fn derive_direct(&mut self) {
        self.dir_ready = true;
        let inference = self.sps.direct_8x8_inference;
        let n0 = self.h.num_ref_idx[0] as usize;
        if self.h.direct_spatial {
            let mut refs = [-1i32; 2];
            for l in 0..2 {
                let rc = &self.sc.ref_cache[l];
                let a = rc[ci(-1, 0)] as i32;
                let b = rc[ci(0, -1)] as i32;
                let mut c = rc[ci(4, -1)] as i32;
                if c == -2 {
                    c = rc[ci(-1, -1)] as i32;
                }
                let minpos = |x: i32, y: i32| if x >= 0 && y >= 0 { x.min(y) } else { x.max(y) };
                let r = minpos(a, minpos(b, c));
                refs[l] = if r < 0 { -1 } else { r };
            }
            let mut mvp = [[0i32; 2]; 2];
            if refs[0] < 0 && refs[1] < 0 {
                refs = [0, 0];
            } else {
                for l in 0..2 {
                    if refs[l] >= 0 {
                        mvp[l] = self.pred_mv(l, 0, 0, 4, refs[l]);
                    }
                }
            }
            let col_short = !self.dpb[self.rl[1][0]].long_ref;
            for q in 0..4usize {
                for l in 0..2 {
                    self.dir_ref[l][q] = refs[l] as i8;
                }
                for sub in 0..4usize {
                    let bx = (q & 1) * 2 + (sub & 1);
                    let by = (q >> 1) * 2 + (sub >> 1);
                    let (cx, cy) = if inference { ((bx >> 1) * 3, (by >> 1) * 3) } else { (bx, by) };
                    let mut colzero = false;
                    if col_short {
                        let (r, mv, _) = self.col_info(cx, cy);
                        colzero = r == 0 && (-1..=1).contains(&mv[0]) && (-1..=1).contains(&mv[1]);
                    }
                    for l in 0..2 {
                        let m = if refs[l] < 0 || (refs[l] == 0 && colzero) { [0, 0] } else { mvp[l] };
                        self.dir_mv[l][by * 4 + bx] = [m[0] as i16, m[1] as i16];
                    }
                }
            }
        } else {
            for q in 0..4usize {
                for sub in 0..4usize {
                    let bx = (q & 1) * 2 + (sub & 1);
                    let by = (q >> 1) * 2 + (sub >> 1);
                    let (cx, cy) = if inference { ((bx >> 1) * 3, (by >> 1) * 3) } else { (bx, by) };
                    let (rc, mvc, rid) = self.col_info(cx, cy);
                    let ref0 = if rc < 0 {
                        0
                    } else {
                        self.l0_ids[..n0].iter().position(|&i| i == rid).unwrap_or(0)
                    };
                    let dsf = self.dsf[ref0];
                    let (m0, m1) = if dsf == i32::MAX {
                        ([mvc[0] as i32, mvc[1] as i32], [0, 0])
                    } else {
                        let a = (dsf * mvc[0] as i32 + 128) >> 8;
                        let b = (dsf * mvc[1] as i32 + 128) >> 8;
                        ([a, b], [a - mvc[0] as i32, b - mvc[1] as i32])
                    };
                    self.dir_ref[0][q] = ref0 as i8;
                    self.dir_ref[1][q] = 0;
                    self.dir_mv[0][by * 4 + bx] = [m0[0] as i16, m0[1] as i16];
                    self.dir_mv[1][by * 4 + bx] = [m1[0] as i16, m1[1] as i16];
                }
            }
        }
    }

    /// ダイレクトの 8x8 ブロック q のリスト l の動きをキャッシュに入れる
    fn apply_direct8(&mut self, q: usize, l: usize) {
        if !self.dir_ready {
            self.derive_direct();
        }
        let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
        let r = self.dir_ref[l][q];
        for sub in 0..4 {
            let (x, y) = (qx + (sub & 1), qy + (sub >> 1));
            self.sc.ref_cache[l][ci(x, y)] = r;
            self.sc.mv_cache[l][ci(x, y)] = self.dir_mv[l][(y * 4 + x) as usize];
        }
    }

    fn add_direct_rects(&mut self, q: usize) {
        let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
        if self.sps.direct_8x8_inference {
            self.add_rect(qx, qy, 2, 2);
        } else {
            for sub in 0..4 {
                self.add_rect(qx + (sub & 1), qy + (sub >> 1), 1, 1);
            }
        }
    }

    fn add_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.rects[self.n_rects] = Rect { x: x as u8, y: y as u8, w: w as u8, h: h as u8 };
        self.n_rects += 1;
    }

    /// B_Skip / B_Direct_16x16
    fn direct16(&mut self) {
        self.derive_direct();
        for q in 0..4usize {
            let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
            for l in 0..2 {
                let r = self.dir_ref[l][q];
                for sub in 0..4 {
                    let (x, y) = (qx + (sub & 1), qy + (sub >> 1));
                    self.sc.ref_cache[l][ci(x, y)] = r;
                    self.sc.mv_cache[l][ci(x, y)] = self.dir_mv[l][(y * 4 + x) as usize];
                }
            }
        }
        self.n_rects = 0;
        let same = (0..2).all(|l| {
            self.dir_ref[l].iter().all(|&r| r == self.dir_ref[l][0]) && self.dir_mv[l].iter().all(|&m| m == self.dir_mv[l][0])
        });
        if same {
            self.add_rect(0, 0, 4, 4);
        } else if self.sps.direct_8x8_inference {
            for q in 0..4 {
                self.add_rect((q & 1) * 2, (q >> 1) * 2, 2, 2);
            }
        } else {
            for i in 0..16 {
                self.add_rect(i & 3, i >> 2, 1, 1);
            }
        }
        self.direct_mask = 0xF;
    }

    fn decode_skip(&mut self) -> Result<(), Error> {
        self.prev_dqp_nz = false;
        self.cbp = 0;
        self.t8 = false;
        self.chroma_mode = 0;
        self.direct_mask = 0;
        self.n_rects = 0;
        self.i16mode = 0;
        if self.stype == P {
            self.kind = K_PSKIP;
            let rc = &self.sc.ref_cache[0];
            let mc = &self.sc.mv_cache[0];
            let (ra, rb) = (rc[ci(-1, 0)], rc[ci(0, -1)]);
            let zero = ra == -2 || rb == -2 || (ra == 0 && mc[ci(-1, 0)] == [0, 0]) || (rb == 0 && mc[ci(0, -1)] == [0, 0]);
            let mv = if zero { [0, 0] } else { self.pred_mv(0, 0, 0, 4, 0) };
            self.fill_rect_mv(0, 0, 0, 4, 4, 0, mv);
            self.add_rect(0, 0, 4, 4);
        } else {
            self.kind = K_BSKIP;
            self.direct16();
        }
        self.finish_inter()
    }
}

// ---- マクロブロック ----
impl<'a> SliceDec<'a> {
    fn update_qpc(&mut self) {
        let o = self.pps.chroma_qp_offset;
        self.qpc = [chroma_qp(self.qp, o[0]), chroma_qp(self.qp, o[1])];
    }

    fn mb_qp_and_residual(&mut self) -> Result<(), Error> {
        if self.cbp & 0x3F != 0 || self.kind == K_I16 {
            let d = self.read_qp_delta()?;
            self.prev_dqp_nz = d != 0;
            self.qp = (self.qp + d + 52) % 52;
            self.update_qpc();
            self.residual()
        } else {
            self.prev_dqp_nz = false;
            Ok(())
        }
    }

    fn macroblock(&mut self) -> Result<(), Error> {
        let (intra, t) = self.read_mb_type()?;
        self.t8 = false;
        self.cbp = 0;
        self.direct_mask = 0;
        self.n_rects = 0;
        self.chroma_mode = 0;
        self.i16mode = 0;
        if intra {
            if t == 25 {
                return self.pcm();
            }
            if t == 0 {
                self.kind = K_I4;
                if self.pps.transform_8x8 {
                    self.t8 = self.read_t8_flag();
                    if self.t8 {
                        self.kind = K_I8;
                    }
                }
                self.read_intra_modes()?;
            } else {
                self.kind = K_I16;
                self.i16mode = ((t - 1) % 4) as u8;
                self.cbp = ((((t - 1) / 4) % 3) << 4) | if t >= 13 { 15 } else { 0 };
            }
            self.chroma_mode = self.read_chroma_mode()?;
            if self.kind != K_I16 {
                self.cbp = self.read_cbp()?;
            }
            self.mb_qp_and_residual()?;
            self.recon_intra();
            self.write_back();
            return Ok(());
        }
        self.kind = if self.stype == P {
            K_P
        } else if t == 0 {
            K_BDIRECT
        } else {
            K_B
        };
        self.parse_inter(t)?;
        self.cbp = self.read_cbp()?;
        if self.cbp & 15 != 0
            && self.pps.transform_8x8
            && self.no_sub8
            && (self.kind != K_BDIRECT || self.sps.direct_8x8_inference)
        {
            self.t8 = self.read_t8_flag();
        }
        self.mb_qp_and_residual()?;
        self.finish_inter()
    }

    fn parse_inter(&mut self, t: u32) -> Result<(), Error> {
        let nl = if self.stype == B { 2 } else { 1 };
        self.no_sub8 = true;
        self.mb_ref = [[0; 4]; 2];
        if self.stype == B && t == 0 {
            self.direct16();
            return Ok(());
        }
        let is8 = (self.stype == P && t >= 3) || (self.stype == B && t == 22);
        if !is8 {
            let r = |x, y, w, h| Rect { x, y, w, h };
            let mut parts = [(r(0, 0, 4, 4), 1u8); 2];
            let np;
            if self.stype == P {
                match t {
                    0 => np = 1,
                    1 => {
                        parts = [(r(0, 0, 4, 2), 1), (r(0, 2, 4, 2), 1)];
                        np = 2;
                    }
                    _ => {
                        parts = [(r(0, 0, 2, 4), 1), (r(2, 0, 2, 4), 1)];
                        np = 2;
                    }
                }
            } else if t <= 3 {
                parts[0].1 = t as u8;
                np = 1;
            } else {
                let p = B_PART_PRED[(t - 4) as usize];
                parts = if t % 2 == 0 {
                    [(r(0, 0, 4, 2), p[0]), (r(0, 2, 4, 2), p[1])]
                } else {
                    [(r(0, 0, 2, 4), p[0]), (r(2, 0, 2, 4), p[1])]
                };
                np = 2;
            }
            for i in 0..np {
                self.add_rect(parts[i].0.x as i32, parts[i].0.y as i32, parts[i].0.w as i32, parts[i].0.h as i32);
            }
            for l in 0..nl {
                for i in 0..np {
                    let (rc, pred) = parts[i];
                    if pred & (1 << l) != 0 {
                        let rf = self.read_ref(l, rc.x as i32, rc.y as i32)?;
                        self.mb_ref[l][i] = rf;
                        if self.cabac {
                            self.fill_rect_gt0(l, rc.x as i32, rc.y as i32, rc.w as i32, rc.h as i32, rf);
                        }
                    }
                }
            }
            for l in 0..nl {
                for i in 0..np {
                    let (rc, pred) = parts[i];
                    let (x, y, w, h) = (rc.x as i32, rc.y as i32, rc.w as i32, rc.h as i32);
                    if pred & (1 << l) != 0 {
                        let rf = self.mb_ref[l][i];
                        let mvp = self.pred_mv_dir(l, x, y, w, h, rf as i32);
                        let dx = self.read_mvd(l, x, y, 0)?;
                        let dy = self.read_mvd(l, x, y, 1)?;
                        self.fill_rect_mv(l, x, y, w, h, rf, [mvp[0] + dx, mvp[1] + dy]);
                        if self.cabac {
                            self.fill_rect_mvd(l, x, y, w, h, [dx, dy]);
                        }
                    } else {
                        self.fill_rect_mv(l, x, y, w, h, -1, [0, 0]);
                    }
                }
            }
            return Ok(());
        }
        // 8x8 のサブマクロブロック
        let mut sub = [0u32; 4];
        for q in 0..4 {
            sub[q] = self.read_sub_mb_type()?;
        }
        let mut pred = [1u8; 4];
        let mut shape = [0u8; 4];
        for q in 0..4 {
            if self.stype == B {
                pred[q] = BSUB_PRED[sub[q] as usize];
                shape[q] = BSUB_SHAPE[sub[q] as usize];
                if sub[q] == 0 {
                    self.direct_mask |= 1 << q;
                    if !self.sps.direct_8x8_inference {
                        self.no_sub8 = false;
                    }
                } else if shape[q] != 0 {
                    self.no_sub8 = false;
                }
            } else {
                shape[q] = sub[q] as u8;
                if shape[q] != 0 {
                    self.no_sub8 = false;
                }
            }
        }
        // 区画
        for q in 0..4usize {
            let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
            if self.stype == B && sub[q] == 0 {
                self.add_direct_rects(q);
                continue;
            }
            match shape[q] {
                0 => self.add_rect(qx, qy, 2, 2),
                1 => {
                    self.add_rect(qx, qy, 2, 1);
                    self.add_rect(qx, qy + 1, 2, 1);
                }
                2 => {
                    self.add_rect(qx, qy, 1, 2);
                    self.add_rect(qx + 1, qy, 1, 2);
                }
                _ => {
                    for k in 0..4 {
                        self.add_rect(qx + (k & 1), qy + (k >> 1), 1, 1);
                    }
                }
            }
        }
        let ref0 = self.stype == P && t == 4;
        for l in 0..nl {
            for q in 0..4usize {
                if pred[q] & (1 << l) != 0 && self.direct_mask & (1 << q) == 0 {
                    let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
                    let rf = if ref0 { 0 } else { self.read_ref(l, qx, qy)? };
                    self.mb_ref[l][q] = rf;
                    if self.cabac {
                        self.fill_rect_gt0(l, qx, qy, 2, 2, rf);
                    }
                }
            }
        }
        for l in 0..nl {
            for q in 0..4usize {
                let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
                if self.direct_mask & (1 << q) != 0 {
                    self.apply_direct8(q, l);
                    continue;
                }
                if pred[q] & (1 << l) == 0 {
                    self.fill_rect_mv(l, qx, qy, 2, 2, -1, [0, 0]);
                    continue;
                }
                let rf = self.mb_ref[l][q];
                let (w, h, n) = match shape[q] {
                    0 => (2, 2, 1),
                    1 => (2, 1, 2),
                    2 => (1, 2, 2),
                    _ => (1, 1, 4),
                };
                for k in 0..n {
                    let (x, y) = match shape[q] {
                        1 => (qx, qy + k),
                        2 => (qx + k, qy),
                        3 => (qx + (k & 1), qy + (k >> 1)),
                        _ => (qx, qy),
                    };
                    let mvp = self.pred_mv(l, x, y, w, rf as i32);
                    let dx = self.read_mvd(l, x, y, 0)?;
                    let dy = self.read_mvd(l, x, y, 1)?;
                    self.fill_rect_mv(l, x, y, w, h, rf, [mvp[0] + dx, mvp[1] + dy]);
                    if self.cabac {
                        self.fill_rect_mvd(l, x, y, w, h, [dx, dy]);
                    }
                }
            }
        }
        Ok(())
    }

    fn pcm(&mut self) -> Result<(), Error> {
        self.kind = K_PCM;
        let pos = if self.cabac { self.cb.pcm_pos() } else { (self.br.pos() + 7) >> 3 };
        if pos + 384 > self.br.len() {
            return Err(Error::Truncated);
        }
        let d = self.br.data();
        let (mbx, mby) = (self.mbx, self.mby);
        let ys = self.ma.w * 16;
        let cs = self.ma.w * 8;
        for y in 0..16 {
            let o = (mby * 16 + y) * ys + mbx * 16;
            self.cur.y[o..o + 16].copy_from_slice(&d[pos + y * 16..pos + y * 16 + 16]);
        }
        for c in 0..2 {
            for y in 0..8 {
                let o = (mby * 8 + y) * cs + mbx * 8;
                let s = pos + 256 + c * 64 + y * 8;
                let dst = if c == 0 { &mut self.cur.u } else { &mut self.cur.v };
                dst[o..o + 8].copy_from_slice(&d[s..s + 8]);
            }
        }
        if self.cabac {
            self.cb.start(pos + 384);
        } else {
            self.br.set_pos((pos + 384) * 8);
        }
        for p in 0..3 {
            let n = if p == 0 { 4 } else { 2 };
            for y in 0..n {
                for x in 0..n {
                    self.sc.nnz_cache[p][ci(x, y)] = 16;
                }
            }
        }
        self.cbp = 0x2F | 0x700;
        self.prev_dqp_nz = false;
        self.write_back();
        Ok(())
    }
}

// ---- 再構成 ----
impl<'a> SliceDec<'a> {
    /// 輝度 4x4 ブロック（ラスタ位置 b）の残差を足す
    #[inline]
    fn add4(&mut self, b: usize) {
        let ys = self.ma.w * 16;
        let (x, y) = (b & 3, b >> 2);
        let off = (self.mby * 16 + y * 4) * ys + self.mbx * 16 + x * 4;
        let c = &mut self.sc.coef_l[b * 16..b * 16 + 16];
        if self.sc.nnz_cache[0][ci(x as i32, y as i32)] != 0 {
            idct::idct4_add(&mut self.cur.y, off, ys, c);
        } else if c[0] != 0 {
            idct::idct4_dc_add(&mut self.cur.y, off, ys, c[0]);
            c[0] = 0;
        }
    }

    /// 輝度 8x8 ブロック q の残差を足す
    #[inline]
    fn add8(&mut self, q: usize) {
        let (qx, qy) = ((q & 1) as i32 * 2, (q >> 1) as i32 * 2);
        let n = &self.sc.nnz_cache[0];
        if n[ci(qx, qy)] | n[ci(qx + 1, qy)] | n[ci(qx, qy + 1)] | n[ci(qx + 1, qy + 1)] == 0 {
            return;
        }
        let ys = self.ma.w * 16;
        let off = (self.mby * 16 + qy as usize * 4) * ys + self.mbx * 16 + qx as usize * 4;
        idct::idct8_add(&mut self.cur.y, off, ys, &mut self.sc.coef_l[q * 64..q * 64 + 64]);
    }

    fn add_chroma(&mut self) {
        if (self.cbp >> 4) & 3 == 0 {
            return;
        }
        let cs = self.ma.w * 8;
        for c in 0..2 {
            for b in 0..4usize {
                let (x, y) = (b & 1, b >> 1);
                let off = (self.mby * 8 + y * 4) * cs + self.mbx * 8 + x * 4;
                let dst = if c == 0 { &mut self.cur.u } else { &mut self.cur.v };
                let co = &mut self.sc.coef_c[c][b * 16..b * 16 + 16];
                if self.sc.nnz_cache[1 + c][ci(x as i32, y as i32)] != 0 {
                    idct::idct4_add(dst, off, cs, co);
                } else if co[0] != 0 {
                    idct::idct4_dc_add(dst, off, cs, co[0]);
                    co[0] = 0;
                }
            }
        }
    }

    fn recon_intra(&mut self) {
        let ys = self.ma.w * 16;
        let cs = self.ma.w * 8;
        let base = self.mby * 16 * ys + self.mbx * 16;
        let ia = self.ia;
        match self.kind {
            K_I4 => {
                for i in 0..16 {
                    let (x, y) = (BLK_X[i] as usize, BLK_Y[i] as usize);
                    let tr = if y == 0 {
                        if x < 3 { ia.top } else { ia.tr }
                    } else {
                        x < 3 && BLK_IDX[(y - 1) * 4 + x + 1] < i as u8
                    };
                    let a = Avail {
                        left: x > 0 || ia.left,
                        top: y > 0 || ia.top,
                        tl: if x > 0 && y > 0 {
                            true
                        } else if x > 0 {
                            ia.top
                        } else if y > 0 {
                            ia.left
                        } else {
                            ia.tl
                        },
                        tr,
                    };
                    let off = base + y * 4 * ys + x * 4;
                    intra::pred4x4(&mut self.cur.y, off, ys, self.intra_modes[y * 4 + x] as u8, a);
                    self.add4(y * 4 + x);
                }
            }
            K_I8 => {
                for q in 0..4usize {
                    let (x, y) = (q & 1, q >> 1);
                    let a = Avail {
                        left: x > 0 || ia.left,
                        top: y > 0 || ia.top,
                        tl: match q {
                            0 => ia.tl,
                            1 => ia.top,
                            2 => ia.left,
                            _ => true,
                        },
                        tr: match q {
                            0 => ia.top,
                            1 => ia.tr,
                            2 => true,
                            _ => false,
                        },
                    };
                    let off = base + y * 8 * ys + x * 8;
                    intra::pred8x8(&mut self.cur.y, off, ys, self.intra_modes[y * 8 + x * 2] as u8, a);
                    if self.cbp & (1 << q) != 0 {
                        self.add8(q);
                    }
                }
            }
            _ => {
                intra::pred16x16(&mut self.cur.y, base, ys, self.i16mode, ia);
                for b in 0..16 {
                    self.add4(b);
                }
            }
        }
        let cbase = self.mby * 8 * cs + self.mbx * 8;
        intra::pred_chroma(&mut self.cur.u, cbase, cs, self.chroma_mode, ia);
        intra::pred_chroma(&mut self.cur.v, cbase, cs, self.chroma_mode, ia);
        self.add_chroma();
    }

    /// 動き補償と残差の加算
    fn finish_inter(&mut self) -> Result<(), Error> {
        let ys = self.ma.w * 16;
        let cs = self.ma.w * 8;
        let (pw, ph) = (self.ma.w as i32 * 16, self.ma.h as i32 * 16);
        let nl = if self.stype == B { 2 } else { 1 };
        for i in 0..self.n_rects {
            let r = self.rects[i];
            let c0 = ci(r.x as i32, r.y as i32);
            let mut refs = [-1i32; 2];
            let mut mvs = [[0i32; 2]; 2];
            for l in 0..nl {
                let rf = self.sc.ref_cache[l][c0];
                if rf >= 0 {
                    refs[l] = rf as i32;
                    let m = self.sc.mv_cache[l][c0];
                    mvs[l] = [m[0] as i32, m[1] as i32];
                }
            }
            let (bw, bh) = (r.w as usize * 4, r.h as usize * 4);
            let px = self.mbx as i32 * 16 + r.x as i32 * 4;
            let py = self.mby as i32 * 16 + r.y as i32 * 4;
            let mut n = 0;
            let mut used = [0usize; 2];
            for l in 0..2 {
                if refs[l] < 0 {
                    continue;
                }
                let pic = &self.dpb[self.rl[l][refs[l] as usize]];
                let pl = Plane { data: &pic.y, stride: ys, w: pw, h: ph };
                let m = mvs[l];
                inter::mc_luma(&mut self.sc.pred[n], pl, px + (m[0] >> 2), py + (m[1] >> 2), (m[0] & 3) as u8, (m[1] & 3) as u8, bw, bh);
                used[n] = l;
                n += 1;
            }
            if n == 0 {
                continue;
            }
            let off = py as usize * ys + px as usize;
            self.combine(0, off, ys, n, used, refs, bw, bh);
            // 色差
            let (cbw, cbh) = (bw / 2, bh / 2);
            let cx = px / 2;
            let cy = py / 2;
            let coff = cy as usize * cs + cx as usize;
            for c in 0..2 {
                let mut k = 0;
                for l in 0..2 {
                    if refs[l] < 0 {
                        continue;
                    }
                    let pic = &self.dpb[self.rl[l][refs[l] as usize]];
                    let data = if c == 0 { &pic.u } else { &pic.v };
                    let pl = Plane { data, stride: cs, w: pw / 2, h: ph / 2 };
                    let m = mvs[l];
                    inter::mc_chroma(&mut self.sc.pred[k], pl, cx + (m[0] >> 3), cy + (m[1] >> 3), m[0] & 7, m[1] & 7, cbw, cbh);
                    k += 1;
                }
                self.combine(1 + c, coff, cs, n, used, refs, cbw, cbh);
            }
        }
        // 残差
        if self.cbp & 15 != 0 {
            if self.t8 {
                for q in 0..4 {
                    if self.cbp & (1 << q) != 0 {
                        self.add8(q);
                    }
                }
            } else {
                for b in 0..16 {
                    if self.sc.nnz_cache[0][ci((b & 3) as i32, (b >> 2) as i32)] != 0 {
                        self.add4(b);
                    }
                }
            }
        }
        self.add_chroma();
        self.write_back();
        Ok(())
    }

    /// 予測を合成して書き込む。`plane` 0=Y 1=Cb 2=Cr
    #[allow(clippy::too_many_arguments)]
    fn combine(&mut self, plane: usize, off: usize, ds: usize, n: usize, used: [usize; 2], refs: [i32; 2], w: usize, h: usize) {
        let dst = match plane {
            0 => &mut self.cur.y,
            1 => &mut self.cur.u,
            _ => &mut self.cur.v,
        };
        let [p0, p1] = &self.sc.pred;
        let wpi = (plane != 0) as usize;
        match (self.weights_mode, self.h.wp.as_ref()) {
            (1, Some(wp)) => {
                let logwd = wp.log2[wpi];
                if n == 1 {
                    let (l, r) = (used[0], refs[used[0]] as usize);
                    let (wt, o) = (wp.w[l][r][plane], wp.o[l][r][plane]);
                    if wt == 1 << logwd && o == 0 {
                        inter::put_copy(dst, off, ds, p0, w, h);
                    } else {
                        inter::put_weight(dst, off, ds, p0, w, h, logwd, wt, o);
                    }
                } else {
                    let (r0, r1) = (refs[0] as usize, refs[1] as usize);
                    let (w0, w1) = (wp.w[0][r0][plane], wp.w[1][r1][plane]);
                    let o = (wp.o[0][r0][plane] + wp.o[1][r1][plane] + 1) >> 1;
                    inter::put_weight_bi(dst, off, ds, p0, p1, w, h, logwd, w0, w1, o);
                }
            }
            (2, _) if n == 2 => {
                let (w0, w1) = self.sc.iw[refs[0] as usize][refs[1] as usize];
                if w0 == 32 && w1 == 32 {
                    inter::put_avg(dst, off, ds, p0, p1, w, h);
                } else {
                    inter::put_weight_bi(dst, off, ds, p0, p1, w, h, 5, w0 as i32, w1 as i32, 0);
                }
            }
            _ => {
                if n == 1 {
                    inter::put_copy(dst, off, ds, p0, w, h);
                } else {
                    inter::put_avg(dst, off, ds, p0, p1, w, h);
                }
            }
        }
    }

    /// MB の情報をピクチャ全体の配列に書き戻す
    fn write_back(&mut self) {
        let a = self.addr;
        let intra = self.kind <= K_PCM;
        let ma = &mut *self.ma;
        let sc = &*self.sc;
        ma.kind[a] = self.kind;
        ma.qp[a] = if self.kind == K_PCM { 0 } else { self.qp as u8 };
        ma.cbp[a] = self.cbp as u16;
        let nz = &mut ma.nnz[a];
        for y in 0..4 {
            for x in 0..4 {
                nz[y * 4 + x] = sc.nnz_cache[0][ci(x as i32, y as i32)];
            }
        }
        for p in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    nz[16 + p * 4 + y * 2 + x] = sc.nnz_cache[1 + p][ci(x as i32, y as i32)];
                }
            }
        }
        if self.kind == K_I4 || self.kind == K_I8 {
            ma.ipred[a] = self.intra_modes;
        } else {
            ma.ipred[a] = [2; 16];
        }
        ma.chroma_mode[a] = self.chroma_mode;
        // ビット 1・2: MB の中に縦・横の動きの境目がない（デブロックの bS 計算を省く）
        let (mut uv, mut uh) = (true, true);
        for r in &self.rects[..self.n_rects] {
            uv &= r.w == 4;
            uh &= r.h == 4;
        }
        ma.flags[a] = self.t8 as u8 | (uv as u8) << 1 | (uh as u8) << 2 | (self.direct_mask << 4);
        for l in 0..2 {
            let used = !intra && (l == 0 || self.stype == B);
            if used {
                if self.cabac {
                    for y in 0..4 {
                        for x in 0..4 {
                            ma.mvd[a][l][y * 4 + x] = sc.mvd_cache[l][ci(x as i32, y as i32)];
                        }
                    }
                }
                let mv = &mut self.cur.mv[l][a];
                for y in 0..4 {
                    for x in 0..4 {
                        mv[y * 4 + x] = sc.mv_cache[l][ci(x as i32, y as i32)];
                    }
                }
                for q in 0..4 {
                    let r = sc.ref_cache[l][ci((q & 1) as i32 * 2, (q >> 1) as i32 * 2)];
                    let r = if r < 0 { -1 } else { r };
                    self.cur.ref_idx[l][a][q] = r;
                    self.cur.ref_id[l][a][q] = if r >= 0 { self.dpb[self.rl[l][r as usize]].id } else { -1 };
                }
            } else {
                if self.cabac {
                    ma.mvd[a][l] = [[0; 2]; 16];
                }
                self.cur.mv[l][a] = [[0; 2]; 16];
                self.cur.ref_idx[l][a] = [-1; 4];
                self.cur.ref_id[l][a] = [-1; 4];
            }
        }
    }
}
