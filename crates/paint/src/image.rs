// 画像を持ち、長方形の大きさに伸び縮みさせて描く
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use layout::Rect;

use crate::raster::{self, Bounds};

const LIMIT: usize = 48 << 20; // 伸び縮みさせた絵を覚えておく量の上限（byte）。1枚でこの半分を超える絵は覚えずに毎回作る
const LONGEST: u32 = 1 << 24; // これより長い辺の画像は受け取らない
const ONE: u64 = 4096; // 重みの合計

/// add_image に渡す画像
#[derive(Clone)]
pub struct Image {
    /// 0xAARRGGBB（AA = 255 で不透明。乗算済みではない）。左上から横に width 個ずつ
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// 元の (幅, 高さ)。レイアウトにはこれを答える。縮めて読んだのでなければ (width, height)
    pub natural: (u32, u32),
    /// true なら AA を見ずに、全部を不透明として描く
    pub opaque: bool,
}

/// ベクタ画像（SVG）の手がかり。描く大きさで読み直せる
#[derive(Clone, Copy)]
pub struct Vector {
    pub intrinsic: layout::Intrinsic,
    /// 画素にしようとした大きさ。置く所がこれより大きければ、読み直す
    pub asked: (u32, u32),
    /// 文字があれば、描いたときのフォントの世代。変わったら読み直す
    pub fonts: Option<u32>,
}

struct Picture {
    src: String,
    pixels: Vec<u32>, // 不透明なら 0x00RRGGBB、そうでなければ色に濃さを掛けた 0xAARRGGBB
    width: u32,
    height: u32,
    natural: (u32, u32),
    vector: Option<Vector>,
    opaque: bool,
    scaled: Vec<Scaled>,
    used: u32,  // 最後に渡した・描いた draw の番号（捨てる順）
    drawn: u32, // 最後に描いた draw の番号
}

// 伸び縮みさせて覚えている絵
struct Scaled {
    width: u32,
    height: u32,
    nearest: bool,
    pixels: Vec<u32>,
    used: u32, // 最後に描いた draw の番号
}

// 伸び縮みの、1方向ぶんの読み方。出力 i は、入力の first[i] 番目から weights[starts[i]..starts[i + 1]] を掛けて足す
#[derive(Default)]
struct Axis {
    first: Vec<u32>,
    starts: Vec<u32>,
    weights: Vec<u16>, // 出力1つぶんの合計が ONE
}

impl Axis {
    // source 個を size 個にするときの、出力 from..to の読み方にする。nearest なら拡大で補間しない
    fn set(&mut self, source: u32, size: u32, from: u32, to: u32, nearest: bool) {
        self.first.clear();
        self.starts.clear();
        self.weights.clear();
        let (source, size) = (source as u64, size as u64);
        for i in from as u64..to as u64 {
            self.starts.push(self.weights.len() as u32);
            if size < source {
                // 縮小は面積の平均。出力 i は、入力の [i × source, (i + 1) × source) ÷ size に当たる
                let (start, end) = (i * source, (i + 1) * source);
                let level = |at: u64| ((at - start) * ONE + source / 2) / source; // start から at までの重み
                let mut input = start / size;
                self.first.push(input as u32);
                loop {
                    let edge = ((input + 1) * size).min(end);
                    self.weights.push((level(edge) - level((input * size).max(start))) as u16);
                    if edge == end {
                        break;
                    }
                    input += 1;
                }
            } else if nearest {
                // 補間しない拡大は、出力の画素の中心に当たる入力の画素
                self.first.push((((2 * i + 1) * source / (2 * size)).min(source - 1)) as u32);
                self.weights.push(ONE as u16);
            } else {
                // 拡大は、画素の中心どうしの間を補間する
                let at = ((2 * i + 1) * source).saturating_sub(size); // 入力での位置 × 2 × size
                let input = (at / (2 * size)).min(source - 1);
                let next = if input + 1 < source { at % (2 * size) * ONE / (2 * size) } else { 0 };
                self.first.push(input as u32);
                self.weights.push((ONE - next) as u16);
                if next != 0 {
                    self.weights.push(next as u16);
                }
            }
        }
        self.starts.push(self.weights.len() as u32);
    }

