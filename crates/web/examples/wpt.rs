//! web-platform-tests (testharness) を Kingy のエンジンで流して、通った数を数える
//! cargo run --profile fast --example wpt -- [パスの先頭 ...] [--all] [--compare] [--update] [--no-write] [-v] [-j N]
//! - WPT は testdata/wpt（tools/fetch-wpt.sh で取る。WPT_ROOT で差し替え可）
//! - 親が子プロセス（--child）を N 個動かし、テストを 1 件ずつ stdin で渡して結果を stdout で受ける。
//!   子が死んだら（panic = abort）CRASH にして子を立て直す
//! - 結果: tests/wpt/results.txt（基準）、<ワークスペース>/target/wpt-details.jsonl（失敗の中身）
//! - SLOW_SECS 秒以上かかったテストは tests/wpt/slow.txt に残し、次から飛ばす（--all か id をそのまま指定すると流す）
#![allow(dead_code)]
#[path = "../tests/common/fakenet.rs"]
mod fakenet;
#[path = "../tests/common/laytest.rs"]
mod laytest;
#[path = "../tests/common/wptserve.rs"]
mod wptserve;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const HEAP: usize = 64 << 20;
/// 子の中での実時間の上限（秒）。long のテストは 2 倍
const WALL_SECS: u64 = 10;
/// 仮想時間の上限（ミリ秒）。testharness 自身のタイムアウトが先に鳴るよう 1 秒の余裕を足す
const VIRT_MS: f64 = 10_000.0;
const VIRT_LONG_MS: f64 = 60_000.0;
const SLACK_MS: f64 = 1_000.0;
/// 子が返事をしないときに親が殺すまでの秒数
const KILL_SECS: u64 = 26;
/// これ以上かかったテストを slow.txt に入れる
const SLOW_SECS: f64 = 3.0;
/// 子を作り直すテスト数（リークの蓄積を避ける）
const RECYCLE: usize = 400;
const MARKER: &str = "@@WPT-RESULT@@";
const INPUT_MARKER: &str = "@@WPT-INPUT@@";
const RESULT_TAG: &str = "@@R@@ ";

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn wpt_root() -> PathBuf {
    std::env::var("WPT_ROOT").map(PathBuf::from).unwrap_or_else(|_| manifest().join("testdata/wpt"))
}

// ---- 小さな JSON ----

#[derive(Clone, Debug)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(v) => v.iter().find(|e| e.0 == k).map(|e| &e.1),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => &[],
        }
    }
}

struct JP<'a> {
    s: &'a [u8],
    i: usize,
}

impl JP<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn value(&mut self) -> Option<J> {
        self.ws();
        match *self.s.get(self.i)? {
            b'n' => self.lit("null", J::Null),
            b't' => self.lit("true", J::Bool(true)),
            b'f' => self.lit("false", J::Bool(false)),
            b'"' => self.string().map(J::Str),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    if *self.s.get(self.i)? == b']' {
                        self.i += 1;
                        return Some(J::Arr(v));
                    }
                    v.push(self.value()?);
                    self.ws();
                    if *self.s.get(self.i)? == b',' {
                        self.i += 1;
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    if *self.s.get(self.i)? == b'}' {
                        self.i += 1;
                        return Some(J::Obj(v));
                    }
                    let k = self.string()?;
                    self.ws();
                    if *self.s.get(self.i)? != b':' {
                        return None;
                    }
                    self.i += 1;
                    v.push((k, self.value()?));
                    self.ws();
                    if *self.s.get(self.i)? == b',' {
                        self.i += 1;
                    }
                }
            }
            _ => {
                let st = self.i;
                while self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
    fn lit(&mut self, w: &str, v: J) -> Option<J> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Some(v)
        } else {
            None
        }
    }
    fn hex4(&mut self) -> Option<u32> {
        let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }
    fn string(&mut self) -> Option<String> {
        if *self.s.get(self.i)? != b'"' {
            return None;
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    let ch = match e {
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let mut u = self.hex4()?;
                            if (0xd800..0xdc00).contains(&u) && self.s[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                u = 0x10000 + ((u - 0xd800) << 10) + (lo.wrapping_sub(0xdc00) & 0x3ff);
                            }
                            // 対になっていないサロゲートは置き換え文字に
                            char::from_u32(u).unwrap_or('\u{fffd}')
                        }
                        o => o as char,
                    };
                    let mut b = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                }
                c => out.push(c),
            }
        }
    }
}

fn parse_json(s: &str) -> Option<J> {
    JP { s: s.as_bytes(), i: 0 }.value()
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

// ---- テストの見つけ方 ----

/// text の中の `<tag ...>` を（`>` まで）小文字にして順に返す
fn tags(text: &str, tag: &str) -> Vec<String> {
    let low = text.to_ascii_lowercase();
    let mut v = Vec::new();
    let mut at = 0;
    while let Some(p) = low[at..].find(tag) {
        let st = at + p;
        let end = low[st..].find('>').map_or(low.len(), |e| st + e);
        v.push(low[st..end].to_string());
        at = end.max(st + tag.len());
    }
    v
}

fn attr_flat(tag: &str) -> String {
    tag.chars().filter(|c| !matches!(c, '"' | '\'' | ' ')).collect()
}

fn is_reftest(text: &str) -> bool {
    tags(text, "<link").iter().any(|t| {
        let f = attr_flat(t);
        f.contains("rel=match") || f.contains("rel=mismatch")
    })
}

fn html_long(text: &str) -> bool {
    tags(text, "<meta").iter().any(|t| {
        let f = attr_flat(t);
        f.contains("name=timeout") && f.contains("content=long")
    })
}

/// `<meta name="variant" content="?x">`（元の大文字小文字のまま）
fn html_variants(text: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut at = 0;
    let low = text.to_ascii_lowercase();
    while let Some(p) = low[at..].find("<meta") {
        let st = at + p;
        let end = low[st..].find('>').map_or(low.len(), |e| st + e);
        let seg = &text[st..end];
        let l = &low[st..end];
        if attr_flat(l).contains("name=variant") {
            if let Some(c) = l.find("content=") {
                let rest = &seg[c + 8..];
                let q = rest.chars().next().unwrap_or(' ');
                let val = if q == '"' || q == '\'' { rest[1..].split(q).next().unwrap_or("") } else { rest.split_whitespace().next().unwrap_or("") };
                v.push(val.to_string());
            }
        }
        at = end.max(st + 5);
    }
    v
}

/// `// META: key=value` を先頭から読む（wptserve と同じく、合わない行で止まる）
fn js_meta(text: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for line in text.lines() {
        let l = line.trim_start();
        let Some(r) = l.strip_prefix("//") else { break };
        let Some(r) = r.trim_start().strip_prefix("META:") else { break };
        let Some((k, val)) = r.trim_start().split_once('=') else { break };
        v.push((k.trim().to_string(), val.trim().to_string()));
    }
    v
}

fn excluded_dir(rel: &str) -> bool {
    rel.split('/').any(|c| matches!(c, "resources" | "common" | "support" | "tools" | ".git" | "node_modules"))
}

/// .any.js が window で動くか
fn any_runs_in_window(meta: &[(String, String)]) -> bool {
    let toks: Vec<&str> = meta.iter().filter(|m| m.0 == "global").flat_map(|m| m.1.split(',')).map(str::trim).collect();
    toks.contains(&"window") || !toks.contains(&"!default")
}

/// paths（指定されたパスの先頭。空なら全部）に合うファイルだけを集める。合う見込みのないディレクトリには入らない
fn walk(root: &Path, dir: &Path, paths: &[&str], out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let d = format!("{}/", rel);
            let wanted = paths.is_empty() || paths.iter().any(|p| d.starts_with(p) || p.starts_with(d.as_str()));
            if wanted && !excluded_dir(&rel) {
                walk(root, &p, paths, out);
            }
        } else if ft.is_file() && (paths.is_empty() || paths.iter().any(|p| rel.starts_with(p))) {
            out.push(rel);
        }
    }
}

