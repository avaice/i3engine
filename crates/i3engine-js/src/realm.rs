//! Realm: 組み込みオブジェクトと大域オブジェクトの組。Vm は今の Realm の状態を持ち、切り替えるときに入れ替える

use crate::object::R;
use crate::shape::ObjKind;
use crate::value::Value;
use crate::vm::{MAX_REALMS, NATIVE_INDEX_BITS, Vm};
use alloc::string::String;

const INDEX_MASK: u32 = (1 << NATIVE_INDEX_BITS) - 1;

impl Vm {
    /// 組み込み関数の番号（今の Realm のもの）を固定フィールド 0 の値にする
    #[inline]
    pub fn native_value(&self, index: u32) -> Value {
        debug_assert!(index <= INDEX_MASK);
        Value::smi((index | self.realm << NATIVE_INDEX_BITS) as i32)
    }

    /// 組み込み関数の natives の番号
    #[inline]
    pub fn native_index_of(&self, f: Value) -> usize {
        (self.fixed(f, 0).as_smi() as u32 & INDEX_MASK) as usize
    }

    /// 組み込み関数を呼ぶ前に、その Realm へ移る（natives の番号を返す）
    #[inline]
    pub(crate) fn native_enter(&mut self, f: Value) -> usize {
        jsparse::pulse::spend(&mut self.pulse, 16);
        let v = self.fixed(f, 0).as_smi() as u32;
        if self.multi_realm {
            self.switch_realm(v >> NATIVE_INDEX_BITS);
        }
        (v & INDEX_MASK) as usize
    }

    /// コードの Realm へ移る
    #[inline]
    pub(crate) fn enter_code_realm(&mut self, code: Value) {
        if self.multi_realm {
            let r = self.code_realm(code);
            self.switch_realm(r);
        }
    }

    fn exchange_realm(&mut self, i: usize) {
        let r = &mut self.realms[i];
        core::mem::swap(&mut self.intr, &mut r.intr);
        core::mem::swap(&mut self.global, &mut r.global);
        core::mem::swap(&mut self.global_lex, &mut r.global_lex);
        core::mem::swap(&mut self.global_lex_names, &mut r.global_lex_names);
        core::mem::swap(&mut self.global_lex_values, &mut r.global_lex_values);
        core::mem::swap(&mut self.global_const, &mut r.global_const);
    }

    /// 今の Realm を切り替える
    pub fn switch_realm(&mut self, to: u32) {
        let from = self.realm;
        if from == to {
            return;
        }
        self.exchange_realm(from as usize);
        self.exchange_realm(to as usize);
        self.realm = to;
    }

    /// 新しい Realm を作って番号を返す（組み込みオブジェクトと大域オブジェクトは新しく作る）
    pub fn create_realm(&mut self) -> u32 {
        assert!(self.realms.len() < MAX_REALMS, "js: too many realms");
        let id = self.realms.len() as u32;
        self.realms.push(Default::default());
        self.multi_realm = true;
        let prev = self.realm;
        let gc = core::mem::replace(&mut self.gc_enabled, false);
        self.switch_realm(id);
        crate::builtins::init_realm(self);
        self.switch_realm(prev);
        self.gc_enabled = gc;
        id
    }

    /// 今の Realm の番号
    pub fn current_realm(&self) -> u32 {
        self.realm
    }

    /// Realm の大域オブジェクト
    pub fn realm_global(&self, realm: u32) -> Value {
        if realm == self.realm { self.global } else { self.realms[realm as usize].global }
    }

    /// 指定した Realm を今の Realm にして f を実行する（終わったら戻す）
    pub fn with_realm<T>(&mut self, realm: u32, f: impl FnOnce(&mut Vm) -> T) -> T {
        let saved = self.realm;
        self.switch_realm(realm);
        let r = f(self);
        self.switch_realm(saved);
        r
    }

    /// 指定した Realm でスクリプトを実行する。例外は文字列にして返す
    pub fn eval_script_in(&mut self, realm: u32, text: &str, name: &str) -> Result<Value, String> {
        self.with_realm(realm, |vm| vm.eval_script(text, name))
    }

    /// 関数の [[Realm]]（GetFunctionRealm）。呼べない値や Proxy の取り消しは TypeError
    pub fn function_realm(&mut self, f: Value) -> R<u32> {
        let mut f = f;
        loop {
            if !self.heap_is_object(f) {
                return Ok(self.realm);
            }
            match self.obj_kind(f) {
                ObjKind::Function => {
                    let c = self.fixed(f, 0);
                    return Ok(self.code_realm(c));
                }
                ObjKind::Native => return Ok(self.fixed(f, 0).as_smi() as u32 >> NATIVE_INDEX_BITS),
                ObjKind::Bound => f = self.fixed(f, 0),
                ObjKind::Wrapped => return Ok(self.fixed(f, 1).as_smi() as u32),
                ObjKind::Proxy => {
                    let handler = self.fixed(f, 1);
                    if handler == Value::NULL {
                        return Err(self.type_error("Cannot perform operation on a revoked proxy"));
                    }
                    f = self.fixed(f, 0);
                }
                _ => return Ok(self.realm),
            }
        }
    }
}