    fn len(&self) -> usize {
        self.first.len()
    }

    fn taps(&self, i: usize) -> (usize, &[u16]) {
        (self.first[i] as usize, &self.weights[self.starts[i] as usize..self.starts[i + 1] as usize])
    }
}

// 伸び縮みの計算。1つの u64 に 32bit ずつ2色（青と赤、緑と濃さ）を置いて、まとめて掛ける
#[derive(Default)]
struct Scaler {
    xs: Axis,
    ys: Axis,
    sums: Vec<[u64; 2]>,
    lines: [Vec<[u64; 2]>; 2], // 入力の行を横にだけ伸び縮みさせたもの（拡大では、同じ行を続けて使う）
    copy_cols: bool,          // 横は各出力画素が入力画素1つを読むだけ
    rows: [usize; 2],          // lines が入力の何行目か
}

const NO_ROW: usize = usize::MAX;

impl Scaler {
    // source の大きさの絵を size の大きさにしたものの、横 xs・縦 ys の範囲を作る用意をする
    fn set(&mut self, source: (u32, u32), size: (u32, u32), xs: core::ops::Range<u32>, ys: core::ops::Range<u32>, nearest: bool) {
        self.xs.set(source.0, size.0, xs.start, xs.end, nearest);
        self.ys.set(source.1, size.1, ys.start, ys.end, nearest);
        self.rows = [NO_ROW; 2];
        self.copy_cols = size.0 >= source.0 && (nearest || size.0 == source.0);
    }

    // 入力の1行を、横に伸び縮みさせる
    fn across(xs: &Axis, input: &[u32], line: &mut Vec<[u64; 2]>) {
        let spread = |pixel: u32| {
            let pixel = pixel as u64;
            [(pixel & 0xFF) | (pixel & 0xFF_0000) << 16, (pixel >> 8 & 0xFF) | (pixel >> 24) << 32]
        };
        line.clear();
        line.resize(xs.len(), [0; 2]);
        let mut weights = xs.weights.as_slice();
        for ((sum, &first), ends) in line.iter_mut().zip(&xs.first).zip(xs.starts.windows(2)) {
            let Some((taps, rest)) = weights.split_at_checked((ends[1] - ends[0]) as usize) else { return };
            weights = rest;
            let Some(pixels) = input.get(first as usize..first as usize + taps.len()) else { continue };
            *sum = match (pixels, taps) {
                (&[pixel], _) => spread(pixel).map(|colors| colors * ONE),
                (&[a, b], &[first, second]) => {
                    let (a, b) = (spread(a), spread(b));
                    [a[0] * first as u64 + b[0] * second as u64, a[1] * first as u64 + b[1] * second as u64]
                }
                _ => pixels.iter().zip(taps).fold([0; 2], |sum, (&pixel, &tap)| {
                    let colors = spread(pixel);
                    [sum[0] + colors[0] * tap as u64, sum[1] + colors[1] * tap as u64]
                }),
            };
        }
    }

    // 出力の y 行目（set に渡した ys の中での番号）を out に作る
    fn row(&mut self, pixels: &[u32], stride: usize, y: usize, out: &mut [u32]) {
        let (top, down) = self.ys.taps(y);
        if self.copy_cols && down == [ONE as u16]
            && let Some(input) = pixels.get(top * stride..(top + 1) * stride)
        {
            // 縦横とも重みが ONE なら丸めや色の計算は要らない。
            for (dest, &x) in out.iter_mut().zip(&self.xs.first) {
                if let Some(&pixel) = input.get(x as usize) {
                    *dest = pixel;
                } else {
                    *dest = 0;
                }
            }
            return;
        }
        const HALF: u64 = 1 << 23 | 1 << 55; // 四捨五入のため
        let Scaler { xs, sums, lines, rows, .. } = self;
        sums.clear();
        sums.resize(xs.len(), [HALF; 2]);
        for (row, &down) in (top..).zip(down).filter(|(_, down)| **down != 0) {
            let kept = match rows.iter().position(|&kept| kept == row) {
                Some(kept) => kept,
                None => {
                    // 上の行のほうを捨てる
                    let kept = (rows[1] == NO_ROW || rows[0] != NO_ROW && rows[1] < rows[0]) as usize;
                    let Some(input) = pixels.get(row * stride..(row + 1) * stride) else { continue };
                    Self::across(xs, input, &mut lines[kept]);
                    rows[kept] = row;
                    kept
                }
            };
            for (sum, line) in sums.iter_mut().zip(&lines[kept]) {
                *sum = [sum[0] + line[0] * down as u64, sum[1] + line[1] * down as u64];
            }
        }
        for (out, sum) in out.iter_mut().zip(sums.iter()) {
            let [red_blue, alpha_green] = sum.map(|sum| sum >> 24);
            *out = (red_blue & 0xFF
                | red_blue >> 16 & 0xFF_0000
                | (alpha_green & 0xFF) << 8
                | alpha_green >> 8 & 0xFF00_0000) as u32;
        }
    }
}

