// box-shadow: 影の形の coverage を作り、箱ブラー 3 回でガウスぼかしに近づけて、色を重ねる
use alloc::vec;
use alloc::vec::Vec;

use layout::{BoxShadow, RADIUS_UNIT};

use crate::raster::{self, Bounds};
use crate::round::{self, Round};

/// 作業場の画素数の上限。これを超える影は描かない
const MAX_AREA: i64 = 8 << 20;

/// 使い回す作業場
#[derive(Default)]
pub struct Scratch {
    a: Vec<u8>,
    b: Vec<u8>,
    sums: Vec<u32>,
}

impl Scratch {
    /// 大きくなりすぎた分を手放す
    pub fn trim(&mut self) {
        if self.a.capacity() > 1 << 20 {
            *self = Scratch::default();
        }
    }
}

// 広がり spread（1/16 px）で外へ広げた影の角の半径。広がりより半径が小さいときは、
// 広がりに 1 + (半径 / 広がり - 1)^3 を掛けて使う（CSS Backgrounds 3 の 7.2。半径 0 の角は丸めない）
fn grown(r: i32, spread: i32) -> i32 {
    if r <= 0 {
        return 0;
    }
    if spread > 0 && r < spread {
        let d = 1024 - (r as i64 * 1024 / spread as i64);
        return r + (spread as i64 - spread as i64 * d * d * d / (1 << 30)) as i32;
    }
    (r + spread).max(0)
}

fn px(v: i32) -> i32 {
    (v + RADIUS_UNIT / 2).div_euclid(RADIUS_UNIT)
}

// 箱ブラーの窓（左, 右）。ガウスの標準偏差 sigma = blur / 2 に合わせた 3 回分（SVG の feGaussianBlur と同じ決め方）
pub fn windows(blur: u32) -> Vec<(i32, i32)> {
    let d = ((blur as i64 * 47 + 400) / 800) as i32;
    match d {
        0 | 1 => Vec::new(),
        d if d % 2 == 1 => vec![((d - 1) / 2, (d - 1) / 2); 3],
        d => vec![(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)],
    }
}

// 横に平均する。窓は [x - l, x + r]（外は 0）。
// skip は、同じ行の計算を省く。別のサイトの画像や iframe を含む画素では、かかる時間から中身を推測できるので、省かない
pub fn blur_h(src: &[u8], dst: &mut [u8], w: usize, l: i32, r: i32, skip: bool) {
    let d = (l + r + 1) as u32;
    let inv = (65536 + d / 2) / d;
    // 箱の中央などで同じ行が続く間は、横のぼかしの結果も同じ。
    let mut prev: Option<(&[u8], &[u8])> = None;
    for (s, t) in src.chunks_exact(w).zip(dst.chunks_exact_mut(w)) {
        if skip && let Some((row, blurred)) = prev && row == s {
            t.copy_from_slice(blurred);
            continue;
        }
        let mut sum: u32 = s.iter().take(r as usize + 1).map(|&v| v as u32).sum();
        for x in 0..w {
            t[x] = ((sum * inv + 0x8000) >> 16).min(255) as u8;
            let add = x + r as usize + 1;
            if add < w {
                sum += s[add] as u32;
            }
            if x as i32 - l >= 0 {
                sum -= s[x - l as usize] as u32;
            }
        }
        prev = Some((s, t));
    }
}

