//! tc39/test262 を走らせる（tools/fetch-test262.sh で取得）
//!
//! cargo run --profile fast --example test262 -- [--compare | --update] [--jobs N] [--timeout 秒] [--all] [パスの前方一致...]
//! パスは test/ からの相対（例: built-ins/Array/ language/expressions）。
//! 親が子プロセス（--worker）に 1 行 1 ファイルで渡し、タイムアウトと異常終了は親が見張る。
use i3engine_js::builtins::{arg, native};
use i3engine_js::shape::{self, ObjKind};
use i3engine_js::{Host, R, Value, Vm};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use i3engine_js::shared::{Blocker, SharedBlock, WaitOutcome};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const SUITES: [&str; 3] = ["built-ins", "language", "annexB"];
const HEAP: usize = 32 << 20;

// ---- メタデータ ----

#[derive(Default)]
struct Meta {
    includes: Vec<String>,
    flags: Vec<String>,
    features: Vec<String>,
    neg_phase: Option<String>,
    neg_type: Option<String>,
}

impl Meta {
    fn flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x == f)
    }
}

/// /*--- ... ---*/ の YAML のうち使う所だけ読む
fn parse_meta(src: &str) -> Meta {
    let mut m = Meta::default();
    let Some(a) = src.find("/*---") else { return m };
    let Some(b) = src[a..].find("---*/") else { return m };
    let mut key = String::new();
    for line in src[a + 5..a + b].lines() {
        if line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let t = line.trim();
        if !indented {
            let Some((k, rest)) = t.split_once(':') else { continue };
            key = k.trim().to_string();
            let rest = rest.trim();
            if let Some(list) = rest.strip_prefix('[') {
                let items = list.trim_end_matches(']').split(',').map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string());
                for s in items.filter(|s| !s.is_empty()) {
                    push_item(&mut m, &key, s);
                }
            }
        } else if let Some(item) = t.strip_prefix("- ") {
            push_item(&mut m, &key, item.trim().to_string());
        } else if key == "negative" {
            if let Some((k, v)) = t.split_once(':') {
                match k.trim() {
                    "phase" => m.neg_phase = Some(v.trim().to_string()),
                    "type" => m.neg_type = Some(v.trim().to_string()),
                    _ => {}
                }
            }
        }
    }
    m
}

fn push_item(m: &mut Meta, key: &str, s: String) {
    match key {
        "includes" => m.includes.push(s),
        "flags" => m.flags.push(s),
        "features" => m.features.push(s),
        _ => {}
    }
}

// ---- 実行側（ホスト） ----

thread_local! {
    static PRINTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct H;
impl Host for H {
    fn uncaught(&mut self, _m: &str) {}
    fn console(&mut self, _level: u8, _m: &str) {}
    fn import_requested(&mut self) -> bool {
        true
    }
}

fn print(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_rust_string(arg(args, 0))?;
    PRINTED.with(|p| p.borrow_mut().push(s));
    Ok(Value::UNDEFINED)
}

fn eval_script(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let text = vm.to_rust_string(arg(args, 0))?;
    let code = match vm.compile(&text, "evalScript") {
        Ok(c) => c,
        Err(e) => {
            let msg = e.strip_prefix("SyntaxError: ").unwrap_or(&e).to_string();
            return Err(vm.syntax_error(&msg));
        }
    };
    vm.roots.push(code);
    let r = vm.run_script(code);
    vm.roots.pop();
    r
}

fn gc(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    vm.gc();
    Ok(Value::UNDEFINED)
}

fn detach_array_buffer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let b = arg(args, 0);
    if vm.heap_is_object(b) && vm.obj_kind(b) == ObjKind::ArrayBuffer {
        i3engine_js::builtins::typed::detach(vm, b);
        return Ok(Value::NULL);
    }
    Err(vm.type_error("not an ArrayBuffer"))
}

// ---- $262.agent ----

