//! <script> の読み込みと実行
//!
//! - 文書にもとからあるスクリプト: `Page::start` が文書順に並べ、外部のものは先にまとめて取りに行き、
//!   順番を守って実行する（async は届いた順、defer は最後）。終わったら DOMContentLoaded、読み込みが
//!   全部終わったら load。
//! - JS が作って文書に入れたスクリプト（`pending`）: 入った時点で、中身があればその場で実行し、
//!   src があれば取りに行って届いたら実行する。innerHTML で入ったものは実行しない。
//!
//! - type="module": defer と同じ順番で（async なら揃った順に）動かす。import 先は URL ごとに 1 回だけ取りに行き
//!   （モジュールマップ）、全部揃ったらつないで評価する。指定子は相対パスか絶対 URL だけ（import map はない）。
//!   URL が .ts で終わるモジュールは型を消してから読む。
//!
//! 通信は `Embedder::fetch` に、JS が使わない番号（INTERNAL 以上）で頼む。結果は net.rs の入口から回ってくる。

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, NodeKind, names};
use fetch::encoding::{Decoder, Encoding};
use i3engine_js::builtins::accessor;
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, proto, this_node, wrap_opt};
use crate::events::{self, Target};
use crate::net::{Credentials, NetRequest, Redirect, Tainting};
use crate::page;
use crate::security::{self, ScriptMeta};

/// これ以上の番号の通信は、ページ自身の読み込み（JS の fetch / XHR ではない）
pub const INTERNAL: u32 = 0xC000_0000;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// 文書順に実行する（後ろのスクリプトを待たせる）
    Blocking,
    /// 同期スクリプトの後、DOMContentLoaded の前
    Defer,
    /// 届いたらすぐ
    Async,
}

/// モジュールの種類（import 属性の type）
#[derive(Clone, Copy, PartialEq)]
enum ModKind {
    Js,
    Json,
    Text,
    Css,
}

/// モジュールマップの鍵（URL と種類の組）
fn mkey(url: &str, kind: ModKind) -> String {
    match kind {
        ModKind::Js => String::from(url),
        ModKind::Json => alloc::format!("{}\u{1}json", url),
        ModKind::Text => alloc::format!("{}\u{1}text", url),
        ModKind::Css => alloc::format!("{}\u{1}css", url),
    }
}

/// import 属性から種類を決める。未対応なら "TypeError: ..." などの文字列
fn request_kind(attrs: &[(String, String)], phase: u8) -> Result<ModKind, String> {
    // phase（評価・source・defer）の扱いは JS エンジンが決める
    let _ = phase;
    let mut kind = ModKind::Js;
    for (k, v) in attrs {
        if k != "type" {
            return Err(alloc::format!("SyntaxError: Import attribute \"{}\" is not supported", k));
        }
        kind = match v.as_str() {
            "json" => ModKind::Json,
            "text" => ModKind::Text,
            "css" => ModKind::Css,
            _ => return Err(alloc::format!("TypeError: Module type \"{}\" is not supported", v)),
        };
    }
    Ok(kind)
}

struct Load {
    id: u32,
    kind: ModKind,
    /// モジュールの import 先は None
    node: Option<NodeId>,
    url: String,
    mode: Mode,
    /// 届いた本文。伸ばすたびに写さないように、小さな塊の並びで持つ
    buf: Vec<Vec<u8>>,
    /// パーサが入れた async は、文書でこれより前にあるスクリプト（queue の数）が済むまで動かさない
    gate: u32,
    status: u16,
    /// Content-Type の MIME タイプ（ヘッダーがあれば）
    mime: Option<String>,
    /// Content-Type の charset
    charset: Option<String>,
    /// 届き終わった（Some(false) は失敗）
    done: Option<bool>,
    /// modulepreload から始めた、まだ誰も待っていないもの
    low: bool,
    meta: ScriptMeta,
    tainting: Tainting,
    nosniff: bool,
}

#[derive(Default)]
pub(crate) struct Scripts {
    next_id: u32,
    loads: Vec<Load>,
    /// 文書順に実行するスクリプト
    queue: VecDeque<NodeId>,
    /// queue から済んだ数
    passed: u32,
    deferred: VecDeque<NodeId>,
    /// JS が作って、まだ実行を始めていないスクリプト（ノードの番号）
    pending: BTreeSet<u32>,
    /// import map（合成したもの）と、解決済みのモジュールの集合
    import_map: crate::importmap::ImportMap,
    resolved: BTreeSet<crate::importmap::Resolved>,
    /// force async が立っているスクリプト（JS が createElement したもの。async を書くと外れる）
    force_async: BTreeSet<u32>,
    /// 実行中のスクリプト（document.currentScript）
    current: Option<NodeId>,
    /// 0 始める前、1 文書のスクリプトを実行中、2 DOMContentLoaded 済み、3 load 済み
    phase: u8,
    /// pump の再入を防ぐ
    pumping: bool,
    /// モジュールマップ（URL → 状態）
    modules: BTreeMap<String, ModuleState>,
    /// type="module" のスクリプト（ノード → 根のモジュールの URL）。揃うのを待っている
    graphs: Vec<Graph>,
    /// 構文エラーの例外オブジェクト（同じモジュールの失敗は同じオブジェクトで報告する。モジュールの鍵 → 例外）
    error_objs: BTreeMap<String, Value>,
    /// 読み込みに失敗したモジュールの例外（"SyntaxError: ..." の形、URL → 文字列）
    errors: BTreeMap<String, String>,
    /// import() の要求（根のモジュールの URL が揃うのを待っている）
    dynamic: Vec<DynamicImport>,
    /// nonce で許されたスクリプト（URL → nonce）。そこからの import も許す
    trusted: BTreeMap<String, String>,
    /// CORS なしで取った別のサイトのスクリプト。例外の中身を知らせない
    muted: BTreeSet<String>,
}

struct DynamicImport {
    id: u32,
    root: String,
}

#[derive(Clone, Copy, PartialEq)]
enum ModuleState {
    Fetching,
    Ready(u32),
    Failed,
}

struct Graph {
    node: NodeId,
    root: String,
    mode: Mode,
}

impl Scripts {
    /// 読み込み中のスクリプトのノード（GC と孤児の掃除から守る）
    pub(crate) fn loading(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.loads
            .iter()
            .filter_map(|l| l.node)
            .chain(self.queue.iter().copied())
            .chain(self.deferred.iter().copied())
            .chain(self.graphs.iter().map(|g| g.node))
    }

    /// 文書順に動かすスクリプトの先頭
    pub(crate) fn front(&self) -> Option<NodeId> {
        self.queue.front().copied()
    }

