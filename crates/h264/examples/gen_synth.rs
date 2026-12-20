//! 合成ストリームを作る（VideoToolbox のエンコーダが出さない構文を試すため）。
//! 残差は使わず（cbp = 0）、画は I_PCM で作る。複数参照・参照リストの並べ替え・重み付き予測・
//! 時間／空間ダイレクト・B ピラミッド・MMCO と長期参照・複数スライス・デブロックの設定・POC の種類を乱数で混ぜる。
//! 使い方: cargo run --release --example gen_synth → target/testdata/synth_*.syn
//!         tools/gen_testdata.sh synth で MP4 と基準 YUV にする
use std::collections::BTreeSet;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % n.max(1) as u64) as u32
    }
    fn pct(&mut self, p: u32) -> bool {
        self.below(100) < p
    }
    fn range(&mut self, a: i32, b: i32) -> i32 {
        a + self.below((b - a + 1) as u32) as i32
    }
}

#[derive(Default)]
struct Bw {
    v: Vec<u8>,
    acc: u32,
    n: u32,
}
impl Bw {
    fn u(&mut self, bits: u32, val: u32) {
        for i in (0..bits).rev() {
            self.acc = self.acc << 1 | (val >> i) & 1;
            self.n += 1;
            if self.n == 8 {
                self.v.push(self.acc as u8);
                self.acc = 0;
                self.n = 0;
            }
        }
    }
    fn ue(&mut self, v: u32) {
        let x = v as u64 + 1;
        let len = 64 - x.leading_zeros();
        self.u(len - 1, 0);
        for i in (0..len).rev() {
            self.u(1, ((x >> i) & 1) as u32);
        }
    }
    fn se(&mut self, v: i32) {
        self.ue(if v > 0 { 2 * v as u32 - 1 } else { (-2 * v) as u32 });
    }
    fn te(&mut self, v: u32, max: u32) {
        if max > 1 { self.ue(v) } else { self.u(1, 1 - v) }
    }
    fn align(&mut self) {
        while self.n != 0 {
            self.u(1, 0);
        }
    }
    fn trailing(mut self) -> Vec<u8> {
        self.u(1, 1);
        self.align();
        self.v
    }
}

fn nal(t: u8, ref_idc: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut o = vec![(ref_idc << 5) | t];
    let mut z = 0;
    for &b in rbsp {
        if z >= 2 && b <= 3 {
            o.push(3);
            z = 0;
        }
        o.push(b);
        z = if b == 0 { z + 1 } else { 0 };
    }
    o
}

#[derive(Clone, Copy, PartialEq)]
enum Gop {
    /// I P B b b（B は参照、b は非参照）
    Pyramid,
    /// I P P P（一部は非参照）
    Ippp,
    /// I P b P b（POC タイプ 1 用）
    Ipb,
}

struct Cfg {
    name: &'static str,
    mbw: u32,
    mbh: u32,
    crop: [u32; 4],
    profile: u8,
    level: u8,
    frames: u32,
    poc_type: u32,
    gop: Gop,
    max_refs: u32,
    t8: bool,
    d8inf: bool,
    cip: bool,
    wp: bool,
    wbi: u32,
    slices: u32,
    ltr: bool,
    temporal: u32,
    idr_every: u32,
    seed: u64,
    cqp: [i32; 2],
}

#[derive(Clone)]
struct RefPic {
    id: u32,
    fnum: u32,
    poc: i32,
    long: Option<u32>,
    /// このピクチャが参照したピクチャ（時間ダイレクトの検査用）
    used: BTreeSet<u32>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pcm,
    Nxn,
    Inter,
    None,
}

struct Mb {
    kind: Kind,
    modes: [u8; 16],
    slice: u32,
}

struct Gen {
    c: Cfg,
    r: Rng,
    dpb: Vec<RefPic>,
    max_lt: Option<u32>,
    prev_ref_fn: u32,
    mbs: Vec<Mb>,
    out: Vec<(Vec<u8>, i64)>,
}

const MAX_FN: u32 = 16;

