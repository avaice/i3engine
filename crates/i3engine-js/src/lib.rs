//! Kingy のブラウザの JavaScript エンジン
//!
//! 値は 32 ビット（Smi かヒープの位置）。オブジェクトは形（hidden class）を共有して値だけを持つ。
//! 関数は最初に呼ばれたときにバイトコードへコンパイルし、レジスタ機械のインタプリタで実行する。
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod builtins;
pub mod bytecode;
pub mod compiler;
mod arguments;
mod direct_eval;
pub mod convert;
mod codemem;
mod decorators;
pub mod heap;
pub mod interp;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod jit;
pub mod module;
pub mod object;
pub mod once;
pub mod pile;
pub mod realm;
pub mod shared;
pub mod shape;
pub mod string;
pub mod template;
pub mod value;
mod with;
pub mod vm;

pub use codemem::CodeMemory;
pub use jsparse::pulse;
pub use object::R;
pub use value::Value;
pub use vm::Vm;

use alloc::string::String;

/// エンジンの外（ブラウザ）とのやりとり
pub trait Host {
    /// 受け手のない例外
    fn uncaught(&mut self, message: &str);
    /// console.log など。level: 0 log、1 warn、2 error
    fn console(&mut self, level: u8, message: &str);
    /// GC の印つけの途中で呼ばれる。印がついていない値のうち、生かしたいものを out に入れる。
    /// out が空になるまで繰り返し呼ばれる（弱い表の処理より前）
    fn trace(&mut self, _gc: &Gc, _out: &mut alloc::vec::Vec<Value>) {}
    /// 印つけが終わったあと（掃除の前）。印のない値はこのあと消える
    fn after_mark(&mut self, _gc: &Gc) {}
    /// import() が呼ばれた。受けるなら true（vm.take_import_requests で取り、vm.import_finish で答える）。false なら TypeError で拒否
    fn import_requested(&mut self) -> bool {
        false
    }
    /// マイクロタスクの 1 つが終わって、まだ渡していない import() の要求があるとき（take_import_requests で取る）
    fn imports_pending(&mut self, _vm: &mut Vm) {}
}

/// GC の途中で、値が生きているかを調べる
pub struct Gc<'a> {
    pub(crate) heap: &'a heap::Heap,
}

impl Gc<'_> {
    /// 印がついている（生きている）か。参照でない値は常に true
    pub fn is_marked(&self, v: Value) -> bool {
        // undefined などの固定の値はいつも生きている
        !v.is_ref() || v.off() < Value::FIXED_END || self.heap.is_marked(v)
    }
}

impl Vm {
    /// スクリプトを実行する。例外は文字列にして返す
    pub fn eval_script(&mut self, text: &str, name: &str) -> Result<Value, String> {
        self.note_stack();
        let code = match self.compile(text, name) {
            Ok(c) => c,
            Err(e) => return Err(e),
        };
        self.roots.push(code);
        let r = self.run_script(code);
        self.roots.pop();
        let r = match r {
            Ok(v) => Ok(v),
            Err(e) => Err(self.error_text(e)),
        };
        self.run_jobs();
        r
    }

    /// コンパイルだけする（スクリプトの最上位のコードを返す）
    pub fn compile(&mut self, text: &str, name: &str) -> Result<Value, String> {
        self.compile_owned(String::from(text), name)
    }

    /// compile と同じ。本文をそのまま持つので、大きなスクリプトの写しを作らない
    pub fn compile_owned(&mut self, text: String, name: &str) -> Result<Value, String> {
        let src = alloc::sync::Arc::new(bytecode::Source::new(text, String::from(name)));
        let gc = core::mem::replace(&mut self.gc_enabled, false);
        let r = compiler::compile_script(self, &src);
        self.gc_enabled = gc;
        r.map_err(|(msg, pos)| {
            let (line, col) = line_col(&src.text, pos as usize);
            alloc::format!("SyntaxError: {} ({}:{}:{})", msg, name, line, col)
        })
    }
}

/// TypeScript の型を消して JavaScript にする
pub fn strip_types(text: &str, name: &str) -> Result<String, String> {
    jsparse::strip_types(text).map_err(|e| {
        let (line, col) = line_col(text, e.span.start as usize);
        alloc::format!("SyntaxError: {} ({}:{}:{})", e.message, name, line, col)
    })
}

/// strip_types のモジュール版
pub fn strip_module_types(text: &str, name: &str) -> Result<String, String> {
    jsparse::strip_module_types(text).map_err(|e| {
        let (line, col) = line_col(text, e.span.start as usize);
        alloc::format!("SyntaxError: {} ({}:{}:{})", e.message, name, line, col)
    })
}

pub fn line_col(text: &str, pos: usize) -> (usize, usize) {
    let pos = pos.min(text.len());
    let before = &text.as_bytes()[..pos];
    let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
    let col = pos - before.iter().rposition(|&b| b == b'\n').map(|p| p + 1).unwrap_or(0) + 1;
    (line, col)
}
