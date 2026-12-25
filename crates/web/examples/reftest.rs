//! WPT の reftest を、Kingy 本物の CSS・layout・paint で 800x600 に描いて、画素を比べる
//! cargo run --profile fast --example reftest -- [パスの先頭 ...] [--compare] [--update] [--no-write] [-v] [-j N] [--png DIR]
//! - WPT は testdata/wpt（tools/fetch-wpt.sh。WPT_ROOT で差し替え可）、フォントは <repo>/fonts（FONT_DIR で差し替え可）
//! - 親が子プロセス（--child）を N 個動かし、テストを 1 件ずつ stdin で渡して結果を stdout で受ける。
//!   子が死んだら CRASH、返事がなければ TIMEOUT にして子を立て直す（wpt.rs と同じ）
//! - 結果: tests/reftest/results.txt（基準）、<ワークスペース>/target/reftest-details.txt
//! - 比較: <link rel=match|mismatch>（参照の先の参照もたどる）、<meta name=fuzzy>、reftest-wait
#![allow(dead_code)]
#[path = "../tests/common/fakenet.rs"]
mod fakenet;
#[path = "../tests/common/laytest.rs"]
mod laytest;

use layout::{Item, Layouter, Rect, Viewport};
use paint::Painter;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const W: usize = 800;
const H: usize = 600;
const HEAP: usize = 64 << 20;
const VIRT_MS: f64 = 5_000.0; // 仮想時間の上限（スクリプトのあるページ）
const WALL_SECS: u64 = 8; // 1 ページの実時間の上限
const KILL_SECS: u64 = 30; // 子が返事をしないとき、親が殺すまで
const RECYCLE: usize = 300; // 子を作り直すテスト数
const TAG: &str = "@@RT@@ ";
const WAIT_CLASS: &str = "reftest-wait";
const RENDERED: &str = "document.documentElement.dispatchEvent(new Event('TestRendered', { bubbles: true }))";

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn wpt_root() -> PathBuf {
    std::env::var("WPT_ROOT").map(PathBuf::from).unwrap_or_else(|_| manifest().join("testdata/wpt"))
}
fn font_dir() -> PathBuf {
    std::env::var("FONT_DIR").map(PathBuf::from).unwrap_or_else(|_| manifest().join("../../fonts"))
}

// ---- テストの見つけ方 ----

/// `<` から `>` までの断片を順に返す（引用符の中の > は飛ばす）
fn tags(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' && i + 1 < b.len() && (b[i + 1].is_ascii_alphabetic()) {
            let st = i;
            let mut q = 0u8;
            i += 1;
            while i < b.len() {
                match (q, b[i]) {
                    (0, b'"' | b'\'') => q = b[i],
                    (c, d) if c != 0 && c == d => q = 0,
                    (0, b'>') => break,
                    _ => {}
                }
                i += 1;
            }
            v.push(&text[st..i.min(b.len())]);
        }
        i += 1;
    }
    v
}

/// タグの名前（小文字）と属性（名前は小文字）
fn parse_tag(tag: &str) -> (String, Vec<(String, String)>) {
    let s = tag.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/');
    let name_end = s.find(|c: char| c.is_whitespace()).unwrap_or(s.len());
    let name = s[..name_end].to_ascii_lowercase();
    let b = s.as_bytes();
    let mut i = name_end;
    let mut attrs = Vec::new();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let st = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if st == i {
            i += 1;
            continue;
        }
        let k = s[st..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let vs = i + 1;
                i = vs;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                val = s[vs..i].to_string();
                i += 1;
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                val = s[vs..i].to_string();
            }
        }
        attrs.push((k, val));
    }
    (name, attrs)
}

fn get<'a>(a: &'a [(String, String)], k: &str) -> Option<&'a str> {
    a.iter().find(|x| x.0 == k).map(|x| x.1.as_str())
}

#[derive(Clone, Debug, Default)]
struct Fuzzy {
    /// (参照のファイル名 or 空, 最大の差の範囲, 違う画素数の範囲)
    rules: Vec<(String, (u32, u32), (u32, u32))>,
}

struct Meta {
    refs: Vec<(String, bool)>, // (href, match か)
    fuzzy: Fuzzy,
}

fn range(s: &str) -> Option<(u32, u32)> {
    match s.split_once('-') {
        Some((a, b)) => Some((a.trim().parse().ok()?, b.trim().parse().ok()?)),
        None => Some((0, s.trim().parse().ok()?)),
    }
}