/// 走らせるテストの id（`path` か `path?variant`）を集める。prefixes があれば、それで始まるものだけ
fn discover(root: &Path, prefixes: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    // variant（`?` 以降）はファイルの中身から決まるので、パスの部分だけでたどる
    let paths: Vec<&str> = prefixes.iter().map(|p| p.split('?').next().unwrap()).collect();
    walk(root, root, &paths, &mut files);
    let mut ids = Vec::new();
    for rel in files {
        let name = rel.rsplit('/').next().unwrap();
        if name.contains("-manual.") {
            continue;
        }
        let is_html = name.ends_with(".html") || name.ends_with(".htm");
        let is_js = name.ends_with(".any.js") || name.ends_with(".window.js");
        if !is_html && !is_js {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(&rel)) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let variants = if is_html {
            if !text.contains("resources/testharness.js") || is_reftest(&text) {
                continue;
            }
            html_variants(&text)
        } else {
            let meta = js_meta(&text);
            if name.ends_with(".any.js") && !any_runs_in_window(&meta) {
                continue;
            }
            meta.iter().filter(|m| m.0 == "variant").map(|m| m.1.clone()).collect()
        };
        let none = variants.is_empty();
        // HTTP/2 と HTTP/3 の上の WebSocket。模擬のサーバーが話せない
        let variants = variants.into_iter().filter(|v| !v.contains("wpt_flags=h2") && !v.contains("wpt_flags=websocket-h3"));
        if none {
            ids.push(rel);
        } else {
            for v in variants {
                ids.push(format!("{}{}", rel, v));
            }
        }
    }
    if !prefixes.is_empty() {
        ids.retain(|i| prefixes.iter().any(|p| i.starts_with(p.as_str())));
    }
    ids.sort();
    ids.dedup();
    ids
}

// ---- テストの HTML ----

/// .any.js / .window.js から、wptserve と同じ形の HTML を作る。戻りは (HTML, timeout=long か)
fn synth_js(root: &Path, js_rel: &str) -> Option<(String, bool)> {
    let text = std::fs::read_to_string(root.join(js_rel)).ok()?;
    let meta = js_meta(&text);
    let dir = js_rel.rsplit_once('/').map_or("", |d| d.0);
    let long = meta.iter().any(|m| m.0 == "timeout" && m.1 == "long");
    let mut h = String::from("<!doctype html>\n<meta charset=utf-8>\n");
    if let Some(t) = meta.iter().find(|m| m.0 == "title") {
        h.push_str(&format!("<title>{}</title>\n", t.1.replace('<', "&lt;")));
    }
    if long {
        h.push_str("<meta name=\"timeout\" content=\"long\">\n");
    }
    h.push_str("<script src=\"/resources/testharness.js\"></script>\n<script src=\"/resources/testharnessreport.js\"></script>\n");
    h.push_str("<script>self.GLOBAL = {isWindow: function() { return true; }, isWorker: function() { return false; }, isShadowRealm: function() { return false; }};</script>\n<div id=log></div>\n");
    for m in meta.iter().filter(|m| m.0 == "script") {
        let src = if m.1.starts_with('/') { m.1.clone() } else if dir.is_empty() { format!("/{}", m.1) } else { format!("/{}/{}", dir, m.1) };
        h.push_str(&format!("<script src=\"{}\"></script>\n", src));
    }
    h.push_str(&format!("<script src=\"/{}\"></script>\n", js_rel));
    Some((h, long))
}

/// id から (HTML, ページの URL のパス部分, timeout=long か)
fn load_test(root: &Path, id: &str) -> Option<(Vec<u8>, String, bool)> {
    let cut = id.find(['?', '#']).unwrap_or(id.len());
    let (path, variant) = id.split_at(cut);
    if path.ends_with(".any.js") || path.ends_with(".window.js") {
        let (h, long) = synth_js(root, path)?;
        let url = format!("/{}.html{}", path.strip_suffix(".js").unwrap(), variant);
        Some((h.into_bytes(), url, long))
    } else {
        let b = std::fs::read(root.join(path)).ok()?;
        let long = html_long(&String::from_utf8_lossy(&b));
        Some((b, format!("/{}{}", path, variant), long))
    }
}

// ---- 結果を出すスクリプトと、テストドライバーの代わり ----

const REPORT_JS: &str = r#"
setup({output: false});
add_completion_callback(function(tests, status) {
  console.log("@@WPT-RESULT@@" + JSON.stringify({
    status: status.status,
    message: status.message === undefined ? null : status.message,
    tests: tests.map(function(t) { return {n: t.name, s: t.status, m: t.message === undefined ? null : t.message}; })
  }));
});
"#;

const TESTDRIVER_JS: &str = r#"
(function() {
  var els = [], pending = {}, nid = 1;
  Object.defineProperty(window, "__td_els", {value: els});
  Object.defineProperty(window, "__td_done", {value: function(id, err) {
    var p = pending[id];
    delete pending[id];
    if (!p) return;
    if (err) p.rej(new Error(err)); else p.res();
  }});
  function ref(e) {
    var i = els.indexOf(e);
    if (i < 0) { i = els.length; els.push(e); }
    return i;
  }
  function req(kind, data) {
    return new Promise(function(res, rej) {
      var id = nid++;
      pending[id] = {res: res, rej: rej};
      data.id = id;
      data.kind = kind;
      console.log("@@WPT-INPUT@@" + JSON.stringify(data));
    });
  }
  function no(name) { return function() { return Promise.reject(new Error("testdriver: " + name + " is not supported")); }; }
  function conv(a) {
    return a.map(function(src) {
      var o = {};
      for (var k in src) o[k] = src[k];
      o.actions = src.actions.map(function(x) {
        var y = {};
        for (var k in x) y[k] = x[k];
        if (y.origin && typeof y.origin === "object") y.origin = {el: ref(y.origin)};
        return y;
      });
      return o;
    });
  }
  window.test_driver = {
    click: function(el) {
      if (!el || !el.isConnected) return Promise.reject(new Error("no such element"));
      return req("click", {el: ref(el)});
    },
    send_keys: function(el, keys) {
      if (!el || !el.isConnected) return Promise.reject(new Error("no such element"));
      return req("keys", {el: ref(el), keys: String(keys)});
    },
    action_sequence: function(actions) { return req("actions", {actions: conv(actions)}); },
    bless: function(name, fn) { return fn ? fn() : undefined; },
    set_test_context: function() {}, message_test: no("message_test"),
    set_permission: no("set_permission"), get_virtual_sensor_information: no("get_virtual_sensor_information")
  };
  window.test_driver_internal = {};
})();
"#;

