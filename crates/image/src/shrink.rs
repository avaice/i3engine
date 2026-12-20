//! 面積の平均で縮める。元の行を上から 1 行ずつ渡すので、残るのは縮めた結果だけ

use alloc::vec::Vec;

use crate::{Error, Image, zeroed};

/// `fit` から出力の大きさを決める。縮めないなら None
pub fn target(width: u32, height: u32, fit: Option<(u32, u32)>) -> Option<(u32, u32)> {
    let (fit_w, fit_h) = fit?;
    if width == 0 || height == 0 {
        return None;
    }
    let out = (fit_w.clamp(1, width), fit_h.clamp(1, height));
    (out != (width, height)).then_some(out)
}

/// 結果の画素が占めるバイト数
pub fn output_bytes(width: u32, height: u32, fit: Option<(u32, u32)>) -> u64 {
    let (w, h) = target(width, height, fit).unwrap_or((width, height));
    w as u64 * h as u64 * 4
}

/// 出力の 1 画素に入る、元の画素の範囲。重みは「元の 1 画素 = 出力の幅」の単位で、合計はちょうど元の幅になる
#[derive(Clone, Copy, Default)]
struct Span {
    /// 最初の元の画素と、その重み
    start: u32,
    left: u32,
    /// 丸ごと入る画素の数（重みは出力の幅）
    whole: u32,
    /// そのあとの 1 画素の重み（0 ならない）
    right: u32,
}

pub struct Shrink {
    out: Vec<u32>,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    spans: Vec<Span>,
    /// 横に縮めた 1 行（画素ごとに B, G, R, A）
    row: Vec<u32>,
    /// 縦に足している途中の 1 行
    acc: Vec<u64>,
    /// 次に受け取る元の行
    y: u32,
    /// 透明度つきで平均する（色は透明度で重みづけする）
    alpha: bool,
    opaque: bool,
}

impl Shrink {
    pub fn new(src: (u32, u32), out: (u32, u32), alpha: bool) -> Result<Shrink, Error> {
        let (src_w, src_h) = src;
        let (out_w, out_h) = out;
        let mut spans: Vec<Span> = zeroed(out_w as usize)?;
        for (o, span) in spans.iter_mut().enumerate() {
            // 出力の o 番目は、元の [o * src_w, (o + 1) * src_w) / out_w に当たる
            let from = o as u32 * src_w;
            let start = from / out_w;
            let left = ((start + 1) * out_w - from).min(src_w);
            let rest = src_w - left;
            *span = Span { start, left, whole: rest / out_w, right: rest % out_w };
        }
        Ok(Shrink {
            out: zeroed(out_w as usize * out_h as usize)?,
            src_w,
            src_h,
            out_w,
            out_h,
            spans,
            row: zeroed(out_w as usize * 4)?,
            acc: zeroed(out_w as usize * 4)?,
            y: 0,
            alpha,
            opaque: true,
        })
    }

    /// 元の 1 行（`src_w` 画素）を足す
    pub fn push(&mut self, src: &[u32]) {
        if self.y >= self.src_h || src.len() < self.src_w as usize {
            return;
        }
        let out_w = self.out_w;
        let alpha = self.alpha;
        // 画素を、足し合わせる 4 つの値にする
        let split = |p: u32| -> [u32; 4] {
            let (c0, c1, c2, al) = (p & 0xFF, p >> 8 & 0xFF, p >> 16 & 0xFF, p >> 24);
            if alpha { [c0 * al, c1 * al, c2 * al, al] } else { [c0, c1, c2, 0] }
        };
        for (span, cell) in self.spans.iter().zip(self.row.chunks_exact_mut(4)) {
            let start = span.start as usize;
            let first = split(src[start]);
            let mut sum = [0u32; 4];
            for &p in &src[start + 1..start + 1 + span.whole as usize] {
                let v = split(p);
                for i in 0..4 {
                    sum[i] += v[i];
                }
            }
            for i in 0..4 {
                cell[i] = first[i] * span.left + sum[i] * out_w;
            }
            if span.right > 0 {
                let last = split(src[start + 1 + span.whole as usize]);
                for i in 0..4 {
                    cell[i] += last[i] * span.right;
                }
            }
        }

        // 縦も同じ単位で、この行を多くて 2 つの出力の行に分ける
        let from = self.y as u64 * self.out_h as u64;
        let o = from / self.src_h as u64;
        let next = (o + 1) * self.src_h as u64;
        let top = (next - from).min(self.out_h as u64);
        for (acc, &v) in self.acc.iter_mut().zip(&self.row) {
            *acc += top * v as u64;
        }
        if from + self.out_h as u64 >= next {
            self.emit(o as u32);
            let bottom = self.out_h as u64 - top;
            for (acc, &v) in self.acc.iter_mut().zip(&self.row) {
                *acc = bottom * v as u64;
            }
        }
        self.y += 1;
    }