// 色に濃さを掛ける。全部が不透明だったら true。まとまりの中では、どの画素も同じ計算をして SIMD で進められるようにする
fn premultiply(pixels: &mut [u32]) -> bool {
    let mut opaque = true;
    for chunk in pixels.chunks_mut(16) {
        if chunk.iter().fold(u32::MAX, |all, &pixel| all & pixel) >> 24 == 255 {
            continue;
        }
        opaque = false;
        for pixel in chunk {
            let alpha = *pixel >> 24;
            // (色 × 濃さ) ÷ 255 を四捨五入したもの。濃さが 255 なら色のまま
            let scale = |colors: u32, half: u32, mask: u32| {
                let product = (colors & mask) * alpha + half;
                (product + (product >> 8 & mask)) >> 8 & mask
            };
            *pixel = alpha << 24 | scale(*pixel, 0x80_0080, 0xFF_00FF) | scale(*pixel >> 8, 0x00_0080, 0x00_00FF) << 8;
        }
    }
    opaque
}

// 1行を、source の濃さを型にして color（0xAARRGGBB）で塗る
fn stencil(target: &mut [u32], source: &[u32], color: u32) {
    let alpha = color >> 24;
    let (red_blue, green) = (color & 0xFF_00FF, color & 0x00_FF00);
    for (under, &pixel) in target.iter_mut().zip(source) {
        let cover = (pixel >> 24) * alpha + 128;
        match (cover + (cover >> 8)) >> 8 {
            0 => {}
            255 => *under = color & 0xFF_FFFF,
            cover => {
                let weight = cover + (cover >> 7); // 0〜256
                let rest = 256 - weight;
                *under = ((red_blue * weight + (*under & 0xFF_00FF) * rest + 0x80_0080) >> 8 & 0xFF_00FF)
                    | ((green * weight + (*under & 0x00_FF00) * rest + 0x00_8000) >> 8 & 0x00_FF00);
            }
        }
    }
}

// 1行を描く。mask があれば、濃さを型にしてその色で塗る。不透明でなければ、濃さを掛けてある色を下の色に重ねる
fn put(target: &mut [u32], source: &[u32], opaque: bool, mask: Option<u32>) {
    if let Some(color) = mask {
        return stencil(target, source, color);
    }
    if opaque {
        let count = target.len().min(source.len());
        target[..count].copy_from_slice(&source[..count]);
        return;
    }
    for (under, &pixel) in target.iter_mut().zip(source) {
        match pixel >> 24 {
            0 => {}
            255 => *under = pixel & 0xFF_FFFF,
            alpha => {
                let rest = 255 - alpha;
                let rest = rest + (rest >> 7); // 0〜256
                let red_blue = ((*under & 0xFF_00FF) * rest + 0x80_0080) >> 8 & 0xFF_00FF;
                let green = ((*under & 0x00_FF00) * rest + 0x00_8000) >> 8 & 0x00_FF00;
                *under = (pixel & 0xFF_FFFF) + (red_blue | green);
            }
        }
    }
}