fn pct_decode(s: &str) -> String {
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
    String::from_utf8_lossy(&o).into_owned()
}


// ---- testdriver の入力（click・send_keys・action_sequence）をエンジンの入口に入れる ----

#[derive(Default)]
struct Input {
    mods: web::host::Mods,
    /// 押しているキー
    keys: Vec<String>,
    /// ポインタの位置と、乗っている要素
    at: (f64, f64),
    target: Option<engine::NodeId>,
    buttons: Vec<i32>,
}

/// WebDriver のキー（私用領域の文字）→ (key, code, keyCode, location)
fn key_info(c: char) -> (String, String, i32, i32) {
    let s = |k: &str, code: &str, kc: i32, loc: i32| (k.to_string(), code.to_string(), kc, loc);
    match c as u32 {
        0xE003 => s("Backspace", "Backspace", 8, 0),
        0xE004 => s("Tab", "Tab", 9, 0),
        0xE005 => s("Clear", "", 12, 0),
        0xE006 => s("Enter", "Enter", 13, 0),
        0xE007 => s("Enter", "NumpadEnter", 13, 3),
        0xE008 => s("Shift", "ShiftLeft", 16, 1),
        0xE009 => s("Control", "ControlLeft", 17, 1),
        0xE00A => s("Alt", "AltLeft", 18, 1),
        0xE00B => s("Pause", "Pause", 19, 0),
        0xE00C => s("Escape", "Escape", 27, 0),
        0xE00D => s(" ", "Space", 32, 0),
        0xE00E => s("PageUp", "PageUp", 33, 0),
        0xE00F => s("PageDown", "PageDown", 34, 0),
        0xE010 => s("End", "End", 35, 0),
        0xE011 => s("Home", "Home", 36, 0),
        0xE012 => s("ArrowLeft", "ArrowLeft", 37, 0),
        0xE013 => s("ArrowUp", "ArrowUp", 38, 0),
        0xE014 => s("ArrowRight", "ArrowRight", 39, 0),
        0xE015 => s("ArrowDown", "ArrowDown", 40, 0),
        0xE016 => s("Insert", "Insert", 45, 0),
        0xE017 => s("Delete", "Delete", 46, 0),
        0xE03D => s("Meta", "MetaLeft", 91, 1),
        0xE050 => s("Shift", "ShiftRight", 16, 2),
        0xE051 => s("Control", "ControlRight", 17, 2),
        0xE052 => s("Alt", "AltRight", 18, 2),
        0xE053 => s("Meta", "MetaRight", 91, 2),
        n @ 0xE031..=0xE03C => {
            let f = n - 0xE030;
            (format!("F{f}"), format!("F{f}"), 111 + f as i32, 0)
        }
        n @ 0xE01A..=0xE023 => {
            let d = n - 0xE01A;
            (d.to_string(), format!("Numpad{d}"), 96 + d as i32, 3)
        }
        0xE018 => s(";", "Semicolon", 186, 0),
        0xE019 => s("=", "Equal", 187, 0),
        0xE024 => s("*", "NumpadMultiply", 106, 3),
        0xE025 => s("+", "NumpadAdd", 107, 3),
        0xE026 => s(",", "NumpadComma", 188, 3),
        0xE027 => s("-", "NumpadSubtract", 109, 3),
        0xE028 => s(".", "NumpadDecimal", 110, 3),
        0xE029 => s("/", "NumpadDivide", 111, 3),
        _ => {
            let c = if c == '\r' || c == '\n' { return s("Enter", "Enter", 13, 0) } else { c };
            let key = c.to_string();
            let (code, kc) = match c {
                'a'..='z' | 'A'..='Z' => (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as i32),
                '0'..='9' => (format!("Digit{c}"), c as i32),
                ' ' => ("Space".into(), 32),
                ',' => ("Comma".into(), 188),
                '.' => ("Period".into(), 190),
                '/' => ("Slash".into(), 191),
                ';' => ("Semicolon".into(), 186),
                '\'' => ("Quote".into(), 222),
                '-' => ("Minus".into(), 189),
                '=' => ("Equal".into(), 187),
                _ => (String::new(), c as i32),
            };
            (key, code, kc, 0)
        }
    }
}

fn element_at(vm: &mut i3engine_js::Vm, idx: f64) -> Option<engine::NodeId> {
    let g = vm.global;
    let k = vm.key_from_str("__td_els");
    let arr = vm.get(g, k, g).ok()?;
    let ik = vm.key_from_str(&format!("{}", idx as u32));
    let v = vm.get(arr, ik, arr).ok()?;
    web::binding::node_of(vm, v)
}

impl Input {
    /// 溜まった依頼を処理して、結果の Promise を解く。1 件でも処理したら true
    fn process(&mut self, vm: &mut i3engine_js::Vm, st: &St) -> bool {
        let reqs: Vec<String> = st.inputs.borrow_mut().drain(..).collect();
        let any = !reqs.is_empty();
        for r in reqs {
            let Some(j) = parse_json(&r) else { continue };
            let id = j.get("id").and_then(J::num).unwrap_or(0.0) as u32;
            let err = self.run(vm, &j);
            let script = match err {
                None => format!("__td_done({id})"),
                Some(e) => format!("__td_done({id}, {})", jstr(&e)),
            };
            web::Page::run_script(vm, &script, "testdriver");
        }
        any
    }