fn read_meta(text: &str) -> Meta {
    let mut m = Meta { refs: Vec::new(), fuzzy: Fuzzy::default() };
    for t in tags(text) {
        let (name, a) = parse_tag(t);
        if name == "link" || name.ends_with(":link") {
            let rel = get(&a, "rel").unwrap_or("").to_ascii_lowercase();
            if let Some(h) = get(&a, "href") {
                match rel.as_str() {
                    "match" => m.refs.push((h.to_string(), true)),
                    "mismatch" => m.refs.push((h.to_string(), false)),
                    _ => {}
                }
            }
        } else if (name == "meta" || name.ends_with(":meta")) && get(&a, "name") == Some("fuzzy") {
            let c = get(&a, "content").unwrap_or("");
            let (rf, body) = match c.split_once(':') {
                Some((r, b)) if !r.contains('=') => (r.trim().to_string(), b),
                _ => (String::new(), c),
            };
            let (mut md, mut tp) = ((0, 0), (0, u32::MAX));
            for part in body.split(';') {
                if let Some((k, v)) = part.split_once('=') {
                    match k.trim() {
                        "maxDifference" => md = range(v).unwrap_or(md),
                        "totalPixels" => tp = range(v).unwrap_or(tp),
                        _ => {}
                    }
                }
            }
            m.fuzzy.rules.push((rf, md, tp));
        }
    }
    m
}

impl Fuzzy {
    /// 参照のファイル名に合う指定。なければ厳密（差 0・0 画素）
    fn for_ref(&self, rf: &str) -> ((u32, u32), (u32, u32)) {
        let base = rf.rsplit('/').next().unwrap_or(rf);
        let pick = self.rules.iter().find(|r| !r.0.is_empty() && (r.0 == base || r.0 == rf)).or_else(|| self.rules.iter().find(|r| r.0.is_empty()));
        match pick {
            Some(r) => (r.1, r.2),
            None => ((0, 0), (0, 0)),
        }
    }
}

fn excluded_dir(rel: &str) -> bool {
    rel.split('/').any(|c| matches!(c, "resources" | "common" | "support" | "tools" | ".git" | "reference" | "references" | "reftest" | "node_modules"))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if !excluded_dir(&rel) {
                walk(root, &p, out);
            }
        } else if ft.is_file() {
            out.push(rel);
        }
    }
}

fn discover(root: &Path, prefixes: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    // 先頭が合うディレクトリだけをたどる
    let top = ["css", "svg"];
    for t in top {
        if !prefixes.is_empty() && !prefixes.iter().any(|p| p.starts_with(t) || t.starts_with(p.as_str())) {
            continue;
        }
        walk(root, &root.join(t), &mut files);
    }
    let mut ids = Vec::new();
    for rel in files {
        if !prefixes.is_empty() && !prefixes.iter().any(|p| rel.starts_with(p.as_str())) {
            continue;
        }
        let name = rel.rsplit('/').next().unwrap();
        let ext = name.rsplit('.').next().unwrap_or("");
        if !matches!(ext, "html" | "htm" | "xht" | "xhtml" | "svg") || name.contains("-manual.") {
            continue;
        }
        // 参照そのもの（-ref。match を持つ連鎖の途中は別に数えない）
        if name.contains("-ref.") || name.contains("-notref.") || name.starts_with("ref-") {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(&rel)) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        if !text.contains("match") {
            continue;
        }
        if !read_meta(&text).refs.is_empty() {
            ids.push(rel);
        }
    }
    ids.sort();
    ids
}

// ---- ファイル・URL ----

fn pct_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    o
}

fn b64(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    out
}

/// ページ（ルートからの相対パス page）から見た href のファイルの中身
fn read_href(root: &Path, page: &str, href: &str) -> Option<Vec<u8>> {
    let href = href.trim();
    if let Some(d) = href.strip_prefix("data:") {
        let (head, body) = d.split_once(',')?;
        return Some(if head.ends_with(";base64") { b64(body) } else { pct_decode(body) });
    }
    let p = href.split(['?', '#']).next().unwrap_or("");
    let rel = resolve(page, p)?;
    std::fs::read(root.join(rel)).ok()
}

