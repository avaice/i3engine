//! モジュールの最上位
//!
//! 本体は strict のジェネレータ関数にする。開始前の Suspend までで環境を作って関数宣言を置き（つなぐ段階）、
//! 再開すると本体を実行する（評価する段階）。最上位の名前はすべて環境に置き、ほかのモジュールからつなげるようにする。
//! import した名前の環境の欄には、つなぐ先の [環境, 番号] を指すセルを入れる。

use super::*;

/// Lazy の自由な名前の番号につける印（その名前は import したもの）
pub const IMPORT_BIT: u32 = 1 << 16;
/// 同じく、その名前は const（中の関数から代入すると TypeError）
pub const CONST_BIT: u32 = 1 << 17;

/// 本体の中で export default の式・無名の宣言を入れる名前
pub const DEFAULT_LOCAL: &str = "*default*";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportName {
    Name(String),
    /// `* as ns`
    Namespace,
    /// `import source x`（source phase）。ソーステキストのモジュールにはない
    Source,
}

#[derive(Debug)]
pub struct ImportEntry {
    /// requests の番号
    pub request: u32,
    pub name: ImportName,
    pub local: String,
}

#[derive(Debug, Default)]
pub struct ModuleInfo {
    /// import・export ... from の指定子（書かれた順、重複なし）
    pub requests: Vec<String>,
    /// requests と同じ並びの import 属性（書かれた順）
    pub request_attrs: Vec<Vec<(String, String)>>,
    /// requests と同じ並びの phase（0: 評価、1: source、2: defer）
    pub request_phase: Vec<u8>,
    pub imports: Vec<ImportEntry>,
    /// (export の名前, 本体の名前)
    pub local_exports: Vec<(String, String)>,
    /// (export の名前, requests の番号, 先の名前)
    pub indirect_exports: Vec<(String, u32, ImportName)>,
    /// export * from の requests の番号
    pub star_exports: Vec<u32>,
    /// 最上位の名前 → 環境の番号
    pub slots: BTreeMap<String, u16>,
    /// 最上位に await がある（非同期モジュール）
    pub has_tla: bool,
}

impl ModuleInfo {
    fn request(&mut self, s: &Str, attributes: &[(Str, Str)], phase: u8) -> CResult<u32> {
        let s = str_text(s)?;
        let attrs = attributes.iter().map(|(k, v)| Ok((str_text(k)?, str_text(v)?))).collect::<CResult<Vec<_>>>()?;
        let same = |a: &[(String, String)], b: &[(String, String)]| a.len() == b.len() && a.iter().all(|x| b.contains(x));
        let found = (0..self.requests.len())
            .find(|&i| self.requests[i] == s && self.request_phase[i] == phase && same(&self.request_attrs[i], &attrs));
        if let Some(i) = found {
            return Ok(i as u32);
        }
        self.requests.push(s);
        self.request_attrs.push(attrs);
        self.request_phase.push(phase);
        Ok(self.requests.len() as u32 - 1)
    }
}

fn str_text(s: &Str) -> CResult<String> {
    match s {
        Str::Utf8(t) => Ok(t.to_string()),
        Str::Utf16(u) => String::from_utf16(u).map_err(|_| "Module names must be well-formed Unicode".to_string()),
    }
}