    fn run(&mut self, vm: &mut i3engine_js::Vm, j: &J) -> Option<String> {
        match j.get("kind").and_then(J::str).unwrap_or("") {
            "click" => {
                let el = element_at(vm, j.get("el").and_then(J::num)?)?;
                let c = center(vm, el);
                let (x, y) = c.unwrap_or((0.0, 0.0));
                let target = if c.is_some() { { let h = hit(vm, x, y); top_layer_hit(vm, el, h) } } else { el };
                self.pointer_move(vm, target, x, y);
                self.pointer_down(vm, 0);
                self.pointer_up(vm, 0);
                None
            }
            "keys" => {
                let el = element_at(vm, j.get("el").and_then(J::num)?)?;
                web::host::focus_element(vm, el);
                let keys = j.get("keys").and_then(J::str).unwrap_or("").to_string();
                for c in keys.chars() {
                    if c as u32 == 0xE000 {
                        self.release_all(vm);
                        continue;
                    }
                    let k = c.to_string();
                    self.key_down(vm, &k);
                    if !matches!(c as u32, 0xE008..=0xE00A | 0xE03D | 0xE050..=0xE053) {
                        self.key_up(vm, &k);
                    }
                }
                self.release_all(vm);
                None
            }
            "actions" => {
                let sources = j.get("actions").map_or(&[][..], |a| a.arr());
                let ticks = sources.iter().map(|s| s.get("actions").map_or(0, |a| a.arr().len())).max().unwrap_or(0);
                for t in 0..ticks {
                    for s in sources {
                        let Some(a) = s.get("actions").and_then(|a| a.arr().get(t)) else { continue };
                        let ty = s.get("type").and_then(J::str).unwrap_or("");
                        let btn = a.get("button").and_then(J::num).unwrap_or(0.0) as i32;
                        match (ty, a.get("type").and_then(J::str).unwrap_or("")) {
                            ("key", "keyDown") => self.key_down(vm, a.get("value").and_then(J::str).unwrap_or("")),
                            ("key", "keyUp") => self.key_up(vm, a.get("value").and_then(J::str).unwrap_or("")),
                            ("pointer", "pointerMove") => {
                                let (x, y) = (a.get("x").and_then(J::num).unwrap_or(0.0), a.get("y").and_then(J::num).unwrap_or(0.0));
                                let el = a.get("origin").and_then(|o| o.get("el")).and_then(J::num).and_then(|i| element_at(vm, i));
                                let c = el.and_then(|e| center(vm, e));
                                let (x, y) = match (el, c) {
                                    (Some(_), Some(c)) => (c.0 + x, c.1 + y),
                                    (None, _) if a.get("origin").and_then(J::str) == Some("pointer") => (self.at.0 + x, self.at.1 + y),
                                    _ => (x, y),
                                };
                                // 箱のない要素は、その要素を直接の対象にする
                                let target = match (el, c) {
                                    (Some(e), Some(_)) => { let h = hit(vm, x, y); Some(top_layer_hit(vm, e, h)) },
                                    (Some(e), None) => Some(e),
                                    _ => hit(vm, x, y).or(self.target),
                                }
                                .or_else(|| body(vm))?;
                                self.pointer_move(vm, target, x, y);
                            }
                            ("pointer", "pointerDown") => self.pointer_down(vm, btn),
                            ("pointer", "pointerUp") => self.pointer_up(vm, btn),
                            ("wheel", "scroll") => {
                                let el = a.get("origin").and_then(|o| o.get("el")).and_then(J::num).and_then(|i| element_at(vm, i));
                                let n = |k: &str| a.get(k).and_then(J::num).unwrap_or(0.0);
                                let (x, y) = match el {
                                    Some(e) => center(vm, e).map_or((n("x"), n("y")), |c| (c.0 + n("x"), c.1 + n("y"))),
                                    None => (n("x"), n("y")),
                                };
                                let target = hit(vm, x, y).or(el).or(self.target).or_else(|| body(vm))?;
                                web::host::wheel(vm, target, x, y, n("deltaX"), n("deltaY"), &self.mods);
                            }
                            _ => {}
                        }
                    }
                }
                None
            }
            other => Some(format!("testdriver: {other} is not supported")),
        }
    }

    fn pointer_move(&mut self, vm: &mut i3engine_js::Vm, target: engine::NodeId, x: f64, y: f64) {
        self.at = (x, y);
        self.target = Some(target);
        web::host::pointer_move(vm, Some(target), x, y, None, &self.mods);
    }

    /// 乗っている要素が木から外れていたら、今の座標にある要素に取り直す
    fn live_target(&mut self, vm: &mut i3engine_js::Vm) -> Option<engine::NodeId> {
        let t = self.target?;
        let doc = &web::page(vm).doc;
        if doc.is_alive(t) && doc.is_connected(t) {
            return Some(t);
        }
        let h = hit(vm, self.at.0, self.at.1).or_else(|| body(vm));
        self.target = h;
        h
    }

    fn pointer_down(&mut self, vm: &mut i3engine_js::Vm, button: i32) {
        if let Some(t) = self.live_target(vm) {
            self.buttons.push(button);
            web::host::pointer_down(vm, t, self.at.0, self.at.1, button, 0, &self.mods);
        }
    }

    fn pointer_up(&mut self, vm: &mut i3engine_js::Vm, button: i32) {
        if let Some(t) = self.live_target(vm) {
            self.buttons.retain(|&b| b != button);
            web::host::pointer_up(vm, t, self.at.0, self.at.1, button, 0, &self.mods);
        }
    }

    fn init<'a>(&self, key: &'a str, code: &'a str, kc: i32, loc: i32) -> web::events::KeyInit<'a> {
        web::events::KeyInit { key, code, key_code: kc, location: loc, ctrl: self.mods.ctrl, shift: self.mods.shift, alt: self.mods.alt, meta: self.mods.meta, ..Default::default() }
    }

    fn key_down(&mut self, vm: &mut i3engine_js::Vm, value: &str) {
        let Some(c) = value.chars().next() else { return };
        let (mut key, code, kc, loc) = key_info(c);
        match key.as_str() {
            "Shift" => self.mods.shift = true,
            "Control" => self.mods.ctrl = true,
            "Alt" => self.mods.alt = true,
            "Meta" => self.mods.meta = true,
            _ => {}
        }
        if self.mods.shift && key.chars().count() == 1 {
            key = key.to_uppercase();
        }
        let repeat = self.keys.contains(&code) && !code.is_empty();
        self.keys.push(code.clone());
        let mut init = self.init(&key, &code, kc, loc);
        init.repeat = repeat;
        web::host::key_down(vm, &init);
    }

    fn key_up(&mut self, vm: &mut i3engine_js::Vm, value: &str) {
        let Some(c) = value.chars().next() else { return };
        let (mut key, code, kc, loc) = key_info(c);
        self.keys.retain(|k| *k != code);
        if self.mods.shift && key.chars().count() == 1 {
            key = key.to_uppercase();
        }
        let init = self.init(&key, &code, kc, loc);
        web::host::key_up(vm, &init);
        match key.as_str() {
            "Shift" => self.mods.shift = false,
            "Control" => self.mods.ctrl = false,
            "Alt" => self.mods.alt = false,
            "Meta" => self.mods.meta = false,
            _ => {}
        }
    }

    fn release_all(&mut self, vm: &mut i3engine_js::Vm) {
        for (m, k) in [(self.mods.meta, '\u{E03D}'), (self.mods.alt, '\u{E00A}'), (self.mods.ctrl, '\u{E009}'), (self.mods.shift, '\u{E008}')] {
            if m {
                self.key_up(vm, &k.to_string());
            }
        }
    }
}

/// 要素の中心（ビューポートの座標）
fn center(vm: &mut i3engine_js::Vm, el: engine::NodeId) -> Option<(f64, f64)> {
    let p = web::page(vm);
    let b = p.embedder.layout_box(&p.doc, el)?;
    if b.width <= 0.0 || b.height <= 0.0 {
        return None;
    }
    Some((b.x + b.width / 2.0, b.y + b.height / 2.0))
}

/// hit-test はトップレイヤーを知らない: モーダルの外が当たっても、el がモーダルの中なら el に当たったことにする
fn top_layer_hit(vm: &mut i3engine_js::Vm, el: engine::NodeId, hit: Option<engine::NodeId>) -> engine::NodeId {
    match hit {
        Some(h) if !(web::host::blocked(vm, h) && !web::host::blocked(vm, el)) => h,
        _ => el,
    }
}

/// 座標にある要素
fn hit(vm: &mut i3engine_js::Vm, x: f64, y: f64) -> Option<engine::NodeId> {
    let p = web::page(vm);
    p.embedder.hit_test(&p.doc, x, y).first().copied()
}

