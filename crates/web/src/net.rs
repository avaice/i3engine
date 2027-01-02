//! ネットワーク（fetch / XHR）の窓口
//!
//! 通信そのものはブラウザのアプリが非同期でやる。JS 側（js/*.js）が Request/Response/XHR を組み、
//! 下請けとして `Embedder::fetch` を呼ぶ。データが届いたら、アプリが次の 3 つを呼ぶ:
//! `net_response` → `net_data`（何度でも）→ `net_done`。呼ぶたびにマイクロタスクまで回す。

use alloc::string::String;
use alloc::vec::Vec;

use engine::names;
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::encoding::{bytes_of, new_u8};
use crate::mainfetch;
use crate::page;
use crate::security::{self, Client, Kind, ScriptMeta};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Credentials {
    Omit,
    SameOrigin,
    Include,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Redirect {
    Follow,
    Error,
    Manual,
}

/// <meta name=referrer> の値
pub fn referrer_policy(doc: &engine::Document) -> Option<&str> {
    let html = doc.children(doc.root()).find(|&n| doc.is_html(n, names::HTML))?;
    let head = doc.children(html).find(|&n| doc.is_html(n, names::HEAD))?;
    let metas = doc.children(head).filter(|&n| doc.is_html(n, names::META) && doc.attr(n, names::NAME).is_some_and(|v| v.eq_ignore_ascii_case("referrer")));
    metas.filter_map(|n| doc.attr(n, names::CONTENT)).filter(|v| !v.trim().is_empty()).last()
}

/// 応答の見せ方（Fetch の response tainting）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tainting {
    Basic,
    Cors,
    Opaque,
    /// redirect: "manual" で止まったリダイレクト
    Redirect,
}

/// アプリに渡すリクエスト（URL は絶対 URL）。送る前とリダイレクトのたびに `security::check` を通すこと
#[derive(Clone)]
pub struct NetRequest {
    pub method: String,
    pub url: String,
    /// fetch() と XMLHttpRequest では、CORS の Origin・プリフライトの Access-Control-Request-* もここに入る
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Cookie を送り、受けた Set-Cookie を保存するか（fetch() と XMLHttpRequest の SameOrigin は、同一オリジンへの通信でだけ来る）
    pub credentials: Credentials,
    /// Manual: 3xx をそのまま返す（追わない）。fetch() と XMLHttpRequest は Manual で来て、リダイレクトと
    /// その CORS の検査はエンジンがする。アプリが追った場合は最後の応答だけで判断する
    pub redirect: Redirect,
    /// 要求元
    pub client: Client,
    /// <script> の nonce など（CSP の判定に使う）
    pub script: Option<ScriptMeta>,
    /// 文書の referrer policy（指定がなければ空）
    pub referrer_policy: String,
    /// XMLHttpRequest からか
    pub xhr: bool,
    /// 何に使うか（Fetch の destination。fetch() や XMLHttpRequest は empty）
    pub dest: &'static str,
    /// Fetch の request mode
    pub mode: &'static str,
    /// 先読み（link rel=preload / modulepreload）。ほかの通信のあとに回す
    pub low: bool,
    /// 結果を覚えておき、同じものを取る次の通信に使う（link rel=preload）
    pub keep: bool,
}

impl NetRequest {
    pub fn kind(&self) -> Kind {
        Kind::of(self.dest)
    }

    /// 送ってよいか（`security::check`）
    pub fn check(&self, url: &crate::url::Url, redirected: bool) -> Result<(), &'static str> {
        if self.mode == "same-origin" && !self.client.same_origin(url) {
            return Err("net::ERR_FAILED");
        }
        security::check(&self.client, self.kind(), self.script.as_ref(), self.mode == "cors", url, redirected)
    }
}

/// 結果を JS に渡す関数（prelude が登録する）
pub(crate) struct NetState {
    pub dispatch: Value,
    /// JS が始めた、終わっていない通信
    open: Vec<Open>,
    /// fetch() と XMLHttpRequest の通信（CORS・リダイレクトをエンジンが扱う）
    pub(crate) flows: mainfetch::Flows,
}

