//! Intl.Segmenter（書記素は UAX #29 に沿う。単語・文は簡略化した UAX #29）

use super::*;
use alloc::boxed::Box;
use alloc::vec::Vec;

type Ranges = Vec<(u32, u32)>;

/// 最初に使うときに regexp の Unicode 表から取り出す範囲（RAM を使うので使うまで作らない）
struct Tables {
    ext: Ranges,
    extpict: Ranges,
    spacing: Ranges,
    control: Ranges,
    alpha: Ranges,
    ideo: Ranges,
    nd: Ranges,
    pc: Ranges,
    lower: Ranges,
    upper: Ranges,
    sterm: Ranges,
    close: Ranges,
    white: Ranges,
    format: Ranges,
}

static mut TABLES: Option<Box<Tables>> = None;

fn prop(name: &str, value: Option<&str>) -> Ranges {
    regexp::unicode_property_ranges(name, value).unwrap_or_default()
}

fn merge(mut a: Ranges, b: Ranges) -> Ranges {
    a.extend(b);
    a.sort_unstable();
    a
}

fn tables() -> &'static Tables {
    unsafe {
        let slot = &mut *core::ptr::addr_of_mut!(TABLES);
        if slot.is_none() {
            let gc = |v: &str| prop("General_Category", Some(v));
            *slot = Some(Box::new(Tables {
                ext: merge(prop("Grapheme_Extend", None), prop("Emoji_Modifier", None)),
                extpict: prop("Extended_Pictographic", None),
                spacing: gc("Mc"),
                control: merge(merge(gc("Cc"), gc("Zl")), gc("Zp")),
                alpha: prop("Alphabetic", None),
                ideo: prop("Ideographic", None),
                nd: gc("Nd"),
                pc: gc("Pc"),
                lower: prop("Lowercase", None),
                upper: prop("Uppercase", None),
                sterm: prop("Sentence_Terminal", None),
                close: merge(merge(merge(gc("Ps"), gc("Pe")), gc("Pi")), gc("Pf")),
                white: prop("White_Space", None),
                format: gc("Cf"),
            }));
        }
        slot.as_ref().unwrap()
    }
}

fn has(r: &Ranges, c: u32) -> bool {
    let i = r.partition_point(|&(a, _)| a <= c);
    i > 0 && c <= r[i - 1].1
}

// ---- 書記素 ----

#[derive(Clone, Copy, PartialEq)]
enum G {
    Other,
    Cr,
    Lf,
    Control,
    Extend,
    Zwj,
    Spacing,
    Prepend,
    Ri,
    L,
    V,
    T,
    Lv,
    Lvt,
    Pict,
}

fn gclass(c: u32) -> G {
    match c {
        0x0d => return G::Cr,
        0x0a => return G::Lf,
        0x200d => return G::Zwj,
        0x20..=0x7e => return G::Other,
        0x1100..=0x115f | 0xa960..=0xa97c => return G::L,
        0x1160..=0x11a7 | 0xd7b0..=0xd7c6 => return G::V,
        0x11a8..=0x11ff | 0xd7cb..=0xd7fb => return G::T,
        0xac00..=0xd7a3 => return if (c - 0xac00) % 28 == 0 { G::Lv } else { G::Lvt },
        0x1f1e6..=0x1f1ff => return G::Ri,
        0x600..=0x605 | 0x6dd | 0x70f | 0x890 | 0x891 | 0x8e2 | 0xd4e | 0x110bd | 0x110cd => return G::Prepend,
        _ => {}
    }
    if c < 0x20 || (0x7f..0xa0).contains(&c) {
        return G::Control;
    }
    if c < 0xa0 {
        return G::Other;
    }
    let t = tables();
    if has(&t.ext, c) {
        return G::Extend;
    }
    if has(&t.control, c) || (has(&t.format, c) && c != 0x200c) {
        return G::Control;
    }
    if has(&t.spacing, c) {
        return G::Spacing;
    }
    if has(&t.extpict, c) {
        return G::Pict;
    }
    G::Other
}