fn body(vm: &i3engine_js::Vm) -> Option<engine::NodeId> {
    let doc = &web::page(vm).doc;
    doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::BODY))
}

// ---- 1 件を動かす（子プロセスの中） ----

#[derive(Default)]
struct St {
    /// testdriver からの入力の依頼（JSON）
    inputs: RefCell<Vec<String>>,
    result: RefCell<Option<String>>,
    errors: RefCell<Vec<String>>,
}

struct Host {
    clock: Rc<Cell<f64>>,
    shared: Rc<RefCell<fakenet::Shared>>,
    root: PathBuf,
    st: Rc<St>,
    lay: Rc<RefCell<laytest::Lay>>,
    server: wptserve::Server,
    /// WebSocket の番号ごとの相手のホスト
    sockets: std::collections::HashMap<u32, String>,
}

impl Host {
    // 今の時刻にした、並びの部品
    fn lay(&self) -> std::cell::RefMut<'_, laytest::Lay> {
        let mut lay = self.lay.borrow_mut();
        lay.now = self.clock.get();
        lay
    }

    fn push(&self, at: f64, ev: fakenet::Ev) {
        let mut s = self.shared.borrow_mut();
        s.seq += 1;
        let n = s.seq;
        s.events.push((at, n, ev));
    }

    fn reply(&self, id: u32, status: u16, ct: &str, url: &str, body: &[u8]) {
        let t = self.clock.get() + 1.0;
        let headers = vec![("content-type".to_string(), ct.to_string()), ("content-length".to_string(), body.len().to_string())];
        self.push(t, fakenet::Ev::Response { id, status, text: if status == 200 { "OK" } else { "Not Found" }.into(), headers, url: url.into() });
        for c in body.chunks(256 << 10) {
            self.push(t, fakenet::Ev::Data { id, bytes: c.to_vec() });
        }
        self.push(t + 1.0, fakenet::Ev::Done { id, err: None });
    }
}

thread_local! {
    /// 組み込みの JS のコンパイル結果（子プロセスの中のページで使い回す）
    static CODE_CACHE: std::sync::Arc<web::CodeCache> = std::sync::Arc::new(web::CodeCache::default());
}

impl web::Embedder for Host {
    fn code_cache(&mut self) -> Option<std::sync::Arc<web::CodeCache>> {
        Some(CODE_CACHE.with(|c| c.clone()))
    }
    fn console(&mut self, level: u8, message: &str) {
        if let Some(p) = message.strip_prefix(INPUT_MARKER) {
            self.st.inputs.borrow_mut().push(p.to_string());
        } else if let Some(p) = message.strip_prefix(MARKER) {
            *self.st.result.borrow_mut() = Some(p.to_string());
        } else if level >= 2 {
            let mut e = self.st.errors.borrow_mut();
            if e.len() < 8 {
                e.push(message.chars().take(300).collect());
            }
        }
    }
    fn has_credentials(&mut self) -> bool {
        true
    }
    fn now(&mut self) -> f64 {
        self.clock.get()
    }
    fn fetch(&mut self, id: u32, req: &web::net::NetRequest) {
        let url = &req.url;
        self.shared.borrow_mut().tainting.insert(id, web::net::tainting(req, url));
        let now = self.clock.get();
        let Some((_, rest)) = url.split_once("://") else {
            self.push(now + 5.0, fakenet::Ev::Done { id, err: Some("net::ERR_INVALID_URL".into()) });
            return;
        };
        let (hostport, pq) = rest.split_once('/').unwrap_or((rest, ""));
        let host = hostport.rsplit('@').next().unwrap().split(':').next().unwrap().to_ascii_lowercase();
        if !wptserve::known_host(&host) {
            self.push(now + 5.0, fakenet::Ev::Done { id, err: Some("net::ERR_NAME_NOT_RESOLVED".into()) });
            return;
        }
        let path = pct_decode(pq.split(['?', '#']).next().unwrap());
        let rel = path.as_str();
        let rel = if rel == "resources/WebIDLParser.js" { "resources/webidl2/lib/webidl2.js" } else { rel };
        match rel {
            "resources/testharnessreport.js" => return self.reply(id, 200, "text/javascript", url, REPORT_JS.as_bytes()),
            "resources/testdriver.js" => return self.reply(id, 200, "text/javascript", url, TESTDRIVER_JS.as_bytes()),
            "resources/testdriver-vendor.js" => return self.reply(id, 200, "text/javascript", url, b""),
            _ => {}
        }
        for (ext, js) in [(".any.html", ".any.js"), (".window.html", ".window.js")] {
            if let Some(stem) = rel.strip_suffix(ext) {
                if let Some((h, _)) = synth_js(&self.root, &format!("{}{}", stem, js)) {
                    return self.reply(id, 200, "text/html; charset=utf-8", url, h.as_bytes());
                }
            }
        }
        let cookies = match req.credentials {
            web::net::Credentials::Omit => wptserve::CookieMode::Omit,
            web::net::Credentials::SameOrigin => wptserve::CookieMode::SameOrigin,
            web::net::Credentials::Include => wptserve::CookieMode::Include,
        };
        let follow = req.redirect == web::net::Redirect::Follow;
        let (resp, final_url) = self.server.fetch(&req.method, url, &req.headers, &req.body, cookies, &req.client.url, &req.referrer_policy, follow);
        // WPT_NETLOG=<ファイル>: 通信を書き出す（調べもの用）
        if let Some(p) = std::env::var_os("WPT_NETLOG") {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{} {} {:?} -> {} {:?}", req.method, url, req.headers, resp.status, resp.headers);
            }
        }
        if resp.status == 0 {
            self.push(now + 5.0, fakenet::Ev::Done { id, err: Some("net::ERR_TOO_MANY_REDIRECTS".into()) });
            return;
        }
        let t = now + 1.0;
        let mut headers: Vec<(String, String)> = resp.headers.clone();
        if !headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-length")) && resp.chunks.iter().all(|c| c.0 <= resp.head_t) {
            headers.push(("Content-Length".into(), resp.body_len().to_string()));
        }
        self.push(t + resp.head_t, fakenet::Ev::Response { id, status: resp.status, text: resp.text.clone(), headers, url: final_url });
        let mut last = t + resp.head_t;
        for (ct, b) in &resp.chunks {
            let at = t + ct.max(resp.head_t);
            for c in b.chunks(256 << 10) {
                self.push(at, fakenet::Ev::Data { id, bytes: c.to_vec() });
            }
            last = last.max(at);
        }
        self.push(last + 1.0, fakenet::Ev::Done { id, err: None });
    }
    fn abort(&mut self, id: u32) {
        self.shared.borrow_mut().aborted.insert(id);
    }
    fn has_sockets(&mut self) -> bool {
        true
    }
    fn socket_open(&mut self, id: u32, url: &web::url::Url, _client: &web::security::Client) -> bool {
        let host = url.host.clone().unwrap_or_default();
        let mut shared = self.shared.borrow_mut();
        if wptserve::known_host(&host) {
            let cookie = self.server.cookie_header(&host);
            shared.socket_open(self.clock.get(), id, if cookie.is_empty() { Vec::new() } else { vec![("Cookie".into(), cookie)] });
            self.sockets.insert(id, host);
        } else {
            shared.push(self.clock.get() + 5.0, fakenet::Ev::SocketEnd { id });
        }
        true
    }
    fn socket_send(&mut self, id: u32, data: Vec<u8>) {
        self.shared.borrow_mut().socket_send(self.clock.get(), id, &data);
    }
    fn socket_close(&mut self, id: u32) {
        self.shared.borrow_mut().socket_close(id);
    }
    fn socket_cookies(&mut self, id: u32, cookies: &[String]) {
        for cookie in cookies {
            self.server.store_cookie(&self.sockets[&id], cookie);
        }
    }
    fn environment(&mut self) -> web::location::Environment {
        let (scroll_x, scroll_y) = self.lay().scroll();
        web::location::Environment { inner_width: 800.0, inner_height: 600.0, outer_width: 800.0, outer_height: 600.0, screen_width: 800.0, screen_height: 600.0, device_pixel_ratio: 1.0, scroll_x, scroll_y, dark: false, reduced_motion: false, language: "en-US".into() }
    }
    fn line_boxes(&mut self, doc: &engine::Document, node: engine::NodeId) -> Vec<[f64; 4]> {
        self.lay().line_boxes(doc, node)
    }
    fn layout_box(&mut self, doc: &engine::Document, node: engine::NodeId) -> Option<web::geometry::LayoutBox> {
        self.lay().layout_box(doc, node)
    }
    fn svg_shapes(&mut self, doc: &engine::Document, svg: engine::NodeId) -> Option<(std::rc::Rc<web::geometry::SvgShapes>, (f64, f64))> {
        self.lay().svg_shapes(doc, svg)
    }
    fn computed_style(&mut self, doc: &engine::Document, node: engine::NodeId, pseudo: &str, name: &str) -> String {
        self.lay().computed(doc, node, pseudo, name)
    }
    fn css_zoom(&mut self, doc: &engine::Document, node: engine::NodeId) -> f64 {
        self.lay().css_zoom(doc, node)
    }
    fn scroll_position(&mut self, doc: &engine::Document, node: Option<engine::NodeId>) -> (f64, f64) {
        self.lay().scroll_position(doc, node)
    }
    fn scroll_to(&mut self, doc: &engine::Document, node: Option<engine::NodeId>, x: f64, y: f64, _smooth: bool) -> (f64, f64) {
        self.lay().scroll_to(doc, node, x, y);
        (0.0, 0.0)
    }
    fn hit_test(&mut self, doc: &engine::Document, x: f64, y: f64) -> Vec<engine::NodeId> {
        let mut lay = self.lay();
        lay.refresh(doc);
        let (sx, sy) = lay.scroll();
        lay.elements_at(doc, (x + sx) as i32, (y + sy) as i32)
    }
}

