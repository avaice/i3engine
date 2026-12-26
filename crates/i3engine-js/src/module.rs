//! ES モジュール（Source Text Module Record）
//!
//! 埋め込む側が読み込みを受け持つ: module_compile で作り、module_requests の指定子ごとに
//! 読み込んだモジュールを module_set_request で渡し、module_link・module_evaluate を呼ぶ。
//! つなぐ・評価する手順は仕様（16.2.1.5）のとおり（トップレベル await の非同期評価も）。
//! import() は要求を vm.imports に積んで Host::import_requested で知らせ、埋め込む側が読み込んで import_finish で返す。

use crate::builtins::object::{from_property_descriptor, to_property_descriptor};
use crate::builtins::{arg, closure, data};
use crate::compiler::module::{ImportName, ModuleInfo, compile_module};
use crate::heap::{Kind, header};
use crate::interp::{Exit, RESUME_NEXT};
use crate::object::{Desc, R};
use crate::shape;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    New,
    Linking,
    Linked,
    Evaluating,
    /// 非同期の評価が終わるのを待っている
    EvaluatingAsync,
    Evaluated,
}

/// async_order: 非同期評価の順番（0 は非同期でない）。終わったら DONE
const DONE: u32 = u32::MAX;

/// 名前空間の 1 つの名前の在りか
#[derive(Clone, Copy)]
enum Slot {
    /// 環境と番号
    Env(Value, u16),
    /// ほかのモジュールの名前空間（export * as ns）。bool は defer
    Namespace(u32, bool),
    /// ほかのモジュールの ModuleSource
    Source(u32),
}

pub struct Module {
    pub(crate) realm: u32,
    pub name: String,
    pub info: ModuleInfo,
    /// 指定子ごとに、読み込んだモジュールの番号
    pub resolved: Vec<Option<u32>>,
    pub status: Status,
    code: Value,
    /// 本体のジェネレータ（つないだあと）と環境
    body: Value,
    env: Value,
    namespace: Value,
    /// import defer の名前空間
    deferred: Value,
    meta: Value,
    /// ホストが与える ModuleSource オブジェクト（なければ Value(0)）
    source: Value,
    error: Option<Value>,
    /// 名前空間の名前（キー → 在りか）
    exports: Vec<(Value, Slot)>,
    /// deferred の名前空間の名前
    dexports: Vec<(Value, Slot)>,
    /// つなぐときに作ったセルなど（GC で生かす）
    cells: Vec<Value>,
    index: u32,
    ancestor: u32,
    cycle_root: u32,
    async_order: u32,
    pending_deps: u32,
    async_parents: Vec<u32>,
    /// Evaluate が返す Promise
    top_promise: Value,
}

/// import() の待ち
pub struct PendingImport {
    pub id: u32,
    pub promise: Value,
    pub specifier: String,
    pub referrer: String,
    pub realm: u32,
    pub attributes: Vec<(String, String)>,
    /// 0: 評価、1: source、2: defer
    pub phase: u8,
    pub(crate) taken: bool,
}

/// 埋め込む側に渡す import() の要求
pub struct ImportRequest {
    pub id: u32,
    pub specifier: String,
    /// import() を呼んだコードの名前（スクリプト名・モジュール名）
    pub referrer: String,
    /// import() が呼ばれた Realm（モジュールはこの Realm で compile する）
    pub realm: u32,
    pub attributes: Vec<(String, String)>,
    /// 0: 評価、1: source、2: defer
    pub phase: u8,
}

impl Module {
    /// 中身を手放す（番号は残る）
    pub(crate) fn clear(&mut self) {
        (self.name, self.info) = Default::default();
        (self.code, self.body, self.env, self.namespace, self.deferred, self.meta, self.source, self.top_promise) = Default::default();
        self.error = None;
        (self.resolved, self.exports, self.dexports, self.cells, self.async_parents) = Default::default();
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = Value> + '_ {
        [self.code, self.body, self.env, self.namespace, self.deferred, self.meta, self.source, self.top_promise, self.error.unwrap_or(Value(0))]
            .into_iter()
            .chain(self.cells.iter().copied())
            .chain(self.exports.iter().chain(self.dexports.iter()).flat_map(|&(k, s)| [k, if let Slot::Env(e, _) = s { e } else { Value(0) }]))
            .filter(|v| v.0 != 0)
    }
}

enum Resolution {
    Null,
    Ambiguous,
    Binding(u32, String),
    /// bool は defer
    Namespace(u32, bool),
    Source(u32),
}

impl Resolution {
    fn same(&self, other: &Resolution) -> bool {
        match (self, other) {
            (Resolution::Binding(a, x), Resolution::Binding(b, y)) => a == b && x == y,
            (Resolution::Namespace(a, x), Resolution::Namespace(b, y)) => a == b && x == y,
            (Resolution::Source(a), Resolution::Source(b)) => a == b,
            _ => false,
        }
    }
}

/// UTF-16 の並び順で比べる（名前空間の名前の順）
fn utf16_cmp(a: &str, b: &str) -> core::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

impl Vm {
    fn m(&self, id: u32) -> &Module {
        &self.modules[id as usize]
    }

    fn m_mut(&mut self, id: u32) -> &mut Module {
        &mut self.modules[id as usize]
    }