impl NetState {
    pub fn new() -> NetState {
        NetState { dispatch: Value::UNDEFINED, open: Vec::new(), flows: mainfetch::Flows::default() }
    }
}

struct Open {
    id: u32,
    dest: &'static str,
    include: bool,
    keep: bool,
    tainting: Tainting,
    status: u16,
    /// 別のサイトのスタイルシートに使う Content-Type と nosniff
    mime: String,
    nosniff: bool,
    /// 別のサイトの中身。JS には開けられない形（`seal`）で渡す
    held: Vec<u8>,
}

/// 応答の見せ方。url は最終的な URL（途中のリダイレクトで別のサイトを通った通信は、アプリが自分で決める）
pub fn tainting(req: &NetRequest, url: &str) -> Tainting {
    match crate::url::Url::parse(url, None) {
        Some(url) if url.scheme == "data" || req.client.same_origin(&url) => Tainting::Basic,
        _ if req.mode == "no-cors" => Tainting::Opaque,
        _ => Tainting::Cors,
    }
}

const TAG_SEALED: i32 = 21;

/// 別のサイトの中身を、JS に読めないまま持たせるもの（<img> の中身や、それを描いた canvas の画素）
pub(crate) fn seal(vm: &mut Vm, bytes: Value) -> Value {
    let base = vm.roots.len();
    vm.roots.push(bytes);
    let proto = vm.new_plain();
    vm.roots.push(proto);
    let shape = vm.exotic_shape(proto, 3);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_SEALED));
    vm.set_fixed(o, 1, bytes);
    vm.roots.truncate(base);
    o
}

/// バイト列か seal したもの。seal したものなら true も返す
pub(crate) fn unseal(vm: &Vm, v: Value) -> Option<(&'static mut [u8], bool)> {
    if vm.heap_is_object(v) && vm.obj_kind(v) == i3engine_js::shape::ObjKind::Host {
        return if vm.fixed(v, 0) == vm.host_value(TAG_SEALED) { bytes_of(vm, vm.fixed(v, 1)).map(|b| (b, true)) } else { None };
    }
    bytes_of(vm, v).map(|b| (b, false))
}

/// URL.createObjectURL で登録したもの（Blob・MediaSource など）。なければ None
pub fn object_url_target(vm: &mut Vm, url: &str) -> Option<Value> {
    let f = page(vm).storage.object_url_lookup?;
    let u = vm.new_str(url);
    vm.roots.push(u);
    let r = vm.call(f, Value::UNDEFINED, &[u]);
    vm.roots.pop();
    match r {
        Ok(v) if v != Value::UNDEFINED => Some(v),
        _ => None,
    }
}

/// blob: の URL の中身（Uint8Array）と種類（文字列）。Blob でなければ None
pub(crate) fn blob_of(vm: &mut Vm, url: &str) -> Option<(Value, Value)> {
    let f = page(vm).storage.blob_lookup?;
    let u = vm.new_str(url);
    vm.roots.push(u);
    let r = vm.call(f, Value::UNDEFINED, &[u]);
    vm.roots.pop();
    let pair = r.ok().filter(|&v| vm.is_array(v))?;
    let &[data, mime] = vm.array_values(pair).as_slice() else { return None };
    // 種類は、ページが Blob.prototype を書き換えると文字列でなくなる
    (bytes_of(vm, data).is_some() && vm.is_string(mime)).then_some((data, mime))
}

/// blob_of が使う JS の関数の登録（prelude から）
fn set_blob_lookup(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).storage.blob_lookup = Some(f);
    Ok(Value::UNDEFINED)
}

/// object URL を引く JS の関数の登録（prelude から）
pub(crate) fn set_object_url_lookup(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).storage.object_url_lookup = Some(f);
    Ok(Value::UNDEFINED)
}

