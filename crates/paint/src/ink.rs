// 下線と上線が避ける、字の墨（text-decoration-skip-ink）
use alloc::vec;
use alloc::vec::Vec;

use font::UNIT;
use layout::{FontSpec, Item, Rect};

use crate::raster::Bounds;
use crate::vertical::reach;
use crate::{Faces, draw_line};

const DILATE: i32 = 13; // 字との間の上限
const FAINT: u32 = 0x30; // これより薄い画素は、墨に数えない

// 字を調べる広さの上限（画素）。超えたら、字を避けない
const MAX_CANVAS: usize = 1 << 23;

// 線を途切れさせない字（漢字、かな、ハングル、全角の記号）
fn plain(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}' | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// 線 rect のうち、字に掛からない所。items は線の後ろの項目、view は描く範囲（どちらもページの座標）
pub fn pieces<'a>(faces: &mut Faces, text: &str, items: impl Iterator<Item = &'a Item>, rect: Rect, all: bool, view: Bounds) -> Vec<Rect> {
    let mut items = items.skip_while(|i| matches!(i, Item::Underline { .. } | Item::TextShadow { .. }));
    let Some(&Item::Text { x, y, font: spec, start, len, .. }) = items.next() else { return vec![rect] };
    let Some(text) = text.get(start as usize..(start + len) as usize) else { return vec![rect] };
    let upright = spec.turn != 0;
    let pad = (if upright { rect.w } else { rect.h }).clamp(1, DILATE);
    // 見えない所の字は調べない
    let grown = if upright { Bounds { y0: view.y0.saturating_sub(pad), y1: view.y1.saturating_add(pad), ..Bounds::ALL } } else { Bounds { x0: view.x0.saturating_sub(pad), x1: view.x1.saturating_add(pad), ..Bounds::ALL } };
    let area = Bounds::of(rect).and(grown);
    if area.is_empty() {
        return Vec::new();
    }
    // 太い線でも、字の届かない所は調べない
    let near = reach(spec, (x as i64, y as i64), 0);
    let area = area.and(if upright { Bounds { x0: near.x0, x1: near.x1, ..Bounds::ALL } } else { Bounds { y0: near.y0, y1: near.y1, ..Bounds::ALL } });
    if area.is_empty() {
        return vec![rect];
    }
    let size = ((area.x1 - area.x0) as usize, (area.y1 - area.y0) as usize);
    if size.0.saturating_mul(size.1) > MAX_CANVAS {
        return vec![rect];
    }
    let mut canvas = vec![0u32; size.0 * size.1];
    let from = (x as i64 - area.x0 as i64, y as i64 - area.y0 as i64);
    draw(faces, &mut canvas, size, from, spec, text, all);
    let (long, start) = if upright { (size.1, area.y0) } else { (size.0, area.x0) };
    let mut free = vec![true; long];
    for (i, p) in canvas.iter().enumerate() {
        if p & 0xFF >= FAINT {
            let at = if upright { i / size.0 } else { i % size.0 };
            free[at.saturating_sub(pad as usize)..(at + pad as usize + 1).min(long)].fill(false);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    for run in free.chunk_by(|a, b| a == b) {
        if run[0] {
            let (a, n) = (start + at, run.len() as i32);
            out.push(if upright { Rect { y: a, h: n, ..rect } } else { Rect { x: a, w: n, ..rect } });
        }
        at += run.len() as i32;
    }
    out
}

// 避ける字だけを描く
fn draw(faces: &mut Faces, canvas: &mut [u32], size: (usize, usize), (x, y): (i64, i64), spec: FontSpec, text: &str, all: bool) {
    let whole = Bounds { x0: 0, y0: 0, x1: size.0 as i32, y1: size.1 as i32 };
    if all || !text.contains(plain) {
        draw_line(faces, canvas, size, whole, (x, y), spec, 0xFF_FFFF, text);
        return;
    }
    let Some(font) = faces.get(spec) else { return };
    let (mut rest, mut pen) = (text, 0i64);
    while let Some(first) = rest.chars().next() {
        let kind = plain(first);
        let end = rest.find(|c| plain(c) != kind).unwrap_or(rest.len());
        let (run, next) = rest.split_at(end);
        rest = next;
        if !kind {
            let at = (pen + UNIT as i64 / 2).div_euclid(UNIT as i64);
            let at = match spec.turn {
                0 => (x + at, y),
                3 => (x, y - at),
                _ => (x, y + at),
            };
            draw_line(faces, canvas, size, whole, at, spec, 0xFF_FFFF, run);
        }
        pen += faces.length(font, spec, run) as i64;
    }
}