    pub(crate) fn phase(&self) -> u8 {
        self.phase
    }

    /// 覚えている例外オブジェクト（GC から守る）
    pub(crate) fn error_values(&self) -> impl Iterator<Item = Value> + '_ {
        self.error_objs.values().copied()
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// ノードが作られた・解放されたとき（番号の使い回しに備える）
    pub(crate) fn forget(&mut self, n: NodeId) {
        if !self.pending.is_empty() {
            self.pending.remove(&(n.index() as u32));
        }
        if !self.force_async.is_empty() {
            self.force_async.remove(&(n.index() as u32));
        }
    }
}

/// HTML か SVG の script 要素か
fn is_script(doc: &engine::Document, n: NodeId) -> bool {
    doc.is_html(n, names::SCRIPT) || (doc.namespace(n) == engine::Namespace::Svg && doc.tag(n) == names::SCRIPT)
}

/// script の src（SVG は href）
fn script_src(doc: &engine::Document, n: NodeId) -> Option<String> {
    if doc.is_html(n, names::SCRIPT) {
        return doc.attr(n, names::SRC).map(String::from);
    }
    // SVG: href、なければ xlink:href
    if let Some(h) = doc.attr(n, names::HREF) {
        return Some(String::from(h));
    }
    doc.attrs(n).iter().find(|a| doc.attr_qualified(a) == "xlink:href").map(|a| String::from(doc.attr_value(a)))
}

/// TypeScript か（type が text/typescript、または src が .ts）
fn is_ts(doc: &engine::Document, n: NodeId) -> bool {
    doc.attr(n, names::TYPE).is_some_and(|t| t.trim().eq_ignore_ascii_case("text/typescript"))
        || doc.attr(n, names::SRC).is_some_and(|src| src.split(['?', '#']).next().is_some_and(|path| path.ends_with(".ts")))
}

fn is_module(doc: &engine::Document, n: NodeId) -> bool {
    doc.attr(n, names::TYPE).is_some_and(|t| t.eq_ignore_ascii_case("module"))
}