fn net_fetch(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    // (id, method, url, headersFlat, body, credentials, redirect, xhr, mode, dest, referrerPolicy, preload, nonce を持つ要素,
    //  fetch() か XHR か, プリフライトを必ず送るか)
    let id = vm.to_number(arg(args, 0))? as u32;
    let method = rs(vm, arg(args, 1))?;
    if !is_token(&method) || ["CONNECT", "TRACE", "TRACK"].iter().any(|m| method.eq_ignore_ascii_case(m)) {
        return Err(vm.type_error("Failed to fetch"));
    }
    let url = rs(vm, arg(args, 2))?;
    let flat = arg(args, 3);
    let mut headers = Vec::new();
    if vm.is_array(flat) {
        let items = vm.array_values(flat);
        for pair in items.chunks(2) {
            if pair.len() == 2 {
                let k = rs(vm, pair[0])?;
                let v = rs(vm, pair[1])?;
                if is_token(&k) && !forbidden(&k) && !v.contains(['\0', '\r', '\n']) {
                    headers.push((k, v));
                }
            }
        }
    }
    let body = match bytes_of(vm, arg(args, 4)) {
        Some(b) => b.to_vec(),
        None => Vec::new(),
    };
    let credentials = match vm.to_number(arg(args, 5))? as i32 {
        0 => Credentials::Omit,
        2 => Credentials::Include,
        _ => Credentials::SameOrigin,
    };
    let redirect = match vm.to_number(arg(args, 6))? as i32 {
        1 => Redirect::Error,
        2 => Redirect::Manual,
        _ => Redirect::Follow,
    };
    let xhr = vm.to_boolean(arg(args, 7));
    let pick = |vm: &mut Vm, v: Value, list: &[&'static str]| -> R<&'static str> {
        let s = rs(vm, v)?;
        Ok(list.iter().find(|&&name| name == s).copied().unwrap_or(list[0]))
    };
    let mode = pick(vm, arg(args, 8), &["cors", "no-cors", "same-origin"])?;
    let dest = pick(vm, arg(args, 9), &["empty", "style", "image", "script", "font", "track"])?;
    let policy = if arg(args, 10) == Value::UNDEFINED { String::new() } else { rs(vm, arg(args, 10))? };
    let keep = vm.to_boolean(arg(args, 11));
    let script = if arg(args, 12) == Value::UNDEFINED { None } else {
        let element = crate::binding::this_node(vm, arg(args, 12))?;
        Some(ScriptMeta { nonce: security::nonce(vm, element), ..Default::default() })
    };
    let main = vm.to_boolean(arg(args, 13));
    let force_preflight = vm.to_boolean(arg(args, 14));
    if main {
        // fetch() と XMLHttpRequest: CORS・リダイレクトは mainfetch.rs が扱う
        if mode == "no-cors" {
            if !matches!(method.as_str(), "GET" | "HEAD" | "POST") {
                return Err(vm.type_error("Failed to fetch"));
            }
            headers.retain(|(k, v)| matches!(k.to_ascii_lowercase().as_str(), "accept" | "accept-language" | "content-language" | "content-type") && security::simple_header(k, v));
        }
        for h in headers.iter_mut() {
            h.0.make_ascii_lowercase();
        }
        let p = page(vm);
        let referrer_policy = if policy.is_empty() { String::from(referrer_policy(&p.doc).unwrap_or("")) } else { policy };
        p.net.open.push(Open { id, dest, include: credentials == Credentials::Include, keep: false, tainting: Tainting::Basic, status: 0, mime: String::new(), nosniff: false, held: Vec::new() });
        let q = mainfetch::Query { method, headers, body, mode, credentials, redirect, dest, referrer_policy, xhr, preflight: force_preflight, script };
        mainfetch::start(vm, id, url, q);
        return Ok(Value::UNDEFINED);
    }
    let client = security::client(vm);
    let p = page(vm);
    let referrer_policy = if policy.is_empty() { String::from(referrer_policy(&p.doc).unwrap_or("")) } else { policy };
    let req = NetRequest { method, url, headers, body, credentials, redirect, client, script, referrer_policy, xhr, dest, mode, low: keep, keep };
    p.net.open.push(Open { id, dest, include: credentials == Credentials::Include, keep, tainting: Tainting::Basic, status: 0, mime: String::new(), nosniff: false, held: Vec::new() });
    p.embedder.fetch(id, &req);
    Ok(Value::UNDEFINED)
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// スクリプトが決められないヘッダー（forbidden request-header）
fn forbidden(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("sec-") || name.starts_with("proxy-")
        || matches!(name.as_str(), "accept-charset" | "accept-encoding" | "access-control-request-headers" | "access-control-request-method" | "connection" | "content-length" | "cookie" | "cookie2" | "date" | "dnt" | "expect" | "host" | "keep-alive" | "origin" | "referer" | "set-cookie" | "te" | "trailer" | "transfer-encoding" | "upgrade" | "via")
}

/// CORS の応答のうち、スクリプトに見せるヘッダーか
fn exposed(name: &str, headers: &[(String, String)], include: bool) -> bool {
    let list = headers.iter().filter(|h| h.0.eq_ignore_ascii_case("access-control-expose-headers")).flat_map(|h| h.1.split(',')).map(str::trim);
    ["cache-control", "content-language", "content-length", "content-type", "expires", "last-modified", "pragma"].iter().any(|safe| name.eq_ignore_ascii_case(safe))
        || list.into_iter().any(|word| word.eq_ignore_ascii_case(name) || word == "*" && !include)
}

fn net_abort(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let flow = mainfetch::abort(vm, id);
    let p = page(vm);
    p.net.open.retain(|open| open.id != id);
    if !flow && id < crate::script::INTERNAL {
        p.embedder.abort(id);
    }
    Ok(Value::UNDEFINED)
}

fn cors(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(page(vm).embedder.cors()))
}

fn rs(vm: &mut Vm, v: Value) -> R<String> {
    let s = vm.to_string(v)?;
    Ok(vm.to_rust(s))
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "netFetch", 8, net_fetch);
    builtins::method(vm, n, "netAbort", 1, net_abort);
    builtins::method(vm, n, "netCors", 0, cors);
    builtins::method(vm, n, "setObjectURLLookup", 1, set_object_url_lookup);
    builtins::method(vm, n, "setBlobLookup", 1, set_blob_lookup);
}