// 縦に平均する（列ごとの和を持ちながら行を進める）。skip は blur_h と同じ
#[allow(clippy::too_many_arguments)]
pub fn blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, l: i32, r: i32, sums: &mut Vec<u32>, skip: bool) {
    let d = (l + r + 1) as u32;
    let inv = (65536 + d / 2) / d;
    sums.clear();
    sums.resize(w, 0);
    for y in 0..(r as usize + 1).min(h) {
        for (s, v) in sums.iter_mut().zip(&src[y * w..(y + 1) * w]) {
            *s += *v as u32;
        }
    }
    // 窓に入る行と出る行が同じなら和は変わらず、結果も前の行と同じ
    let mut same = false;
    for y in 0..h {
        if same {
            dst.copy_within((y - 1) * w..y * w, y * w);
        } else {
            for (t, s) in dst[y * w..(y + 1) * w].iter_mut().zip(sums.iter()) {
                *t = ((*s * inv + 0x8000) >> 16).min(255) as u8;
            }
        }
        let add = Some(y + r as usize + 1).filter(|&i| i < h).map(|i| &src[i * w..(i + 1) * w]);
        let old = y.checked_sub(l as usize).map(|i| &src[i * w..(i + 1) * w]);
        same = skip && add == old;
        if same {
            continue;
        }
        for (s, v) in sums.iter_mut().zip(add.unwrap_or_default()) {
            *s += *v as u32;
        }
        for (s, v) in sums.iter_mut().zip(old.unwrap_or_default()) {
            *s -= *v as u32;
        }
    }
}

// round の coverage を buf（area の大きさ）に書く
fn cover(buf: &mut [u8], area: Bounds, round: &Round) {
    let w = (area.x1 - area.x0) as usize;
    let b = round.b.and(area);
    if b.is_empty() {
        return;
    }
    for y in b.y0..b.y1 {
        let row = &mut buf[(y - area.y0) as usize * w..][..w];
        round::row_cover(round, y, b.x0, b.x1, |x, c| row[(x - area.x0) as usize] = c.min(255) as u8);
    }
}

// a を縦横にぼかす。結果は a か b のどちらか
fn blurred<'s>(a: &'s mut Vec<u8>, b: &'s mut Vec<u8>, sums: &mut Vec<u32>, wins: &[(i32, i32)], w: usize, h: usize) -> &'s [u8] {
    let mut from_a = true;
    for &(l, r) in wins {
        b.resize(w * h, 0);
        if from_a { blur_h(a, b, w, l, r, true) } else { blur_h(b, a, w, l, r, true) }
        from_a = !from_a;
    }
    for &(l, r) in wins {
        b.resize(w * h, 0);
        if from_a { blur_v(a, b, w, h, l, r, sums, true) } else { blur_v(b, a, w, h, l, r, sums, true) }
        from_a = !from_a;
    }
    if from_a { a } else { b }
}

/// 字の影。draw が area の大きさの黒い地に白で描いた字を、ぼかして color で重ねる
#[allow(clippy::too_many_arguments)]
pub fn glyphs(pixels: &mut [u32], width: usize, scratch: &mut Scratch, area: Bounds, visible: Bounds, color: u32, blur: u32, draw: impl FnOnce(&mut [u32], usize, usize)) {
    let (w, h) = ((area.x1 - area.x0) as usize, (area.y1 - area.y0) as usize);
    if (w as i64) * (h as i64) > MAX_AREA {
        return;
    }
    let mut canvas = vec![0u32; w * h];
    draw(&mut canvas, w, h);
    let Scratch { a, b, sums } = scratch;
    a.clear();
    a.extend(canvas.iter().map(|&p| p as u8));
    let mask = blurred(a, b, sums, &windows(blur), w, h);
    for y in visible.y0..visible.y1 {
        let line = &mask[(y - area.y0) as usize * w + (visible.x0 - area.x0) as usize..];
        let at = y as usize * width;
        let Some(out) = pixels.get_mut(at + visible.x0 as usize..at + visible.x1 as usize) else { continue };
        for (p, &c) in out.iter_mut().zip(line) {
            if c != 0 {
                *p = raster::blend(*p, color, c as i32 + (c as i32 >> 7));
            }
        }
    }
}

// ぼかした結果が同じ値になる中央の列（行）は、1 つだけ計算して使い回す
#[derive(Clone, Copy)]
struct Fold {
    at: i32,
    cut: i32,
}

impl Fold {
    // 形の辺 edges から角 corners（画素）を除いた所で、area の中のぼかしの窓（片側 reach まで）が収まる範囲を 1 つにする
    fn new(edges: (i32, i32), corners: (i32, i32), area: (i32, i32), reach: i32) -> Fold {
        let at = (edges.0 + corners.0).max(area.0) + reach;
        let end = (edges.1 - corners.1).min(area.1) - reach;
        Fold { at, cut: (end - at - 1).max(0) }
    }