/// スクリプトの type 文字列（type と language から。HTML の script 要素の準備の手順）
fn type_string(doc: &engine::Document, n: NodeId) -> Option<String> {
    let ty = doc.attr(n, names::TYPE);
    let lang = doc.attr(n, names::LANGUAGE);
    Some(match (ty, lang) {
        (Some(""), _) | (None, Some("")) | (None, None) => String::from("text/javascript"),
        (Some(t), _) => String::from(t.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r'))),
        (None, Some(l)) => alloc::format!("text/{}", l),
    })
}

/// for と event 属性があって、window の load 用でなければ true（classic のスクリプトは動かさない）
fn for_event_blocked(vm: &Vm, n: NodeId) -> bool {
    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r');
    let (Some((_, f)), Some((_, e))) = (crate::attrs::find_attr(vm, n, "for"), crate::attrs::find_attr(vm, n, "event")) else { return false };
    let e = e.trim_matches(ws);
    let e = e.strip_suffix("()").unwrap_or(e);
    !f.trim_matches(ws).eq_ignore_ascii_case("window") || !e.eq_ignore_ascii_case("onload")
}

/// type が JavaScript か（classic のスクリプト。nomodule のものは動かさない）
pub(crate) fn is_js(doc: &engine::Document, n: NodeId) -> bool {
    if is_ts(doc, n) {
        return true;
    }
    type_string(doc, n).is_some_and(|t| is_js_mime(&t)) && doc.attr(n, names::NOMODULE).is_none()
}

fn is_js_mime(t: &str) -> bool {
    [
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ]
    .iter()
    .any(|m| t.eq_ignore_ascii_case(m))
}

fn inline_text(doc: &engine::Document, n: NodeId) -> String {
    let mut s = String::new();
    for c in doc.children(n) {
        if doc.kind(c) == NodeKind::Text {
            s.push_str(doc.text(c));
        }
    }
    s
}

/// src を絶対 URL にする（基準は文書の基準 URL。空なら None）
fn resolve(vm: &Vm, src: &str) -> Option<String> {
    if src.is_empty() {
        return None;
    }
    crate::reflect::resolve_url(vm, src)
}

/// 文書の基準 URL
fn base_url(vm: &Vm) -> String {
    crate::reflect::resolve_url(vm, "").unwrap_or_else(|| page(vm).url.clone())
}

fn fire_error_task(vm: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    let w = i3engine_js::builtins::data(vm);
    if let Some(n) = crate::binding::node_of(vm, w)
        && page(vm).doc.is_alive(n)
    {
        events::fire(vm, Target::Node(n), "error", false, false);
    }
    Ok(Value::UNDEFINED)
}

/// error イベントを、あとのタスクとして出す（src が空・URL にできないとき）
fn queue_error(vm: &mut Vm, n: NodeId) {
    let w = crate::binding::wrap(vm, n);
    vm.roots.push(w);
    let f = i3engine_js::builtins::host_closure(vm, "", 0, fire_error_task, w);
    vm.roots.pop();
    let p = page(vm);
    let id = p.next_timer;
    p.next_timer += 1;
    let due = p.embedder.now();
    p.timers.push(crate::window::Timer { id, due, interval: None, callback: f, args: Vec::new() });
}

/// JS が作った <script>（createElement）。文書に入ったら実行する
pub(crate) fn created(vm: &Vm, n: NodeId) {
    page(vm).scripts.pending.insert(n.index() as u32);
    page(vm).scripts.force_async.insert(n.index() as u32);
}

/// script.async の force async
pub(crate) fn force_async(vm: &Vm, n: NodeId) -> bool {
    page(vm).scripts.force_async.contains(&(n.index() as u32))
}

pub(crate) fn clear_force_async(vm: &Vm, n: NodeId) {
    page(vm).scripts.force_async.remove(&(n.index() as u32));
}

/// 写し（cloneNode）: 元がまだ実行していないスクリプトなら、写しも実行待ちにする
pub(crate) fn cloned(vm: &Vm, from: NodeId, to: NodeId) {
    let p = page(vm);
    if p.scripts.pending.is_empty() {
        return;
    }
    let mut add = Vec::new();
    {
        let doc = &p.doc;
        let (mut a, mut b) = (Some(from), Some(to));
        while let (Some(x), Some(y)) = (a, b) {
            if p.scripts.pending.contains(&(x.index() as u32)) && is_script(doc, y) {
                add.push(y.index() as u32);
            }
            a = doc.next_in_tree(x, from);
            b = doc.next_in_tree(y, to);
        }
    }
    p.scripts.pending.extend(add);
}

/// import.meta.resolve(specifier)
fn meta_resolve(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let base = vm.to_rust(i3engine_js::builtins::data(vm));
    let spec = vm.to_rust_string(i3engine_js::builtins::arg(args, 0))?;
    match resolve_module(vm, &spec, &base) {
        Ok(u) => Ok(vm.new_str(&u)),
        Err(e) => {
            let msg = e.strip_prefix("TypeError: ").unwrap_or(&e);
            Err(vm.type_error(msg))
        }
    }
}

/// import.meta の url と resolve
fn init_meta(vm: &mut Vm, id: u32, url: &str) {
    use i3engine_js::shape::{CONFIGURABLE, ENUMERABLE, WRITABLE};
    let meta = vm.module_meta(id);
    vm.roots.push(meta);
    let u = vm.new_str(url);
    vm.roots.push(u);
    vm.put_str(meta, "url", u, WRITABLE | ENUMERABLE | CONFIGURABLE);
    let f = i3engine_js::builtins::host_closure(vm, "resolve", 1, meta_resolve, u);
    vm.put_str(meta, "resolve", f, WRITABLE | ENUMERABLE | CONFIGURABLE);
    vm.roots.truncate(vm.roots.len() - 2);
}

/// 別のサイトのスクリプトの中で起きた例外か
pub(crate) fn is_muted(vm: &Vm, url: &str) -> bool {
    page(vm).scripts.muted.contains(url)
}

/// script 要素が付ける情報
fn meta_of(vm: &Vm, n: NodeId, parser_inserted: bool) -> ScriptMeta {
    ScriptMeta { nonce: security::nonce(vm, n), integrity: String::from(page(vm).doc.attr(n, names::INTEGRITY).unwrap_or("")), parser_inserted }
}

/// url（referrer のスクリプト）から取り込むモジュールに付ける情報
fn meta_from(vm: &Vm, referrer: &str, url: &str) -> ScriptMeta {
    let s = &page(vm).scripts;
    ScriptMeta { nonce: s.trusted.get(referrer).cloned().unwrap_or_default(), integrity: s.import_map.integrity(url).unwrap_or_default(), parser_inserted: false }
}

/// crossorigin 属性の、資格情報の付け方
fn credentials_of(doc: &engine::Document, n: Option<NodeId>) -> Credentials {
    let cors = n.and_then(|n| doc.attr(n, names::CROSSORIGIN));
    if cors.is_some_and(|v| v.eq_ignore_ascii_case("use-credentials")) { Credentials::Include } else { Credentials::SameOrigin }
}

/// 取りに行く
fn fetch(vm: &mut Vm, node: Option<NodeId>, url: String, mode: Mode, kind: ModKind, meta: ScriptMeta) {
    let credentials = credentials_of(&page(vm).doc, node);
    fetch_with(vm, node, url, mode, kind, false, meta, credentials);
}

#[allow(clippy::too_many_arguments)]
fn fetch_with(vm: &mut Vm, node: Option<NodeId>, url: String, mode: Mode, kind: ModKind, low: bool, meta: ScriptMeta, credentials: Credentials) {
    let client = security::client(vm);
    let p = page(vm);
    let id = INTERNAL + p.scripts.next_id;
    p.scripts.next_id = (p.scripts.next_id + 1) & 0x0fff_ffff;
    // モジュールと、crossorigin のあるスクリプトは CORS で取る
    let classic = node.is_some_and(|n| p.doc.attr(n, names::CROSSORIGIN).is_none());
    let req = NetRequest {
        method: String::from("GET"),
        url: url.clone(),
        headers: alloc::vec![(String::from("Accept"), String::from(match kind {
            ModKind::Json => "application/json,*/*;q=0.5",
            ModKind::Text => "text/plain,*/*;q=0.5",
            ModKind::Css => "text/css,*/*;q=0.1",
            ModKind::Js => "*/*",
        }))],
        body: Vec::new(),
        credentials: if classic { Credentials::Include } else { credentials },
        redirect: Redirect::Follow,
        client,
        script: Some(meta.clone()),
        referrer_policy: String::from(crate::net::referrer_policy(&p.doc).unwrap_or("")),
        xhr: false,
        dest: match kind {
            ModKind::Js => "script",
            ModKind::Json => "json",
            ModKind::Css => "style",
            ModKind::Text => "text",
        },
        mode: if classic { "no-cors" } else { "cors" },
        low,
        keep: false,
    };
    let blob = url.starts_with("blob:");
    p.scripts.loads.push(Load { id, kind, node, url, mode, buf: Vec::new(), gate: 0, status: 0, mime: None, charset: None, done: None, low, meta, tainting: Tainting::Basic, nosniff: false });
    if blob {
        fetch_blob(vm, id, &req);
    } else {
        p.embedder.fetch(id, &req);
    }
}

/// blob: のスクリプトを読む。中身は今のものを使い、届いた知らせはあとのタスクで出す
fn fetch_blob(vm: &mut Vm, id: u32, req: &NetRequest) {
    // Worker の根のスクリプトは、作った文書の worker-src で確かめてある
    let root = crate::workers::inside(vm) && req.url == page(vm).url;
    let allowed = root || crate::url::Url::parse(&req.url, None).is_some_and(|url| req.check(&url, false).is_ok());
    let blob = if allowed { crate::net::blob_of(vm, &req.url) } else { None };
    if let (Some((data, mime)), Some(l)) = (blob, page(vm).scripts.loads.iter_mut().find(|l| l.id == id)) {
        l.status = 200;
        l.charset = fetch::http::ContentType::parse(mime.as_bytes()).and_then(|c| c.charset);
        l.mime = Some(String::from(mime.split(';').next().unwrap_or("").trim()));
        l.buf.push(data);
    }
    let f = i3engine_js::builtins::host_closure(vm, "", 0, blob_done_task, Value::smi(id as i32));
    let p = page(vm);
    let timer = p.next_timer;
    p.next_timer += 1;
    let due = p.embedder.now();
    p.timers.push(crate::window::Timer { id: timer, due, interval: None, callback: f, args: Vec::new() });
}

fn blob_done_task(vm: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    let id = i3engine_js::builtins::data(vm).as_smi() as u32;
    let failed = page(vm).scripts.loads.iter().any(|l| l.id == id && l.status == 0);
    on_done(vm, id, failed);
    Ok(Value::UNDEFINED)
}

/// スクリプトを 1 つ実行する（入れ子でも呼べる）。name はエラー表示用
fn exec(vm: &mut Vm, node: Option<NodeId>, text: String, name: &str) {
    if !security::context(vm).scripting() {
        return;
    }
    let ts = node.is_some_and(|n| is_ts(&page(vm).doc, n));
    let prev = core::mem::replace(&mut page(vm).scripts.current, node);
    let code = if ts { i3engine_js::strip_types(&text, name).and_then(|text| vm.compile_owned(text, name)) } else { vm.compile_owned(text, name) };
    match code {
        Err(e) => events::report_error_text(vm, &e, name),
        Ok(code) => {
            vm.roots.push(code);
            let r = vm.run_script(code);
            vm.roots.pop();
            if let Err(e) = r {
                events::report_exception(vm, e);
            }
        }
    }
    page(vm).scripts.current = prev;
}

/// X-Content-Type-Options と Content-Type から、スクリプトとして動かしてよいか
fn type_ok(l: &Load) -> bool {
    let mime = l.mime.as_deref().unwrap_or("").to_ascii_lowercase();
    if is_js_mime(&mime) || is_ts_type(&mime) && is_ts_url(&l.url) {
        return true;
    }
    !l.nosniff && !["image/", "audio/", "video/"].iter().any(|kind| mime.starts_with(kind)) && mime != "text/csv"
}

/// 中身が integrity 属性に合うか（CORS なしで取った別のサイトのものは、確かめられないので合わない）
fn integrity_ok(l: &Load) -> bool {
    if l.tainting == Tainting::Opaque && security::has_integrity(&l.meta.integrity) {
        return false;
    }
    security::integrity_ok(&l.meta.integrity, l.buf.iter().map(|chunk| chunk.as_slice()))
}

fn is_ts_url(url: &str) -> bool {
    url.split(['?', '#']).next().is_some_and(|path| path.ends_with(".ts"))
}

fn is_ts_type(mime: &str) -> bool {
    matches!(mime, "text/typescript" | "application/typescript" | "application/x-typescript" | "video/mp2t")
}

/// Content-Type の値が JavaScript か
pub(crate) fn is_js_type(value: &str) -> bool {
    is_js_mime(value.split(';').next().unwrap_or("").trim())
}

/// グローバルのスクリプトを 1 つ動かす（Worker のスクリプトなど）
pub(crate) fn run_global(vm: &mut Vm, text: String, name: &str) {
    exec(vm, None, text, name);
}

/// 受信用の塊の大きさ
const CHUNK: usize = 64 << 10;

/// 塊を 1 つにつなぐ（写し終えた塊から手放す）。正しい UTF-8 ならそのまま文字列にする。
/// BOM があれば、どの文字コードと言われていても従う。charset が None（モジュール）ならいつも UTF-8
fn decode(chunks: Vec<Vec<u8>>, charset: Option<Encoding>) -> String {
    let mut buf = Vec::with_capacity(chunks.iter().map(|c| c.len()).sum());
    for c in chunks {
        buf.extend_from_slice(&c);
    }
    let bom = match buf[..] {
        [0xEF, 0xBB, 0xBF, ..] => Some(Encoding::Utf8),
        [0xFE, 0xFF, ..] if charset.is_some() => Some(Encoding::Utf16Be),
        [0xFF, 0xFE, ..] if charset.is_some() => Some(Encoding::Utf16Le),
        _ => None,
    };
    let charset = bom.or(charset).unwrap_or(Encoding::Utf8);
    if charset != Encoding::Utf8 {
        let mut out = String::new();
        let mut d = Decoder::new(charset);
        d.feed(&buf, &mut |s| out.push_str(s));
        d.finish(&mut |s| out.push_str(s));
        if out.starts_with('\u{feff}') {
            out.drain(..3);
        }
        return out;
    }
    let mut s = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    if s.starts_with('\u{feff}') {
        s.drain(..3);
    }
    s
}

/// 届いた外部スクリプトを実行して、load / error を出す（最上位から呼ぶ）
fn finish(vm: &mut Vm, l: Load) {
    let Some(node) = l.node else { return };
    if !page(vm).doc.is_alive(node) {
        return;
    }
    // 読み込みの表から外れたので、実行と load の間はラッパー（onload を持つ）をここで守る
    let w = crate::binding::wrap(vm, node);
    vm.roots.push(w);
    if l.done == Some(true) && (200..300).contains(&l.status) && type_ok(&l) && integrity_ok(&l) {
        if !l.meta.nonce.is_empty() {
            page(vm).scripts.trusted.insert(l.url.clone(), l.meta.nonce.clone());
        }
        if l.tainting == Tainting::Opaque {
            page(vm).scripts.muted.insert(l.url.clone());
        }
        // Content-Type、charset 属性、文書の順
        let p = page(vm);
        let label = |s: &str| Encoding::for_label(s.as_bytes()).ok();
        let charset = l.charset.as_deref().and_then(label);
        let charset = charset.or_else(|| p.doc.attr(node, names::CHARSET).and_then(label)).unwrap_or(p.charset);
        let text = decode(l.buf, Some(charset));
        exec(vm, Some(node), text, &l.url);
        events::checkpoint(vm);
        events::fire(vm, Target::Node(node), "load", false, false);
    } else {
        events::fire(vm, Target::Node(node), "error", false, false);
    }
    vm.roots.pop();
    events::checkpoint(vm);
}

fn take_load(vm: &Vm, node: NodeId) -> Option<Load> {
    let s = &mut page(vm).scripts;
    let i = s.loads.iter().position(|l| l.node == Some(node))?;
    if s.loads[i].done.is_none() {
        return None;
    }
    Some(s.loads.remove(i))
}

fn is_loading(vm: &Vm, node: NodeId) -> bool {
    page(vm).scripts.loads.iter().any(|l| l.node == Some(node))
}

/// 順番待ちのスクリプトを、進められるだけ進める。区切りで DOMContentLoaded と load を出す
pub(crate) fn poke_order(vm: &mut Vm) {
    pump(vm);
}

fn pump(vm: &mut Vm) {
    if page(vm).scripts.pumping || page(vm).scripts.phase == 0 {
        return;
    }
    page(vm).scripts.pumping = true;
    'run: {
        for deferred in [false, true] {
            if deferred && page(vm).scripts.phase == 1 {
                events::enter_interactive(vm);
            }
            loop {
                if !deferred {
                    crate::link::reached(vm);
                }
                // 先のスクリプトが済んだ async
                let s = &mut page(vm).scripts;
                if let Some(i) = s.loads.iter().position(|l| l.mode == Mode::Async && l.node.is_some() && l.done.is_some() && l.gate <= s.passed) {
                    let l = s.loads.remove(i);
                    finish(vm, l);
                    continue;
                }
                let s = &page(vm).scripts;
                let Some(&n) = (if deferred { s.deferred.front() } else { s.queue.front() }) else { break };
                if crate::link::blocks(vm, n) {
                    break 'run; // 読み込み中のスタイルシートがある
                }
                if s.graphs.iter().any(|g| g.node == n) {
                    if !run_graph(vm, n) {
                        break 'run; // import 先がまだ揃っていない
                    }
                    pop_front(vm, deferred);
                } else if is_loading(vm, n) {
                    let Some(l) = take_load(vm, n) else { break 'run }; // まだ届いていない
                    pop_front(vm, deferred);
                    finish(vm, l);
                } else {
                    pop_front(vm, deferred);
                    let p = page(vm);
                    if p.doc.is_alive(n) && p.doc.is_html(n, names::SCRIPT) {
                        let text = inline_text(&p.doc, n);
                        let name = p.url.clone();
                        if security::inline_script(vm, n, &text) {
                            trust(vm, n, &name);
                            exec(vm, Some(n), text, &name);
                        }
                        events::checkpoint(vm);
                    }
                }
            }
        }
        if page(vm).scripts.phase == 1 {
            page(vm).scripts.phase = 2;
            events::fire_dom_content_loaded(vm);
            events::checkpoint(vm);
        }
        if page(vm).scripts.phase == 2 && page(vm).scripts.loads.iter().all(|l| l.node.is_none()) && page(vm).scripts.graphs.is_empty() && !page(vm).img.busy() && !page(vm).links.delays_load() && !crate::frames::delays_load(vm) {
            page(vm).scripts.phase = 3;
            events::fire_load(vm);
            events::checkpoint(vm);
        }
    }
    page(vm).scripts.pumping = false;
}

/// 読み込み中の画像がなくなった（load を待っていたなら進める）
pub(crate) fn kick(vm: &mut Vm) {
    pump(vm);
}

/// n が nonce を持つなら、name のスクリプトからの import も許す
fn trust(vm: &Vm, n: NodeId, name: &str) {
    let nonce = security::nonce(vm, n);
    if !nonce.is_empty() {
        page(vm).scripts.trusted.insert(String::from(name), nonce);
    }
}

fn pop_front(vm: &Vm, deferred: bool) {
    let s = &mut page(vm).scripts;
    if deferred {
        s.deferred.pop_front();
    } else {
        s.queue.pop_front();
        s.passed += 1;
    }
}

/// 文書のスクリプトを動かし始める。外部スクリプトは `Embedder::fetch` で取りに行き、
/// 届くたびに続きが進む。全部終わると DOMContentLoaded と load が出る
pub fn start(vm: &mut Vm) {
    vm.note_stack();
    crate::dom::housekeeping(vm);
    if page(vm).scripts.phase != 0 {
        return;
    }
    page(vm).scripts.phase = 1;
    // スクリプトを並べ終えるまでは進めない（link の知らせが先に DOMContentLoaded を出さないように）
    page(vm).scripts.pumping = true;
    crate::refresh::start(vm);
    crate::link::start(vm);
    crate::img::start(vm);
    crate::media::start_files(vm);
    events::checkpoint(vm);
    let list: Vec<NodeId> = if !security::context(vm).scripting() {
        Vec::new()
    } else {
        let doc = &page(vm).doc;
        doc.descendants(doc.root()).filter(|&n| doc.is_html(n, names::SCRIPT) && ((is_js(doc, n) && !for_event_blocked(vm, n)) || is_module(doc, n) || is_importmap(doc, n))).collect()
    };
    for n in list {
        if is_importmap(&page(vm).doc, n) {
            run_importmap(vm, n);
            continue;
        }
        if is_module(&page(vm).doc, n) {
            let is_async = page(vm).doc.attr(n, names::ASYNC).is_some();
            if start_module(vm, n, if is_async { Mode::Async } else { Mode::Defer }, true) && !is_async {
                page(vm).scripts.deferred.push_back(n);
            }
            continue;
        }
        let (src, is_async, is_defer) = {
            let doc = &page(vm).doc;
            (doc.attr(n, names::SRC).map(String::from), doc.attr(n, names::ASYNC).is_some(), doc.attr(n, names::DEFER).is_some())
        };
        match src {
            None => page(vm).scripts.queue.push_back(n),
            Some(src) => {
                let Some(url) = resolve(vm, &src) else {
                    queue_error(vm, n);
                    continue;
                };
                let mode = if is_async {
                    Mode::Async
                } else if is_defer {
                    Mode::Defer
                } else {
                    Mode::Blocking
                };
                match mode {
                    Mode::Blocking => page(vm).scripts.queue.push_back(n),
                    Mode::Defer => page(vm).scripts.deferred.push_back(n),
                    Mode::Async => {}
                }
                let meta = meta_of(vm, n, true);
                fetch(vm, Some(n), url, mode, ModKind::Js, meta);
                let s = &mut page(vm).scripts;
                if let Some(l) = s.loads.last_mut().filter(|l| l.node == Some(n)) {
                    l.gate = s.queue.len() as u32;
                }
            }
        }
    }
    page(vm).scripts.pumping = false;
    pump(vm);
}

/// 文書に入った実行待ちのスクリプトを始める（挿入や属性の変更のあとで呼ぶ）
pub(crate) fn poke(vm: &mut Vm) {
    if !security::context(vm).scripting() {
        return;
    }
    // 種類が合わないスクリプトは、まだ始まっていないことにして残す
    let mut skipped: Vec<u32> = Vec::new();
    loop {
        let found = {
            let p = page(vm);
            let doc = &p.doc;
            p.scripts.pending.iter().copied().find(|i| {
                let n = NodeId::from_index(*i as usize);
                !skipped.contains(i)
                    && doc.is_alive(n)
                    && is_script(doc, n)
                    && crate::shadow::is_connected(doc, n)
                    && (script_src(doc, n).is_some() || doc.children(n).any(|c| doc.kind(c) == NodeKind::Text && !doc.text(c).is_empty()))
            })
        };
        let Some(i) = found else { return };
        let n = NodeId::from_index(i as usize);
        if is_importmap(&page(vm).doc, n) {
            page(vm).scripts.pending.remove(&i);
            run_importmap(vm, n);
            continue;
        }
        let module = is_module(&page(vm).doc, n);
        if !module && (!is_js(&page(vm).doc, n) || for_event_blocked(vm, n)) {
            skipped.push(i);
            continue;
        }
        let p = page(vm);
        p.scripts.pending.remove(&i);
        if module {
            start_module(vm, n, Mode::Async, false);
            continue;
        }
        match script_src(&p.doc, n) {
            Some(src) => match resolve(vm, &src) {
                Some(url) => {
                    let meta = meta_of(vm, n, false);
                    fetch(vm, Some(n), url, Mode::Async, ModKind::Js, meta);
                }
                None => queue_error(vm, n),
            },
            None => {
                let text = inline_text(&p.doc, n);
                let name = p.url.clone();
                if security::inline_script(vm, n, &text) {
                    trust(vm, n, &name);
                    exec(vm, Some(n), text, &name);
                }
            }
        }
    }
}

// ---- 通信の結果（net.rs から。自分の番号なら true） ----

pub(crate) fn on_response(vm: &mut Vm, id: u32, status: u16, headers: &[(String, String)], tainting: Tainting) -> bool {
    if id < INTERNAL {
        return false;
    }
    // ネットワークから来たモジュールの Worker は、自分の応答の決まりに従う
    let root = page(vm).scripts.loads.iter().any(|l| l.id == id && l.kind == ModKind::Js && l.url == page(vm).url);
    if root && crate::workers::inside(vm) {
        let policy: Vec<&str> = headers.iter().filter(|h| h.0.eq_ignore_ascii_case("content-security-policy")).map(|h| h.1.as_str()).collect();
        security::worker_policy(vm, &policy.join(","));
    }
    if let Some(l) = page(vm).scripts.loads.iter_mut().find(|l| l.id == id) {
        l.status = status;
        l.tainting = tainting;
        l.nosniff = security::nosniff(headers);
        let header = headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type"));
        l.charset = header.and_then(|h| fetch::http::ContentType::parse(h.1.as_bytes())).and_then(|c| c.charset);
        l.mime = header.map(|h| String::from(h.1.split(';').next().unwrap_or("").trim()));
    }
    true
}

pub(crate) fn on_data(vm: &mut Vm, id: u32, chunk: &[u8]) -> bool {
    if id < INTERNAL {
        return false;
    }
    if let Some(l) = page(vm).scripts.loads.iter_mut().find(|l| l.id == id) {
        let mut rest = chunk;
        while !rest.is_empty() {
            if l.buf.last().is_none_or(|c| c.len() == c.capacity()) {
                l.buf.push(Vec::with_capacity(CHUNK));
            }
            let last = l.buf.last_mut().unwrap();
            let n = rest.len().min(last.capacity() - last.len());
            last.extend_from_slice(&rest[..n]);
            rest = &rest[n..];
        }
    }
    true
}

pub(crate) fn on_done(vm: &mut Vm, id: u32, error: bool) -> bool {
    if id < INTERNAL {
        return false;
    }
    crate::dom::housekeeping(vm);
    let s = &mut page(vm).scripts;
    let Some(i) = s.loads.iter().position(|l| l.id == id) else { return true };
    s.loads[i].done = Some(!error);
    if s.loads[i].node.is_none() {
        let l = s.loads.remove(i);
        module_arrived(vm, l);
        poll_graphs(vm);
        poll_dynamic(vm);
        events::checkpoint(vm);
    } else if s.loads[i].mode == Mode::Async && s.loads[i].gate <= s.passed {
        let l = s.loads.remove(i);
        finish(vm, l);
    }
    pump(vm);
    true
}

// ---- モジュール ----

/// import の指定子を URL にする（import map を通す）。失敗は "TypeError: ..."
fn resolve_module(vm: &mut Vm, spec: &str, base: &str) -> Result<String, String> {
    let s = &mut page(vm).scripts;
    crate::importmap::resolve(&s.import_map, &mut s.resolved, spec, base)
}

fn is_importmap(doc: &engine::Document, n: NodeId) -> bool {
    doc.attr(n, names::TYPE).is_some_and(|t| t.eq_ignore_ascii_case("importmap"))
}

/// <script type="importmap"> を処理する（登録できなければ error イベントか例外）
fn run_importmap(vm: &mut Vm, n: NodeId) {
    let has_src = page(vm).doc.attr(n, names::SRC).is_some();
    if has_src {
        queue_error(vm, n);
        return;
    }
    let text = inline_text(&page(vm).doc, n);
    let base = base_url(vm);
    let Some(base_u) = crate::url::Url::parse(&base, None) else { return };
    match crate::importmap::parse(vm, &text, &base_u) {
        Ok(m) => {
            let s = &mut page(vm).scripts;
            s.import_map.merge(m, &s.resolved);
        }
        Err(e) => {
            let url = page(vm).url.clone();
            events::report_error_text(vm, &e, &url);
            events::checkpoint(vm);
        }
    }
}

/// type="module" のスクリプトを始める。待ちに入れたら true
fn start_module(vm: &mut Vm, n: NodeId, mode: Mode, parser_inserted: bool) -> bool {
    let (src, text) = {
        let p = page(vm);
        (p.doc.attr(n, names::SRC).map(String::from), inline_text(&p.doc, n))
    };
    let base = base_url(vm);
    let root = match src {
        Some(src) => {
            let Some(url) = resolve(vm, &src) else {
                queue_error(vm, n);
                return false;
            };
            if !page(vm).scripts.modules.contains_key(&url) {
                page(vm).scripts.modules.insert(url.clone(), ModuleState::Fetching);
                let meta = meta_of(vm, n, parser_inserted);
                let credentials = credentials_of(&page(vm).doc, Some(n));
                fetch_with(vm, None, url.clone(), Mode::Async, ModKind::Js, false, meta, credentials);
            }
            url
        }
        None => {
            if !security::inline_script(vm, n, &text) {
                return false;
            }
            trust(vm, n, &base);
            let key = alloc::format!("#inline{}", n.index());
            compile_module(vm, key.clone(), &base, text, false);
            key
        }
    };
    page(vm).scripts.graphs.push(Graph { node: n, root, mode });
    true
}

/// モジュールの本文をコンパイルして、import 先を取りに行く。key はモジュールマップの名前、name は URL
fn compile_module(vm: &mut Vm, key: String, name: &str, text: String, low: bool) {
    let ts = name.split(['?', '#']).next().is_some_and(|path| path.ends_with(".ts"));
    let compiled = if ts { i3engine_js::strip_module_types(&text, name).and_then(|text| vm.module_compile(text, name)) } else { vm.module_compile(text, name) };
    let id = match compiled {
        Ok(id) => id,
        Err(e) => {
            page(vm).scripts.errors.insert(key.clone(), e);
            page(vm).scripts.modules.insert(key, ModuleState::Failed);
            return;
        }
    };
    page(vm).scripts.modules.insert(key, ModuleState::Ready(id));
    init_meta(vm, id, name);
    let requests: Vec<String> = vm.module_requests(id).to_vec();
    for (i, r) in requests.iter().enumerate() {
        let Ok(kind) = request_kind(vm.module_request_attributes(id, i), vm.module_request_phase(id, i)) else { continue };
        let Ok(url) = resolve_module(vm, r, name) else { continue }; // 揃えるときに失敗になる
        let key = mkey(&url, kind);
        if !page(vm).scripts.modules.contains_key(&key) {
            page(vm).scripts.modules.insert(key, ModuleState::Fetching);
            let meta = meta_from(vm, name, &url);
            fetch_with(vm, None, url, Mode::Async, kind, low, meta, Credentials::SameOrigin);
        }
    }
}

/// N.modulePreload(url): modulepreload の取得を始める。0: 届いたら link の hook に知らせる  1: もうある  2: 失敗している
pub(crate) fn module_preload(vm: &mut Vm, el: NodeId, url: String) -> i32 {
    if !security::context(vm).scripting() {
        return 2;
    }
    match page(vm).scripts.modules.get(&url) {
        Some(ModuleState::Ready(_)) => 1,
        Some(ModuleState::Failed) => 2,
        Some(ModuleState::Fetching) => 0,
        None => {
            page(vm).scripts.modules.insert(url.clone(), ModuleState::Fetching);
            let meta = meta_of(vm, el, true);
            let credentials = credentials_of(&page(vm).doc, Some(el));
            fetch_with(vm, None, url, Mode::Async, ModKind::Js, true, meta, credentials);
            0
        }
    }
}

/// 先読みしていたものを、実行が待ち始めた
fn hurry(vm: &Vm, key: &str) {
    let p = page(vm);
    if let Some(l) = p.scripts.loads.iter_mut().find(|l| l.low && l.node.is_none() && mkey(&l.url, l.kind) == key) {
        l.low = false;
        p.embedder.hurry(l.id);
    }
}

/// import 先が届いた
fn module_arrived(vm: &mut Vm, l: Load) {
    let key = mkey(&l.url, l.kind);
    let ok = l.done == Some(true) && (200..300).contains(&l.status);
    let mime_ok = match l.kind {
        // モジュールは JavaScript の MIME タイプでなければ取得の失敗（.ts は型を消して読む）
        ModKind::Js => l.mime.as_deref().is_none_or(|m| is_js_mime(m) || l.url.split(['?', '#']).next().is_some_and(|p| p.ends_with(".ts"))),
        ModKind::Json => l.mime.as_deref().is_none_or(is_json_mime),
        ModKind::Text => true,
        ModKind::Css => l.mime.as_deref().is_none_or(|m| m.eq_ignore_ascii_case("text/css")),
    };
    let sniffed = l.nosniff && match l.kind {
        ModKind::Js => !type_ok(&l),
        ModKind::Css => l.mime.is_none(),
        _ => false,
    };
    if ok && !l.meta.nonce.is_empty() {
        page(vm).scripts.trusted.insert(l.url.clone(), l.meta.nonce.clone());
    }
    if !ok || !mime_ok || sniffed || !integrity_ok(&l) {
        page(vm).scripts.modules.insert(key, ModuleState::Failed);
        if l.kind == ModKind::Js {
            crate::link::module_loaded(vm, &l.url, false);
        }
        return;
    }
    let text = decode(l.buf, None);
    match l.kind {
        ModKind::Js => {
            compile_module(vm, key.clone(), &l.url, text, l.low);
            let ok = !matches!(page(vm).scripts.modules.get(&key), Some(ModuleState::Failed));
            crate::link::module_loaded(vm, &l.url, ok);
        }
        ModKind::Json => match vm.module_json(&text, &l.url) {
            Ok(id) => {
                page(vm).scripts.modules.insert(key, ModuleState::Ready(id));
            }
            Err(e) => {
                page(vm).scripts.errors.insert(key.clone(), e);
                page(vm).scripts.modules.insert(key, ModuleState::Failed);
            }
        },
        ModKind::Text => {
            let id = vm.module_text(&text, &l.url);
            page(vm).scripts.modules.insert(key, ModuleState::Ready(id));
        }
        ModKind::Css => {
            // CSS module script: baseURL を URL にした構築可能な CSSStyleSheet（cssom.js の内部の関数）
            let f = page(vm).elems.css_module;
            let sheet = if vm.heap_is_object(f) {
                let u = vm.new_str(&l.url);
                vm.roots.push(u);
                let t = vm.new_str(&text);
                vm.roots.push(t);
                let r = vm.call(f, Value::UNDEFINED, &[u, t]).map_err(|_| String::from("TypeError: Failed to create a CSS module"));
                vm.roots.truncate(vm.roots.len() - 2);
                r
            } else {
                Err(String::from("TypeError: CSS modules are not supported"))
            };
            match sheet {
                Ok(v) => {
                    vm.roots.push(v);
                    let id = vm.module_synthetic_default(&l.url, v);
                    vm.roots.pop();
                    page(vm).scripts.modules.insert(key, ModuleState::Ready(id));
                }
                Err(e) => {
                    page(vm).scripts.errors.insert(key.clone(), e);
                    page(vm).scripts.modules.insert(key, ModuleState::Failed);
                }
            }
        }
    }
}

/// JSON の MIME タイプか
fn is_json_mime(m: &str) -> bool {
    let m = m.to_ascii_lowercase();
    m == "application/json" || m == "text/json" || (m.contains('/') && m.ends_with("+json"))
}

enum Graphed {
    Pending,
    /// 失敗（わかっていれば例外の文字列・そのモジュールの URL・失敗したモジュールの鍵）
    Failed(Option<(String, String, String)>),
    Ready(u32),
}

/// 根から import 先をたどる
fn graph_ready(vm: &mut Vm, root: &str) -> Graphed {
    let state = |vm: &Vm, key: &str| page(vm).scripts.modules.get(key).copied();
    let failed = |vm: &Vm, key: &str| Graphed::Failed(page(vm).scripts.errors.get(key).map(|e| (e.clone(), String::from(key.split('\u{1}').next().unwrap_or(key)), String::from(key))));
    let root_id = match state(vm, root) {
        None | Some(ModuleState::Fetching) => {
            hurry(vm, root);
            return Graphed::Pending;
        }
        Some(ModuleState::Failed) => return failed(vm, root),
        Some(ModuleState::Ready(id)) => id,
    };
    let mut todo = alloc::vec![(root_id, String::from(root))];
    let mut seen = BTreeSet::new();
    while let Some((id, mkey_self)) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let name = String::from(vm.module_name(id));
        let requests: Vec<String> = vm.module_requests(id).to_vec();
        for (i, r) in requests.iter().enumerate() {
            let kind = match request_kind(vm.module_request_attributes(id, i), vm.module_request_phase(id, i)) {
                Ok(k) => k,
                Err(e) => return Graphed::Failed(Some((e, name, mkey_self))),
            };
            let url = match resolve_module(vm, r, &name) {
                Ok(u) => u,
                Err(e) => return Graphed::Failed(Some((alloc::format!("{} (imported by {})", e, name), name, mkey_self))),
            };
            let url = mkey(&url, kind);
            match state(vm, &url) {
                None | Some(ModuleState::Failed) => return failed(vm, &url),
                Some(ModuleState::Fetching) => {
                    hurry(vm, &url);
                    return Graphed::Pending;
                }
                Some(ModuleState::Ready(dep)) => {
                    vm.module_set_request(id, i, dep);
                    todo.push((dep, url));
                }
            }
        }
    }
    Graphed::Ready(root_id)
}

