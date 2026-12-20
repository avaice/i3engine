//! デコーダ本体: NAL の振り分け、POC、参照ピクチャのマーキング、出力順の並べ替え
use crate::Error;
use crate::bits::BitReader;
use crate::cavlc::Tables;
use crate::deblock::deblock_picture;
use crate::mb::{MbArrays, Scratch, SliceDec};
use crate::nal::{AnnexB, unescape};
use crate::pic::{Pic, build_ref_lists};
use crate::ps::{Dequant, Pps, Sps, parse_pps, parse_sps};
use crate::slice::{I, SliceHeader, parse_slice_header};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// 復号したフレーム（切り取り済み、YUV 4:2:0）。Y のストライドは `width`、U・V は `width / 2`
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// `decode_sample` などに渡した値
    pub pts: i64,
}

/// H.264 デコーダ
pub struct Decoder {
    spss: Vec<Option<Sps>>,
    ppss: Vec<Option<Pps>>,
    sps_err: [Option<Error>; 32],
    pps_err: Vec<Option<Error>>,
    /// SPS・PPS が変わるたびに増える
    pgen: u32,
    len_size: usize,
    tabs: Box<Tables>,
    sc: Box<Scratch>,
    dq: Option<(u8, u32, Box<Dequant>)>,
    // 有効な SPS
    act: Option<Sps>,
    dpb_size: usize,
    reorder: usize,
    ma: Option<MbArrays>,
    dpb: Vec<Pic>,
    free: Vec<Pic>,
    cur: Option<Pic>,
    first: Option<Box<SliceHeader>>,
    slice_num: u16,
    out: VecDeque<Frame>,
    // POC・frame_num の状態
    prev_poc_msb: i32,
    prev_poc_lsb: i32,
    prev_fno: i32,
    prev_frame_num: u32,
    prev_ref_frame_num: u32,
    cur_fno: i32,
    max_lt_idx: Option<u32>,
    next_id: i32,
    /// シーク直後: キーフレームまで捨てる
    wait_key: bool,
    pts: i64,
    buf: Vec<u8>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            spss: (0..32).map(|_| None).collect(),
            ppss: (0..256).map(|_| None).collect(),
            sps_err: [None; 32],
            pps_err: alloc::vec![None; 256],
            pgen: 0,
            len_size: 4,
            tabs: Box::new(Tables::new()),
            sc: Scratch::new(),
            dq: None,
            act: None,
            dpb_size: 1,
            reorder: 0,
            ma: None,
            dpb: Vec::new(),
            free: Vec::new(),
            cur: None,
            first: None,
            slice_num: 0,
            out: VecDeque::new(),
            prev_poc_msb: 0,
            prev_poc_lsb: 0,
            prev_fno: 0,
            prev_frame_num: 0,
            prev_ref_frame_num: 0,
            cur_fno: 0,
            max_lt_idx: None,
            next_id: 0,
            wait_key: true,
            pts: 0,
            buf: Vec::new(),
        }
    }

    /// avcC（AVCDecoderConfigurationRecord）から作る
    pub fn from_avcc(avcc: &[u8]) -> Result<Decoder, Error> {
        let mut d = Decoder::new();
        d.set_avcc(avcc)?;
        Ok(d)
    }

    /// avcC の SPS・PPS と NAL の長さのバイト数を読み込む
    pub fn set_avcc(&mut self, c: &[u8]) -> Result<(), Error> {
        if c.len() < 7 || c[0] != 1 {
            return Err(Error::Invalid);
        }
        self.len_size = (c[4] & 3) as usize + 1;
        let mut p = 5;
        let mut res = Ok(());
        for k in 0..2 {
            let n = if k == 0 { (c.get(p).copied().ok_or(Error::Truncated)? & 31) as usize } else { *c.get(p).ok_or(Error::Truncated)? as usize };
            p += 1;
            for _ in 0..n {
                if p + 2 > c.len() {
                    return Err(Error::Truncated);
                }
                let l = (c[p] as usize) << 8 | c[p + 1] as usize;
                p += 2;
                if p + l > c.len() {
                    return Err(Error::Truncated);
                }
                if let Err(e) = self.decode_nal(&c[p..p + l]) {
                    if res.is_ok() {
                        res = Err(e);
                    }
                }
                p += l;
            }
        }
        res
    }

    /// 長さ前置（avcC の長さのバイト数）の NAL 列を 1 アクセスユニットとして復号する
    pub fn decode_sample(&mut self, s: &[u8], pts: i64) -> Result<(), Error> {
        self.pts = pts;
        let ls = self.len_size;
        let mut p = 0;
        let mut res = Ok(());
        while p + ls <= s.len() {
            let mut l = 0usize;
            for i in 0..ls {
                l = l << 8 | s[p + i] as usize;
            }
            p += ls;
            if l > s.len() - p {
                res = res.and(Err(Error::Truncated));
                break;
            }
            let r = self.decode_nal(&s[p..p + l]);
            res = res.and(r);
            p += l;
        }
        self.finish_picture();
        res
    }

    /// Annex B（スタートコード区切り）の 1 アクセスユニットを復号する
    pub fn decode_annexb(&mut self, s: &[u8], pts: i64) -> Result<(), Error> {
        self.pts = pts;
        let mut res = Ok(());
        for n in AnnexB::new(s) {
            let r = self.decode_nal(n);
            res = res.and(r);
        }
        self.finish_picture();
        res
    }

    /// NAL ユニット 1 つ（先頭のヘッダバイトから）を復号する。ピクチャの区切りは自動で判定する
    pub fn decode_nal(&mut self, nal: &[u8]) -> Result<(), Error> {
        if nal.is_empty() {
            return Ok(());
        }
        let hdr = nal[0];
        if hdr & 0x80 != 0 {
            return Err(Error::Invalid);
        }
        let ty = hdr & 31;
        let ref_idc = (hdr >> 5) & 3;
        match ty {
            1 | 5 => {
                let mut buf = core::mem::take(&mut self.buf);
                let n = unescape(&nal[1..], &mut buf);
                let r = self.decode_slice(&buf, n, ty, ref_idc);
                self.buf = buf;
                r
            }
            2..=4 => Err(Error::Unsupported),
            7 => {
                let mut buf = Vec::new();
                let n = unescape(&nal[1..], &mut buf);
                let mut r = BitReader::new(&buf, n);
                // 先頭の 3 バイトの後に ID がある
                let mut r2 = BitReader::new(&buf, n);
                r2.skip(24);
                let id = r2.ue();
                self.pgen = self.pgen.wrapping_add(1);
                match parse_sps(&mut r) {
                    Ok(s) => {
                        let i = s.id as usize;
                        self.sps_err[i] = None;
                        self.spss[i] = Some(s);
                        Ok(())
                    }
                    Err(e) => {
                        if id < 32 {
                            self.spss[id as usize] = None;
                            self.sps_err[id as usize] = Some(e);
                        }
                        Err(e)
                    }
                }
            }
            8 => {
                let mut buf = Vec::new();
                let n = unescape(&nal[1..], &mut buf);
                let mut r = BitReader::new(&buf, n);
                let id = BitReader::new(&buf, n).ue();
                self.pgen = self.pgen.wrapping_add(1);
                match parse_pps(&mut r) {
                    Ok(p) => {
                        let i = p.id as usize;
                        self.pps_err[i] = None;
                        self.ppss[i] = Some(p);
                        Ok(())
                    }
                    Err(e) => {
                        if id < 256 {
                            self.ppss[id as usize] = None;
                            self.pps_err[id as usize] = Some(e);
                        }
                        Err(e)
                    }
                }
            }
            9 | 10 | 11 => {
                self.finish_picture();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// 表示順で次のフレームを取り出す
    pub fn next_frame(&mut self) -> Option<Frame> {
        self.out.pop_front()
    }

    /// ストリームの終わり: 残っているフレームをすべて取り出せるようにする
    pub fn flush(&mut self) {
        self.finish_picture();
        while self.bump() {}
    }

    /// シーク用: 復号中・出力待ちのピクチャと参照をすべて捨てる。SPS・PPS は残す
    pub fn reset(&mut self) {
        self.cur_to_free();
        while let Some(p) = self.dpb.pop() {
            self.free.push(p);
        }
        self.out.clear();
        self.prev_poc_msb = 0;
        self.prev_poc_lsb = 0;
        self.prev_fno = 0;
        self.prev_frame_num = 0;
        self.prev_ref_frame_num = 0;
        self.max_lt_idx = None;
        self.wait_key = true;
    }

    /// 切り取り後の画面の大きさ（SPS が有効になってから）
    pub fn size(&self) -> Option<(u32, u32)> {
        self.act.as_ref().map(|s| (s.mb_w * 16 - s.crop[0] - s.crop[1], s.mb_h * 16 - s.crop[2] - s.crop[3]))
    }

    fn cur_to_free(&mut self) {
        if let Some(p) = self.cur.take() {
            self.free.push(p);
        }
        self.first = None;
    }

    fn params_err(&self, buf: &[u8], n: usize) -> Error {
        let mut r = BitReader::new(buf, n);
        r.ue();
        r.ue();
        let pid = r.ue() as usize;
        if let Some(Some(e)) = self.pps_err.get(pid) {
            return *e;
        }
        if let Some(Some(p)) = self.ppss.get(pid) {
            if let Some(e) = self.sps_err[p.sps_id as usize] {
                return e;
            }
        }
        Error::NoParams
    }

    fn decode_slice(&mut self, buf: &[u8], n: usize, ty: u8, ref_idc: u8) -> Result<(), Error> {
        let mut r = BitReader::new(buf, n);
        let h = match parse_slice_header(&mut r, ty, ref_idc, &self.spss, &self.ppss) {
            Ok(h) => h,
            Err(Error::NoParams) => return Err(self.params_err(buf, n)),
            Err(e) => return Err(e),
        };
        if h.redundant_pic_cnt > 0 {
            return Ok(());
        }
        if self.cur.is_some() {
            let f = self.first.as_deref().unwrap();
            if h.first_mb == 0 || new_picture(f, &h) {
                self.finish_picture();
            }
        }
        if self.cur.is_none() {
            if self.wait_key {
                if !h.idr && h.slice_type != I {
                    return Ok(());
                }
                self.wait_key = false;
            }
            self.start_picture(&h)?;
        }
        let pps = self.ppss[h.pps_id as usize].as_ref().unwrap();
        let sps = self.spss[pps.sps_id as usize].as_ref().unwrap();
        let act = self.act.as_ref().unwrap();
        if sps.mb_w != act.mb_w || sps.mb_h != act.mb_h {
            return Err(Error::Invalid);
        }
        // 量子化
        let key = (h.pps_id, self.pgen);
        if !matches!(&self.dq, Some((p, g, _)) if (*p, *g) == key) {
            self.dq = Some((h.pps_id, self.pgen, Dequant::new(&pps.scaling(sps))));
        }
        let dq = &self.dq.as_ref().unwrap().2;
        let cur = self.cur.as_mut().unwrap();
        let max_fn = 1u32 << act.log2_max_frame_num;
        let rl = if h.slice_type == I {
            [[0usize; 33]; 2]
        } else {
            let (lists, _) = build_ref_lists(&self.dpb, &h, cur.poc, max_fn)?;
            let mut rl = [[0usize; 33]; 2];
            for l in 0..2 {
                let fill = lists[l][0].or(lists[0][0]).unwrap_or(0);
                for i in 0..33 {
                    rl[l][i] = lists[l][i].unwrap_or(fill);
                }
            }
            rl
        };
        let ma = self.ma.as_mut().unwrap();
        if self.slice_num as usize != ma.sdb.len() || self.slice_num >= 0xFFFE {
            return Err(Error::Invalid);
        }
        let mut sd = SliceDec::new(sps, pps, &h, dq, &self.tabs, cur, &self.dpb, rl, ma, &mut self.sc, self.slice_num, buf, n);
        self.slice_num += 1;
        sd.decode()
    }

    /// 新しいピクチャを始める
    fn start_picture(&mut self, h: &SliceHeader) -> Result<(), Error> {
        let pps = self.ppss[h.pps_id as usize].as_ref().unwrap();
        let sps = self.spss[pps.sps_id as usize].as_ref().unwrap();
        // SPS の切り替え
        let changed = match &self.act {
            Some(a) => a.mb_w != sps.mb_w || a.mb_h != sps.mb_h || a.max_num_ref_frames != sps.max_num_ref_frames,
            None => true,
        };
        if changed {
            let sps = sps.clone();
            while self.bump() {}
            self.dpb.clear();
            self.free.clear();
            self.ma = Some(MbArrays::new(sps.mb_w as usize, sps.mb_h as usize));
            let refs = sps.max_num_ref_frames.max(1) as usize;
            let (size, reorder) = match (sps.max_dec_frame_buffering, sps.num_reorder_frames) {
                (Some(m), Some(r)) => ((m as usize).max(refs), (r as usize).min(16)),
                _ => {
                    let s = (sps.max_dpb_frames() as usize).max(refs);
                    (s, if sps.poc_type == 2 { 0 } else { s })
                }
            };
            self.dpb_size = size;
            self.reorder = reorder.min(size);
            self.act = Some(sps);
        } else {
            self.act = Some(sps.clone());
        }
        let sps = self.act.as_ref().unwrap();
        let max_fn = 1u32 << sps.log2_max_frame_num;
        if h.frame_num >= max_fn {
            return Err(Error::Invalid);
        }
        // frame_num の欠け
        if !h.idr && h.frame_num != self.prev_ref_frame_num && h.frame_num != (self.prev_ref_frame_num + 1) % max_fn {
            self.fill_gap(h.frame_num, max_fn);
        }
        let sps = self.act.take().unwrap();
        let (top, bot) = self.compute_poc(&sps, h);
        let mut p = match self.free.pop() {
            Some(p) => p,
            None => Pic::new(sps.mb_w, sps.mb_h),
        };
        self.act = Some(sps);
        p.reset();
        p.id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1) & 0x3FFF_FFFF;
        p.top_poc = top;
        p.bot_poc = bot;
        p.poc = top.min(bot);
        p.frame_num = h.frame_num;
        p.frame_num_wrap = h.frame_num as i32;
        p.pts = self.pts;
        for q in self.dpb.iter_mut() {
            if q.short_ref {
                q.frame_num_wrap = if q.frame_num > h.frame_num { q.frame_num as i32 - max_fn as i32 } else { q.frame_num as i32 };
            }
        }
        self.cur = Some(p);
        self.first = Some(Box::new(h.clone()));
        self.slice_num = 0;
        self.ma.as_mut().unwrap().begin_picture();
        Ok(())
    }

    fn compute_poc(&mut self, sps: &Sps, h: &SliceHeader) -> (i32, i32) {
        let max_fn = 1i32 << sps.log2_max_frame_num;
        match sps.poc_type {
            0 => {
                if h.idr {
                    self.prev_poc_msb = 0;
                    self.prev_poc_lsb = 0;
                }
                let max = 1i32 << sps.log2_max_poc_lsb;
                let lsb = h.poc_lsb as i32;
                let (pm, pl) = (self.prev_poc_msb, self.prev_poc_lsb);
                let msb = if lsb < pl && pl - lsb >= max / 2 {
                    pm + max
                } else if lsb > pl && lsb - pl > max / 2 {
                    pm - max
                } else {
                    pm
                };
                let top = msb + lsb;
                (top, top + h.delta_poc_bottom)
            }
            _ => {
                let fno = if h.idr {
                    0
                } else if self.prev_frame_num > h.frame_num {
                    self.prev_fno + max_fn
                } else {
                    self.prev_fno
                };
                self.cur_fno = fno;
                if sps.poc_type == 2 {
                    let t = if h.idr {
                        0
                    } else if h.nal_ref_idc == 0 {
                        2 * (fno + h.frame_num as i32) - 1
                    } else {
                        2 * (fno + h.frame_num as i32)
                    };
                    return (t, t);
                }
                let n = sps.offset_for_ref_frame.len() as i32;
                let mut abs = if n != 0 { fno + h.frame_num as i32 } else { 0 };
                if h.nal_ref_idc == 0 && abs > 0 {
                    abs -= 1;
                }
                let mut exp = 0i32;
                if abs > 0 {
                    let delta: i32 = sps.offset_for_ref_frame.iter().fold(0i32, |a, &b| a.wrapping_add(b));
                    let cnt = (abs - 1) / n;
                    let inc = (abs - 1) % n;
                    exp = cnt.wrapping_mul(delta);
                    for i in 0..=inc as usize {
                        exp = exp.wrapping_add(sps.offset_for_ref_frame[i]);
                    }
                }
                if h.nal_ref_idc == 0 {
                    exp = exp.wrapping_add(sps.offset_for_non_ref_pic);
                }
                let top = exp.wrapping_add(h.delta_poc[0]);
                (top, top.wrapping_add(sps.offset_for_top_to_bottom).wrapping_add(h.delta_poc[1]))
            }
        }
    }

    /// 欠けた frame_num を「存在しない」参照フレームでうめる
    fn fill_gap(&mut self, frame_num: u32, max_fn: u32) {
        let sps = self.act.as_ref().unwrap();
        let nref = sps.max_num_ref_frames.max(1);
        let (mb_w, mb_h) = (sps.mb_w, sps.mb_h);
        let mut gap = (frame_num + max_fn - self.prev_ref_frame_num - 1) % max_fn;
        let mut fnum = (self.prev_ref_frame_num + 1) % max_fn;
        if gap > nref {
            fnum = (fnum + gap - nref) % max_fn;
            gap = nref;
        }
        // 直前の参照フレームの画素を写す（欠落時のごまかし）
        let src = self.dpb.iter().filter(|p| p.is_ref()).max_by_key(|p| p.frame_num_wrap).map(|p| p.id);
        for _ in 0..gap {
            for q in self.dpb.iter_mut() {
                if q.short_ref {
                    q.frame_num_wrap = if q.frame_num > fnum { q.frame_num as i32 - max_fn as i32 } else { q.frame_num as i32 };
                }
            }
            self.sliding_window();
            self.remove_unused();
            let mut p = match self.free.pop() {
                Some(p) => p,
                None => Pic::new(mb_w, mb_h),
            };
            p.reset();
            if let Some(id) = src {
                if let Some(s) = self.dpb.iter().find(|q| q.id == id) {
                    p.y.copy_from_slice(&s.y);
                    p.u.copy_from_slice(&s.u);
                    p.v.copy_from_slice(&s.v);
                }
            }
            for l in 0..2 {
                p.ref_idx[l].fill([-1; 4]);
                p.ref_id[l].fill([-1; 4]);
            }
            p.id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1) & 0x3FFF_FFFF;
            p.frame_num = fnum;
            p.frame_num_wrap = fnum as i32;
            p.short_ref = true;
            p.non_existing = true;
            p.poc = 0;
            self.dpb.push(p);
            self.prev_frame_num = fnum;
            self.prev_ref_frame_num = fnum;
            fnum = (fnum + 1) % max_fn;
        }
    }

    fn sliding_window(&mut self) {
        let n = self.act.as_ref().map(|s| s.max_num_ref_frames.max(1)).unwrap_or(1) as usize;
        loop {
            let cnt = self.dpb.iter().filter(|p| p.is_ref()).count();
            if cnt < n {
                break;
            }
            let Some(i) = self.dpb.iter().enumerate().filter(|(_, p)| p.short_ref).min_by_key(|(_, p)| p.frame_num_wrap).map(|(i, _)| i)
            else {
                break;
            };
            self.dpb[i].short_ref = false;
        }
    }

    /// 参照でも出力待ちでもないピクチャを DPB から外す
    fn remove_unused(&mut self) {
        let mut i = 0;
        while i < self.dpb.len() {
            if !self.dpb[i].is_ref() && !self.dpb[i].need_output {
                let p = self.dpb.swap_remove(i);
                self.free.push(p);
            } else {
                i += 1;
            }
        }
    }

    /// POC が最小の出力待ちのピクチャを出力する。出力したら true
    fn bump(&mut self) -> bool {
        let Some(i) = self.dpb.iter().enumerate().filter(|(_, p)| p.need_output).min_by_key(|(_, p)| p.poc).map(|(i, _)| i) else {
            return false;
        };
        let p = &mut self.dpb[i];
        p.need_output = false;
        if let Some(s) = &self.act {
            let (cl, cr, ct, cb) = (s.crop[0] as usize, s.crop[1] as usize, s.crop[2] as usize, s.crop[3] as usize);
            let fw = p.mb_w as usize * 16;
            let fh = p.mb_h as usize * 16;
            let (w, hh) = (fw - cl - cr, fh - ct - cb);
            let mut y = Vec::with_capacity(w * hh);
            for r in ct..ct + hh {
                y.extend_from_slice(&p.y[r * fw + cl..r * fw + cl + w]);
            }
            let (cw, ch, cfw) = (w / 2, hh / 2, fw / 2);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in ct / 2..ct / 2 + ch {
                u.extend_from_slice(&p.u[r * cfw + cl / 2..r * cfw + cl / 2 + cw]);
                v.extend_from_slice(&p.v[r * cfw + cl / 2..r * cfw + cl / 2 + cw]);
            }
            self.out.push_back(Frame { width: w as u32, height: hh as u32, y, u, v, pts: p.pts });
        }
        if !p.is_ref() {
            let p = self.dpb.swap_remove(i);
            self.free.push(p);
        }
        true
    }

    /// 復号中のピクチャを仕上げて DPB に入れる
    fn finish_picture(&mut self) {
        let Some(mut cur) = self.cur.take() else { return };
        let h = self.first.take().unwrap();
        let ma = self.ma.as_mut().unwrap();
        // 復号できなかった MB は直前の参照から写す
        if ma.slice.iter().any(|&s| s == 0xFFFF) {
            let src = self.dpb.iter().filter(|p| p.is_ref()).max_by_key(|p| p.id);
            let w = ma.w;
            for a in 0..ma.w * ma.h {
                if ma.slice[a] != 0xFFFF {
                    continue;
                }
                let (mx, my) = (a % w, a / w);
                for l in 0..2 {
                    cur.ref_idx[l][a] = [-1; 4];
                    cur.ref_id[l][a] = [-1; 4];
                    cur.mv[l][a] = [[0; 2]; 16];
                }
                for (pl, n, s) in [(0usize, 16usize, w * 16), (1, 8, w * 8), (2, 8, w * 8)] {
                    for r in 0..n {
                        let o = (my * n + r) * s + mx * n;
                        let d = match pl {
                            0 => &mut cur.y,
                            1 => &mut cur.u,
                            _ => &mut cur.v,
                        };
                        match src {
                            Some(sp) => {
                                let sd = match pl {
                                    0 => &sp.y,
                                    1 => &sp.u,
                                    _ => &sp.v,
                                };
                                d[o..o + n].copy_from_slice(&sd[o..o + n]);
                            }
                            None => d[o..o + n].fill(if pl == 0 { 0 } else { 128 }),
                        }
                    }
                }
            }
        }
        deblock_picture(&mut cur, ma);
        let max_fn = 1u32 << self.act.as_ref().unwrap().log2_max_frame_num;
        let mut mmco5 = false;
        if h.nal_ref_idc != 0 {
            if h.idr {
                for p in self.dpb.iter_mut() {
                    p.short_ref = false;
                    p.long_ref = false;
                }
                if h.long_term_reference {
                    cur.long_ref = true;
                    cur.long_idx = 0;
                    self.max_lt_idx = Some(0);
                } else {
                    cur.short_ref = true;
                    self.max_lt_idx = None;
                }
            } else if h.adaptive_marking {
                let cur_pn = h.frame_num as i32;
                let mut cur_long = false;
                for m in &h.mmco[..h.n_mmco] {
                    match m.op {
                        1 | 3 => {
                            let pn = cur_pn - (m.a as i32 + 1);
                            if let Some(p) = self.dpb.iter_mut().find(|p| p.short_ref && p.frame_num_wrap == pn) {
                                if m.op == 1 {
                                    p.short_ref = false;
                                } else {
                                    let id = p.id;
                                    for q in self.dpb.iter_mut() {
                                        if q.long_ref && q.long_idx == m.b && q.id != id {
                                            q.long_ref = false;
                                        }
                                    }
                                    let p = self.dpb.iter_mut().find(|p| p.id == id).unwrap();
                                    p.short_ref = false;
                                    p.long_ref = true;
                                    p.long_idx = m.b;
                                }
                            }
                        }
                        2 => {
                            if let Some(p) = self.dpb.iter_mut().find(|p| p.long_ref && p.long_idx == m.a) {
                                p.long_ref = false;
                            }
                        }
                        4 => {
                            self.max_lt_idx = if m.a == 0 { None } else { Some(m.a - 1) };
                            for p in self.dpb.iter_mut() {
                                if p.long_ref && self.max_lt_idx.is_none_or(|x| p.long_idx > x) {
                                    p.long_ref = false;
                                }
                            }
                        }
                        5 => {
                            for p in self.dpb.iter_mut() {
                                p.short_ref = false;
                                p.long_ref = false;
                            }
                            self.max_lt_idx = None;
                            mmco5 = true;
                        }
                        6 => {
                            for q in self.dpb.iter_mut() {
                                if q.long_ref && q.long_idx == m.b {
                                    q.long_ref = false;
                                }
                            }
                            cur.long_ref = true;
                            cur.long_idx = m.b;
                            cur_long = true;
                        }
                        _ => {}
                    }
                }
                if !cur_long {
                    cur.short_ref = true;
                }
            } else {
                self.sliding_window();
                cur.short_ref = true;
            }
            // 参照が多すぎるストリームへの対策
            let n = self.act.as_ref().unwrap().max_num_ref_frames.max(1) as usize;
            while self.dpb.iter().filter(|p| p.is_ref()).count() + 1 > n {
                let Some(i) =
                    self.dpb.iter().enumerate().filter(|(_, p)| p.short_ref).min_by_key(|(_, p)| p.frame_num_wrap).map(|(i, _)| i)
                else {
                    break;
                };
                self.dpb[i].short_ref = false;
            }
        }
        // POC・frame_num の状態
        if mmco5 {
            let t = cur.top_poc.min(cur.bot_poc);
            cur.top_poc -= t;
            cur.bot_poc -= t;
            cur.poc = 0;
            cur.frame_num = 0;
            cur.frame_num_wrap = 0;
        }
        if h.nal_ref_idc != 0 {
            if mmco5 {
                self.prev_poc_msb = 0;
                self.prev_poc_lsb = cur.top_poc;
            } else {
                let sps = self.act.as_ref().unwrap();
                if sps.poc_type == 0 {
                    let max = 1i32 << sps.log2_max_poc_lsb;
                    self.prev_poc_lsb = h.poc_lsb as i32;
                    self.prev_poc_msb = cur.top_poc - h.poc_lsb as i32;
                    let _ = max;
                }
            }
            self.prev_ref_frame_num = if mmco5 { 0 } else { h.frame_num };
        }
        self.prev_frame_num = if mmco5 { 0 } else { h.frame_num };
        self.prev_fno = if mmco5 { 0 } else { self.cur_fno };
        let _ = max_fn;
        // 出力
        if h.idr || mmco5 {
            if h.idr && h.no_output_of_prior_pics {
                for p in self.dpb.iter_mut() {
                    p.need_output = false;
                }
            } else {
                while self.bump() {}
            }
        }
        self.remove_unused();
        cur.need_output = true;
        self.dpb.push(cur);
        loop {
            let waiting = self.dpb.iter().filter(|p| p.need_output).count();
            if waiting > self.reorder || self.dpb.len() > self.dpb_size {
                if !self.bump() {
                    break;
                }
            } else {
                break;
            }
        }
    }
}

/// 前のスライスと別のピクチャか（7.4.1.2.4）
fn new_picture(a: &SliceHeader, b: &SliceHeader) -> bool {
    a.frame_num != b.frame_num
        || a.pps_id != b.pps_id
        || (a.nal_ref_idc == 0) != (b.nal_ref_idc == 0)
        || a.poc_lsb != b.poc_lsb
        || a.delta_poc_bottom != b.delta_poc_bottom
        || a.delta_poc != b.delta_poc
        || a.idr != b.idr
        || (a.idr && a.idr_pic_id != b.idr_pic_id)
}