/// 書記素の境界（コードポイントの添字）
fn grapheme_breaks(cps: &[u32]) -> Vec<usize> {
    let n = cps.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let cls: Vec<G> = cps.iter().map(|&c| gclass(c)).collect();
    let mut ri_run = 0;
    let mut pict_zwj = false; // ExtPict Extend* ZWJ の途中
    let mut in_pict = false;
    for i in 1..n {
        let (a, b) = (cls[i - 1], cls[i]);
        // 直前の状態
        if a == G::Ri { ri_run += 1; } else { ri_run = 0; }
        if a == G::Pict {
            in_pict = true;
            pict_zwj = false;
        } else if a == G::Extend && in_pict {
            // 続ける
        } else if a == G::Zwj && in_pict {
            pict_zwj = true;
        } else {
            in_pict = false;
            pict_zwj = false;
        }
        let no_break = if a == G::Cr && b == G::Lf {
            true
        } else if matches!(a, G::Control | G::Cr | G::Lf) || matches!(b, G::Control | G::Cr | G::Lf) {
            false
        } else if a == G::L && matches!(b, G::L | G::V | G::Lv | G::Lvt) {
            true
        } else if matches!(a, G::Lv | G::V) && matches!(b, G::V | G::T) {
            true
        } else if matches!(a, G::Lvt | G::T) && b == G::T {
            true
        } else if matches!(b, G::Extend | G::Zwj | G::Spacing) {
            true
        } else if a == G::Prepend {
            true
        } else if pict_zwj && b == G::Pict {
            true
        } else {
            a == G::Ri && b == G::Ri && ri_run % 2 == 1
        };
        if !no_break {
            out.push(i);
        }
    }
    out
}

// ---- 単語 ----

#[derive(Clone, Copy, PartialEq)]
enum W {
    Other,
    Cr,
    Lf,
    Newline,
    Space,
    Extend,
    Letter,
    Numeric,
    Katakana,
    Han,
    Hira,
    MidLetter,
    MidNum,
    MidNumLet,
    ExtendNumLet,
    Ri,
    Pict,
}

fn wclass(c: u32) -> W {
    match c {
        0x0d => return W::Cr,
        0x0a => return W::Lf,
        0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => return W::Newline,
        0x20 | 0x1680 | 0x2000..=0x2006 | 0x2008..=0x200a | 0x205f | 0x3000 => return W::Space,
        0x200d => return W::Extend,
        0x3a | 0xb7 | 0x387 | 0x55f | 0x5f4 | 0x2027 | 0xfe13 | 0xfe55 | 0xff1a => return W::MidLetter,
        0x2c | 0x3b | 0x37e | 0x589 | 0x60c | 0x60d | 0x66c | 0x7f8 | 0x2044 | 0xfe10 | 0xfe14 | 0xfe50 | 0xfe54 | 0xff0c | 0xff1b => {
            return W::MidNum;
        }
        0x2e | 0x27 | 0x2018 | 0x2019 | 0x2024 | 0xfe52 | 0xff07 | 0xff0e => return W::MidNumLet,
        0x5f | 0x202f | 0x203f | 0x2040 | 0x2054 | 0xfe33 | 0xfe34 | 0xfe4d..=0xfe4f | 0xff3f => return W::ExtendNumLet,
        0x1f1e6..=0x1f1ff => return W::Ri,
        0x30a1..=0x30fa | 0x30fc..=0x30ff | 0x31f0..=0x31ff | 0x32d0..=0x32fe | 0x3300..=0x3357 | 0xff66..=0xff9f
        | 0x3031..=0x3035 | 0x309b | 0x309c | 0x30a0 => return W::Katakana,
        0x3041..=0x3096 | 0x309d..=0x309f => return W::Hira,
        0x30..=0x39 => return W::Numeric,
        0x41..=0x5a | 0x61..=0x7a => return W::Letter,
        0x21..=0x7e => return W::Other,
        _ => {}
    }
    if c < 0xa0 {
        return W::Other;
    }
    let t = tables();
    if has(&t.ext, c) || has(&t.spacing, c) || (has(&t.format, c) && c != 0x200b) {
        return W::Extend;
    }
    if has(&t.nd, c) {
        return W::Numeric;
    }
    if has(&t.ideo, c) {
        return W::Han;
    }
    if has(&t.alpha, c) {
        return W::Letter;
    }
    if has(&t.pc, c) {
        return W::ExtendNumLet;
    }
    if has(&t.extpict, c) {
        return W::Pict;
    }
    W::Other
}

