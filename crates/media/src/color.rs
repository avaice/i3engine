//! YUV 4:2:0 → 32 ビット画素の変換と拡大縮小（整数演算）
use crate::avc::Matrix;
use alloc::vec::Vec;

/// 32 ビット画素の並び。各成分の位置（ビット）と、アルファに入れる値
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelLayout {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
    pub alpha: u8,
}

impl PixelLayout {
    /// メモリ上 B,G,R,A（u32 では 0xAARRGGBB）
    pub const BGRA: PixelLayout = PixelLayout { r: 16, g: 8, b: 0, a: 24, alpha: 255 };
    /// メモリ上 R,G,B,A（u32 では 0xAABBGGRR）
    pub const RGBA: PixelLayout = PixelLayout { r: 0, g: 8, b: 16, a: 24, alpha: 255 };
    /// Kingy の画面（0x00RRGGBB）
    pub const XRGB: PixelLayout = PixelLayout { r: 16, g: 8, b: 0, a: 24, alpha: 0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Bilinear,
}

/// 変換元の 3 面
#[derive(Clone, Copy)]
pub struct Yuv<'a> {
    pub width: usize,
    pub height: usize,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub y_stride: usize,
    pub c_stride: usize,
}

// 固定小数点の桁。どの係数も i16 に収まるので、掛け算をまとめて計算できる
const S: i32 = 13;

/// 変換の係数（行列・レンジ・並びごとに作って使い回す）
pub struct Converter {
    ys: i16,
    yo: i16,
    rv: i16,
    gu: i16,
    gv: i16,
    bu: i16,
    layout: PixelLayout,
    alpha: u32,
}

