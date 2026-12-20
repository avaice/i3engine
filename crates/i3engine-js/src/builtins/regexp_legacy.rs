//! Annex B の RegExp の旧式の静的プロパティ（RegExp.$1・input・lastMatch など。legacy RegExp features）

use super::{accessor, accessor_key, arg};
use crate::builtins::regexp::{cache, is_legacy};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;

/// cache 配列の位置
pub const C_LEG_INPUT: u32 = 5;
pub const C_LEG_MATCHED: u32 = 6;

#[derive(Default)]
pub struct State {
    pub caps: Vec<Option<(usize, usize)>>,
    /// 捕獲の値が有効か（無効なら取得で TypeError）
    pub valid: bool,
}

pub fn init(vm: &mut Vm, c: Value) {
    let cc = cache(vm);
    let e = vm.atoms.empty;
    vm.array_set(cc, C_LEG_INPUT, e);
    vm.array_set(cc, C_LEG_MATCHED, e);
    vm.legacy.valid = true;
    accessor(vm, c, "input", Some(get_input), Some(set_input));
    accessor(vm, c, "$_", Some(get_input), Some(set_input));
    accessor(vm, c, "lastMatch", Some(get_last_match), None);
    accessor(vm, c, "$&", Some(get_last_match), None);
    accessor(vm, c, "lastParen", Some(get_last_paren), None);
    accessor(vm, c, "$+", Some(get_last_paren), None);
    accessor(vm, c, "leftContext", Some(get_left), None);
    accessor(vm, c, "$`", Some(get_left), None);
    accessor(vm, c, "rightContext", Some(get_right), None);
    accessor(vm, c, "$'", Some(get_right), None);
    let _ = accessor_key;
    accessor(vm, c, "$1", Some(get_p1), None);
    accessor(vm, c, "$2", Some(get_p2), None);
    accessor(vm, c, "$3", Some(get_p3), None);
    accessor(vm, c, "$4", Some(get_p4), None);
    accessor(vm, c, "$5", Some(get_p5), None);
    accessor(vm, c, "$6", Some(get_p6), None);
    accessor(vm, c, "$7", Some(get_p7), None);
    accessor(vm, c, "$8", Some(get_p8), None);
    accessor(vm, c, "$9", Some(get_p9), None);
}

/// RegExpBuiltinExec の成功時に呼ぶ（UpdateLegacyRegExpStaticProperties / InvalidateLegacyRegExpStaticProperties）
pub fn record(vm: &mut Vm, rx: Value, s: Value, caps: &[Option<(usize, usize)>]) {
    let cc = cache(vm);
    if is_legacy(vm, rx) {
        let f = vm.flatten(s);
        vm.array_set(cc, C_LEG_INPUT, f);
        vm.array_set(cc, C_LEG_MATCHED, f);
        vm.legacy.caps.clear();
        vm.legacy.caps.extend_from_slice(caps);
        vm.legacy.valid = true;
    } else {
        vm.legacy.valid = false;
        vm.array_set(cc, C_LEG_INPUT, Value::HOLE);
    }
}

fn check(vm: &mut Vm, this: Value) -> R<()> {
    if this != vm.intr.regexp_ctor {
        return Err(vm.type_error("RegExp legacy static property accessed on an invalid receiver"));
    }
    Ok(())
}

fn check_valid(vm: &mut Vm, this: Value) -> R<()> {
    check(vm, this)?;
    if !vm.legacy.valid {
        return Err(vm.type_error("RegExp legacy static property is not available"));
    }
    Ok(())
}

fn part(vm: &mut Vm, a: usize, b: usize) -> Value {
    let m = vm.array_get(cache(vm), C_LEG_MATCHED);
    if a >= b { vm.atoms.empty } else { vm.substring(m, a, b) }
}

fn get_input(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    check(vm, this)?;
    let v = vm.array_get(cache(vm), C_LEG_INPUT);
    if v == Value::HOLE {
        return Err(vm.type_error("RegExp legacy static property is not available"));
    }
    Ok(v)
}

fn set_input(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    check(vm, this)?;
    let s = vm.to_string(arg(args, 0))?;
    let cc = cache(vm);
    vm.array_set(cc, C_LEG_INPUT, s);
    Ok(Value::UNDEFINED)
}

fn get_last_match(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    check_valid(vm, this)?;
    match vm.legacy.caps.first().copied().flatten() {
        Some((a, b)) => Ok(part(vm, a, b)),
        None => Ok(vm.atoms.empty),
    }
}

fn get_last_paren(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    check_valid(vm, this)?;
    let n = vm.legacy.caps.len();
    match if n > 1 { vm.legacy.caps[n - 1] } else { None } {
        Some((a, b)) => Ok(part(vm, a, b)),
        None => Ok(vm.atoms.empty),
    }
}

fn get_left(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    check_valid(vm, this)?;
    match vm.legacy.caps.first().copied().flatten() {
        Some((a, _)) => Ok(part(vm, 0, a)),
        None => Ok(vm.atoms.empty),
    }
}

fn get_right(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    check_valid(vm, this)?;
    match vm.legacy.caps.first().copied().flatten() {
        Some((_, b)) => {
            let m = vm.array_get(cache(vm), C_LEG_MATCHED);
            let n = vm.str_len(m);
            Ok(part(vm, b, n))
        }
        None => Ok(vm.atoms.empty),
    }
}

fn paren(vm: &mut Vm, this: Value, i: usize) -> R<Value> {
    check_valid(vm, this)?;
    match vm.legacy.caps.get(i).copied().flatten() {
        Some((a, b)) => Ok(part(vm, a, b)),
        None => Ok(vm.atoms.empty),
    }
}

macro_rules! parens {
    ($($f:ident $i:literal;)*) => { $(fn $f(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> { paren(vm, this, $i) })* };
}
parens! { get_p1 1; get_p2 2; get_p3 3; get_p4 4; get_p5 5; get_p6 6; get_p7 7; get_p8 8; get_p9 9; }