fn is_ahletter(w: W) -> bool {
    w == W::Letter
}

/// 単語の境界（コードポイントの添字）
fn word_breaks(cps: &[u32]) -> Vec<usize> {
    let n = cps.len();
    let mut out = Vec::new();
    // Extend は直前の文字に付ける: 付けたあとの「実質の」クラスの列を作る
    let raw: Vec<W> = cps.iter().map(|&c| wclass(c)).collect();
    let mut cls: Vec<W> = Vec::with_capacity(n);
    for i in 0..n {
        let r = raw[i];
        if r == W::Extend && i > 0 && !matches!(raw[i - 1], W::Cr | W::Lf | W::Newline) {
            cls.push(cls[i - 1]);
            continue;
        }
        cls.push(if r == W::Extend { W::Other } else { r });
    }
    let is_ext = |i: usize| raw[i] == W::Extend && i > 0 && !matches!(raw[i - 1], W::Cr | W::Lf | W::Newline);
    // i の前の、Extend でない文字の位置
    let prev_base = |mut i: usize| -> Option<usize> {
        while i > 0 {
            i -= 1;
            if !is_ext(i) {
                return Some(i);
            }
        }
        None
    };
    let next_base = |mut i: usize| -> Option<usize> {
        i += 1;
        while i < n && is_ext(i) {
            i += 1;
        }
        if i < n { Some(i) } else { None }
    };
    let mut ri_run = 0;
    for i in 1..n {
        if is_ext(i) {
            continue;
        }
        let Some(p) = prev_base(i) else { continue };
        let (a, b) = (cls[p], cls[i]);
        if a == W::Ri { ri_run += 1; } else { ri_run = 0; }
        // 直前の直前・直後の次
        let pp = prev_base(p).map(|k| cls[k]);
        let nn = next_base(i).map(|k| cls[k]);
        let ahl = |w: Option<W>| w.is_some_and(is_ahletter);
        let no_break = if a == W::Cr && b == W::Lf {
            true
        } else if matches!(a, W::Cr | W::Lf | W::Newline) || matches!(b, W::Cr | W::Lf | W::Newline) {
            false
        } else if cps[p] == 0x200d && b == W::Pict {
            true
        } else if a == W::Space && b == W::Space && raw[p] == W::Space {
            true
        } else if is_ahletter(a) && is_ahletter(b) {
            true
        } else if is_ahletter(a) && matches!(b, W::MidLetter | W::MidNumLet) && ahl(nn) {
            true
        } else if ahl(pp) && matches!(a, W::MidLetter | W::MidNumLet) && is_ahletter(b) {
            true
        } else if a == W::Numeric && b == W::Numeric {
            true
        } else if (is_ahletter(a) && b == W::Numeric) || (a == W::Numeric && is_ahletter(b)) {
            true
        } else if pp == Some(W::Numeric) && matches!(a, W::MidNum | W::MidNumLet) && b == W::Numeric {
            true
        } else if a == W::Numeric && matches!(b, W::MidNum | W::MidNumLet) && nn == Some(W::Numeric) {
            true
        } else if a == W::Katakana && b == W::Katakana {
            true
        } else if matches!(a, W::Letter | W::Numeric | W::Katakana | W::ExtendNumLet) && b == W::ExtendNumLet {
            true
        } else if a == W::ExtendNumLet && matches!(b, W::Letter | W::Numeric | W::Katakana) {
            true
        } else {
            a == W::Ri && b == W::Ri && ri_run % 2 == 1
        };
        if !no_break {
            out.push(i);
        }
    }
    out
}

