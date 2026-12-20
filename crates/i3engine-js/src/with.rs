//! with 文のオブジェクト環境（Object Environment Record）

use crate::heap::Kind;
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    /// HasBinding（@@unscopables を見る）
    fn with_has_binding(&mut self, obj: Value, key: Value) -> R<bool> {
        if !self.has_property(obj, key)? {
            return Ok(false);
        }
        let uk = self.atoms.sym_unscopables;
        let un = self.get(obj, uk, obj)?;
        if self.heap_is_object(un) {
            let blocked = self.get(un, key, un)?;
            if self.to_boolean(blocked) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 環境を limit 段たどって、name を持つ with オブジェクトを探す（なければ HOLE）
    pub(crate) fn with_find(&mut self, env: Value, name: Value, limit: u16) -> R<Value> {
        let key = self.to_key(name)?;
        let mut c = env;
        let mut n = 0u16;
        while c.0 != 0 && c.is_ref() && n < limit {
            if self.heap.kind(c) != Kind::Context {
                break;
            }
            if self.heap.flags(c) & crate::bytecode::WITH_CTX != 0 {
                let obj = self.array_get(c, 1);
                if self.with_has_binding(obj, key)? {
                    return Ok(obj);
                }
            }
            c = self.array_get(c, 0);
            n += 1;
        }
        Ok(Value::HOLE)
    }

    /// GetBindingValue
    pub(crate) fn with_get(&mut self, obj: Value, name: Value, strict: bool) -> R<Value> {
        let key = self.to_key(name)?;
        if !self.has_property(obj, key)? {
            if strict {
                let n = self.to_rust(name);
                return Err(self.reference_error(&alloc::format!("{} is not defined", n)));
            }
            return Ok(Value::UNDEFINED);
        }
        self.get(obj, key, obj)
    }

    /// SetMutableBinding
    pub(crate) fn with_put(&mut self, obj: Value, name: Value, v: Value, strict: bool) -> R<()> {
        let key = self.to_key(name)?;
        let exists = self.has_property(obj, key)?;
        if !exists && strict {
            let n = self.to_rust(name);
            return Err(self.reference_error(&alloc::format!("{} is not defined", n)));
        }
        let ok = self.set(obj, key, v, obj)?;
        if !ok && strict {
            let n = self.to_rust(name);
            return Err(self.type_error(&alloc::format!("Cannot assign to read only property '{}' of object", n)));
        }
        Ok(())
    }

    /// DeleteBinding
    pub(crate) fn with_delete(&mut self, obj: Value, name: Value) -> R<Value> {
        let key = self.to_key(name)?;
        Ok(Value::bool(self.delete(obj, key)?))
    }
}
