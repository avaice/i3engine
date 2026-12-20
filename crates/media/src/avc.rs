//! avcC と標本から、再生に要る情報だけを読む（寸法・色の行列・参照されないフレームか）
use alloc::vec::Vec;

/// YUV → RGB の行列
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvcInfo {
    pub profile: u8,
    pub level: u8,
    /// 切り取り後の画素寸法
    pub width: u32,
    pub height: u32,
    /// 画素の縦横比（sar_w, sar_h）
    pub sar: (u32, u32),
    pub matrix: Matrix,
    pub full_range: bool,
    /// NAL の長さのバイト数
    pub len_size: usize,
}

struct Bits {
    d: Vec<u8>,
    pos: usize,
}

impl Bits {
    /// エミュレーション防止バイトを除いて読む
    fn new(nal: &[u8]) -> Bits {
        let mut d = Vec::with_capacity(nal.len());
        let mut zeros = 0;
        for &b in nal {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            d.push(b);
        }
        Bits { d, pos: 0 }
    }
    fn bit(&mut self) -> Option<u32> {
        let b = *self.d.get(self.pos / 8)?;
        let v = (b >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(v as u32)
    }
    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }
    fn ue(&mut self) -> Option<u32> {
        let mut z = 0;
        while self.bit()? == 0 {
            z += 1;
            if z > 31 {
                return None;
            }
        }
        Some(((1u64 << z) - 1 + self.bits(z)? as u64).min(u32::MAX as u64) as u32)
    }
    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) } as i32)
    }
}

/// avcC を読む。最初の SPS を解釈する
pub fn parse_avcc(c: &[u8]) -> Option<AvcInfo> {
    if c.len() < 8 || c[0] != 1 {
        return None;
    }
    let len_size = (c[4] & 3) as usize + 1;
    if c[5] & 31 == 0 {
        return None;
    }
    let l = u16::from_be_bytes([c[6], c[7]]) as usize;
    let sps = c.get(8..8 + l)?;
    let mut info = parse_sps(sps)?;
    info.len_size = len_size;
    Some(info)
}

fn skip_scaling_list(b: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            next = (last + b.se()? + 256) % 256;
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// SPS の NAL（ヘッダバイトから）
pub fn parse_sps(nal: &[u8]) -> Option<AvcInfo> {
    if nal.first()? & 31 != 7 {
        return None;
    }
    let mut b = Bits::new(&nal[1..]);
    let profile = b.bits(8)? as u8;
    b.bits(8)?;
    let level = b.bits(8)? as u8;
    b.ue()?;
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.bit()?;
        }
        b.ue()?;
        b.ue()?;
        b.bit()?;
        if b.bit()? == 1 {
            for i in 0..if chroma != 3 { 8 } else { 12 } {
                if b.bit()? == 1 {
                    skip_scaling_list(&mut b, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?; // log2_max_frame_num
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            let n = b.ue()?;
            if n > 255 {
                return None;
            }
            for _ in 0..n {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // max_num_ref_frames
    b.bit()?;
    let mbw = b.ue()?.checked_add(1)?;
    let mbh_map = b.ue()?.checked_add(1)?;
    let frame_mbs_only = b.bit()?;
    if frame_mbs_only == 0 {
        b.bit()?;
    }
    b.bit()?;
    let mbh = mbh_map.checked_mul(2 - frame_mbs_only)?;
    if mbw > 1024 || mbh > 1024 {
        return None;
    }
    let (mut w, mut h) = (mbw * 16, mbh * 16);
    if b.bit()? == 1 {
        let (l, r, t, bo) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let (cx, cy) = if chroma == 0 { (1, 2 - frame_mbs_only) } else { (2, 2 * (2 - frame_mbs_only)) };
        let cw = l.checked_add(r)?.checked_mul(cx)?;
        let ch = t.checked_add(bo)?.checked_mul(cy)?;
        if cw >= w || ch >= h {
            return None;
        }
        w -= cw;
        h -= ch;
    }
    let mut info = AvcInfo {
        profile,
        level,
        width: w,
        height: h,
        sar: (1, 1),
        // 色の指定がなければ、ブラウザと同じく SD は 601、HD は 709
        matrix: if h >= 720 { Matrix::Bt709 } else { Matrix::Bt601 },
        full_range: false,
        len_size: 4,
    };
    if b.bit() != Some(1) {
        return Some(info);
    }
    // VUI
    let vui = (|| {
        if b.bit()? == 1 {
            let idc = b.bits(8)?;
            const SAR: [(u32, u32); 17] = [
                (0, 0),
                (1, 1),
                (12, 11),
                (10, 11),
                (16, 11),
                (40, 33),
                (24, 11),
                (20, 11),
                (32, 11),
                (80, 33),
                (18, 11),
                (15, 11),
                (64, 33),
                (160, 99),
                (4, 3),
                (3, 2),
                (2, 1),
            ];
            if idc == 255 {
                info.sar = (b.bits(16)?, b.bits(16)?);
            } else if let Some(&s) = SAR.get(idc as usize) {
                info.sar = s;
            }
            if info.sar.0 == 0 || info.sar.1 == 0 {
                info.sar = (1, 1);
            }
        }
        if b.bit()? == 1 {
            b.bit()?;
        }
        if b.bit()? == 1 {
            b.bits(3)?;
            info.full_range = b.bit()? == 1;
            if b.bit()? == 1 {
                b.bits(16)?;
                match b.bits(8)? {
                    1 => info.matrix = Matrix::Bt709,
                    5 | 6 => info.matrix = Matrix::Bt601,
                    _ => {}
                }
            }
        }
        Some(())
    })();
    let _ = vui;
    Some(info)
}

/// 標本（長さ前置の NAL 列）が参照されないピクチャか（最初のスライスの nal_ref_idc が 0）
pub fn is_disposable(sample: &[u8], len_size: usize) -> bool {
    let mut p = 0;
    while p + len_size <= sample.len() {
        let mut l = 0usize;
        for i in 0..len_size {
            l = (l << 8) | sample[p + i] as usize;
        }
        p += len_size;
        let Some(&h) = sample.get(p) else { return false };
        if matches!(h & 31, 1 | 5) {
            return (h >> 5) & 3 == 0;
        }
        p = p.saturating_add(l);
    }
    false
}