/// Atomics.wait の待ち行列（テストごとに 1 つ。エージェントと共有する）
#[derive(Default)]
struct Blk {
    state: Mutex<BlkState>,
    cv: Condvar,
}

#[derive(Default)]
struct BlkState {
    next: u64,
    /// (id, key, 起こされたか)
    waiters: Vec<(u64, usize, bool)>,
    closed: bool,
}

impl Blocker for Blk {
    fn wait(&self, key: usize, still_equal: &mut dyn FnMut() -> bool, timeout_ms: Option<f64>) -> WaitOutcome {
        let mut st = self.state.lock().unwrap();
        if !still_equal() {
            return WaitOutcome::NotEqual;
        }
        let id = st.next;
        st.next += 1;
        st.waiters.push((id, key, false));
        let end = timeout_ms.map(|ms| Instant::now() + Duration::from_secs_f64(ms / 1000.0));
        loop {
            let at = st.waiters.iter().position(|w| w.0 == id).unwrap();
            if st.waiters[at].2 {
                st.waiters.remove(at);
                return WaitOutcome::Ok;
            }
            if st.closed {
                st.waiters.remove(at);
                return WaitOutcome::TimedOut;
            }
            match end {
                None => st = self.cv.wait(st).unwrap(),
                Some(end) => {
                    let now = Instant::now();
                    if now >= end {
                        st.waiters.remove(at);
                        return WaitOutcome::TimedOut;
                    }
                    st = self.cv.wait_timeout(st, end - now).unwrap().0;
                }
            }
        }
    }

    fn notify(&self, key: usize, count: usize) -> usize {
        let mut st = self.state.lock().unwrap();
        let mut n = 0;
        for w in st.waiters.iter_mut() {
            if n < count && w.1 == key && !w.2 {
                w.2 = true;
                n += 1;
            }
        }
        drop(st);
        if n > 0 {
            self.cv.notify_all();
        }
        n
    }
}

enum Msg {
    Broadcast(Arc<SharedBlock>, usize, Option<usize>, f64),
    Stop,
}

/// 1 つのテストのエージェント全体
struct Group {
    blk: Arc<Blk>,
    reports: Mutex<VecDeque<String>>,
    agents: Mutex<Vec<Sender<Msg>>>,
    acks: AtomicUsize,
}

thread_local! {
    static GROUP: RefCell<Option<Arc<Group>>> = const { RefCell::new(None) };
    static AGENT_CB: RefCell<Option<Value>> = const { RefCell::new(None) };
}

fn group() -> Arc<Group> {
    GROUP.with(|g| g.borrow().clone()).expect("agent group")
}

/// テストの終わりにエージェントを止める
struct GroupGuard(Arc<Group>);
impl Drop for GroupGuard {
    fn drop(&mut self) {
        self.0.blk.state.lock().unwrap().closed = true;
        self.0.blk.cv.notify_all();
        for a in self.0.agents.lock().unwrap().drain(..) {
            let _ = a.send(Msg::Stop);
        }
        GROUP.with(|g| *g.borrow_mut() = None);
    }
}

fn start_time() -> Instant {
    static T: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *T.get_or_init(Instant::now)
}

fn agent_start(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let src = vm.to_rust_string(arg(args, 0))?;
    let g = group();
    let (tx, rx) = channel::<Msg>();
    g.agents.lock().unwrap().push(tx);
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            GROUP.with(|c| *c.borrow_mut() = Some(g.clone()));
            let mut vm = build_vm(&g, true);
            let _ = vm.eval_script(&src, "agent");
            while let Ok(Msg::Broadcast(block, len, max, id)) = rx.recv() {
                g.acks.fetch_add(1, Ordering::SeqCst);
                let Some(cb) = AGENT_CB.with(|c| *c.borrow()) else { continue };
                let Ok(sab) = i3engine_js::builtins::typed::new_shared_from(&mut vm, block, len, max) else { continue };
                vm.roots.push(sab);
                let n = vm.number(id);
                let _ = vm.call(cb, Value::UNDEFINED, &[sab, n]);
                vm.roots.pop();
                vm.run_jobs();
            }
        })
        .unwrap();
    Ok(Value::UNDEFINED)
}