#[derive(Default)]
pub struct Images {
    pictures: Vec<Picture>,
    slots: Vec<u32>, // ページの画像の番号 → pictures の番号 + 1（まだ渡されていなければ 0）
    tick: u32,       // draw の番号
    scaled: usize,   // 覚えている伸び縮みさせた絵の量（byte）
    limit: Option<usize>, // scaled の上限（None なら LIMIT）
    scaler: Scaler,
    line: Vec<u32>, // 1行ぶんの置き場
    redo: Vec<String>, // 画素を捨てた画像のうち、描こうとしたもの（読み直しが要る）
}

impl Images {

    /// src の画素の入れ物を取り出す（すぐに add で差し替えるときに、使い回す）
    pub fn take_pixels(&mut self, src: &str) -> Vec<u32> {
        self.pictures.iter_mut().find(|picture| picture.src == src).map_or(Vec::new(), |picture| core::mem::take(&mut picture.pixels))
    }

    /// 大きさが size の不透明な絵の画素（伸び縮みさせて覚えた絵は捨てる）
    pub fn opaque_pixels(&mut self, src: &str, size: (u32, u32)) -> Option<&mut [u32]> {
        let picture = self.pictures.iter_mut().find(|picture| picture.src == src)?;
        if !picture.opaque || picture.pixels.is_empty() || picture.vector.is_some() || (picture.width, picture.height) != size {
            return None;
        }
        self.scaled -= picture.scaled.drain(..).map(|scaled| scaled.pixels.len() * 4).sum::<usize>();
        picture.used = self.tick;
        Some(&mut picture.pixels)
    }

    pub fn add_vector(&mut self, src: &str, mut image: Image, vector: Option<Vector>, page: &[String]) -> bool {
        let count = (image.width as usize).checked_mul(image.height as usize);
        if count != Some(image.pixels.len()) || count == Some(0) || image.width.max(image.height) > LONGEST {
            return false;
        }
        let opaque = image.opaque || premultiply(&mut image.pixels);
        if opaque {
            image.pixels.iter_mut().for_each(|pixel| *pixel &= 0xFF_FFFF);
        }
        self.put_picture(src, image, vector, opaque, page);
        true
    }

    /// 不透明な絵を渡す。画素は 0x00RRGGBB
    pub fn add_frame(&mut self, src: &str, pixels: Vec<u32>, (width, height): (u32, u32), natural: (u32, u32), page: &[String]) -> bool {
        if pixels.is_empty() || (width as usize).checked_mul(height as usize) != Some(pixels.len()) || width.max(height) > LONGEST {
            return false;
        }
        self.put_picture(src, Image { pixels, width, height, natural, opaque: true }, None, true, page);
        true
    }

    fn put_picture(&mut self, src: &str, image: Image, vector: Option<Vector>, opaque: bool, page: &[String]) {
        let natural =
            if image.natural.0 == 0 || image.natural.1 == 0 { (image.width, image.height) } else { image.natural };
        let (width, height) = (image.width, image.height);
        let picture =
            Picture { src: src.into(), pixels: image.pixels, width, height, natural, vector, opaque, scaled: Vec::new(), used: self.tick, drawn: self.tick.wrapping_sub(1) };
        let at = match self.pictures.iter().position(|picture| picture.src == src) {
            Some(at) => {
                let old = core::mem::replace(&mut self.pictures[at], picture);
                self.scaled -= old.scaled.iter().map(|scaled| scaled.pixels.len() * 4).sum::<usize>();
                at
            }
            None => {
                self.pictures.push(picture);
                self.pictures.len() - 1
            }
        };
        for (slot, _) in self.slots.iter_mut().zip(page).filter(|(_, name)| *name == src) {
            *slot = at as u32 + 1;
        }
    }

    /// ページの image 番目の画像を描くと、置いた所がすべて塗りつぶされるか
    pub fn solid(&self, image: u32) -> bool {
        let picture = self.slots.get(image as usize).and_then(|slot| self.pictures.get(slot.checked_sub(1)? as usize));
        picture.is_some_and(|picture| picture.opaque && !picture.pixels.is_empty())
    }

    /// ページを差し替えたときに、画像の番号を引き直す
    pub fn bind(&mut self, page: &[String]) {
        self.slots.clear();
        let places: BTreeMap<&str, u32> = self.pictures.iter().zip(1..).map(|(picture, at)| (picture.src.as_str(), at)).collect();
        let slot = |name: &String| places.get(name.as_str()).copied().unwrap_or(0);
        self.slots.extend(page.iter().map(slot));
    }