    /// モジュールをコンパイルする。名前はエラーの表示と import.meta 用
    pub fn module_compile(&mut self, text: String, name: &str) -> Result<u32, String> {
        let id = self.modules.len() as u32;
        let src = alloc::sync::Arc::new(crate::bytecode::Source::new(text, String::from(name)));
        let gc = core::mem::replace(&mut self.gc_enabled, false);
        let r = compile_module(self, &src, id);
        self.gc_enabled = gc;
        let (code, info) = r.map_err(|(msg, pos)| {
            let (line, col) = crate::line_col(&src.text, pos as usize);
            alloc::format!("SyntaxError: {} ({}:{}:{})", msg, name, line, col)
        })?;
        self.source_module.insert(self.code(code).source, id);
        let resolved = alloc::vec![None; info.requests.len()];
        self.modules.push(Module {
            realm: self.realm,
            name: String::from(name),
            info,
            resolved,
            status: Status::New,
            code,
            body: Value(0),
            env: Value(0),
            namespace: Value(0),
            deferred: Value(0),
            meta: Value(0),
            source: Value(0),
            error: None,
            exports: Vec::new(),
            dexports: Vec::new(),
            cells: Vec::new(),
            index: 0,
            ancestor: 0,
            cycle_root: id,
            async_order: 0,
            pending_deps: 0,
            async_parents: Vec::new(),
            top_promise: Value(0),
        });
        Ok(id)
    }

    /// 既定の export だけを持つ合成モジュール（JSON・text など）。作った時点で評価済み
    pub fn module_synthetic_default(&mut self, name: &str, value: Value) -> u32 {
        let id = self.modules.len() as u32;
        self.roots.push(value);
        let env = self.new_cell(Value::UNDEFINED, value);
        self.roots.pop();
        let mut info = ModuleInfo::default();
        info.local_exports.push((String::from("default"), String::from("*default*")));
        info.slots.insert(String::from("*default*"), 0);
        self.modules.push(Module {
            realm: self.realm,
            name: String::from(name),
            info,
            resolved: Vec::new(),
            status: Status::Evaluated,
            code: Value(0),
            body: Value(0),
            env,
            namespace: Value(0),
            deferred: Value(0),
            meta: Value(0),
            source: Value(0),
            error: None,
            exports: Vec::new(),
            dexports: Vec::new(),
            cells: Vec::new(),
            index: 0,
            ancestor: 0,
            cycle_root: id,
            async_order: 0,
            pending_deps: 0,
            async_parents: Vec::new(),
            top_promise: Value(0),
        });
        id
    }

    /// ModuleSource オブジェクトだけを持つモジュール（import source の相手）。作った時点で評価済み
    pub fn module_synthetic_source(&mut self, name: &str, source: Value) -> u32 {
        let id = self.module_synthetic_default(name, Value::UNDEFINED);
        self.m_mut(id).info.local_exports.clear();
        self.m_mut(id).source = source;
        id
    }

    /// JSON モジュール。パースできなければ "SyntaxError: ..."
    pub fn module_json(&mut self, text: &str, name: &str) -> Result<u32, String> {
        let s = self.new_str(text);
        self.roots.push(s);
        let r = crate::builtins::json::parse(self, Value::UNDEFINED, &[s]);
        self.roots.pop();
        match r {
            Ok(v) => Ok(self.module_synthetic_default(name, v)),
            Err(e) => Err(self.error_text(e)),
        }
    }

    /// text モジュール（既定の export は文字列）
    pub fn module_text(&mut self, text: &str, name: &str) -> u32 {
        let s = self.new_str(text);
        self.module_synthetic_default(name, s)
    }

    pub fn module_name(&self, id: u32) -> &str {
        &self.m(id).name
    }

    /// import・export ... from の指定子（書かれた順）
    pub fn module_requests(&self, id: u32) -> &[String] {
        &self.m(id).info.requests
    }

    /// i 番の指定子の import 属性（書かれた順）
    pub fn module_request_attributes(&self, id: u32, i: usize) -> &[(String, String)] {
        &self.m(id).info.request_attrs[i]
    }

    /// i 番の指定子の phase（0: 評価、1: source、2: defer）
    pub fn module_request_phase(&self, id: u32, i: usize) -> u8 {
        self.m(id).info.request_phase[i]
    }

    /// i 番の指定子を読み込んだモジュールを渡す
    pub fn module_set_request(&mut self, id: u32, i: usize, dep: u32) {
        self.m_mut(id).resolved[i] = Some(dep);
    }

    pub fn module_status(&self, id: u32) -> Status {
        self.m(id).status
    }

    /// import.meta のオブジェクト（埋め込む側が url などを足す）
    pub fn module_meta(&mut self, id: u32) -> Value {
        if self.m(id).meta.0 == 0 {
            let o = self.new_plain_with(Value::NULL, 0);
            self.m_mut(id).meta = o;
        }
        self.m(id).meta
    }

    /// 実行中のコードの import.meta
    pub(crate) fn import_meta(&mut self, source: u32) -> Value {
        match self.source_module.get(&source) {
            Some(&id) => self.module_meta(id),
            None => self.new_plain_with(Value::NULL, 0),
        }
    }

    /// ModuleEnv: 本体の環境を覚える
    pub(crate) fn set_module_env(&mut self, id: u32, env: Value) {
        self.m_mut(id).env = env;
    }

    fn new_cell(&mut self, parent: Value, value: Value) -> Value {
        let c = self.alloc(8 + 4 * 2, header(Kind::Context, 0));
        self.heap.w32(c.off() + 4, 2);
        self.array_set(c, 0, parent);
        self.array_set(c, 1, value);
        c
    }

    // ---- つなぐ ----

    /// まだつないでいないモジュールを、深さ優先で集める
    fn link_graph(&self, root: u32) -> Result<Vec<u32>, String> {
        let mut out = Vec::new();
        let mut todo = alloc::vec![root];
        while let Some(id) = todo.pop() {
            let m = self.m(id);
            if m.status != Status::New || out.contains(&id) {
                continue;
            }
            out.push(id);
            for (i, r) in m.resolved.iter().enumerate() {
                match r {
                    Some(dep) => todo.push(*dep),
                    None => return Err(alloc::format!("Error: Module '{}' was not loaded (imported by {})", m.info.requests[i], m.name)),
                }
            }
        }
        Ok(out)
    }

