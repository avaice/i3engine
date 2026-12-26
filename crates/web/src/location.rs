//! URL・location・history・環境（ウィンドウの大きさ、navigator）・cookie の下請け（JS から N.* で呼ぶ）

use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::page;
use crate::security::Sandbox;
use crate::url::{self, Url};

/// 履歴の項目
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryEntry {
    pub url: String,
    /// history.state を文字にしたもの（frame.js の packValue）。null なら空
    pub state: String,
    /// history.scrollRestoration が manual か
    pub manual: bool,
}

/// 同じ文書の中での、履歴の変わり方
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryStep {
    /// 今の項目の次に足した（先にあった項目は消える）
    Push,
    /// 今の項目と置き換えた
    Replace,
    /// この数だけたどった
    Traverse(i32),
    /// 今の項目の scrollRestoration だけが変わった
    Restoration,
}

/// ウィンドウと画面の様子（アプリが答える）
#[derive(Clone, Debug)]
pub struct Environment {
    pub inner_width: f64,
    pub inner_height: f64,
    pub outer_width: f64,
    pub outer_height: f64,
    pub screen_width: f64,
    pub screen_height: f64,
    pub device_pixel_ratio: f64,
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// prefers-color-scheme: dark
    pub dark: bool,
    pub reduced_motion: bool,
    /// navigator.language（languages は「これ, en」）
    pub language: String,
}

impl Default for Environment {
    fn default() -> Self {
        Environment {
            inner_width: 1024.0,
            inner_height: 768.0,
            outer_width: 1024.0,
            outer_height: 768.0,
            screen_width: 1024.0,
            screen_height: 768.0,
            device_pixel_ratio: 1.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            dark: false,
            reduced_motion: false,
            language: String::from("en-US"),
        }
    }
}

/// 最近のデスクトップ Chrome に見せる
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn rs(vm: &mut Vm, v: Value) -> R<String> {
    let s = vm.to_string(v)?;
    Ok(vm.to_rust(s))
}

/// urlParse(input, base?) → 正規化した href か undefined
fn url_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let input = rs(vm, arg(args, 0))?;
    let base = if arg(args, 1) == Value::UNDEFINED {
        None
    } else {
        let b = rs(vm, arg(args, 1))?;
        match Url::parse(&b, None) {
            Some(u) => Some(u),
            None => return Ok(Value::UNDEFINED),
        }
    };
    Ok(match Url::parse(&input, base.as_ref()) {
        Some(u) => vm.new_str(&u.href()),
        None => Value::UNDEFINED,
    })
}

/// urlParts(href) → [protocol, username, password, host, hostname, port, pathname, search, hash, origin]
fn url_parts(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let h = rs(vm, arg(args, 0))?;
    let Some(u) = Url::parse(&h, None) else { return Ok(Value::UNDEFINED) };
    let port = u.port.map(|p| alloc::format!("{}", p)).unwrap_or_default();
    let parts = [u.protocol(), u.username.clone(), u.password.clone(), u.host_port(), u.hostname(), port, u.pathname(), u.search(), u.hash(), u.origin()];
    let arr = vm.new_array(0);
    let base = vm.roots.len();
    vm.roots.push(arr);
    for p in &parts {
        let s = vm.new_str(p);
        vm.array_push(arr, s);
    }
    vm.roots.truncate(base);
    Ok(arr)
}

/// urlSet(href, which, value) → 新しい href。which: 0 protocol 1 username 2 password 3 host 4 hostname 5 port 6 pathname 7 search 8 hash
fn url_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let h = rs(vm, arg(args, 0))?;
    let which = vm.to_number(arg(args, 1))? as i32;
    let v = rs(vm, arg(args, 2))?;
    let Some(mut u) = Url::parse(&h, None) else { return Ok(arg(args, 0)) };
    match which {
        0 => u.set_protocol(&v),
        1 => u.set_username(&v),
        2 => u.set_password(&v),
        3 => u.set_host(&v),
        4 => u.set_hostname(&v),
        5 => u.set_port(&v),
        6 => u.set_pathname(&v),
        7 => u.set_search(&v),
        _ => u.set_hash(&v),
    }
    Ok(vm.new_str(&u.href()))
}

fn form_enc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = rs(vm, arg(args, 0))?;
    let e = url::encode_str(&s, url::Set::Form);
    Ok(vm.new_str(&e))
}

fn form_dec(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = rs(vm, arg(args, 0))?;
    let e = url::form_decode(&s);
    Ok(vm.new_str(&e))
}