/// page のあるディレクトリから p をたどった、ルートからのパス
fn resolve(page: &str, p: &str) -> Option<String> {
    if p.contains("://") || p.starts_with("//") {
        return None;
    }
    let p = String::from_utf8_lossy(&pct_decode(p)).into_owned();
    let mut parts: Vec<&str> = if p.starts_with('/') { Vec::new() } else { page.split('/').collect::<Vec<_>>() };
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

// ---- 描く ----

struct Host {
    clock: Rc<Cell<f64>>,
    shared: Rc<RefCell<fakenet::Shared>>,
    root: PathBuf,
    lay: laytest::Lay,
    scrolls: Scrolls,
}

/// スクリプトが送った、要素のスクロールの位置（ページのスクロールは、まだ画像に映さない）
type Scrolls = Rc<RefCell<HashMap<engine::NodeId, (i32, i32)>>>;

impl Host {
    fn push(&self, at: f64, ev: fakenet::Ev) {
        let mut s = self.shared.borrow_mut();
        s.seq += 1;
        let n = s.seq;
        s.events.push((at, n, ev));
    }
}

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, _message: &str) {}
    fn now(&mut self) -> f64 {
        self.clock.get()
    }
    fn fetch(&mut self, id: u32, req: &web::net::NetRequest) {
        let t = self.clock.get() + 1.0;
        let url = &req.url;
        self.shared.borrow_mut().tainting.insert(id, web::net::tainting(req, url));
        let path = url.split_once("://").and_then(|(_, r)| r.split_once('/')).map(|x| x.1).unwrap_or("");
        let path = path.split(['?', '#']).next().unwrap_or("");
        let local = url.contains("web-platform.test") || url.contains("localhost");
        match std::fs::read(self.root.join(String::from_utf8_lossy(&pct_decode(path)).as_ref())) {
            Ok(b) if local => {
                let headers = vec![("content-type".to_string(), "text/javascript".to_string()), ("content-length".to_string(), b.len().to_string())];
                self.push(t, fakenet::Ev::Response { id, status: 200, text: "OK".into(), headers, url: url.clone() });
                for c in b.chunks(256 << 10) {
                    self.push(t, fakenet::Ev::Data { id, bytes: c.to_vec() });
                }
                self.push(t + 1.0, fakenet::Ev::Done { id, err: None });
            }
            _ => {
                let headers = vec![("content-type".to_string(), "text/plain".to_string())];
                self.push(t, fakenet::Ev::Response { id, status: 404, text: "Not Found".into(), headers, url: url.clone() });
                self.push(t + 1.0, fakenet::Ev::Done { id, err: None });
            }
        }
    }
    fn abort(&mut self, id: u32) {
        self.shared.borrow_mut().aborted.insert(id);
    }
    fn environment(&mut self) -> web::location::Environment {
        web::location::Environment { inner_width: W as f64, inner_height: H as f64, outer_width: W as f64, outer_height: H as f64, screen_width: W as f64, screen_height: H as f64, device_pixel_ratio: 1.0, scroll_x: self.lay.scroll().0, scroll_y: self.lay.scroll().1, dark: false, reduced_motion: false, language: "en-US".into() }
    }
    fn line_boxes(&mut self, doc: &engine::Document, node: engine::NodeId) -> Vec<[f64; 4]> {
        self.lay.line_boxes(doc, node)
    }
    fn layout_box(&mut self, doc: &engine::Document, node: engine::NodeId) -> Option<web::geometry::LayoutBox> {
        self.lay.layout_box(doc, node)
    }
    fn svg_shapes(&mut self, doc: &engine::Document, svg: engine::NodeId) -> Option<(std::rc::Rc<web::geometry::SvgShapes>, (f64, f64))> {
        self.lay.svg_shapes(doc, svg)
    }
    fn computed_style(&mut self, doc: &engine::Document, node: engine::NodeId, pseudo: &str, name: &str) -> String {
        self.lay.computed(doc, node, pseudo, name)
    }
    fn scroll_position(&mut self, doc: &engine::Document, node: Option<engine::NodeId>) -> (f64, f64) {
        self.lay.scroll_position(doc, node)
    }
    fn scroll_to(&mut self, doc: &engine::Document, node: Option<engine::NodeId>, x: f64, y: f64, _smooth: bool) -> (f64, f64) {
        self.lay.scroll_to(doc, node, x, y);
        let (x, y) = self.lay.scroll_position(doc, node);
        if let Some(node) = node {
            self.scrolls.borrow_mut().insert(node, (x as i32, y as i32));
        }
        (0.0, 0.0)
    }
    fn css_zoom(&mut self, doc: &engine::Document, node: engine::NodeId) -> f64 {
        self.lay.css_zoom(doc, node)
    }
}

fn waiting(doc: &engine::Document) -> bool {
    doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::HTML)).and_then(|n| doc.attr(n, engine::names::CLASS)).is_some_and(|c| c.split_ascii_whitespace().any(|x| x == WAIT_CLASS))
}