impl Gen {
    fn sps(&self) -> Vec<u8> {
        let c = &self.c;
        let mut b = Bw::default();
        b.u(8, c.profile as u32);
        b.u(8, 0);
        b.u(8, c.level as u32);
        b.ue(0);
        if c.profile == 100 {
            b.ue(1);
            b.ue(0);
            b.ue(0);
            b.u(1, 0);
            b.u(1, 0);
        }
        b.ue(0); // log2_max_frame_num - 4
        b.ue(c.poc_type);
        match c.poc_type {
            0 => b.ue(1), // log2_max_poc_lsb = 5
            1 => {
                b.u(1, 1);
                b.se(-2);
                b.se(0);
                b.ue(1);
                b.se(4);
            }
            _ => {}
        }
        b.ue(c.max_refs);
        b.u(1, 0);
        b.ue(c.mbw - 1);
        b.ue(c.mbh - 1);
        b.u(1, 1);
        b.u(1, c.d8inf as u32);
        let crop = c.crop != [0; 4];
        b.u(1, crop as u32);
        if crop {
            for v in c.crop {
                b.ue(v / 2);
            }
        }
        // VUI: bitstream_restriction のみ
        b.u(1, 1);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 0);
        b.u(1, 1);
        b.u(1, 1);
        b.ue(2);
        b.ue(1);
        b.ue(16);
        b.ue(16);
        b.ue(if c.gop == Gop::Ippp { 0 } else { 2 });
        b.ue(8);
        b.trailing()
    }

    fn pps(&self) -> Vec<u8> {
        let c = &self.c;
        let mut b = Bw::default();
        b.ue(0);
        b.ue(0);
        b.u(1, 0); // CAVLC
        b.u(1, 0);
        b.ue(0);
        b.ue(c.max_refs.min(2) - 1);
        b.ue(0);
        b.u(1, c.wp as u32);
        b.u(2, c.wbi);
        b.se(4); // pic_init_qp = 30
        b.se(0);
        b.se(c.cqp[0]);
        b.u(1, 1);
        b.u(1, c.cip as u32);
        b.u(1, 0);
        if c.profile == 100 {
            b.u(1, c.t8 as u32);
            b.u(1, 0);
            b.se(c.cqp[1]);
        }
        b.trailing()
    }

    fn frame_num_wrap(&self, fnum: u32, cur: u32) -> i32 {
        if fnum > cur { fnum as i32 - MAX_FN as i32 } else { fnum as i32 }
    }

    /// 参照リストの初期値（dpb の添字）
    fn init_lists(&self, b: bool, cur_fn: u32, cur_poc: i32) -> [Vec<usize>; 2] {
        let mut shorts: Vec<usize> = (0..self.dpb.len()).filter(|&i| self.dpb[i].long.is_none()).collect();
        let mut longs: Vec<usize> = (0..self.dpb.len()).filter(|&i| self.dpb[i].long.is_some()).collect();
        longs.sort_by_key(|&i| self.dpb[i].long);
        if !b {
            shorts.sort_by_key(|&i| -self.frame_num_wrap(self.dpb[i].fnum, cur_fn));
            let mut l = shorts;
            l.extend(longs);
            return [l, Vec::new()];
        }
        let mut before: Vec<usize> = shorts.iter().copied().filter(|&i| self.dpb[i].poc < cur_poc).collect();
        let mut after: Vec<usize> = shorts.iter().copied().filter(|&i| self.dpb[i].poc > cur_poc).collect();
        before.sort_by_key(|&i| -self.dpb[i].poc);
        after.sort_by_key(|&i| self.dpb[i].poc);
        let mut l0 = before.clone();
        l0.extend(&after);
        l0.extend(&longs);
        let mut l1 = after;
        l1.extend(&before);
        l1.extend(&longs);
        if l1.len() > 1 && l0 == l1 {
            l1.swap(0, 1);
        }
        [l0, l1]
    }

    /// 1 枚分の NAL 列を作る
    #[allow(clippy::too_many_arguments)]
    fn picture(&mut self, kind: char, is_ref: bool, idr: bool, poc: i32, pts: i64, dec_idx: u32) {
        let c_mbw = self.c.mbw;
        let total = self.c.mbw * self.c.mbh;
        let fnum = if idr { 0 } else { (self.prev_ref_fn + 1) % MAX_FN };
        if idr {
            self.dpb.clear();
            self.max_lt = None;
        }
        self.mbs = (0..total).map(|_| Mb { kind: Kind::None, modes: [2; 16], slice: u32::MAX }).collect();
        let mut sample = Vec::new();
        if idr {
            for p in [self.sps(), self.pps()] {
                let t = if sample.is_empty() { 7 } else { 8 };
                let n = nal(t, 3, &p);
                sample.extend_from_slice(&(n.len() as u32).to_be_bytes());
                sample.extend_from_slice(&n);
            }
        }
        // スライスの区切り
        let ns = 1 + self.r.below(self.c.slices);
        let mut cuts: Vec<u32> = (0..ns - 1).map(|_| 1 + self.r.below(total - 1)).collect();
        cuts.push(0);
        cuts.push(total);
        cuts.sort();
        cuts.dedup();
        // MMCO（最初のスライスで決めて全スライスで同じものを書く）
        let mut mmco: Vec<(u32, u32, u32)> = Vec::new();
        let mut adaptive = false;
        if is_ref && !idr && self.c.ltr && self.r.pct(30) {
            adaptive = true;
            mmco = self.plan_mmco(fnum);
        }
        let mut used = BTreeSet::new();
        let nsl = cuts.len() - 1;
        for si in 0..nsl {
            let (first, end) = (cuts[si], cuts[si + 1]);
            let st = match kind {
                'I' => 2,
                'P' => {
                    if self.r.pct(8) { 2 } else { 0 }
                }
                _ => {
                    if self.r.pct(5) {
                        2
                    } else if self.r.pct(8) {
                        0
                    } else {
                        1
                    }
                }
            };
            let st = if self.dpb.is_empty() { 2 } else { st };
            let nal_data = self.slice(si as u32, first, end, st, idr, is_ref, fnum, poc, dec_idx, &mmco, adaptive, &mut used);
            let n = nal(if idr { 5 } else { 1 }, if is_ref { 2 } else { 0 }, &nal_data);
            sample.extend_from_slice(&(n.len() as u32).to_be_bytes());
            sample.extend_from_slice(&n);
        }
        let _ = c_mbw;
        self.out.push((sample, pts));
        // マーキング
        if is_ref {
            let me = RefPic { id: dec_idx, fnum, poc, long: None, used };
            if adaptive {
                let mut me = me;
                for &(op, a, b) in &mmco {
                    match op {
                        1 => {
                            let pn = fnum as i32 - (a as i32 + 1);
                            let cur = fnum;
                            let i = self.dpb.iter().position(|p| p.long.is_none() && self.frame_num_wrap(p.fnum, cur) == pn).unwrap();
                            self.dpb.remove(i);
                        }
                        2 => {
                            let i = self.dpb.iter().position(|p| p.long == Some(a)).unwrap();
                            self.dpb.remove(i);
                        }
                        3 => {
                            self.dpb.retain(|p| p.long != Some(b));
                            let pn = fnum as i32 - (a as i32 + 1);
                            let cur = fnum;
                            let i = self.dpb.iter().position(|p| p.long.is_none() && self.frame_num_wrap(p.fnum, cur) == pn).unwrap();
                            self.dpb[i].long = Some(b);
                        }
                        4 => {
                            self.max_lt = if a == 0 { None } else { Some(a - 1) };
                            let m = self.max_lt;
                            self.dpb.retain(|p| p.long.is_none() || m.is_some_and(|m| p.long.unwrap() <= m));
                        }
                        6 => {
                            self.dpb.retain(|p| p.long != Some(b));
                            me.long = Some(b);
                        }
                        _ => unreachable!(),
                    }
                }
                self.dpb.push(me);
            } else {
                if self.dpb.len() as u32 >= self.c.max_refs {
                    let cur = fnum;
                    let i = (0..self.dpb.len())
                        .filter(|&i| self.dpb[i].long.is_none())
                        .min_by_key(|&i| self.frame_num_wrap(self.dpb[i].fnum, cur))
                        .unwrap();
                    self.dpb.remove(i);
                }
                self.dpb.push(me);
            }
            assert!(self.dpb.len() as u32 <= self.c.max_refs);
            self.prev_ref_fn = fnum;
        }
    }

    /// MMCO を決める（参照の数が上限を越えないように 1 を足す）
    fn plan_mmco(&mut self, fnum: u32) -> Vec<(u32, u32, u32)> {
        let mut v = Vec::new();
        let mut sim: Vec<(u32, Option<u32>)> = self.dpb.iter().map(|p| (p.fnum, p.long)).collect();
        let mut max_lt = self.max_lt;
        let pn = |f: u32| if f > fnum { f as i32 - MAX_FN as i32 } else { f as i32 };
        if max_lt.is_none() || self.r.pct(20) {
            let m = 1 + self.r.below(2);
            v.push((4, m, 0));
            max_lt = Some(m - 1);
            sim.retain(|p| p.1.is_none_or(|l| l <= m - 1));
        }
        let ml = max_lt.unwrap();
        match self.r.below(3) {
            0 => {
                // 現在のピクチャを長期参照に
                let idx = self.r.below(ml + 1);
                v.push((6, 0, idx));
                sim.retain(|p| p.1 != Some(idx));
                sim.push((fnum, Some(idx)));
            }
            1 => {
                // 短期参照を長期参照に
                let shorts: Vec<u32> = sim.iter().filter(|p| p.1.is_none()).map(|p| p.0).collect();
                if !shorts.is_empty() {
                    let f = shorts[self.r.below(shorts.len() as u32) as usize];
                    let idx = self.r.below(ml + 1);
                    v.push((3, (fnum as i32 - pn(f) - 1) as u32, idx));
                    sim.retain(|p| p.1 != Some(idx));
                    for p in sim.iter_mut() {
                        if p.0 == f && p.1.is_none() {
                            p.1 = Some(idx);
                        }
                    }
                }
                sim.push((fnum, None));
            }
            _ => {
                // 長期参照を外す
                let longs: Vec<u32> = sim.iter().filter_map(|p| p.1).collect();
                if !longs.is_empty() {
                    let l = longs[self.r.below(longs.len() as u32) as usize];
                    v.push((2, l, 0));
                    sim.retain(|p| p.1 != Some(l));
                }
                sim.push((fnum, None));
            }
        }
        // 上限を越えるなら古い短期参照を外す
        while sim.len() as u32 > self.c.max_refs {
            let Some(i) = (0..sim.len()).filter(|&i| sim[i].1.is_none() && sim[i].0 != fnum).min_by_key(|&i| pn(sim[i].0)) else {
                // 短期が無ければ長期を外す（現在のもの以外）
                let i = (0..sim.len() - 1).find(|&i| sim[i].1.is_some()).unwrap();
                let l = sim[i].1.unwrap();
                v.push((2, l, 0));
                sim.remove(i);
                continue;
            };
            v.push((1, (fnum as i32 - pn(sim[i].0) - 1) as u32, 0));
            sim.remove(i);
        }
        v
    }

    #[allow(clippy::too_many_arguments)]
    fn slice(
        &mut self,
        si: u32,
        first: u32,
        end: u32,
        st: u32,
        idr: bool,
        is_ref: bool,
        fnum: u32,
        poc: i32,
        dec_idx: u32,
        mmco: &[(u32, u32, u32)],
        adaptive: bool,
        used: &mut BTreeSet<u32>,
    ) -> Vec<u8> {
        let mut b = Bw::default();
        b.ue(first);
        b.ue(st);
        b.ue(0);
        b.u(4, fnum);
        if idr {
            b.ue(dec_idx & 7);
        }
        if self.c.poc_type == 0 {
            b.u(5, (poc as u32) & 31);
        }
        let nrefs = self.dpb.len() as u32;
        let mut n = [0u32; 2];
        let mut spatial = true;
        let mut lists = [Vec::new(), Vec::new()];
        if st != 2 {
            lists = self.init_lists(st == 1, fnum, poc);
        }
        if st == 1 {
            // 時間ダイレクトが使えるか: 同位置のピクチャが参照したものがすべて DPB にある
            let col = &self.dpb[lists[1][0]];
            let ok = col.used.iter().all(|id| self.dpb.iter().any(|p| p.id == *id));
            spatial = !(ok && self.r.pct(self.c.temporal));
            b.u(1, spatial as u32);
        }
        let mut reorder_any = false;
        if st != 2 {
            let nl = if st == 1 { 2 } else { 1 };
            for l in 0..nl {
                n[l] = if !spatial { if l == 0 { nrefs } else { 1 + self.r.below(nrefs) } } else { 1 + self.r.below(nrefs) };
            }
            let def = [self.c.max_refs.min(2), 1];
            if n[0] != def[0] || (st == 1 && n[1] != def[1]) {
                b.u(1, 1);
                b.ue(n[0] - 1);
                if st == 1 {
                    b.ue(n[1] - 1);
                }
            } else {
                b.u(1, 0);
            }
            // 並べ替え
            for l in 0..nl {
                let allow = spatial;
                if allow && self.r.pct(40) {
                    reorder_any = true;
                    b.u(1, 1);
                    let mut pred = fnum as i32;
                    let mut idx = 0usize;
                    for _ in 0..1 + self.r.below(3.min(n[l])) {
                        let k = self.r.below(nrefs) as usize;
                        let p = &self.dpb[k];
                        let target = match p.long {
                            Some(lt) => {
                                b.ue(2);
                                b.ue(lt);
                                k
                            }
                            None => {
                                let pn = self.frame_num_wrap(p.fnum, fnum);
                                let nowrap = if pn < 0 { pn + MAX_FN as i32 } else { pn };
                                let d = nowrap - pred;
                                if d == 0 {
                                    continue;
                                }
                                if d < 0 {
                                    b.ue(0);
                                    b.ue((-d - 1) as u32);
                                } else {
                                    b.ue(1);
                                    b.ue((d - 1) as u32);
                                }
                                pred = nowrap;
                                k
                            }
                        };
                        // リストに反映
                        if idx < n[l] as usize {
                            let lst = &mut lists[l];
                            lst.truncate(n[l] as usize);
                            while lst.len() < n[l] as usize {
                                lst.push(usize::MAX);
                            }
                            lst.insert(idx, target);
                            idx += 1;
                            let mut j = idx;
                            while j < lst.len() {
                                if lst[j] == target {
                                    lst.remove(j);
                                } else {
                                    j += 1;
                                }
                            }
                            lst.truncate(n[l] as usize);
                        }
                    }
                    b.ue(3);
                } else {
                    b.u(1, 0);
                }
            }
            let _ = reorder_any;
            // 重み
            if (self.c.wp && st == 0) || (self.c.wbi == 1 && st == 1) {
                let ld = self.r.below(7);
                let cd = self.r.below(7);
                b.ue(ld);
                b.ue(cd);
                for l in 0..nl {
                    for _ in 0..n[l] {
                        if self.r.pct(70) {
                            b.u(1, 1);
                            b.se(self.r.range(-(1 << ld) / 2, (1 << ld) + (1 << ld) / 2).clamp(-10, 64));
                            b.se(self.r.range(-30, 30));
                        } else {
                            b.u(1, 0);
                        }
                        if self.r.pct(50) {
                            b.u(1, 1);
                            for _ in 0..2 {
                                b.se(self.r.range(-(1 << cd) / 2, (1 << cd) + (1 << cd) / 2).clamp(-10, 64));
                                b.se(self.r.range(-30, 30));
                            }
                        } else {
                            b.u(1, 0);
                        }
                    }
                }
            }
        }
        if is_ref {
            if idr {
                b.u(1, 0);
                b.u(1, 0);
            } else if adaptive {
                b.u(1, 1);
                for &(op, a, bb) in mmco {
                    b.ue(op);
                    match op {
                        1 => b.ue(a),
                        2 => b.ue(a),
                        3 => {
                            b.ue(a);
                            b.ue(bb);
                        }
                        4 => b.ue(a),
                        6 => b.ue(bb),
                        _ => {}
                    }
                }
                b.ue(0);
            } else {
                b.u(1, 0);
            }
        }
        let qd = self.r.range(-8, 12);
        b.se(qd);
        let idc = match self.r.below(10) {
            0 => 1,
            1 | 2 => 2,
            _ => 0,
        };
        b.ue(idc);
        if idc != 1 {
            b.se(self.r.range(-6, 6));
            b.se(self.r.range(-6, 6));
        }
        // 使った参照
        let lmap = |l: usize, i: u32, lists: &[Vec<usize>; 2], dpb: &[RefPic]| -> u32 { dpb[lists[l][i as usize]].id };
        // MB
        let mut skip = 0u32;
        for a in first..end {
            self.mbs[a as usize].slice = si;
            let kind_pick = self.r.below(100);
            if st != 2 && kind_pick < 15 {
                skip += 1;
                self.mbs[a as usize].kind = Kind::Inter;
                // P_Skip は ref 0、B_Skip はダイレクト
                if st == 0 {
                    used.insert(lmap(0, 0, &lists, &self.dpb));
                } else {
                    for l in 0..2 {
                        for i in 0..n[l] {
                            used.insert(lmap(l, i, &lists, &self.dpb));
                        }
                    }
                }
                continue;
            }
            if st != 2 {
                b.ue(skip);
                skip = 0;
            }
            let intra = st == 2 || kind_pick < 25;
            if intra {
                let off = [5, 23, 0][st as usize];
                if self.r.pct(if st == 2 { 55 } else { 40 }) {
                    // I_PCM
                    b.ue(off + 25);
                    b.align();
                    let (mx, my) = (a % self.c.mbw, a / self.c.mbw);
                    let seed = self.r.next();
                    for i in 0..384u32 {
                        let (x, y, pl) = if i < 256 {
                            (mx * 16 + i % 16, my * 16 + i / 16, 0)
                        } else {
                            let j = (i - 256) % 64;
                            (mx * 8 + j % 8, my * 8 + j / 8, 1 + (i - 256) / 64)
                        };
                        let base = match pl {
                            0 => (x * 3 + y * 2 + ((x / 7) ^ (y / 5)) * 11) as u64 + (seed & 31),
                            1 => (100 + x * 2 + (seed >> 8 & 15) as u32) as u64,
                            _ => (150 + y * 2 + (seed >> 12 & 15) as u32) as u64,
                        };
                        let noise = (self.r.next() % 9) as u64;
                        let v = ((base + noise) % 250 + 3) as u32;
                        b.u(8, v);
                    }
                    self.mbs[a as usize].kind = Kind::Pcm;
                } else {
                    b.ue(off);
                    self.intra_nxn(&mut b, a);
                    b.ue(3); // cbp 0
                }
                continue;
            }
            self.mbs[a as usize].kind = Kind::Inter;
            if st == 0 {
                let t = self.r.below(if n[0] > 1 { 5 } else { 4 });
                b.ue(t);
                let use_ref = |b: &mut Bw, r: &mut Rng| -> u32 {
                    let v = r.below(n[0]);
                    b.te(v, n[0] - 1);
                    v
                };
                if t < 3 {
                    let np = if t == 0 { 1 } else { 2 };
                    let mut refs = [0; 2];
                    for p in 0..np {
                        refs[p] = if n[0] > 1 { use_ref(&mut b, &mut self.r) } else { 0 };
                        used.insert(lmap(0, refs[p], &lists, &self.dpb));
                    }
                    for _ in 0..np {
                        self.mvd(&mut b);
                    }
                } else {
                    let subs: Vec<u32> = (0..4).map(|_| self.r.below(4)).collect();
                    for &s in &subs {
                        b.ue(s);
                    }
                    for _ in 0..4 {
                        let r = if t == 4 || n[0] == 1 { 0 } else { use_ref(&mut b, &mut self.r) };
                        used.insert(lmap(0, r, &lists, &self.dpb));
                    }
                    for &s in &subs {
                        for _ in 0..[1, 2, 2, 4][s as usize] {
                            self.mvd(&mut b);
                        }
                    }
                }
                b.ue(0);
            } else {
                // B
                let t = if self.r.pct(10) { 0 } else if self.r.pct(25) { 22 } else { 1 + self.r.below(21) };
                b.ue(t);
                if t == 0 {
                    for l in 0..2 {
                        for i in 0..n[l] {
                            used.insert(lmap(l, i, &lists, &self.dpb));
                        }
                    }
                } else if t < 22 {
                    const PP: [[u8; 2]; 18] = [
                        [1, 1], [1, 1], [2, 2], [2, 2], [1, 2], [1, 2], [2, 1], [2, 1], [1, 3], [1, 3], [2, 3], [2, 3], [3, 1], [3, 1], [3, 2],
                        [3, 2], [3, 3], [3, 3],
                    ];
                    let parts: Vec<u8> = if t <= 3 { vec![t as u8] } else { PP[(t - 4) as usize].to_vec() };
                    for l in 0..2 {
                        for &p in &parts {
                            if p & (1 << l) != 0 {
                                let v = self.r.below(n[l]);
                                if n[l] > 1 {
                                    b.te(v, n[l] - 1);
                                }
                                used.insert(lmap(l, v, &lists, &self.dpb));
                            }
                        }
                    }
                    for l in 0..2 {
                        for &p in &parts {
                            if p & (1 << l) != 0 {
                                self.mvd(&mut b);
                            }
                        }
                    }
                } else {
                    const SP: [u8; 13] = [0, 1, 2, 3, 1, 1, 2, 2, 3, 3, 1, 2, 3];
                    const SN: [u8; 13] = [0, 1, 1, 1, 2, 2, 2, 2, 2, 2, 4, 4, 4];
                    let subs: Vec<u32> = (0..4).map(|_| self.r.below(13)).collect();
                    for &s in &subs {
                        b.ue(s);
                    }
                    if subs.contains(&0) {
                        for l in 0..2 {
                            for i in 0..n[l] {
                                used.insert(lmap(l, i, &lists, &self.dpb));
                            }
                        }
                    }
                    for l in 0..2 {
                        for &s in &subs {
                            if s != 0 && SP[s as usize] & (1 << l) != 0 {
                                let v = self.r.below(n[l]);
                                if n[l] > 1 {
                                    b.te(v, n[l] - 1);
                                }
                                used.insert(lmap(l, v, &lists, &self.dpb));
                            }
                        }
                    }
                    for l in 0..2 {
                        for &s in &subs {
                            if s != 0 && SP[s as usize] & (1 << l) != 0 {
                                for _ in 0..SN[s as usize] {
                                    self.mvd(&mut b);
                                }
                            }
                        }
                    }
                }
                b.ue(0);
            }
        }
        if skip > 0 {
            b.ue(skip);
        }
        b.trailing()
    }

    fn mvd(&mut self, b: &mut Bw) {
        for _ in 0..2 {
            let v = if self.r.pct(30) { 0 } else { self.r.range(-24, 24) };
            b.se(v);
        }
    }

    /// I_NxN（4x4 か 8x8）の予測モードと色差モードを書く
    fn intra_nxn(&mut self, b: &mut Bw, a: u32) {
        let w = self.c.mbw;
        let (mx, my) = (a % w, a / w);
        let sl = self.mbs[a as usize].slice;
        let avail = |s: &Self, n: Option<u32>| -> bool {
            n.is_some_and(|n| {
                let m = &s.mbs[n as usize];
                m.slice == sl && m.kind != Kind::None && (!s.c.cip || m.kind != Kind::Inter)
            })
        };
        let na = if mx > 0 { Some(a - 1) } else { None };
        let nb = if my > 0 { Some(a - w) } else { None };
        let nd = if mx > 0 && my > 0 { Some(a - w - 1) } else { None };
        let (la, ta, da) = (avail(self, na), avail(self, nb), avail(self, nd));
        let t8 = self.c.t8 && self.r.pct(50);
        if self.c.t8 {
            b.u(1, t8 as u32);
        }
        let mut modes = [2u8; 16];
        let (n, step) = if t8 { (4, 2) } else { (16, 1) };
        const BX: [u32; 16] = [0, 1, 0, 1, 2, 3, 2, 3, 0, 1, 0, 1, 2, 3, 2, 3];
        const BY: [u32; 16] = [0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3];
        for i in 0..n {
            let (x, y) = if t8 { ((i & 1) * 2, (i >> 1) * 2) } else { (BX[i as usize], BY[i as usize]) };
            let left = x > 0 || la;
            let top = y > 0 || ta;
            let tl = if x > 0 && y > 0 {
                true
            } else if x > 0 {
                ta
            } else if y > 0 {
                la
            } else {
                da
            };
            // 予測モード
            let ma = if x > 0 {
                Some(modes[(y * 4 + x - 1) as usize])
            } else if la {
                let m = &self.mbs[na.unwrap() as usize];
                Some(if m.kind == Kind::Nxn { m.modes[(y * 4 + 3) as usize] } else { 2 })
            } else {
                None
            };
            let mb_ = if y > 0 {
                Some(modes[((y - 1) * 4 + x) as usize])
            } else if ta {
                let m = &self.mbs[nb.unwrap() as usize];
                Some(if m.kind == Kind::Nxn { m.modes[(12 + x) as usize] } else { 2 })
            } else {
                None
            };
            let pred = match (ma, mb_) {
                (Some(p), Some(q)) => p.min(q),
                _ => 2,
            };
            let ok: Vec<u8> = (0..9u8)
                .filter(|&m| match m {
                    0 | 3 | 7 => top,
                    1 | 8 => left,
                    4..=6 => top && left && tl,
                    _ => true,
                })
                .collect();
            let m = if ok.contains(&pred) && self.r.pct(30) { pred } else { ok[self.r.below(ok.len() as u32) as usize] };
            if m == pred {
                b.u(1, 1);
            } else {
                b.u(1, 0);
                b.u(3, if m < pred { m } else { m - 1 } as u32);
            }
            for dy in 0..step {
                for dx in 0..step {
                    modes[((y + dy) * 4 + x + dx) as usize] = m;
                }
            }
        }
        let cm: Vec<u32> = (0..4).filter(|&m| match m {
            1 => la,
            2 => ta,
            3 => la && ta && da,
            _ => true,
        }).collect();
        b.ue(cm[self.r.below(cm.len() as u32) as usize]);
        let mb = &mut self.mbs[a as usize];
        mb.kind = Kind::Nxn;
        mb.modes = modes;
    }
}