    /// ページの image 番目の画像が渡されているか
    pub fn has(&self, image: usize) -> bool {
        self.slots.get(image).is_some_and(|&slot| slot != 0)
    }

    /// 元の (幅, 高さ)
    pub fn size(&self, src: &str) -> Option<(u32, u32)> {
        self.pictures.iter().find(|picture| picture.src == src).map(|picture| picture.natural)
    }

    /// ベクタ画像の手がかり
    pub fn intrinsic(&self, src: &str) -> Option<layout::Intrinsic> {
        self.pictures.iter().find(|picture| picture.src == src).and_then(|picture| picture.vector).map(|v| v.intrinsic)
    }

    /// ベクタ画像があるか
    pub fn has_vectors(&self) -> bool {
        self.pictures.iter().any(|picture| picture.vector.is_some())
    }

    /// ベクタ画像の、描いたときの様子
    pub fn vector(&self, src: &str) -> Option<Vector> {
        self.pictures.iter().find(|picture| picture.src == src).and_then(|picture| picture.vector)
    }

    pub fn remove(&mut self, src: &str, page: &[String]) {
        let Some(at) = self.index(src) else { return };
        let old = self.pictures.remove(at);
        self.scaled -= old.scaled.iter().map(|scaled| scaled.pixels.len() * 4).sum::<usize>();
        self.bind(page);
    }

    /// page にない画像のうち、drop に当たるものを捨てて、その場所を返す
    pub fn retire(&mut self, page: &[String], drop: impl Fn(&str) -> bool) -> Vec<String> {
        if !self.pictures.iter().any(|picture| drop(&picture.src)) {
            return Vec::new();
        }
        let shown: BTreeSet<&str> = page.iter().map(String::as_str).collect();
        let mut gone = Vec::new();
        let scaled = &mut self.scaled;
        self.pictures.retain(|picture| {
            let keep = shown.contains(picture.src.as_str()) || !drop(&picture.src);
            if !keep {
                *scaled -= picture.scaled.iter().map(|scaled| scaled.pixels.len() * 4).sum::<usize>();
                gone.push(picture.src.clone());
            }
            keep
        });
        if !gone.is_empty() {
            self.bind(page);
        }
        gone
    }

    pub fn forget(&mut self) {
        self.pictures = Vec::new();
        self.redo.clear();
        self.slots.fill(0);
        self.scaled = 0;
    }

    /// 使っているメモリ（byte）の (渡された画像, 伸び縮みさせて覚えている絵)
    pub fn memory(&self) -> (usize, usize) {
        (self.pictures.iter().map(|picture| picture.pixels.capacity() * 4 + picture.src.capacity()).sum(), self.scaled)
    }

    /// 画素の合計が limit（byte）を超える間、keep 以外（と、直前の draw で描いたもの以外）を前に使ったものから捨てる。
    /// 大きさは覚えているので、レイアウトは変わらない。描こうとしたら redo に入る
    pub fn trim(&mut self, limit: usize, keep: &[usize]) {
        let mut total: usize = self.pictures.iter().map(|picture| picture.pixels.len() * 4).sum();
        while total > limit {
            let victim = (self.pictures.iter().enumerate())
                .filter(|(at, picture)| !picture.pixels.is_empty() && !picture.src.starts_with('\0') && picture.drawn != self.tick && !keep.contains(at))
                .min_by_key(|(_, picture)| picture.used)
                .map(|(at, _)| at);
            let Some(at) = victim else { break };
            total -= self.pictures[at].pixels.len() * 4;
            self.pictures[at].pixels = Vec::new();
        }
    }

    /// 画像 src の pictures の番号
    pub fn index(&self, src: &str) -> Option<usize> {
        self.pictures.iter().position(|picture| picture.src == src)
    }

    /// 画素を捨てたまま描こうとした画像を、取り出す
    pub fn take_redo(&mut self) -> Vec<String> {
        core::mem::take(&mut self.redo)
    }