fn agent_broadcast(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some((block, len, max)) = i3engine_js::builtins::typed::shared_info(vm, arg(args, 0)) else {
        return Err(vm.type_error("not a SharedArrayBuffer"));
    };
    let id = vm.to_number(arg(args, 1))?;
    let g = group();
    g.acks.store(0, Ordering::SeqCst);
    let agents = g.agents.lock().unwrap();
    let n = agents.len();
    for a in agents.iter() {
        let _ = a.send(Msg::Broadcast(block.clone(), len, max, id));
    }
    drop(agents);
    let end = Instant::now() + Duration::from_secs(10);
    while g.acks.load(Ordering::SeqCst) < n && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(Value::UNDEFINED)
}

fn agent_get_report(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    match group().reports.lock().unwrap().pop_front() {
        Some(s) => Ok(vm.new_str(&s)),
        None => Ok(Value::NULL),
    }
}

fn agent_sleep(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let ms = vm.to_number(arg(args, 0))?;
    if ms > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
    }
    Ok(Value::UNDEFINED)
}

fn agent_now(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(vm.number(start_time().elapsed().as_secs_f64() * 1000.0))
}

fn agent_receive_broadcast(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    AGENT_CB.with(|c| *c.borrow_mut() = Some(f));
    Ok(Value::UNDEFINED)
}

fn agent_report(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_rust_string(arg(args, 0))?;
    group().reports.lock().unwrap().push_back(s);
    Ok(Value::UNDEFINED)
}

fn agent_leaving(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}

/// 主エージェントのための新しい Vm とグループ
fn new_vm(can_block: bool) -> (Box<Vm>, GroupGuard) {
    let g = Arc::new(Group { blk: Arc::default(), reports: Mutex::default(), agents: Mutex::default(), acks: AtomicUsize::new(0) });
    GROUP.with(|c| *c.borrow_mut() = Some(g.clone()));
    (build_vm(&g, can_block), GroupGuard(g))
}

fn build_vm(g: &Arc<Group>, can_block: bool) -> Box<Vm> {
    let mut vm = Vm::new(HEAP);
    if can_block {
        vm.blocker = Some(g.blk.clone());
    }
    if std::env::var("JS_DISCARD").is_ok() {
        vm.set_discard(|p, n| unsafe { core::ptr::write_bytes(p, 0, n) });
    }
    vm.host = Some(Box::new(H));
    install_host(&mut vm);
    vm
}

/// 今の Realm の大域に print と $262 を入れて、$262 を返す
fn install_host(vm: &mut Vm) -> Value {
    let g = vm.global;
    let p = native(vm, "print", 1, print);
    vm.put_str(g, "print", p, shape::WRITABLE | shape::CONFIGURABLE);
    let o = vm.new_plain();
    vm.put_str(o, "global", g, shape::DEFAULT);
    for (name, f) in [
        ("evalScript", eval_script as i3engine_js::vm::NativeFn),
        ("gc", gc),
        ("detachArrayBuffer", detach_array_buffer),
        ("createRealm", create_realm),
    ] {
        let n = native(vm, name, 1, f);
        vm.put_str(o, name, n, shape::DEFAULT);
    }
    let ams = i3engine_js::builtins::module_source::create(vm);
    vm.put_str(o, "AbstractModuleSource", ams, shape::DEFAULT);
    let dda = i3engine_js::builtins::new_html_dda(vm);
    vm.put_str(o, "IsHTMLDDA", dda, shape::DEFAULT);
    let agent = vm.new_plain();
    vm.put_str(o, "agent", agent, shape::DEFAULT);
    for (name, f) in [
        ("start", agent_start as i3engine_js::vm::NativeFn),
        ("broadcast", agent_broadcast),
        ("getReport", agent_get_report),
        ("sleep", agent_sleep),
        ("monotonicNow", agent_now),
        ("receiveBroadcast", agent_receive_broadcast),
        ("report", agent_report),
        ("leaving", agent_leaving),
    ] {
        let n = native(vm, name, 1, f);
        vm.put_str(agent, name, n, shape::DEFAULT);
    }
    vm.put_str(g, "$262", o, shape::WRITABLE | shape::CONFIGURABLE);
    o
}