/// モジュールの文を読んで、import・export の表を作る
fn collect(stmts: &[Stmt]) -> CResult<ModuleInfo> {
    let mut info = ModuleInfo::default();
    let mut local_named = Vec::new();
    for s in stmts {
        match &s.kind {
            StmtKind::Import(d) => {
                let phase = match d.specifiers.first() {
                    Some(ImportSpecifier::Source(_)) => 1,
                    Some(ImportSpecifier::DeferNamespace(_)) => 2,
                    _ => 0,
                };
                let request = info.request(&d.source, &d.attributes, phase)?;
                for spec in d.specifiers.iter() {
                    let (name, local) = match spec {
                        ImportSpecifier::Default(id) => (ImportName::Name("default".to_string()), id),
                        ImportSpecifier::Namespace(id) | ImportSpecifier::DeferNamespace(id) => (ImportName::Namespace, id),
                        ImportSpecifier::Named { imported, local } => (ImportName::Name(str_text(imported)?), local),
                        ImportSpecifier::Source(id) => (ImportName::Source, id),
                    };
                    info.imports.push(ImportEntry { request, name, local: local.name.to_string() });
                }
            }
            StmtKind::Export(e) => match &**e {
                ExportDecl::Decl(d) => {
                    let mut names = Vec::new();
                    match &d.kind {
                        StmtKind::Var(v) => {
                            for decl in v.decls.iter() {
                                pattern_names(&decl.target, &mut |n, _| names.push(n.to_string()));
                            }
                        }
                        StmtKind::Function(f) => names.extend(f.id.as_ref().map(|id| id.name.to_string())),
                        StmtKind::Class(c) => names.extend(c.id.as_ref().map(|id| id.name.to_string())),
                        _ => {}
                    }
                    info.local_exports.extend(names.into_iter().map(|n| (n.clone(), n)));
                }
                ExportDecl::DefaultDecl(d) => {
                    let id = match &d.kind {
                        StmtKind::Function(f) => f.id.as_ref(),
                        StmtKind::Class(c) => c.id.as_ref(),
                        _ => None,
                    };
                    let local = id.map(|id| id.name.to_string()).unwrap_or_else(|| DEFAULT_LOCAL.to_string());
                    info.local_exports.push(("default".to_string(), local));
                }
                ExportDecl::DefaultExpr(_) => info.local_exports.push(("default".to_string(), DEFAULT_LOCAL.to_string())),
                ExportDecl::Named { specifiers, source: None, .. } => {
                    for (local, exported) in specifiers.iter() {
                        local_named.push((str_text(exported)?, str_text(local)?));
                    }
                }
                ExportDecl::Named { specifiers, source: Some(source), attributes } => {
                    let request = info.request(source, attributes, 0)?;
                    for (imported, exported) in specifiers.iter() {
                        info.indirect_exports.push((str_text(exported)?, request, ImportName::Name(str_text(imported)?)));
                    }
                }
                ExportDecl::All { exported, source, attributes } => {
                    let request = info.request(source, attributes, 0)?;
                    match exported {
                        Some(n) => info.indirect_exports.push((str_text(n)?, request, ImportName::Namespace)),
                        None => info.star_exports.push(request),
                    }
                }
            },
            _ => {}
        }
    }
    // import した名前をそのまま export するのは、import 先の export を指す（名前空間はそのまま）
    for (exported, local) in local_named {
        match info.imports.iter().find(|i| i.local == local) {
            Some(ImportEntry { request, name, .. }) => {
                let (request, name) = (*request, name.clone());
                info.indirect_exports.push((exported, request, name));
            }
            _ => info.local_exports.push((exported, local)),
        }
    }
    Ok(info)
}

/// 最上位の関数宣言（export されたものも）と、その名前
fn top_functions<'x, 'a>(stmts: &'x [Stmt<'a>]) -> Vec<(&'x Function<'a>, String)> {
    let mut out = Vec::new();
    for s in stmts {
        let (f, default) = match &s.kind {
            StmtKind::Function(f) => (f, false),
            StmtKind::Export(e) => match &**e {
                ExportDecl::Decl(Stmt { kind: StmtKind::Function(f), .. }) => (f, false),
                ExportDecl::DefaultDecl(Stmt { kind: StmtKind::Function(f), .. }) => (f, true),
                _ => continue,
            },
            _ => continue,
        };
        let name = match &f.id {
            Some(id) => id.name.to_string(),
            None if default => DEFAULT_LOCAL.to_string(),
            None => continue,
        };
        out.push((&**f, name));
    }
    out
}