    /// 取り出していない読み直しの数
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// 伸び縮みさせた絵を覚えておく量の上限（byte）。LIMIT より大きくはしない
    pub fn set_limit(&mut self, bytes: usize) {
        self.limit = Some(bytes);
    }

    /// draw のたびに呼ぶ
    pub fn next_draw(&mut self) {
        self.tick = self.tick.wrapping_add(1);
    }

    // bytes を覚える余地を、前に使ったものから捨てて作る。今回の draw で使ったものは捨てない
    fn make_room(&mut self, bytes: usize) -> bool {
        let limit = self.limit.map_or(LIMIT, |limit| limit.min(LIMIT));
        if bytes > limit / 2 {
            return false;
        }
        while self.scaled + bytes > limit {
            let unused = |picture: &Picture| {
                picture.scaled.iter().filter(|scaled| scaled.used != self.tick).map(|s| s.used).min()
            };
            let oldest =
                self.pictures.iter().enumerate().filter_map(|(at, picture)| Some((unused(picture)?, at))).min();
            let Some((used, at)) = oldest else { return false };
            let scaled = &mut self.pictures[at].scaled;
            let Some(which) = scaled.iter().position(|scaled| scaled.used == used) else { return false };
            self.scaled -= scaled.swap_remove(which).pixels.len() * 4;
        }
        true
    }