    pub fn module_link(&mut self, root: u32) -> Result<(), String> {
        self.link_modules(root).map_err(|e| self.error_text(e))
    }

    fn link_modules(&mut self, root: u32) -> R<()> {
        let graph = self.link_graph(root).map_err(|t| self.error_from_text(&t))?;
        match self.link(&graph) {
            Ok(()) => {
                for &id in graph.iter() {
                    self.m_mut(id).status = Status::Linked;
                }
                Ok(())
            }
            Err(e) => {
                for &id in graph.iter() {
                    let m = self.m_mut(id);
                    m.status = Status::New;
                    m.body = Value(0);
                    m.env = Value(0);
                    m.namespace = Value(0);
                    m.deferred = Value(0);
                    m.exports.clear();
                    m.dexports.clear();
                    m.cells.clear();
                }
                Err(e)
            }
        }
    }

    fn link(&mut self, graph: &[u32]) -> R<()> {
        // 環境を作り、関数宣言を置く（開始前の Suspend まで）
        for &id in graph {
            self.m_mut(id).status = Status::Linking;
            let code = self.m(id).code;
            let func = self.new_closure(code, Value::UNDEFINED, Value::UNDEFINED);
            self.roots.push(func);
            let body = self.call(func, Value::UNDEFINED, &[]);
            self.roots.pop();
            self.m_mut(id).body = body?;
        }
        // import した名前をつなぐ
        for &id in graph {
            let imports: Vec<(u32, ImportName, String)> =
                self.m(id).info.imports.iter().map(|i| (i.request, i.name.clone(), i.local.clone())).collect();
            for (request, name, local) in imports {
                let dep = self.m(id).resolved[request as usize].unwrap();
                let slot = self.m(id).info.slots[&local];
                let env = self.m(id).env;
                match name {
                    ImportName::Namespace => {
                        let defer = self.m(id).info.request_phase[request as usize] == 2;
                        let ns = self.module_namespace_phase(dep, defer)?;
                        self.array_set(env, slot as u32 + 1, ns);
                    }
                    ImportName::Source => {
                        let src = self.m(dep).source;
                        if src.0 == 0 {
                            let m = self.m(dep).name.clone();
                            return Err(self.syntax_error(&alloc::format!("The module '{}' has no source phase representation", m)));
                        }
                        self.array_set(env, slot as u32 + 1, src);
                    }
                    ImportName::Name(n) => {
                        let cell = self.import_cell(id, dep, &n)?;
                        self.array_set(env, slot as u32 + 1, cell);
                    }
                }
            }
            // export ... from も解決できなければならない
            let indirect: Vec<String> = self.m(id).info.indirect_exports.iter().map(|e| e.0.clone()).collect();
            for n in indirect {
                if let Err(msg) = self.check_resolution(id, id, &n) {
                    return Err(self.syntax_error(&msg));
                }
            }
        }
        Ok(())
    }

    fn check_resolution(&mut self, from: u32, dep: u32, name: &str) -> Result<Resolution, String> {
        match self.resolve_export(dep, name, &mut Vec::new()) {
            Resolution::Null => Err(alloc::format!(
                "The requested module '{}' does not provide an export named '{}' (imported by {})",
                self.m(dep).name,
                name,
                self.m(from).name
            )),
            Resolution::Ambiguous => Err(alloc::format!(
                "The requested module '{}' contains conflicting star exports for name '{}' (imported by {})",
                self.m(dep).name,
                name,
                self.m(from).name
            )),
            r => Ok(r),
        }
    }

    /// import した名前のセル（つなぐ先の [環境, 番号]）
    fn import_cell(&mut self, id: u32, dep: u32, name: &str) -> R<Value> {
        let r = match self.check_resolution(id, dep, name) {
            Ok(r) => r,
            Err(msg) => return Err(self.syntax_error(&msg)),
        };
        let cell = match r {
            Resolution::Binding(target, local) => {
                let env = self.m(target).env;
                let slot = self.m(target).info.slots[&local];
                self.new_cell(env, Value::smi(slot as i32))
            }
            Resolution::Source(target) => {
                let src = self.m(target).source;
                if src.0 == 0 {
                    let m = self.m(target).name.clone();
                    return Err(self.syntax_error(&alloc::format!("The module '{}' has no source phase representation", m)));
                }
                let holder = self.new_cell(Value::UNDEFINED, src);
                self.roots.push(holder);
                let cell = self.new_cell(holder, Value::smi(0));
                self.roots.pop();
                self.m_mut(id).cells.push(holder);
                cell
            }
            Resolution::Namespace(target, defer) => {
                let ns = self.module_namespace_phase(target, defer)?;
                self.roots.push(ns);
                let holder = self.new_cell(Value::UNDEFINED, ns);
                self.roots.push(holder);
                let cell = self.new_cell(holder, Value::smi(0));
                self.roots.truncate(self.roots.len() - 2);
                self.m_mut(id).cells.push(holder);
                cell
            }
            _ => unreachable!(),
        };
        self.m_mut(id).cells.push(cell);
        Ok(cell)
    }

