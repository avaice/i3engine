//! JSON.parse のソーステキスト（reviver の context.source）と JSON.rawJSON / JSON.isRawJSON

use super::{arg, json};
use crate::object::R;
use crate::shape::{self, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;

/// JSON Parse Record
pub struct Node {
    pub val: Value,
    /// プリミティブのソース
    pub src: Vec<u16>,
    pub kind: NodeKind,
}

pub enum NodeKind {
    Prim,
    Arr(Vec<Node>),
    Obj(Vec<(Vec<u16>, Node)>),
}

struct Builder<'a> {
    s: &'a [u16],
    i: usize,
}

fn is_ws(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0a | 0x0d)
}

impl Builder<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && is_ws(self.s[self.i]) {
            self.i += 1;
        }
    }

    /// 検証済みの文字列リテラルをデコードする
    fn string(&mut self) -> Vec<u16> {
        self.i += 1;
        let mut out = Vec::new();
        while self.i < self.s.len() {
            let c = self.s[self.i];
            self.i += 1;
            match c {
                0x22 => break,
                0x5c => {
                    let e = self.s[self.i];
                    self.i += 1;
                    out.push(match e {
                        0x62 => 8,
                        0x66 => 12,
                        0x6e => 10,
                        0x72 => 13,
                        0x74 => 9,
                        0x75 => {
                            let mut v = 0u32;
                            for k in 0..4 {
                                v = v * 16 + (self.s[self.i + k] as u8 as char).to_digit(16).unwrap_or(0);
                            }
                            self.i += 4;
                            v as u16
                        }
                        c => c,
                    });
                }
                c => out.push(c),
            }
        }
        out
    }

    fn node(&mut self, vm: &mut Vm, v: Value) -> R<Node> {
        self.ws();
        if v.is_ref() {
            vm.roots.push(v);
        }
        match self.s[self.i] {
            0x5b => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.s[self.i] == 0x5d {
                    self.i += 1;
                } else {
                    loop {
                        let k = vm.index_key(items.len() as u32);
                        let ev = vm.get(v, k, v)?;
                        items.push(self.node(vm, ev)?);
                        self.ws();
                        let c = self.s[self.i];
                        self.i += 1;
                        if c == 0x5d {
                            break;
                        }
                    }
                }
                Ok(Node { val: v, src: Vec::new(), kind: NodeKind::Arr(items) })
            }
            0x7b => {
                self.i += 1;
                let mut entries: Vec<(Vec<u16>, Node)> = Vec::new();
                self.ws();
                if self.s[self.i] == 0x7d {
                    self.i += 1;
                } else {
                    loop {
                        self.ws();
                        let key = self.string();
                        self.ws();
                        self.i += 1;
                        let ks = vm.new_str16(&key);
                        let k = vm.to_key(ks)?;
                        let ev = vm.get(v, k, v)?;
                        let child = self.node(vm, ev)?;
                        match entries.iter_mut().find(|e| e.0 == key) {
                            Some(e) => e.1 = child,
                            None => entries.push((key, child)),
                        }
                        self.ws();
                        let c = self.s[self.i];
                        self.i += 1;
                        if c == 0x7d {
                            break;
                        }
                    }
                }
                Ok(Node { val: v, src: Vec::new(), kind: NodeKind::Obj(entries) })
            }
            _ => {
                let st = self.i;
                if self.s[st] == 0x22 {
                    self.string();
                } else {
                    while self.i < self.s.len() && !is_ws(self.s[self.i]) && !matches!(self.s[self.i], 0x2c | 0x5d | 0x7d) {
                        self.i += 1;
                    }
                }
                Ok(Node { val: v, src: self.s[st..self.i].to_vec(), kind: NodeKind::Prim })
            }
        }
    }
}

/// 構文が正しいと分かっているテキストと、その解析結果から Parse Record を作る。
/// 作った Node の値は vm.roots に積む（呼び出し側が戻す）
pub fn build(vm: &mut Vm, s: &[u16], v: Value) -> R<Node> {
    Builder { s, i: 0 }.node(vm, v)
}

pub fn key_units(vm: &mut Vm, k: Value) -> Vec<u16> {
    if k.is_smi() {
        return alloc::format!("{}", k.as_smi()).encode_utf16().collect();
    }
    let c = vm.chars(k);
    (0..c.len()).map(|i| c.at(i)).collect()
}

pub fn init(vm: &mut Vm, j: Value) {
    super::method(vm, j, "rawJSON", 1, raw_json);
    super::method(vm, j, "isRawJSON", 1, is_raw_json);
}

fn raw_json(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    vm.roots.push(s);
    let r = raw_json_inner(vm, s);
    vm.roots.pop();
    r
}

fn raw_json_inner(vm: &mut Vm, s: Value) -> R<Value> {
    let units = key_units(vm, s);
    let (Some(&first), Some(&last)) = (units.first(), units.last()) else {
        return Err(vm.syntax_error("Invalid value for JSON.rawJSON"));
    };
    if is_ws(first) || is_ws(last) || first == 0x7b || first == 0x5b {
        return Err(vm.syntax_error("Invalid value for JSON.rawJSON"));
    }
    json::parse_text(vm, s)?;
    let sh = vm.root_shape(ObjKind::RawJson, Value::NULL, 1);
    let o = vm.new_object(sh);
    vm.roots.push(o);
    let k = vm.key_from_str("rawJSON");
    vm.put(o, k, s, shape::ENUMERABLE);
    let r = vm.prevent_extensions(o);
    vm.roots.pop();
    r?;
    Ok(o)
}

fn is_raw_json(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    Ok(Value::bool(vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::RawJson))
}
