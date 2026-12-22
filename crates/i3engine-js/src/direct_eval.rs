//! eval の実行（直接 eval と、組み込みの eval 関数）

use crate::compiler::{self, EvalSite};
use crate::object::{Desc, R};
use crate::shape;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

impl Vm {
    /// 組み込みの eval 関数か
    pub(crate) fn is_eval_fn(&self, f: Value) -> bool {
        self.heap_is_object(f)
            && self.obj_kind(f) == shape::ObjKind::Native
            && self.natives[self.native_index_of(f)].f as usize == crate::builtins::function::eval as *const () as usize
    }

    /// PerformEval: x を site の位置のコードとして実行する。env は呼び出し元の環境、home はそこの関数の home
    pub(crate) fn perform_eval(&mut self, x: Value, site: &EvalSite, env: Value, func: Value) -> R<Value> {
        if !self.is_string(x) {
            return Ok(x);
        }
        if !self.eval_allowed {
            return Err(self.eval_error());
        }
        let text = self.to_rust(x);
        // import() の参照元は eval を呼んだコード
        let name = match self.frames.last() {
            Some(f) => {
                let src = self.code(f.code).source as usize;
                self.sources[src].name.clone()
            }
            None => String::from("eval"),
        };
        let out = match compiler::compile_eval(self, text, &name, site) {
            Ok(o) => o,
            Err(msg) => {
                let msg = msg.strip_prefix("SyntaxError: ").unwrap_or(&msg);
                return Err(self.syntax_error(msg));
            }
        };
        self.roots.push(out.code);
        let r = self.run_eval(&out, env, func);
        self.roots.pop();
        r
    }

    fn run_eval(&mut self, out: &compiler::EvalOut, env: Value, func: Value) -> R<Value> {
        self.eval_global_check(out)?;
        let home = if func.0 != 0 { self.fixed(func, 2) } else { Value::UNDEFINED };
        let clo = self.new_closure(out.code, env, home);
        self.roots.push(clo);
        let r = self.call(clo, Value::UNDEFINED, &[]);
        self.roots.pop();
        r
    }

    /// EvalDeclarationInstantiation の、大域に var・関数を作れるかの検査
    fn eval_global_check(&mut self, out: &compiler::EvalOut) -> R<()> {
        if out.vars.is_empty() && out.funcs.is_empty() {
            return Ok(());
        }
        let g = self.global;
        for n in out.vars.iter().chain(out.funcs.iter()) {
            let k = self.intern_str(n);
            if self.global_lex.contains_key(&k.0) {
                return Err(self.syntax_error(&alloc::format!("Identifier '{}' has already been declared", n)));
            }
        }
        for n in out.funcs.iter().rev() {
            let k = self.key_from_str(n);
            let ok = match self.get_own_property(g, k)? {
                None => self.is_extensible(g)?,
                Some(d) => d.configurable == Some(true) || d.get.is_none() && d.set.is_none() && d.writable == Some(true) && d.enumerable == Some(true),
            };
            if !ok {
                return Err(self.type_error(&alloc::format!("Cannot declare global function '{}'", n)));
            }
        }
        for n in out.vars.iter() {
            let k = self.key_from_str(n);
            if self.get_own_property(g, k)?.is_none() && !self.is_extensible(g)? {
                return Err(self.type_error(&alloc::format!("Cannot declare global variable '{}'", n)));
            }
        }
        Ok(())
    }

    /// 間接 eval（大域のスコープで、呼び出し元の変数は見えない）
    pub(crate) fn indirect_eval(&mut self, x: Value) -> R<Value> {
        let site = EvalSite {
            strict: false,
            context: Default::default(),
            global_var: true,
            in_params: false,
            in_with: false,
            names: alloc::vec::Vec::new(),
            lex: alloc::vec::Vec::new(),
            own: alloc::vec::Vec::new(),
            vars_target: None,
            params: alloc::vec::Vec::new(),
        };
        self.perform_eval(x, &site, Value(0), Value(0))
    }
}

#[allow(unused)]
fn _unused(_: Desc, _: String) {}