fn run(c: Cfg) {
    let name = c.name;
    let mut g = Gen { r: Rng(c.seed), dpb: Vec::new(), max_lt: None, prev_ref_fn: 0, mbs: Vec::new(), out: Vec::new(), c };
    // 復号順の計画: (種類, 参照か, IDR か, 表示番号)
    let mut plan: Vec<(char, bool, bool, u32)> = Vec::new();
    let f = g.c.frames;
    let mut s = 0;
    while s < f {
        let e = (s + g.c.idr_every).min(f);
        plan.push(('I', true, true, s));
        let mut a = s;
        match g.c.gop {
            Gop::Pyramid => {
                while a + 4 < e {
                    plan.push(('P', true, false, a + 4));
                    plan.push(('B', true, false, a + 2));
                    plan.push(('B', false, false, a + 1));
                    plan.push(('B', false, false, a + 3));
                    a += 4;
                }
                for d in a + 1..e {
                    plan.push(('P', true, false, d));
                }
            }
            Gop::Ippp => {
                for d in a + 1..e {
                    let r = d % 3 != 2 || d + 1 == e;
                    plan.push(('P', r, false, d));
                }
            }
            Gop::Ipb => {
                while a + 2 < e {
                    plan.push(('P', true, false, a + 2));
                    plan.push(('B', false, false, a + 1));
                    a += 2;
                }
                for d in a + 1..e {
                    plan.push(('P', true, false, d));
                }
            }
        }
        s = e;
    }
    let mut idr_d = 0;
    for (k, &(kind, r, idr, d)) in plan.iter().enumerate() {
        if idr {
            idr_d = d;
        }
        // タイプ 1・2 の POC も同じ順序になるように計画してある
        let poc = 2 * (d - idr_d) as i32;
        g.picture(kind, r, idr, poc, d as i64 + 3, k as u32);
    }
    // 出力: "SYN1" avcC の長さ・avcC・サンプル数・(pts, 長さ, データ)…
    let sps = g.sps();
    let pps = g.pps();
    let (sn, pn) = (nal(7, 3, &sps), nal(8, 3, &pps));
    let mut avcc = vec![1, sn[1], sn[2], sn[3], 0xFF, 0xE1];
    avcc.extend_from_slice(&(sn.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&sn);
    avcc.push(1);
    avcc.extend_from_slice(&(pn.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&pn);
    let mut o = b"SYN1".to_vec();
    o.extend_from_slice(&(avcc.len() as u32).to_le_bytes());
    o.extend_from_slice(&avcc);
    o.extend_from_slice(&(g.out.len() as u32).to_le_bytes());
    for (s, pts) in &g.out {
        o.extend_from_slice(&(*pts as i32).to_le_bytes());
        o.extend_from_slice(&(s.len() as u32).to_le_bytes());
        o.extend_from_slice(s);
    }
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testdata");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("synth_{name}.syn")), o).unwrap();
    println!("synth_{name}: {} フレーム", g.out.len());
}

fn main() {
    let base = |name, seed| Cfg {
        name,
        mbw: 11,
        mbh: 9,
        crop: [0; 4],
        profile: 100,
        level: 30,
        frames: 40,
        poc_type: 0,
        gop: Gop::Pyramid,
        max_refs: 4,
        t8: true,
        d8inf: true,
        cip: false,
        wp: false,
        wbi: 0,
        slices: 1,
        ltr: false,
        temporal: 0,
        idr_every: 1000,
        seed,
        cqp: [0, 0],
    };
    run(Cfg { ..base("multiref", 1) });
    run(Cfg { slices: 3, ..base("slices", 2) });
    run(Cfg { wp: true, wbi: 1, ..base("wp_explicit", 3) });
    run(Cfg { wbi: 2, ..base("wp_implicit", 4) });
    run(Cfg { temporal: 70, ..base("temporal", 5) });
    run(Cfg { temporal: 70, wbi: 2, d8inf: false, level: 20, t8: false, profile: 77, ..base("temporal_4x4", 6) });
    run(Cfg { ltr: true, ..base("ltr", 7) });
    run(Cfg { ltr: true, temporal: 50, wp: true, wbi: 1, slices: 2, idr_every: 17, ..base("mix", 8) });
    run(Cfg { cip: true, gop: Gop::Ippp, wp: true, cqp: [-4, 5], ..base("cip_ippp", 9) });
    run(Cfg { poc_type: 2, gop: Gop::Ippp, cqp: [3, -2], ..base("poc2", 10) });
    run(Cfg { poc_type: 1, gop: Gop::Ipb, temporal: 50, ..base("poc1", 11) });
    run(Cfg { mbw: 13, mbh: 7, crop: [0, 4, 0, 6], slices: 2, ltr: true, wbi: 2, ..base("crop", 12) });
}