fn module_fulfilled(_: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}

fn module_rejected(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    events::report_exception(vm, args.first().copied().unwrap_or(Value::UNDEFINED));
    Ok(Value::UNDEFINED)
}

/// 揃っていれば、つないで評価する（load・error も出す）。まだなら false
fn run_graph(vm: &mut Vm, node: NodeId) -> bool {
    let Some(i) = page(vm).scripts.graphs.iter().position(|g| g.node == node) else { return true };
    let root = page(vm).scripts.graphs[i].root.clone();
    let ready = graph_ready(vm, &root);
    if matches!(ready, Graphed::Pending) {
        return false;
    }
    page(vm).scripts.graphs.remove(i);
    let p = page(vm);
    if !p.doc.is_alive(node) {
        return true;
    }
    let external = p.doc.attr(node, names::SRC).is_some();
    let w = crate::binding::wrap(vm, node);
    vm.roots.push(w);
    match ready {
        Graphed::Ready(id) => {
            let name = String::from(vm.module_name(id));
            match vm.module_link(id).and_then(|_| vm.module_evaluate_promise(id)) {
                // 評価の拒否は例外として報告する（トップレベル await の拒否も）
                Ok(p) => {
                    vm.roots.push(p);
                    let ful = i3engine_js::builtins::host_closure(vm, "", 1, module_fulfilled, Value::UNDEFINED);
                    vm.roots.push(ful);
                    let rej = i3engine_js::builtins::host_closure(vm, "", 1, module_rejected, Value::UNDEFINED);
                    i3engine_js::builtins::promise::perform_then(vm, p, ful, rej, None);
                    vm.roots.truncate(vm.roots.len() - 2);
                }
                Err(e) => events::report_error_text(vm, &e, &name),
            }
            events::checkpoint(vm);
            if external {
                events::fire(vm, Target::Node(node), "load", false, false);
            }
        }
        Graphed::Failed(e) => {
            // 構文エラーなどは例外として報告し、取得の失敗なら error イベントを出す
            match e {
                Some((text, name, key)) => {
                    let ekey = alloc::format!("{}\u{0}{}", key, text);
                    let obj = match page(vm).scripts.error_objs.get(&ekey) {
                        Some(&v) => v,
                        None => {
                            let v = vm.error_from_text(&text);
                            page(vm).scripts.error_objs.insert(ekey, v);
                            v
                        }
                    };
                    events::report_error_value(vm, &text, &name, obj);
                    events::checkpoint(vm);
                    if external {
                        events::fire(vm, Target::Node(node), "load", false, false);
                    }
                }
                None => {
                    events::fire(vm, Target::Node(node), "error", false, false);
                }
            }
        }
        Graphed::Pending => {}
    }
    vm.roots.pop();
    events::checkpoint(vm);
    true
}