struct Sub {
    name: String,
    status: &'static str,
    msg: String,
}

struct Outcome {
    id: String,
    status: &'static str,
    passed: usize,
    total: usize,
    msg: String,
    fails: Vec<Sub>,
}

fn sub_status(n: i64) -> &'static str {
    match n {
        0 => "PASS",
        1 => "FAIL",
        2 => "TIMEOUT",
        3 => "NOTRUN",
        4 => "PRECONDITION_FAILED",
        _ => "UNKNOWN",
    }
}

fn run_one(root: &Path, id: &str) -> Outcome {
    let mut out = Outcome { id: id.to_string(), status: "ERROR", passed: 0, total: 0, msg: String::new(), fails: Vec::new() };
    let Some((html, url_path, long)) = load_test(root, id) else {
        out.msg = "test file not found".into();
        return out;
    };
    let limit = if long { VIRT_LONG_MS } else { VIRT_MS } + SLACK_MS;
    let wall = Duration::from_secs(WALL_SECS * if long { 2 } else { 1 });
    let clock = Rc::new(Cell::new(0.0));
    let shared = Rc::new(RefCell::new(fakenet::Shared::default()));
    let st = Rc::new(St::default());
    let mut vm = i3engine_js::Vm::new(HEAP);
    let doc = engine::parse_scripting(&html);
    let lay = Rc::new(RefCell::new(laytest::Lay::new(root, url_path.trim_start_matches('/'))));
    // 動くものがあるページだけ、フレームごとにスタイルを進める
    let moving = ["transition", "animat"].iter().any(|w| String::from_utf8_lossy(&html).contains(w));
    let host = Host { clock: clock.clone(), shared: shared.clone(), root: root.to_path_buf(), st: st.clone(), lay: lay.clone(), server: wptserve::Server::new(root), sockets: Default::default() };
    let page = web::Page::new(&mut vm, doc, Box::new(host));
    web::Page::set_url(&mut vm, &format!("http://web-platform.test:8000{}", url_path));
    web::Page::start(&mut vm);
    let start = Instant::now();
    let mut timed_out = false;
    let mut input = Input::default();
    loop {
        if st.result.borrow().is_some() {
            break;
        }
        if clock.get() >= limit || start.elapsed() > wall {
            timed_out = true;
            break;
        }
        fakenet::run_due(&mut vm, &clock, &shared);
        if moving {
            let events = {
                let mut lay = lay.borrow_mut();
                lay.now = clock.get();
                lay.refresh(&page.doc);
                lay.take_motion_events()
            };
            for e in &events {
                web::host::motion(&mut vm, e);
            }
        }
        web::Page::run_animation_frames(&mut vm);
        web::Page::run_timers(&mut vm);
        web::Page::flush_storage(&mut vm);
        if st.result.borrow().is_some() {
            break;
        }
        if input.process(&mut vm, &st) {
            clock.set(clock.get() + 1.0);
            continue;
        }
        let a = web::Page::next_deadline(&vm);
        let b = fakenet::next_due(&shared);
        let c = lay.borrow().next_frame().filter(|_| moving).map(|t| t.max(clock.get() + 16.0));
        let Some(t) = [a, b, c].into_iter().flatten().reduce(f64::min) else { break };
        clock.set(t.max(clock.get() + 1.0).min(limit));
    }
    let payload = st.result.borrow().clone();
    let Some(j) = payload.as_deref().and_then(parse_json) else {
        out.status = if timed_out { "TIMEOUT" } else { "ERROR" };
        out.msg = match st.errors.borrow().first() {
            Some(e) => e.clone(),
            None if timed_out && start.elapsed() > wall => "wall limit".into(),
            None if timed_out => "no completion".into(),
            None => "no completion (idle)".into(),
        };
        return out;
    };
    out.status = match j.get("status").and_then(J::num).map(|n| n as i64) {
        Some(0) => "OK",
        Some(2) => "TIMEOUT",
        _ => "ERROR",
    };
    if out.status != "OK" {
        out.msg = j.get("message").and_then(J::str).unwrap_or("").to_string();
    }
    for t in j.get("tests").map_or(&[][..], |t| t.arr()) {
        out.total += 1;
        let s = t.get("s").and_then(J::num).map_or(1, |n| n as i64);
        if s == 0 {
            out.passed += 1;
        } else {
            out.fails.push(Sub { name: t.get("n").and_then(J::str).unwrap_or("").to_string(), status: sub_status(s), msg: t.get("m").and_then(J::str).unwrap_or("").to_string() });
        }
    }
    out
}

