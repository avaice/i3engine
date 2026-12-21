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
use crate::page;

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

/// アプリに渡すリクエスト（URL は絶対 URL。http/https のみ来る）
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
    /// 文書の URL（Referer / Origin 用）
    pub referrer: String,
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

/// 結果を JS に渡す関数（prelude が登録する）
pub(crate) struct NetState {
    pub dispatch: Value,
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

/// object URL を引く JS の関数の登録（prelude から）
pub(crate) fn set_object_url_lookup(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).storage.object_url_lookup = Some(f);
    Ok(Value::UNDEFINED)
}

fn net_fetch(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    // (id, method, url, headersFlat, body, credentials, redirect, xhr, mode, dest, referrerPolicy, preload)
    let id = vm.to_number(arg(args, 0))? as u32;
    let method = rs(vm, arg(args, 1))?;
    let url = rs(vm, arg(args, 2))?;
    let flat = arg(args, 3);
    let mut headers = Vec::new();
    if vm.is_array(flat) {
        let items = vm.array_values(flat);
        for pair in items.chunks(2) {
            if pair.len() == 2 {
                let k = rs(vm, pair[0])?;
                let v = rs(vm, pair[1])?;
                headers.push((k, v));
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
    let p = page(vm);
    let referrer = p.url.clone();
    let referrer_policy = if policy.is_empty() { String::from(referrer_policy(&p.doc).unwrap_or("")) } else { policy };
    let req = NetRequest { method, url, headers, body, credentials, redirect, referrer, referrer_policy, xhr, dest, mode, low: keep, keep };
    p.embedder.fetch(id, &req);
    Ok(Value::UNDEFINED)
}

fn net_abort(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    page(vm).embedder.abort(id);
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
pub fn net_response(vm: &mut Vm, id: u32, status: u16, status_text: &str, headers: &[(String, String)], url: &str) {
    vm.note_stack();
    if crate::script::on_response(vm, id, status, headers) {
        return;
    }
    let base = vm.roots.len();
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    vm.array_push(arr, Value::smi(status as i32));
    let t = vm.new_str(status_text);
    vm.array_push(arr, t);
    let u = vm.new_str(url);
    vm.array_push(arr, u);
    for (k, v) in headers {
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
    if crate::script::on_data(vm, id, chunk) {
        return;
    }
    match new_u8(vm, chunk) {
        Ok(u8a) => dispatch(vm, id, 1, u8a),
        Err(_) => {
            // 受け取れない（JS のヒープが足りない）: 黙って捨てずに通信の失敗にする
            page(vm).embedder.abort(id);
            net_done(vm, id, Some("net::ERR_INSUFFICIENT_RESOURCES"));
        }
    }
}

/// 終わり。error が Some なら通信の失敗（接続できない・途中で切れた など）
pub fn net_done(vm: &mut Vm, id: u32, error: Option<&str>) {
    vm.note_stack();
    if crate::script::on_done(vm, id, error.is_some()) {
        return;
    }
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