fn get_url(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let u = page(vm).url.clone();
    Ok(vm.new_str(&u))
}

/// 文書の URL を url に変えてよいか（出どころが変わるなら、できない）。JS の検査はページが差し替えられるので、ここでも確かめる
fn may_become(vm: &Vm, url: &str) -> bool {
    let now = &page(vm).url;
    let (Some(new), Some(old)) = (Url::parse(url, None), Url::parse(now, None)) else { return url == now };
    if old.origin() == "null" { new.serialize(false) == old.serialize(false) } else { new.origin() == old.origin() && new.scheme == old.scheme }
}

fn refuse_url(vm: &mut Vm) -> Value {
    crate::encoding::dom_error(vm, "The document's URL cannot be changed to a different origin.", "SecurityError")
}

/// setUrl(href): 文書の URL を（pushState などで）変える。アプリには知らせない
fn set_url(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let u = rs(vm, arg(args, 0))?;
    if !may_become(vm, &u) {
        return Err(refuse_url(vm));
    }
    page(vm).url = u;
    Ok(Value::UNDEFINED)
}

fn navigate(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let u = rs(vm, arg(args, 0))?;
    let replace = vm.to_boolean(arg(args, 1));
    if Url::parse(&u, None).is_some_and(|url| matches!(&*url.scheme, "http" | "https" | "file" | "about" | "blob" | "data")) {
        crate::refresh::leave(vm);
    }
    page(vm).embedder.navigate(&u, replace);
    Ok(Value::UNDEFINED)
}

fn reload(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    crate::refresh::leave(vm);
    page(vm).embedder.reload();
    Ok(Value::UNDEFINED)
}

/// histUpdate(url, kind, state, delta, manual): kind は env.js の HIST_*
fn hist_update(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let u = rs(vm, arg(args, 0))?;
    if !may_become(vm, &u) {
        return Err(refuse_url(vm));
    }
    let step = match vm.to_number(arg(args, 1))? as u8 {
        0 => HistoryStep::Push,
        1 => HistoryStep::Replace,
        2 => HistoryStep::Traverse(vm.to_number(arg(args, 3))? as i32),
        _ => HistoryStep::Restoration,
    };
    let state = rs(vm, arg(args, 2))?;
    let manual = vm.to_boolean(arg(args, 4));
    page(vm).embedder.history_change(step, &HistoryEntry { url: u, state, manual });
    Ok(Value::UNDEFINED)
}

/// leave(): 別の文書への移動を、これから頼む
fn leave(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    crate::refresh::leave(vm);
    Ok(Value::UNDEFINED)
}

fn hist_go(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = vm.to_number(arg(args, 0))? as i32;
    page(vm).embedder.history_go(d);
    Ok(Value::UNDEFINED)
}

/// loaded(): load イベントを出し終えたか
fn loaded(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(crate::events::loaded(vm)))
}

/// fragment(scroll): :target を今の URL に合わせ、scroll なら # が指すところへ動く
fn fragment(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    crate::geometry::indicate(vm);
    if vm.to_boolean(arg(args, 0)) {
        crate::geometry::scroll_to_fragment(vm, false);
    } else {
        crate::geometry::update_target(vm);
    }
    Ok(Value::UNDEFINED)
}

fn env(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let e = page(vm).embedder.environment();
    let arr = vm.new_array(0);
    let base = vm.roots.len();
    vm.roots.push(arr);
    for x in [
        e.inner_width,
        e.inner_height,
        e.outer_width,
        e.outer_height,
        e.screen_width,
        e.screen_height,
        e.device_pixel_ratio,
        e.scroll_x,
        e.scroll_y,
        e.dark as i32 as f64,
        e.reduced_motion as i32 as f64,
    ] {
        let v = vm.number(x);
        vm.array_push(arr, v);
    }
    let l = vm.new_str(&e.language);
    vm.array_push(arr, l);
    let scripting = crate::security::context(vm).scripting();
    vm.array_push(arr, Value::bool(scripting));
    vm.roots.truncate(base);
    Ok(arr)
}

fn resize_window(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let width = vm.to_number(arg(args, 0))?;
    let height = vm.to_number(arg(args, 1))?;
    page(vm).embedder.resize_window(width, height);
    Ok(Value::UNDEFINED)
}

fn user_agent(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let u = page(vm).embedder.user_agent();
    Ok(vm.new_str(&u))
}

