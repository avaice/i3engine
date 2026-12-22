//! 専用 Worker。中のスクリプトは別の Page（別の Vm）で動き、知らせは文字にして渡す（frames.rs と同じ）
//!
//! JS から見える所は js/worker.js が作る。ここは、アプリとの受け渡しだけ

use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::net::unseal;
use crate::page;
use crate::security::Kind;
use crate::url::Url;

#[derive(Default)]
pub(crate) struct State {
    hook: Option<Value>,
    worker: bool,
}


/// Worker の中の Page か
pub(crate) fn inside(vm: &Vm) -> bool {
    page(vm).workers.worker
}

fn call(vm: &mut Vm, args: &[Value]) {
    let Some(hook) = page(vm).workers.hook else { return };
    crate::window::call_callback(vm, hook, args);
    crate::events::checkpoint(vm);
}

fn text(vm: &mut Vm, s: &str, roots: &mut alloc::vec::Vec<Value>) -> Value {
    let v = vm.new_str(s);
    vm.roots.push(v);
    roots.push(v);
    v
}

/// この Page を Worker の中にする（スクリプトは動かさない）。source があれば、それがスクリプトの中身
pub fn enter(vm: &mut Vm, name: &str, url: &str, module: bool, source: Option<&str>) {
    page(vm).workers.worker = true;
    // document は消せない性質で作られているので、値を外す
    let g = vm.global;
    vm.put_str(g, "document", Value::UNDEFINED, i3engine_js::shape::WRITABLE | i3engine_js::shape::CONFIGURABLE);
    let base = vm.roots.len();
    let mut keep = alloc::vec::Vec::new();
    let a = text(vm, name, &mut keep);
    let b = text(vm, url, &mut keep);
    let c = source.map_or(Value::NULL, |s| text(vm, s, &mut keep));
    call(vm, &[Value::smi(0), a, b, Value::bool(module), c]);
    vm.roots.truncate(base);
}

/// 親からの知らせ（Worker の中で受ける）
pub fn deliver(vm: &mut Vm, data: &str) {
    let base = vm.roots.len();
    let mut keep = alloc::vec::Vec::new();
    let d = text(vm, data, &mut keep);
    call(vm, &[Value::smi(1), d]);
    vm.roots.truncate(base);
}

/// Worker からの知らせ（親で受ける）
pub fn message(vm: &mut Vm, id: u32, data: &str) {
    let base = vm.roots.len();
    let mut keep = alloc::vec::Vec::new();
    let d = text(vm, data, &mut keep);
    call(vm, &[Value::smi(2), Value::smi(id as i32), d]);
    vm.roots.truncate(base);
}

/// Worker の中で起きた捕まえられなかったエラー（親で受ける）
pub fn error(vm: &mut Vm, id: u32, message: &str, file: &str, line: u32, col: u32) {
    let base = vm.roots.len();
    let mut keep = alloc::vec::Vec::new();
    let m = text(vm, message, &mut keep);
    let f = text(vm, file, &mut keep);
    call(vm, &[Value::smi(3), Value::smi(id as i32), m, f, Value::smi(line as i32), Value::smi(col as i32)]);
    vm.roots.truncate(base);
}

fn set_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).workers.hook = Some(f);
    Ok(Value::UNDEFINED)
}

fn supported(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(page(vm).embedder.has_workers()))
}

fn is_worker(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(page(vm).workers.worker))
}

/// N.workerStart(id, URL, module, name, source か null) → 始めたか（CSP で止めたら false）
fn start(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let url = vm.to_rust(arg(args, 1));
    let module = vm.to_boolean(arg(args, 2));
    let name = vm.to_rust(arg(args, 3));
    let source = if arg(args, 4) == Value::NULL { None } else { Some(vm.to_rust(arg(args, 4))) };
    let context = crate::security::context(vm).clone();
    // 動かしてよいのは、同じ出どころのものだけ。JS の検査はページが差し替えられるので、ここで確かめる
    let client = crate::security::client(vm);
    let allowed = Url::parse(&url, None).is_some_and(|url| {
        let own = match url.scheme.as_str() {
            "data" => source.is_none(),
            "blob" => url.origin() == "null" || url.origin() == client.origin,
            _ => source.is_none() && client.same_origin(&url),
        };
        own && context.csp.allows(Kind::Worker, None, &url, false)
    });
    if allowed {
        page(vm).embedder.worker_start(id, &url, module, &name, source.as_deref(), &context);
    }
    Ok(Value::bool(allowed))
}

