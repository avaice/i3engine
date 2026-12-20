//! Math

use super::{arg, constant, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use core::sync::atomic::{AtomicU64, Ordering};

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let m = vm.new_plain_with(op, 4);
    let g = vm.global;
    vm.put_str(g, "Math", m, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    let tag = vm.atoms.sym_to_string_tag;
    let s = vm.new_str("Math");
    vm.put(m, tag, s, crate::shape::CONFIGURABLE);

    for (name, v) in [
        ("E", core::f64::consts::E),
        ("LN10", core::f64::consts::LN_10),
        ("LN2", core::f64::consts::LN_2),
        ("LOG10E", core::f64::consts::LOG10_E),
        ("LOG2E", core::f64::consts::LOG2_E),
        ("PI", core::f64::consts::PI),
        ("SQRT1_2", core::f64::consts::FRAC_1_SQRT_2),
        ("SQRT2", core::f64::consts::SQRT_2),
    ] {
        let x = vm.number(v);
        constant(vm, m, name, x);
    }

    macro_rules! unary {
        ($($name:expr, $f:expr);* $(;)?) => {
            $( {
                fn f(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
                    let a = arg(args, 0);
                    let x = if a.is_smi() { a.as_smi() as f64 } else { vm.to_number(a)? };
                    let g: fn(f64) -> f64 = $f;
                    Ok(vm.number(g(x)))
                }
                method(vm, m, $name, 1, f);
            } )*
        };
    }
    unary! {
        "abs", |x| x.abs();
        "acos", libm::acos;
        "acosh", libm::acosh;
        "asin", libm::asin;
        "asinh", asinh;
        "atan", libm::atan;
        "atanh", atanh;
        "cbrt", libm::cbrt;
        "ceil", libm::ceil;
        "cos", libm::cos;
        "cosh", libm::cosh;
        "exp", exp;
        "expm1", libm::expm1;
        "f16round", |x| super::typed::f16_to_f64(super::typed::f64_to_f16(x));
        "floor", libm::floor;
        "fround", |x| x as f32 as f64;
        "log", libm::log;
        "log10", libm::log10;
        "log1p", libm::log1p;
        "log2", libm::log2;
        "round", round;
        "sign", sign;
        "sin", libm::sin;
        "sinh", libm::sinh;
        "sqrt", libm::sqrt;
        "tan", libm::tan;
        "tanh", libm::tanh;
        "trunc", libm::trunc;
    }
    method(vm, m, "atan2", 2, atan2);
    method(vm, m, "clz32", 1, clz32);
    method(vm, m, "hypot", 2, hypot);
    method(vm, m, "imul", 2, imul);
    method(vm, m, "max", 2, max);
    method(vm, m, "min", 2, min);
    method(vm, m, "pow", 2, pow);
    method(vm, m, "random", 0, random);
    super::sum_precise::init(vm, m);
}

fn exp(x: f64) -> f64 {
    // libm は exp(1) が 1 ulp ずれる
    if x == 1.0 { core::f64::consts::E } else { libm::exp(x) }
}

fn asinh(x: f64) -> f64 {
    if x == 0.0 { x } else { libm::asinh(x) }
}

fn atanh(x: f64) -> f64 {
    if x == 0.0 { x } else { libm::atanh(x) }
}

fn round(x: f64) -> f64 {
    if !x.is_finite() || x.abs() >= 4503599627370496.0 {
        return x;
    }
    let r = libm::floor(x);
    let r = if x - r >= 0.5 { r + 1.0 } else { r };
    if r == 0.0 && (x < 0.0 || (x == 0.0 && x.is_sign_negative())) { -0.0 } else { r }
}

fn sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else if x > 0.0 {
        1.0
    } else {
        -1.0
    }
}

fn num(vm: &mut Vm, v: Value) -> R<f64> {
    if v.is_smi() { Ok(v.as_smi() as f64) } else { vm.to_number(v) }
}