fn cookie_check(vm: &mut Vm) -> R<()> {
    if page(vm).security.sandbox.blocks(Sandbox::ORIGIN) {
        return Err(crate::encoding::dom_error(vm, "Failed to access the 'cookie' property on 'Document': The document is sandboxed and lacks the 'allow-same-origin' flag.", "SecurityError"));
    }
    Ok(())
}

fn cookie_get(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    cookie_check(vm)?;
    let p = page(vm);
    let url = p.url.clone();
    let c = if p.security.may_store() { p.embedder.cookie_get(&url) } else { String::new() };
    Ok(vm.new_str(&c))
}

fn cookie_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    cookie_check(vm)?;
    let c = rs(vm, arg(args, 0))?;
    let p = page(vm);
    if p.security.may_store() {
        let url = p.url.clone();
        p.embedder.cookie_set(&url, &c);
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "urlParse", 2, url_parse);
    builtins::method(vm, n, "urlParts", 1, url_parts);
    builtins::method(vm, n, "urlSet", 3, url_set);
    builtins::method(vm, n, "formEnc", 1, form_enc);
    builtins::method(vm, n, "formDec", 1, form_dec);
    builtins::method(vm, n, "getUrl", 0, get_url);
    builtins::method(vm, n, "setUrl", 1, set_url);
    builtins::method(vm, n, "navigate", 2, navigate);
    builtins::method(vm, n, "reload", 0, reload);
    builtins::method(vm, n, "histUpdate", 5, hist_update);
    builtins::method(vm, n, "fragment", 1, fragment);
    builtins::method(vm, n, "loaded", 0, loaded);
    builtins::method(vm, n, "histGo", 1, hist_go);
    builtins::method(vm, n, "leave", 0, leave);
    builtins::method(vm, n, "env", 0, env);
    builtins::method(vm, n, "resizeWindow", 2, resize_window);
    builtins::method(vm, n, "ua", 0, user_agent);
    crate::input::register_activation(vm, n);
    crate::security::natives(vm, n);
    builtins::method(vm, n, "hasClipboardWrite", 0, crate::editing::has_clipboard_write);
    builtins::method(vm, n, "cookieGet", 0, cookie_get);
    builtins::method(vm, n, "cookieSet", 1, cookie_set);
    builtins::method(vm, n, "setDispatch", 1, crate::net::set_dispatch);
}

/// prelude が N に置いた関数を呼ぶ
pub(crate) fn call_prelude(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Value> {
    let n = page(vm).prelude_n;
    if !n.is_ref() {
        return None;
    }
    let k = vm.key_from_str(name);
    let f = vm.get(n, k, n).ok().filter(|&f| vm.is_callable(f))?;
    match vm.call(f, n, args) {
        Ok(value) => Some(value),
        Err(e) => {
            crate::events::report_exception(vm, e);
            None
        }
    }
}

impl crate::Page {
    /// 文書の文字コードを決める（読み込み前に呼ぶ。既定は UTF-8）。charset のないスクリプトもこれで読む
    pub fn set_charset(vm: &Vm, charset: fetch::encoding::Encoding) {
        page(vm).charset = charset;
    }

    /// 文書の URL を決める（読み込み前に呼ぶ）。以前のものがあれば置き換える
    pub fn set_url(vm: &mut Vm, url: &str) {
        page(vm).url = String::from(url);
        call_prelude(vm, "urlChanged", &[]);
        crate::editing::url_changed(vm);
    }

    /// 前からある履歴を渡す（set_url の後、読み込み前に呼ぶ）。entries はこの文書の項目で、at が今のもの。
    /// before と after は、その前後にある別の文書の項目の数
    pub fn set_history(vm: &mut Vm, before: usize, entries: &[HistoryEntry], at: usize, after: usize) {
        let base = vm.roots.len();
        let mut args = Vec::with_capacity(3 + entries.len() * 3);
        args.extend([before, at, after].map(|n| Value::smi(n as i32)));
        for entry in entries {
            for text in [&entry.url, &entry.state] {
                let text = vm.new_str(text);
                vm.roots.push(text);
                args.push(text);
            }
            args.push(Value::bool(entry.manual));
        }
        call_prelude(vm, "histSet", &args);
        vm.roots.truncate(base);
    }

    /// 利用者の操作で、履歴を delta だけたどる（popstate などを出す）。行き先が別の文書なら false
    pub fn traverse_history(vm: &mut Vm, delta: i32) -> bool {
        vm.note_stack();
        let moved = call_prelude(vm, "histStep", &[Value::smi(delta)]) == Some(Value::bool(true));
        crate::events::checkpoint(vm);
        moved
    }
}
