// 縦の範囲から、そこに掛かる項目を探す索引
use alloc::vec;
use alloc::vec::Vec;

use layout::{DisplayList, Entry, Item};

use crate::raster::Bounds;

// 升の高さは 256px << 段。項目は、2升以内に収まる一番細かい段に入れる
const FINEST: u32 = 8;

pub struct Index {
    keys: Vec<u64>,     // (段, 升, 項目の番号) を詰めて、小さい順に並べたもの
    levels: u32,        // 使っている段（bit）
    clip_of: Vec<u32>,  // 項目ごとの、clips の番号
    clips: Vec<Bounds>, // 入れ子の切り抜きを重ねた範囲（ページの座標）。0 番は切り抜かない
    ends: Vec<(u32, (i32, i32))>, // 組を閉じる PopClip の番号と、始まりの項目の縦の範囲
}

fn key(level: u32, tile: u64, entry: u32) -> u64 {
    (level as u64) << 56 | tile << 32 | entry as u64
}

// 縦の位置を、0 から始まる数にする
fn row(y: i32) -> u64 {
    (y as i64 - i32::MIN as i64) as u64
}

/// 項目が描く縦の範囲。字は、行の範囲から上下にはみ出す分を足す
pub fn range(entry: &Entry) -> (i32, i32) {
    match entry.item {
        // ぼかしやずれで、箱の外まで描く
        Item::BoxShadow { .. } | Item::TextShadow { .. } => (entry.top, entry.bottom),
        Item::Rect { rect, .. }
        | Item::Underline { rect, .. }
        | Item::RRect { rect, .. }
        | Item::RBorder { rect, .. }
        | Item::Repeat { rect, .. }
        | Item::Backdrop { rect, .. }
        | Item::PushRound { rect, .. }
        | Item::PushText { rect, .. }
        | Item::Image { rect, .. }
        | Item::Mask { rect, .. }
        | Item::Gradient { rect, .. } => {
            (rect.y, rect.y.saturating_add(rect.h.max(0)))
        }
        // 変換した絵は、写した後の範囲（layout が top と bottom に入れている）
        Item::PushOpacity { .. } | Item::Masked { .. } => (entry.top, entry.bottom),
        Item::Text { font, .. } if font.turn != 0 => (entry.top.saturating_sub(font.px as i32), entry.bottom.saturating_add(font.px as i32)),
        Item::Text { y, font, .. } => {
            let px = font.px.max(12) as i32;
            (entry.top.min(y.saturating_sub(px * 3 / 2)), entry.bottom.max(y.saturating_add(px * 3 / 4)))
        }
        Item::ImageSize { .. } | Item::MaskLayer { .. } | Item::Field { .. } | Item::PushClip { .. } | Item::PopClip | Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => (0, 0),
    }
}