impl Converter {
    pub fn new(matrix: Matrix, full_range: bool, layout: PixelLayout) -> Converter {
        let (kr, kb) = match matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
        };
        let kg = 1.0 - kr - kb;
        let (ys, yo, cs) = if full_range { (1.0, 0, 1.0) } else { (255.0 / 219.0, 16, 255.0 / 224.0) };
        let q = |x: f64| crate::math::round(x * (1 << S) as f64) as i16;
        Converter {
            ys: q(ys),
            yo,
            rv: q(2.0 * (1.0 - kr) * cs),
            gu: q(-2.0 * kb * (1.0 - kb) / kg * cs),
            gv: q(-2.0 * kr * (1.0 - kr) / kg * cs),
            bu: q(2.0 * (1.0 - kb) * cs),
            layout,
            alpha: (layout.alpha as u32) << layout.a,
        }
    }

    /// 1 行を画素にする（u と v は、y と同じ数に並べたもの）
    fn row(&self, y: &[u8], u: &[u8], v: &[u8], out: &mut [u32]) {
        let (ys, yo, rv, gu, gv, bu) = (self.ys, self.yo, self.rv, self.gu, self.gv, self.bu);
        let (l, alpha) = (self.layout, self.alpha);
        let mul = |a: i16, b: i16| a as i32 * b as i32;
        let byte = |x: i32| ((x >> S) as i16).clamp(0, 255) as u32;
        for (((o, &y), &u), &v) in out.iter_mut().zip(y).zip(u).zip(v) {
            let y = mul(y as i16 - yo, ys) + (1 << (S - 1));
            let (u, v) = (u as i16 - 128, v as i16 - 128);
            let (r, g, b) = (byte(y + mul(v, rv)), byte(y + mul(u, gu) + mul(v, gv)), byte(y + mul(u, bu)));
            *o = r << l.r | g << l.g | b << l.b | alpha;
        }
    }

    /// `src` を `dw`×`dh` に拡大縮小して `dst`（1 行 `stride` 画素）に書く
    pub fn convert(&self, src: &Yuv, dst: &mut [u32], stride: usize, dw: usize, dh: usize, filter: Filter) {
        let (sw, sh) = (src.width, src.height);
        let need = |rows: usize, stride: usize, w: usize| (rows - 1).checked_mul(stride).and_then(|x| x.checked_add(w));
        if sw < 2 || sh < 2 || dw == 0 || dh == 0 || stride < dw || src.y_stride < sw {
            return;
        }
        let (cw, ch) = (sw.div_ceil(2), sh.div_ceil(2));
        if src.c_stride < cw
            || need(dh, stride, dw).is_none_or(|n| dst.len() < n)
            || need(sh, src.y_stride, sw).is_none_or(|n| src.y.len() < n)
            || need(ch, src.c_stride, cw).is_none_or(|n| src.u.len() < n || src.v.len() < n)
        {
            return;
        }
        if dw == sw && dh == sh {
            self.same_size(src, dst, stride);
        } else if filter == Filter::Nearest {
            self.nearest(src, dst, stride, dw, dh);
        } else {
            self.bilinear(src, dst, stride, dw, dh);
        }
    }

    fn same_size(&self, s: &Yuv, dst: &mut [u32], stride: usize) {
        let w = s.width;
        let (mut u, mut v) = (alloc::vec![0u8; w], alloc::vec![0u8; w]);
        for y in 0..s.height {
            if y % 2 == 0 {
                let co = (y / 2) * s.c_stride;
                widen(&s.u[co..], &mut u);
                widen(&s.v[co..], &mut v);
            }
            self.row(&s.y[y * s.y_stride..][..w], &u, &v, &mut dst[y * stride..][..w]);
        }
    }

    fn nearest(&self, s: &Yuv, dst: &mut [u32], stride: usize, dw: usize, dh: usize) {
        let xs: Vec<u32> = (0..dw).map(|x| ((2 * x + 1) * s.width / (2 * dw)) as u32).collect();
        // 広げるなら画素にしてから並べ、縮めるなら並べてから画素にする
        let grow = dw >= s.width;
        let n = dw.min(s.width);
        let (mut l, mut u, mut v) = (alloc::vec![0u8; n], alloc::vec![0u8; n], alloc::vec![0u8; n]);
        let mut line = alloc::vec![0u32; if grow { n } else { 0 }];
        let mut last = None;
        for y in 0..dh {
            let sy = (2 * y + 1) * s.height / (2 * dh);
            if last.replace(sy) == Some(sy) {
                dst.copy_within((y - 1) * stride..(y - 1) * stride + dw, y * stride); // 上の行と同じ
                continue;
            }
            let yr = &s.y[sy * s.y_stride..][..s.width];
            let co = (sy / 2) * s.c_stride;
            let (ur, vr) = (&s.u[co..], &s.v[co..]);
            let out = &mut dst[y * stride..][..dw];
            if grow {
                widen(ur, &mut u);
                widen(vr, &mut v);
                self.row(yr, &u, &v, &mut line);
                for (o, &x) in out.iter_mut().zip(&xs) {
                    *o = line[x as usize];
                }
            } else {
                for (i, &x) in xs.iter().enumerate() {
                    let x = x as usize;
                    (l[i], u[i], v[i]) = (yr[x], ur[x / 2], vr[x / 2]);
                }
                self.row(&l, &u, &v, out);
            }
        }
    }

    fn bilinear(&self, s: &Yuv, dst: &mut [u32], stride: usize, dw: usize, dh: usize) {
        // 16.16 の固定小数点で、画素の中心を合わせる
        let pos = |d: usize, n: usize, len: usize| -> (usize, usize, u32) {
            let p = (((2 * d + 1) as i64 * len as i64 * 65536) / (2 * n as i64) - 32768).max(0);
            let i = ((p >> 16) as usize).min(len - 1);
            let f = if i + 1 < len { ((p >> 8) & 255) as u32 } else { 0 };
            (i, (i + 1).min(len - 1), f)
        };
        let (cw, chh) = (s.width.div_ceil(2), s.height.div_ceil(2));
        let lx: Vec<(u32, u32, u32)> =
            (0..dw).map(|x| pos(x, dw, s.width)).map(|(a, b, f)| (a as u32, b as u32, f)).collect();
        let cx: Vec<(u32, u32, u32)> =
            (0..dw).map(|x| pos(x, dw, cw)).map(|(a, b, f)| (a as u32, b as u32, f)).collect();
        // 縦に混ぜた 1 行（256 倍）を作ってから横に混ぜる
        let (mut yr, mut ur, mut vr) = (alloc::vec![0u16; s.width], alloc::vec![0u16; cw], alloc::vec![0u16; cw]);
        let vmix = |out: &mut [u16], a: &[u8], b: &[u8], f: u32| {
            for ((o, &x), &y) in out.iter_mut().zip(a.iter()).zip(b.iter()) {
                *o = (x as u32 * (256 - f) + y as u32 * f) as u16;
            }
        };
        let h = |r: &[u16], (a, b, f): (u32, u32, u32)| -> u8 {
            ((r[a as usize] as u32 * (256 - f) + r[b as usize] as u32 * f + 32768) >> 16) as u8
        };
        let (mut l, mut u, mut v) = (alloc::vec![0u8; dw], alloc::vec![0u8; dw], alloc::vec![0u8; dw]);
        for y in 0..dh {
            let (y0, y1, fy) = pos(y, dh, s.height);
            let (c0, c1, fcy) = pos(y, dh, chh);
            vmix(&mut yr, &s.y[y0 * s.y_stride..y0 * s.y_stride + s.width], &s.y[y1 * s.y_stride..], fy);
            vmix(&mut ur, &s.u[c0 * s.c_stride..c0 * s.c_stride + cw], &s.u[c1 * s.c_stride..], fcy);
            vmix(&mut vr, &s.v[c0 * s.c_stride..c0 * s.c_stride + cw], &s.v[c1 * s.c_stride..], fcy);
            for (i, (&at, &c)) in lx.iter().zip(&cx).enumerate() {
                (l[i], u[i], v[i]) = (h(&yr, at), h(&ur, c), h(&vr, c));
            }
            self.row(&l, &u, &v, &mut dst[y * stride..][..dw]);
        }
    }
}

// 横に半分の数の値を、2 つずつ並べる
fn widen(from: &[u8], to: &mut [u8]) {
    let (pairs, rest) = to.as_chunks_mut::<2>();
    for (pair, &c) in pairs.iter_mut().zip(from) {
        *pair = [c, c];
    }
    if let [last] = rest {
        *last = from[pairs.len()];
    }
}