fn create_realm(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let id = vm.create_realm();
    Ok(vm.with_realm(id, install_host))
}

// ---- 1 ファイル ----

struct Ctx {
    root: PathBuf,
    harness: HashMap<String, String>,
}

impl Ctx {
    fn harness(&mut self, name: &str) -> Result<String, String> {
        if let Some(s) = self.harness.get(name) {
            return Ok(s.clone());
        }
        let s = std::fs::read_to_string(self.root.join("harness").join(name)).map_err(|e| format!("harness {name}: {e}"))?;
        self.harness.insert(name.to_string(), s.clone());
        Ok(s)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Sloppy,
    Strict,
    Raw,
    Module,
}

fn run_file(ctx: &mut Ctx, rel: &str) -> Result<(), String> {
    let path = ctx.root.join("test").join(rel);
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let src = String::from_utf8_lossy(&bytes).into_owned();
    let meta = parse_meta(&src);
    let modes: &[Mode] = if meta.flag("module") {
        &[Mode::Module]
    } else if meta.flag("raw") {
        &[Mode::Raw]
    } else if meta.flag("onlyStrict") {
        &[Mode::Strict]
    } else if meta.flag("noStrict") {
        &[Mode::Sloppy]
    } else {
        &[Mode::Sloppy, Mode::Strict]
    };
    for &mode in modes {
        let label = match mode {
            Mode::Sloppy => "sloppy",
            Mode::Strict => "strict",
            Mode::Raw => "raw",
            Mode::Module => "module",
        };
        run_mode(ctx, rel, &path, &src, &meta, mode).map_err(|e| format!("[{label}] {e}"))?;
    }
    Ok(())
}

/// エラー文字列（"TypeError: ..."）が期待の型か
fn is_type(text: &str, ty: &str) -> bool {
    text == ty || text.strip_prefix(ty).is_some_and(|r| r.starts_with(':'))
}

fn run_mode(ctx: &mut Ctx, rel: &str, path: &Path, src: &str, meta: &Meta, mode: Mode) -> Result<(), String> {
    PRINTED.with(|p| p.borrow_mut().clear());
    let (mut vm, _group) = new_vm(!meta.flag("CanBlockIsFalse"));
    let strict = mode == Mode::Strict;
    if mode != Mode::Raw {
        let mut h = String::new();
        if strict {
            h.push_str("\"use strict\";\n");
        }
        let mut names = vec!["assert.js".to_string(), "sta.js".to_string()];
        if meta.flag("async") {
            names.push("doneprintHandle.js".to_string());
        }
        names.extend(meta.includes.iter().cloned());
        for n in &names {
            h.push_str(&ctx.harness(n)?);
            h.push('\n');
        }
        vm.eval_script(&h, "harness").map_err(|e| format!("harness: {e}"))?;
    }
    // 失敗の段階と文字列
    LOADED.with(|l| l.borrow_mut().clear());
    let test_dir = ctx.root.join("test");
    let outcome: Result<(), (&str, String)> =
        if mode == Mode::Module { run_module(&mut vm, &test_dir, path) } else { run_script(&mut vm, src, rel, strict, &test_dir) };
    match (&meta.neg_phase, outcome) {
        (None, Ok(())) => {}
        (None, Err((phase, e))) => return Err(format!("{phase}: {e}")),
        (Some(p), Ok(())) => return Err(format!("expected {p} {}", meta.neg_type.as_deref().unwrap_or(""))),
        (Some(p), Err((phase, e))) => {
            if p != phase {
                return Err(format!("expected {p} error, got {phase}: {e}"));
            }
            let ty = meta.neg_type.as_deref().unwrap_or("");
            if !is_type(&e, ty) {
                return Err(format!("expected {ty}, got {e}"));
            }
            return Ok(());
        }
    }
    if meta.flag("async") {
        let out = PRINTED.with(|p| p.borrow().clone());
        if let Some(f) = out.iter().find(|l| l.starts_with("Test262:AsyncTestFailure")) {
            return Err(f.clone());
        }
        if !out.iter().any(|l| l == "Test262:AsyncTestComplete") {
            return Err(format!("async test did not complete {:?}", out));
        }
    }
    Ok(())
}

fn run_script(vm: &mut Vm, src: &str, rel: &str, strict: bool, test_dir: &Path) -> Result<(), (&'static str, String)> {
    let text = if strict { format!("\"use strict\";\n{src}") } else { src.to_string() };
    let code = vm.compile(&text, rel).map_err(|e| ("parse", e))?;
    vm.note_stack();
    vm.roots.push(code);
    let r = vm.run_script(code);
    vm.roots.pop();
    let r = r.map(|_| ()).map_err(|e| ("runtime", vm.error_text(e)));
    pump(vm, test_dir);
    r
}

/// import の指定子を、読み込んだファイルからの相対で解く
fn resolve(from: &Path, spec: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in from.parent().unwrap_or(Path::new("")).join(spec).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

thread_local! {
    /// 読み込み済みのモジュール（パス → 番号）。1 ファイルごとに作り直す
    static LOADED: RefCell<HashMap<u32, HashMap<(PathBuf, String), u32>>> = RefCell::new(HashMap::new());
}

/// マイクロタスクを回し、import() の要求に答える。要求が尽きるまで
fn pump(vm: &mut Vm, test_dir: &Path) {
    loop {
        vm.run_jobs();
        let reqs = vm.take_import_requests();
        if reqs.is_empty() {
            break;
        }
        for r in reqs {
            let path = resolve(&test_dir.join(&r.referrer), &r.specifier);
            let realm = r.realm;
            let res = vm
                .with_realm(realm, |vm| {
                    LOADED.with(|l| {
                        load_module(vm, &path, &r.attributes, test_dir, l.borrow_mut().entry(realm).or_default())
                    })
                })
                .map_err(|(_, e)| e);
            vm.import_finish(r.id, res);
        }
    }
}

fn load_module(
    vm: &mut Vm,
    path: &Path,
    attributes: &[(String, String)],
    root: &Path,
    ids: &mut HashMap<(PathBuf, String), u32>,
) -> Result<u32, (&'static str, String)> {
    // type 以外の属性は読み込みに影響しない
    let ty = attributes.iter().find(|(k, _)| k == "type").map(|(_, v)| v.clone()).unwrap_or_default();
    let key = (path.to_path_buf(), ty.clone());
    if let Some(&id) = ids.get(&key) {
        return Ok(id);
    }
    // ModuleSource オブジェクトを持つホストのモジュール
    if path.file_name().is_some_and(|n| n == "<module source>") {
        let src = vm.eval_script("Object.create($262.AbstractModuleSource.prototype)", "host").map_err(|e| ("resolution", e))?;
        let id = vm.module_synthetic_source("<module source>", src);
        ids.insert(key, id);
        return Ok(id);
    }
    let text = std::fs::read_to_string(path).map_err(|e| ("resolution", format!("Error: {}: {e}", path.display())))?;
    let name = path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned();
    match ty.as_str() {
        "" => {}
        "json" => {
            let id = vm.module_json(&text, &name).map_err(|e| ("resolution", e))?;
            ids.insert(key, id);
            return Ok(id);
        }
        "text" => {
            let id = vm.module_text(&text, &name);
            ids.insert(key, id);
            return Ok(id);
        }
        t => return Err(("resolution", format!("TypeError: Unsupported import attribute type '{t}'"))),
    }
    let top = ids.is_empty();
    let id = vm.module_compile(text, &name).map_err(|e| (if top { "parse" } else { "resolution" }, e))?;
    ids.insert(key, id);
    let requests: Vec<String> = vm.module_requests(id).to_vec();
    for (i, r) in requests.iter().enumerate() {
        let attrs = vm.module_request_attributes(id, i).to_vec();
        let dep = load_module(vm, &resolve(path, r), &attrs, root, ids)?;
        vm.module_set_request(id, i, dep);
    }
    Ok(id)
}

fn run_module(vm: &mut Vm, test_dir: &Path, path: &Path) -> Result<(), (&'static str, String)> {
    // 読み込みは元のファイルから（空のときが最上位）
    let id = LOADED.with(|l| load_module(vm, path, &[], test_dir, l.borrow_mut().entry(0).or_default()))?;
    vm.module_link(id).map_err(|e| ("resolution", e))?;
    let p = vm.module_evaluate_promise(id).map_err(|e| ("runtime", e))?;
    vm.roots.push(p);
    pump(vm, test_dir);
    vm.roots.pop();
    match i3engine_js::builtins::promise::state(vm, p) {
        (2, e) => Err(("runtime", vm.error_text(e))),
        _ => Ok(()),
    }
}

fn worker(root: PathBuf) {
    let h = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let mut ctx = Ctx { root, harness: HashMap::new() };
            let stdin = std::io::stdin();
            let mut out = std::io::stdout().lock();
            for line in stdin.lock().lines() {
                let Ok(rel) = line else { break };
                let msg = match run_file(&mut ctx, &rel) {
                    Ok(()) => "PASS".to_string(),
                    Err(e) => format!("FAIL\t{}", e.replace(['\n', '\r', '\t'], " ").chars().take(400).collect::<String>()),
                };
                let _ = writeln!(out, "{msg}");
                let _ = out.flush();
            }
        })
        .unwrap();
    let _ = h.join();
}