fn atan2(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let y = num(vm, arg(args, 0))?;
    let x = num(vm, arg(args, 1))?;
    Ok(vm.number(libm::atan2(y, x)))
}

fn pow(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let x = num(vm, arg(args, 0))?;
    let y = num(vm, arg(args, 1))?;
    Ok(vm.number(crate::convert::js_pow(x, y)))
}

fn clz32(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = vm.to_uint32(arg(args, 0))?;
    Ok(Value::smi(n.leading_zeros() as i32))
}

fn imul(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = vm.to_int32(arg(args, 0))?;
    let b = vm.to_int32(arg(args, 1))?;
    let r = a.wrapping_mul(b);
    Ok(Value::try_smi(r as i64).unwrap_or_else(|| vm.number(r as f64)))
}

fn hypot(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let mut xs = alloc::vec::Vec::with_capacity(args.len());
    for &a in args {
        xs.push(num(vm, a)?);
    }
    let mut inf = false;
    let mut nan = false;
    let mut max = 0.0f64;
    for &x in &xs {
        if x.is_infinite() {
            inf = true;
        } else if x.is_nan() {
            nan = true;
        } else if x.abs() > max {
            max = x.abs();
        }
    }
    if inf {
        return Ok(vm.number(f64::INFINITY));
    }
    if nan {
        return Ok(vm.number(f64::NAN));
    }
    if max == 0.0 {
        return Ok(Value::smi(0));
    }
    // 桁あふれを避けて Kahan の和
    let mut sum = 0.0f64;
    let mut comp = 0.0f64;
    for &x in &xs {
        let r = x / max;
        let y = r * r - comp;
        let t = sum + y;
        comp = (t - sum) - y;
        sum = t;
    }
    Ok(vm.number(libm::sqrt(sum) * max))
}

fn max(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let mut r = f64::NEG_INFINITY;
    let mut nan = false;
    for &a in args {
        let x = num(vm, a)?;
        if x.is_nan() {
            nan = true;
        } else if x > r || (x == 0.0 && r == 0.0 && !x.is_sign_negative()) {
            r = x;
        }
    }
    Ok(vm.number(if nan { f64::NAN } else { r }))
}

fn min(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let mut r = f64::INFINITY;
    let mut nan = false;
    for &a in args {
        let x = num(vm, a)?;
        if x.is_nan() {
            nan = true;
        } else if x < r || (x == 0.0 && r == 0.0 && x.is_sign_negative()) {
            r = x;
        }
    }
    Ok(vm.number(if nan { f64::NAN } else { r }))
}

static RNG: AtomicU64 = AtomicU64::new(0);

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[allow(unused_unsafe)]
fn entropy(vm: &Vm) -> u64 {
    let mut e = 0u64;
    #[cfg(target_arch = "x86_64")]
    {
        e ^= unsafe { core::arch::x86_64::_rdtsc() };
    }
    #[cfg(target_arch = "x86")]
    {
        e ^= unsafe { core::arch::x86::_rdtsc() };
    }
    let marker = 0u8;
    e ^= (&marker as *const u8 as usize as u64).rotate_left(17);
    e ^= (vm as *const Vm as usize as u64).rotate_left(41);
    e ^= unsafe { (super::date::NOW)() }.to_bits();
    e
}

fn random(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    // xorshift64*。種は呼び出しのたびに状態へ混ぜる
    let mut s = RNG.load(Ordering::Relaxed);
    if s == 0 {
        s = splitmix(entropy(vm)) | 1;
    }
    s ^= s >> 12;
    s ^= s << 25;
    s ^= s >> 27;
    RNG.store(s, Ordering::Relaxed);
    let r = s.wrapping_mul(0x2545_f491_4f6c_dd1d);
    let x = (r >> 11) as f64 / 9007199254740992.0;
    Ok(vm.number(x))
}
