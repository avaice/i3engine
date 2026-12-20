// 背景画像とマスク: 画像を置く長方形を決めて、表示リストに出す
use alloc::string::String;

use engine::css::{BoxArea, Image, ImageLayer, ImageRendering, ImageRepeat, ImageSize, Style};

use crate::*;

/// 1 つの層で並べる画像の数の上限。超える層は出さない
const MAX_TILES: i64 = 64;

/// 背景の 3 つの箱。どれも (x, y, w, h)
#[derive(Clone, Copy)]
pub(crate) struct BgBoxes {
    pub border: [i32; 4],
    /// 枠の太さ（上右下左）。角丸の内側の半径に使う
    pub bw: [i32; 4],
    pub padding: [i32; 4],
    pub content: [i32; 4],
    /// 内側の余白の太さ（上右下左）
    pub pad: [i32; 4],
}

impl BgBoxes {
    /// 枠の外側の箱 border、枠の太さ bw、余白 pad から。内側の太さは、辺ごとに引く
    pub(crate) fn new(border: [i32; 4], bw: [i32; 4], pad: [i32; 4]) -> BgBoxes {
        let inset = |r: [i32; 4], t: [i32; 4]| [r[0] + t[3], r[1] + t[0], (r[2] - t[1] - t[3]).max(0), (r[3] - t[0] - t[2]).max(0)];
        let padding = inset(border, bw);
        BgBoxes { border, bw, padding, content: inset(padding, pad), pad }
    }

    pub(crate) fn of(&self, area: BoxArea) -> [i32; 4] {
        match area {
            BoxArea::BorderBox | BoxArea::Text => self.border,
            BoxArea::PaddingBox => self.padding,
            BoxArea::ContentBox => self.content,
        }
    }
}

impl<'a> Lay<'a> {
    /// 画像の場所を images に入れて、番号を返す（アプリが読みに行く）
    pub(crate) fn image_id(&mut self, src: &'a str) -> u32 {
        self.name_id(alloc::borrow::Cow::Borrowed(src))
    }

    pub(crate) fn name_id(&mut self, src: alloc::borrow::Cow<'a, str>) -> u32 {
        if let Some(&id) = self.image_ids.get(&src) {
            return id;
        }
        let id = self.out.images.len() as u32;
        self.out.images.push(String::from(&*src));
        self.image_ids.insert(src, id);
        id
    }

    pub(crate) fn image_size_needed(&mut self, src: &'a str, y: i32, h: i32) {
        if self.mute == 0 && !src.is_empty() {
            let image = self.image_id(src);
            let top = px_of(y);
            let bottom = px_of(y.saturating_add(h)).max(top + 1);
            self.out.entries.push(Entry { top, bottom, item: Item::ImageSize { image } });
        }
    }

    /// 背景色をマスク画像（url）の形に塗るだけの、中身のない箱か（アイコン）。背景は箱いっぱいには塗らない
    pub(crate) fn has_mask(&self, node: NodeId, st: Style<'a>) -> bool {
        let b = st.border;
        b.mask_image != 0
            && b.background_image == 0
            && b.box_shadow == 0
            && b.width == [0; 4]
            && matches!(self.styles.images(b.mask_image), [Image::Url(id)] if !self.styles.string(*id).starts_with('#'))
            && self.replaced_kind(node).is_none()
            && self.doc.flat_children(node).all(|c| self.doc.kind(c) == NodeKind::Text && self.doc.text(c).bytes().all(|b| b.is_ascii_whitespace()))
    }

    /// 背景色を、background-clip の箱の形に切って描くか（border-box 以外）
    pub(crate) fn color_clipped(&self, st: Style<'a>) -> bool {
        st.border.background_color.0 & 0xFF != 0 && self.styles.background_color_clip(st.border) != BoxArea::BorderBox
    }