    /// ResolveExport（16.2.1.6.3）
    fn resolve_export(&self, id: u32, name: &str, set: &mut Vec<(u32, String)>) -> Resolution {
        if set.iter().any(|(m, n)| *m == id && n == name) {
            return Resolution::Null; // 循環した
        }
        set.push((id, name.to_string()));
        let m = self.m(id);
        if let Some((_, local)) = m.info.local_exports.iter().find(|(e, _)| e == name) {
            return Resolution::Binding(id, local.clone());
        }
        if let Some((_, request, import)) = m.info.indirect_exports.iter().find(|(e, _, _)| e == name) {
            let Some(dep) = m.resolved[*request as usize] else { return Resolution::Null };
            return match import {
                ImportName::Namespace => Resolution::Namespace(dep, m.info.request_phase[*request as usize] == 2),
                ImportName::Name(n) => self.resolve_export(dep, n, set),
                ImportName::Source => Resolution::Source(dep),
            };
        }
        if name == "default" {
            return Resolution::Null;
        }
        let mut star = Resolution::Null;
        for &request in m.info.star_exports.iter() {
            let Some(dep) = m.resolved[request as usize] else { continue };
            match self.resolve_export(dep, name, set) {
                Resolution::Ambiguous => return Resolution::Ambiguous,
                Resolution::Null => {}
                r => {
                    if let Resolution::Null = star {
                        star = r;
                    } else if !star.same(&r) {
                        return Resolution::Ambiguous;
                    }
                }
            }
        }
        star
    }