fn outcome_json(o: &Outcome) -> String {
    let fails: Vec<String> = o.fails.iter().map(|f| format!("[{},{},{}]", jstr(&f.name), jstr(f.status), jstr(&f.msg))).collect();
    format!("{{\"id\":{},\"status\":{},\"passed\":{},\"total\":{},\"msg\":{},\"fails\":[{}]}}", jstr(&o.id), jstr(o.status), o.passed, o.total, jstr(&o.msg), fails.join(","))
}

fn child_main() {
    let root = wpt_root();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(id) = line else { break };
        if id.is_empty() {
            continue;
        }
        let o = run_one(&root, &id);
        let _ = writeln!(stdout, "{}{}", RESULT_TAG, outcome_json(&o));
        let _ = stdout.flush();
    }
}

// ---- 親 ----

struct Res {
    id: String,
    status: String,
    secs: f64,
    passed: usize,
    total: usize,
    msg: String,
    fails: Vec<(String, String, String)>,
}

fn res_from_json(j: &J) -> Option<Res> {
    Some(Res {
        id: j.get("id")?.str()?.to_string(),
        status: j.get("status")?.str()?.to_string(),
        secs: 0.0,
        passed: j.get("passed")?.num()? as usize,
        total: j.get("total")?.num()? as usize,
        msg: j.get("msg").and_then(J::str).unwrap_or("").to_string(),
        fails: j.get("fails").map_or(&[][..], |f| f.arr()).iter().map(|f| {
            let a = f.arr();
            let s = |i: usize| a.get(i).and_then(J::str).unwrap_or("").to_string();
            (s(0), s(1), s(2))
        }).collect(),
    })
}

struct Worker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    done: usize,
}

fn spawn_worker() -> Worker {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--child")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn child");
    let stdin = child.stdin.take().unwrap();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(r) = l.strip_prefix(RESULT_TAG) {
                if tx.send(r.to_string()).is_err() {
                    break;
                }
            }
        }
    });
    // 落ちた理由（panic のメッセージ）を残す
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
    // stderr の読み取りが終わるのを少し待つ
    std::thread::sleep(Duration::from_millis(20));
    let k = w.stderr.lock().unwrap();
    let panic = k.iter().find(|l| l.contains("panicked")).or(k.iter().rev().find(|l| !l.trim().is_empty()));
    let line = panic.map(|l| l.as_str()).unwrap_or("");
    // 次の行に本文が来る形式の panic に対応
    let msg = match k.iter().position(|l| l.contains("panicked")) {
        Some(i) => k.iter().skip(i + 1).find(|l| !l.trim().is_empty() && !l.starts_with("note:")).cloned().unwrap_or_else(|| line.to_string()),
        None => line.to_string(),
    };
    msg.chars().take(300).collect()
}