/// スクリプトを動かす。文書の中身が落ち着く（タイマーがなくなる、reftest-wait が外れる）まで仮想時間で進める
fn run_scripts(root: &Path, rel: &str, html: &[u8]) -> (Box<web::Page>, Box<i3engine_js::Vm>, Scrolls) {
    let clock = Rc::new(Cell::new(0.0));
    let shared = Rc::new(RefCell::new(fakenet::Shared::default()));
    let scrolls = Scrolls::default();
    let mut vm = i3engine_js::Vm::new(HEAP);
    let host = Host { clock: clock.clone(), shared: shared.clone(), root: root.to_path_buf(), lay: laytest::Lay::new(root, rel), scrolls: scrolls.clone() };
    let page = web::Page::new(&mut vm, parse_doc(rel, html), Box::new(host));
    web::Page::set_url(&mut vm, &format!("http://web-platform.test:8000/{}", rel));
    web::Page::start(&mut vm);
    let start = Instant::now();
    let limit = VIRT_MS;
    let mut rendered = false;
    loop {
        if clock.get() >= limit || start.elapsed() > Duration::from_secs(WALL_SECS) {
            break;
        }
        fakenet::run_due(&mut vm, &clock, &shared);
        web::Page::run_animation_frames(&mut vm);
        web::Page::run_timers(&mut vm);
        let a = web::Page::next_deadline(&vm);
        let b = fakenet::next_due(&shared);
        let t = match [a, b].into_iter().flatten().reduce(f64::min) {
            Some(t) => t,
            None if !rendered && waiting(&page.doc) => f64::INFINITY,
            None => break,
        };
        // TestRendered: 1 度描いた後に届く（WPT の reftest の決まり）
        if !rendered && waiting(&page.doc) && (t > clock.get() + 100.0 || clock.get() > 500.0) {
            rendered = true;
            web::Page::run_script(&mut vm, RENDERED, "reftest");
            continue;
        }
        // 待たなくてよいページは、1 秒先のタイマーまで見たら十分
        if !waiting(&page.doc) && t > clock.get() + 1000.0 {
            break;
        }
        clock.set(t.max(clock.get() + 1.0).min(limit));
    }
    (page, vm, scrolls)
}