    // 元の位置に対応する、省いた後の位置
    fn map(self, v: i32) -> i32 {
        if v > self.at { (v - self.cut).max(self.at) } else { v }
    }
}

/// 影を描く。rect は影を作る箱の画面での範囲、clip は描いてよい範囲
pub fn paint(pixels: &mut [u32], width: usize, scratch: &mut Scratch, clip: Bounds, rect: Bounds, sh: &BoxShadow) {
    draw(pixels, width, scratch, clip, rect, sh, true);
}

fn draw(pixels: &mut [u32], width: usize, scratch: &mut Scratch, clip: Bounds, rect: Bounds, sh: &BoxShadow, fold: bool) {
    let color = sh.color;
    if color >> 24 == 0 || rect.is_empty() {
        return;
    }
    let clip = clip.and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: i32::MAX });
    let radii: [i32; 8] = sh.radii.map(|r| r as i32);
    let m = (sh.blur as i32 * 3 / 2 + RADIUS_UNIT - 1) / RADIUS_UNIT + 1;
    let spread = sh.spread;
    // 影の形
    let (mut shape, visible) = if sh.inset {
        // 内側の影: 穴（ずらして縮めた箱）の外が影。見える範囲は箱の中
        let hole = Bounds { x0: rect.x0 + px(sh.dx) + px(spread), y0: rect.y0 + px(sh.dy) + px(spread), x1: rect.x1 + px(sh.dx) - px(spread), y1: rect.y1 + px(sh.dy) - px(spread) };
        let radii = radii.map(|r| if r > 0 { (r - spread).max(0) } else { 0 });
        (Round::new(hole, radii), rect.and(clip))
    } else {
        let at = Bounds { x0: rect.x0 + px(sh.dx) - px(spread), y0: rect.y0 + px(sh.dy) - px(spread), x1: rect.x1 + px(sh.dx) + px(spread), y1: rect.y1 + px(sh.dy) + px(spread) };
        let radii = radii.map(|r| grown(r, spread));
        (Round::new(at, radii), at.grown(m).and(clip))
    };
    if visible.is_empty() {
        return;
    }
    let wins = windows(sh.blur);
    let margin = if wins.is_empty() { 0 } else { m };
    let mut area = visible.grown(margin);
    if !sh.inset {
        area = area.and(shape.b.grown(margin));
        area = area.around(visible);
    }
    let (mut fx, mut fy) = (Fold { at: 0, cut: 0 }, Fold { at: 0, cut: 0 });
    if fold {
        let reach = wins.iter().map(|w| w.0).sum::<i32>().max(wins.iter().map(|w| w.1).sum());
        let corner = |a: [i32; 2], b: [i32; 2], axis: usize| (a[axis].max(b[axis]) + RADIUS_UNIT - 1) / RADIUS_UNIT;
        let ([tl, tr, br, bl], b) = (shape.r, shape.b);
        fx = Fold::new((b.x0, b.x1), (corner(tl, bl, 0), corner(tr, br, 0)), (area.x0, area.x1), reach);
        fy = Fold::new((b.y0, b.y1), (corner(tl, tr, 1), corner(bl, br, 1)), (area.y0, area.y1), reach);
        (shape.b.x1, area.x1) = (b.x1 - fx.cut, area.x1 - fx.cut);
        (shape.b.y1, area.y1) = (b.y1 - fy.cut, area.y1 - fy.cut);
    }
    let (w, h) = ((area.x1 - area.x0) as usize, (area.y1 - area.y0) as usize);
    if (w as i64) * (h as i64) > MAX_AREA {
        return;
    }
    let Scratch { a, b, sums } = scratch;
    a.clear();
    a.resize(w * h, 0);
    cover(a, area, &shape);
    let mask = blurred(a, b, sums, &wins, w, h);
    // 箱の形。外側の影は箱の中に描かず、内側の影は箱の中だけに描く
    let boxr = Round::new(rect, radii);
    for y in visible.y0..visible.y1 {
        let line = &mask[(fy.map(y) - area.y0) as usize * w..][..w];
        let row_at = y as usize * width;
        let Some(out) = pixels.get_mut(row_at + visible.x0 as usize..row_at + visible.x1 as usize) else { continue };
        let inside = round::row_span(&boxr, y);
        let draw = |out: &mut [u32], start: i32| {
            for (i, p) in out.iter_mut().enumerate() {
                let x = start + i as i32;
                let mut c = line[(fx.map(x) - area.x0) as usize] as i32;
                if sh.inset {
                    c = 255 - c;
                }
                if c == 0 {
                    continue;
                }
                let bc = inside.cover(x);
                let keep = if sh.inset { bc } else { 256 - bc };
                if keep == 0 {
                    continue;
                }
                let c = (c + (c >> 7)) * keep >> 8;
                *p = raster::blend(*p, color, c);
            }
        };
        if sh.inset {
            draw(out, visible.x0);
        } else {
            // 外側の影は箱が完全に覆う区間では keep が必ず 0。丸い縁は両端に残す。
            let (a, b) = inside.solid();
            let left = a.clamp(visible.x0, visible.x1);
            let right = b.clamp(visible.x0, visible.x1);
            draw(&mut out[..(left - visible.x0) as usize], visible.x0);
            draw(&mut out[(right - visible.x0) as usize..], right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_blur_repeated_rows_and_different_centers() {
        let a = [0, 0, 0, 255, 0, 0, 0];
        let b = [0, 0, 255, 0, 0, 0, 0];
        let src = [a, a, b, b, a].concat();
        let mut dst = vec![0; src.len()];
        blur_h(&src, &mut dst, a.len(), 1, 1, true);
        let x = [0, 0, 85, 85, 85, 0, 0];
        let y = [0, 85, 85, 85, 0, 0, 0];
        assert_eq!(dst, [x, x, y, y, x].concat());
    }

    // 同じ行が続く所を省いても、行ごとに足し直した結果と同じ
    #[test]
    fn vertical_blur_repeated_rows() {
        let (w, h) = (3, 24);
        let src: Vec<u8> = (0..h).flat_map(|y| if (6..18).contains(&y) { [255, 128, 7] } else if y == 21 { [9, 0, 200] } else { [0; 3] }).collect();
        for (l, r) in [(1, 1), (2, 1), (4, 4), (20, 20)] {
            let (mut dst, mut all) = (vec![0; src.len()], vec![0; src.len()]);
            blur_v(&src, &mut dst, w, h, l, r, &mut Vec::new(), true);
            blur_v(&src, &mut all, w, h, l, r, &mut Vec::new(), false);
            assert_eq!(dst, all);
            let d = (l + r + 1) as u32;
            for y in 0..h as i32 {
                for x in 0..w {
                    let sum: u32 = ((y - l).max(0)..(y + r + 1).min(h as i32)).map(|i| src[i as usize * w + x] as u32).sum();
                    let want = ((sum * ((65536 + d / 2) / d) + 0x8000) >> 16).min(255) as u8;
                    assert_eq!(dst[y as usize * w + x], want, "{l} {r} {x} {y}");
                }
            }
        }
    }

    const BLACK: u32 = 0xFF00_0000;

    fn run(sh: BoxShadow, rect: Bounds, size: usize) -> Vec<u32> {
        let mut px = vec![0x00FF_FFFFu32; size * size];
        let all = Bounds { x0: 0, y0: 0, x1: size as i32, y1: size as i32 };
        paint(&mut px, size, &mut Scratch::default(), all, rect, &sh);
        px
    }

    // 暗さの合計（白を 0 として 0〜1）
    fn ink(px: &[u32]) -> f64 {
        px.iter().map(|&p| 1.0 - (p & 0xFF) as f64 / 255.0).sum()
    }

    // ぼかしは総量を変えず、箱の中には外側の影を描かない
    #[test]
    fn outer_blur_keeps_the_total_and_skips_the_box() {
        let rect = Bounds { x0: 40, y0: 40, x1: 60, y1: 60 };
        let sharp = BoxShadow { color: BLACK, spread: 0, blur: 0, dx: 0, dy: 0, ..BoxShadow::default() };
        let hard = run(BoxShadow { dx: 8 * 16, ..sharp }, rect, 100);
        let soft = run(BoxShadow { dx: 8 * 16, blur: 8 * 16, ..sharp }, rect, 100);
        // 箱の中は白のまま、ずれた分の細い帯だけが影
        assert_eq!(hard[50 * 100 + 50], 0x00FF_FFFF);
        assert_eq!(hard[50 * 100 + 62], 0x0000_0000);
        assert_eq!(soft[50 * 100 + 50], 0x00FF_FFFF);
        let (a, b) = (ink(&hard), ink(&soft));
        // 箱で隠れる分があるので、ぼかしの方が箱に隠れる量だけ少なくなりうる。全体は近い
        assert!((a - b).abs() < a * 0.35, "{a} {b}");
        // ぼかすと影の端がなだらかになる
        let edge: Vec<u32> = (60..80).map(|x| soft[50 * 100 + x] & 0xFF).collect();
        assert!(edge.windows(2).all(|w| w[0] <= w[1]), "{edge:?}");
        assert!(edge[0] < 0x80 && edge[19] > 0xE0, "{edge:?}");
    }

    // 中央の列と行を省いても、全部を計算した結果と同じ
    #[test]
    fn folding_keeps_the_pixels() {
        let size = 160;
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) % n) as i32
        };
        for _ in 0..2000 {
            let (x0, y0) = (next(60) - 20, next(60) - 20);
            let rect = Bounds { x0, y0, x1: x0 + 1 + next(150), y1: y0 + 1 + next(150) };
            let radii = [0; 8].map(|_| if next(2) == 0 { 0 } else { next(40 * 16) as u16 });
            let sh = BoxShadow {
                color: 0xC012_3456, dx: next(320) - 160, dy: next(320) - 160, blur: next(30 * 16) as u32, spread: next(200) - 100, inset: next(3) == 0, radii,
                ..BoxShadow::default()
            };
            let (cx, cy) = (next(80), next(80));
            let clip = Bounds { x0: cx, y0: cy, x1: cx + 1 + next(100), y1: cy + 1 + next(100) };
            let paint = |fold| {
                let mut px = vec![0x00FF_FFFFu32; size * size];
                draw(&mut px, size, &mut Scratch::default(), clip.and(Bounds { x0: 0, y0: 0, x1: size as i32, y1: size as i32 }), rect, &sh, fold);
                px
            };
            assert!(paint(true) == paint(false), "{rect:?} {clip:?} {sh:?}");
        }
    }

    // 内側の影は箱の外に出ない
    #[test]
    fn inset_stays_inside() {
        let rect = Bounds { x0: 30, y0: 30, x1: 70, y1: 70 };
        let px = run(BoxShadow { color: BLACK, inset: true, blur: 6 * 16, dx: 4 * 16, dy: 4 * 16, ..BoxShadow::default() }, rect, 100);
        assert_eq!(px[20 * 100 + 20], 0x00FF_FFFF);
        assert_eq!(px[50 * 100 + 75], 0x00FF_FFFF);
        // ずらした反対側（左上）に影が出て、右下には出ない
        assert!(px[50 * 100 + 31] & 0xFF < 0x40);
        assert_eq!(px[50 * 100 + 60], 0x00FF_FFFF);
        assert_eq!(px[50 * 100 + 50], 0x00FF_FFFF);
    }

    // 広がりで影が大きくなり、角丸の箱の角には影が回り込まない
    #[test]
    fn spread_and_radius() {
        let rect = Bounds { x0: 40, y0: 40, x1: 60, y1: 60 };
        let r = [10 * 16; 8];
        let px = run(BoxShadow { color: BLACK, spread: 5 * 16, radii: r.map(|v| v as u16), ..BoxShadow::default() }, rect, 100);
        assert_eq!(px[50 * 100 + 37] & 0xFF, 0);
        assert_eq!(px[50 * 100 + 34], 0x00FF_FFFF);
        // 角の外はまだ白
        assert_eq!(px[36 * 100 + 36], 0x00FF_FFFF);
    }
}
