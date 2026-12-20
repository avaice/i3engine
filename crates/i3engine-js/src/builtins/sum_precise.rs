//! Math.sumPrecise（正確な和を 1 回だけ丸める）

use super::{arg, collections, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

/// 2^-1074 を単位とする固定幅の非負整数（f64 の有限値の和は 2^1024 未満の整数に収まる）
const LIMBS: usize = 40;

struct Big([u64; LIMBS]);

impl Big {
    fn add(&mut self, m: u64, k: usize) {
        let w = (m as u128) << (k % 64);
        let mut i = k / 64;
        let mut carry = 0u128;
        let mut part = w;
        while (part != 0 || carry != 0) && i < LIMBS {
            let s = self.0[i] as u128 + (part & u64::MAX as u128) + carry;
            self.0[i] = s as u64;
            carry = s >> 64;
            part >>= 64;
            i += 1;
        }
    }

    /// self - other（self >= other）
    fn sub(&mut self, other: &Big) {
        let mut borrow = 0u64;
        for i in 0..LIMBS {
            let (a, b1) = self.0[i].overflowing_sub(other.0[i]);
            let (b, b2) = a.overflowing_sub(borrow);
            self.0[i] = b;
            borrow = (b1 | b2) as u64;
        }
    }

    fn cmp(&self, other: &Big) -> core::cmp::Ordering {
        for i in (0..LIMBS).rev() {
            if self.0[i] != other.0[i] {
                return self.0[i].cmp(&other.0[i]);
            }
        }
        core::cmp::Ordering::Equal
    }

    fn bit(&self, n: usize) -> bool {
        self.0[n / 64] >> (n % 64) & 1 == 1
    }

    /// 最上位ビットの位置
    fn top(&self) -> Option<usize> {
        (0..LIMBS).rev().find(|&i| self.0[i] != 0).map(|i| i * 64 + 63 - self.0[i].leading_zeros() as usize)
    }

    /// 偶数丸めで f64 にする
    fn to_f64(&self) -> f64 {
        let Some(h) = self.top() else { return 0.0 };
        if h < 53 {
            return f64::from_bits(self.0[0]);
        }
        let s = h - 52;
        let mut mant = 0u64;
        for b in 0..53 {
            if self.bit(s + b) {
                mant |= 1 << b;
            }
        }
        let half = self.bit(s - 1);
        let sticky = (0..s - 1).any(|b| self.bit(b));
        if half && (sticky || mant & 1 == 1) {
            mant += 1;
        }
        let bits = mant + ((s as u64) << 52);
        if bits >= 0x7FF0_0000_0000_0000 { f64::INFINITY } else { f64::from_bits(bits) }
    }
}

pub fn init(vm: &mut Vm, m: Value) {
    method(vm, m, "sumPrecise", 1, sum_precise);
}

#[derive(PartialEq)]
enum State {
    MinusZero,
    Finite,
    PlusInf,
    MinusInf,
    Nan,
}

fn sum_precise(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let items = arg(args, 0);
    if items.is_nullish() {
        return Err(vm.type_error("Math.sumPrecise requires an iterable"));
    }
    let mut state = State::MinusZero;
    let mut pos = Big([0; LIMBS]);
    let mut neg = Big([0; LIMBS]);
    collections::iterate(vm, items, &mut |vm, v| {
        if !vm.is_number(v) {
            return Err(vm.type_error("Math.sumPrecise: value is not a number"));
        }
        let x = vm.to_number(v)?;
        if x.is_nan() {
            state = State::Nan;
        } else if x == f64::INFINITY {
            state = if state == State::MinusInf { State::Nan } else if state == State::Nan { State::Nan } else { State::PlusInf };
        } else if x == f64::NEG_INFINITY {
            state = if state == State::PlusInf { State::Nan } else if state == State::Nan { State::Nan } else { State::MinusInf };
        } else if !(x == 0.0 && x.is_sign_negative()) {
            if state == State::MinusZero {
                state = State::Finite;
            }
            if state == State::Finite {
                let bits = x.to_bits();
                let e = ((bits >> 52) & 0x7FF) as usize;
                let f = bits & ((1 << 52) - 1);
                let (m, k) = if e == 0 { (f, 0) } else { (f | 1 << 52, e - 1) };
                if x < 0.0 {
                    neg.add(m, k);
                } else {
                    pos.add(m, k);
                }
            }
        }
        Ok(())
    })?;
    let r = match state {
        State::Nan => f64::NAN,
        State::PlusInf => f64::INFINITY,
        State::MinusInf => f64::NEG_INFINITY,
        State::MinusZero => -0.0,
        State::Finite => match pos.cmp(&neg) {
            core::cmp::Ordering::Equal => 0.0,
            core::cmp::Ordering::Greater => {
                pos.sub(&neg);
                pos.to_f64()
            }
            core::cmp::Ordering::Less => {
                neg.sub(&pos);
                -neg.to_f64()
            }
        },
    };
    Ok(vm.number(r))
}