    // at 番目の絵を width × height にしたものを覚える。その番号を返す（覚えられなければ None）
    fn scale(&mut self, at: usize, width: u32, height: u32, nearest: bool) -> Option<usize> {
        let known = |picture: &Picture| {
            picture.scaled.iter().position(|scaled| (scaled.width, scaled.height, scaled.nearest) == (width, height, nearest))
        };
        if let Some(which) = known(&self.pictures[at]) {
            return Some(which);
        }
        let count = (width as usize).checked_mul(height as usize)?;
        if !self.make_room(count.checked_mul(4)?) {
            return None;
        }
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, 0);
        let (picture, scaler) = (&mut self.pictures[at], &mut self.scaler);
        scaler.set((picture.width, picture.height), (width, height), 0..width, 0..height, nearest);
        for (y, line) in pixels.chunks_exact_mut(width as usize).enumerate() {
            scaler.row(&picture.pixels, picture.width as usize, y, line);
        }
        self.scaled += count * 4;
        picture.scaled.push(Scaled { width, height, nearest, pixels, used: self.tick });
        Some(picture.scaled.len() - 1)
    }

    /// ページの image 番目の画像を、rect（ページの座標）の大きさにして描く。offset は画面の座標にするために足す量、
    /// clip は描いてよい範囲（画面の座標）。mask があれば、画像の不透明な所をその色（0xAARRGGBB）で塗る。
    /// nearest なら拡大で補間しない
    pub fn draw(
        &mut self,
        pixels: &mut [u32],
        stride: usize,
        image: u32,
        rect: Rect,
        offset: (i64, i64),
        clip: Bounds,
        mask: Option<u32>,
        nearest: bool,
    ) {
        let visible = Bounds::of(rect).moved(offset.0, offset.1, clip);
        let Some(at) = self.slots.get(image as usize).and_then(|slot| slot.checked_sub(1)) else { return };
        if visible.is_empty() || at as usize >= self.pictures.len() {
            return;
        }
        let at = at as usize;
        if let Some(color) = mask
            && self.pictures[at].opaque
        {
            // 全面が不透明な型
            return raster::paint(pixels, stride, visible, color);
        }
        let (width, height) = (rect.w as u32, rect.h as u32);
        // 見えている所の、絵の中での位置
        let left = (visible.x0 as i64 - rect.x as i64 - offset.0) as usize;
        let top = (visible.y0 as i64 - rect.y as i64 - offset.1) as usize;
        let columns = (visible.x1 - visible.x0) as usize;
        let targets = raster::rows(pixels, stride, visible);

        self.pictures[at].used = self.tick;
        self.pictures[at].drawn = self.tick;
        let same = (self.pictures[at].width, self.pictures[at].height) == (width, height);
        let evicted = self.pictures[at].pixels.is_empty();
        let which = if same {
            None
        } else if evicted {
            // 画素を捨てていても、同じ大きさに伸び縮みさせた絵が残っていれば、それを使う
            self.pictures[at].scaled.iter().position(|scaled| (scaled.width, scaled.height, scaled.nearest) == (width, height, nearest))
        } else {
            self.scale(at, width, height, nearest)
        };
        if evicted && which.is_none() {
            let src = &self.pictures[at].src;
            if !self.redo.contains(src) {
                self.redo.push(src.clone());
            }
            return;
        }
        let (picture, scaler, line) = (&mut self.pictures[at], &mut self.scaler, &mut self.line);
        let ready = match which {
            Some(which) => {
                picture.scaled[which].used = self.tick;
                Some(&picture.scaled[which].pixels)
            }
            None => same.then_some(&picture.pixels),
        };
        if let Some(ready) = ready {
            // 大きさが合っている絵は、行ごとに写す
            let lines = ready.chunks_exact(width as usize).skip(top);
            for (target, line) in targets.zip(lines) {
                put(target, line.get(left..left + columns).unwrap_or(&[]), picture.opaque, mask);
            }
            return;
        }
        // 覚えておけない大きさなら、見えている所だけを毎回作る
        let (left, top, rows) = (left as u32, top as u32, (visible.y1 - visible.y0) as u32);
        scaler.set((picture.width, picture.height), (width, height), left..left + columns as u32, top..top + rows, nearest);
        line.clear();
        line.resize(columns, 0);
        for (y, target) in targets.enumerate() {
            scaler.row(&picture.pixels, picture.width as usize, y, line);
            put(target, line, picture.opaque, mask);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32) -> Image {
        let pixel = |i: u32| i.wrapping_mul(2654435761) | (i % 7 * 40) << 24;
        Image { pixels: (0..width * height).map(pixel).collect(), width, height, natural: (0, 0), opaque: false }
    }

    // 見えている所だけを作ったものが、全体を作って覚えたものと同じ画素になる
    #[test]
    fn part_matches_whole() {
        for (width, height) in [(37, 23), (10, 90), (64, 48), (200, 5), (1, 1), (63, 47), (32, 24), (128, 96)] {
            let mut images = Images::default();
            assert!(images.add_vector("a", picture(64, 48), None, &[]));
            let which = images.scale(0, width, height, false).unwrap();
            let whole = images.pictures[0].scaled[which].pixels.clone();
            let (source, scaler) = (&images.pictures[0], &mut images.scaler);
            for (left, top, columns, rows) in
                [(0, 0, width, height), (width / 2, height / 3, width - width / 2, 1), (width - 1, height - 1, 1, 1)]
            {
                scaler.set((64, 48), (width, height), left..left + columns, top..top + rows, false);
                let mut line = vec![0; columns as usize];
                for y in 0..rows {
                    scaler.row(&source.pixels, 64, y as usize, &mut line);
                    let from = ((top + y) * width + left) as usize;
                    assert_eq!(line, whole[from..from + columns as usize], "{width}x{height} at ({left}, {})", top + y);
                }
            }
        }
    }

    // 画素を捨てても大きさは覚えていて、描こうとすると redo に入る。keep と直前に描いたものは捨てない
    #[test]
    fn trims_least_recently_used() {
        let mut images = Images::default();
        let page: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        for name in ["a", "b", "c"] {
            assert!(images.add_vector(name, picture(64, 48), None, &page));
        }
        images.bind(&page);
        let one = 64 * 48 * 4;
        images.trim(one * 2, &[2]);
        assert_eq!(images.memory().0 / one, 2); // 一番古い a だけ捨てる
        assert!(images.has(0) && images.size("a") == Some((64, 48)));
        let mut pixels = vec![0u32; 64 * 48];
        let rect = Rect { x: 0, y: 0, w: 64, h: 48 };
        let clip = Bounds { x0: 0, y0: 0, x1: 64, y1: 48 };
        images.next_draw();
        images.draw(&mut pixels, 64, 0, rect, (0, 0), clip, None, false);
        assert_eq!(images.take_redo(), ["a"]);
        images.draw(&mut pixels, 64, 1, rect, (0, 0), clip, None, false);
        images.trim(0, &[]); // 直前に描いた b 以外は全部
        assert_eq!(images.memory().0 / one, 1);
    }

    // 重みの合計は、いつも ONE
    #[test]
    fn weights_add_up() {
        let mut axis = Axis::default();
        for (source, size) in
            [(1, 1), (1, 9), (9, 1), (7, 3), (3, 7), (1000, 999), (999, 1000), (1 << 24, 5), (5, 1 << 20)]
        {
            let to = size.min(2000);
            for nearest in [false, true] {
                axis.set(source, size, 0, to, nearest);
                for i in 0..to as usize {
                    let (first, weights) = axis.taps(i);
                    assert_eq!(weights.iter().map(|&weight| weight as u64).sum::<u64>(), ONE, "{source} -> {size} at {i}");
                    assert!(first + weights.len() <= source as usize);
                }
            }
        }
    }

    // 補間しない拡大は、元の画素の色だけを、同じ数ずつ並べる
    #[test]
    fn nearest_repeats_pixels() {
        let mut images = Images::default();
        let colors = [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFF00_0000];
        let page = [String::from("a")];
        assert!(images.add_vector("a", Image { pixels: colors.to_vec(), width: 2, height: 2, natural: (2, 2), opaque: true }, None, &page));
        images.bind(&page);
        let mut pixels = [0u32; 6 * 6];
        let rect = Rect { x: 0, y: 0, w: 6, h: 6 };
        images.draw(&mut pixels, 6, 0, rect, (0, 0), Bounds { x0: 0, y0: 0, x1: 6, y1: 6 }, None, true);
        for y in 0..6 {
            for x in 0..6 {
                assert_eq!(pixels[y * 6 + x] & 0xFF_FFFF, colors[y / 3 * 2 + x / 3] & 0xFF_FFFF, "{x},{y}");
            }
        }
    }

    // 覚える量が上限を超えたら、前に使ったものから捨てる
    #[test]
    fn forgets_the_oldest_scaled_pictures() {
        let mut images = Images::default();
        assert!(images.add_vector("a", picture(64, 48), None, &[]));
        let side = 1500; // 1枚 9MB
        for i in 0..8 {
            images.next_draw();
            assert!(images.scale(0, side + i, side, false).is_some());
            assert!(images.memory().1 <= LIMIT);
        }
        assert_eq!(images.pictures[0].scaled.len(), LIMIT / (side as usize * side as usize * 4));
        assert!(images.pictures[0].scaled.iter().all(|scaled| scaled.width >= side + 3));
        // 今回の draw で使ったものは捨てない。大きすぎるものは覚えない
        let made = (100..120).take_while(|i| images.scale(0, side + i, side, false).is_some()).count();
        assert_eq!(made + 1, images.pictures[0].scaled.len()); // 残りの1枚は、この draw で先に作ったもの
        assert!(images.pictures[0].scaled.iter().all(|scaled| scaled.width >= side + 7));
        assert!(images.scale(0, 4000, 4000, false).is_none());
        images.forget();
        assert_eq!(images.memory(), (0, 0));
    }
}

#[cfg(test)]
mod unfiltered_tests {
    use super::*;

    #[test]
    fn nearest_scaled_clip_preserves_premultiplied_pixels() {
        let src = [0xFFA0_5020, 0x8040_3010, 0x0000_0000, 0xFF10_2060, 0x4060_1020, 0xFF20_2010];
        let mut scaler = Scaler::default();
        // 3×2 → 6×4. 左上を切った範囲でも、画素中心からの読み方は同じ。
        scaler.set((3, 2), (6, 4), 1..5, 1..4, true);
        let mut row = [0; 4];
        scaler.row(&src, 3, 0, &mut row);
        assert_eq!(row, [src[0], src[1], src[1], src[2]]);
        for y in [1, 2] {
            scaler.row(&src, 3, y, &mut row);
            assert_eq!(row, [src[3], src[4], src[4], src[5]]);
        }

        // 続けて補間する場合、前の指定を使い回さない。
        scaler.set((3, 2), (6, 4), 1..2, 0..1, false);
        scaler.row(&src, 3, 0, &mut row[..1]);
        assert_eq!(row[0], 0xDF88_481C);
    }
}