    /// GetExportedNames（16.2.1.6.2）
    fn exported_names(&self, id: u32, seen: &mut Vec<u32>, out: &mut Vec<String>) {
        if seen.contains(&id) {
            return;
        }
        seen.push(id);
        let m = self.m(id);
        for (e, _) in m.info.local_exports.iter() {
            out.push(e.clone());
        }
        for (e, _, _) in m.info.indirect_exports.iter() {
            out.push(e.clone());
        }
        for &request in m.info.star_exports.iter() {
            let Some(dep) = m.resolved[request as usize] else { continue };
            let mut star = Vec::new();
            self.exported_names(dep, seen, &mut star);
            for n in star {
                if n != "default" && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }

    // ---- 名前空間 ----

    /// モジュールの名前空間オブジェクト（GetModuleNamespace）
    pub fn module_namespace(&mut self, id: u32) -> R<Value> {
        self.module_namespace_phase(id, false)
    }

    /// defer なら import defer の名前空間（then は含めない）
    pub fn module_namespace_phase(&mut self, id: u32, defer: bool) -> R<Value> {
        let cached = if defer { self.m(id).deferred } else { self.m(id).namespace };
        if cached.0 != 0 {
            return Ok(cached);
        }
        let mut names = Vec::new();
        self.exported_names(id, &mut Vec::new(), &mut names);
        let mut exports: Vec<(String, Slot)> = Vec::new();
        for n in names {
            if defer && n == "then" {
                continue;
            }
            match self.resolve_export(id, &n, &mut Vec::new()) {
                Resolution::Binding(target, local) => {
                    let slot = self.m(target).info.slots[&local];
                    exports.push((n, Slot::Env(self.m(target).env, slot)));
                }
                Resolution::Namespace(target, d) => exports.push((n, Slot::Namespace(target, d))),
                Resolution::Source(target) => exports.push((n, Slot::Source(target))),
                _ => {}
            }
        }
        exports.sort_by(|a, b| utf16_cmp(&a.0, &b.0));
        let base = self.roots.len();
        // 中身を見せない的（target）: 名前の順にプロパティを持ち、拡張できない
        let target = self.new_plain_with(Value::NULL, 0);
        self.roots.push(target);
        let mut keyed = Vec::new();
        for (n, slot) in exports {
            let key = self.key_from_str(&n);
            self.roots.push(key);
            keyed.push((key, slot));
            let desc = Desc::data(Value::UNDEFINED, shape::WRITABLE | shape::ENUMERABLE);
            self.define_own(target, key, desc)?;
        }
        let tag = self.atoms.sym_to_string_tag;
        let module = self.new_str(if defer { "Deferred Module" } else { "Module" });
        self.define_own(target, tag, Desc::data(module, 0))?;
        self.prevent_extensions(target)?;
        let handler = self.new_plain();
        self.roots.push(handler);
        let traps: &[(&'static str, u32, crate::vm::NativeFn)] = if defer {
            &[
                ("get", 3, dns_get),
                ("getOwnPropertyDescriptor", 2, dns_get_own),
                ("set", 4, ns_set),
                ("defineProperty", 3, dns_define),
                ("has", 2, dns_has),
                ("ownKeys", 1, dns_own_keys),
                ("deleteProperty", 2, dns_delete),
            ]
        } else {
            &[("get", 3, ns_get), ("getOwnPropertyDescriptor", 2, ns_get_own), ("set", 4, ns_set), ("defineProperty", 3, ns_define)]
        };
        for &(name, len, f) in traps {
            let trap = closure(self, name, len, f, Value::smi((id << 1 | defer as u32) as i32));
            self.put_str(handler, name, trap, shape::DEFAULT);
        }
        let ns = crate::builtins::proxy::create(self, target, handler);
        self.roots.truncate(base);
        let ns = ns?;
        let m = self.m_mut(id);
        if defer {
            m.deferred = ns;
            m.dexports = keyed;
        } else {
            m.namespace = ns;
            m.exports = keyed;
        }
        Ok(ns)
    }

    /// 名前空間の名前の今の値。None は名前がない。初期化前なら ReferenceError
    fn ns_value(&mut self, id: u32, key: Value, defer: bool) -> R<Option<Value>> {
        let key = self.norm_key(key);
        let list = if defer { &self.m(id).dexports } else { &self.m(id).exports };
        let Some(&(_, slot)) = list.iter().find(|(k, _)| *k == key) else { return Ok(None) };
        let v = match slot {
            Slot::Env(env, slot) => self.array_get(env, slot as u32 + 1),
            Slot::Namespace(target, d) => self.module_namespace_phase(target, d)?,
            Slot::Source(target) => {
                let src = self.m(target).source;
                if src.0 == 0 {
                    return Err(self.reference_error("The module has no source phase representation"));
                }
                src
            }
        };
        if v == Value::HOLE {
            let n = crate::builtins::object::key_text(self, key);
            return Err(self.reference_error(&alloc::format!("Cannot access '{}' before initialization", n)));
        }
        Ok(Some(v))
    }

    /// 添字になる文字列は smi のキーに揃える
    fn norm_key(&mut self, key: Value) -> Value {
        if self.is_string(key) { self.str_key(key) } else { key }
    }

    /// ReadyForSyncExecution（import defer）
    fn ready_for_sync(&self, id: u32, seen: &mut Vec<u32>) -> bool {
        if seen.contains(&id) {
            return true;
        }
        seen.push(id);
        let m = self.m(id);
        if self.m(m.cycle_root).status == Status::Evaluated {
            return true;
        }
        if matches!(m.status, Status::Evaluating | Status::EvaluatingAsync | Status::Evaluated) {
            return false;
        }
        if m.info.has_tla {
            return false;
        }
        let deps: Vec<u32> = m.resolved.iter().flatten().copied().collect();
        deps.into_iter().all(|d| self.ready_for_sync(d, seen))
    }

    /// EvaluateModuleSync
    fn evaluate_sync(&mut self, id: u32) -> R<()> {
        if !self.ready_for_sync(id, &mut Vec::new()) {
            return Err(self.type_error("Cannot access a deferred module namespace whose evaluation is asynchronous"));
        }
        let p = self.module_evaluate_promise(id).map_err(|t| self.error_from_text(&t))?;
        self.roots.push(p);
        let f = closure(self, "", 1, noop, Value::UNDEFINED);
        crate::builtins::promise::perform_then(self, p, f, f, None);
        self.roots.pop();
        match crate::builtins::promise::state(self, p) {
            (2, e) => Err(e),
            _ => Ok(()),
        }
    }

    /// GatherAsynchronousTransitiveDependencies
    fn gather_async_deps(&self, id: u32, seen: &mut Vec<u32>) -> Vec<u32> {
        let mut out = Vec::new();
        if seen.contains(&id) {
            return out;
        }
        seen.push(id);
        let m = self.m(id);
        let evaluated = self.m(m.cycle_root).status == Status::Evaluated;
        if evaluated && (!m.info.has_tla || m.error.is_none()) {
            return out;
        }
        if m.status != Status::Linked || m.info.has_tla {
            out.push(id);
            return out;
        }
        let deps: Vec<u32> = m.resolved.iter().flatten().copied().collect();
        for d in deps {
            for x in self.gather_async_deps(d, seen) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        out
    }

    // ---- 評価する ----

    /// 本体を実行する（つないだあと）。同期で終わらない（await 待ち）なら Ok を返し、あとは続く。例外は文字列にして返す
    pub fn module_evaluate(&mut self, root: u32) -> Result<(), String> {
        let p = self.module_evaluate_promise(root)?;
        // 拒否は呼び出し側に返すので、未処理として知らせない
        self.roots.push(p);
        let f = closure(self, "", 1, noop, Value::UNDEFINED);
        crate::builtins::promise::perform_then(self, p, f, f, None);
        self.roots.pop();
        self.run_jobs();
        match crate::builtins::promise::state(self, p) {
            (2, e) => Err(self.error_text(e)),
            _ => Ok(()),
        }
    }

    /// Evaluate（16.2.1.5.3）。評価が終わると決まる Promise
    pub fn module_evaluate_promise(&mut self, root: u32) -> Result<Value, String> {
        self.note_stack();
        if !matches!(self.m(root).status, Status::Linked | Status::EvaluatingAsync | Status::Evaluated) {
            return Err(String::from("Error: Module is not linked"));
        }
        let mut id = root;
        if matches!(self.m(id).status, Status::EvaluatingAsync | Status::Evaluated) {
            id = self.m(id).cycle_root;
        }
        if self.m(id).top_promise.0 != 0 {
            return Ok(self.m(id).top_promise);
        }
        let promise = crate::builtins::promise::new_promise(self);
        self.m_mut(id).top_promise = promise;
        let mut stack = Vec::new();
        match self.inner_evaluate(id, &mut stack, 0) {
            Ok(_) => {
                if self.m(id).async_order == 0 {
                    let _ = crate::builtins::promise::resolve_promise(self, promise, Value::UNDEFINED);
                }
            }
            Err(e) => {
                for m in stack {
                    let m = self.m_mut(m);
                    m.status = Status::Evaluated;
                    m.error = Some(e);
                }
                crate::builtins::promise::reject_promise(self, promise, e);
            }
        }
        Ok(promise)
    }

    /// InnerModuleEvaluation（16.2.1.5.3.1）
    fn inner_evaluate(&mut self, id: u32, stack: &mut Vec<u32>, mut index: u32) -> R<u32> {
        match self.m(id).status {
            Status::EvaluatingAsync | Status::Evaluated => return self.m(id).error.map_or(Ok(index), Err),
            Status::Evaluating => return Ok(index),
            _ => {}
        }
        let m = self.m_mut(id);
        m.status = Status::Evaluating;
        m.index = index;
        m.ancestor = index;
        m.pending_deps = 0;
        index += 1;
        stack.push(id);
        // 評価する依存の一覧（defer は、まだ評価していない非同期の依存だけ）
        let mut list: Vec<u32> = Vec::new();
        for i in 0..self.m(id).resolved.len() {
            let dep = self.m(id).resolved[i].unwrap();
            match self.m(id).info.request_phase[i] {
                1 => {}
                2 => {
                    for x in self.gather_async_deps(dep, &mut Vec::new()) {
                        if !list.contains(&x) {
                            list.push(x);
                        }
                    }
                }
                _ => {
                    if !list.contains(&dep) {
                        list.push(dep);
                    }
                }
            }
        }
        for mut req in list {
            index = self.inner_evaluate(req, stack, index)?;
            if self.m(req).status == Status::Evaluating {
                let a = self.m(req).ancestor.min(self.m(id).ancestor);
                self.m_mut(id).ancestor = a;
            } else {
                req = self.m(req).cycle_root;
                if let Some(e) = self.m(req).error {
                    return Err(e);
                }
            }
            let o = self.m(req).async_order;
            if o != 0 && o != DONE {
                self.m_mut(id).pending_deps += 1;
                self.m_mut(req).async_parents.push(id);
            }
        }
        if self.m(id).pending_deps > 0 || self.m(id).info.has_tla {
            let order = self.modules.iter().filter(|m| m.async_order != DONE).map(|m| m.async_order).max().unwrap_or(0) + 1;
            self.m_mut(id).async_order = order;
            if self.m(id).pending_deps == 0 {
                self.execute_async(id);
            }
        } else {
            self.execute_sync(id)?;
        }
        if self.m(id).ancestor == self.m(id).index {
            while let Some(done) = stack.pop() {
                let m = self.m_mut(done);
                m.status = if m.async_order == 0 { Status::Evaluated } else { Status::EvaluatingAsync };
                m.cycle_root = id;
                if done == id {
                    break;
                }
            }
        }
        Ok(index)
    }

    /// ExecuteModule（同期）
    fn execute_sync(&mut self, id: u32) -> R<()> {
        let body = self.m(id).body;
        match self.resume(body, RESUME_NEXT, Value::UNDEFINED)? {
            Exit::Return(_) => Ok(()),
            Exit::Suspend(_) => Err(self.type_error("internal: module suspended")),
        }
    }

    /// ExecuteAsyncModule（16.2.1.5.3.3）
    fn execute_async(&mut self, id: u32) {
        let p = crate::builtins::promise::new_promise(self);
        self.roots.push(p);
        let ful = closure(self, "", 0, async_fulfilled, Value::smi(id as i32));
        self.roots.push(ful);
        let rej = closure(self, "", 1, async_rejected, Value::smi(id as i32));
        self.roots.push(rej);
        crate::builtins::promise::perform_then(self, p, ful, rej, None);
        let body = self.m(id).body;
        self.set_fixed(body, 2, p);
        let r = self.resume(body, RESUME_NEXT, Value::UNDEFINED);
        self.async_step_done(body, r);
        self.roots.truncate(self.roots.len() - 3);
    }

    /// GatherAvailableAncestors
    fn gather_ancestors(&mut self, id: u32, out: &mut Vec<u32>) {
        for i in 0..self.m(id).async_parents.len() {
            let a = self.m(id).async_parents[i];
            let root = self.m(a).cycle_root;
            if !out.contains(&a) && self.m(root).error.is_none() {
                self.m_mut(a).pending_deps -= 1;
                if self.m(a).pending_deps == 0 {
                    out.push(a);
                    if !self.m(a).info.has_tla {
                        self.gather_ancestors(a, out);
                    }
                }
            }
        }
    }

    fn resolve_top(&mut self, id: u32) {
        let p = self.m(id).top_promise;
        if p.0 != 0 {
            let _ = crate::builtins::promise::resolve_promise(self, p, Value::UNDEFINED);
        }
    }

    /// AsyncModuleExecutionFulfilled
    fn async_done(&mut self, id: u32) {
        if self.m(id).status == Status::Evaluated {
            return;
        }
        let m = self.m_mut(id);
        m.async_order = DONE;
        m.status = Status::Evaluated;
        self.resolve_top(id);
        let mut list = Vec::new();
        self.gather_ancestors(id, &mut list);
        list.sort_by_key(|&m| self.m(m).async_order);
        for m in list {
            if self.m(m).status == Status::Evaluated {
                continue;
            }
            if self.m(m).info.has_tla {
                self.execute_async(m);
            } else {
                match self.execute_sync(m) {
                    Err(e) => self.async_failed(m, e),
                    Ok(()) => {
                        let x = self.m_mut(m);
                        x.async_order = DONE;
                        x.status = Status::Evaluated;
                        self.resolve_top(m);
                    }
                }
            }
        }
    }

    /// AsyncModuleExecutionRejected
    fn async_failed(&mut self, id: u32, e: Value) {
        if self.m(id).status == Status::Evaluated {
            return;
        }
        let m = self.m_mut(id);
        m.error = Some(e);
        m.status = Status::Evaluated;
        m.async_order = DONE;
        let p = self.m(id).top_promise;
        if p.0 != 0 {
            crate::builtins::promise::reject_promise(self, p, e);
        }
        for i in 0..self.m(id).async_parents.len() {
            let a = self.m(id).async_parents[i];
            self.async_failed(a, e);
        }
    }

    // ---- import() ----

    /// ImportCall の評価（13.3.10.1）。Promise を返す。phase は 0: 評価、1: source、2: defer
    pub(crate) fn import_call(&mut self, specifier: Value, options: Value, source: u32, phase: u8) -> R<Value> {
        let p = crate::builtins::promise::new_promise(self);
        self.roots.push(p);
        if let Err(e) = self.import_start(p, specifier, options, source, phase) {
            crate::builtins::promise::reject_promise(self, p, e);
        }
        self.roots.pop();
        Ok(p)
    }

    fn import_start(&mut self, p: Value, specifier: Value, options: Value, source: u32, phase: u8) -> R<()> {
        let spec = self.to_string(specifier)?;
        self.roots.push(spec);
        let r = self.import_attributes(options);
        self.roots.pop();
        let attributes = r?;
        let specifier = self.to_rust(spec);
        let referrer = self.sources[source as usize].name.clone();
        let id = self.imports.iter().map(|i| i.id + 1).max().unwrap_or(0);
        self.imports.push(PendingImport { id, promise: p, specifier, referrer, realm: self.realm, attributes, phase, taken: false });
        let handled = self.with_host(|_, h| h.import_requested()).unwrap_or(false);
        if !handled {
            self.imports.retain(|i| i.id != id);
            return Err(self.type_error("import() is not supported"));
        }
        Ok(())
    }

    /// options の with の属性（キーの UTF-16 順）
    fn import_attributes(&mut self, options: Value) -> R<Vec<(String, String)>> {
        if options == Value::UNDEFINED {
            return Ok(Vec::new());
        }
        if !self.heap_is_object(options) {
            return Err(self.type_error("The second argument of import() must be an object"));
        }
        let wk = self.intern_str("with");
        let with = self.get(options, wk, options)?;
        if with == Value::UNDEFINED {
            return Ok(Vec::new());
        }
        if !self.heap_is_object(with) {
            return Err(self.type_error("The 'with' option of import() must be an object"));
        }
        let keys = self.own_keys(with)?;
        self.roots.push(keys);
        let r = self.collect_attributes(with, keys);
        self.roots.pop();
        r
    }

    fn collect_attributes(&mut self, with: Value, keys: Value) -> R<Vec<(String, String)>> {
        let mut out = Vec::new();
        for i in 0..self.array_len(keys) {
            let k = self.array_get(keys, i);
            if self.is_symbol(k) {
                continue;
            }
            let Some(d) = self.get_own_property(with, k)? else { continue };
            if d.enumerable != Some(true) {
                continue;
            }
            let v = self.get(with, k, with)?;
            if !self.is_string(v) {
                return Err(self.type_error("Import attribute values must be strings"));
            }
            out.push((crate::builtins::object::key_text(self, k), self.to_rust(v)));
        }
        out.sort_by(|a, b| utf16_cmp(&a.0, &b.0));
        Ok(out)
    }

    /// まだ渡していない import() の要求
    pub fn take_import_requests(&mut self) -> Vec<ImportRequest> {
        let mut out = Vec::new();
        let owner = self.owner();
        let info = &self.realm_info;
        for i in self.imports.iter_mut().filter(|i| !i.taken && info[i.realm as usize].owner == owner) {
            i.taken = true;
            out.push(ImportRequest {
                id: i.id,
                specifier: i.specifier.clone(),
                referrer: i.referrer.clone(),
                attributes: i.attributes.clone(),
                phase: i.phase,
                realm: i.realm,
            });
        }
        out
    }

    /// 要求に答える。Ok は読み込んだモジュール（依存も module_set_request 済み）、Err は "SyntaxError: ..." などの文字列
    pub fn import_finish(&mut self, id: u32, module: Result<u32, String>) {
        let Some(at) = self.imports.iter().position(|i| i.id == id) else { return };
        let PendingImport { promise: p, phase, realm, .. } = self.imports.remove(at);
        self.roots.push(p);
        self.with_realm(realm, |vm| {
            if let Err(e) = vm.import_continue(p, module, phase) {
                crate::builtins::promise::reject_promise(vm, p, e);
            }
        });
        self.roots.pop();
    }

    /// ContinueDynamicImport
    fn import_continue(&mut self, p: Value, module: Result<u32, String>, phase: u8) -> R<()> {
        let id = module.map_err(|t| self.error_from_text(&t))?;
        if phase == 1 {
            // ソーステキストのモジュールには source phase の表現がない
            let src = self.m(id).source;
            if src.0 == 0 {
                let m = self.m(id).name.clone();
                return Err(self.syntax_error(&alloc::format!("The module '{}' has no source phase representation", m)));
            }
            crate::builtins::promise::resolve_promise(self, p, src)?;
            return Ok(());
        }
        self.link_modules(id)?;
        let defer = phase == 2;
        let mut waits = Vec::new();
        if defer {
            for dep in self.gather_async_deps(id, &mut Vec::new()) {
                match self.module_evaluate_promise(dep) {
                    Ok(v) => waits.push(v),
                    Err(t) => return Err(self.error_from_text(&t)),
                }
            }
        } else {
            match self.module_evaluate_promise(id) {
                Ok(v) => waits.push(v),
                Err(t) => return Err(self.error_from_text(&t)),
            }
        }
        let base = self.roots.len();
        self.roots.extend(waits.iter().copied());
        let data = self.alloc_array(4);
        self.array_set(data, 0, p);
        self.array_set(data, 1, Value::smi(id as i32));
        self.array_set(data, 2, Value::smi(defer as i32));
        self.array_set(data, 3, Value::smi(waits.len() as i32));
        self.roots.push(data);
        let ful = closure(self, "", 0, import_fulfilled, data);
        self.roots.push(ful);
        let rej = closure(self, "", 1, import_rejected, data);
        self.roots.push(rej);
        if waits.is_empty() {
            import_resolve(self, data);
        }
        for w in waits {
            crate::builtins::promise::perform_then(self, w, ful, rej, None);
        }
        self.roots.truncate(base);
        Ok(())
    }

    /// "SyntaxError: ..." の形の文字列から例外を作る
    pub fn error_from_text(&mut self, text: &str) -> Value {
        let (name, msg) = text.split_once(": ").unwrap_or((text, ""));
        let proto = match name {
            "SyntaxError" => self.intr.syntax_error_proto,
            "TypeError" => self.intr.type_error_proto,
            "ReferenceError" => self.intr.reference_error_proto,
            "RangeError" => self.intr.range_error_proto,
            _ => {
                let p = self.intr.error_proto;
                return self.make_error(p, text);
            }
        };
        self.make_error(proto, msg)
    }
}

fn noop(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}

fn async_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let id = data(vm).as_smi() as u32;
    vm.async_done(id);
    Ok(Value::UNDEFINED)
}

fn async_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = data(vm).as_smi() as u32;
    vm.async_failed(id, arg(args, 0));
    Ok(Value::UNDEFINED)
}

fn import_fulfilled(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let d = data(vm);
    // 待つ Promise が残っていれば、全部そろうまで
    let left = vm.array_get(d, 3).as_smi() - 1;
    vm.array_set(d, 3, Value::smi(left));
    if left == 0 {
        import_resolve(vm, d);
    }
    Ok(Value::UNDEFINED)
}

fn import_resolve(vm: &mut Vm, d: Value) {
    let (p, id, defer) = (vm.array_get(d, 0), vm.array_get(d, 1).as_smi() as u32, vm.array_get(d, 2).as_smi() == 1);
    match vm.module_namespace_phase(id, defer) {
        Ok(ns) => {
            let _ = crate::builtins::promise::resolve_promise(vm, p, ns);
        }
        Err(e) => crate::builtins::promise::reject_promise(vm, p, e),
    }
}

fn import_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let p = vm.array_get(data(vm), 0);
    crate::builtins::promise::reject_promise(vm, p, arg(args, 0));
    Ok(Value::UNDEFINED)
}

// ---- 名前空間の Proxy の罠（data はモジュールの番号） ----

fn ns_id(vm: &Vm) -> u32 {
    data(vm).as_smi() as u32 >> 1
}

fn ns_get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key, receiver) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if vm.is_symbol(key) {
        return vm.get(target, key, receiver);
    }
    Ok(vm.ns_value(ns_id(vm), key, false)?.unwrap_or(Value::UNDEFINED))
}

