//! 組み込みの JS（js/*.js・domjs/*.js）のコンパイル結果を、ページの間で使い回す
//!
//! コンパイルした結果を取り出して CodeCache に置き、次のページからはそれを入れるだけにする
//! （解析もコンパイルもしない）。置き場は埋め込む側が Embedder::code_cache で渡す。
//! 取り出すのは 2 つめのページを作るとき（ページが 1 つだけのアプリでは、置き場のぶんのメモリを使わない）。

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use i3engine_js::once::Once;
use i3engine_js::template::{self, Template};
use i3engine_js::{Value, Vm};

use crate::page;

/// どの JS か
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Prelude,
    DomExt,
    Cssom,
    Xpath,
}

/// コンパイル結果の置き場。どのスレッドのページでも共有できる
#[derive(Default)]
pub struct CodeCache {
    slots: [Once<Template>; 4],
    /// この JS を実行したページがすでにある
    used: [AtomicBool; 4],
}

/// 組み込みの JS（`(function(N){…})` の形）を実行し、できた関数を n を引数に呼ぶ。
/// 外側の Err は関数を作るまでの失敗（文字列にしたもの）、内側は呼び出しの結果
pub(crate) fn run(vm: &mut Vm, slot: Slot, text: &str, name: &str, n: Value) -> Result<Result<Value, Value>, String> {
    vm.note_stack();
    let cache: Option<Arc<CodeCache>> = page(vm).embedder.code_cache();
    let cached = cache.as_ref().and_then(|c| c.slots[slot as usize].get().map(|t| template::import(vm, t)));
    let code = match cached {
        Some(code) => code,
        None => vm.compile(text, name)?,
    };
    vm.roots.push(code);
    let f = match vm.run_script(code) {
        Ok(f) => f,
        Err(e) => {
            vm.roots.pop();
            return Err(vm.error_text(e));
        }
    };
    vm.run_jobs();
    vm.roots.push(f);
    let r = vm.call(f, Value::UNDEFINED, &[n]);
    if let (None, Some(cache), Ok(_)) = (cached, cache.as_ref(), r.as_ref()) {
        if cache.used[slot as usize].swap(true, Relaxed) {
            // 初期化で呼ばれた関数までコンパイルが済んだところを取っておく
            if let Some(template) = template::export(vm, code) {
                cache.slots[slot as usize].set(template);
            }
        }
    }
    vm.roots.truncate(vm.roots.len() - 2);
    Ok(r)
}