fn word_like(cps: &[u32]) -> bool {
    cps.iter().any(|&c| matches!(wclass(c), W::Letter | W::Numeric | W::Katakana | W::Han | W::Hira))
}

// ---- 文 ----

#[derive(Clone, Copy, PartialEq)]
enum S {
    Other,
    Sep,
    Sp,
    Lower,
    Upper,
    OLetter,
    Numeric,
    ATerm,
    STerm,
    Close,
    SContinue,
    Extend,
}

fn sclass(c: u32) -> S {
    match c {
        0x0a | 0x0d | 0x85 | 0x2028 | 0x2029 => return S::Sep,
        0x2e | 0x2024 | 0xfe52 | 0xff0e => return S::ATerm,
        0x2c | 0x2d | 0x3a | 0x3b | 0x55d | 0x60c | 0x60d | 0x7f8 | 0x1802 | 0x1808 | 0x2013 | 0x2014 | 0x3001 | 0xfe10 | 0xfe11
        | 0xfe13 | 0xfe31 | 0xfe32 | 0xfe50 | 0xfe51 | 0xfe55 | 0xfe58 | 0xfe63 | 0xff0c | 0xff0d | 0xff1a | 0xff64 => {
            return S::SContinue;
        }
        0x22 | 0x27 => return S::Close,
        0x20 | 0x09 | 0x0b | 0x0c => return S::Sp,
        0x30..=0x39 => return S::Numeric,
        0x61..=0x7a => return S::Lower,
        0x41..=0x5a => return S::Upper,
        _ => {}
    }
    if c < 0x80 {
        return if c == 0x21 || c == 0x3f { S::STerm } else if matches!(c, 0x28 | 0x29 | 0x5b | 0x5d | 0x7b | 0x7d) { S::Close } else { S::Other };
    }
    let t = tables();
    if has(&t.ext, c) || has(&t.spacing, c) || has(&t.format, c) {
        return S::Extend;
    }
    if has(&t.white, c) {
        return S::Sp;
    }
    if has(&t.sterm, c) {
        return S::STerm;
    }
    if has(&t.close, c) {
        return S::Close;
    }
    if has(&t.nd, c) {
        return S::Numeric;
    }
    if has(&t.lower, c) {
        return S::Lower;
    }
    if has(&t.upper, c) {
        return S::Upper;
    }
    if has(&t.alpha, c) {
        return S::OLetter;
    }
    S::Other
}

fn sentence_breaks(cps: &[u32]) -> Vec<usize> {
    let n = cps.len();
    let cls: Vec<S> = cps.iter().map(|&c| sclass(c)).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let c = cls[i];
        if c == S::Sep {
            let mut j = i + 1;
            if cps[i] == 0x0d && j < n && cps[j] == 0x0a {
                j += 1;
            }
            if j < n {
                out.push(j);
            }
            i = j;
            continue;
        }
        if c == S::ATerm || c == S::STerm {
            let term = i;
            let mut j = i + 1;
            while j < n && cls[j] == S::Extend {
                j += 1;
            }
            // ATerm . ATerm の連続は 1 つとみなす
            while j < n && (cls[j] == S::ATerm || cls[j] == S::STerm) && cls[j] == c {
                j += 1;
                while j < n && cls[j] == S::Extend {
                    j += 1;
                }
            }
            let after_term = j;
            while j < n && (cls[j] == S::Close || cls[j] == S::Extend) {
                j += 1;
            }
            while j < n && (cls[j] == S::Sp || cls[j] == S::Extend) {
                j += 1;
            }
            let mut brk = true;
            if c == S::ATerm {
                // 数字・大文字が直後に続く略語などは切らない
                let next_direct = cls.get(after_term).copied();
                if next_direct == Some(S::Numeric) {
                    brk = false;
                } else if term > 0 && matches!(cls[term - 1], S::Upper | S::Lower) && next_direct == Some(S::Upper) {
                    brk = false;
                } else {
                    // 小文字が続くなら切らない（途中の文字・記号を飛ばして最初の文字を見る）
                    let mut k = j;
                    while k < n && !matches!(cls[k], S::OLetter | S::Upper | S::Lower | S::Sep | S::ATerm | S::STerm) {
                        k += 1;
                    }
                    if k < n && cls[k] == S::Lower {
                        brk = false;
                    }
                }
            }
            if brk && j < n && matches!(cls[j], S::SContinue | S::ATerm | S::STerm) {
                brk = false;
            }
            if brk {
                // 段落の区切りまでを含める
                if j < n && cls[j] == S::Sep {
                    j += 1;
                    if cps[j - 1] == 0x0d && j < n && cps[j] == 0x0a {
                        j += 1;
                    }
                }
                if j < n {
                    out.push(j);
                }
                i = j;
            } else {
                i = after_term.max(i + 1);
            }
            continue;
        }
        i += 1;
    }
    out
}