fn ns_get_own(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key) = (arg(args, 0), arg(args, 1));
    let desc = if vm.is_symbol(key) {
        vm.get_own_property(target, key)?
    } else {
        vm.ns_value(ns_id(vm), key, false)?.map(|v| Desc::data(v, shape::WRITABLE | shape::ENUMERABLE))
    };
    Ok(match desc {
        Some(d) => from_property_descriptor(vm, &d),
        None => Value::UNDEFINED,
    })
}

fn ns_set(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::FALSE)
}

fn ns_define(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key, desc) = (arg(args, 0), arg(args, 1), arg(args, 2));
    let desc = to_property_descriptor(vm, desc)?;
    if vm.is_symbol(key) {
        return Ok(Value::bool(vm.define_own(target, key, desc)?));
    }
    let Some(current) = vm.ns_value(ns_id(vm), key, false)? else { return Ok(Value::FALSE) };
    if desc.configurable == Some(true) || desc.enumerable == Some(false) || desc.is_accessor() || desc.writable == Some(false) {
        return Ok(Value::FALSE);
    }
    Ok(Value::bool(match desc.value {
        Some(v) => vm.same_value(v, current),
        None => true,
    }))
}

// ---- import defer の名前空間の罠 ----

/// 文字列の名前に触れたら評価する。Symbol と "then" は普通のプロパティ
fn dns_prepare(vm: &mut Vm, key: Value) -> R<bool> {
    let then = vm.key_from_str("then");
    if vm.is_symbol(key) || key == then {
        return Ok(false);
    }
    vm.evaluate_sync(ns_id(vm))?;
    Ok(true)
}

