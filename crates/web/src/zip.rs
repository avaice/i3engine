//! CompressionStream / DecompressionStream と crypto.subtle.digest の下請け

use alloc::boxed::Box;
use alloc::vec::Vec;

use fetch::deflate::Deflate;
use fetch::inflate::{Format, Inflate};
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::encoding::{bytes_of, new_u8};
use crate::page;

pub(crate) enum Zip {
    In(Box<Deflate>),
    Out(Box<Inflate>),
}

/// 圧縮・展開の途中のもの（JS には番号で渡す）
#[derive(Default)]
pub(crate) struct Zips(Vec<Option<Zip>>);

fn at(vm: &Vm, v: Value) -> Option<&mut Option<Zip>> {
    page(vm).zips.0.get_mut(if v.is_smi() { v.as_smi() } else { -1 } as usize)
}

/// zipNew(形式, 展開か) → 番号。形式は 0 deflate-raw、1 deflate、2 gzip
fn zip_new(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let format = match arg(args, 0).as_smi() {
        0 => Format::Raw,
        1 => Format::Zlib,
        _ => Format::Gzip,
    };
    let zip = if arg(args, 1) == Value::TRUE { Zip::Out(Box::new(Inflate::new(format))) } else { Zip::In(Box::new(Deflate::new(format))) };
    let list = &mut page(vm).zips.0;
    let i = list.iter().position(|z| z.is_none()).unwrap_or(list.len());
    if i == list.len() {
        list.push(None);
    }
    list[i] = Some(zip);
    Ok(Value::smi(i as i32))
}

/// zipPush(番号, バイト列) → [できた分, 誤りか]
fn zip_push(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(data) = bytes_of(vm, arg(args, 1)).map(|b| b.to_vec()) else { return Ok(Value::UNDEFINED) };
    let mut out = Vec::new();
    let ok = match at(vm, arg(args, 0)) {
        Some(Some(Zip::In(z))) => {
            z.feed(&data);
            out = z.take();
            true
        }
        // 終わりの後ろに余りがあるのも誤り
        Some(Some(Zip::Out(z))) => z.feed(&data, &mut |b| out.extend_from_slice(b)) == Ok(data.len()),
        _ => false,
    };
    pair(vm, &out, ok)
}

/// zipEnd(番号) → [残り, 誤りか]。番号は返す
fn zip_end(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (out, ok) = match at(vm, arg(args, 0)).and_then(|z| z.take()) {
        Some(Zip::In(mut z)) => (z.finish(), true),
        Some(Zip::Out(z)) => (Vec::new(), z.finish().is_ok()),
        None => (Vec::new(), true),
    };
    pair(vm, &out, ok)
}

fn pair(vm: &mut Vm, out: &[u8], ok: bool) -> R<Value> {
    let data = new_u8(vm, out)?;
    vm.roots.push(data);
    let list = vm.array_from(&[data, Value::bool(!ok)]);
    vm.roots.pop();
    Ok(list)
}

/// zipDrop(番号)
fn zip_drop(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if let Some(z) = at(vm, arg(args, 0)) {
        *z = None;
    }
    Ok(Value::UNDEFINED)
}

/// digest(1 / 256 / 384 / 512, バイト列) → Uint8Array
fn digest(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    use sha2::Digest;
    let Some(data) = bytes_of(vm, arg(args, 1)) else { return Ok(Value::UNDEFINED) };
    let data = &*data;
    match arg(args, 0).as_smi() {
        1 => new_u8(vm, &sha1(data)),
        256 => new_u8(vm, &sha2::Sha256::digest(data)),
        384 => new_u8(vm, &sha2::Sha384::digest(data)),
        _ => new_u8(vm, &sha2::Sha512::digest(data)),
    }
}

/// SHA-1（FIPS 180-4）
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let whole = data.len() / 64 * 64;
    let mut tail = data[whole..].to_vec();
    tail.push(0x80);
    tail.resize((tail.len() + 8).next_multiple_of(64) - 8, 0);
    tail.extend((data.len() as u64 * 8).to_be_bytes());
    for block in data[..whole].chunks_exact(64).chain(tail.chunks_exact(64)) {
        let mut w = [0u32; 80];
        for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i {
                0..20 => (b & c | !b & d, 0x5A82_7999u32),
                20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..60 => (b & c | b & d | c & d, 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (a, b, c, d, e) = (t, a, b.rotate_left(30), c, d);
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    for (o, h) in out.chunks_exact_mut(4).zip(h) {
        o.copy_from_slice(&h.to_be_bytes());
    }
    out
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "zipNew", 2, zip_new);
    builtins::method(vm, n, "zipPush", 2, zip_push);
    builtins::method(vm, n, "zipEnd", 1, zip_end);
    builtins::method(vm, n, "zipDrop", 1, zip_drop);
    builtins::method(vm, n, "digest", 2, digest);
}
