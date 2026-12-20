// Core Text supplies the final fallback for the macOS renderer. Use the same
// bounded 8-bit coverage cache and clipping path as downloaded web fonts.
use super::*;
use alloc::vec;

unsafe extern "C" {
    fn wt_font_metrics(px: u16, style: u8, metrics: *mut i32);
    fn wt_advance(px: u16, style: u8, scalar: u32) -> i32;
    fn wt_glyph(px: u16, style: u8, scalar: u32, bounds: *mut i32, pixels: *mut u8, capacity: usize);
}

fn flags(style: Style) -> u8 {
    style.mono as u8 | (style.bold as u8) << 1 | (style.italic as u8) << 2
}

impl Fonts {
    pub(crate) fn system_font(&mut self, style: Style, px: u16) -> Result<Font, Missing> {
        if let Some(i) = self.fonts.iter().position(|f| {
            f.fallback.is_none() && f.style == style && f.px == px
        }) {
            return Ok(Font(i as u16));
        }
        let id = u16::try_from(self.fonts.len()).map_err(|_| Missing { mono: style.mono })?;
        let mut metrics = [0; 3];
        unsafe { wt_font_metrics(px, flags(style), metrics.as_mut_ptr()) };
        let [ascent, descent, line_gap] = metrics;
        let ascii = core::array::from_fn(|c| unsafe {
            wt_advance(px, flags(style), c as u32).clamp(0, u16::MAX as i32) as u16
        });
        self.fonts.push(Instance {
            style, px, fallback: None, ascii,
            metrics: Metrics { px: px.into(), ascent, descent, line_gap },
            web: Web::new(Vec::new(), Vec::new()),
        });
        Ok(Font(id))
    }
}

pub(super) fn advance(font: &Instance, c: char) -> i32 {
    match font.ascii.get(c as usize) {
        Some(&width) => width.into(),
        None => unsafe { wt_advance(font.px, flags(font.style), c as u32) },
    }
}

pub(super) fn rasterize(style: Style, px: u16, scalar: u32) -> Cached {
    let mut bounds = [0; 4];
    let render = |bounds: &mut [i32; 4], data: &mut [u8]| unsafe {
        wt_glyph(px, flags(style), scalar, bounds.as_mut_ptr(), data.as_mut_ptr(), data.len())
    };
    render(&mut bounds, &mut []);
    let [left, top, width, height] = bounds;
    if !(1..=512).contains(&width) || !(1..=512).contains(&height) {
        return Cached { left, top, width: 0, height: 0, data: Vec::new() };
    }
    let (width, height) = (width as usize, height as usize);
    let mut data = vec![0; width * height];
    render(&mut bounds, &mut data);
    Cached { left, top, width, height, data }
}