/// N.workerPost(id, 文字)
fn post(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let data = vm.to_rust(arg(args, 1));
    page(vm).embedder.worker_post(id, &data);
    Ok(Value::UNDEFINED)
}

fn end(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    page(vm).embedder.worker_end(id);
    Ok(Value::UNDEFINED)
}

/// N.workerUp(文字)（Worker の中から親へ）
fn up(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let data = vm.to_rust(arg(args, 0));
    page(vm).embedder.worker_up(&data);
    Ok(Value::UNDEFINED)
}

/// N.workerFail(message, file, line, col)
fn fail(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let message = vm.to_rust(arg(args, 0));
    let file = vm.to_rust(arg(args, 1));
    let line = vm.to_number(arg(args, 2))? as u32;
    let col = vm.to_number(arg(args, 3))? as u32;
    page(vm).embedder.worker_error(&message, &file, line, col);
    Ok(Value::UNDEFINED)
}

fn close(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    page(vm).embedder.worker_close();
    Ok(Value::UNDEFINED)
}

/// N.runScript(中身, 名前)。グローバルのスクリプトとして動かす（エラーは window の error になる）
fn run_script(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let source: String = vm.to_rust(arg(args, 0));
    let name = vm.to_rust(arg(args, 1));
    crate::script::run_global(vm, source, &name);
    Ok(Value::UNDEFINED)
}

// 文字列か、seal した別のサイトのスクリプト
fn script_text(vm: &mut Vm, v: Value) -> String {
    match unseal(vm, v) {
        Some((bytes, _)) => String::from_utf8_lossy(bytes).into_owned(),
        None => vm.to_rust(v),
    }
}

/// N.importsOf(スクリプト) → importScripts() に直に書かれた URL の並び
fn imports_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let source = script_text(vm, arg(args, 0));
    let mut found = Vec::new();
    for call in source.split("importScripts").skip(1) {
        let Some(list) = call.trim_start().strip_prefix('(').and_then(|rest| rest.split(')').next()) else { continue };
        let mut rest = list;
        while let Some(at) = rest.find(['\'', '"']) {
            let quote = &rest[at..at + 1];
            let Some(end) = rest[at + 1..].find(quote) else { break };
            found.push(&rest[at + 1..at + 1 + end]);
            rest = &rest[at + end + 2..];
        }
    }
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for url in found {
        let url = vm.new_str(url);
        vm.array_push(arr, url);
    }
    vm.roots.pop();
    Ok(arr)
}

/// N.evalScript(中身, 名前)。グローバルのスクリプトとして動かし、例外は呼び出し元へ投げる（importScripts 用）
fn eval_script(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let source = script_text(vm, arg(args, 0));
    let name = vm.to_rust(arg(args, 1));
    let code = match vm.compile_owned(source, &name) {
        Ok(code) => code,
        Err(e) => return Err(vm.error_from_text(&e)),
    };
    vm.roots.push(code);
    let r = vm.run_script(code);
    vm.roots.pop();
    r
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "setWorkerHook", 1, set_hook);
    builtins::method(vm, n, "hasWorkers", 0, supported);
    builtins::method(vm, n, "inWorker", 0, is_worker);
    builtins::method(vm, n, "workerStart", 5, start);
    builtins::method(vm, n, "workerPost", 2, post);
    builtins::method(vm, n, "workerEnd", 1, end);
    builtins::method(vm, n, "workerUp", 1, up);
    builtins::method(vm, n, "workerFail", 4, fail);
    builtins::method(vm, n, "workerClose", 0, close);
    builtins::method(vm, n, "runScript", 2, run_script);
    builtins::method(vm, n, "evalScript", 2, eval_script);
    builtins::method(vm, n, "importsOf", 1, imports_of);
}