/// JS の dispatch(id, kind, a) を呼ぶ。kind: 0 応答、1 データ、2 終わり
fn dispatch(vm: &mut Vm, id: u32, kind: i32, a: Value) {
    let f = page(vm).net.dispatch;
    if f == Value::UNDEFINED {
        return;
    }
    let base = vm.roots.len();
    vm.roots.push(a);
    crate::window::call_callback(vm, f, &[Value::smi(id as i32), Value::smi(kind), a]);
    vm.roots.truncate(base);
}

/// 応答のヘッダーまで届いた。url は最終的な URL（リダイレクト後）
pub fn net_response(vm: &mut Vm, id: u32, status: u16, status_text: &str, headers: &[(String, String)], url: &str, tainting: Tainting) {
    vm.note_stack();
    if mainfetch::on_response(vm, id, status, status_text, headers, url) || crate::script::on_response(vm, id, status, headers, tainting) {
        return;
    }
    deliver(vm, id, status, status_text, headers, url, tainting, false);
}

/// 応答の頭を JS に渡す。種類の数に、リダイレクトを経たなら 4 を足す
pub(crate) fn deliver(vm: &mut Vm, id: u32, status: u16, status_text: &str, headers: &[(String, String)], url: &str, tainting: Tainting, redirected: bool) {
    let Some(open) = page(vm).net.open.iter_mut().find(|open| open.id == id) else { return };
    open.tainting = tainting;
    open.status = status;
    if tainting == Tainting::Opaque {
        open.mime = headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map(|h| h.1.clone()).unwrap_or_default();
        open.nosniff = security::nosniff(headers);
    }
    let (dest, include) = (open.dest, open.include);
    let hidden = matches!(tainting, Tainting::Opaque | Tainting::Redirect);
    let (status, status_text) = if hidden { (0, "") } else { (status, status_text) };
    let url = if tainting == Tainting::Opaque { "" } else { url };
    // Set-Cookie はどの応答でもスクリプトに見せない（forbidden response-header name）
    let shown = |name: &str| !name.eq_ignore_ascii_case("set-cookie") && !name.eq_ignore_ascii_case("set-cookie2") && match tainting {
        Tainting::Basic => true,
        // スタイルシートは X-Content-Type-Options も見る（link.js）
        Tainting::Cors => exposed(name, headers, include) || dest == "style" && name.eq_ignore_ascii_case("x-content-type-options"),
        _ => false,
    };
    let base = vm.roots.len();
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    vm.array_push(arr, Value::smi(status as i32));
    let t = vm.new_str(status_text);
    vm.array_push(arr, t);
    let u = vm.new_str(url);
    vm.array_push(arr, u);
    vm.array_push(arr, Value::smi(tainting as i32 | if redirected { 4 } else { 0 }));
    for (k, v) in headers.iter().filter(|h| shown(&h.0)) {
        let k = vm.new_str(k);
        vm.array_push(arr, k);
        let v = vm.new_str(v);
        vm.array_push(arr, v);
    }
    vm.roots.truncate(base);
    dispatch(vm, id, 0, arr);
}