fn load_sheets(root: &Path, rel: &str, doc: &engine::Document, sheets: &mut engine::css::StyleSheets) {
    use engine::css::{self, Origin, StyleSource};
    let trees: Vec<_> = std::iter::once(doc.root()).chain(doc.shadow_roots()).collect();
    for (scope, &tree) in trees.iter().enumerate() {
        for src in css::tree_sources(doc, tree) {
            let owner = src.node();
            let id = match src {
                StyleSource::Inline { node, media } => sheets.insert(None, &css::style_text(doc, node), Origin::Author, media),
                StyleSource::Link { href, media, .. } => {
                    let text = read_href(root, rel, href).map(|b| String::from_utf8_lossy(&b).into_owned());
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
            let text = read_href(root, rel, &url).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            sheets.add_import(id, &text);
        }
    }
}

/// OS にインストールされているフォントとして、WPT の Ahem を登録する（WPT の実行環境と同じ前提）
fn install_fonts(root: &Path, p: &mut Painter) {
    if let Ok(data) = std::fs::read(root.join("fonts/Ahem.ttf")) {
        p.install_font(&data);
    }
}

/// @font-face の規則。url() は、文書からたどったルートからのパス（/ から始まる）にする
fn font_faces(rel: &str, sheets: &engine::css::StyleSheets) -> Vec<engine::css::FontFaceRule> {
    use engine::css::FontSrc;
    let mut rules = sheets.font_face_rules();
    for r in &mut rules {
        for s in &mut r.src {
            if let FontSrc::Url { url, .. } = s {
                let u = url.trim();
                if !u.starts_with("data:") {
                    if let Some(p) = resolve(rel, u.split(['?', '#']).next().unwrap_or("")) {
                        *url = format!("/{p}");
                    }
                }
            }
        }
    }
    rules
}

fn fonts_for(p: &mut Painter) {
    let dir = font_dir();
    for _ in 0..32 {
        let Some(m) = p.missing() else { break };
        let Ok(data) = std::fs::read(dir.join(m.file().to_string())) else { break };
        if !p.add_font(data) {
            break;
        }
    }
}

/// 画像を読んで painter に渡す。大きさが分かって並べ直しが要るなら true
fn images_for(root: &Path, rel: &str, painter: &mut Painter) -> bool {
    let mut missing: Vec<String> = painter.missing_images().map(String::from).collect();
    // 置く所が大きくなった SVG は、描く大きさで描き直す
    missing.extend(painter.take_redo());
    let mut grew = false;
    for src in missing {
        let Some(bytes) = read_href(root, rel, &src) else { continue };
        let list = painter.page();
        let index = list.images.iter().position(|i| *i == src);
        let (mut fit, mut needs_size) = (None::<(u32, u32)>, false);
        for e in &list.entries {
            match e.item {
                Item::Image { rect, image, .. } | Item::Mask { rect, image, .. } if Some(image as usize) == index && rect.w > 0 && rect.h > 0 => {
                    let (w, h) = fit.unwrap_or((0, 0));
                    fit = Some((w.max(rect.w as u32), h.max(rect.h as u32)));
                }
                Item::ImageSize { image } if Some(image as usize) == index => needs_size = true,
                _ => {}
            }
        }
        if needs_size {
            fit = None;
        }
        if svg::is_svg(&bytes) {
            let Some(plan) = paint::vector::plan(&bytes, src.split_once('#').map_or("", |p| p.1), fit, 64, W as u32) else { continue };
            let mut added = painter.add_svg(&src, &bytes, &plan, 0xFF00_0000);
            if painter.missing().is_some() {
                fonts_for(painter);
                added = painter.add_svg(&src, &bytes, &plan, 0xFF00_0000);
            }
            grew |= added == Some(true) && needs_size;
            continue;
        }
        let Ok(i) = image::decode(&bytes, Some(fit.unwrap_or((W as u32, 16384)))) else { continue };
        let img = paint::Image { pixels: i.pixels, width: i.width, height: i.height, natural: (i.full_width, i.full_height), opaque: i.opaque };
        if painter.add_image(&src, img) && needs_size {
            grew = true;
        }
    }
    grew
}

struct Shot {
    px: Vec<u32>,
    err: Option<String>,
}

/// WPT のサーバーは .xht・.xhtml・.svg を XML の型で返すので、XML として読む（整形式でなければ空の文書）
fn parse_doc(rel: &str, bytes: &[u8]) -> engine::Document {
    if [".xht", ".xhtml", ".svg"].iter().any(|e| rel.ends_with(e)) {
        engine::parse_xml(bytes).unwrap_or_else(|| engine::parse(b""))
    } else {
        engine::parse_scripting(bytes)
    }
}

fn render(root: &Path, rel: &str) -> Result<Vec<u32>, String> {
    // about:blank は白紙
    if rel.ends_with("about:blank") {
        return Ok(vec![0x00FF_FFFF; W * H]);
    }
    let bytes = std::fs::read(root.join(rel)).map_err(|e| format!("read {rel}: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let scripted = text.contains("<script") || text.contains(":script");
    let owned;
    let (page_box, _vm);
    let mut scrolls = Scrolls::default();
    let doc: &engine::Document = if scripted {
        let (p, v, s) = run_scripts(root, rel, &bytes);
        page_box = p;
        _vm = v;
        scrolls = s;
        &page_box.doc
    } else {
        owned = parse_doc(rel, &bytes);
        &owned
    };
    use engine::css::{Env, States, StyleSheets};
    let env = Env { width: W as u32, height: H as u32, scale: 64, ..Env::default() };
    let mut sheets = StyleSheets::for_doc(doc);
    sheets.add("noscript { display: none !important }", engine::css::Origin::UserAgent, None);
    load_sheets(root, rel, doc, &mut sheets);
    let cascade = sheets.cascade(&env);
    let mut painter = Painter::new();
    install_fonts(root, &mut painter);
    painter.set_font_faces(font_faces(rel, &sheets));
    let mut styles = cascade.with_dims(&mut layout::font_dims(&mut painter.measure(), 64), |c| c.compute_moving(doc, &States::default(), 0.0, None));
    let mut layouter = Layouter::new();
    let viewport = Viewport { width: W as i32, height: H as i32, scale: 64 };
    for _ in 0..4 {
        for _ in 0..16 {
            layout::layout_styled(&mut layouter, &cascade, doc, &mut styles, &States::default(), viewport, &mut painter.measure());
            let mut again = false;
            if painter.missing().is_some() {
                fonts_for(&mut painter);
                again = true;
            }
            for url in painter.take_wanted_fonts() {
                let bytes = read_href(root, rel, &url);
                painter.font_loaded(&url, bytes.as_deref());
                again = true;
            }
            if again {
                // 読めたフォントで ch などが変わるので、スタイルを計算し直す
                if styles.uses_font_units() {
                    styles = cascade.with_dims(&mut layout::font_dims(&mut painter.measure(), 64), |c| c.compute_moving(doc, &States::default(), 0.0, None));
                }
                layouter.reset();
            } else {
                break;
            }
        }
        let mut moved = false;
        for (&node, &at) in scrolls.borrow().iter() {
            moved |= layouter.scroll_node(node, at);
        }
        if moved {
            layout::layout_styled(&mut layouter, &cascade, doc, &mut styles, &States::default(), viewport, &mut painter.measure());
        }
        let list = layouter.list().cloned().unwrap_or_default();
        painter.set_page(list);
        fonts_for(&mut painter);
        let grew = images_for(root, rel, &mut painter);
        // SVG の文字だけが使う Web フォント
        let wanted = painter.take_wanted_fonts();
        for url in &wanted {
            let bytes = read_href(root, rel, url);
            painter.font_loaded(url, bytes.as_deref());
        }
        if !grew && wanted.is_empty() {
            break;
        }
        layouter.reset();
    }
    let mut px = vec![0x00FF_FFFFu32; W * H];
    painter.draw(&mut px, W, Rect { x: 0, y: 0, w: W as i32, h: H as i32 }, (0, 0), None);
    for p in px.iter_mut() {
        *p &= 0x00FF_FFFF;
    }
    Ok(px)
}

// ---- 比べる ----

fn diff(a: &[u32], b: &[u32]) -> (u32, u32) {
    let (mut max, mut n) = (0u32, 0u32);
    for (x, y) in a.iter().zip(b) {
        if x != y {
            n += 1;
            for s in [0, 8, 16] {
                let d = ((x >> s) & 255).abs_diff((y >> s) & 255);
                max = max.max(d);
            }
        }
    }
    (max, n)
}

struct Verdict {
    status: &'static str,
    msg: String,
    blank: bool,
}

struct Ctx<'a> {
    root: &'a Path,
    cache: &'a mut HashMap<String, Result<Rc<Vec<u32>>, String>>,
    png: Option<&'a Path>,
}

impl Ctx<'_> {
    fn shot(&mut self, rel: &str) -> Result<Rc<Vec<u32>>, String> {
        if let Some(r) = self.cache.get(rel) {
            return r.clone();
        }
        if self.cache.len() > 24 {
            self.cache.clear();
        }
        let r = render(self.root, rel).map(Rc::new);
        self.cache.insert(rel.to_string(), r.clone());
        r
    }

    /// rel（テストか参照）が、自分の参照すべてのうちどれかの連鎖に合うか。Err は描けなかった
    fn passes(&mut self, rel: &str, depth: usize, fuzzy_from: Option<&Fuzzy>) -> Result<(bool, String), String> {
        let text = std::fs::read(self.root.join(rel)).map_err(|e| format!("read {rel}: {e}"))?;
        let meta = read_meta(&String::from_utf8_lossy(&text));
        let fuzzy = fuzzy_from.cloned().unwrap_or_else(|| meta.fuzzy.clone());
        if meta.refs.is_empty() {
            return Ok((true, String::new()));
        }
        let me = self.shot(rel)?;
        let mut last = String::new();
        let mut err = None;
        for (href, is_match) in &meta.refs {
            let Some(rf) = resolve(rel, href.split(['?', '#']).next().unwrap_or("")) else { continue };
            let other = match self.shot(&rf) {
                Ok(o) => o,
                Err(e) => {
                    err = Some(e);
                    continue;
                }
            };
            let (maxd, n) = diff(&me, &other);
            let (md, tp) = fuzzy.for_ref(&rf);
            let same = (md.0..=md.1).contains(&maxd) && (tp.0..=tp.1).contains(&n) || (maxd == 0 && n == 0);
            if let Some(dir) = self.png {
                if depth == 0 {
                    let stem = rel.replace('/', "_");
                    let _ = write_png(&dir.join(format!("{stem}.test.png")), &me);
                    let _ = write_png(&dir.join(format!("{stem}.ref.png")), &other);
                }
            }
            let ok = if *is_match { same } else { !(maxd == 0 && n == 0) };
            if !ok {
                last = format!("{} {} (maxDiff {}, {} px)", if *is_match { "match" } else { "mismatch" }, rf, maxd, n);
                continue;
            }
            // 参照が自分の参照を持つなら、それも合うこと
            if depth < 4 && *is_match {
                match self.passes(&rf, depth + 1, None) {
                    Ok((true, _)) => return Ok((true, String::new())),
                    Ok((false, m)) => last = m,
                    Err(e) => err = Some(e),
                }
            } else {
                return Ok((true, String::new()));
            }
        }
        match err {
            Some(e) if last.is_empty() => Err(e),
            _ => Ok((false, last)),
        }
    }
}

fn run_one(root: &Path, id: &str, cache: &mut HashMap<String, Result<Rc<Vec<u32>>, String>>, png: Option<&Path>) -> Verdict {
    let mut c = Ctx { root, cache, png };
    match c.passes(id, 0, None) {
        Ok((true, _)) => {
            let blank = c.shot(id).map(|s| s.iter().all(|p| *p == s[0])).unwrap_or(false);
            Verdict { status: if blank { "PASSBLANK" } else { "PASS" }, msg: String::new(), blank }
        }
        Ok((false, m)) => Verdict { status: "FAIL", msg: m, blank: false },
        Err(e) => Verdict { status: "ERROR", msg: e, blank: false },
    }
}

// ---- PNG（非圧縮） ----

fn crc32(data: &[u8], mut c: u32) -> u32 {
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    c
}

fn write_png(path: &Path, px: &[u32]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((W * 3 + 1) * H);
    for y in 0..H {
        raw.push(0);
        for x in 0..W {
            let p = px[y * W + x];
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&(b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let c = !crc32(data, crc32(kind, !0));
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(W as u32).to_be_bytes());
    ihdr.extend_from_slice(&(H as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out)
}

// ---- 子 ----

fn child_main() {
    let root = wpt_root();
    let png = std::env::var("REFTEST_PNG").ok().map(PathBuf::from);
    let mut cache = HashMap::new();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut n = 0usize;
    for line in stdin.lock().lines() {
        let Ok(id) = line else { break };
        if id.is_empty() {
            continue;
        }
        let v = run_one(&root, &id, &mut cache, png.as_deref());
        n += 1;
        let _ = writeln!(stdout, "{}{}\t{}\t{}", TAG, v.status, id, v.msg.replace(['\t', '\n'], " "));
        let _ = stdout.flush();
        let _ = n;
    }
}

// ---- 親 ----

struct Res {
    id: String,
    status: String,
    msg: String,
}

struct Worker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    done: usize,
}

fn spawn_worker(png: &Option<PathBuf>) -> Worker {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.arg("--child").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    if let Some(p) = png {
        cmd.env("REFTEST_PNG", p);
    }
    let mut child = cmd.spawn().expect("spawn child");
    let stdin = child.stdin.take().unwrap();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(r) = l.strip_prefix(TAG) {
                if tx.send(r.to_string()).is_err() {
                    break;
                }
            }
        }
    });
    let stderr = Arc::new(Mutex::new(VecDeque::new()));
    let keep = stderr.clone();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            let mut k = keep.lock().unwrap();
            k.push_back(l);
            if k.len() > 6 {
                k.pop_front();
            }
        }
    });
    Worker { child, stdin, rx, stderr, done: 0 }
}