    fn emit(&mut self, o: u32) {
        let start = o as usize * self.out_w as usize;
        let Some(out) = self.out.get_mut(start..start + self.out_w as usize) else { return };
        // 重みの合計
        let total = self.src_w as u64 * self.src_h as u64;
        for (p, acc) in out.iter_mut().zip(self.acc.chunks_exact(4)) {
            if !self.alpha {
                let c = |v: u64| ((v + total / 2) / total) as u32;
                *p = 0xFF00_0000 | c(acc[2]) << 16 | c(acc[1]) << 8 | c(acc[0]);
                continue;
            }
            let weight = acc[3];
            let al = ((weight + total / 2) / total) as u32;
            if al < 255 {
                self.opaque = false;
            }
            if weight == 0 {
                *p = 0;
                continue;
            }
            let c = |v: u64| ((v + weight / 2) / weight) as u32;
            *p = al << 24 | c(acc[2]) << 16 | c(acc[1]) << 8 | c(acc[0]);
        }
    }

    pub fn finish(self, full: (u32, u32)) -> Image {
        Image {
            pixels: self.out,
            width: self.out_w,
            height: self.out_h,
            full_width: full.0,
            full_height: full.1,
            opaque: self.opaque,
        }
    }
}

/// 上から 1 行ずつ受け取って画像にする。縮めるなら縮めながら
pub enum Output {
    Full { pixels: Vec<u32>, width: u32, height: u32, opaque: bool },
    Shrink(Shrink, (u32, u32)),
}

impl Output {
    /// `alpha`: 不透明でない画素が来るかもしれない
    pub fn new(width: u32, height: u32, fit: Option<(u32, u32)>, alpha: bool) -> Result<Output, Error> {
        Ok(match target(width, height, fit) {
            Some(out) => Output::Shrink(Shrink::new((width, height), out, alpha)?, (width, height)),
            None => {
                let mut pixels = Vec::new();
                pixels.try_reserve_exact(width as usize * height as usize).map_err(|_| Error::TooLarge)?;
                Output::Full { pixels, width, height, opaque: true }
            }
        })
    }

    /// 1 行（幅の分の画素）を足す。高さを超えた分は捨てる
    pub fn push(&mut self, row: &[u32]) {
        match self {
            Output::Full { pixels, width, height, opaque } => {
                let width = *width as usize;
                if row.len() >= width && pixels.len() < width * *height as usize {
                    pixels.extend_from_slice(&row[..width]);
                    *opaque &= row[..width].iter().fold(!0, |all, &p| all & p) >> 24 == 255;
                }
            }
            Output::Shrink(shrink, _) => shrink.push(row),
        }
    }

    /// 足りない行は透明で埋める
    pub fn finish(self) -> Image {
        match self {
            Output::Full { mut pixels, width, height, mut opaque } => {
                let len = width as usize * height as usize;
                if pixels.len() < len {
                    pixels.resize(len, 0);
                    opaque = false;
                }
                Image { pixels, width, height, full_width: width, full_height: height, opaque }
            }
            Output::Shrink(shrink, full) => shrink.finish(full),
        }
    }
}

/// 読み終えた画素を縮める（縮めないなら、そのまま包む）
pub fn fit(pixels: Vec<u32>, width: u32, height: u32, opaque: bool, fit: Option<(u32, u32)>) -> Result<Image, Error> {
    let Some(out) = target(width, height, fit) else {
        return Ok(Image { pixels, width, height, full_width: width, full_height: height, opaque });
    };
    let mut shrink = Shrink::new((width, height), out, !opaque)?;
    for row in pixels.chunks_exact(width as usize) {
        shrink.push(row);
    }
    Ok(shrink.finish((width, height)))
}