impl Compiler<'_, '_> {
    fn module_body(&mut self, stmts: &[Stmt], id: u32) -> CResult<ModuleInfo> {
        let mut info = collect(stmts)?;
        self.strict = true;
        self.is_generator = true;
        self.module_top = true;
        let mut vars = Vec::new();
        var_names(stmts, &mut vars);
        let mut lex = Vec::new();
        lexical_names(stmts, &mut lex);
        for s in stmts {
            if let StmtKind::Export(e) = &s.kind {
                match &**e {
                    ExportDecl::DefaultDecl(Stmt { kind: StmtKind::Class(c), .. }) => {
                        let n = c.id.as_ref().map(|id| id.name.to_string()).unwrap_or_else(|| DEFAULT_LOCAL.to_string());
                        lex.push((n, Decl::Class));
                    }
                    ExportDecl::DefaultExpr(_) => lex.push((DEFAULT_LOCAL.to_string(), Decl::Const)),
                    _ => {}
                }
            }
        }
        let funcs = top_functions(stmts);
        // 最上位の名前はすべて環境に置く
        let mut eval = false;
        let mut cap = BTreeSet::new();
        collect_captured(stmts, &mut cap, &mut eval);
        cap.extend(info.imports.iter().map(|i| i.local.clone()));
        cap.extend(vars.iter().map(|(n, _)| n.clone()));
        cap.extend(lex.iter().map(|(n, _)| n.clone()));
        cap.extend(funcs.iter().map(|(_, n)| n.clone()));
        self.captured = cap;
        self.push_scope(true);
        for i in info.imports.iter() {
            match i.name {
                ImportName::Namespace => {
                    self.declare(&i.local, Decl::Const);
                    self.set_init_end(&i.local, 0);
                }
                ImportName::Name(_) | ImportName::Source => {
                    self.declare(&i.local, Decl::Import);
                }
            }
        }
        for (n, _) in vars.iter() {
            self.declare(n, Decl::Var);
        }
        for (_, n) in funcs.iter() {
            self.declare(n, Decl::Var);
        }
        for (n, d) in lex.iter() {
            self.declare(n, *d);
        }
        self.open_scope_ctx();
        self.code.flags |= bytecode::HAS_CTX;
        for b in self.scopes.last().unwrap().bindings.iter() {
            let Loc::Ctx(slot) = b.loc else { return Err("internal: module binding in register".to_string()) };
            info.slots.insert(b.name.clone(), slot);
        }
        self.emit(Op::ModuleEnv, &[id]);
        self.init_lexical_holes();
        for (f, n) in funcs.iter() {
            let code = self.function_code(f, (n == DEFAULT_LOCAL).then_some("default"))?;
            let k = self.konst(code);
            self.emit(Op::CreateClosure, &[k]);
            self.store_name(n, 0)?;
        }
        self.emit(Op::Suspend, &[2]);
        self.using_region(stmts, |c| {
            for s in stmts {
                if !matches!(s.kind, StmtKind::Function(_)) {
                    c.stmt(s)?;
                }
            }
            Ok(())
        })?;
        self.op(Op::LdaUndefined);
        self.op(Op::Return);
        info.has_tla = self.has_tla;
        Ok(info)
    }

    /// export の文（本体を実行する段階）
    pub(crate) fn export_stmt(&mut self, e: &ExportDecl, end: u32) -> CResult {
        match e {
            ExportDecl::Decl(s) => match &s.kind {
                StmtKind::Function(_) => Ok(()),
                _ => self.stmt(s),
            },
            ExportDecl::DefaultDecl(s) => match &s.kind {
                StmtKind::Class(c) => {
                    let n = c.id.as_ref().map(|id| id.name.to_string());
                    self.class(c, Some(n.as_deref().unwrap_or("default")))?;
                    let n = n.unwrap_or_else(|| DEFAULT_LOCAL.to_string());
                    self.store_name(&n, end)?;
                    self.set_init_end(&n, end);
                    Ok(())
                }
                _ => Ok(()),
            },
            ExportDecl::DefaultExpr(x) => {
                self.expr_named(x, Some("default"))?;
                self.store_name(DEFAULT_LOCAL, end)?;
                self.set_init_end(DEFAULT_LOCAL, end);
                Ok(())
            }
            ExportDecl::Named { .. } | ExportDecl::All { .. } => Ok(()),
        }
    }
}

/// モジュールをコンパイルする。最上位のコード（ジェネレータ関数の Code のセル）と表を返す。id はモジュールの番号
pub fn compile_module(vm: &mut Vm, src: &alloc::sync::Arc<bytecode::Source>, id: u32) -> Result<(Value, ModuleInfo), (String, u32)> {
    let text = src.text.as_str();
    let program = jsparse::parse(text, jsparse::Options { module: true, lazy: true }).map_err(|e| (e.message, e.span.start))?;
    let source = vm.sources.len() as u32;
    vm.sources.push(src.clone());
    let mut c = Compiler::new(vm, text, source);
    c.code.flags = bytecode::STRICT | bytecode::GENERATOR;
    c.code.span = (program.span.start, program.span.end);
    let info = c.module_body(&program.body, id).map_err(|e| split_pos(e))?;
    let code = c.finish().map_err(|e| (e, 0))?;
    Ok((vm.add_code(Box::new(code)), info))
}

/// "msg (pos)" を分ける（Compiler::err の形）
fn split_pos(e: String) -> (String, u32) {
    if let Some(open) = e.rfind(" (") {
        if let Some(pos) = e[open + 2..].strip_suffix(')').and_then(|p| p.parse().ok()) {
            return (e[..open].to_string(), pos);
        }
    }
    (e, 0)
}
