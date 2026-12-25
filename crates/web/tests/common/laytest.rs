//! テストの埋め込み側が使う、本物の CSS・layout でページを並べる部品（Embedder の layout_box / computed_style / hit_test の下請け）
//! 文書が変わっていたら（Document::take_changes）、スタイルから並べ直す。画像は読まない。
use engine::css::{Env, Origin, States, StyleSheets, Styles};
use engine::{Changes, Document, NodeId, NodeKind};
use layout::{Layouter, Rect, Viewport};
use paint::Painter;
use std::path::{Path, PathBuf};

pub const W: i32 = 800;
pub const H: i32 = 600;

pub struct Lay {
    root: PathBuf,
    rel: String,
    fonts: PathBuf,
    painter: Painter,
    layouter: Layouter,
    styles: Option<Styles>,
    sheets: Option<StyleSheets>,
    stamp: (usize, bool),
    /// 要素ごとのスクロール位置と、ビューポートのスクロール位置（キー usize::MAX）
    pub scroll: (f64, f64),
    /// 今の時刻（ミリ秒）。アニメーションとトランジションが進む
    pub now: f64,
}

fn pct_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
            o.push(v);
            i += 3;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    o
}

/// ページのあるディレクトリから p をたどった、ルートからのパス
fn resolve(page: &str, p: &str) -> Option<String> {
    if p.contains("://") || p.starts_with("//") {
        return None;
    }
    let p = String::from_utf8_lossy(&pct_decode(p)).into_owned();
    let mut parts: Vec<&str> = if p.starts_with('/') { Vec::new() } else { page.split('/').collect() };
    if !p.starts_with('/') {
        parts.pop();
    }
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/"))
}