/// 本文の一部が届いた
pub fn net_data(vm: &mut Vm, id: u32, chunk: &[u8]) {
    vm.note_stack();
    if mainfetch::on_data(vm, id, chunk) || crate::script::on_data(vm, id, chunk) {
        return;
    }
    data(vm, id, chunk);
}

pub(crate) fn data(vm: &mut Vm, id: u32, chunk: &[u8]) {
    let Some(open) = page(vm).net.open.iter_mut().find(|open| open.id == id) else { return };
    if matches!(open.tainting, Tainting::Opaque | Tainting::Redirect) {
        if open.tainting == Tainting::Opaque && matches!(open.dest, "image" | "script") && !open.keep {
            open.held.extend_from_slice(chunk);
        }
        return;
    }
    match new_u8(vm, chunk) {
        Ok(u8a) => dispatch(vm, id, 1, u8a),
        Err(_) => {
            // 受け取れない（JS のヒープが足りない）: 黙って捨てずに通信の失敗にする
            if !mainfetch::abort(vm, id) {
                page(vm).embedder.abort(id);
            }
            finish(vm, id, Some("net::ERR_INSUFFICIENT_RESOURCES"));
        }
    }
}

/// 終わり。error が Some なら通信の失敗（接続できない・途中で切れた など）
pub fn net_done(vm: &mut Vm, id: u32, error: Option<&str>) {
    vm.note_stack();
    if mainfetch::on_done(vm, id, error) || crate::script::on_done(vm, id, error.is_some()) {
        return;
    }
    finish(vm, id, error);
}

pub(crate) fn finish(vm: &mut Vm, id: u32, error: Option<&str>) {
    let list = &mut page(vm).net.open;
    let Some(at) = list.iter().position(|open| open.id == id) else { return };
    let open = list.remove(at);
    let mut error = error;
    if error.is_none() && open.tainting == Tainting::Opaque {
        let ok = (200..300).contains(&open.status);
        if open.keep && !ok {
            error = Some("net::ERR_FAILED");
        } else if open.dest == "image" && !open.keep || open.dest == "script" && !open.keep && ok && crate::script::is_js_type(&open.mime) {
            let Ok(bytes) = new_u8(vm, &open.held) else { return dispatch_done(vm, id, Some("net::ERR_INSUFFICIENT_RESOURCES")) };
            let sealed = seal(vm, bytes);
            dispatch(vm, id, 1, sealed);
        } else if !open.keep && (open.dest == "script" || open.dest == "style" && !(ok && sheet_type_ok(&open.mime, open.nosniff))) {
            // シートの中身は CSSOM に渡さない（分かるのは load か error かだけ）
            error = Some("net::ERR_FAILED");
        }
    }
    dispatch_done(vm, id, error);
}

/// 別のサイトのスタイルシートとして使える Content-Type か
/// 別のサイトのスタイルシートとして使ってよい Content-Type か
pub fn sheet_type_ok(mime: &str, nosniff: bool) -> bool {
    let essence = mime.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("text/css") || !nosniff && !essence.contains('/')
}

fn dispatch_done(vm: &mut Vm, id: u32, error: Option<&str>) {
    let a = match error {
        Some(e) => vm.new_str(e),
        None => Value::UNDEFINED,
    };
    dispatch(vm, id, 2, a);
}

/// dispatch 関数の登録（prelude から）
pub(crate) fn set_dispatch(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).net.dispatch = f;
    Ok(Value::UNDEFINED)
}
