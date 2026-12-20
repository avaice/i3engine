//! arguments オブジェクト（mapped は仮引数の環境の変数とつながる）
//!
//! 値は普通の要素に持ち、mapped な添字だけ、仮引数の変数への書き込みを両方向に写す。
//! 固定フィールド: [仮引数の環境][mapped の表（添字 → 環境の番号。外れたら -1）]

use crate::object::{Desc, R};
use crate::shape::{self, ObjKind};
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    /// 厳格でなく仮引数が単純な関数の arguments。slots[i] は i 番の仮引数の環境の番号（mapped にしないなら -1）
    pub fn create_mapped_arguments(&mut self, args: &[Value], callee: Value, env: Value, slots: &[Value]) -> Value {
        let o = crate::builtins::function::create_arguments(self, args, callee);
        let n = args.len().min(slots.len());
        self.roots.push(o);
        let map = self.alloc_array(n);
        for (i, &s) in slots.iter().take(n).enumerate() {
            self.array_set(map, i as u32, s);
        }
        self.set_fixed(o, 0, env);
        self.set_fixed(o, 1, map);
        self.roots.pop();
        o
    }

    fn fill_arguments(&mut self, o: Value, args: &[Value]) {
        if !args.is_empty() {
            let e = self.alloc_array(args.len());
            for (i, &v) in args.iter().enumerate() {
                self.array_set(e, i as u32, v);
            }
            self.heap.wv(o.off() + 8, e);
        }
    }

    /// i が mapped なら、環境の番号
    fn args_slot(&self, o: Value, i: u32) -> Option<u32> {
        let map = self.fixed(o, 1);
        if !map.is_ref() || i >= self.array_len(map) {
            return None;
        }
        let s = self.array_get(map, i);
        (s.is_smi() && s.as_smi() >= 0).then(|| s.as_smi() as u32)
    }

    pub(crate) fn args_is_mapped(&self, o: Value, key: Value) -> bool {
        key.is_smi() && key.as_smi() >= 0 && self.args_slot(o, key.as_smi() as u32).is_some()
    }

    /// arguments[i] への書き込みを仮引数に写す
    pub(crate) fn args_to_param(&mut self, o: Value, key: Value, v: Value) {
        if !key.is_smi() || key.as_smi() < 0 {
            return;
        }
        if let Some(s) = self.args_slot(o, key.as_smi() as u32) {
            let env = self.fixed(o, 0);
            self.array_set(env, s + 1, v);
        }
    }

    pub(crate) fn args_unmap(&mut self, o: Value, key: Value) {
        if self.args_is_mapped(o, key) {
            let map = self.fixed(o, 1);
            self.array_set(map, key.as_smi() as u32, Value::smi(-1));
        }
    }

    /// 仮引数 i への代入を arguments[i] に写す
    pub(crate) fn param_to_args(&mut self, o: Value, i: u32, v: Value) {
        if !o.is_ref() || !self.heap_is_object(o) || self.obj_kind(o) != ObjKind::Arguments || self.args_slot(o, i).is_none() {
            return;
        }
        let key = Value::smi(i as i32);
        if let Some((loc, _)) = self.find_own(o, key) {
            let _ = self.write_own(o, key, loc, v);
        }
    }

    /// mapped な添字の [[DefineOwnProperty]]
    pub(crate) fn define_mapped_arguments(&mut self, o: Value, key: Value, desc: Desc) -> R<bool> {
        let slot = self.args_slot(o, key.as_smi() as u32).unwrap();
        let env = self.fixed(o, 0);
        let mut d = desc;
        if desc.is_data() && desc.value.is_none() && desc.writable == Some(false) {
            d.value = Some(self.array_get(env, slot + 1));
        }
        if !self.define_own_ordinary(o, key, d)? {
            return Ok(false);
        }
        if desc.is_accessor() {
            self.args_unmap(o, key);
        } else {
            if let Some(v) = desc.value {
                self.array_set(env, slot + 1, v);
            }
            if desc.writable == Some(false) {
                self.args_unmap(o, key);
            }
        }
        Ok(true)
    }
}