fn run_all(ids: Vec<String>, jobs: usize) -> Vec<Res> {
    let total = ids.len();
    let queue = Arc::new(Mutex::new(ids.into_iter().collect::<VecDeque<_>>()));
    let results = Arc::new(Mutex::new(Vec::<Res>::new()));
    let start = Instant::now();
    let mut hs = Vec::new();
    for _ in 0..jobs {
        let (queue, results) = (queue.clone(), results.clone());
        hs.push(std::thread::spawn(move || {
            let mut w: Option<Worker> = None;
            loop {
                let Some(id) = queue.lock().unwrap().pop_front() else { break };
                let wk = w.get_or_insert_with(spawn_worker);
                let t = Instant::now();
                let sent = writeln!(wk.stdin, "{}", id).and_then(|_| wk.stdin.flush());
                let reply = match sent {
                    Ok(()) => wk.rx.recv_timeout(Duration::from_secs(KILL_SECS)),
                    Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
                };
                let mut res = match reply.ok().and_then(|l| parse_json(&l)).as_ref().and_then(res_from_json) {
                    Some(r) => {
                        wk.done += 1;
                        if wk.done >= RECYCLE {
                            kill_worker(w.take().unwrap());
                        }
                        r
                    }
                    None => {
                        // 返事がない: 子が死んだなら CRASH、固まっているなら TIMEOUT
                        let dead = wk.child.try_wait().ok().flatten().is_some() || matches!(wk.rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
                        let why = kill_worker(w.take().unwrap());
                        if dead {
                            Res { id, status: "CRASH".into(), secs: 0.0, passed: 0, total: 0, msg: why, fails: vec![] }
                        } else {
                            Res { id, status: "TIMEOUT".into(), secs: 0.0, passed: 0, total: 0, msg: "hang (killed)".into(), fails: vec![] }
                        }
                    }
                };
                res.secs = t.elapsed().as_secs_f64();
                let mut r = results.lock().unwrap();
                r.push(res);
                if r.len() % 500 == 0 {
                    eprintln!("[wpt] {}/{} {:.0}s", r.len(), total, start.elapsed().as_secs_f64());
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
        "OK" => 0,
        "ERROR" => 1,
        "TIMEOUT" => 2,
        _ => 3,
    }
}

/// results.txt の 1 行 → (id, status, passed, total)
fn parse_line(l: &str) -> Option<(String, String, usize, usize)> {
    let mut p = l.rsplitn(3, ' ');
    let pt = p.next()?;
    let st = p.next()?;
    let id = p.next()?;
    let (a, b) = pt.split_once('/')?;
    Some((id.to_string(), st.to_string(), a.parse().ok()?, b.parse().ok()?))
}

fn top_dir(id: &str) -> String {
    let c: Vec<&str> = id.split('/').collect();
    if matches!(c[0], "html" | "css") && c.len() >= 3 { format!("{}/{}", c[0], c[1]) } else { c[0].to_string() }
}

/// 失敗メッセージを、数や文字列の違いを無視してまとめるための形にする
fn normalize(m: &str) -> String {
    let first = m.lines().next().unwrap_or("");
    let mut o = String::new();
    let mut q: Option<char> = None;
    let mut prev_digit = false;
    for c in first.chars() {
        match q {
            Some(e) => {
                if c == e {
                    q = None;
                }
            }
            None if c == '"' || c == '\'' => {
                q = Some(c);
                o.push_str("\"…\"");
            }
            None if c.is_ascii_digit() => {
                if !prev_digit {
                    o.push('N');
                }
            }
            None => o.push(c),
        }
        prev_digit = q.is_none() && c.is_ascii_digit();
    }
    o.chars().take(110).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--child") {
        return child_main();
    }
    let (mut compare, mut update, mut no_write, mut verbose, mut all) = (false, false, false, false, false);
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut prefixes: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--compare" => compare = true,
            "--update" => update = true,
            "--no-write" => no_write = true,
            "-v" => verbose = true,
            "--all" => all = true,
            "-j" => jobs = it.next().and_then(|s| s.parse().ok()).unwrap_or(jobs),
            p => prefixes.push(p.trim_start_matches("./").trim_start_matches('/').to_string()),
        }
    }
    let root = wpt_root();
    if !root.is_dir() {
        eprintln!("WPT がない: {}（tools/fetch-wpt.sh）", root.display());
        std::process::exit(2);
    }
    let mut ids = discover(&root, &prefixes);
    // 遅いテスト（id → 秒）
    let slow_path = manifest().join("tests/wpt/slow.txt");
    let mut slow: BTreeMap<String, f64> = std::fs::read_to_string(&slow_path).unwrap_or_default().lines().filter_map(|l| {
        let (id, s) = l.rsplit_once(' ')?;
        Some((id.to_string(), s.parse().ok()?))
    }).collect();
    let mut skipped: Vec<String> = Vec::new();
    if !all {
        let named = |i: &String| prefixes.iter().any(|p| p == i);
        let (run, skip): (Vec<String>, Vec<String>) = ids.into_iter().partition(|i| !slow.contains_key(i) || named(i));
        ids = run;
        skipped = skip;
    }
    eprintln!("[wpt] {} tests ({} slow skipped), {} jobs", ids.len(), skipped.len(), jobs);
    let found: std::collections::HashSet<String> = ids.iter().chain(&skipped).cloned().collect();
    let t0 = Instant::now();
    let results = run_all(ids, jobs);
    let wall = t0.elapsed().as_secs_f64();

    // 基準（先に読んでおく）
    let base_path = manifest().join("tests/wpt/results.txt");
    let base_text = std::fs::read_to_string(&base_path).unwrap_or_default();
    let base: BTreeMap<String, (String, usize, usize)> = base_text.lines().filter_map(parse_line).map(|(i, s, p, t)| (i, (s, p, t))).collect();

    // 書き出し
    let write = (!compare || update) && !no_write;
    if write {
        let mut lines: BTreeMap<String, String> = BTreeMap::new();
        // 一部だけ走らせたときは、ほかの行を残す
        for (id, (s, p, t)) in &base {
            let outside = !prefixes.is_empty() && !prefixes.iter().any(|p| id.starts_with(p.as_str()));
            if outside || skipped.contains(id) {
                lines.insert(id.clone(), format!("{} {} {}/{}", id, s, p, t));
            }
        }
        for r in &results {
            lines.insert(r.id.clone(), format!("{} {} {}/{}", r.id, r.status, r.passed, r.total));
        }
        let _ = std::fs::create_dir_all(base_path.parent().unwrap());
        let mut text = lines.into_values().collect::<Vec<_>>().join("\n");
        text.push('\n');
        std::fs::write(&base_path, text).expect("write results.txt");
    }
    if !no_write {
        for r in &results {
            if r.secs >= SLOW_SECS {
                slow.insert(r.id.clone(), r.secs);
            } else {
                slow.remove(&r.id);
            }
        }
        // WPT から消えたテストを落とす（流した範囲だけ）
        slow.retain(|id, _| found.contains(id) || (!prefixes.is_empty() && !prefixes.iter().any(|p| id.starts_with(p.as_str()))));
        let text: String = slow.iter().map(|(id, s)| format!("{} {:.1}\n", id, s)).collect();
        std::fs::write(&slow_path, text).expect("write slow.txt");
    }
    if !no_write {
        let mut d = String::new();
        for r in &results {
            let fails: Vec<String> = r.fails.iter().map(|f| format!("[{},{},{}]", jstr(&f.0), jstr(&f.1), jstr(&f.2))).collect();
            d.push_str(&format!("{{\"id\":{},\"status\":{},\"secs\":{:.2},\"passed\":{},\"total\":{},\"msg\":{},\"fails\":[{}]}}\n", jstr(&r.id), jstr(&r.status), r.secs, r.passed, r.total, jstr(&r.msg), fails.join(",")));
        }
        let dp = manifest().join("../../target/wpt-details.jsonl");
        let _ = std::fs::create_dir_all(dp.parent().unwrap());
        std::fs::write(dp, d).expect("write details");
    }

    if verbose {
        for r in &results {
            println!("{} {} {}/{} {}", r.id, r.status, r.passed, r.total, r.msg);
            for f in &r.fails {
                println!("    {} {}: {}", f.1, f.0, f.2.lines().next().unwrap_or(""));
            }
        }
    }
    // 集計
    #[derive(Default)]
    struct Sum {
        files: usize,
        ok: usize,
        passed: usize,
        total: usize,
        crash: usize,
        timeout: usize,
        error: usize,
    }
    let mut by: BTreeMap<String, Sum> = BTreeMap::new();
    let mut all = Sum::default();
    for r in &results {
        for s in [by.entry(top_dir(&r.id)).or_default(), &mut all] {
            s.files += 1;
            s.passed += r.passed;
            s.total += r.total;
            match r.status.as_str() {
                "OK" => s.ok += 1,
                "CRASH" => s.crash += 1,
                "TIMEOUT" => s.timeout += 1,
                _ => s.error += 1,
            }
        }
    }
    println!("{:<28} {:>6} {:>6} {:>7} {:>17} {:>6} {:>5} {:>5}", "dir", "files", "OK", "ERROR", "subtests", "pass%", "TMO", "CRASH");
    let row = |k: &str, s: &Sum| {
        let pct = if s.total == 0 { 0.0 } else { s.passed as f64 * 100.0 / s.total as f64 };
        println!("{:<28} {:>6} {:>6} {:>7} {:>8}/{:<8} {:>5.1}% {:>5} {:>5}", k, s.files, s.ok, s.error, s.passed, s.total, pct, s.timeout, s.crash);
    };
    for (k, s) in &by {
        row(k, s);
    }
    row("TOTAL", &all);
    let n_slow = results.iter().filter(|r| r.secs >= SLOW_SECS).count();
    println!("wall {:.1}s, slow {}", wall, n_slow);

    // よくある失敗メッセージ
    let mut msgs: BTreeMap<String, usize> = BTreeMap::new();
    for r in &results {
        if r.status != "OK" && !r.msg.is_empty() {
            *msgs.entry(format!("[{}] {}", r.status, normalize(&r.msg))).or_default() += 1;
        }
        // NOTRUN は先に落ちたものの巻き添えなので数えない
        for f in r.fails.iter().filter(|f| f.1 != "NOTRUN") {
            let m = if f.2.is_empty() { format!("<{} (no message)>", f.1) } else { normalize(&f.2) };
            *msgs.entry(m).or_default() += 1;
        }
    }
    let mut mv: Vec<_> = msgs.into_iter().collect();
    mv.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    println!("\ntop failure messages");
    for (m, n) in mv.iter().take(10) {
        println!("{:>7}  {}", n, m);
    }

    if compare {
        let mut reg = Vec::new();
        let mut imp = Vec::new();
        for r in &results {
            let Some((bs, bp, _)) = base.get(&r.id) else {
                imp.push(format!("{} (new) {} {}/{}", r.id, r.status, r.passed, r.total));
                continue;
            };
            let worse = rank(&r.status) > rank(bs) || r.passed < *bp;
            let better = rank(&r.status) < rank(bs) || r.passed > *bp;
            let line = format!("{} {} {} -> {} {}/{}", r.id, bs, bp, r.status, r.passed, r.total);
            if worse {
                reg.push(line);
            } else if better {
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