fn kill_worker(mut w: Worker) -> String {
    let _ = w.child.kill();
    let _ = w.child.wait();
    std::thread::sleep(Duration::from_millis(20));
    let k = w.stderr.lock().unwrap();
    let line = k.iter().find(|l| l.contains("panicked")).or(k.iter().rev().find(|l| !l.trim().is_empty())).cloned().unwrap_or_default();
    line.chars().take(200).collect()
}

fn run_all(ids: Vec<String>, jobs: usize, png: Option<PathBuf>) -> Vec<Res> {
    let total = ids.len();
    let queue = Arc::new(Mutex::new(ids.into_iter().collect::<VecDeque<_>>()));
    let results = Arc::new(Mutex::new(Vec::<Res>::new()));
    let start = Instant::now();
    let mut hs = Vec::new();
    for _ in 0..jobs {
        let (queue, results, png) = (queue.clone(), results.clone(), png.clone());
        hs.push(std::thread::spawn(move || {
            let mut w: Option<Worker> = None;
            loop {
                let Some(id) = queue.lock().unwrap().pop_front() else { break };
                let wk = w.get_or_insert_with(|| spawn_worker(&png));
                let sent = writeln!(wk.stdin, "{}", id).and_then(|_| wk.stdin.flush());
                let reply = match sent {
                    Ok(()) => wk.rx.recv_timeout(Duration::from_secs(KILL_SECS)),
                    Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
                };
                let res = match reply {
                    Ok(l) => {
                        let mut p = l.splitn(3, '\t');
                        let st = p.next().unwrap_or("ERROR").to_string();
                        p.next();
                        let msg = p.next().unwrap_or("").to_string();
                        wk.done += 1;
                        if wk.done >= RECYCLE {
                            kill_worker(w.take().unwrap());
                        }
                        Res { id, status: st, msg }
                    }
                    Err(_) => {
                        let dead = wk.child.try_wait().ok().flatten().is_some() || matches!(wk.rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
                        let why = kill_worker(w.take().unwrap());
                        if dead { Res { id, status: "CRASH".into(), msg: why } } else { Res { id, status: "TIMEOUT".into(), msg: "hang (killed)".into() } }
                    }
                };
                let mut r = results.lock().unwrap();
                r.push(res);
                if r.len() % 500 == 0 {
                    eprintln!("[reftest] {}/{} {:.0}s", r.len(), total, start.elapsed().as_secs_f64());
                }
            }
            if let Some(w) = w {
                drop(w.stdin);
                let mut c = w.child;
                let _ = c.wait();
            }
        }));
    }
    for h in hs {
        let _ = h.join();
    }
    let mut r = Arc::try_unwrap(results).ok().unwrap().into_inner().unwrap();
    r.sort_by(|a, b| a.id.cmp(&b.id));
    r
}

fn rank(s: &str) -> u8 {
    match s {
        "PASS" | "PASSBLANK" => 0,
        "FAIL" => 1,
        "ERROR" => 2,
        "TIMEOUT" => 3,
        _ => 4,
    }
}

fn dir_of(id: &str) -> String {
    let c: Vec<&str> = id.split('/').collect();
    let n = if c[0] == "css" && c.get(1) == Some(&"CSS2") { 3 } else { 2 };
    c[..n.min(c.len() - 1).max(1)].join("/")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--child") {
        return child_main();
    }
    let (mut compare, mut update, mut no_write, mut verbose) = (false, false, false, false);
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut png: Option<PathBuf> = None;
    let mut prefixes: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--compare" => compare = true,
            "--update" => update = true,
            "--no-write" => no_write = true,
            "-v" => verbose = true,
            "-j" => jobs = it.next().and_then(|s| s.parse().ok()).unwrap_or(jobs),
            "--png" => {
                png = it.next().map(PathBuf::from);
                if let Some(p) = &png {
                    let _ = std::fs::create_dir_all(p);
                }
            }
            p => prefixes.push(p.trim_start_matches("./").trim_start_matches('/').to_string()),
        }
    }
    let root = wpt_root();
    if !root.is_dir() {
        eprintln!("WPT がない: {}（tools/fetch-wpt.sh）", root.display());
        std::process::exit(2);
    }
    let ids = discover(&root, &prefixes);
    eprintln!("[reftest] {} tests, {} jobs", ids.len(), jobs);
    let t0 = Instant::now();
    let results = run_all(ids, jobs, png);
    let wall = t0.elapsed().as_secs_f64();

    let base_path = manifest().join("tests/reftest/results.txt");
    let base: BTreeMap<String, String> = std::fs::read_to_string(&base_path).unwrap_or_default().lines().filter_map(|l| l.rsplit_once(' ')).map(|(i, s)| (i.to_string(), s.to_string())).collect();
    if (!compare || update) && !no_write {
        let mut lines: BTreeMap<String, String> = BTreeMap::new();
        for (id, s) in &base {
            if !prefixes.is_empty() && !prefixes.iter().any(|p| id.starts_with(p.as_str())) {
                lines.insert(id.clone(), format!("{} {}", id, s));
            }
        }
        for r in &results {
            lines.insert(r.id.clone(), format!("{} {}", r.id, r.status));
        }
        let _ = std::fs::create_dir_all(base_path.parent().unwrap());
        let mut text = lines.into_values().collect::<Vec<_>>().join("\n");
        text.push('\n');
        std::fs::write(&base_path, text).expect("write results.txt");
    }
    if !no_write {
        let d: String = results.iter().map(|r| format!("{} {} {}\n", r.id, r.status, r.msg)).collect();
        let dp = manifest().join("../../target/reftest-details.txt");
        let _ = std::fs::create_dir_all(dp.parent().unwrap());
        let _ = std::fs::write(dp, d);
    }
    if verbose {
        for r in &results {
            println!("{} {} {}", r.id, r.status, r.msg);
        }
    }
    #[derive(Default)]
    struct Sum {
        n: usize,
        pass: usize,
        blank: usize,
        fail: usize,
        error: usize,
        tmo: usize,
        crash: usize,
    }
    let mut by: BTreeMap<String, Sum> = BTreeMap::new();
    let mut all = Sum::default();
    for r in &results {
        for s in [by.entry(dir_of(&r.id)).or_default(), &mut all] {
            s.n += 1;
            match r.status.as_str() {
                "PASS" => s.pass += 1,
                "PASSBLANK" => {
                    s.pass += 1;
                    s.blank += 1;
                }
                "FAIL" => s.fail += 1,
                "ERROR" => s.error += 1,
                "TIMEOUT" => s.tmo += 1,
                _ => s.crash += 1,
            }
        }
    }
    println!("{:<34} {:>6} {:>6} {:>6} {:>6} {:>6} {:>5} {:>5} {:>6}", "dir", "tests", "pass", "pass%", "blank", "FAIL", "ERR", "TMO", "CRASH");
    let row = |k: &str, s: &Sum| println!("{:<34} {:>6} {:>6} {:>5.1}% {:>6} {:>6} {:>5} {:>5} {:>6}", k, s.n, s.pass, s.pass as f64 * 100.0 / s.n.max(1) as f64, s.blank, s.fail, s.error, s.tmo, s.crash);
    for (k, s) in &by {
        row(k, s);
    }
    row("TOTAL", &all);
    println!("wall {:.1}s  (blank = 描いたものが 1 色だけで通ったもの。含めて pass に数える)", wall);

    if compare {
        let (mut reg, mut imp) = (Vec::new(), Vec::new());
        for r in &results {
            let Some(bs) = base.get(&r.id) else {
                imp.push(format!("{} (new) {}", r.id, r.status));
                continue;
            };
            let line = format!("{} {} -> {}", r.id, bs, r.status);
            if rank(&r.status) > rank(bs) && rank(bs) == 0 {
                reg.push(line);
            } else if rank(&r.status) == 0 && rank(bs) > 0 {
                imp.push(line);
            }
        }
        println!("\nimprovements: {}", imp.len());
        for l in imp.iter().take(50) {
            println!("  + {}", l);
        }
        println!("regressions: {}", reg.len());
        for l in &reg {
            println!("  - {}", l);
        }
        if !reg.is_empty() {
            std::process::exit(1);
        }
    }
}
