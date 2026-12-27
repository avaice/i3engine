//! インタプリタ
//!
//! JS から JS への呼び出しはフレームを積むだけで Rust の再帰はしない。
//! Rust から JS を呼ぶとき（組み込み関数のコールバックなど）は run を入れ子に呼ぶ。
//! フレームのレジスタは vm.stack に [レジスタ × nregs][仮引数より多い実引数] と並ぶ。

use crate::bytecode::{self, Code, Op};
use crate::heap::{Kind, header};
use crate::object::R;
use crate::shape::{self, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

#[derive(Clone, Copy)]
// 機械語が番地を計算しやすいように、大きさを 64 バイトにそろえる
#[cfg_attr(any(target_arch = "x86", target_arch = "x86_64"), repr(C, align(64)))]
pub struct Frame {
    pub code: Value,
    pub func: Value,
    pub this: Value,
    pub new_target: Value,
    pub env: Value,
    pub acc: Value,
    /// ジェネレータ・async のオブジェクト
    pub genr: Value,
    pub pc: u32,
    pub base: u32,
    pub argc: u32,
    pub ctx_depth: u16,
    /// 呼んだ側の Realm
    pub caller_realm: u16,
    /// new で呼ばれた
    pub construct: bool,
    /// Rust から呼ばれた（返ったら run を抜ける）
    pub boundary: bool,
    pub resume_mode: u8,
    /// 機械語の戻り先（0 なら、戻るときにインタプリタか Rust を通る）
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub ret: usize,
}

impl Frame {
    pub fn roots(&self) -> [Value; 7] {
        [self.code, self.func, self.this, self.new_target, self.env, self.acc, self.genr]
    }
}

pub enum Job {
    /// 関数を args の先頭 argc 個で呼ぶ
    Call { f: Value, this: Value, args: [Value; 2], argc: u8 },
    /// Promise の反応（builtins::promise）
    Reaction { reaction: Value, arg: Value, rejected: bool },
}

impl Job {
    pub fn roots(&self) -> [Value; 4] {
        match self {
            Job::Call { f, this, args, .. } => [*f, *this, args[0], args[1]],
            Job::Reaction { reaction, arg, .. } => [*reaction, *arg, Value(0), Value(0)],
        }
    }
}

/// 再開の種類
pub const RESUME_NEXT: u8 = 0;
pub const RESUME_THROW: u8 = 1;
pub const RESUME_RETURN: u8 = 2;
// async の yield* の途中の種類（yield_star_call）
const STAR_AWAIT_RETURN: i32 = 5;
const STAR_RETURN_NEXT: i32 = 6;
const STAR_RETURN_VALUE: i32 = 7;
const STAR_CLOSE: i32 = 8;
const STAR_RETURN: i32 = 9;

enum StarStep {
    Yield(Value),
    Done(Value),
    Again,
}

/// run の終わり方
pub enum Exit {
    Return(Value),
    /// ジェネレータが止まった（yield した値）
    Suspend(Value),
}

/// IC の off: props の番号であることの印
const IC_OUT: u32 = 1 << 31;
/// for-in のキーの一覧を覚えるとき、たどるプロトタイプの数の上限
const FOR_IN_PROTOS: usize = 4;

/// for-in のキーの一覧（Vm::for_in_cache）
#[derive(Clone, Copy, Default)]
pub(crate) struct ForInKeys {
    /// 受け手の形（0 は空）
    shape: u32,
    keys: Value,
    /// プロトタイプの形。変わっていれば使わない
    protos: [u32; FOR_IN_PROTOS],
}

pub(crate) const MAX_FRAMES: usize = 10000;
/// run が入れ子になって使ってよいスタックのバイト数。Kingy のアプリのスタックは 1MB
const MAX_NATIVE_STACK: usize = 768 << 10;

#[inline(always)]
fn rd16(b: *const u8, at: usize) -> u16 {
    unsafe { u16::from_le((b.add(at) as *const u16).read_unaligned()) }
}
#[inline(always)]
fn rd32(b: *const u8, at: usize) -> u32 {
    unsafe { (b.add(at) as *const u32).read_unaligned() }
}

/// 数の剰余。整数どうしなら整数で求める
#[inline]
fn num_rem(x: f64, y: f64) -> f64 {
    if x.is_finite() && y.is_finite() && y != 0.0 && x.abs() < 9.0e15 && y.abs() < 9.0e15
        && x == libm::trunc(x) && y == libm::trunc(y)
    {
        let m = (x as i64) % (y as i64);
        if m == 0 && x.is_sign_negative() { -0.0 } else { m as f64 }
    } else {
        libm::fmod(x, y)
    }
}

impl Vm {
    // ---- 関数を作る ----

    pub fn new_closure(&mut self, code: Value, env: Value, home: Value) -> Value {
        let flags = self.code_flags(code);
        let s = if flags & bytecode::ARROW != 0 {
            if flags & bytecode::ASYNC != 0 { self.intr.async_function_shape } else { self.intr.arrow_shape }
        } else if flags & bytecode::CLASS_CTOR != 0 {
            self.intr.class_ctor_shape
        } else if flags & bytecode::GENERATOR != 0 {
            if flags & bytecode::ASYNC != 0 { self.intr.async_generator_shape } else { self.intr.generator_shape }
        } else if flags & bytecode::ASYNC != 0 || flags & bytecode::METHOD != 0 {
            if flags & bytecode::ASYNC != 0 { self.intr.async_function_shape } else { self.intr.method_shape }
        } else if flags & bytecode::STRICT == 0 {
            self.intr.sloppy_function_shape
        } else {
            self.intr.function_shape
        };
        let f = self.new_object(s);
        self.set_fixed(f, 0, code);
        self.set_fixed(f, 1, env);
        self.set_fixed(f, 2, home);
        self.set_fixed(f, 3, Value(0));
        // prototype は最初に読まれるときに作る
        if s == self.intr.function_shape
            || s == self.intr.sloppy_function_shape
            || s == self.intr.generator_shape || s == self.intr.async_generator_shape {
            let off = f.off() + shape::fixed_offset(4);
            self.heap.wv(off, Value::HOLE);
        }
        f
    }

    /// 関数の length（Function と Native と Bound）
    pub fn function_length(&mut self, f: Value) -> u32 {
        match self.obj_kind(f) {
            ObjKind::Function => {
                let c = self.fixed(f, 0);
                self.code_length(c) as u32
            }
            ObjKind::Native => {
                let i = self.native_index_of(f);
                self.natives[i].length
            }
            _ => 0,
        }
    }

    pub fn function_name(&mut self, f: Value) -> Value {
        match self.obj_kind(f) {
            ObjKind::Function => {
                let c = self.fixed(f, 0);
                let n = self.code_name(c);
                if n.0 == 0 { self.atoms.empty } else { n }
            }
            ObjKind::Native => {
                let i = self.native_index_of(f);
                let n = self.natives[i].name;
                self.intern_str(n)
            }
            _ => self.atoms.empty,
        }
    }

    // ---- 打ち切り ----

    /// 実行中のスクリプトを打ち切る（HTML の abort a running script）。組み込み関数は、返した値をそのまま Err で返す。
    /// catch と finally を通らずに、Rust が始めた一番外の呼び出し（enter）まで戻る。それまで新しい呼び出しは始まらない
    pub fn abort(&mut self) -> Value {
        self.aborting = true;
        Value::HOLE
    }

    /// 仕事の量を数え、埋め込む側へ戻る（pulse）。続けずに打ち切るなら true
    #[inline(always)]
    pub(crate) fn spend(&mut self, work: i32) -> bool {
        self.pulse -= work;
        self.pulse < 0 && self.beat()
    }

    #[cold]
    #[inline(never)]
    fn beat(&mut self) -> bool {
        jsparse::pulse::beat(&mut self.pulse);
        if self.stopped() {
            self.abort();
        }
        self.aborting
    }

    /// stop が立っているか。立っている間は、打ち切ったままにして、次の呼び出しも始めない
    fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed))
    }

    /// 例外が abort によるものか。HOLE は JS に見せない値なので、呼び出しの引数や例外のプロパティにしない
    pub fn is_abort(e: Value) -> bool {
        e == Value::HOLE
    }

    /// 打ち切って、一番外の呼び出しへ戻る途中か
    pub(crate) fn unwinding_abort(&self) -> bool {
        self.aborting && self.entered > 0
    }

    /// 打ち切られてから、まだ次の呼び出しを始めていないか
    pub fn aborted(&self) -> bool {
        self.aborting
    }

    #[inline(always)]
    fn enter(&mut self) -> R<()> {
        if self.aborting {
            if self.entered > 0 || self.stopped() {
                return Err(Value::HOLE);
            }
            self.aborting = false;
        }
        self.entered += 1;
        Ok(())
    }

    /// enter と対。途中の組み込み関数が打ち切りを受け止めていても、続けない
    #[inline(always)]
    fn leave<T>(&mut self, r: R<T>) -> R<T> {
        self.entered -= 1;
        if self.aborting { Err(Value::HOLE) } else { r }
    }

    // ---- 呼び出し（Rust から） ----

    /// f のあと、今の Realm に戻す。その間の GC に捨てさせない
    #[inline(always)]
    fn back_to_realm<T>(&mut self, f: impl FnOnce(&mut Vm) -> T) -> T {
        let (saved, pins) = (self.realm, self.realm_pins.len());
        if self.multi_realm {
            self.realm_pins.push(saved);
        }
        let r = f(self);
        if self.multi_realm {
            self.realm_pins.truncate(pins);
            self.switch_realm(saved);
        }
        r
    }

    /// f(this, ...args)
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> R<Value> {
        self.enter()?;
        let r = self.back_to_realm(|vm| vm.call_in(f, this, args));
        self.leave(r)
    }

    /// 今の Realm で動く組み込み関数の呼び出し（same_realm で確かめておく）
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub(crate) fn call_native(&mut self, f: Value, this: Value, args: &[Value]) -> R<Value> {
        self.enter()?;
        let i = self.native_enter(f, this);
        let saved = core::mem::replace(&mut self.native_callee, f);
        self.native_new_target = Value::UNDEFINED;
        let r = (self.natives[i].f)(self, this, args);
        self.native_callee = saved;
        self.leave(r)
    }

    fn call_in(&mut self, f: Value, this: Value, args: &[Value]) -> R<Value> {
        self.note_stack();
        if args.contains(&Value::HOLE) {
            return Err(Value::HOLE); // 打ち切りの値を、例外として渡そうとしている
        }
        if !self.heap_is_object(f) {
            let d = self.describe(f);
            return Err(self.type_error(&alloc::format!("{} is not a function", d)));
        }
        match self.obj_kind(f) {
            ObjKind::Function => {
                let code = self.fixed(f, 0);
                self.ensure_compiled(code)?;
                self.enter_code_realm(code);
                let flags = self.code_flags(code);
                if flags & bytecode::CLASS_CTOR != 0 {
                    return Err(self.type_error("Class constructor cannot be invoked without 'new'"));
                }
                if flags & (bytecode::GENERATOR | bytecode::ASYNC) != 0 {
                    return self.start_special(f, this, args);
                }
                self.push_frame(f, code, this, args, Value::UNDEFINED, false, true)?;
                match self.run()? {
                    Exit::Return(v) => Ok(v),
                    Exit::Suspend(_) => unreachable!(),
                }
            }
            ObjKind::Native => {
                let i = self.native_enter(f, this);
                let nf = self.natives[i].f;
                let saved = self.native_callee;
                self.native_callee = f;
                self.native_new_target = Value::UNDEFINED;
                let r = nf(self, this, args);
                self.native_callee = saved;
                r
            }
            ObjKind::Bound => {
                let target = self.fixed(f, 0);
                let bthis = self.fixed(f, 1);
                let bargs = self.fixed(f, 2);
                let mut all: Vec<Value> = Vec::new();
                if bargs.0 != 0 {
                    for i in 0..self.array_len(bargs) {
                        all.push(self.array_get(bargs, i));
                    }
                }
                all.extend_from_slice(args);
                let n = self.roots.len();
                self.roots.extend_from_slice(&all);
                let r = self.call(target, bthis, &all);
                self.roots.truncate(n);
                r
            }
            ObjKind::Proxy => crate::builtins::proxy::call(self, f, this, args),
            ObjKind::Host if self.is_callable(f) && self.host_hooks.is_some() => {
                let h = self.host_hooks.unwrap();
                (h.call)(self, f, this, args)
            }
            ObjKind::Wrapped => crate::builtins::shadow_realm::call_wrapped(self, f, this, args),
            _ => {
                let d = self.describe(f);
                Err(self.type_error(&alloc::format!("{} is not a function", d)))
            }
        }
    }

    /// new f(...args)
    pub fn construct(&mut self, f: Value, args: &[Value], new_target: Value) -> R<Value> {
        self.enter()?;
        let r = self.back_to_realm(|vm| vm.construct_in(f, args, new_target));
        self.leave(r)
    }

    fn construct_in(&mut self, f: Value, args: &[Value], new_target: Value) -> R<Value> {
        self.note_stack();
        if args.contains(&Value::HOLE) {
            return Err(Value::HOLE); // 打ち切りの値を、例外として渡そうとしている
        }
        if !self.is_constructor(f) {
            let d = self.describe(f);
            return Err(self.type_error(&alloc::format!("{} is not a constructor", d)));
        }
        match self.obj_kind(f) {
            ObjKind::Function => {
                let code = self.fixed(f, 0);
                self.ensure_compiled(code)?;
                let caller = self.realm;
                self.enter_code_realm(code);
                let flags = self.code_flags(code);
                let this = if flags & bytecode::DERIVED != 0 {
                    Value::HOLE
                } else {
                    let o = if new_target == f {
                        self.create_this(f)?
                    } else {
                        self.ordinary_create_from(new_target, |vm| vm.intr.object_proto)?
                    };
                    if flags & bytecode::CLASS_CTOR != 0 {
                        self.init_fields(f, o)?;
                    }
                    o
                };
                self.switch_realm(caller);
                self.push_frame(f, code, this, args, new_target, true, true)?;
                match self.run()? {
                    Exit::Return(v) => Ok(v),
                    Exit::Suspend(_) => unreachable!(),
                }
            }
            ObjKind::Native => {
                let i = self.native_enter(f, Value::HOLE);
                let nf = self.natives[i].f;
                let saved = (self.native_callee, self.native_new_target);
                self.native_callee = f;
                self.native_new_target = new_target;
                let r = nf(self, Value::HOLE, args);
                (self.native_callee, self.native_new_target) = saved;
                r
            }
            ObjKind::Bound => {
                let target = self.fixed(f, 0);
                let bargs = self.fixed(f, 2);
                let mut all: Vec<Value> = Vec::new();
                if bargs.0 != 0 {
                    for i in 0..self.array_len(bargs) {
                        all.push(self.array_get(bargs, i));
                    }
                }
                all.extend_from_slice(args);
                let nt = if new_target == f { target } else { new_target };
                let n = self.roots.len();
                self.roots.extend_from_slice(&all);
                let r = self.construct(target, &all, nt);
                self.roots.truncate(n);
                r
            }
            ObjKind::Proxy => crate::builtins::proxy::construct(self, f, args, new_target),
            _ => Err(self.type_error("not a constructor")),
        }
    }

    /// new f の this（f は JS の関数）。prototype のスロットを直接読む
    fn create_this(&mut self, f: Value) -> R<Value> {
        let c = self.code(self.fixed(f, 0)).this_shape;
        if c.func_shape == self.heap.r32(f.off()) && self.heap.rv(f.off() + c.off) == c.proto {
            return Ok(self.new_object(c.shape));
        }
        let pk = self.atoms.prototype;
        let proto = match self.find_own(f, pk) {
            Some((crate::object::Loc::Field(off), attrs)) if attrs & shape::ACCESSOR == 0 => {
                let p = self.heap.rv(off);
                if p == Value::HOLE { crate::builtins::function::materialize_prototype(self, f) } else { p }
            }
            _ => self.get(f, pk, f)?,
        };
        let proto = if self.heap_is_object(proto) { proto } else { self.intr.object_proto };
        let n = self.this_inline(f);
        let shape = self.root_shape(ObjKind::Plain, proto, n);
        let fs = self.shape_of(f);
        if let Some((crate::object::Loc::Field(off), attrs)) = self.find_own(f, pk) {
            let off = off.wrapping_sub(f.off());
            if attrs & shape::ACCESSOR == 0 && !shape::is_dict(&self.heap, fs) && off < shape::instance_size(&self.heap, fs) as u32 {
                let cell = self.fixed(f, 0);
                self.code_mut(cell).this_shape = bytecode::ThisShape { func_shape: fs.0, off, proto: self.heap.rv(f.off() + off), shape };
            }
        }
        Ok(self.new_object(shape))
    }

    /// new.target.prototype から作るオブジェクト（OrdinaryCreateFromConstructor）
    pub fn ordinary_create_from(&mut self, new_target: Value, fallback: fn(&Vm) -> Value) -> R<Value> {
        let proto = self.proto_from_ctor(new_target, fallback)?;
        let n = self.this_inline(new_target);
        Ok(self.new_plain_with(proto, n))
    }

    /// new.target が f のとき、作るオブジェクトの中に取るプロパティの場所の数
    fn this_inline(&self, f: Value) -> u32 {
        if self.obj_kind(f) == ObjKind::Function {
            let code = self.fixed(f, 0);
            if !self.is_lazy(code) {
                return shape::inline_for(self.code(code).this_props as u32);
            }
        }
        shape::INLINE_MIN
    }

    pub fn proto_from_ctor(&mut self, new_target: Value, fallback: fn(&Vm) -> Value) -> R<Value> {
        if !self.heap_is_object(new_target) {
            return Ok(fallback(self));
        }
        let key = self.atoms.prototype;
        let p = self.get(new_target, key, new_target)?;
        if self.heap_is_object(p) {
            return Ok(p);
        }
        let realm = self.function_realm(new_target)?;
        Ok(self.with_realm(realm, |vm| fallback(vm)))
    }

    /// クラスのインスタンスフィールドを初期化する
    pub fn init_fields(&mut self, ctor: Value, this: Value) -> R<()> {
        if self.obj_kind(ctor) != ObjKind::Function {
            return Ok(());
        }
        let fields = self.fixed(ctor, 3);
        if fields.0 == 0 || !self.heap_is_object(fields) {
            return Ok(());
        }
        self.run_field_list(fields, this)
    }

    /// key, 初期化関数, 種類 の並びを this に定義する。key が undefined なら、関数を this で呼ぶだけ
    pub(crate) fn run_field_list(&mut self, fields: Value, this: Value) -> R<()> {
        let len = self.array_length(fields);
        // 先に私的なメソッドとアクセサを付ける（brand）。getter と setter は 1 つの対になっている
        let mut i = 0;
        while i + 2 < len {
            let kind = self.get(fields, Value::smi(i as i32 + 2), fields)?.as_smi();
            if kind != 0 {
                let key = self.get(fields, Value::smi(i as i32), fields)?;
                let v = self.get(fields, Value::smi(i as i32 + 1), fields)?;
                let attrs = if kind == 2 { shape::ACCESSOR } else { 0 };
                self.private_add(this, key, v, attrs)?;
            }
            i += 3;
        }
        let mut i = 0;
        while i + 2 < len {
            let kind = self.get(fields, Value::smi(i as i32 + 2), fields)?.as_smi();
            if kind == 0 {
                let key = self.get(fields, Value::smi(i as i32), fields)?;
                let init = self.get(fields, Value::smi(i as i32 + 1), fields)?;
                if key == Value::UNDEFINED {
                    self.call(init, this, &[])?;
                    i += 3;
                    continue;
                }
                let v = if init == Value::UNDEFINED { Value::UNDEFINED } else { self.call(init, this, &[])? };
                if self.is_private_symbol(key) {
                    self.private_add(this, key, v, shape::WRITABLE)?;
                } else {
                    self.create_data_property_or_throw(this, key, v)?;
                }
            }
            i += 3;
        }
        Ok(())
    }

    /// PrivateFieldAdd / PrivateMethodOrAccessorAdd
    fn private_add(&mut self, obj: Value, key: Value, v: Value, attrs: u32) -> R<()> {
        if !self.heap_is_object(obj) {
            return Err(self.type_error("Cannot write private member to a non-object"));
        }
        if self.find_own(obj, key).is_some() {
            return Err(self.type_error("Cannot initialize private member twice on the same object"));
        }
        if !self.add_property_raw(obj, key, v, attrs)? {
            return Err(self.type_error("Cannot define private member on a non-extensible object"));
        }
        Ok(())
    }

    pub fn create_data_property_or_throw(&mut self, o: Value, key: Value, v: Value) -> R<()> {
        let ok = self.define_own(o, key, crate::object::Desc::data(v, shape::DEFAULT))?;
        if !ok {
            let k = crate::builtins::object::key_text(self, key);
            return Err(self.type_error(&alloc::format!("Cannot define property {}", k)));
        }
        Ok(())
    }

    pub fn ensure_compiled(&mut self, code: Value) -> R<()> {
        if !self.is_lazy(code) {
            self.code_mut(code).age = 0;
            return Ok(());
        }
        let gc = core::mem::replace(&mut self.gc_enabled, false);
        let saved = self.realm;
        if self.multi_realm {
            let r = self.code_realm(code);
            self.switch_realm(r);
        }
        let r = crate::compiler::compile_lazy(self, code);
        self.switch_realm(saved);
        self.gc_enabled = gc;
        match r {
            Ok(()) => Ok(()),
            Err(e) => Err(self.syntax_error(&e)),
        }
    }

    /// フレームを積む
    #[inline]
    pub(crate) fn push_frame(
        &mut self,
        func: Value,
        code: Value,
        this: Value,
        args: &[Value],
        new_target: Value,
        construct: bool,
        boundary: bool,
    ) -> R<()> {
        if self.aborting {
            return Err(Value::HOLE);
        }
        if self.frames.len() >= MAX_FRAMES || boundary && self.stack_used() > MAX_NATIVE_STACK {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        if self.spend(1) {
            return Err(Value::HOLE);
        }
        let c = self.code_mut(code);
        c.age = 0;
        // 2 度目の呼び出しで IC の表を作る
        if c.ics.is_empty() {
            c.calls = c.calls.saturating_add(1);
            if c.calls >= 2 {
                c.enable_ics();
            }
        }
        let (nregs, nparams, flags) = (c.nregs as usize, c.nparams as usize, c.flags);
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if c.jit.is_none() && self.jit.is_some() {
            self.warm(code, crate::jit::CALL_WEIGHT);
        }
        let base = self.stack.len();
        let argc = args.len();
        debug_assert!(nparams <= nregs);
        if base + nregs + argc > self.stack.capacity() {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        let given = argc.min(nparams);
        self.stack.extend_from_slice(&args[..given]);
        self.stack.resize(base + nregs, Value::UNDEFINED);
        if argc > nparams {
            self.stack.extend_from_slice(&args[nparams..]);
        }
        let caller_realm = self.realm as u16;
        if self.multi_realm {
            let r = self.code(code).realm as u32;
            self.switch_realm(r);
        }
        let this = if flags & (bytecode::STRICT | bytecode::ARROW) == 0 && !construct {
            if this.is_nullish() { self.intr.global_this } else { self.to_object(this)? }
        } else {
            this
        };
        let env = if func.0 != 0 { self.fixed(func, 1) } else { Value(0) };
        self.frames.push(Frame {
            code,
            func,
            pc: 0,
            base: base as u32,
            argc: argc as u32,
            this,
            new_target,
            env,
            ctx_depth: 0,
            acc: Value::UNDEFINED,
            construct,
            boundary,
            genr: Value(0),
            resume_mode: 0,
            caller_realm,
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            ret: 0,
        });
        Ok(())
    }

    /// いちばん上のフレームを、機械語で動かせる所まで動かす
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[inline(never)]
    fn run_native(&mut self) -> R<()> {
        let f = *self.frames.last().unwrap();
        let code: *const Code = self.code(f.code);
        let code = unsafe { &*code };
        let mut cx = crate::jit::Ctx {
            vm: self,
            regs: unsafe { self.stack.as_mut_ptr().add(f.base as usize) },
            ics: code.ics.as_ptr(),
            acc: f.acc,
            pc: 0,
            this: f.this,
            env: f.env,
            func: f.func,
            ctx_depth: f.ctx_depth as u32,
            threw: 0,
            error: Value(0),
            #[cfg(target_arch = "x86_64")]
            ret: 0,
        };
        crate::jit::enter(&mut cx, code, f.pc as usize);
        let f = self.frames.last_mut().unwrap();
        f.pc = cx.pc;
        f.acc = cx.acc;
        f.env = cx.env;
        f.ctx_depth = cx.ctx_depth as u16;
        let (code, pc) = (f.code, f.pc);
        let code = self.code_mut(code);
        if let Some(jit) = &mut code.jit {
            jit.step(pc as usize, code.bytecode[pc as usize]);
        }
        if cx.threw != 0 { Err(cx.error) } else { Ok(()) }
    }

    /// 何度も動く関数を機械語にする
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[inline(never)]
    fn warm(&mut self, code: Value, n: u32) {
        let c = self.code_mut(code);
        c.hot = c.hot.saturating_add(n);
        if c.hot < crate::jit::HOT || c.hot - n >= crate::jit::HOT {
            return;
        }
        // 置く場所が空いていなければ、また何度も動いてから試す
        let len = if c.jit_len != 0 { c.jit_len as usize } else { c.bytecode.len() * crate::jit::GROWTH };
        if !self.jit.as_ref().unwrap().space.fits(len) {
            self.code_mut(code).hot = 0;
            return;
        }
        let c = self.code_mut(code);
        c.enable_ics();
        let c: *const Code = c;
        let n = crate::jit::compile(self, unsafe { &*c });
        let c = self.code_mut(code);
        match n {
            Ok(n) => c.jit = Some(alloc::boxed::Box::new(n)),
            Err(crate::jit::Refused::NoRoom(len)) => (c.hot, c.jit_len) = (0, len),
            // 何度試しても同じなので、hot を戻さない
            Err(crate::jit::Refused::Never) => {}
        }
        let index = self.code_index(code);
        self.set_info(index);
    }

    /// スクリプトの最上位を実行する
    pub fn run_script(&mut self, code: Value) -> R<Value> {
        self.note_stack();
        self.enter()?;
        let saved = self.realm;
        self.enter_code_realm(code);
        let global = self.intr.global_this;
        let r = match self.push_frame(Value(0), code, global, &[], Value::UNDEFINED, false, true) {
            Ok(()) => match self.run() {
                Ok(Exit::Return(v)) => Ok(v),
                Ok(Exit::Suspend(_)) => unreachable!(),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        self.switch_realm(saved);
        self.leave(r)
    }

    // ---- ジェネレータと async ----

    /// ジェネレータ関数・async 関数を呼んだ
    fn start_special(&mut self, f: Value, this: Value, args: &[Value]) -> R<Value> {
        let code = self.fixed(f, 0);
        let flags = self.code_flags(code);
        if flags & bytecode::GENERATOR != 0 {
            // 開始前の Suspend(2) まで走らせて止める
            self.push_frame(f, code, this, args, Value::UNDEFINED, false, true)?;
            let fallback = if flags & bytecode::ASYNC != 0 {
                self.intr.async_generator_proto
            } else {
                self.intr.generator_proto
            };
            // 本物の prototype は仮引数の評価のあとで読む
            let kind = if flags & bytecode::ASYNC != 0 { ObjKind::AsyncGenerator } else { ObjKind::Generator };
            let s = self.root_shape(kind, fallback, 0);
            let g = self.new_object(s);
            self.set_fixed(g, 0, Value::smi(GEN_SUSPENDED_START));
            self.set_fixed(g, 2, Value(0));
            if kind == ObjKind::AsyncGenerator {
                self.roots.push(g);
                let q = self.new_array(0);
                self.roots.pop();
                self.set_fixed(g, 2, q);
            }
            self.frames.last_mut().unwrap().genr = g;
            match self.run()? {
                Exit::Suspend(_) | Exit::Return(_) => {}
            }
            self.roots.push(g);
            let proto_key = self.atoms.prototype;
            let p = self.get(f, proto_key, f);
            self.roots.pop();
            let p = p?;
            if self.heap_is_object(p) {
                // まだ何も足していないので、形を入れ替えるだけでよい
                let s = self.root_shape(kind, p, 0);
                self.heap.wv(g.off(), s);
            }
            Ok(g)
        } else {
            // async 関数: Promise を作って最初の await まで走らせる
            let promise = crate::builtins::promise::new_promise(self);
            self.roots.push(promise);
            let s = self.root_shape(ObjKind::Generator, Value::NULL, 0);
            let g = self.new_object(s);
            self.roots.pop();
            self.set_fixed(g, 0, Value::smi(GEN_EXECUTING));
            self.set_fixed(g, 2, promise);
            self.roots.push(g);
            self.push_frame(f, code, this, args, Value::UNDEFINED, false, true)?;
            self.frames.last_mut().unwrap().genr = g;
            let r = self.run();
            self.async_step_done(g, r);
            self.roots.pop();
            Ok(promise)
        }
    }

    /// async 関数の 1 歩が終わった: 完了なら Promise を解決、例外なら拒否
    pub(crate) fn async_step_done(&mut self, g: Value, r: R<Exit>) {
        let promise = self.fixed(g, 2);
        match r {
            Ok(Exit::Suspend(_)) => {}
            Ok(Exit::Return(v)) => {
                self.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
                let _ = crate::builtins::promise::resolve_promise(self, promise, v);
            }
            Err(e) => {
                self.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
                crate::builtins::promise::reject_promise(self, promise, e);
            }
        }
    }

    /// await の後で async 関数・async ジェネレータを再開する
    pub fn async_resume(&mut self, g: Value, mode: u8, value: Value) {
        let r = self.resume(g, mode, value);
        if self.obj_kind(g) == ObjKind::AsyncGenerator {
            crate::builtins::iterator::async_gen_step_done(self, g, r);
        } else {
            self.async_step_done(g, r);
        }
    }

    /// 止まっているジェネレータを再開する
    pub fn resume(&mut self, g: Value, mode: u8, value: Value) -> R<Exit> {
        self.enter()?;
        let r = self.back_to_realm(|vm| vm.resume_in(g, mode, value));
        self.leave(r)
    }

    fn resume_in(&mut self, g: Value, mode: u8, value: Value) -> R<Exit> {
        self.note_stack();
        let saved = self.fixed(g, 1);
        let meta = |vm: &Vm, i: u32| vm.array_get(saved, i);
        let code = meta(self, 0);
        let func = meta(self, 1);
        let this = meta(self, 2);
        let new_target = meta(self, 3);
        let env = meta(self, 4);
        let pc = meta(self, 5).as_smi() as u32;
        let ctx_depth = meta(self, 6).as_smi() as u16;
        let argc = meta(self, 7).as_smi() as u32;
        let n = self.array_len(saved) - SAVED_META;
        if self.frames.len() >= MAX_FRAMES || self.stack_used() > MAX_NATIVE_STACK {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        let base = self.stack.len();
        if base + n as usize > self.stack.capacity() {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        for i in 0..n {
            let v = self.array_get(saved, SAVED_META + i);
            self.stack.push(v);
        }
        self.set_fixed(g, 0, Value::smi(GEN_EXECUTING));
        self.enter_code_realm(code);
        self.frames.push(Frame {
            code,
            func,
            pc,
            base: base as u32,
            argc,
            this,
            new_target,
            env,
            ctx_depth,
            acc: value,
            construct: false,
            boundary: true,
            genr: g,
            resume_mode: mode,
            caller_realm: self.realm as u16,
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            ret: 0,
        });
        // yield* の途中で再開したときは、throw・return を内側へ渡すので、ここでは投げない
        let at_star = {
            let c = self.code(code);
            pc >= 2 && c.bytecode[pc as usize - 2] == Op::Suspend as u8 && c.bytecode[pc as usize - 1] == 3
        };
        match mode {
            _ if at_star => {}
            RESUME_THROW => {
                if !self.unwind(value)? {
                    self.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
                    return Err(value);
                }
            }
            RESUME_RETURN => {
                self.frames.last_mut().unwrap().acc = value;
                self.returning = Some(value);
                let marker = self.intr.throw_type_error;
                if !self.unwind_marker(marker)? {
                    self.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
                    let v = self.marker_result.take().unwrap_or(value);
                    return Ok(Exit::Return(v));
                }
            }
            _ => {}
        }
        let r = self.run();
        if let Ok(Exit::Return(_)) | Err(_) = &r {
            self.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
        }
        r
    }

    /// 今のフレームをジェネレータに保存して降ろす
    fn save_frame(&mut self, g: Value, pc: u32, acc: Value) {
        let f = *self.frames.last().unwrap();
        let n = self.stack.len() - f.base as usize;
        let saved = self.alloc_array(SAVED_META as usize + n);
        let f = *self.frames.last().unwrap();
        let metas = [
            f.code,
            f.func,
            f.this,
            f.new_target,
            f.env,
            Value::smi(pc as i32),
            Value::smi(f.ctx_depth as i32),
            Value::smi(f.argc as i32),
        ];
        for (i, v) in metas.into_iter().enumerate() {
            self.array_set(saved, i as u32, v);
        }
        for i in 0..n {
            let v = self.stack[f.base as usize + i];
            self.array_set(saved, SAVED_META + i as u32, v);
        }
        self.set_fixed(g, 1, saved);
        self.set_fixed(g, 0, Value::smi(GEN_SUSPENDED_YIELD));
        let _ = acc;
        self.stack.truncate(f.base as usize);
        self.frames.pop();
    }

    // ---- 例外 ----

    /// 例外を投げる: 受け手があれば pc をそこへ（true）、Rust の呼び出し元まで戻ったら false
    fn unwind(&mut self, ex: Value) -> R<bool> {
        self.unwind_inner(ex, false)
    }

    fn unwind_marker(&mut self, ex: Value) -> R<bool> {
        self.unwind_inner(ex, true)
    }

    fn unwind_inner(&mut self, ex: Value, marker: bool) -> R<bool> {
        loop {
            let Some(f) = self.frames.last().copied() else { return Ok(false) };
            let code = self.code(f.code);
            let at = f.pc.saturating_sub(1);
            let h = code.handlers.iter().find(|h| h.start <= at && at < h.end && (h.finally || !marker) && !Self::is_abort(ex)).copied();
            if let Some(h) = h {
                let fr = self.frames.last_mut().unwrap();
                fr.pc = h.target;
                fr.acc = ex;
                let mut env = fr.env;
                let mut depth = fr.ctx_depth;
                while depth > h.ctx_reg {
                    env = self.array_get(env, 0);
                    depth -= 1;
                }
                let fr = self.frames.last_mut().unwrap();
                fr.env = env;
                fr.ctx_depth = depth;
                return Ok(true);
            }
            // このフレームでは受けない
            self.stack.truncate(f.base as usize);
            self.frames.pop();
            if marker && f.genr.0 != 0 {
                // ジェネレータの return: 完了として返す
                let v = self.returning.take().unwrap_or(Value::UNDEFINED);
                self.marker_result = Some(v);
                return Ok(false);
            }
            if f.boundary {
                return Ok(false);
            }
        }
    }

    // ---- 本体 ----

    /// 一番上のフレームから実行する。boundary のフレームが返ったら終わる
    pub fn run(&mut self) -> R<Exit> {
        loop {
            match self.run_inner() {
                Ok(exit) => return Ok(exit),
                Err(ex) => {
                    // 打ち切る途中で組み込み関数が別の例外に替えても、打ち切りのまま
                    self.aborting |= Self::is_abort(ex);
                    let ex = if self.aborting { Value::HOLE } else { ex };
                    if self.unwind(ex)? {
                        continue;
                    }
                    if let Some(v) = self.marker_result.take() {
                        return Ok(Exit::Return(v));
                    }
                    return Err(ex);
                }
            }
        }
    }

    #[inline(never)]
    fn run_inner(&mut self) -> R<Exit> {
        let mut f = *self.frames.last().unwrap();
        let mut code_ptr: *mut Code = self.code_mut(f.code);
        if self.multi_realm {
            self.switch_realm(unsafe { &*code_ptr }.realm as u32);
        }
        let mut bc: *const u8 = unsafe { (*code_ptr).steps() };
        let mut pc = f.pc as usize;
        let mut acc = f.acc;
        let mut base = f.base as usize;

        // スタックは作り直さない（容量を超えないように push_frame が確かめる）ので、指したままでよい
        let stack_ptr: *mut Value = self.stack.as_mut_ptr();
        // このフレームのレジスタの先頭
        let mut regs = unsafe { stack_ptr.add(base) };
        macro_rules! reg {
            ($r:expr) => {
                unsafe { &mut *regs.add($r as usize) }
            };
        }
        macro_rules! save {
            () => {{
                let fr = self.frames.last_mut().unwrap();
                fr.pc = pc as u32;
                fr.acc = acc;
                fr.env = f.env;
                fr.ctx_depth = f.ctx_depth;
                fr.this = f.this;
            }};
        }
        macro_rules! reload {
            () => {{
                f = *self.frames.last().unwrap();
                code_ptr = self.code_mut(f.code);
                if self.multi_realm {
                    self.switch_realm(unsafe { &*code_ptr }.realm as u32);
                }
                bc = unsafe { (*code_ptr).steps() };
                pc = f.pc as usize;
                #[allow(unused_assignments)]
                {
                    acc = f.acc;
                }
                base = f.base as usize;
                regs = unsafe { stack_ptr.add(base) };
            }};
        }
        macro_rules! throw {
            ($e:expr) => {{
                let e = $e;
                save!();
                return Err(e);
            }};
        }
        macro_rules! tri {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => throw!(e),
                }
            };
        }
        macro_rules! code {
            () => {
                unsafe { &mut *code_ptr }
            };
        }

        // 比較の直後の条件分岐は、ここで済ませる
        macro_rules! compared {
            ($b:expr) => {{
                let b: bool = $b;
                let next = unsafe { *bc.add(pc) };
                if next == Op::JumpIfFalse as u8 {
                    pc = if b { pc + 5 } else { rd32(bc, pc + 1) as usize };
                } else if next == Op::JumpIfTrue as u8 {
                    pc = if b { rd32(bc, pc + 1) as usize } else { pc + 5 };
                }
                acc = Value::bool(b);
            }};
        }
        // Smi どうしで結果も Smi になる演算。当てはまらなければ共通の遅い道へ
        macro_rules! arith {
            ($op:expr, $fast:expr, $float:expr) => {{
                let (r, fresh) = (rd16(bc, pc), unsafe { *bc.add(pc + 2) } as u32);
                pc += 3;
                let a = *reg!(r);
                if a.is_smi() && acc.is_smi() {
                    let fast: fn(i32, i32) -> Option<Value> = $fast;
                    if let Some(v) = fast(a.as_smi(), acc.as_smi()) {
                        acc = v;
                        continue;
                    }
                }
                let float: Option<fn(f64, f64) -> f64> = $float;
                if let Some(float) = float {
                    if self.is_number(a) && self.is_number(acc) {
                        let r = float(self.num(a), self.num(acc));
                        acc = self.number_in(r, fresh, a, acc);
                        continue;
                    }
                }
                save!();
                let x = tri!(self.to_numeric(a));
                let y = tri!(self.to_numeric(acc));
                acc = tri!(self.arith($op, x, y));
            }};
        }

        // acc を作る命令のほとんどは、直後が Star で、その次は Ldar が多い。命令の切り替えに戻らず、ここで続けて済ませる
        macro_rules! star {
            () => {
                while unsafe { *bc.add(pc) } == Op::Star as u8 {
                    *reg!(rd16(bc, pc + 1)) = acc;
                    pc += 3;
                    if unsafe { *bc.add(pc) } != Op::Ldar as u8 {
                        break;
                    }
                    acc = *reg!(rd16(bc, pc + 1));
                    pc += 3;
                }
            };
        }

        loop {
            let op = Op::from(unsafe { *bc.add(pc) });
            let start = pc;
            pc += 1;
            match op {
                Op::LdaUndefined => {
                    acc = Value::UNDEFINED;
                    star!();
                }
                Op::LdaNull => {
                    acc = Value::NULL;
                    star!();
                }
                Op::LdaTrue => {
                    acc = Value::TRUE;
                    star!();
                }
                Op::LdaFalse => {
                    acc = Value::FALSE;
                    star!();
                }
                Op::LdaHole => acc = Value::HOLE,
                Op::LdaZero => {
                    acc = Value::smi(0);
                    star!();
                }
                Op::LdaSmi => {
                    let i = rd32(bc, pc) as i32;
                    pc += 4;
                    acc = Value::try_smi(i as i64).unwrap_or_else(|| self.number(i as f64));
                    star!();
                }
                Op::LdaConst => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    acc = code!().consts[k as usize];
                    star!();
                }
                Op::Ldar => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    acc = *reg!(r);
                    star!();
                }
                Op::Star => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    *reg!(r) = acc;
                    if unsafe { *bc.add(pc) } == Op::Ldar as u8 {
                        acc = *reg!(rd16(bc, pc + 1));
                        pc += 3;
                        star!();
                    }
                }
                Op::Mov => {
                    let (a, b) = (rd16(bc, pc), rd16(bc, pc + 2));
                    pc += 4;
                    *reg!(b) = *reg!(a);
                }
                Op::LdaThis => {
                    acc = f.this;
                    if acc == Value::HOLE {
                        throw!(self.reference_error(
                            "Must call super constructor in derived class before accessing 'this' or returning from derived constructor"
                        ));
                    }
                }
                Op::LdaNewTarget => acc = f.new_target,
                Op::LdaFunction => acc = f.func,
                Op::LdaGlobal | Op::LdaGlobalTypeof => {
                    let k = rd32(bc, pc);
                    let ic = rd32(bc, pc + 4);
                    pc += 8;
                    let name = code!().consts[k as usize];
                    save!();
                    match self.global_get(name, ic, code_ptr) {
                        Ok(Some(v)) => acc = v,
                        Ok(None) => {
                            if op == Op::LdaGlobalTypeof {
                                acc = Value::UNDEFINED;
                            } else {
                                throw!(self.not_defined(name));
                            }
                        }
                        Err(e) => throw!(e),
                    }
                }
                Op::StaGlobal => {
                    let k = rd32(bc, pc);
                    let ic = rd32(bc, pc + 4);
                    pc += 8;
                    let name = code!().consts[k as usize];
                    let strict = code!().flags & bytecode::STRICT != 0;
                    save!();
                    tri!(self.global_set(name, acc, strict, ic, code_ptr));
                }
                Op::DeclareGlobalLex => {
                    let k = rd32(bc, pc);
                    let mode = unsafe { *bc.add(pc + 4) };
                    pc += 5;
                    let name = code!().consts[k as usize];
                    save!();
                    tri!(self.declare_global_lex(name, mode, acc));
                }
                Op::GlobalHas => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    let name = code!().consts[k as usize];
                    save!();
                    let g = self.global;
                    let has = self.global_lex.contains_key(&name.0) || tri!(self.has_property(g, name));
                    acc = Value::bool(has);
                }
                Op::GlobalDeclCheck => {
                    let k = rd32(bc, pc);
                    let mode = unsafe { *bc.add(pc + 4) };
                    pc += 5;
                    let name = code!().consts[k as usize];
                    save!();
                    tri!(self.global_decl_check(name, mode));
                }
                Op::DeclareGlobalVar => {
                    let k = rd32(bc, pc);
                    let mode = unsafe { *bc.add(pc + 4) };
                    pc += 5;
                    let name = code!().consts[k as usize];
                    save!();
                    tri!(self.declare_global_var(name, mode & 1 != 0, mode & 2 != 0, acc));
                }
                Op::LdaCtx | Op::LdaCtxChecked => {
                    let depth = rd16(bc, pc);
                    let slot = rd16(bc, pc + 2);
                    pc += 4;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    acc = self.array_get(c, slot as u32 + 1);
                    if op == Op::LdaCtxChecked {
                        let k = rd32(bc, pc);
                        pc += 4;
                        if acc == Value::HOLE {
                            let n = code!().consts[k as usize];
                            let n = self.to_rust(n);
                            if n == "this" {
                                throw!(self.reference_error(
                                    "Must call super constructor in derived class before accessing 'this' or returning from derived constructor"
                                ));
                            }
                            throw!(self.reference_error(&alloc::format!(
                                "Cannot access '{}' before initialization",
                                n
                            )));
                        }
                    }
                    star!();
                }
                Op::StaCtx | Op::StaCtxChecked => {
                    let depth = rd16(bc, pc);
                    let slot = rd16(bc, pc + 2);
                    pc += 4;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    if op == Op::StaCtxChecked {
                        let k = rd32(bc, pc);
                        pc += 4;
                        if self.array_get(c, slot as u32 + 1) == Value::HOLE {
                            let n = code!().consts[k as usize];
                            let n = self.to_rust(n);
                            throw!(self.reference_error(&alloc::format!(
                                "Cannot access '{}' before initialization",
                                n
                            )));
                        }
                    }
                    self.array_set(c, slot as u32 + 1, acc);
                }
                Op::PushCtx => {
                    let n = rd16(bc, pc);
                    pc += 2;
                    let c = self.alloc(8 + 4 * (n as usize + 1), header(Kind::Context, 0));
                    self.heap.w32(c.off() + 4, n as u32 + 1);
                    self.array_set(c, 0, f.env);
                    for i in 1..=n as u32 {
                        self.array_set(c, i, Value::UNDEFINED);
                    }
                    f.env = c;
                    f.ctx_depth += 1;
                }
                Op::PopCtx => {
                    f.env = self.array_get(f.env, 0);
                    f.ctx_depth -= 1;
                }
                Op::CloneCtx => {
                    let old = f.env;
                    let n = self.array_len(old);
                    let c = self.alloc(8 + 4 * n as usize, header(Kind::Context, 0));
                    self.heap.w32(c.off() + 4, n);
                    for i in 0..n {
                        let v = self.array_get(old, i);
                        self.array_set(c, i, v);
                    }
                    f.env = c;
                }
                Op::ThrowIfHole => {
                    let r = rd16(bc, pc);
                    let k = rd32(bc, pc + 2);
                    pc += 6;
                    if *reg!(r) == Value::HOLE {
                        let n = code!().consts[k as usize];
                        let n = self.to_rust(n);
                        throw!(self.reference_error(&alloc::format!("Cannot access '{}' before initialization", n)));
                    }
                }
                Op::GetNamed | Op::GetNamedAcc => {
                    let obj = if op == Op::GetNamed {
                        let r = rd16(bc, pc);
                        pc += 2;
                        *reg!(r)
                    } else {
                        acc
                    };
                    let k = rd32(bc, pc);
                    let ic = rd32(bc, pc + 4);
                    pc += 8;
                    if let Some(v) = self.ic_get(obj, ic, code_ptr) {
                        acc = v;
                    } else {
                        let key = code!().consts[k as usize];
                        save!();
                        acc = tri!(self.get_named_slow(obj, key, ic, code_ptr));
                    }
                    star!();
                }
                Op::SetNamed | Op::DefineNamed => {
                    let r = rd16(bc, pc);
                    let k = rd32(bc, pc + 2);
                    let ic = rd32(bc, pc + 6);
                    pc += 10;
                    let obj = *reg!(r);
                    if !self.ic_set(obj, ic, acc, code_ptr) {
                        let key = code!().consts[k as usize];
                        save!();
                        if op == Op::DefineNamed {
                            tri!(self.define_named_slow(obj, key, acc, ic, code_ptr));
                        } else {
                            let strict = code!().flags & bytecode::STRICT != 0;
                            tri!(self.set_named_slow(obj, key, acc, ic, code_ptr, strict));
                        }
                    }
                }
                Op::GetKeyed => {
                    let r = rd16(bc, pc);
                    pc += 6;
                    let obj = *reg!(r);
                    if let Some(v) = self.fast_get_index(obj, acc) {
                        acc = v;
                    } else {
                        save!();
                        if obj.is_nullish() && self.heap_is_object(acc) {
                            throw!(self.type_error("Cannot read properties of null or undefined"));
                        }
                        let key = tri!(self.to_key(acc));
                        acc = tri!(self.get_by_key(obj, key));
                    }
                    star!();
                }
                Op::SetKeyed => {
                    let r = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    pc += 8;
                    let obj = *reg!(r);
                    let key = *reg!(kr);
                    if !self.fast_set_index(obj, key, acc) {
                        save!();
                        let strict = code!().flags & bytecode::STRICT != 0;
                        if obj.is_nullish() && self.heap_is_object(key) {
                            throw!(self.type_error("Cannot set properties of null or undefined"));
                        }
                        let key = tri!(self.to_key(key));
                        tri!(self.set_by_key(obj, key, acc, strict));
                    }
                }
                Op::DefineField => {
                    let r = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    pc += 4;
                    let (obj, key) = (*reg!(r), *reg!(kr));
                    save!();
                    let key = tri!(self.to_key(key));
                    tri!(self.create_data_property_or_throw(obj, key, acc));
                }
                Op::DefineGetter | Op::DefineSetter | Op::DefineMethod => {
                    let r = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    let flag = unsafe { *bc.add(pc + 4) };
                    let enumerable = flag & 1 != 0;
                    pc += 5;
                    let (obj, key) = (*reg!(r), *reg!(kr));
                    save!();
                    // フラグのビット 1: home object を変えない（私的なメソッドは入れ物に定義する）
                    if flag & 2 == 0 && self.obj_kind(acc) == ObjKind::Function {
                        self.set_fixed(acc, 2, obj);
                    }
                    let key = tri!(self.to_key(key));
                    let mut desc = crate::object::Desc {
                        enumerable: Some(enumerable),
                        configurable: Some(true),
                        ..Default::default()
                    };
                    match op {
                        Op::DefineGetter => desc.get = Some(acc),
                        Op::DefineSetter => desc.set = Some(acc),
                        _ => {
                            desc.value = Some(acc);
                            desc.writable = Some(true);
                        }
                    }
                    if self.is_private_symbol(key) {
                        desc.enumerable = Some(false);
                        if op == Op::DefineMethod {
                            desc.writable = Some(false);
                        }
                    }
                    if !tri!(self.define_own(obj, key, desc)) {
                        let k = crate::builtins::object::key_text(self, key);
                        throw!(self.type_error(&alloc::format!("Cannot redefine property: {}", k)));
                    }
                }
                Op::Delete => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    let strict = code!().flags & bytecode::STRICT != 0;
                    let obj = if r == 0xffff { self.global } else { *reg!(r) };
                    let key = tri!(self.to_key(acc));
                    let o = tri!(self.to_object(obj));
                    let ok = tri!(self.delete(o, key));
                    if !ok && strict {
                        let k = crate::builtins::object::key_text(self, key);
                        throw!(self.type_error(&alloc::format!("Cannot delete property '{}'", k)));
                    }
                    acc = Value::bool(ok);
                }
                Op::CopyData => {
                    let r = rd16(bc, pc);
                    let ex = rd16(bc, pc + 2);
                    pc += 4;
                    let target = *reg!(r);
                    let excluded = if ex == 0xffff { Value(0) } else { *reg!(ex) };
                    save!();
                    tri!(self.copy_data_properties(target, acc, excluded));
                }
                Op::GetSuper => {
                    let kr = rd16(bc, pc);
                    pc += 2;
                    let (key, p) = (*reg!(kr), *reg!(kr + 1));
                    save!();
                    let this = tri!(self.frame_this(&f));
                    let key = tri!(self.to_key(key));
                    *reg!(kr) = key;
                    if p.is_nullish() {
                        throw!(self.type_error("super property on null prototype"));
                    }
                    acc = tri!(self.get(p, key, this));
                }
                Op::SetSuper => {
                    let kr = rd16(bc, pc);
                    let vr = rd16(bc, pc + 2);
                    pc += 4;
                    let (key, p, v) = (*reg!(kr), *reg!(kr + 1), *reg!(vr));
                    save!();
                    let this = tri!(self.frame_this(&f));
                    let key = tri!(self.to_key(key));
                    *reg!(kr) = key;
                    if p.is_nullish() {
                        throw!(self.type_error("super property on null prototype"));
                    }
                    let ok = tri!(self.set(p, key, v, this));
                    if !ok && code!().flags & bytecode::STRICT != 0 {
                        throw!(self.type_error("Cannot assign to read only property"));
                    }
                    acc = v;
                }
                Op::GetPrivate => {
                    let r = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    pc += 4;
                    let (obj, key) = (*reg!(r), *reg!(kr));
                    save!();
                    acc = tri!(self.private_get(obj, key));
                }
                Op::SetPrivate | Op::DefinePrivate => {
                    let r = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    pc += 4;
                    let (obj, key) = (*reg!(r), *reg!(kr));
                    save!();
                    tri!(self.private_set(obj, key, acc, op == Op::DefinePrivate));
                }
                Op::HasPrivate => {
                    let kr = rd16(bc, pc);
                    pc += 2;
                    let key = *reg!(kr);
                    save!();
                    if !self.heap_is_object(acc) {
                        throw!(self.type_error("Cannot use 'in' operator to search for a private field in a non-object"));
                    }
                    acc = Value::bool(self.private_has(acc, key));
                }
                Op::NewPrivateName => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    let name = code!().consts[k as usize];
                    acc = self.new_private_symbol(name);
                }
                Op::CreateObject => {
                    let n = rd16(bc, pc);
                    pc += 2;
                    acc = if n as u32 <= shape::INLINE_MIN {
                        self.new_plain()
                    } else {
                        self.new_plain_with(self.intr.object_proto, shape::inline_for(n as u32))
                    };
                }
                Op::CreateArray => {
                    let n = rd16(bc, pc);
                    pc += 2;
                    acc = self.new_array(n as u32);
                    self.set_fixed(acc, 0, Value::smi(0));
                }
                Op::ArrayPush | Op::ArrayPushHole => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    let v = if op == Op::ArrayPush { acc } else { Value::HOLE };
                    self.array_push(a, v);
                }
                Op::ArraySpread => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    save!();
                    tri!(self.spread_into(a, acc));
                }
                Op::CreateRegExp => {
                    let p = rd32(bc, pc);
                    let fl = rd32(bc, pc + 4);
                    pc += 8;
                    let (p, fl) = (code!().consts[p as usize], code!().consts[fl as usize]);
                    save!();
                    acc = tri!(crate::builtins::regexp::create(self, p, fl));
                }
                Op::CreateClosure => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    let c = code!().consts[k as usize];
                    let home = if self.code_flags(c) & bytecode::ARROW != 0 && f.func.0 != 0 {
                        self.fixed(f.func, 2)
                    } else {
                        Value::UNDEFINED
                    };
                    acc = self.new_closure(c, f.env, home);
                }
                Op::CreateClass => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let sup = *reg!(r);
                    save!();
                    let proto = tri!(self.create_class(acc, sup));
                    *reg!(r + 1) = proto;
                }
                Op::Deco => {
                    let b = unsafe { *bc.add(pc) };
                    let r = rd16(bc, pc + 1);
                    pc += 3;
                    let args = *reg!(r);
                    save!();
                    acc = tri!(self.deco_call(b, args));
                }
                Op::SetClassFields => {
                    let r = rd16(bc, pc);
                    let a = rd16(bc, pc + 2);
                    pc += 4;
                    let (c, arr) = (*reg!(r), *reg!(a));
                    self.set_fixed(c, 3, arr);
                }
                Op::PushPrivateMember => {
                    let hr = rd16(bc, pc);
                    let kr = rd16(bc, pc + 2);
                    let ar = rd16(bc, pc + 4);
                    pc += 6;
                    let (holder, key, arr) = (*reg!(hr), *reg!(kr), *reg!(ar));
                    if let Some((loc, attrs)) = self.find_own(holder, key) {
                        let v = self.read_loc(holder, key, loc);
                        self.array_push(arr, key);
                        self.array_push(arr, v);
                        self.array_push(arr, Value::smi(if attrs & shape::ACCESSOR != 0 { 2 } else { 1 }));
                    }
                }
                Op::SetHome => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let home = *reg!(r);
                    if self.obj_kind(acc) == ObjKind::Function {
                        self.set_fixed(acc, 2, home);
                    }
                }
                Op::SetProtoLit => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let o = *reg!(r);
                    if self.heap_is_object(acc) || acc == Value::NULL {
                        save!();
                        tri!(self.set_prototype_of_new(o, acc));
                    }
                }
                Op::TemplateObject => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    acc = code!().consts[k as usize];
                }
                Op::Add => {
                    let (r, fresh) = (rd16(bc, pc), unsafe { *bc.add(pc + 2) } as u32);
                    pc += 3;
                    let a = *reg!(r);
                    if a.is_smi() && acc.is_smi() {
                        let s = a.as_smi() as i64 + acc.as_smi() as i64;
                        acc = match Value::try_smi(s) {
                            Some(v) => v,
                            None => self.number(s as f64),
                        };
                    } else if self.is_number(a) && self.is_number(acc) {
                        let r = self.num(a) + self.num(acc);
                        acc = self.number_in(r, fresh, a, acc);
                    } else {
                        save!();
                        acc = tri!(self.add(a, acc));
                    }
                }
                Op::Sub => arith!(Op::Sub, |x, y| Value::try_smi(x as i64 - y as i64), Some(|x, y| x - y)),
                Op::Mul => arith!(
                    Op::Mul,
                    |x, y| {
                        let m = x as i64 * y as i64;
                        if m == 0 && (x < 0 || y < 0) { None } else { Value::try_smi(m) }
                    },
                    Some(|x, y| x * y)
                ),
                Op::Div => arith!(Op::Div, |_, _| None, Some(|x, y| x / y)),
                Op::Mod => arith!(Op::Mod, |x, y| if y > 0 && x >= 0 { Some(Value::smi(x % y)) } else { None }, Some(num_rem)),
                Op::Exp => arith!(Op::Exp, |_, _| None, None),
                Op::BitAnd => arith!(Op::BitAnd, |x, y| Some(Value::smi(x & y)), None),
                Op::BitOr => arith!(Op::BitOr, |x, y| Some(Value::smi(x | y)), None),
                Op::BitXor => arith!(Op::BitXor, |x, y| Some(Value::smi(x ^ y)), None),
                Op::Shl => arith!(Op::Shl, |x, y| Value::try_smi(x.wrapping_shl(y as u32 & 31) as i64), None),
                Op::Shr => arith!(Op::Shr, |x, y| Some(Value::smi(x >> (y as u32 & 31))), None),
                Op::UShr => arith!(Op::UShr, |x, y| Value::try_smi(((x as u32) >> (y as u32 & 31)) as i64), None),
                Op::AddSmi => {
                    let i = rd32(bc, pc) as i32;
                    pc += 4;
                    let b = Value::smi(i);
                    save!();
                    acc = tri!(self.add(acc, b));
                }
                Op::Inc | Op::Dec => {
                    if acc.is_smi() {
                        let n = acc.as_smi() as i64 + if op == Op::Inc { 1 } else { -1 };
                        acc = Value::try_smi(n).unwrap_or_else(|| self.number(n as f64));
                    } else {
                        save!();
                        let x = tri!(self.to_numeric(acc));
                        if self.kind_of(x) == Kind::BigInt {
                            let one = crate::builtins::bigint::from_i64(self, 1);
                            acc = tri!(crate::builtins::bigint::arith(self, if op == Op::Inc { Op::Add } else { Op::Sub }, x, one));
                        } else {
                            let n = self.num(x) + if op == Op::Inc { 1.0 } else { -1.0 };
                            acc = self.number(n);
                        }
                    }
                }
                Op::Negate => {
                    if acc.is_smi() && acc.as_smi() != 0 {
                        let n = -(acc.as_smi() as i64);
                        acc = Value::try_smi(n).unwrap_or_else(|| self.number(n as f64));
                    } else {
                        save!();
                        let x = tri!(self.to_numeric(acc));
                        if self.kind_of(x) == Kind::BigInt {
                            acc = crate::builtins::bigint::negate(self, x);
                        } else {
                            let n = -self.num(x);
                            acc = self.number(n);
                        }
                    }
                }
                // 符号つき31ビットの補数も必ず Smi に収まる。
                Op::BitNot if acc.is_smi() => acc = Value::smi(!acc.as_smi()),
                Op::BitNot => {
                    save!();
                    let x = tri!(self.to_numeric(acc));
                    if self.kind_of(x) == Kind::BigInt {
                        acc = crate::builtins::bigint::bit_not(self, x);
                    } else {
                        let n = !crate::convert::f64_to_int32(self.num(x));
                        acc = Value::try_smi(n as i64).unwrap_or_else(|| self.number(n as f64));
                    }
                }
                Op::Not => acc = Value::bool(!self.to_boolean(acc)),
                Op::Typeof => acc = self.typeof_(acc),
                Op::ToNumeric => {
                    if !acc.is_smi() {
                        save!();
                        acc = tri!(self.to_numeric(acc));
                    }
                }
                Op::ToStringOp => {
                    if !self.is_string(acc) {
                        save!();
                        acc = tri!(self.to_string(acc));
                    }
                }
                Op::ToKey => {
                    if !acc.is_smi() || acc.as_smi() < 0 {
                        save!();
                        acc = tri!(self.to_key(acc));
                    }
                }
                Op::ToKeyOf => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let base = *reg!(r);
                    if base.is_nullish() {
                        save!();
                        throw!(self.type_error("Cannot read properties of null or undefined"));
                    }
                    if !acc.is_smi() || acc.as_smi() < 0 {
                        save!();
                        acc = tri!(self.to_key(acc));
                    }
                }
                Op::ToObject => {
                    save!();
                    acc = tri!(self.to_object(acc));
                }
                Op::Eq | Op::NotEq => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    let e = if a.is_smi() && acc.is_smi() {
                        a == acc
                    } else {
                        save!();
                        tri!(self.loose_eq(a, acc))
                    };
                    compared!(e == (op == Op::Eq));
                }
                Op::StrictEq | Op::StrictNotEq => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    let e = if a.is_smi() && acc.is_smi() { a == acc } else { self.strict_eq(a, acc) };
                    compared!(e == (op == Op::StrictEq));
                }
                Op::Lt => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    if a.is_smi() && acc.is_smi() {
                        compared!(a.as_smi() < acc.as_smi());
                    } else if self.is_number(a) && self.is_number(acc) {
                        // 数どうしなら変換も副作用もない。NaN のときは false
                        compared!(self.num(a) < self.num(acc));
                    } else {
                        save!();
                        acc = Value::bool(tri!(self.less_than(a, acc, true)).unwrap_or(false));
                    }
                }
                Op::Le => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    if a.is_smi() && acc.is_smi() {
                        compared!(a.as_smi() <= acc.as_smi());
                    } else if self.is_number(a) && self.is_number(acc) {
                        // 数どうしなら変換も副作用もない。NaN のときは false
                        compared!(self.num(a) <= self.num(acc));
                    } else {
                        save!();
                        acc = Value::bool(tri!(self.less_than(acc, a, false)).map(|b| !b).unwrap_or(false));
                    }
                }
                Op::Gt => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    if a.is_smi() && acc.is_smi() {
                        compared!(a.as_smi() > acc.as_smi());
                    } else if self.is_number(a) && self.is_number(acc) {
                        // 数どうしなら変換も副作用もない。NaN のときは false
                        compared!(self.num(a) > self.num(acc));
                    } else {
                        save!();
                        acc = Value::bool(tri!(self.less_than(acc, a, false)).unwrap_or(false));
                    }
                }
                Op::Ge => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let a = *reg!(r);
                    if a.is_smi() && acc.is_smi() {
                        compared!(a.as_smi() >= acc.as_smi());
                    } else if self.is_number(a) && self.is_number(acc) {
                        // 数どうしなら変換も副作用もない。NaN のときは false
                        compared!(self.num(a) >= self.num(acc));
                    } else {
                        save!();
                        acc = Value::bool(tri!(self.less_than(a, acc, true)).map(|b| !b).unwrap_or(false));
                    }
                }
                Op::InstanceOf => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    acc = Value::bool(tri!(self.instance_of(*reg!(r), acc)));
                }
                Op::In => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    if !self.heap_is_object(acc) {
                        throw!(self.type_error("Cannot use 'in' operator to search for a key in a non-object"));
                    }
                    let key = tri!(self.to_key(*reg!(r)));
                    acc = Value::bool(tri!(self.has_property(acc, key)));
                }
                Op::Jump => {
                    let to = rd32(bc, pc) as usize;
                    if to < pc && self.spend(1) {
                        throw!(Value::HOLE);
                    }
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    if to < pc && self.jit.is_some() && code!().jit.is_none() {
                        self.warm(f.code, 1);
                        bc = code!().steps();
                    }
                    pc = to;
                }
                Op::JumpIfTrue | Op::JumpIfFalse => {
                    let t = rd32(bc, pc);
                    pc += 4;
                    let b = if acc == Value::TRUE {
                        true
                    } else if acc == Value::FALSE {
                        false
                    } else {
                        self.to_boolean(acc)
                    };
                    if b == (op == Op::JumpIfTrue) {
                        pc = t as usize;
                    }
                }
                Op::JumpIfNullish | Op::JumpIfNotNullish => {
                    let t = rd32(bc, pc);
                    pc += 4;
                    if acc.is_nullish() == (op == Op::JumpIfNullish) {
                        pc = t as usize;
                    }
                }
                Op::JumpIfUndefined | Op::JumpIfNotUndefined => {
                    let t = rd32(bc, pc);
                    pc += 4;
                    if (acc == Value::UNDEFINED) == (op == Op::JumpIfUndefined) {
                        pc = t as usize;
                    }
                }
                Op::Return => {
                    let mut result = acc;
                    let fr = *self.frames.last().unwrap();
                    if fr.construct && !self.heap_is_object(result) {
                        let derived = code!().flags & bytecode::DERIVED != 0;
                        // 戻ってからの例外なので、constructor の中の try では捕まらない
                        let mut bad = None;
                        if derived && result != Value::UNDEFINED {
                            bad = Some(true);
                        } else {
                            result = f.this;
                            if result == Value::HOLE {
                                bad = Some(false);
                            }
                        }
                        if let Some(returned) = bad {
                            // 例外は呼び出し元の realm のもの
                            self.switch_realm(fr.caller_realm as u32);
                            let e = if returned {
                                self.type_error("Derived constructors may only return object or undefined")
                            } else {
                                self.reference_error(
                                    "Must call super constructor in derived class before accessing 'this' or returning from derived constructor",
                                )
                            };
                            // pc を本体の外に置いて、このフレームの try には捕まらないようにする
                            let end = code!().bytecode.len() as u32 + 1;
                            self.frames.last_mut().unwrap().pc = end;
                            return Err(e);
                        }
                    }
                    if fr.construct && result == f.this && f.new_target == f.func && code!().this_props == 0 {
                        let s = self.shape_of(result);
                        if self.obj_kind(result) == ObjKind::Plain && !shape::is_dict(&self.heap, s) {
                            let n = shape::count(&self.heap, s).clamp(1, shape::INLINE_MAX);
                            let c = unsafe { &mut *code_ptr };
                            c.this_props = n as u8;
                            c.this_shape = Default::default();
                        }
                    }
                    // 呼んだ側のスタックは残っている（Value に Drop はない）
                    self.stack.truncate(fr.base as usize);
                    self.frames.pop();
                    if fr.boundary {
                        return Ok(Exit::Return(result));
                    }
                    reload!();
                    acc = result;
                    star!();
                }
                Op::Throw => {
                    throw!(acc);
                }
                Op::ThrowError => {
                    let kind = unsafe { *bc.add(pc) };
                    let k = rd32(bc, pc + 1);
                    pc += 5;
                    let msg = code!().consts[k as usize];
                    let msg = self.to_rust(msg);
                    save!();
                    let e = match kind {
                        0 => self.type_error(&msg),
                        1 => self.reference_error(&msg),
                        2 => self.syntax_error(&msg),
                        _ => self.range_error(&msg),
                    };
                    throw!(e);
                }
                Op::EndFinally => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    if *reg!(r) == Value::smi(1) {
                        let v = *reg!(r + 1);
                        if v == self.intr.throw_type_error && self.returning.is_some() {
                            save!();
                            if self.unwind_marker(v)? {
                                reload!();
                                continue;
                            }
                            let v = self.marker_result.take().unwrap_or(Value::UNDEFINED);
                            return Ok(Exit::Return(v));
                        }
                        throw!(v);
                    }
                }
                Op::Call => {
                    let fr = rd16(bc, pc);
                    let tr = rd16(bc, pc + 2);
                    let first = rd16(bc, pc + 4) as usize;
                    let n = rd16(bc, pc + 6) as usize;
                    pc += 8;
                    let (mut callee, mut this, mut first, mut n) = (*reg!(fr), *reg!(tr), first, n);
                    // f.call(...) は、f をじかに呼ぶ
                    if callee == self.intr.call_fn && n > 0 && self.is_callable(this) {
                        (callee, this, first, n) = (this, *reg!(first), first + 1, n - 1);
                    }
                    save!();
                    // JS の関数ならフレームを積むだけ
                    if self.heap_is_object(callee) && self.obj_kind(callee) == ObjKind::Function {
                        let c = self.fixed(callee, 0);
                        tri!(self.ensure_compiled(c));
                        let flags = self.code(c).flags;
                        if flags & (bytecode::GENERATOR | bytecode::ASYNC | bytecode::CLASS_CTOR) == 0 {
                            // 引数はスタックにあり、スタックは作り直さないので、写さずに渡せる
                            let args = unsafe { core::slice::from_raw_parts(regs.add(first), n) };
                            tri!(self.push_frame(callee, c, this, args, Value::UNDEFINED, false, false));
                            reload!();
                            continue;
                        }
                    }
                    let mut buf = [Value::UNDEFINED; 8];
                    let r = if n <= 8 {
                        buf[..n].copy_from_slice(&self.stack[base + first..base + first + n]);
                        self.call_value(callee, this, &buf[..n], start, code_ptr)
                    } else {
                        let args: Vec<Value> = self.stack[base + first..base + first + n].to_vec();
                        self.call_value(callee, this, &args, start, code_ptr)
                    };
                    acc = tri!(r);
                    reload_after_call(&mut f, self);
                }
                Op::CallSpread => {
                    let fr = rd16(bc, pc);
                    let tr = rd16(bc, pc + 2);
                    let ar = rd16(bc, pc + 4);
                    pc += 6;
                    let (callee, this, arr) = (*reg!(fr), *reg!(tr), *reg!(ar));
                    save!();
                    let args = self.array_values(arr);
                    acc = tri!(self.call_value(callee, this, &args, start, code_ptr));
                }
                Op::CallEval => {
                    let fr = rd16(bc, pc);
                    let first = rd16(bc, pc + 2) as usize;
                    let n = rd16(bc, pc + 4) as usize;
                    let site = rd16(bc, pc + 6) as usize;
                    pc += 8;
                    let callee = *reg!(fr);
                    let args: Vec<Value> = self.stack[base + first..base + first + n].to_vec();
                    save!();
                    if self.is_eval_fn(callee) {
                        let site = code!().evals[site].clone();
                        let x = args.first().copied().unwrap_or(Value::UNDEFINED);
                        acc = tri!(self.perform_eval(x, &site, f.env, f.func));
                    } else {
                        acc = tri!(self.call_value(callee, Value::UNDEFINED, &args, start, code_ptr));
                    }
                }
                Op::CallEvalSpread => {
                    let fr = rd16(bc, pc);
                    let ar = rd16(bc, pc + 2);
                    let site = rd16(bc, pc + 4) as usize;
                    pc += 6;
                    let callee = *reg!(fr);
                    save!();
                    let args = self.array_values(*reg!(ar));
                    if self.is_eval_fn(callee) {
                        let site = code!().evals[site].clone();
                        let x = args.first().copied().unwrap_or(Value::UNDEFINED);
                        acc = tri!(self.perform_eval(x, &site, f.env, f.func));
                    } else {
                        acc = tri!(self.call_value(callee, Value::UNDEFINED, &args, start, code_ptr));
                    }
                }
                Op::New | Op::NewSpread => {
                    let fr = rd16(bc, pc);
                    let mut buf = [Value::UNDEFINED; 8];
                    let heap_args: Vec<Value>;
                    let (args, len): (&[Value], usize) = if op == Op::New {
                        let first = rd16(bc, pc + 2) as usize;
                        let n = rd16(bc, pc + 4) as usize;
                        if n <= 8 {
                            buf[..n].copy_from_slice(&self.stack[base + first..base + first + n]);
                            (&buf[..n], 6)
                        } else {
                            heap_args = self.stack[base + first..base + first + n].to_vec();
                            (&heap_args, 6)
                        }
                    } else {
                        let ar = rd16(bc, pc + 2);
                        heap_args = self.array_values(*reg!(ar));
                        (&heap_args, 4)
                    };
                    pc += len;
                    let callee = *reg!(fr);
                    save!();
                    if !self.is_constructor(callee) {
                        let name = self.callee_text(code_ptr, start);
                        throw!(self.type_error(&alloc::format!("{} is not a constructor", name)));
                    }
                    // JS の関数ならフレームを積むだけ
                    if self.obj_kind(callee) == ObjKind::Function {
                        let c = self.fixed(callee, 0);
                        tri!(self.ensure_compiled(c));
                        let caller = self.realm;
                        self.enter_code_realm(c);
                        let flags = self.code_flags(c);
                        let this = if flags & bytecode::DERIVED != 0 {
                            Value::HOLE
                        } else {
                            let o = tri!(self.create_this(callee));
                            if flags & bytecode::CLASS_CTOR != 0 {
                                tri!(self.init_fields(callee, o));
                            }
                            o
                        };
                        self.switch_realm(caller);
                        tri!(self.push_frame(callee, c, this, args, callee, true, false));
                        reload!();
                        continue;
                    }
                    acc = tri!(self.construct(callee, args, callee));
                }
                Op::SuperCall | Op::SuperCallSpread => {
                    let args = if op == Op::SuperCall {
                        let first = rd16(bc, pc) as usize;
                        let n = rd16(bc, pc + 2) as usize;
                        pc += 4;
                        self.stack[base + first..base + first + n].to_vec()
                    } else {
                        let ar = rd16(bc, pc);
                        pc += 2;
                        self.array_values(*reg!(ar))
                    };
                    save!();
                    let func = f.func;
                    let parent = tri!(self.get_prototype_of(func));
                    if !self.is_constructor(parent) {
                        throw!(self.type_error("Super constructor is not a constructor"));
                    }
                    let nt = f.new_target;
                    let this = tri!(self.construct(parent, &args, nt));
                    if f.this != Value::HOLE {
                        throw!(self.reference_error("Super constructor may only be called once"));
                    }
                    f.this = this;
                    self.frames.last_mut().unwrap().this = this;
                    tri!(self.init_fields(func, this));
                    acc = this;
                }
                Op::GetSuperBase => {
                    let home = self.fixed(f.func, 2);
                    save!();
                    acc = tri!(self.get_prototype_of(home));
                }
                Op::GetSuperCtor => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let func = *reg!(r);
                    save!();
                    acc = tri!(self.get_prototype_of(func));
                }
                Op::SuperConstruct | Op::SuperConstructSpread => {
                    let (args, cr, nr) = if op == Op::SuperConstruct {
                        let first = rd16(bc, pc) as usize;
                        let n = rd16(bc, pc + 2) as usize;
                        let (cr, nr) = (rd16(bc, pc + 4), rd16(bc, pc + 6));
                        pc += 8;
                        (self.stack[base + first..base + first + n].to_vec(), cr, nr)
                    } else {
                        let ar = rd16(bc, pc);
                        let (cr, nr) = (rd16(bc, pc + 2), rd16(bc, pc + 4));
                        pc += 6;
                        (self.array_values(*reg!(ar)), cr, nr)
                    };
                    save!();
                    let (parent, nt) = (*reg!(cr), *reg!(nr));
                    if !self.is_constructor(parent) {
                        throw!(self.type_error("Super constructor is not a constructor"));
                    }
                    acc = tri!(self.construct(parent, &args, nt));
                }
                Op::BindThis => {
                    if f.this != Value::HOLE {
                        save!();
                        throw!(self.reference_error("Super constructor may only be called once"));
                    }
                    f.this = acc;
                    self.frames.last_mut().unwrap().this = acc;
                }
                Op::RefreshThis => {
                    if acc != Value::HOLE {
                        f.this = acc;
                        self.frames.last_mut().unwrap().this = acc;
                    }
                }
                Op::CheckThisUnbound => {
                    if acc != Value::HOLE {
                        save!();
                        throw!(self.reference_error("Super constructor may only be called once"));
                    }
                }
                Op::InitFields => {
                    let fr = rd16(bc, pc);
                    let tr = rd16(bc, pc + 2);
                    pc += 4;
                    let (func, this) = (*reg!(fr), *reg!(tr));
                    save!();
                    tri!(self.init_fields(func, this));
                }
                Op::CreateArguments => {
                    let args = self.frame_args(&f);
                    acc = crate::builtins::function::create_arguments(self, &args, f.func);
                }
                Op::CreateMappedArguments => {
                    let k = rd32(bc, pc);
                    pc += 4;
                    let args = self.frame_args(&f);
                    let slots = self.array_values(code!().consts[k as usize]);
                    acc = self.create_mapped_arguments(&args, f.func, f.env, &slots);
                }
                Op::DynGet | Op::DynDelete => {
                    let k = rd32(bc, pc);
                    let depth = rd16(bc, pc + 4);
                    let slot = rd16(bc, pc + 6);
                    let target = rd32(bc, pc + 8);
                    pc += 12;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    let vars = self.array_get(c, slot as u32 + 1);
                    if self.heap_is_object(vars) {
                        let name = code!().consts[k as usize];
                        if let Some((loc, _)) = self.find_own(vars, name) {
                            save!();
                            if op == Op::DynGet {
                                acc = self.read_loc(vars, name, loc);
                            } else {
                                acc = Value::bool(tri!(self.delete(vars, name)));
                            }
                            pc = target as usize;
                        }
                    }
                }
                Op::DynSet => {
                    let k = rd32(bc, pc);
                    let depth = rd16(bc, pc + 4);
                    let slot = rd16(bc, pc + 6);
                    let r = rd16(bc, pc + 8);
                    let target = rd32(bc, pc + 10);
                    pc += 14;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    let vars = self.array_get(c, slot as u32 + 1);
                    if self.heap_is_object(vars) {
                        let name = code!().consts[k as usize];
                        if self.find_own(vars, name).is_some() {
                            let v = *reg!(r);
                            save!();
                            tri!(self.set(vars, name, v, vars));
                            acc = v;
                            pc = target as usize;
                        }
                    }
                }
                Op::DynDeclare => {
                    let k = rd32(bc, pc);
                    let depth = rd16(bc, pc + 4);
                    let slot = rd16(bc, pc + 6);
                    let mode = unsafe { *bc.add(pc + 8) };
                    pc += 9;
                    let name = code!().consts[k as usize];
                    save!();
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    let mut vars = self.array_get(c, slot as u32 + 1);
                    if !self.heap_is_object(vars) {
                        let r = acc;
                        self.roots.push(r);
                        vars = self.new_plain();
                        self.roots.pop();
                        self.array_set(c, slot as u32 + 1, vars);
                    }
                    if let Some((loc, _)) = self.find_own(vars, name) {
                        if mode == 1 {
                            tri!(self.write_own(vars, name, loc, acc));
                        }
                    } else {
                        let v = if mode == 1 { acc } else { Value::UNDEFINED };
                        tri!(self.define_own(vars, name, crate::object::Desc::data(v, shape::DEFAULT)));
                    }
                }
                Op::SyncArg => {
                    let depth = rd16(bc, pc);
                    let slot = rd16(bc, pc + 2);
                    let idx = rd16(bc, pc + 4);
                    pc += 6;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    let o = self.array_get(c, slot as u32 + 1);
                    self.param_to_args(o, idx as u32, acc);
                }
                Op::CreateRest => {
                    let from = rd16(bc, pc) as usize;
                    pc += 2;
                    let args = self.frame_args(&f);
                    let rest = if from < args.len() { &args[from..] } else { &[] };
                    acc = self.array_from(rest);
                }
                Op::GetIterator => {
                    let r = rd16(bc, pc);
                    let is_async = unsafe { *bc.add(pc + 2) } != 0;
                    pc += 3;
                    save!();
                    let (it, next) = tri!(self.get_iterator(acc, is_async));
                    *reg!(r) = it;
                    *reg!(r + 1) = next;
                }
                Op::IteratorStep => {
                    let r = rd16(bc, pc);
                    let t = rd32(bc, pc + 2);
                    pc += 6;
                    let (it, next) = (*reg!(r), *reg!(r + 1));
                    if let Some(step) = self.fast_iterator_step(it, next) {
                        match step {
                            Some(v) => acc = v,
                            None => pc = t as usize,
                        }
                        continue;
                    }
                    save!();
                    let res = tri!(self.call(next, it, &[]));
                    if !self.heap_is_object(res) {
                        throw!(self.type_error("Iterator result is not an object"));
                    }
                    let done_key = self.atoms.done;
                    let done = tri!(self.get(res, done_key, res));
                    if self.to_boolean(done) {
                        pc = t as usize;
                    } else {
                        let vk = self.atoms.value;
                        acc = tri!(self.get(res, vk, res));
                    }
                }
                Op::IteratorNext => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let (it, next) = (*reg!(r), *reg!(r + 1));
                    save!();
                    acc = tri!(self.call(next, it, &[]));
                }
                Op::IteratorResult => {
                    let t = rd32(bc, pc);
                    pc += 4;
                    save!();
                    if !self.heap_is_object(acc) {
                        throw!(self.type_error("Iterator result is not an object"));
                    }
                    let res = acc;
                    let done_key = self.atoms.done;
                    let done = tri!(self.get(res, done_key, res));
                    if self.to_boolean(done) {
                        pc = t as usize;
                    } else {
                        let vk = self.atoms.value;
                        acc = tri!(self.get(res, vk, res));
                    }
                }
                Op::UsingNew => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    *reg!(r) = crate::builtins::disposable::new_stack(self);
                }
                Op::UsingAdd => {
                    let r = rd16(bc, pc);
                    let hint = unsafe { *bc.add(pc + 2) };
                    pc += 3;
                    let cap = *reg!(r);
                    save!();
                    tri!(crate::builtins::disposable::add_resource(self, cap, acc, hint as u8));
                }
                Op::UsingBegin => {
                    let r = rd16(bc, pc);
                    let k = rd16(bc, pc + 2);
                    pc += 4;
                    let cap = *reg!(r);
                    if *reg!(k) == Value::smi(1) {
                        let v = *reg!(k + 1);
                        if !(v == self.intr.throw_type_error && self.returning.is_some()) {
                            save!();
                            crate::builtins::disposable::add_error(self, cap, v);
                        }
                    }
                }
                Op::UsingStep => {
                    let r = rd16(bc, pc);
                    let t = rd32(bc, pc + 2);
                    pc += 6;
                    let cap = *reg!(r);
                    save!();
                    match crate::builtins::disposable::step(self, cap) {
                        Some(v) => acc = v,
                        None => pc = t as usize,
                    }
                }
                Op::UsingError => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let cap = *reg!(r);
                    save!();
                    crate::builtins::disposable::add_error(self, cap, acc);
                }
                Op::UsingEnd => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let cap = *reg!(r);
                    if let Some(e) = crate::builtins::disposable::take_error(self, cap) {
                        self.returning = None;
                        throw!(e);
                    }
                }
                Op::IteratorClose => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let it = *reg!(r);
                    save!();
                    tri!(self.iterator_close(it));
                }
                Op::IteratorAbort => {
                    let (r, er, dr) = (rd16(bc, pc), rd16(bc, pc + 2), rd16(bc, pc + 4));
                    pc += 6;
                    let (it, ex) = (*reg!(r), *reg!(er));
                    let done = dr != 0xFFFF && self.to_boolean(*reg!(dr));
                    let marker = ex == self.intr.throw_type_error && self.returning.is_some();
                    save!();
                    if !done {
                        if marker {
                            // return で抜けるなら、return() の失敗が優先される
                            if let Err(e) = self.iterator_close(it) {
                                self.returning = None;
                                throw!(e);
                            }
                        } else {
                            let _ = self.iterator_close(it);
                        }
                    }
                    if marker {
                        if self.unwind_marker(ex)? {
                            reload!();
                            continue;
                        }
                        let v = self.marker_result.take().unwrap_or(Value::UNDEFINED);
                        return Ok(Exit::Return(v));
                    }
                    throw!(ex);
                }
                Op::ForInPrepare => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    tri!(self.for_in_prepare(acc, unsafe { regs.add(r as usize) }));
                }
                Op::ForInNext => {
                    let r = rd16(bc, pc);
                    let t = rd32(bc, pc + 2);
                    pc += 6;
                    save!();
                    match tri!(self.for_in_next(unsafe { regs.add(r as usize) })) {
                        Some(k) => acc = k,
                        None => pc = t as usize,
                    }
                }
                Op::Suspend => {
                    let kind = unsafe { *bc.add(pc) };
                    pc += 1;
                    let g = f.genr;
                    save!();
                    match kind {
                        2 => {
                            // ジェネレータの開始前
                            self.save_frame(g, pc as u32, acc);
                            self.set_fixed(g, 0, Value::smi(GEN_SUSPENDED_START));
                            return Ok(Exit::Suspend(Value::UNDEFINED));
                        }
                        1 => {
                            // await
                            self.save_frame(g, pc as u32, acc);
                            self.set_fixed(g, 0, Value::smi(GEN_AWAITING));
                            if let Err(e) = self.await_value(g, acc) {
                                return Err(e);
                            }
                            return Ok(Exit::Suspend(Value::UNDEFINED));
                        }
                        _ => {
                            self.save_frame(g, pc as u32, acc);
                            // 3 は yield* で、内側の結果オブジェクトをそのまま返す
                            self.yield_raw = kind == 3;
                            return Ok(Exit::Suspend(acc));
                        }
                    }
                }
                Op::ResumeKind => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    *reg!(r) = Value::smi(f.resume_mode as i32);
                }
                Op::YieldStar => {
                    let r = rd16(bc, pc);
                    let t = rd32(bc, pc + 2);
                    pc += 6;
                    save!();
                    match tri!(self.yield_star_step(r as usize + base)) {
                        Some(done_value) => {
                            acc = done_value;
                            pc = t as usize;
                        }
                        None => {
                            // 内側の結果をそのまま外へ（acc は結果オブジェクト）
                            acc = self.yield_star_result;
                        }
                    }
                    if self.returning_now {
                        self.returning_now = false;
                        let v = acc;
                        self.returning = Some(v);
                        let marker = self.intr.throw_type_error;
                        save!();
                        if self.unwind_marker(marker)? {
                            reload!();
                            continue;
                        }
                        let v = self.marker_result.take().unwrap_or(Value::UNDEFINED);
                        return Ok(Exit::Return(v));
                    }
                }
                Op::YieldStarCall => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    save!();
                    acc = tri!(self.yield_star_call(r as usize + base));
                }
                Op::YieldStarCheck => {
                    let r = rd16(bc, pc);
                    let done = rd32(bc, pc + 2);
                    let again = rd32(bc, pc + 6);
                    pc += 10;
                    save!();
                    match tri!(self.yield_star_check(r as usize + base, acc)) {
                        StarStep::Yield(v) => acc = v,
                        StarStep::Done(v) => {
                            acc = v;
                            pc = done as usize;
                        }
                        StarStep::Again => pc = again as usize,
                    }
                    if self.returning_now {
                        self.returning_now = false;
                        let v = acc;
                        self.returning = Some(v);
                        let marker = self.intr.throw_type_error;
                        save!();
                        if self.unwind_marker(marker)? {
                            reload!();
                            continue;
                        }
                        let v = self.marker_result.take().unwrap_or(Value::UNDEFINED);
                        return Ok(Exit::Return(v));
                    }
                }
                Op::Debugger | Op::Nop => {}
                Op::SetFunctionName => {
                    let r = rd16(bc, pc);
                    let prefix = unsafe { *bc.add(pc + 2) };
                    pc += 3;
                    let key = *reg!(r);
                    self.set_function_name(acc, key, prefix);
                }
                Op::ImportCall => {
                    let r = rd16(bc, pc);
                    let phase = unsafe { *bc.add(pc + 2) };
                    pc += 3;
                    let source = code!().source;
                    save!();
                    let spec = *reg!(r);
                    acc = tri!(self.import_call(spec, acc, source, phase));
                }
                Op::LdaGlobalThis => acc = self.intr.global_this,
                Op::ImportMeta => {
                    let source = code!().source;
                    acc = self.import_meta(source);
                }
                Op::LdaImport => {
                    let depth = rd16(bc, pc);
                    let slot = rd16(bc, pc + 2);
                    let k = rd32(bc, pc + 4);
                    pc += 8;
                    let mut c = f.env;
                    for _ in 0..depth {
                        c = self.array_get(c, 0);
                    }
                    // セル: [つなぐ先の環境, 番号]
                    let cell = self.array_get(c, slot as u32 + 1);
                    let env = self.array_get(cell, 0);
                    let at = self.array_get(cell, 1).as_smi() as u32;
                    acc = self.array_get(env, at + 1);
                    if acc == Value::HOLE {
                        let n = code!().consts[k as usize];
                        let n = self.to_rust(n);
                        save!();
                        throw!(self.reference_error(&alloc::format!("Cannot access '{}' before initialization", n)));
                    }
                }
                Op::ModuleEnv => {
                    let id = rd32(bc, pc);
                    pc += 4;
                    let env = f.env;
                    self.set_module_env(id, env);
                }
                Op::PushWith => {
                    let r = rd16(bc, pc);
                    pc += 2;
                    let obj = *reg!(r);
                    let c = self.alloc(8 + 4 * 2, header(Kind::Context, bytecode::WITH_CTX));
                    self.heap.w32(c.off() + 4, 2);
                    self.array_set(c, 0, f.env);
                    self.array_set(c, 1, obj);
                    f.env = c;
                    f.ctx_depth += 1;
                }
                Op::WithFind => {
                    let k = rd32(bc, pc);
                    let limit = rd16(bc, pc + 4);
                    let r = rd16(bc, pc + 6);
                    pc += 8;
                    let name = code!().consts[k as usize];
                    save!();
                    let obj = tri!(self.with_find(f.env, name, limit));
                    *reg!(r) = obj;
                }
                Op::JumpIfNoWith => {
                    let r = rd16(bc, pc);
                    let t = rd32(bc, pc + 2);
                    pc += 6;
                    if *reg!(r) == Value::HOLE {
                        pc = t as usize;
                    }
                }
                Op::WithGet | Op::WithPut | Op::WithDelete => {
                    let r = rd16(bc, pc);
                    let k = rd32(bc, pc + 2);
                    pc += 6;
                    let obj = *reg!(r);
                    let name = code!().consts[k as usize];
                    let strict = code!().flags & bytecode::STRICT != 0;
                    save!();
                    match op {
                        Op::WithGet => acc = tri!(self.with_get(obj, name, strict)),
                        Op::WithPut => tri!(self.with_put(obj, name, acc, strict)),
                        _ => acc = tri!(self.with_delete(obj, name)),
                    }
                }
                Op::RequireCoercible => {
                    if acc.is_nullish() {
                        save!();
                        throw!(self.type_error("Cannot destructure 'undefined' or 'null'"));
                    }
                }
                Op::RequireObject => {
                    if !self.heap_is_object(acc) {
                        save!();
                        throw!(self.type_error("Iterator result is not an object"));
                    }
                }
                Op::Native => {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    {
                        pc = start;
                        save!();
                        let r = self.run_native();
                        reload!();
                        if let Err(e) = r {
                            throw!(e);
                        }
                    }
                    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
                    unreachable!();
                }
            }
            let _ = start;
        }

        #[inline(always)]
        fn reload_after_call(_f: &mut Frame, _vm: &mut Vm) {}
    }

    /// Call 命令から: 関数の種類で振り分ける（JS の関数はここに来ない場合もある）
    pub(crate) fn call_value(&mut self, callee: Value, this: Value, args: &[Value], at: usize, code: *mut Code) -> R<Value> {
        if !self.is_callable(callee) {
            let name = self.callee_text(code, at);
            return Err(self.type_error(&alloc::format!("{} is not a function", name)));
        }
        self.call(callee, this, args)
    }

    /// エラーメッセージ用: 呼び出しの式の文字列
    fn callee_text(&mut self, code: *mut Code, at: usize) -> alloc::string::String {
        let code = unsafe { &*code };
        let pos = code.position(at as u32) as usize;
        let src = &self.sources[code.source as usize].text;
        let rest = &src[pos.min(src.len())..];
        let end = rest.find(|c: char| c == '(' || c == ';' || c == '\n' || c == ',').unwrap_or(rest.len()).min(60);
        let s = rest[..end].trim();
        let s = s.strip_prefix("new ").unwrap_or(s);
        if s.is_empty() { alloc::string::String::from("expression") } else { s.into() }
    }

    fn frame_this(&mut self, f: &Frame) -> R<Value> {
        let code = self.code(f.code);
        if code.flags & bytecode::ARROW != 0 {
            // アローの this は環境から（%this）
            let c = f.env;
            let _ = c;
        }
        if f.this == Value::HOLE {
            return Err(self.reference_error("Must call super constructor before accessing 'this'"));
        }
        Ok(f.this)
    }

    pub(crate) fn frame_args(&self, f: &Frame) -> Vec<Value> {
        let code = self.code(f.code);
        let nparams = code.nparams as usize;
        let nregs = code.nregs as usize;
        let argc = f.argc as usize;
        let base = f.base as usize;
        let mut v = Vec::with_capacity(argc);
        for i in 0..argc {
            if i < nparams {
                v.push(self.stack[base + i]);
            } else {
                v.push(self.stack[base + nregs + (i - nparams)]);
            }
        }
        v
    }

    pub fn array_values(&mut self, a: Value) -> Vec<Value> {
        let n = self.array_length(a);
        let e = self.elems(a);
        (0..n).map(|i| if e.0 != 0 && i < self.array_len(e) { self.array_get(e, i) } else { Value::UNDEFINED }).map(|v| if v == Value::HOLE { Value::UNDEFINED } else { v }).collect()
    }

    pub fn array_push(&mut self, a: Value, v: Value) {
        let len = self.array_length(a);
        let e = self.elems(a);
        let cap = if e.0 == 0 { 0 } else { self.array_len(e) };
        let dict = e.0 != 0 && self.heap.flags(e) & crate::object::ELEM_DICT != 0;
        if len < cap && !dict {
            self.array_set(e, len, v);
            self.set_fixed(a, 0, Value::smi(len as i32 + 1));
            return;
        }
        if dict {
            let _ = self.add_property(a, Value::smi(len as i32), v, shape::DEFAULT);
            return;
        }
        let n = (cap * 3 / 2).max(len + 1).max(4);
        let ne = self.alloc_array(n as usize);
        let e = self.elems(a);
        for i in 0..cap {
            let x = self.array_get(e, i);
            self.array_set(ne, i, x);
        }
        for i in cap..n {
            self.array_set(ne, i, Value::HOLE);
        }
        self.heap.wv(a.off() + 8, ne);
        self.array_set(ne, len, v);
        let l = self.number(len as f64 + 1.0);
        self.set_fixed(a, 0, l);
    }

    // ---- グローバル ----

    /// 大域の IC: kind 4 は字句の表の番号、kind 5 は大域オブジェクトの辞書の項目（holder は辞書）
    #[inline(always)]
    fn global_ic(&self, name: Value, ic: u32, code: *mut Code, write: bool) -> Option<u32> {
        let e = unsafe { &*code }.ic(ic);
        if e.shape != self.global.0 {
            return None;
        }
        if e.kind == 4 {
            return Some(self.global_lex_values.off() + 8 + 4 * e.off);
        }
        let d = self.heap.rv(self.global.off() + 4);
        if e.kind == 5 && d.0 == e.holder && self.heap.rv(d.off() + e.off) == name {
            let attrs = self.heap.rv(d.off() + e.off + 8).as_smi() as u32;
            if attrs & shape::ACCESSOR == 0 && (!write || attrs & shape::WRITABLE != 0) {
                return Some(d.off() + e.off + 4);
            }
        }
        None
    }

    fn learn_global(&mut self, name: Value, ic: u32, code: *mut Code, write: bool) {
        let g = self.global;
        let e = if let Some(&slot) = self.global_lex.get(&name.0) {
            if write && self.global_const.contains(&name.0) {
                return;
            }
            bytecode::Ic { shape: g.0, kind: 4, off: slot, holder: 0, holder_shape: 0, mid: 0 }
        } else {
            match self.find_own(g, name) {
                Some((crate::object::Loc::Dict(d, valoff), attrs)) if attrs & shape::ACCESSOR == 0 => {
                    bytecode::Ic { shape: g.0, kind: 5, off: valoff - 4 - d.off(), holder: d.0, holder_shape: 0, mid: 0 }
                }
                _ => return,
            }
        };
        unsafe { &mut *code }.set_ic(ic, e);
    }

    pub(crate) fn not_defined(&mut self, name: Value) -> Value {
        let n = self.to_rust(name);
        self.reference_error(&alloc::format!("{} is not defined", n))
    }

    pub(crate) fn global_get(&mut self, name: Value, ic: u32, code: *mut Code) -> R<Option<Value>> {
        if let Some(at) = self.global_ic(name, ic, code, false) {
            let v = self.heap.rv(at);
            if v != Value::HOLE {
                return Ok(Some(v));
            }
        }
        if let Some(&slot) = self.global_lex.get(&name.0) {
            let v = self.array_get(self.global_lex_values, slot);
            if v == Value::HOLE {
                let n = self.to_rust(name);
                return Err(self.reference_error(&alloc::format!("Cannot access '{}' before initialization", n)));
            }
            self.learn_global(name, ic, code, false);
            return Ok(Some(v));
        }
        let g = self.global;
        if !self.has_property(g, name)? {
            return Ok(None);
        }
        let v = self.get(g, name, g)?;
        self.learn_global(name, ic, code, false);
        Ok(Some(v))
    }

    fn global_set(&mut self, name: Value, v: Value, strict: bool, ic: u32, code: *mut Code) -> R<()> {
        if let Some(at) = self.global_ic(name, ic, code, true) {
            if self.heap.rv(at) != Value::HOLE {
                self.heap.wv(at, v);
                return Ok(());
            }
        }
        if let Some(&slot) = self.global_lex.get(&name.0) {
            let env = self.global_lex_values;
            if self.array_get(env, slot) == Value::HOLE {
                let n = self.to_rust(name);
                return Err(self.reference_error(&alloc::format!("Cannot access '{}' before initialization", n)));
            }
            if self.global_const.contains(&name.0) {
                return Err(self.type_error("Assignment to constant variable."));
            }
            self.array_set(env, slot, v);
            self.learn_global(name, ic, code, true);
            return Ok(());
        }
        let g = self.global;
        if strict && !self.has_property(g, name)? {
            return Err(self.not_defined(name));
        }
        let ok = self.set(g, name, v, g)?;
        if !ok && strict {
            let n = self.to_rust(name);
            return Err(self.type_error(&alloc::format!("Cannot assign to read only property '{}'", n)));
        }
        self.learn_global(name, ic, code, true);
        Ok(())
    }

    /// mode: 0 = let、1 = const、2 = 初期化（値は v）
    fn declare_global_lex(&mut self, name: Value, mode: u8, v: Value) -> R<()> {
        if mode == 2 {
            let Some(&slot) = self.global_lex.get(&name.0) else {
                // var の初期化（大域オブジェクトのプロパティ）
                let g = self.global;
                self.set(g, name, v, g)?;
                return Ok(());
            };
            let env = self.global_lex_values;
            self.array_set(env, slot, v);
            return Ok(());
        }
        if self.global_lex.contains_key(&name.0) {
            let n = self.to_rust(name);
            return Err(self.syntax_error(&alloc::format!("Identifier '{}' has already been declared", n)));
        }
        let slot = self.global_lex_names.len() as u32;
        // 値の表（Array）は足りなければ作り直す
        let old = self.global_lex_values;
        let cap = if old.0 == 0 { 0 } else { self.array_len(old) };
        if slot >= cap {
            let n = (cap * 2).max(16);
            let ne = self.alloc_array(n as usize);
            for i in 0..n {
                let x = if i < cap { self.array_get(old, i) } else { Value::HOLE };
                self.array_set(ne, i, x);
            }
            self.global_lex_values = ne;
        }
        self.global_lex.insert(name.0, slot);
        self.global_lex_names.push(name);
        if mode == 1 {
            self.global_const.insert(name.0);
        }
        Ok(())
    }

    /// GlobalDeclarationInstantiation の検査（何も作らない）
    fn global_decl_check(&mut self, name: Value, mode: u8) -> R<()> {
        let g = self.global;
        let dup = |vm: &mut Vm| {
            let n = vm.to_rust(name);
            vm.syntax_error(&alloc::format!("Identifier '{}' has already been declared", n))
        };
        match mode {
            0 => {
                if self.global_lex.contains_key(&name.0) || self.global_var_names.contains(&name.0) {
                    return Err(dup(self));
                }
                // 作り直せない大域のプロパティ（undefined など）は let にできない
                if self.get_own_property(g, name)?.is_some_and(|d| d.configurable == Some(false)) {
                    return Err(dup(self));
                }
            }
            1 => {
                if self.global_lex.contains_key(&name.0) {
                    return Err(dup(self));
                }
            }
            2 => {
                let ok = match self.get_own_property(g, name)? {
                    None => self.is_extensible(g)?,
                    Some(d) => {
                        d.configurable == Some(true)
                            || d.get.is_none() && d.set.is_none() && d.writable == Some(true) && d.enumerable == Some(true)
                    }
                };
                if !ok {
                    let n = self.to_rust(name);
                    return Err(self.type_error(&alloc::format!("Cannot declare global function '{}'", n)));
                }
            }
            _ => {
                if self.get_own_property(g, name)?.is_none() && !self.is_extensible(g)? {
                    let n = self.to_rust(name);
                    return Err(self.type_error(&alloc::format!("Cannot declare global variable '{}'", n)));
                }
            }
        }
        Ok(())
    }

    fn declare_global_var(&mut self, name: Value, func: bool, deletable: bool, v: Value) -> R<()> {
        let g = self.global;
        if !deletable {
            self.global_var_names.insert(name.0);
        }
        if func {
            let desc = crate::object::Desc::data(v, shape::WRITABLE | shape::ENUMERABLE);
            let existing = self.get_own_property(g, name)?;
            if existing.is_none_or(|d| d.configurable == Some(true)) {
                self.define_own(g, name, crate::object::Desc { configurable: Some(deletable), ..desc })?;
            } else {
                self.set(g, name, v, g)?;
            }
        } else if self.get_own_property(g, name)?.is_none() {
            self.define_own(
                g,
                name,
                crate::object::Desc::data(
                    Value::UNDEFINED,
                    shape::WRITABLE | shape::ENUMERABLE | if deletable { shape::CONFIGURABLE } else { 0 },
                ),
            )?;
        }
        Ok(())
    }

    // ---- IC ----

    #[inline(always)]
    fn ic_get(&mut self, obj: Value, ic: u32, code: *mut Code) -> Option<Value> {
        if !obj.is_ref() {
            return None;
        }
        let h = self.heap.r32(obj.off());
        let e = unsafe { &*code }.ic(ic);
        if e.shape != h || h & 1 == 0 {
            return None;
        }
        self.ic_read(obj, e)
    }

    /// 形が一致した IC から値を読む
    #[inline(always)]
    pub(crate) fn ic_read(&self, obj: Value, e: &bytecode::Ic) -> Option<Value> {
        // HOLE はまだ作っていない関数の prototype。遅い道で作らせる
        match e.kind {
            0 => Some(self.heap.rv(obj.off() + e.off)).filter(|&v| v != Value::HOLE),
            1 => {
                let p = self.heap.rv(obj.off() + 4);
                Some(self.heap.rv(p.off() + 8 + 4 * e.off)).filter(|&v| v != Value::HOLE)
            }
            2 => {
                let holder = Value(e.holder);
                if self.heap.r32(holder.off()) != e.holder_shape || !self.ic_mid_ok(e) {
                    return None;
                }
                let v = self.holder_slot(holder, e.off);
                if v == Value::HOLE { None } else { Some(v) }
            }
            // 配列の length
            7 => Some(self.fixed(obj, 0)),
            // どこにもないプロパティ
            9 => (e.holder == 0 || self.heap.r32(Value(e.holder).off()) == e.holder_shape && self.ic_mid_ok(e)).then_some(Value::UNDEFINED),
            10 if self.chain_ok(e) => Some(self.holder_slot(Value(e.holder), e.off)).filter(|&v| v != Value::HOLE),
            11 if self.chain_ok(e) => Some(Value::UNDEFINED),
            _ => None,
        }
    }

    /// IC の holder の値。off の最上位ビットが立っていれば props の番号
    #[inline(always)]
    fn holder_slot(&self, holder: Value, off: u32) -> Value {
        if off & IC_OUT != 0 {
            let p = self.heap.rv(holder.off() + 4);
            self.heap.rv(p.off() + 8 + 4 * (off & !IC_OUT))
        } else {
            self.heap.rv(holder.off() + off)
        }
    }

    /// 2 段上で見つけた IC: 間のプロトタイプの形が変わっていないか
    #[inline(always)]
    fn ic_mid_ok(&self, e: &bytecode::Ic) -> bool {
        e.mid == 0 || {
            let p1 = shape::proto(&self.heap, Value(e.shape));
            self.heap.r32(p1.off()) == e.mid
        }
    }

    /// 長い鎖の IC: holder までのプロトタイプの形が、どれも変わっていないか
    fn chain_ok(&self, e: &bytecode::Ic) -> bool {
        let mut s = e.shape;
        for &want in self.chains[e.mid as usize].iter().take_while(|&&s| s != 0) {
            let p = shape::proto(&self.heap, Value(s));
            if self.heap.r32(p.off()) != want {
                return false;
            }
            s = want;
        }
        true
    }

    /// getter の IC。当たれば getter（undefined もありうる）
    #[inline(always)]
    fn ic_getter(&self, obj: Value, ic: u32, code: *mut Code) -> Option<Value> {
        if !obj.is_ref() {
            return None;
        }
        let pair = self.ic_accessor(obj, unsafe { &*code }.ic(ic))?;
        Some(self.heap.rv(pair.off() + 4))
    }

    /// getter と setter の組。kind 6 の IC に当たったときだけ
    #[inline(always)]
    fn ic_accessor(&self, obj: Value, e: &bytecode::Ic) -> Option<Value> {
        if !matches!(e.kind, 6 | 12) || e.shape != self.heap.r32(obj.off()) {
            return None;
        }
        if e.kind == 12 {
            return self.chain_ok(e).then(|| self.holder_slot(Value(e.holder), e.off));
        }
        let holder = if e.holder == 0 { obj } else { Value(e.holder) };
        if e.holder != 0 && (self.heap.r32(holder.off()) != e.holder_shape || !self.ic_mid_ok(e)) {
            return None;
        }
        Some(self.holder_slot(holder, e.off))
    }

    #[inline(never)]
    pub(crate) fn get_named_slow(&mut self, obj: Value, key: Value, ic: u32, code: *mut Code) -> R<Value> {
        if !self.heap_is_object(obj) {
            if obj.is_nullish() {
                let k = crate::builtins::object::key_text(self, key);
                let what = if obj == Value::NULL { "null" } else { "undefined" };
                return Err(self.type_error(&alloc::format!("Cannot read properties of {} (reading '{}')", what, k)));
            }
            if self.is_string(obj) && key != self.atoms.length {
                return self.get_string_method(obj, key, ic, code);
            }
            return self.get_v(obj, key);
        }
        // いろいろな形が来る所は、形とキーで引く表から
        let slot = Self::prop_slot(self.heap.r32(obj.off()), key);
        let (k, e) = self.prop_cache[slot];
        if k == key.0 && e.shape == self.heap.r32(obj.off()) {
            if let Some(v) = self.ic_read(obj, &e) {
                unsafe { &mut *code }.set_ic(ic, e);
                return Ok(v);
            }
            if let Some(pair) = self.ic_accessor(obj, &e) {
                unsafe { &mut *code }.set_ic(ic, e);
                let g = self.heap.rv(pair.off() + 4);
                return if g == Value::UNDEFINED { Ok(Value::UNDEFINED) } else { self.call(g, obj, &[]) };
            }
        }
        if let Some(g) = self.ic_getter(obj, ic, code) {
            return if g == Value::UNDEFINED { Ok(Value::UNDEFINED) } else { self.call(g, obj, &[]) };
        }
        let v = self.get(obj, key, obj)?;
        // 初回など、IC の表がなければキャッシュ用に再探索しない。
        if unsafe { &*code }.ics.is_empty() {
            return Ok(v);
        }
        if let Some(e) = self.find_ic(obj, key) {
            unsafe { &mut *code }.set_ic(ic, e);
            self.prop_cache[Self::prop_slot(e.shape, key)] = (key.0, e);
        }
        Ok(v)
    }

    /// 計算したキー（to_key の結果）で読む
    pub(crate) fn get_by_key(&mut self, obj: Value, key: Value) -> R<Value> {
        if key.is_smi() || !self.heap_is_object(obj) {
            return self.get_v(obj, key);
        }
        let h = self.heap.r32(obj.off());
        let slot = Self::prop_slot(h, key);
        let (k, e) = self.prop_cache[slot];
        let known = k == key.0 && e.shape == h;
        if known {
            if let Some(v) = self.ic_read(obj, &e) {
                return Ok(v);
            }
        }
        let v = self.get(obj, key, obj)?;
        if !known {
            if let Some(e) = self.find_ic(obj, key) {
                self.prop_cache[Self::prop_slot(e.shape, key)] = (key.0, e);
            }
        }
        Ok(v)
    }

    /// 文字列のメソッドの IC に当たれば、その値
    #[inline(always)]
    pub(crate) fn ic_string_method(&self, e: &bytecode::Ic) -> Option<Value> {
        let proto = self.intr.string_proto;
        if e.kind != 8 || e.holder != proto.0 || e.holder_shape != self.shape_of(proto).0 {
            return None;
        }
        Some(self.holder_slot(proto, e.off)).filter(|&v| v != Value::HOLE)
    }

    /// 文字列のメソッド。String.prototype 自身のデータだけを IC に覚える（shape と holder_shape は String.prototype の形）
    fn get_string_method(&mut self, obj: Value, key: Value, ic: u32, code: *mut Code) -> R<Value> {
        if let Some(v) = self.ic_string_method(unsafe { &*code }.ic(ic)) {
            return Ok(v);
        }
        let proto = self.intr.string_proto;
        let v = self.get_v(obj, key)?;
        let ps = self.shape_of(proto);
        if !key.is_smi() && !shape::is_dict(&self.heap, ps) && !unsafe { &*code }.ics.is_empty() {
            if let Some((crate::object::Loc::Field(off), attrs)) = self.find_own(proto, key) {
                if attrs & (shape::ACCESSOR | shape::NATIVE) == 0 {
                    if let Some(rel) = self.ic_slot_off(proto, ps, off) {
                        let e = bytecode::Ic { shape: ps.0, kind: 8, off: rel, holder: proto.0, holder_shape: ps.0, mid: 0 };
                        unsafe { &mut *code }.set_ic(ic, e);
                    }
                }
            }
        }
        Ok(v)
    }

    #[inline(always)]
    pub(crate) fn prop_slot(shape: u32, key: Value) -> usize {
        ((shape >> 3) ^ (key.0 >> 3).wrapping_mul(0x9e37_79b1) >> 16) as usize & (crate::vm::PROP_CACHE - 1)
    }

    /// 自身とプロトタイプのデータと getter と、どこにもないことを、IC の形にする
    fn find_ic(&mut self, obj: Value, key: Value) -> Option<bytecode::Ic> {
        // 添字の要素があるかどうかは、形に表れない
        if key.is_smi() {
            return None;
        }
        let s = self.shape_of(obj);
        let own = match self.obj_kind(obj) {
            ObjKind::Proxy | ObjKind::Primitive => false,
            ObjKind::Host if self.is_exotic_host(obj) => false,
            ObjKind::TypedArray => !self.is_canonical_numeric(key),
            _ => true,
        };
        if shape::is_dict(&self.heap, s) || !own {
            return None;
        }
        let mut e = bytecode::Ic { shape: s.0, ..Default::default() };
        let (mut holder, mut hs) = (obj, s);
        let mut chain = [0; crate::vm::CHAIN];
        for depth in 0..=crate::vm::CHAIN {
            if let Some((loc, attrs)) = self.find_own(holder, key) {
                if attrs & shape::NATIVE != 0 {
                    e.kind = 7;
                    return (depth == 0 && key == self.atoms.length && self.obj_kind(obj) == ObjKind::Array).then_some(e);
                }
                let crate::object::Loc::Field(off) = loc else { return None };
                e.off = self.ic_slot_off(holder, hs, off)?;
                if attrs & shape::ACCESSOR != 0 {
                    e.kind = 6;
                } else if depth > 0 {
                    e.kind = 2;
                } else if e.off & IC_OUT != 0 {
                    e.kind = 1;
                    e.off &= !IC_OUT;
                }
                return self.chained(e, depth, chain);
            }
            let p = shape::proto(&self.heap, hs);
            if p == Value::NULL {
                e.kind = 9;
                return self.chained(e, depth, chain);
            }
            if depth == crate::vm::CHAIN || !self.heap_is_object(p) {
                return None;
            }
            let ps = self.shape_of(p);
            if shape::is_dict(&self.heap, ps)
                || matches!(self.obj_kind(p), ObjKind::Proxy | ObjKind::Primitive | ObjKind::TypedArray)
                || self.is_exotic_host(p)
            {
                return None;
            }
            if depth == 1 {
                e.mid = hs.0;
            }
            chain[depth] = ps.0;
            (holder, hs) = (p, ps);
            (e.holder, e.holder_shape) = (p.0, ps.0);
        }
        None
    }

    /// depth 段の鎖をたどった IC。3 段以上なら、鎖を chains に置く
    fn chained(&mut self, mut e: bytecode::Ic, depth: usize, chain: [u32; crate::vm::CHAIN]) -> Option<bytecode::Ic> {
        if depth > 2 {
            e.kind = match e.kind {
                2 => 10,
                9 => 11,
                _ => 12,
            };
            // 同じ所の並びを続けて引くことが多い
            let at = self.chains.iter().rev().take(8).position(|c| *c == chain).map(|i| self.chains.len() - 1 - i);
            e.mid = match at {
                Some(i) => i as u32,
                None if self.chains.len() < crate::vm::CHAINS => {
                    self.chains.push(chain);
                    self.chains.len() as u32 - 1
                }
                None => return None,
            };
        }
        Some(e)
    }

    /// holder の中の位置を IC の off に（インラインはバイト数、props は IC_OUT | 番号）
    fn ic_slot_off(&self, holder: Value, hs: Value, off: u32) -> Option<u32> {
        let rel = off.wrapping_sub(holder.off());
        if rel < shape::instance_size(&self.heap, hs) as u32 {
            return Some(rel);
        }
        let p = self.heap.rv(holder.off() + 4);
        if p.0 == 0 || off < p.off() + 8 {
            return None;
        }
        Some(IC_OUT | (off - p.off() - 8) / 4)
    }

    #[inline(always)]
    pub(crate) fn ic_set(&mut self, obj: Value, ic: u32, v: Value, code: *mut Code) -> bool {
        if !obj.is_ref() {
            return false;
        }
        let h = self.heap.r32(obj.off());
        let c = unsafe { &*code };
        let e = c.ic(ic);
        if e.shape != h || h & 1 == 0 {
            return false;
        }
        self.ic_write(obj, e, v)
    }

    /// 形が一致した IC で値を書く
    #[inline(always)]
    pub(crate) fn ic_write(&mut self, obj: Value, e: &bytecode::Ic, v: Value) -> bool {
        match e.kind {
            0 => {
                self.heap.wv(obj.off() + e.off, v);
                true
            }
            1 => {
                let p = self.heap.rv(obj.off() + 4);
                self.heap.wv(p.off() + 8 + 4 * e.off, v);
                true
            }
            3 => {
                // 遷移して足す（インラインのスロットのとき）
                if self.guards[e.holder as usize] != e.mid {
                    return false;
                }
                self.heap.w32(obj.off(), e.holder_shape);
                self.heap.wv(obj.off() + e.off, v);
                true
            }
            4 => {
                let p = self.heap.rv(obj.off() + 4);
                if p.0 == 0 || self.array_len(p) <= e.off || self.guards[e.holder as usize] != e.mid {
                    return false;
                }
                self.heap.w32(obj.off(), e.holder_shape);
                self.heap.wv(p.off() + 8 + 4 * e.off, v);
                true
            }
            _ => false,
        }
    }

    #[inline(never)]
    pub(crate) fn set_named_slow(&mut self, obj: Value, key: Value, v: Value, ic: u32, code: *mut Code, strict: bool) -> R<()> {
        if !self.heap_is_object(obj) {
            return self.put_value(obj, key, v, strict);
        }
        let before = self.shape_of(obj);
        let slot = Self::prop_slot(before.0, key);
        let (k, e) = self.set_cache[slot];
        if k == key.0 && e.shape == before.0 {
            if self.ic_write(obj, &e, v) {
                unsafe { &mut *code }.set_ic(ic, e);
                return Ok(());
            }
            if let Some(pair) = self.ic_accessor(obj, &e) {
                let f = self.heap.rv(pair.off() + 8);
                if self.heap_is_object(f) {
                    return self.call(f, obj, &[v]).map(|_| ());
                }
            }
        }
        self.put_value_with(obj, key, v, strict, crate::object::MAX_NAMED_PROPS)?;
        if let Some(e) = self.learn_set(obj, key, before, ic, code, false) {
            self.set_cache[slot] = (key.0, e);
        } else if self.shape_of(obj) == before {
            if let Some(e) = self.find_ic(obj, key).filter(|e| matches!(e.kind, 6 | 12)) {
                self.set_cache[slot] = (key.0, e);
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn define_named_slow(&mut self, obj: Value, key: Value, v: Value, ic: u32, code: *mut Code) -> R<()> {
        let before = self.shape_of(obj);
        if self.find_own(obj, key).is_none() && !key.is_smi() {
            self.add_property_with(obj, key, v, shape::DEFAULT, crate::object::MAX_NAMED_PROPS)?;
        } else {
            self.create_data_property_or_throw(obj, key, v)?;
        }
        self.learn_set(obj, key, before, ic, code, true);
        Ok(())
    }

    /// 計算したキー（to_key の結果）で書く
    pub(crate) fn set_by_key(&mut self, obj: Value, key: Value, v: Value, strict: bool) -> R<()> {
        if key.is_smi() || !self.heap_is_object(obj) {
            return self.put_value(obj, key, v, strict);
        }
        let before = self.shape_of(obj);
        let slot = Self::prop_slot(before.0, key);
        let (k, e) = self.set_cache[slot];
        if k == key.0 && e.shape == before.0 && self.ic_write(obj, &e, v) {
            return Ok(());
        }
        self.put_value(obj, key, v, strict)?;
        if let Some(e) = self.find_set(obj, key, before, false) {
            self.set_cache[slot] = (key.0, e);
        }
        Ok(())
    }

    /// define は、プロトタイプを見ずに足したか
    fn learn_set(&mut self, obj: Value, key: Value, before: Value, ic: u32, code: *mut Code, define: bool) -> Option<bytecode::Ic> {
        if unsafe { &*code }.ics.is_empty() {
            return None;
        }
        let e = self.find_set(obj, key, before, define)?;
        unsafe { &mut *code }.set_ic(ic, e);
        Some(e)
    }

    /// 形が before だった obj に key を書いた後で、その書き込みを IC の形にする
    fn find_set(&mut self, obj: Value, key: Value, before: Value, define: bool) -> Option<bytecode::Ic> {
        let after = self.shape_of(obj);
        if shape::is_dict(&self.heap, after) || self.obj_kind(obj) == ObjKind::Proxy || key.is_smi() || self.is_exotic_host(obj) {
            return None;
        }
        // length も増える
        if self.obj_kind(obj) == ObjKind::Array && self.big_index(key).is_some() {
            return None;
        }
        let Some((crate::object::Loc::Field(off), attrs)) = self.find_own(obj, key) else { return None };
        if attrs & (shape::ACCESSOR | shape::NATIVE) != 0 || attrs & shape::WRITABLE == 0 {
            return None;
        }
        let rel = off.wrapping_sub(obj.off());
        let inline = rel < shape::instance_size(&self.heap, after) as u32;
        Some(if before == after {
            if inline {
                bytecode::Ic { shape: after.0, kind: 0, off: rel, holder: 0, holder_shape: 0, mid: 0 }
            } else {
                let p = self.heap.rv(obj.off() + 4);
                bytecode::Ic { shape: after.0, kind: 1, off: (off - p.off() - 8) / 4, holder: 0, holder_shape: 0, mid: 0 }
            }
        } else if shape::parent(&self.heap, after) == before {
            let guard = if define {
                crate::vm::GUARDS
            } else if self.protos_let_add(obj, key) {
                self.guard_of(key)
            } else {
                return None;
            };
            let (kind, off) = if inline { (3, rel) } else { (4, (off - self.props(obj).off() - 8) / 4) };
            bytecode::Ic { shape: before.0, kind, off, holder: guard as u32, holder_shape: after.0, mid: self.guards[guard] }
        } else {
            return None;
        })
    }

    /// obj への代入で key を足すとき、プロトタイプのどれも（setter や書き込めないプロパティで）関わらないか
    fn protos_let_add(&mut self, obj: Value, key: Value) -> bool {
        let mut p = shape::proto(&self.heap, self.shape_of(obj));
        while p != Value::NULL {
            if matches!(self.obj_kind(p), ObjKind::Proxy | ObjKind::TypedArray | ObjKind::Namespace) || self.is_exotic_host(p) {
                return false;
            }
            if self.find_own(p, key).is_some_and(|(_, a)| a & (shape::ACCESSOR | shape::WRITABLE) != shape::WRITABLE) {
                return false;
            }
            p = shape::proto(&self.heap, self.shape_of(p));
        }
        true
    }

    /// PutValue: プリミティブに書くのは無視（strict では TypeError）
    pub fn put_value(&mut self, obj: Value, key: Value, v: Value, strict: bool) -> R<()> {
        self.put_value_with(obj, key, v, strict, crate::object::MAX_FAST_PROPS)
    }

    fn put_value_with(&mut self, obj: Value, key: Value, v: Value, strict: bool, max: u32) -> R<()> {
        if obj.is_nullish() {
            let k = crate::builtins::object::key_text(self, key);
            let what = if obj == Value::NULL { "null" } else { "undefined" };
            return Err(self.type_error(&alloc::format!("Cannot set properties of {} (setting '{}')", what, k)));
        }
        let ok = if self.heap_is_object(obj) {
            self.set_with(obj, key, v, obj, max)?
        } else {
            let p = self.proto_for_primitive(obj)?;
            self.set(p, key, v, obj)?
        };
        if !ok && strict {
            let k = crate::builtins::object::key_text(self, key);
            return Err(self.type_error(&alloc::format!("Cannot assign to read only property '{}' of object", k)));
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn fast_get_index(&mut self, obj: Value, key: Value) -> Option<Value> {
        if !key.is_smi() || key.as_smi() < 0 || !obj.is_ref() || self.heap.r32(obj.off()) & 1 == 0 {
            return None;
        }
        let i = key.as_smi() as u32;
        let e = self.elems(obj);
        if e.0 == 0 && self.obj_kind(obj) == ObjKind::TypedArray {
            return crate::builtins::typed::get_index(self, obj, i);
        }
        if e.0 == 0 || self.heap.flags(e) & crate::object::ELEM_DICT != 0 {
            return None;
        }
        if i >= self.array_len(e) {
            return self.missing_index(obj);
        }
        let v = self.array_get(e, i);
        if v == Value::HOLE {
            return self.missing_index(obj);
        }
        if self.obj_kind(obj) == ObjKind::Array && i >= self.array_length(obj) {
            return None;
        }
        Some(v)
    }

    #[inline(always)]
    pub(crate) fn fast_set_index(&mut self, obj: Value, key: Value, v: Value) -> bool {
        if !key.is_smi() || key.as_smi() < 0 || !obj.is_ref() || self.heap.r32(obj.off()) & 1 == 0 {
            return false;
        }
        let i = key.as_smi() as u32;
        let e = self.elems(obj);
        if e.0 == 0 && self.obj_kind(obj) == ObjKind::TypedArray && self.is_number(v) && !crate::builtins::typed::is_bigint_array(self, obj) {
            // 数は例外なく変換できる。範囲外は何もしない（仕様どおり）
            return matches!(crate::builtins::typed::set_index(self, obj, i, v), Ok(true));
        }
        if e.0 == 0 || self.heap.flags(e) & crate::object::ELEM_DICT != 0 {
            return false;
        }
        let kind = self.obj_kind(obj);
        if !matches!(kind, ObjKind::Array | ObjKind::Plain) {
            return false;
        }
        if i < self.array_len(e) && self.array_get(e, i) != Value::HOLE {
            if kind == ObjKind::Array && i >= self.array_length(obj) {
                return false;
            }
            self.array_set(e, i, v);
            return true;
        }
        // 配列の穴を埋めるか、末尾に足す（穴は作らない）
        if kind != ObjKind::Array || !self.can_add_elements(obj) || !self.proto_chain_has_no_elements(obj) {
            return false;
        }
        let len = self.array_length(obj);
        if i < len && i < self.array_len(e) {
            self.array_set(e, i, v);
            return true;
        }
        if i == len {
            self.array_push(obj, v);
            return true;
        }
        false
    }

    /// 拡張できて、length を書き換えられる配列
    fn can_add_elements(&mut self, a: Value) -> bool {
        let s = self.shape_of(a);
        if s == self.intr.array_shape {
            return true;
        }
        let length = self.atoms.length;
        shape::flags(&self.heap, s) & shape::NOT_EXTENSIBLE == 0 && self.find_own(a, length).is_some_and(|(_, attrs)| attrs & shape::WRITABLE != 0)
    }

    /// obj が持たない添字の値。プロトタイプの鎖を見て undefined と分かるときだけ返す
    fn missing_index(&self, obj: Value) -> Option<Value> {
        (matches!(self.obj_kind(obj), ObjKind::Array | ObjKind::Plain) && self.proto_chain_has_no_elements(obj)).then_some(Value::UNDEFINED)
    }

    /// プロトタイプの鎖に要素（添字のプロパティ）がない
    fn proto_chain_has_no_elements(&self, o: Value) -> bool {
        let mut p = shape::proto(&self.heap, self.shape_of(o));
        while p != Value::NULL && p.is_ref() {
            if !matches!(self.obj_kind(p), ObjKind::Plain | ObjKind::Array | ObjKind::Function | ObjKind::Native | ObjKind::Error) || self.elems(p).0 != 0 {
                return false;
            }
            p = shape::proto(&self.heap, self.shape_of(p));
        }
        true
    }

    // ---- 反復 ----

    /// GetIterator。(反復子, next)
    pub fn get_iterator(&mut self, v: Value, is_async: bool) -> R<(Value, Value)> {
        if is_async {
            let key = self.atoms.sym_async_iterator;
            let m = self.get_v(v, key)?;
            if !m.is_nullish() {
                let it = self.call(m, v, &[])?;
                if !self.heap_is_object(it) {
                    return Err(self.type_error("Result of the Symbol.asyncIterator method is not an object"));
                }
                let nk = self.atoms.next;
                let next = self.get(it, nk, it)?;
                return Ok((it, next));
            }
            let (it, next) = self.get_iterator(v, false)?;
            return Ok(crate::builtins::promise::async_from_sync(self, it, next));
        }
        let key = self.atoms.sym_iterator;
        let m = self.get_v(v, key)?;
        if !self.is_callable(m) {
            let d = self.describe(v);
            return Err(self.type_error(&alloc::format!("{} is not iterable", d)));
        }
        let it = self.call(m, v, &[])?;
        if !self.heap_is_object(it) {
            return Err(self.type_error("Result of the Symbol.iterator method is not an object"));
        }
        let nk = self.atoms.next;
        let next = self.get(it, nk, it)?;
        Ok((it, next))
    }

    /// 組み込みの配列・文字列の反復子なら、関数を呼ばずに進める。Some(None) は終わり
    pub(crate) fn fast_iterator_step(&mut self, it: Value, next: Value) -> Option<Option<Value>> {
        if !crate::builtins::iterator::is_array_iter_next(self, next) {
            return None;
        }
        crate::builtins::iterator::array_iter_step(self, it)
    }

    pub fn iterator_close(&mut self, it: Value) -> R<()> {
        if !self.heap_is_object(it) {
            return Ok(());
        }
        let key = self.atoms.return_;
        let m = self.get(it, key, it)?;
        if m.is_nullish() {
            return Ok(());
        }
        let r = self.call(m, it, &[])?;
        if !self.heap_is_object(r) {
            return Err(self.type_error("Iterator result is not an object"));
        }
        Ok(())
    }

    fn spread_into(&mut self, arr: Value, iterable: Value) -> R<()> {
        // 速い道: 素の配列
        if self.is_array(iterable) && self.array_iteration_is_pristine(iterable) {
            let vals = self.array_values(iterable);
            for v in vals {
                self.array_push(arr, v);
            }
            return Ok(());
        }
        let (it, next) = self.get_iterator(iterable, false)?;
        let n = self.roots.len();
        self.roots.push(it);
        self.roots.push(next);
        let r = (|| -> R<()> {
            loop {
                let res = self.call(next, it, &[])?;
                if !self.heap_is_object(res) {
                    return Err(self.type_error("Iterator result is not an object"));
                }
                let dk = self.atoms.done;
                let done = self.get(res, dk, res)?;
                if self.to_boolean(done) {
                    return Ok(());
                }
                let vk = self.atoms.value;
                let v = self.get(res, vk, res)?;
                self.array_push(arr, v);
            }
        })();
        self.roots.truncate(n);
        r
    }

    /// 配列の要素を、getter もプロトタイプも見ずに array_values で取り出してよい
    pub fn has_plain_elements(&self, a: Value) -> bool {
        let e = self.elems(a);
        if e.0 != 0 && self.heap.flags(e) & crate::object::ELEM_DICT != 0 {
            return false;
        }
        let n = self.array_length(a);
        self.proto_chain_has_no_elements(a) || (e.0 != 0 && n <= self.array_len(e) && (0..n).all(|i| self.array_get(e, i) != Value::HOLE))
    }

    /// 配列の反復が書き換えられていない
    pub fn array_iteration_is_pristine(&mut self, a: Value) -> bool {
        let s = self.shape_of(a);
        if shape::proto(&self.heap, s) != self.intr.array_proto || shape::is_dict(&self.heap, s) || !self.has_plain_elements(a) {
            return false;
        }
        let key = self.atoms.sym_iterator;
        if self.find_own(a, key).is_some() {
            return false;
        }
        let ap = self.intr.array_proto;
        match self.find_own(ap, key) {
            Some((loc, _)) => {
                let v = self.read_loc(ap, key, loc);
                v == self.intr.array_proto_values && crate::builtins::iterator::array_iterator_next_pristine(self)
            }
            None => false,
        }
    }

    #[inline(always)]
    fn for_in_slot(s: Value) -> usize {
        (s.off() >> 3) as usize & (crate::vm::FOR_IN_CACHE - 1)
    }

    /// for-in を始める。regs の先頭から、対象、キーの一覧、次の番号を置く
    pub(crate) fn for_in_prepare(&mut self, v: Value, regs: *mut Value) -> R<()> {
        let o = self.to_object(v)?;
        let keys = self.for_in_keys(o)?;
        for (i, v) in [o, keys, Value::smi(0)].into_iter().enumerate() {
            unsafe { *regs.add(i) = v };
        }
        Ok(())
    }

    /// for-in の次のキー
    pub(crate) fn for_in_next(&mut self, regs: *mut Value) -> R<Option<Value>> {
        let (o, keys, at) = unsafe { (*regs, *regs.add(1), &mut *regs.add(2)) };
        // 一覧を作ったときの形のままなら、どのキーも o 自身に残っている
        let s = self.shape_of(o);
        let e = &self.for_in_cache[Self::for_in_slot(s)];
        let kept = e.shape == s.0 && e.keys == keys;
        for i in at.as_smi() as u32..self.array_len(keys) {
            *at = Value::smi(i as i32 + 1);
            let k = self.array_get(keys, i);
            if kept {
                return Ok(Some(k));
            }
            // 途中で消されたキーは飛ばす
            let key = self.to_key(k)?;
            if self.has_property(o, key)? {
                return Ok(Some(k));
            }
        }
        Ok(None)
    }

    /// for_in_next のうち、一覧を作ったときの形のままで、次のキーがある場合だけ
    #[inline(always)]
    pub(crate) fn fast_for_in_next(&mut self, regs: *mut Value) -> Option<Value> {
        let (o, keys, at) = unsafe { (*regs, *regs.add(1), &mut *regs.add(2)) };
        let s = self.shape_of(o);
        let e = &self.for_in_cache[Self::for_in_slot(s)];
        let i = at.as_smi();
        if e.shape != s.0 || e.keys != keys || i as u32 >= self.array_len(keys) {
            return None;
        }
        *at = Value::smi(i + 1);
        Some(self.array_get(keys, i as u32))
    }

    /// o のキーが形だけで決まるなら、一覧を使い回す
    fn for_in_keys(&mut self, o: Value) -> R<Value> {
        let s = self.shape_of(o);
        let slot = Self::for_in_slot(s);
        let e = self.for_in_cache[slot];
        if e.shape == s.0 && self.for_in_protos(o, false) == Some(e.protos) {
            return Ok(e.keys);
        }
        let keys = self.collect_for_in_keys(o)?;
        // Proxy などは集める途中で JS が動いて、形が変わっていることもある
        if self.shape_of(o) == s {
            if let Some(protos) = self.for_in_protos(o, true) {
                self.for_in_cache[slot] = ForInKeys { shape: s.0, keys, protos };
            }
        }
        Ok(keys)
    }

    /// o の for-in のキーが o の形だけで決まるなら、プロトタイプの形の並び（足りない所は 0）。
    /// check なら、プロトタイプに列挙できるキーがないことも確かめる（形が同じなら変わらないので、覚えるときだけでよい）
    fn for_in_protos(&self, o: Value, check: bool) -> Option<[u32; FOR_IN_PROTOS]> {
        let mut protos = [0; FOR_IN_PROTOS];
        let mut cur = o;
        for i in 0.. {
            let s = self.shape_of(cur);
            let plain = matches!(self.obj_kind(cur), ObjKind::Plain | ObjKind::Array | ObjKind::Function | ObjKind::Native | ObjKind::Error | ObjKind::Host);
            if !plain || shape::flags(&self.heap, s) & (shape::DICT | shape::EXOTIC) != 0 {
                return None;
            }
            let elems = self.elems(cur);
            if elems.0 != 0 && (self.heap.flags(elems) & crate::object::ELEM_DICT != 0 || self.array_len(elems) != 0) {
                return None;
            }
            if i > 0 {
                *protos.get_mut(i - 1)? = s.0;
                if check && shape::has_enumerable(&self.heap, s) {
                    return None;
                }
            }
            cur = shape::proto(&self.heap, s);
            if cur == Value::NULL {
                break;
            }
        }
        Some(protos)
    }

    fn collect_for_in_keys(&mut self, o: Value) -> R<Value> {
        let out = self.new_array(0);
        let n = self.roots.len();
        self.roots.push(out);
        let mut cur = o;
        let mut seen: alloc::collections::BTreeSet<u32> = alloc::collections::BTreeSet::new();
        let mut visited: Vec<Value> = Vec::new();
        while cur != Value::NULL {
            let keys = self.own_keys(cur)?;
            self.roots.push(keys);
            let len = self.array_len(keys);
            for i in 0..len {
                let k = self.array_get(keys, i);
                if self.is_symbol(k) {
                    continue;
                }
                let ks = self.key_to_string(k);
                let ks = self.intern(ks);
                if !seen.insert(ks.0) {
                    continue;
                }
                visited.push(ks);
                let Some(d) = self.get_own_property(cur, k)? else { continue };
                if d.enumerable == Some(true) {
                    self.array_push(out, ks);
                }
            }
            cur = self.get_prototype_of(cur)?;
        }
        let r = self.elems(out);
        let len = self.array_length(out);
        let res = self.alloc_array(len as usize);
        for i in 0..len {
            let v = if r.0 == 0 { Value::UNDEFINED } else { self.array_get(r, i) };
            self.array_set(res, i, v);
        }
        self.roots.truncate(n);
        Ok(res)
    }

    fn copy_data_properties(&mut self, target: Value, source: Value, excluded: Value) -> R<()> {
        if source.is_nullish() {
            return Ok(());
        }
        let from = self.to_object(source)?;
        let keys = self.own_keys(from)?;
        let n = self.roots.len();
        self.roots.push(keys);
        self.roots.push(from);
        let len = self.array_len(keys);
        let ex: Vec<Value> = if excluded.0 != 0 { self.array_values(excluded) } else { Vec::new() };
        for i in 0..len {
            let k = self.array_get(keys, i);
            if ex.iter().any(|&e| e == k) {
                continue;
            }
            if self.is_private_symbol(k) {
                continue;
            }
            if let Some(d) = self.get_own_property(from, k)? {
                if d.enumerable == Some(true) {
                    let v = self.get(from, k, from)?;
                    self.create_data_property_or_throw(target, k, v)?;
                }
            }
        }
        self.roots.truncate(n);
        Ok(())
    }

    // ---- クラス ----

    fn create_class(&mut self, ctor: Value, sup: Value) -> R<Value> {
        let (proto_parent, ctor_parent) = if sup == Value::HOLE {
            (self.intr.object_proto, self.intr.function_proto)
        } else if sup == Value::NULL {
            (Value::NULL, self.intr.function_proto)
        } else {
            if !self.is_constructor(sup) {
                return Err(self.type_error("Class extends value is not a constructor or null"));
            }
            let key = self.atoms.prototype;
            let pp = self.get(sup, key, sup)?;
            if pp != Value::NULL && !self.heap_is_object(pp) {
                return Err(self.type_error("Class extends value does not have valid prototype property"));
            }
            (pp, sup)
        };
        let proto = self.new_plain_with(proto_parent, 4);
        self.mark_prototype(proto);
        self.roots.push(proto);
        if ctor_parent != self.intr.function_proto {
            // 親クラスごとの形に付け替える（辞書にしない）
            let key = (ctor_parent.0, ObjKind::Function as u8, 253u8);
            let s = match self.root_shapes.get(&key) {
                Some(&s) => s,
                None => {
                    let s = crate::builtins::function_shape(
                        self,
                        ObjKind::Function,
                        ctor_parent,
                        shape::CALLABLE | shape::CONSTRUCTOR,
                        Some(0),
                    );
                    self.root_shapes.insert(key, s);
                    self.mark_prototype(ctor_parent);
                    s
                }
            };
            self.heap.wv(ctor.off(), s);
        }
        self.roots.pop();
        // prototype（class_ctor_shape で書き込めない属性）のスロットに直接書く
        let pk = self.atoms.prototype;
        if let Some((crate::object::Loc::Field(off), _)) = self.find_own(ctor, pk) {
            self.heap.wv(off, proto);
        } else {
            self.define_own(ctor, pk, crate::object::Desc::data(proto, 0))?;
        }
        let ck = self.atoms.constructor;
        self.put(proto, ck, ctor, shape::WRITABLE | shape::CONFIGURABLE);
        self.set_fixed(ctor, 2, proto);
        Ok(proto)
    }

    fn set_function_name(&mut self, f: Value, key: Value, prefix: u8) {
        if self.obj_kind(f) != ObjKind::Function {
            return;
        }
        let name = if self.is_symbol(key) {
            let d = self.heap.rv(key.off() + 4);
            if d == Value::UNDEFINED {
                self.atoms.empty
            } else {
                let lb = self.new_str("[");
                let rb = self.new_str("]");
                let t = self.concat(lb, d);
                self.concat(t, rb)
            }
        } else {
            self.key_to_string(key)
        };
        let name = match prefix {
            1 => {
                let p = self.new_str("get ");
                self.concat(p, name)
            }
            2 => {
                let p = self.new_str("set ");
                self.concat(p, name)
            }
            _ => name,
        };
        let name = self.intern(name);
        let c = self.fixed(f, 0);
        if self.code_name(c).0 == 0 {
            self.set_code_name(c, name);
        } else {
            // 同じコードを共有する他の関数に影響しないよう、名前は辞書に持たせる
            let nk = self.atoms.name;
            let _ = self.define_own(f, nk, crate::object::Desc::data(name, shape::CONFIGURABLE));
        }
    }

    // ---- 私的な名前 ----

    pub fn new_private_symbol(&mut self, name: Value) -> Value {
        let s = self.new_symbol(name);
        self.heap.set_flags(s, PRIVATE_SYMBOL);
        s
    }

    pub fn is_private_symbol(&self, v: Value) -> bool {
        self.is_symbol(v) && self.heap.flags(v) & PRIVATE_SYMBOL != 0
    }

    pub(crate) fn private_has(&mut self, obj: Value, key: Value) -> bool {
        self.heap_is_object(obj) && self.find_own(obj, key).is_some()
    }

    fn private_name_text(&mut self, key: Value) -> alloc::string::String {
        let d = self.heap.rv(key.off() + 4);
        self.to_rust(d)
    }

    pub(crate) fn private_get(&mut self, obj: Value, key: Value) -> R<Value> {
        if self.heap_is_object(obj) {
            if let Some((loc, attrs)) = self.find_own(obj, key) {
                let v = self.read_loc(obj, key, loc);
                if attrs & shape::ACCESSOR == 0 {
                    return Ok(v);
                }
                let g = self.heap.rv(v.off() + 4);
                if g == Value::UNDEFINED {
                    let d = self.private_name_text(key);
                    return Err(self.type_error(&alloc::format!("'{}' was defined without a getter", d)));
                }
                return self.call(g, obj, &[]);
            }
        }
        let d = self.private_name_text(key);
        Err(self.type_error(&alloc::format!(
            "Cannot read private member {} from an object whose class did not declare it",
            d
        )))
    }

    pub(crate) fn private_set(&mut self, obj: Value, key: Value, v: Value, define: bool) -> R<()> {
        if define {
            return self.private_add(obj, key, v, shape::WRITABLE);
        }
        if self.heap_is_object(obj) {
            if let Some((loc, attrs)) = self.find_own(obj, key) {
                if attrs & shape::ACCESSOR != 0 {
                    let acc = self.read_loc(obj, key, loc);
                    let setter = self.heap.rv(acc.off() + 8);
                    if setter == Value::UNDEFINED {
                        let d = self.private_name_text(key);
                        return Err(self.type_error(&alloc::format!("'{}' was defined without a setter", d)));
                    }
                    self.call(setter, obj, &[v])?;
                    return Ok(());
                }
                if attrs & shape::WRITABLE == 0 {
                    return Err(self.type_error("Private method is not writable"));
                }
                self.write_own(obj, key, loc, v)?;
                return Ok(());
            }
        }
        let d = self.private_name_text(key);
        Err(self.type_error(&alloc::format!(
            "Cannot write private member {} to an object whose class did not declare it",
            d
        )))
    }

    // ---- await と yield* ----

    /// await: 値を Promise にして、決まったら g を再開する
    fn await_value(&mut self, g: Value, v: Value) -> R<()> {
        crate::builtins::promise::await_value(self, g, v)
    }

    /// yield* の 1 歩。終われば Some(値)
    fn yield_star_step(&mut self, st: usize) -> R<Option<Value>> {
        let (it, next, received, mode) = (self.stack[st], self.stack[st + 1], self.stack[st + 2], self.stack[st + 3]);
        let mode = mode.as_smi() as u8;
        let res = match mode {
            RESUME_NEXT => self.call(next, it, &[received])?,
            RESUME_THROW => {
                let tk = self.atoms.throw_;
                let m = self.get(it, tk, it)?;
                if m.is_nullish() {
                    self.iterator_close(it)?;
                    return Err(self.type_error("The iterator does not provide a 'throw' method"));
                }
                self.call(m, it, &[received])?
            }
            _ => {
                let rk = self.atoms.return_;
                let m = self.get(it, rk, it)?;
                if m.is_nullish() {
                    self.returning_now = true;
                    return Ok(Some(received));
                }
                let r = self.call(m, it, &[received])?;
                if !self.heap_is_object(r) {
                    return Err(self.type_error("Iterator result is not an object"));
                }
                let dk = self.atoms.done;
                let done = self.get(r, dk, r)?;
                if self.to_boolean(done) {
                    let vk = self.atoms.value;
                    let v = self.get(r, vk, r)?;
                    self.returning_now = true;
                    return Ok(Some(v));
                }
                self.yield_star_result = r;
                return Ok(None);
            }
        };
        if !self.heap_is_object(res) {
            return Err(self.type_error("Iterator result is not an object"));
        }
        let dk = self.atoms.done;
        let done = self.get(res, dk, res)?;
        if self.to_boolean(done) {
            let vk = self.atoms.value;
            return Ok(Some(self.get(res, vk, res)?));
        }
        self.yield_star_result = res;
        Ok(None)
    }

    /// async の yield* の 1 歩目。await する値を返す。
    /// st+3 は再開の種類（0 next、1 throw、2 return）に加えて、await 待ちの途中を表す 5〜8 を取る
    fn yield_star_call(&mut self, st: usize) -> R<Value> {
        let (it, next, received) = (self.stack[st], self.stack[st + 1], self.stack[st + 2]);
        let mode = self.stack[st + 3].as_smi() as u8;
        match mode {
            RESUME_NEXT => self.call(next, it, &[received]),
            RESUME_THROW => {
                let tk = self.atoms.throw_;
                let m = self.get(it, tk, it)?;
                if !m.is_nullish() {
                    return self.call(m, it, &[received]);
                }
                // throw がない: 反復子を閉じて TypeError
                let rk = self.atoms.return_;
                let m = self.get(it, rk, it)?;
                if m.is_nullish() {
                    return Err(self.type_error("The iterator does not provide a 'throw' method"));
                }
                self.stack[st + 3] = Value::smi(STAR_CLOSE);
                self.call(m, it, &[])
            }
            // return の値を先に await する（AsyncGeneratorYield）
            RESUME_RETURN => {
                self.stack[st + 3] = Value::smi(STAR_AWAIT_RETURN);
                Ok(received)
            }
            _ => {
                let rk = self.atoms.return_;
                let m = self.get(it, rk, it)?;
                if m.is_nullish() {
                    self.stack[st + 3] = Value::smi(STAR_RETURN_VALUE);
                    return Ok(received);
                }
                self.stack[st + 3] = Value::smi(STAR_RETURN as i32);
                self.call(m, it, &[received])
            }
        }
    }

    /// async の yield* の 2 歩目。res は await した結果
    fn yield_star_check(&mut self, st: usize, res: Value) -> R<StarStep> {
        let mode = self.stack[st + 3].as_smi();
        match mode {
            STAR_AWAIT_RETURN => {
                self.stack[st + 2] = res;
                self.stack[st + 3] = Value::smi(STAR_RETURN_NEXT);
                return Ok(StarStep::Again);
            }
            STAR_RETURN_VALUE => {
                self.returning_now = true;
                return Ok(StarStep::Done(res));
            }
            _ => {}
        }
        if !self.heap_is_object(res) {
            return Err(self.type_error("Iterator result is not an object"));
        }
        if mode == STAR_CLOSE {
            return Err(self.type_error("The iterator does not provide a 'throw' method"));
        }
        let dk = self.atoms.done;
        let done = self.get(res, dk, res)?;
        let vk = self.atoms.value;
        let v = self.get(res, vk, res)?;
        if self.to_boolean(done) {
            self.returning_now = mode == STAR_RETURN;
            return Ok(StarStep::Done(v));
        }
        Ok(StarStep::Yield(v))
    }

    // ---- ジョブ ----

    /// マイクロタスクをすべて実行する。途中で打ち切られたら、残りは次に呼ばれたときに実行する
    pub fn run_jobs(&mut self) {
        self.note_stack();
        self.aborting &= self.entered > 0 || self.stopped();
        while !self.aborting && let Some(job) = self.jobs.pop_front() {
            self.entered += 1;
            let base = self.roots.len();
            self.roots.extend_from_slice(&job.roots());
            if self.multi_realm {
                let realm = self.job_realm(&job);
                self.with_realm(realm, |vm| vm.run_job(job));
            } else {
                self.run_job(job);
            }
            self.roots.truncate(base);
            self.entered -= 1;
            if self.imports.iter().any(|i| !i.taken) {
                let mut realms: Vec<u32> = self.imports.iter().filter(|i| !i.taken).map(|i| i.realm).collect();
                realms.dedup();
                for realm in realms {
                    self.with_realm(realm, |vm| vm.with_host(|vm, h| h.imports_pending(vm)));
                }
            }
        }
    }

    /// ジョブを動かす Realm（reject と例外を知らせる先）。async 関数の続きと Call は関数の、反応は then を呼んだ所の Realm
    fn job_realm(&mut self, job: &Job) -> u32 {
        let f = match *job {
            Job::Call { f, .. } => f,
            Job::Reaction { reaction, .. } => {
                let genr = self.array_get(reaction, 5);
                if genr.0 != 0 {
                    let code = self.array_get(self.fixed(genr, 1), 0);
                    return self.code_realm(code);
                }
                self.array_get(reaction, 6)
            }
        };
        self.function_realm(f).unwrap_or(self.realm)
    }

    /// job の中のものは、呼ぶ側が roots に積む
    fn run_job(&mut self, job: Job) {
        match job {
            Job::Reaction { reaction, arg, rejected } => crate::builtins::promise::run_reaction(self, reaction, arg, rejected),
            Job::Call { f, this, args, argc } => {
                if let Err(e) = self.call(f, this, &args[..argc as usize])
                    && !Self::is_abort(e)
                {
                    // thenable の then が投げたら、その Promise を拒否する（reject が渡されている Job）
                    if args[1] == Value::UNDEFINED || self.call(args[1], Value::UNDEFINED, &[e]).is_err() {
                        self.report_uncaught(e);
                    }
                }
            }
        }
    }

    /// 処理されないまま reject された Promise の知らせを受け取る（マイクロタスクを回し終えたあとに呼ぶ）
    pub fn take_rejections(&mut self) -> Vec<(Value, Value, bool)> {
        let owner = self.owner();
        let (own, rest) = core::mem::take(&mut self.rejections).into_iter().partition(|r| self.realm_info[r.realm as usize].owner == owner);
        self.rejections = rest;
        let own: Vec<crate::vm::Rejection> = own;
        own.into_iter().map(|r| (r.promise, r.reason, r.handled)).collect()
    }

    /// 受け手のない例外を、今の Realm の Host と user を持つ Realm に知らせる
    pub fn report_uncaught(&mut self, e: Value) {
        if Self::is_abort(e) {
            return;
        }
        if let Some(hook) = self.error_hook.take() {
            let owner = self.owner();
            let handled = self.with_realm(owner, |vm| hook(vm, e));
            self.error_hook = Some(hook);
            if handled {
                return;
            }
        }
        let msg = self.error_text(e);
        self.with_host(|_, h| h.uncaught(&msg));
    }
}

pub const PRIVATE_SYMBOL: u32 = 1;

pub const GEN_SUSPENDED_START: i32 = 0;
pub const GEN_SUSPENDED_YIELD: i32 = 1;
pub const GEN_EXECUTING: i32 = 2;
pub const GEN_COMPLETED: i32 = 3;
pub const GEN_AWAITING: i32 = 4;
const SAVED_META: u32 = 8;