// ---- クラス ----

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct SgCfg {
    loc: u8,
    /// 0 grapheme、1 word、2 sentence
    gran: u8,
}

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<SgCfg> {
    let d = this_intl(vm, this, K_SEGMENTER, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "Segmenter")?;
    let proto = proto_for(vm, nt, K_SEGMENTER)?;
    vm.roots.push(proto);
    let r = (|| -> R<SgCfg> {
        let opts = options_object(vm, arg(args, 1))?;
        vm.roots.push(opts);
        let r = (|| -> R<SgCfg> {
            let (loc, _) = resolve(vm, arg(args, 0), opts)?;
            let gran = enum_opt(vm, opts, "granularity", &["grapheme", "word", "sentence"])?.unwrap_or(0) as u8;
            Ok(SgCfg { loc, gran })
        })();
        vm.roots.pop();
        r
    })();
    vm.roots.pop();
    let cfg = r?;
    Ok(new_intl(vm, K_SEGMENTER, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

/// 文字列のコードユニットと、コードポイントごとの先頭ユニットの位置
fn units_of(vm: &mut Vm, s: Value) -> (Vec<u16>, Vec<u32>, Vec<usize>) {
    let s = vm.flatten(s);
    let ch = vm.flat_chars(s);
    let n = ch.len();
    let mut units = Vec::with_capacity(n);
    let mut cps = Vec::with_capacity(n);
    let mut at = Vec::with_capacity(n + 1);
    let mut i = 0;
    while i < n {
        let a = ch.at(i);
        units.push(a);
        at.push(i);
        let mut cp = a as u32;
        if (0xd800..0xdc00).contains(&a) && i + 1 < n {
            let b = ch.at(i + 1);
            if (0xdc00..0xe000).contains(&b) {
                cp = 0x10000 + ((a as u32 - 0xd800) << 10) + (b as u32 - 0xdc00);
                units.push(b);
                i += 1;
            }
        }
        cps.push(cp);
        i += 1;
    }
    at.push(n);
    (units, cps, at)
}

/// UTF-16 の位置の境界（先頭の 0 と終わりを含む）
fn boundaries(gran: u8, cps: &[u32], at: &[usize]) -> Vec<u32> {
    let br = match gran {
        0 => grapheme_breaks(cps),
        1 => word_breaks(cps),
        _ => sentence_breaks(cps),
    };
    let mut out: Vec<u32> = Vec::with_capacity(br.len() + 2);
    out.push(0);
    for b in br {
        out.push(at[b] as u32);
    }
    let end = *at.last().unwrap() as u32;
    if end > 0 {
        out.push(end);
    }
    out
}

fn this_segments(vm: &mut Vm, this: Value, what: &str) -> R<(u8, Vec<u32>, Value)> {
    let d = this_intl(vm, this, K_SEGMENTS, what)?;
    let gran = d[0];
    let b: Vec<u32> = d[1..].chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Ok((gran, b, extra(vm, this)))
}

/// 位置 i から始まる区間 [b[k], b[k+1]) の {segment, index, input, isWordLike}
fn segment_object(vm: &mut Vm, gran: u8, s: Value, start: u32, end: u32) -> Value {
    let o = vm.new_plain();
    vm.roots.push(o);
    let text = vm.substring(s, start as usize, end as usize);
    put(vm, o, "segment", text);
    put_n(vm, o, "index", start as f64);
    put(vm, o, "input", s);
    if gran == 1 {
        let sub = vm.substring(s, start as usize, end as usize);
        let (_, cps, _) = units_of(vm, sub);
        put_b(vm, o, "isWordLike", word_like(&cps));
    }
    vm.roots.pop();
    o
}

fn segment(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.Segmenter.prototype.segment")?;
    let s = vm.to_string(arg(args, 0))?;
    vm.roots.push(s);
    let (_, cps, at) = units_of(vm, s);
    let b = boundaries(c.gran, &cps, &at);
    let mut data = alloc::vec![c.gran];
    for x in &b {
        data.extend_from_slice(&x.to_le_bytes());
    }
    let proto = proto_of(vm, K_SEGMENTS);
    let o = new_intl(vm, K_SEGMENTS, proto, &data, s);
    vm.roots.pop();
    Ok(o)
}

fn containing(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (gran, b, s) = this_segments(vm, this, "%Segments.prototype%.containing")?;
    let n = vm.to_integer_or_infinity(arg(args, 0))?;
    let len = *b.last().unwrap_or(&0) as f64;
    if n < 0.0 || n >= len {
        return Ok(Value::UNDEFINED);
    }
    let n = n as u32;
    let k = b.partition_point(|&x| x <= n) - 1;
    Ok(segment_object(vm, gran, s, b[k], b[k + 1]))
}

fn segments_iterator(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_segments(vm, this, "%Segments.prototype%[@@iterator]")?;
    let proto = proto_of(vm, K_SEG_ITER);
    Ok(new_intl(vm, K_SEG_ITER, proto, &0u32.to_le_bytes(), this))
}

fn iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_intl(vm, this, K_SEG_ITER, "%SegmentIterator.prototype%.next")?;
    let k = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
    let segs = extra(vm, this);
    let (gran, b, s) = this_segments(vm, segs, "%SegmentIterator.prototype%.next")?;
    if k + 1 >= b.len() {
        return Ok(crate::builtins::iter_result(vm, Value::UNDEFINED, true));
    }
    // 次の位置を保存する
    let bytes = (k as u32 + 1).to_le_bytes();
    let bv = vm.fixed(this, 0);
    vm.heap.bytes_mut(bv.off() + 8 + 8, 4).copy_from_slice(&bytes);
    let o = segment_object(vm, gran, s, b[k], b[k + 1]);
    vm.roots.push(o);
    let r = crate::builtins::iter_result(vm, o, false);
    vm.roots.pop();
    Ok(r)
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_SEGMENTER, "Segmenter", 0, ctor, true);
    method(vm, proto, "segment", 1, segment);
    method(vm, proto, "resolvedOptions", 0, |vm, t, _| {
        let c = this_cfg(vm, t, "Intl.Segmenter.prototype.resolvedOptions")?;
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "locale", AVAILABLE[c.loc as usize]);
        put_s(vm, o, "granularity", ["grapheme", "word", "sentence"][c.gran as usize]);
        vm.roots.pop();
        Ok(o)
    });
    // Segments とその反復子のプロトタイプ
    let op = vm.intr.object_proto;
    let sp = vm.new_plain_with(op, 4);
    let table = vm.intr.intl_table;
    vm.array_set(table, K_SEGMENTS as u32, sp);
    method(vm, sp, "containing", 1, containing);
    let k = vm.atoms.sym_iterator;
    crate::builtins::method_sym(vm, sp, k, "[Symbol.iterator]", 0, segments_iterator);
    let ip = vm.new_plain_with(vm.intr.iterator_proto, 4);
    vm.array_set(table, K_SEG_ITER as u32, ip);
    method(vm, ip, "next", 0, iter_next);
    tag(vm, ip, "Segmenter String Iterator");
}