fn read_href(root: &Path, page: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.starts_with("data:") {
        return None;
    }
    let p = href.split(['?', '#']).next().unwrap_or("");
    let rel = resolve(page, p)?;
    std::fs::read(root.join(rel)).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn env() -> Env {
    Env { width: W as u32, height: H as u32, scale: 64, ..Env::default() }
}

impl Lay {
    pub fn new(root: &Path, rel: &str) -> Lay {
        let fonts = std::env::var("FONT_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fonts"));
        Lay { root: root.to_path_buf(), rel: rel.to_string(), fonts, painter: Painter::new(), layouter: Layouter::new(), styles: None, sheets: None, stamp: (0, false), scroll: (0.0, 0.0), now: 0.0 }
    }

    fn add_fonts(&mut self) {
        for _ in 0..32 {
            let Some(m) = self.painter.missing() else { break };
            let Ok(data) = std::fs::read(self.fonts.join(m.file().to_string())) else { break };
            if !self.painter.add_font(data) {
                break;
            }
        }
    }

    /// 文書が変わっていれば、スタイルと並びを作り直す
    pub fn refresh(&mut self, doc: &Document) {
        // 変更の記録は取り出さず（&Document しか渡らない）、量が増えたかで見分ける。覚えきれなくなったら毎回並べ直す
        let stamp = doc.change_stamp();
        let env = env();
        if let Some(styles) = &mut self.styles
            && stamp == self.stamp
            && !stamp.1
        {
            styles.set_time(self.now);
            if styles.due()
                && let Some(sheets) = &self.sheets
            {
                let update = sheets.cascade(&env).update(styles, doc, &States::default(), &Changes::default());
                if update.damage_all || !update.layout.is_empty() || !update.paint.is_empty() {
                    self.layouter.mark_update(&update);
                    self.lay(doc);
                }
            }
            return;
        }
        self.stamp = stamp;
        use engine::css::{self, StyleSource};
        let mut sheets = StyleSheets::for_doc(doc);
        sheets.add("noscript { display: none !important }", Origin::UserAgent, None);
        let trees: Vec<_> = std::iter::once(doc.root()).chain(doc.shadow_roots()).collect();
        for (scope, &tree) in trees.iter().enumerate() {
            for src in css::tree_sources(doc, tree) {
                let owner = src.node();
                let id = match src {
                    StyleSource::Inline { node, media } => sheets.insert(None, &css::style_text(doc, node), Origin::Author, media),
                    StyleSource::Link { href, media, .. } => {
                        let text = read_href(&self.root, &self.rel, href);
                        sheets.insert(None, text.as_deref().unwrap_or(""), Origin::Author, media)
                    }
                };
                sheets.set_scope(id, scope as u16);
                sheets.set_owner(id, owner);
            }
            for text in doc.adopted_sheets(tree) {
                let id = sheets.insert(None, text, Origin::Author, None);
                sheets.set_scope(id, scope as u16);
            }
        }
        sheets.set_scopes(trees.iter().enumerate().skip(1).map(|(scope, &tree)| (tree, scope as u16)));
        for _ in 0..4 {
            let pending: Vec<_> = sheets.imports().filter(|i| !i.loaded).map(|i| (i.id, i.url.to_string())).collect();
            if pending.is_empty() {
                break;
            }
            for (id, url) in pending {
                let text = read_href(&self.root, &self.rel, &url).unwrap_or_default();
                sheets.add_import(id, &text);
            }
        }
        let cascade = sheets.cascade(&env);
        match &mut self.styles {
            Some(styles) => {
                styles.set_time(self.now);
                cascade.update(styles, doc, &States::default(), &Changes { sheets: true, ..Changes::default() });
            }
            None => self.styles = Some(cascade.compute_moving(doc, &States::default(), self.now, None)),
        }
        drop(cascade);
        self.sheets = Some(sheets);
        self.layouter.reset();
        self.lay(doc);
    }

    fn lay(&mut self, doc: &Document) {
        let Some(styles) = self.styles.take() else { return };
        let viewport = Viewport { width: W, height: H, scale: 64 };
        for _ in 0..16 {
            self.layouter.layout(doc, &styles, viewport, &mut self.painter.measure());
            if self.painter.missing().is_some() {
                self.add_fonts();
                self.layouter.reset();
            } else {
                break;
            }
        }
        self.styles = Some(styles);
    }

    /// 動いているものがあれば、次に進める時刻
    pub fn next_frame(&self) -> Option<f64> {
        self.styles.as_ref()?.next_frame()
    }

    pub fn take_motion_events(&mut self) -> Vec<engine::css::MotionEvent> {
        self.styles.as_mut().map_or_else(Vec::new, |s| s.take_motion_events())
    }

    pub fn styles(&self) -> Option<&Styles> {
        self.styles.as_ref()
    }

    /// 枠の外側の長方形（ページの左上からの CSS px）
    pub fn rect(&self, node: NodeId) -> Option<Rect> {
        self.layouter.rect(node)
    }

    /// ページのスクロール位置
    pub fn scroll(&self) -> (f64, f64) {
        self.scroll
    }

    /// ページの点（スクロールを足した座標）にある要素。手前から
    pub fn elements_at(&self, doc: &Document, x: i32, y: i32) -> Vec<NodeId> {
        self.styles.as_ref().map(|styles| self.layouter.elements_at(doc, styles, x, y)).unwrap_or_default()
    }

    fn style_of(&self, node: NodeId) -> Option<engine::css::Style<'_>> {
        self.styles.as_ref()?.get(node)
    }

    /// 枠線の太さ（上, 右, 下, 左。CSS px）
    fn borders(&self, node: NodeId) -> [f64; 4] {
        self.styles.as_ref().and_then(|s| s.used(node)).map_or([0.0; 4], |s| s.border.width.map(|w| w as f64 / 64.0))
    }

    /// 要素の箱（ビューポート基準）
    pub fn line_boxes(&mut self, doc: &Document, node: NodeId) -> Vec<[f64; 4]> {
        self.refresh(doc);
        let (sx, sy) = self.scroll;
        self.layouter.inline_rects(doc, node).iter().map(|r| [r.x as f64 - sx, r.y as f64 - sy, r.w as f64, r.h as f64]).collect()
    }

    /// svg 要素の中身の座標と外接矩形、中身の左上（ビューポート基準。枠線と余白は見ない）
    pub fn svg_shapes(&mut self, doc: &Document, node: NodeId) -> Option<(std::rc::Rc<web::geometry::SvgShapes>, (f64, f64))> {
        self.refresh(doc);
        let rc = self.layouter.rect(node)?;
        let styles = self.styles.as_ref()?;
        let (text, order) = layout::svg_markup(doc, styles, &mut self.painter.measure(), node, rc.w as f32, rc.h as f32)?;
        let items = self.painter.svg_geometry(&text);
        Some((std::rc::Rc::new(web::geometry::SvgShapes { text, order, items }), (rc.x as f64 - self.scroll.0, rc.y as f64 - self.scroll.1)))
    }

    pub fn layout_box(&mut self, doc: &Document, node: NodeId) -> Option<web::geometry::LayoutBox> {
        self.refresh(doc);
        if doc.kind(node) != NodeKind::Element {
            return None;
        }
        let rc = self.layouter.bounds(doc, node)?;
        let inline = self.layouter.rect(node).is_none();
        let style = self.style_of(node)?;
        let position = format!("{:?}", style.boxs.position);
        let fixed = position == "Fixed";
        // table 要素は表の箱（ラッパー）で、枠線は client に含める
        let b = if matches!(format!("{:?}", style.boxs.display).as_str(), "Table" | "InlineTable") { [0.0; 4] } else { self.borders(node) };
        let (w, h) = (rc.w as f64, rc.h as f64);
        // 段に分かれた箱の中の大きさは、つないだもの
        let whole = self.layouter.unbroken(node).unwrap_or((rc.w, rc.h));
        let (cw, ch) = if inline { (0.0, 0.0) } else { ((whole.0 as f64 - b[1] - b[3]).max(0.0), (whole.1 as f64 - b[0] - b[2]).max(0.0)) };
        let (sw, sh) = match self.layouter.scroller(node) {
            Some(s) => (cw + (s.max.0 - s.min.0) as f64, ch + (s.max.1 - s.min.1) as f64),
            None => {
                let (right, bottom) = self.layouter.extent(node).unwrap_or(whole);
                (if right > whole.0 { right as f64 - b[3] } else { cw }, if bottom > whole.1 { bottom as f64 - b[0] } else { ch })
            }
        };
        let place = self.layouter.placement(doc, self.styles.as_ref()?, node).map(|p| p.seen_from(self.scroll.0, self.scroll.1).0);
        Some(web::geometry::LayoutBox {
            place,
            holds: layout::holds_fixed(style),
            x: rc.x as f64 - self.scroll.0,
            y: rc.y as f64 - self.scroll.1,
            width: w,
            height: h,
            border_top: b[0],
            border_left: b[3],
            client_width: cw,
            client_height: ch,
            scroll_width: sw,
            scroll_height: sh,
            positioned: position != "Static",
            fixed,
        })
    }

    pub fn css_zoom(&mut self, doc: &Document, node: NodeId) -> f64 {
        self.refresh(doc);
        self.styles.as_ref().map_or(1.0, |s| s.zoom(node) as f64 / 65536.0)
    }

    pub fn scroll_position(&mut self, doc: &Document, node: Option<NodeId>) -> (f64, f64) {
        self.refresh(doc);
        match node {
            None => self.scroll,
            Some(n) => self.layouter.scroller(n).map_or((0.0, 0.0), |s| (s.at.0 as f64, s.at.1 as f64)),
        }
    }

    pub fn scroll_to(&mut self, doc: &Document, node: Option<NodeId>, x: f64, y: f64) {
        self.refresh(doc);
        let Some(n) = node else {
            let height = self.layouter.list().map_or(0, |l| l.height);
            let (left, right) = self.layouter.sides();
            self.scroll = (x.clamp(left as f64, (right - W).max(0) as f64).round(), y.clamp(0.0, (height - H).max(0) as f64).round());
            self.layouter.set_scroll((self.scroll.0 as i32, self.scroll.1 as i32));
            return;
        };
        let Some(styles) = self.styles.as_ref() else { return };
        if self.layouter.scroll_node(n, (x.round() as i32, y.round() as i32)) {
            let viewport = Viewport { width: W, height: H, scale: 64 };
            self.layouter.layout(doc, styles, viewport, &mut self.painter.measure());
        }
    }

    // ---- getComputedStyle ----

    pub fn computed(&mut self, doc: &Document, node: NodeId, pseudo: &str, name: &str) -> String {
        self.refresh(doc);
        let (Some(styles), Some(sheets)) = (&mut self.styles, &self.sheets) else { return String::new() };
        let viewport = Viewport { width: W, height: H, scale: 64 };
        if styles.get(node).is_none() {
            sheets.cascade(&env()).reveal(styles, doc, node);
        }
        layout::computed_style(&self.layouter, doc, styles, sheets, viewport, node, pseudo, name)
    }
}