// ---- 親 ----

struct Proc {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    err_last: Arc<Mutex<String>>,
    err_thread: Option<std::thread::JoinHandle<()>>,
}

fn spawn_worker(root: &Path) -> Proc {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--worker")
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn worker");
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let err_last = Arc::new(Mutex::new(String::new()));
    let el = err_last.clone();
    let err_thread = std::thread::spawn(move || {
        for l in BufReader::new(stderr).lines().map_while(Result::ok) {
            // パニックの場所と本文（最初の 2 行）だけ覚える
            let mut s = el.lock().unwrap();
            if !l.trim().is_empty() && s.matches(" | ").count() < 1 {
                if !s.is_empty() {
                    s.push_str(" | ");
                }
                s.push_str(l.trim());
            }
        }
    });
    Proc { child, stdin, rx, err_last, err_thread: Some(err_thread) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Pass,
    Fail,
    Timeout,
    Crash,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Timeout => "TIMEOUT",
            Status::Crash => "CRASH",
        }
    }
    fn parse(s: &str) -> Option<Status> {
        Some(match s {
            "PASS" => Status::Pass,
            "FAIL" => Status::Fail,
            "TIMEOUT" => Status::Timeout,
            "CRASH" => Status::Crash,
            _ => return None,
        })
    }
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            collect(&p, base, out);
        } else if name.ends_with(".js") && !name.contains("_FIXTURE") {
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
        }
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// 失敗の理由を数えるために、数字などを丸める
fn normalize(msg: &str) -> String {
    let m = msg.split_once("] ").map_or(msg, |x| x.1);
    let m = match m.rfind(" (") {
        Some(i) if m.ends_with(')') && m[i..].contains(':') => &m[..i],
        _ => m,
    };
    let mut out = String::new();
    let mut prev = ' ';
    for c in m.chars() {
        // 識別子の中の数字（Test262）は残す
        if c.is_ascii_digit() && !(prev.is_alphanumeric() || prev == '$' || prev == '_') {
            if prev != 'N' {
                out.push('N');
            }
            prev = 'N';
        } else {
            prev = c;
            out.push(c);
        }
    }
    out.chars().take(110).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = crate_dir.join("testdata/test262");
    if args.first().map(|s| s.as_str()) == Some("--worker") {
        worker(PathBuf::from(&args[1]));
        return;
    }
    let (mut compare, mut update, mut all) = (false, false, false);
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut timeout = 5.0f64;
    let mut prefixes: Vec<String> = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--compare" => compare = true,
            "--update" => update = true,
            "--all" => all = true,
            "--jobs" => jobs = it.next().and_then(|s| s.parse().ok()).expect("--jobs N"),
            "--timeout" => timeout = it.next().and_then(|s| s.parse().ok()).expect("--timeout 秒"),
            _ => prefixes.push(a.trim_start_matches("test/").to_string()),
        }
    }
    let test_dir = root.join("test");
    if !test_dir.is_dir() {
        eprintln!("test262 がない: tools/fetch-test262.sh を実行する");
        std::process::exit(2);
    }
    let mut files = Vec::new();
    for s in SUITES {
        collect(&test_dir.join(s), &test_dir, &mut files);
    }
    files.sort();
    if !prefixes.is_empty() {
        files.retain(|f| prefixes.iter().any(|p| f.starts_with(p.as_str())));
    }
    let n = files.len();
    eprintln!("{n} files, {jobs} workers");
    let started = Instant::now();
    let files = Arc::new(files);
    let next = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicUsize::new(0));
    let results: Arc<Mutex<Vec<(Status, String)>>> = Arc::new(Mutex::new(vec![(Status::Pass, String::new()); n]));
    let limit = Duration::from_secs_f64(timeout);
    let mut handles = Vec::new();
    for _ in 0..jobs {
        let (files, next, done, results, root) = (files.clone(), next.clone(), done.clone(), results.clone(), root.clone());
        handles.push(std::thread::spawn(move || {
            let mut proc: Option<Proc> = None;
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= files.len() {
                    break;
                }
                let p = proc.get_or_insert_with(|| spawn_worker(&root));
                let sent = writeln!(p.stdin, "{}", files[i]).and_then(|_| p.stdin.flush());
                let res = match sent.is_ok().then(|| p.rx.recv_timeout(limit)) {
                    Some(Ok(line)) => match line.split_once('\t') {
                        Some((_, m)) => (Status::Fail, m.to_string()),
                        None => (Status::Pass, String::new()),
                    },
                    Some(Err(RecvTimeoutError::Timeout)) => {
                        let _ = p.child.kill();
                        let _ = p.child.wait();
                        proc = None;
                        (Status::Timeout, format!("{timeout}s"))
                    }
                    _ => {
                        let mut p = proc.take().unwrap();
                        let status = p.child.wait().map(|s| s.to_string()).unwrap_or_default();
                        if let Some(t) = p.err_thread.take() {
                            let _ = t.join();
                        }
                        let last = p.err_last.lock().unwrap().clone();
                        (Status::Crash, format!("{status} {last}"))
                    }
                };
                results.lock().unwrap()[i] = res;
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                if d % 5000 == 0 {
                    eprintln!("  {d}/{} ({:.0}s)", files.len(), started.elapsed().as_secs_f64());
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let elapsed = started.elapsed();
    let results = results.lock().unwrap();

    // 詳細（コミットしない）
    let mut details = String::new();
    for (f, (st, msg)) in files.iter().zip(results.iter()) {
        if *st != Status::Pass {
            details.push_str(&format!("{{\"path\":{},\"status\":\"{}\",\"message\":{}}}\n", json_str(f), st.name(), json_str(msg)));
        }
    }
    let _ = std::fs::create_dir_all(crate_dir.join("../../target"));
    std::fs::write(crate_dir.join("../../target/test262-details.jsonl"), details).unwrap();

    // 集計
    let mut top: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut sub: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut reasons: HashMap<String, usize> = HashMap::new();
    for (f, (st, msg)) in files.iter().zip(results.iter()) {
        let parts: Vec<&str> = f.split('/').collect();
        let ok = (*st == Status::Pass) as usize;
        for (map, key) in [(&mut top, parts[0].to_string()), (&mut sub, parts[..parts.len().min(3) - 1].join("/"))] {
            let e = map.entry(key).or_default();
            e.0 += ok;
            e.1 += 1;
        }
        *counts.entry(st.name()).or_default() += 1;
        match st {
            Status::Pass => {}
            Status::Fail => *reasons.entry(normalize(msg)).or_default() += 1,
            s => *reasons.entry(format!("{}: {}", s.name(), normalize(msg))).or_default() += 1,
        }
    }
    let pct = |p: usize, t: usize| if t == 0 { 0.0 } else { p as f64 * 100.0 / t as f64 };
    println!("== top");
    let (mut tp, mut tt) = (0, 0);
    for (k, (p, t)) in &top {
        println!("{k:<24} {p:>6}/{t:<6} {:5.1}%", pct(*p, *t));
        tp += p;
        tt += t;
    }
    println!("{:<24} {tp:>6}/{tt:<6} {:5.1}%", "total", pct(tp, tt));
    let mut worst: Vec<_> = sub.iter().collect();
    worst.sort_by_key(|(k, (p, t))| (std::cmp::Reverse(t - p), (*k).clone()));
    println!("== {}", if all { "all directories (by failures)" } else { "20 worst directories (by failures)" });
    for (k, (p, t)) in worst.iter().take(if all { usize::MAX } else { 20 }) {
        println!("{k:<48} {p:>6}/{t:<6} {:5.1}%  fail {}", pct(*p, *t), t - p);
    }
    let mut r: Vec<_> = reasons.into_iter().collect();
    r.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    println!("== top failure messages");
    for (m, c) in r.iter().take(10) {
        println!("{c:>6}  {m}");
    }
    println!("== {:?}", counts);
    println!("== {:.1}s", elapsed.as_secs_f64());

    // ベースライン
    let base_path = crate_dir.join("tests/test262/results.txt");
    let baseline: BTreeMap<String, Status> = std::fs::read_to_string(&base_path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.rsplit_once(' '))
        .filter_map(|(p, s)| Status::parse(s).map(|s| (p.to_string(), s)))
        .collect();
    let now: BTreeMap<&str, Status> = files.iter().zip(results.iter()).map(|(f, (s, _))| (f.as_str(), *s)).collect();
    if compare {
        let (mut regress, mut improve, mut added) = (Vec::new(), Vec::new(), 0);
        for (f, s) in &now {
            match baseline.get(*f) {
                Some(Status::Pass) if *s != Status::Pass => regress.push((*f, *s)),
                Some(b) if *b != Status::Pass && *s == Status::Pass => improve.push(*f),
                None => added += 1,
                _ => {}
            }
        }
        for f in &improve {
            println!("improved  {f}");
        }
        for (f, s) in &regress {
            println!("REGRESSED {f} {}", s.name());
        }
        println!("== improved {}, regressed {}, new {added}", improve.len(), regress.len());
        if !regress.is_empty() {
            std::process::exit(1);
        }
    }
    if update {
        // 一部だけ走らせたときは、その範囲だけ差し替える
        let mut merged: BTreeMap<String, Status> = if prefixes.is_empty() { BTreeMap::new() } else { baseline.into_iter().filter(|(f, _)| !prefixes.iter().any(|p| f.starts_with(p.as_str()))).collect() };
        for (f, s) in &now {
            merged.insert(f.to_string(), *s);
        }
        let mut text = String::new();
        for (f, s) in &merged {
            text.push_str(&format!("{f} {}\n", s.name()));
        }
        std::fs::create_dir_all(base_path.parent().unwrap()).unwrap();
        std::fs::write(&base_path, text).unwrap();
    }
}