impl Index {
    pub fn new(list: &DisplayList) -> Index {
        let count = list.entries.len().min(u32::MAX as usize);
        let mut index =
            Index { keys: Vec::with_capacity(count), levels: 0, clip_of: vec![0; count], clips: vec![Bounds::ALL], ends: Vec::new() };
        // 今の切り抜きの外側（clips の番号）と、角丸ならその縦の範囲（PopClip も同じ範囲で探せるように）
        // 変換した絵（transform グループ）の中は、写す前の座標なので索引に入れない。外側の切り抜きも掛けない
        let mut outer: Vec<(u32, Option<(i32, i32)>, bool)> = Vec::new();
        let mut hidden = 0u32;
        let mut clip = 0u32;
        for (at, entry) in list.entries[..count].iter().enumerate() {
            match entry.item {
                Item::PushClip { rect } | Item::PushRound { rect, .. } => {
                    if index.clips.len() < u32::MAX as usize {
                        let round = matches!(entry.item, Item::PushRound { .. }).then(|| range(entry));
                        outer.push((clip, round, false));
                        index.clips.push(Bounds::of(rect).and(index.clips[clip as usize]));
                        let inner = index.clips.len() as u32 - 1;
                        if let Some(range) = round {
                            index.clip_of[at] = clip;
                            if hidden == 0 {
                                index.add(at, range, clip);
                            }
                        }
                        clip = inner;
                    }
                    continue;
                }
                Item::PushOpacity { .. } | Item::PushText { .. } => {
                    // 切り抜かない。PopClip と組にして、同じ範囲で探せるようにする
                    let range = range(entry);
                    let group = matches!(entry.item, Item::PushOpacity { transform, .. } if transform != u32::MAX);
                    outer.push((clip, Some(range), group));
                    index.clip_of[at] = clip;
                    if hidden == 0 {
                        index.add(at, range, clip);
                    }
                    if group {
                        hidden += 1;
                        clip = 0;
                    }
                    continue;
                }
                Item::PopClip => {
                    let (back, round, group) = outer.pop().unwrap_or((clip, None, false));
                    clip = back;
                    hidden -= group as u32;
                    if let Some(round) = round {
                        index.clip_of[at] = clip;
                        index.ends.push((at as u32, round));
                        if hidden == 0 {
                            index.add(at, round, clip);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            // 並べる項目の中身は、Repeat が描く
            if at > 0 && matches!(list.entries[at - 1].item, Item::Repeat { .. }) {
                continue;
            }
            index.clip_of[at] = clip;
            if hidden == 0 {
                index.add(at, range(entry), clip);
            }
        }
        index.keys.sort_unstable();
        index
    }

    // 項目 at を、縦の範囲 (top, bottom)（clip の範囲に切り詰めて）で索引に入れる
    fn add(&mut self, at: usize, (top, bottom): (i32, i32), clip: u32) {
        let clipped = self.clips[clip as usize];
        let (top, bottom) = (top.max(clipped.y0), bottom.min(clipped.y1));
        if top >= bottom {
            return;
        }
        let (first, last) = (row(top), row(bottom - 1));
        let mut shift = FINEST;
        while (last >> shift) - (first >> shift) > 1 {
            shift += 1;
        }
        let level = shift - FINEST;
        self.levels |= 1 << level;
        self.keys.push(key(level, first >> shift, at as u32));
        if last >> shift != first >> shift {
            self.keys.push(key(level, last >> shift, at as u32));
        }
    }

    /// [top, bottom) に掛かるかもしれない項目の番号を、描く順に found に入れる
    pub fn find(&self, top: i64, bottom: i64, found: &mut Vec<u32>) {
        found.clear();
        let (top, bottom) = (top.max(i32::MIN as i64), bottom.min(i32::MAX as i64));
        if top >= bottom {
            return;
        }
        let (first, last) = (row(top as i32), row((bottom - 1) as i32));
        let mut levels = self.levels;
        while levels != 0 {
            let level = levels.trailing_zeros();
            levels &= levels - 1;
            let shift = FINEST + level;
            let (from, to) = (key(level, first >> shift, 0), key(level, last >> shift, u32::MAX));
            let start = self.keys.partition_point(|&key| key < from);
            found.extend(self.keys[start..].iter().take_while(|&&key| key <= to).map(|&key| key as u32));
        }
        // 段や升をまたいで拾ったものを、描く順に戻す
        found.sort_unstable();
        found.dedup();
    }

    /// PopClip が閉じる組の縦の範囲
    pub fn end(&self, entry: u32) -> (i32, i32) {
        self.ends.binary_search_by_key(&entry, |e| e.0).map_or((i32::MIN, i32::MAX), |i| self.ends[i].1)
    }

    /// 項目に掛かる切り抜き（ページの座標）
    pub fn clip(&self, entry: u32) -> Bounds {
        let clip = self.clip_of.get(entry as usize).copied().unwrap_or(0);
        self.clips.get(clip as usize).copied().unwrap_or(Bounds::ALL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layout::Rect;

    // 総当たりで拾ったものと同じになる
    #[test]
    fn finds_everything_in_the_band() {
        let mut seed = 1u64;
        let mut random = |max: i32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % max as u64) as i32
        };
        let mut list = DisplayList::default();
        for _ in 0..5000 {
            let y = random(100_000) - 1000;
            let h = match random(10) {
                0 => random(50_000),
                1 => 0,
                _ => random(60),
            };
            let rect = Rect { x: 0, y, w: 10, h };
            list.entries.push(Entry { top: y, bottom: y + h, item: Item::Rect { rect, color: 0xFF00_0000 } });
        }
        let extreme = Rect { x: 0, y: i32::MIN, w: 1, h: i32::MAX };
        list.entries.push(Entry { top: 0, bottom: 0, item: Item::Rect { rect: extreme, color: 0xFF00_0000 } });
        let index = Index::new(&list);
        let mut found = Vec::new();
        for _ in 0..500 {
            let top = random(102_000) - 2000;
            let bottom = top + 1 + random(2000);
            index.find(top as i64, bottom as i64, &mut found);
            let overlaps = |entry: &Entry| {
                let (a, b) = range(entry);
                a < b && a < bottom && b > top
            };
            let expected: Vec<u32> =
                (0..list.entries.len() as u32).filter(|&i| overlaps(&list.entries[i as usize])).collect();
            let kept: Vec<u32> = found.iter().copied().filter(|&i| overlaps(&list.entries[i as usize])).collect();
            assert_eq!(kept, expected);
        }
        index.find(i64::MIN, i64::MAX, &mut found);
        assert!(found.len() > 4000);
    }
}