fn dns_get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key, receiver) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !dns_prepare(vm, key)? {
        return vm.get(target, key, receiver);
    }
    Ok(vm.ns_value(ns_id(vm), key, true)?.unwrap_or(Value::UNDEFINED))
}

fn dns_get_own(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key) = (arg(args, 0), arg(args, 1));
    let desc = if !dns_prepare(vm, key)? {
        vm.get_own_property(target, key)?
    } else {
        vm.ns_value(ns_id(vm), key, true)?.map(|v| Desc::data(v, shape::WRITABLE | shape::ENUMERABLE))
    };
    Ok(match desc {
        Some(d) => from_property_descriptor(vm, &d),
        None => Value::UNDEFINED,
    })
}

fn dns_define(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key, desc) = (arg(args, 0), arg(args, 1), arg(args, 2));
    let desc = to_property_descriptor(vm, desc)?;
    if !dns_prepare(vm, key)? {
        return Ok(Value::bool(vm.define_own(target, key, desc)?));
    }
    let Some(current) = vm.ns_value(ns_id(vm), key, true)? else { return Ok(Value::FALSE) };
    if desc.configurable == Some(true) || desc.enumerable == Some(false) || desc.is_accessor() || desc.writable == Some(false) {
        return Ok(Value::FALSE);
    }
    Ok(Value::bool(match desc.value {
        Some(v) => vm.same_value(v, current),
        None => true,
    }))
}