    /// clip の範囲（角丸なら角を丸めて、text なら文字の形に）の中に body で描く。body には切り抜く箱が渡る
    #[inline(never)]
    pub(crate) fn clipped(&mut self, st: Style<'a>, b: &BgBoxes, clip: BoxArea, body: impl FnOnce(&mut Self, [i32; 4])) {
        let r = b.of(clip);
        let rect = Self::px_rect(r[0], r[1], r[2], r[3]);
        // 角丸なら、その箱の角で切り抜く（余白・内容の箱は、枠と余白の分だけ半径を引く）
        let round = if self.mute != 0 {
            None
        } else {
            match clip {
                BoxArea::BorderBox | BoxArea::Text => self.shape_of(st, b.border, &b.bw, false),
                BoxArea::PaddingBox => self.shape_of(st, b.border, &b.bw, true),
                BoxArea::ContentBox => {
                    let t = [0, 1, 2, 3].map(|i| b.bw[i] + b.pad[i]);
                    self.shape_of(st, b.border, &t, true)
                }
            }
        };
        let first = self.out.entries.len();
        if let Some(shape) = round {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PushRound { rect, shape } });
        }
        let text = clip == BoxArea::Text && self.mute == 0;
        if text {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PushText { rect, n: 0 } });
        }
        let opened = self.out.entries.len();
        body(self, r);
        if self.out.entries.len() == opened {
            // 何も描かなかった
            self.out.entries.truncate(first);
            return;
        }
        if text {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PopClip });
        }
        if round.is_some() {
            self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::PopClip });
        }
    }

    /// entries[lo..hi] にある PushText に、文字の形を入れる。src の範囲の Text（背景から見て中身の文字）を、色を透明にして PopClip の前へ写す
    pub(crate) fn text_masks(&mut self, lo: usize, hi: usize, src: core::ops::Range<usize>) {
        let hi = hi.min(self.out.entries.len());
        let mut open: Vec<usize> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for i in lo..hi {
            match self.out.entries[i].item {
                Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } | Item::PushText { .. } => open.push(i),
                Item::PopClip => {
                    if let Some(j) = open.pop() {
                        if matches!(self.out.entries[j].item, Item::PushText { .. }) {
                            pairs.push((j, i));
                        }
                    }
                }
                _ => {}
            }
        }
        if pairs.is_empty() {
            return;
        }
        let texts: Vec<Entry> = self.out.entries[src]
            .iter()
            .filter_map(|e| match e.item {
                Item::Text { x, y, font, start, len, .. } => Some(Entry { item: Item::Text { x, y, font, color: 0, start, len }, ..*e }),
                _ => None,
            })
            .collect();
        // うしろの組から入れる（前の位置がずれない）
        pairs.sort_unstable_by_key(|p| core::cmp::Reverse(p.1));
        for (j, pop) in pairs {
            let Item::PushText { rect, .. } = self.out.entries[j].item else { continue };
            let near: Vec<Entry> = texts.iter().filter(|e| e.bottom > rect.y && e.top < rect.y + rect.h).copied().collect();
            self.out.entries[j].item = Item::PushText { rect, n: near.len() as u32 };
            self.out.entries.splice(pop..pop, near);
        }
    }

    /// 背景色（color が true なら）と背景画像を、奥の層から順に出す。b は位置と切り抜きの基準の箱
    #[inline(never)]
    pub(crate) fn background_images(&mut self, st: Style<'a>, b: &BgBoxes, color: bool, canvas: Option<[i32; 4]>) {
        let styles = self.styles;
        let n = styles.images(st.border.background_image).len().min(16);
        if color && canvas.is_none() {
            let c = argb(st.border.background_color);
            if c >> 24 != 0 && self.mute == 0 {
                self.clipped(st, b, styles.background_color_clip(st.border), |s, r| {
                    let rect = Self::px_rect(r[0], r[1], r[2], r[3]);
                    s.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Rect { rect, color: c } });
                });
            }
        }
        for i in (0..n).rev() {
            if let Some(layer) = styles.background_layer(st.border, i) {
                if matches!(layer.image, Image::None) {
                    continue;
                }
                let area = b.of(layer.origin);
                // キャンバスに伝える背景は、背景の箱で切らず、キャンバス全体に敷く
                if let Some(clip) = canvas {
                    if let Image::Gradient(id) = layer.image {
                        self.gradient_layer(id, layer, area, clip, st.text.color);
                    } else {
                        self.image_layer(layer, area, clip, None, pixelated(st));
                    }
                    continue;
                }
                self.clipped(st, b, layer.clip, |s, clip| {
                    if let Image::Gradient(id) = layer.image {
                        s.gradient_layer(id, layer, area, clip, st.text.color);
                    } else {
                        s.image_layer(layer, area, clip, None, pixelated(st));
                    }
                });
            }
        }
    }

    /// マスク: 背景色を、マスク画像の不透明な所にだけ塗る。r は枠まで含めた箱
    pub(crate) fn mask(&mut self, st: Style<'a>, r: [i32; 4]) {
        let color = argb(st.border.background_color);
        if color >> 24 == 0 {
            return;
        }
        let styles = self.styles;
        let n = styles.images(st.border.mask_image).len().min(16);
        // url の層のうち、いちばん手前のものだけを使う
        let layer = (0..n).filter_map(|i| styles.mask_layer(st.border, i)).find(|l| matches!(l.image, Image::Url(_)));
        if let Some(layer) = layer {
            self.image_layer(layer, r, r, Some(color), false);
        }
    }

    /// グラデーションの層。画像そのものの大きさも比もないので、決まらない大きさは置く領域の大きさ（CSS Images 3 §5.3）
    #[inline(never)]
    pub(crate) fn gradient_layer(&mut self, id: u32, layer: ImageLayer, area: [i32; 4], clip: [i32; 4], color: engine::css::Color) {
        if self.mute != 0 {
            return;
        }
        let (aw, ah) = (area[2].max(0), area[3].max(0));
        let (w, h) = match layer.size {
            ImageSize::Size([w, h]) => (self.len(w, aw).unwrap_or(aw), self.len(h, ah).unwrap_or(ah)),
            ImageSize::Cover | ImageSize::Contain => (aw, ah),
        };
        let Some(([w, h], [(sx, nx, stx), (sy, ny, sty)])) = self.place(&layer, area, clip, (w, h)) else { return };
        let inside = sx >= clip[0] as i64
            && sy >= clip[1] as i64
            && sx + (nx - 1) * stx + w as i64 <= (clip[0] + clip[2].max(0)) as i64
            && sy + (ny - 1) * sty + h as i64 <= (clip[1] + clip[3].max(0)) as i64;
        let c = Self::px_rect(clip[0], clip[1], clip[2], clip[3]);
        let (inside, nx, ny) = self.repeat(c, inside, [nx, ny], [stx, sty]);
        if !inside {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PushClip { rect: c } });
        }
        let mut last: Option<(i32, i32, u32)> = None;
        for j in 0..ny {
            for i in 0..nx {
                let (tx, ty) = ((sx + i * stx) as i32, (sy + j * sty) as i32);
                let rect = Self::px_rect(tx, ty, w, h);
                // 形は、タイルの左上から rect の左上までのずれだけ変わる
                let (ox, oy) = (tx - rect.x * 64, ty - rect.y * 64);
                let gradient = match last {
                    Some((lx, ly, g)) if (lx, ly) == (ox, oy) => g,
                    _ => {
                        let Some(g) = self.gradient_of(id, w, h, ox, oy, color) else { continue };
                        let g = push_gradient(&mut self.out.gradients, &g);
                        last = Some((ox, oy, g));
                        g
                    }
                };
                self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Gradient { rect, gradient } });
            }
        }
        if !inside {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PopClip });
        }
    }

    // 枚数が多いときは、1 枚だけを置いて、並べるのは描く側に任せる。(切り抜きがいらないか, 置く枚数)
    fn repeat(&mut self, c: Rect, inside: bool, [nx, ny]: [i64; 2], step: [i64; 2]) -> (bool, i64, i64) {
        if nx.saturating_mul(ny) <= MAX_TILES {
            return (inside, nx, ny);
        }
        let item = Item::Repeat { rect: c, step: step.map(|v| v as i32), count: [nx as u32, ny as u32] };
        self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item });
        (true, 1, 1)
    }

    /// 画像の大きさ (w, h) を、繰り返し方（round）で直して、軸ごとの (最初の 1 枚の位置, 枚数, 間隔) を決める。小さすぎれば None
    /// （CSS Backgrounds 3 §3.4）。area は位置の基準、clip は描く範囲
    #[allow(clippy::type_complexity)]
    fn place(&self, layer: &ImageLayer, area: [i32; 4], clip: [i32; 4], (mut w, mut h): (i32, i32)) -> Option<([i32; 2], [(i64, i64, i64); 2])> {
        let (aw, ah) = (area[2].max(0), area[3].max(0));
        // round: 領域にちょうど収まる枚数（1 枚以上）になるよう縮める。片方の軸だけで、もう片方の大きさが auto なら、比を保つ
        let fit = |a: i32, size: i32| (((a as i64 * 2 + size as i64) / (size as i64 * 2)).max(1), a);
        let auto = match layer.size {
            ImageSize::Size([wl, hl]) => [wl == Len::Auto, hl == Len::Auto],
            _ => [false; 2],
        };
        let round = [layer.repeat[0] == ImageRepeat::Round, layer.repeat[1] == ImageRepeat::Round];
        let (ow, oh) = (w, h);
        if round[0] && w > 0 {
            let (n, a) = fit(aw, w);
            w = (a as i64 / n) as i32;
        }
        if round[1] && h > 0 {
            let (n, a) = fit(ah, h);
            h = (a as i64 / n) as i32;
        }
        if round[0] && !round[1] && auto[1] && ow > 0 {
            h = (oh as i64 * w as i64 / ow as i64).clamp(0, LIM as i64) as i32;
        }
        if round[1] && !round[0] && auto[0] && oh > 0 {
            w = (ow as i64 * h as i64 / oh as i64).clamp(0, LIM as i64) as i32;
        }
        if w < 32 || h < 32 {
            return None;
        }
        let pos = [area[0] + self.len(layer.position[0], aw - w).unwrap_or(0), area[1] + self.len(layer.position[1], ah - h).unwrap_or(0)];
        let size = [w, h];
        let areas = [aw, ah];
        let mut out = [(0i64, 0i64, 0i64); 2];
        for k in 0..2 {
            let (c0, c1) = (clip[k] as i64, clip[k] as i64 + clip[k + 2].max(0) as i64);
            let (p, sz) = (pos[k] as i64, size[k] as i64);
            let a0 = area[k] as i64;
            // space: 領域に収まる枚数を、端から端まで等間隔に並べる（1 枚しか入らなければ繰り返さず、位置の指定どおり）
            let fits = areas[k] as i64 / sz;
            out[k] = match layer.repeat[k] {
                ImageRepeat::Space if fits >= 2 => (a0, fits, (areas[k] as i64 - sz) / (fits - 1)),
                ImageRepeat::Repeat | ImageRepeat::Round => {
                    let start = p - (p - c0 + sz - 1).div_euclid(sz) * sz;
                    (start, ((c1 - start + sz - 1) / sz).max(0), sz)
                }
                _ => (p, (p < c1 && p + sz > c0) as i64, sz),
            };
        }
        let (nx, ny) = (out[0].1, out[1].1);
        (nx > 0 && ny > 0).then_some((size, out))
    }

    // 1 層を並べる。mask があれば Item::Mask、なければ Item::Image
    pub(crate) fn image_layer(&mut self, layer: ImageLayer, area: [i32; 4], clip: [i32; 4], mask: Option<u32>, pixelated: bool) {
        let Image::Url(id) = layer.image else { return };
        let src = self.styles.string(id).trim();
        if src.is_empty() {
            return;
        }
        let image = self.image_id(src);
        let unit = self.scale;
        let lim = (LIM / unit) as u32;
        let intr = self.m.image_intrinsic(src).map(|i| {
            let dim = |v: Option<u32>| v.map(|v| v.min(lim) as i32 * unit).filter(|&v| v > 0);
            (dim(i.width), dim(i.height), i.ratio.filter(|r| r.0 > 0 && r.1 > 0).map(|r| (r.0.min(1 << 24) as i32, r.1.min(1 << 24) as i32)))
        });
        let (aw, ah) = (area[2].max(0), area[3].max(0));
        let lens = match layer.size {
            ImageSize::Size([w, h]) => (self.len(w, aw), self.len(h, ah)),
            _ => (None, None),
        };
        // 読めていなくて、大きさが画像に頼るなら、読んでもらう
        if intr.is_none() && !(lens.0.is_some() && lens.1.is_some()) {
            self.image_size_needed(src, clip[1], clip[3]);
        }
        let scaled = |v: i32, num: i32, den: i32| (v as i64 * num as i64 / den.max(1) as i64).clamp(0, LIM as i64) as i32;
        // 大きさ（CSS Images 3 の具体的なオブジェクトのサイズ）。画像そのものの大きさが要るのに、まだ読めていなければ出さない
        let (w, h) = match (layer.size, intr) {
            (ImageSize::Size(_), _) if lens.0.is_some() && lens.1.is_some() => (lens.0.unwrap_or(0), lens.1.unwrap_or(0)),
            (ImageSize::Size(_), None) => match lens {
                // マスクのアイコンは、比が分かるまで正方形としておく
                (Some(w), None) if mask.is_some() => (w, w),
                (None, Some(h)) if mask.is_some() => (h, h),
                _ => return,
            },
            (_, None) => return,
            (size, Some((nw, nh, ratio))) => {
                // 比は、比そのもの、なければ幅と高さから
                let ratio = ratio.or(nw.zip(nh));
                // 幅・高さが決まっていて、もう一方が決まっていない
                let from_w = |w: i32| match (ratio, nh) {
                    (Some((rw, rh)), _) => scaled(w, rh, rw),
                    (None, Some(nh)) => nh,
                    (None, None) => ah,
                };
                let from_h = |h: i32| match (ratio, nw) {
                    (Some((rw, rh)), _) => scaled(h, rw, rh),
                    (None, Some(nw)) => nw,
                    (None, None) => aw,
                };
                // 領域に収まる（contain）か、覆う（cover）大きさ
                let fit = |(rw, rh): (i32, i32), cover: bool| {
                    let wider = aw as i64 * rh as i64 >= ah as i64 * rw as i64;
                    if wider == cover { (aw, scaled(rh, aw, rw)) } else { (scaled(rw, ah, rh), ah) }
                };
                let auto = || match (nw, nh, ratio) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, _) => (w, from_w(w)),
                    (None, Some(h), _) => (from_h(h), h),
                    (None, None, Some(r)) => fit(r, false),
                    (None, None, None) => (aw, ah),
                };
                match size {
                    // 比のない画像は、領域いっぱい（既定のオブジェクトサイズ）
                    ImageSize::Cover | ImageSize::Contain => match ratio {
                        Some(r) => fit(r, size == ImageSize::Cover),
                        None => (aw, ah),
                    },
                    ImageSize::Size(_) => match lens {
                        (Some(w), None) => (w, from_w(w)),
                        (None, Some(h)) => (from_h(h), h),
                        _ => auto(),
                    },
                }
            }
        };
        if self.mute != 0 {
            return;
        }
        let Some(([w, h], [(sx, nx, stx), (sy, ny, sty)])) = self.place(&layer, area, clip, (w, h)) else { return };
        let (cx0, cy0) = (clip[0], clip[1]);
        let (cx1, cy1) = (clip[0] + clip[2].max(0), clip[1] + clip[3].max(0));
        let inside = sx >= cx0 as i64 && sy >= cy0 as i64 && sx + (nx - 1) * stx + w as i64 <= cx1 as i64 && sy + (ny - 1) * sty + h as i64 <= cy1 as i64;
        let c = Self::px_rect(cx0, cy0, clip[2], clip[3]);
        let (inside, nx, ny) = self.repeat(c, inside, [nx, ny], [stx, sty]);
        if !inside {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PushClip { rect: c } });
        }
        for j in 0..ny {
            for i in 0..nx {
                let rect = Self::px_rect((sx + i * stx) as i32, (sy + j * sty) as i32, w, h);
                let item = match mask {
                    Some(color) => Item::Mask { rect, image, color },
                    None => Item::Image { rect, image, pixelated },
                };
                self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item });
            }
        }
        if !inside {
            self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PopClip });
        }
    }
}

/// 拡大を補間せずに最も近い画素で行うか
pub(crate) fn pixelated(st: Style) -> bool {
    st.text.image_rendering != ImageRendering::Auto
}
