//! Web Animations: js/animation.js のアニメーションを、文書にかける

use alloc::string::String;
use alloc::vec::Vec;

use engine::css::{AnimationDirection, FillMode};
use engine::{Effect, EffectFrame};
use i3engine_js::builtins::{arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::node_of;
use crate::page;

fn strings(vm: &mut Vm, list: Value) -> R<Vec<String>> {
    let k = vm.key_from_str("length");
    let n = vm.get(list, k, list)?;
    let n = vm.to_number(n)? as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = vm.get(list, Value::smi(i as i32), list)?;
        out.push(vm.to_rust_string(v)?);
    }
    Ok(out)
}

// effectSet(要素, 番号, 擬似要素, [位置, 宣言, 加速のしかた, ...], 加速のしかた, 長さ, 遅れ, 後の遅れ, 回数, 始める回数, 向き, fill, 経過時間, 速さ)
fn effect_set(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(node) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let mut n = [0.0; 14];
    for i in [1, 5, 6, 7, 8, 9, 12, 13] {
        n[i] = vm.to_number(arg(args, i))?;
    }
    let pseudo = vm.to_rust_string(arg(args, 2))?;
    let frames = strings(vm, arg(args, 3))?;
    let frames = frames.as_chunks::<3>().0.iter().map(|[offset, css, easing]| EffectFrame { offset: offset.parse().unwrap_or(0.0), css: css.clone(), easing: easing.clone() });
    let frames = frames.collect();
    let easing = vm.to_rust_string(arg(args, 4))?;
    let direction = match &*vm.to_rust_string(arg(args, 10))? {
        "reverse" => AnimationDirection::Reverse,
        "alternate" => AnimationDirection::Alternate,
        "alternate-reverse" => AnimationDirection::AlternateReverse,
        _ => AnimationDirection::Normal,
    };
    let fill = match &*vm.to_rust_string(arg(args, 11))? {
        "forwards" => FillMode::Forwards,
        "backwards" => FillMode::Backwards,
        "both" => FillMode::Both,
        _ => FillMode::None,
    };
    let p = page(vm);
    let since = p.embedder.now();
    p.doc.set_effect(
        node,
        Effect {
            id: n[1] as u32,
            pseudo,
            frames,
            duration: n[5],
            delay: n[6],
            end_delay: n[7],
            count: n[8],
            iteration_start: n[9],
            direction,
            fill,
            easing,
            local: n[12],
            since,
            rate: n[13],
        },
    );
    Ok(Value::UNDEFINED)
}

fn effect_remove(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(node) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let id = vm.to_number(arg(args, 1))? as u32;
    page(vm).doc.remove_effect(node, id);
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    method(vm, n, "effectSet", 14, effect_set);
    method(vm, n, "effectRemove", 2, effect_remove);
}