fn dns_has(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key) = (arg(args, 0), arg(args, 1));
    if !dns_prepare(vm, key)? {
        return Ok(Value::bool(vm.has_property(target, key)?));
    }
    let id = ns_id(vm);
    let key = vm.norm_key(key);
    Ok(Value::bool(vm.m(id).dexports.iter().any(|(k, _)| *k == key)))
}

fn dns_own_keys(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    vm.evaluate_sync(ns_id(vm))?;
    let keys = vm.own_keys(arg(args, 0))?;
    vm.roots.push(keys);
    let base = vm.roots.len();
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        let v = if vm.is_symbol(k) {
            k
        } else {
            let t = crate::builtins::object::key_text(vm, k);
            vm.new_str(&t)
        };
        vm.roots.push(v);
    }
    let items: Vec<Value> = vm.roots[base..].to_vec();
    let out = vm.array_from(&items);
    vm.roots.truncate(base - 1);
    Ok(out)
}

fn dns_delete(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (target, key) = (arg(args, 0), arg(args, 1));
    if !dns_prepare(vm, key)? {
        return Ok(Value::bool(vm.delete(target, key)?));
    }
    let id = ns_id(vm);
    let key = vm.norm_key(key);
    Ok(Value::bool(!vm.m(id).dexports.iter().any(|(k, _)| *k == key)))
}