/// async のモジュールのスクリプトを、揃ったものから動かす
fn poll_graphs(vm: &mut Vm) {
    loop {
        let ready = page(vm).scripts.graphs.iter().filter(|g| g.mode == Mode::Async).map(|g| g.node).find(|&n| {
            let root = page(vm).scripts.graphs.iter().find(|g| g.node == n).unwrap().root.clone();
            !matches!(graph_ready(vm, &root), Graphed::Pending)
        });
        let Some(n) = ready else { return };
        run_graph(vm, n);
    }
}

/// import() の要求を受けて、読み込みを始める（HostLoadImportedModule）。マイクロタスクのあとに呼ぶ
pub(crate) fn take_imports(vm: &mut Vm) -> bool {
    let reqs = vm.take_import_requests();
    let any = !reqs.is_empty();
    for r in reqs {
        // 参照元が URL でなければ（タイマーの文字列など）文書の URL を基準にする
        let base = if r.referrer == page(vm).url || crate::url::Url::parse(&r.referrer, None).is_none() { base_url(vm) } else { r.referrer.clone() };
        let kind = match request_kind(&r.attributes, r.phase) {
            Ok(k) => k,
            Err(e) => {
                vm.import_finish(r.id, Err(e));
                continue;
            }
        };
        let url = match resolve_module(vm, &r.specifier, &base) {
            Ok(u) => u,
            Err(e) => {
                vm.import_finish(r.id, Err(e));
                continue;
            }
        };
        let key = mkey(&url, kind);
        if !page(vm).scripts.modules.contains_key(&key) {
            page(vm).scripts.modules.insert(key.clone(), ModuleState::Fetching);
            let meta = meta_from(vm, &r.referrer, &url);
            fetch(vm, None, url, Mode::Async, kind, meta);
        }
        page(vm).scripts.dynamic.push(DynamicImport { id: r.id, root: key });
    }
    poll_dynamic(vm) || any
}

/// 揃った import() に答える
fn poll_dynamic(vm: &mut Vm) -> bool {
    let mut i = 0;
    let mut answered = false;
    while i < page(vm).scripts.dynamic.len() {
        let root = page(vm).scripts.dynamic[i].root.clone();
        let res = match graph_ready(vm, &root) {
            Graphed::Pending => {
                i += 1;
                continue;
            }
            Graphed::Ready(m) => Ok(m),
            Graphed::Failed(Some((text, _, _))) => Err(text),
            Graphed::Failed(None) => Err(alloc::format!("TypeError: Failed to fetch dynamically imported module: {}", root.split('\u{1}').next().unwrap_or(&root))),
        };
        let d = page(vm).scripts.dynamic.remove(i);
        vm.import_finish(d.id, res);
        answered = true;
    }
    answered
}

fn current_script(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_node(vm, this)?;
    let c = page(vm).scripts.current;
    Ok(wrap_opt(vm, c))
}

pub(crate) fn init(vm: &mut Vm) {
    let doc = proto(vm, iface::DOCUMENT);
    accessor(vm, doc, "currentScript", Some(current_script), None);
}
