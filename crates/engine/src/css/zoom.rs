//! zoom（CSS Viewport 1）: 計算値はそのままにして、並べるときに使う、長さを倍率で伸ばしたスタイルを作る
use alloc::vec::Vec;

use super::style::*;
use super::value::{self, CalcOp, Len, ONE};

/// 長さを倍率 by（16.16）で伸ばす
pub(crate) struct Zoom<'a> {
    pub by: i32,
    pub arena: &'a mut Arena,
}

impl Zoom<'_> {
    pub fn px(&self, v: i32) -> i32 {
        value::clamp_i32((v as i64 * self.by as i64 + (ONE as i64 >> 1)) >> 16)
    }

    fn len(&mut self, l: Len) -> Len {
        match l {
            Len::Px(v) => Len::Px(self.px(v)),
            Len::FitPx(v) => Len::FitPx(self.px(v)),
            Len::Calc(id) => {
                let ops: Vec<CalcOp> = self.arena.calcs.get(id).iter().map(|&op| if let CalcOp::Px(v) = op { CalcOp::Px(self.px(v)) } else { op }).collect();
                Len::Calc(self.arena.calcs.intern(&ops))
            }
            l => l,
        }
    }

    fn each<const N: usize>(&mut self, l: [Len; N]) -> [Len; N] {
        l.map(|l| self.len(l))
    }

    fn shadow(&mut self, s: Shadow) -> Shadow {
        Shadow { offset: self.each(s.offset), blur: self.len(s.blur), spread: self.len(s.spread), ..s }
    }

    fn shadows(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.shadows.get(id).to_vec().into_iter().map(|s| self.shadow(s)).collect();
        self.arena.shadows.intern(&list)
    }

    fn images(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.images.get(id).to_vec().into_iter().map(|i| if let Image::Gradient(g) = i { Image::Gradient(self.gradient(g)) } else { i }).collect();
        self.arena.images.intern(&list)
    }

    fn gradient(&mut self, id: u32) -> u32 {
        let parts = self.arena.gradients.get(id).to_vec().into_iter().map(|p| match p {
            GradientPart::Radial { circle, size, at, repeating } => {
                let size = if let RadialSize::Len(r) = size { RadialSize::Len(self.each(r)) } else { size };
                GradientPart::Radial { circle, size, at: self.each(at), repeating }
            }
            GradientPart::Conic { from, at, repeating } => GradientPart::Conic { from, at: self.each(at), repeating },
            GradientPart::Stop { color, current, at } => GradientPart::Stop { color, current, at: at.map(|l| self.len(l)) },
            GradientPart::Hint(l) => GradientPart::Hint(self.len(l)),
            p => p,
        });
        let list: Vec<_> = parts.collect();
        self.arena.gradients.intern(&list)
    }

    fn positions(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.positions.get(id).to_vec().into_iter().map(|p| self.each(p)).collect();
        self.arena.positions.intern(&list)
    }

    fn sizes(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.image_sizes.get(id).to_vec().into_iter().map(|s| if let ImageSize::Size(l) = s { ImageSize::Size(self.each(l)) } else { s }).collect();
        self.arena.image_sizes.intern(&list)
    }

    fn transforms(&mut self, id: u32) -> u32 {
        let list = self.arena.transforms.get(id).to_vec().into_iter().map(|f| match f {
            TransformFn::Matrix(mut m) => {
                for v in &mut m[12..15] {
                    *v = self.px(*v);
                }
                TransformFn::Matrix(m)
            }
            TransformFn::Translate { x, y, z } => TransformFn::Translate { x: self.len(x), y: self.len(y), z: self.px(z) },
            TransformFn::Perspective(v) => TransformFn::Perspective(self.px(v)),
            f => f,
        });
        let list: Vec<_> = list.collect();
        self.arena.transforms.intern(&list)
    }

    fn filters(&mut self, id: u32) -> u32 {
        let list = self.arena.filters.get(id).to_vec().into_iter().map(|f| match f {
            FilterFn::Blur(v) => FilterFn::Blur(self.px(v)),
            FilterFn::DropShadow(s) => FilterFn::DropShadow(self.shadow(s)),
            f => f,
        });
        let list: Vec<_> = list.collect();
        self.arena.filters.intern(&list)
    }

    // path() は伸ばさない
    fn clips(&mut self, id: u32) -> u32 {
        let list = self.arena.clips.get(id).to_vec().into_iter().map(|p| match p {
            ClipPart::Inset(l) => ClipPart::Inset(self.each(l)),
            ClipPart::Rect(l) => ClipPart::Rect(self.each(l)),
            ClipPart::Xywh(l) => ClipPart::Xywh(self.each(l)),
            ClipPart::Radii(r) => ClipPart::Radii(r.map(|r| self.each(r))),
            ClipPart::Circle(r, at) => ClipPart::Circle(self.len(r), self.each(at)),
            ClipPart::Ellipse(r, at) => ClipPart::Ellipse(self.each(r), self.each(at)),
            ClipPart::Point(l) => ClipPart::Point(self.each(l)),
            p => p,
        });
        let list: Vec<_> = list.collect();
        self.arena.clips.intern(&list)
    }

    fn border_values(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.bvals.get(id).to_vec().into_iter().map(|v| if let BiVal::Length(l) = v { BiVal::Length(self.len(l)) } else { v }).collect();
        self.arena.bvals.intern(&list)
    }

    fn breadth(&mut self, b: Breadth) -> Breadth {
        match b {
            Breadth::Length(l) => Breadth::Length(self.len(l)),
            Breadth::FitContent(l) => Breadth::FitContent(self.len(l)),
            b => b,
        }
    }

    fn tracks(&mut self, id: u32) -> u32 {
        let list: Vec<_> = self.arena.tracks.get(id).to_vec().into_iter().map(|t| if let Track::Size(s) = t { Track::Size(TrackSize { min: self.breadth(s.min), max: self.breadth(s.max) }) } else { t }).collect();
        self.arena.tracks.intern(&list)
    }

    pub fn text(&mut self, t: &TextStyle) -> TextStyle {
        let mut t = t.clone();
        t.zoom = ONE;
        t.font_size = self.px(t.font_size);
        if let LineHeight::Length(v) = t.line_height {
            t.line_height = LineHeight::Length(self.px(v));
        }
        if let TabSize::Length(v) = t.tab_size {
            t.tab_size = TabSize::Length(self.px(v));
        }
        t.letter_spacing = self.px(t.letter_spacing);
        t.word_spacing = self.px(t.word_spacing);
        t.text_underline_offset = self.len(t.text_underline_offset);
        t.text_indent = self.len(t.text_indent);
        t.text_shadow = self.shadows(t.text_shadow);
        t.border_spacing = t.border_spacing.map(|v| self.px(v));
        t.list_style_image = self.images(t.list_style_image);
        t
    }

    pub fn boxs(&mut self, b: &BoxStyle) -> BoxStyle {
        let mut b = b.clone();
        if let VerticalAlign::Length(l) = b.vertical_align {
            b.vertical_align = VerticalAlign::Length(self.len(l));
        }
        b.text_decoration_thickness = self.len(b.text_decoration_thickness);
        b
    }

    pub fn size(&mut self, s: &SizeStyle) -> SizeStyle {
        SizeStyle {
            width: self.len(s.width),
            height: self.len(s.height),
            min_width: self.len(s.min_width),
            min_height: self.len(s.min_height),
            max_width: self.len(s.max_width),
            max_height: self.len(s.max_height),
            intrinsic: self.each(s.intrinsic),
            margin: self.each(s.margin),
            padding: self.each(s.padding),
            inset: self.each(s.inset),
        }
    }

    pub fn border(&mut self, b: &BorderStyle) -> BorderStyle {
        let mut b = b.clone();
        b.width = b.width.map(|v| self.px(v));
        b.radius = b.radius.map(|r| self.each(r));
        b.background_image = self.images(b.background_image);
        b.background_position = b.background_position.map(|p| self.positions(p));
        b.background_size = self.sizes(b.background_size);
        b.mask_image = self.images(b.mask_image);
        b.mask_position = self.positions(b.mask_position);
        b.mask_size = self.sizes(b.mask_size);
        b.clip_path = self.clips(b.clip_path);
        b.clip = self.clips(b.clip);
        b.box_shadow = self.shadows(b.box_shadow);
        for t in [&mut b.transform, &mut b.translate] {
            *t = self.transforms(*t);
        }
        b.transform_origin = self.each(b.transform_origin);
        b.origin_z = self.px(b.origin_z);
        b.perspective = self.px(b.perspective);
        b.perspective_origin = self.each(b.perspective_origin);
        b.filter = self.filters(b.filter);
        b.backdrop_filter = self.filters(b.backdrop_filter);
        b.outline_width = self.px(b.outline_width);
        b.outline_offset = self.px(b.outline_offset);
        b.object_position = self.each(b.object_position);
        b.border_image_source = self.images(b.border_image_source);
        b.border_image_width = self.border_values(b.border_image_width);
        b.border_image_outset = self.border_values(b.border_image_outset);
        b
    }

    pub fn flex(&mut self, f: &FlexStyle) -> FlexStyle {
        let mut f = f.clone();
        f.basis = self.len(f.basis);
        f.row_gap = self.len(f.row_gap);
        f.column_gap = self.len(f.column_gap);
        f.col_width = self.len(f.col_width);
        f.rule_width = self.px(f.rule_width);
        f.clip_margin = self.px(f.clip_margin);
        f
    }

    pub fn grid(&mut self, g: &GridStyle) -> GridStyle {
        let mut g = g.clone();
        for t in [&mut g.template_columns, &mut g.template_rows, &mut g.auto_columns, &mut g.auto_rows] {
            *t = self.tracks(*t);
        }
        g
    }
}
