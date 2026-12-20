// 字を描く先

/// 描く先。画素は 0x00RRGGBB で、左上から横に並び、1行が stride 個
pub struct Target<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub clip: Rect, // この外には描かない（切り抜かないなら Rect::ALL）
}

/// 切り抜く範囲（画素。x1 と y1 は含まない）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    /// 切り抜かない
    pub const ALL: Rect = Rect { x0: i32::MIN, y0: i32::MIN, x1: i32::MAX, y1: i32::MAX };

    // target からはみ出さない範囲にする。target が pixels に収まっていなければ空にする
    pub(crate) fn within(self, target: &Target) -> Rect {
        let (width, height) = (target.width.min(i32::MAX as usize), target.height.min(i32::MAX as usize));
        let fits = width <= target.stride
            && (height == 0
                || (height - 1)
                    .checked_mul(target.stride)
                    .and_then(|n| n.checked_add(width))
                    .is_some_and(|n| n <= target.pixels.len()));
        if !fits {
            return Rect { x0: 0, y0: 0, x1: 0, y1: 0 };
        }
        Rect { x0: self.x0.max(0), y0: self.y0.max(0), x1: self.x1.min(width as i32), y1: self.y1.min(height as i32) }
    }
}
