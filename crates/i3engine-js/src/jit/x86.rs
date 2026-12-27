//! 32 ビットの x86 の機械語の書き方。Pentium III で動かすため、SSE2 を使わず、小数は x87 で計算する。
//!
//! レジスタが少ないので、Vm・ヒープ・IC の番地は機械語に書き込み、Ctx は機械のスタックに写しておく。

use super::*;
use core::arch::x86::__cpuid;

pub(super) const HEAP: u8 = 12;
pub(super) const CTX: u8 = 13;
pub(super) const ICS: u8 = 14;
pub(super) const VM: u8 = 15;
/// 番地だけの場所
const ABS: u8 = 16;

// 機械のスタックの並び。esp + 0 から、小数の受け渡し（8 バイト）、4 つの値、Ctx
const CTX_AT: usize = 24;
const NUM: M = M(CTX, None, 0 - CTX_AT as i32);
const NUM_HIGH: M = M(CTX, None, 4 - CTX_AT as i32);
pub(super) const RET_AT: M = M(CTX, None, 8 - CTX_AT as i32);
const SLOW: M = M(CTX, None, 12 - CTX_AT as i32);
const PC: M = M(CTX, None, 16 - CTX_AT as i32);
const ARG4: M = M(CTX, None, 20 - CTX_AT as i32);
const FRAME: usize = CTX_AT + size_of::<Ctx>();
// 入口で 4 つのレジスタを積んだ後にこれだけ取ると、esp は 16 の倍数 + 8 になる
const _: () = assert!(FRAME % 16 == 4 && size_of::<Ctx>() % 4 == 0);

/// fucomip・cmov があり、小数の計算の精度が f64 と同じ
pub(super) fn supported() -> bool {
    let mut control = 0u16;
    unsafe { core::arch::asm!("fnstcw [{}]", in(reg) &mut control) };
    // edx の 0 は x87、15 は cmov と fucomip
    __cpuid(1).edx & 0x8001 == 0x8001 && control >> 8 & 3 == 2
}

/// 共通のもののほかに、機械語から呼ぶ Rust の関数
pub(super) const HELPERS: [fn() -> usize; 1] = [|| h_int as *const () as usize];

extern "C" fn h_int(cx: &mut Ctx, v: Value) -> i32 {
    crate::convert::f64_to_int32(unsafe { &*cx.vm }.heap.rf64(v.off() + 8))
}

pub(super) struct Env {
    heap: u32,
    vm: u32,
    ics: u32,
    /// 領域の先頭の番地
    base: u32,
    /// 番地を書く所
    addrs: Vec<(usize, Label)>,
    /// 入口の後に積んだバイト数
    depth: i32,
}

impl Env {
    pub fn new(vm: &Vm, base: usize) -> Env {
        Env { heap: vm.heap.ptr(0) as u32, vm: vm as *const Vm as u32, ics: 0, base: base as u32, addrs: Vec::new(), depth: 0 }
    }
    pub fn with_ics(mut self, code: &Code) -> Env {
        self.ics = code.ics.as_ptr() as u32;
        self
    }
    /// 機械語を縮めたとき
    pub fn moved(&mut self, to: &dyn Fn(u32) -> u32) {
        for (i, _) in &mut self.addrs {
            *i = to(*i as u32) as usize;
        }
    }
}

#[inline(always)]
pub(super) unsafe fn enter(entry: usize, cx: &mut Ctx, to: *const u8) {
    let f: extern "C" fn(*mut Ctx, *const u8) = unsafe { core::mem::transmute(entry) };
    f(cx, to);
}

impl Asm {
    /// 領域の先頭から at バイト目に置く機械語を仕上げる
    pub(super) fn finish(&mut self, at: u32) -> Vec<u8> {
        // 領域の先頭からの位置
        let place = |to: u32| {
            debug_assert!(to != u32::MAX);
            if to & OUTSIDE != 0 { to & !OUTSIDE } else { at + to }
        };
        for Fix { at: i, to, .. } in core::mem::take(&mut self.fixes) {
            let to = place(self.labels[to]) as i32 - (at as i32 + i as i32 + 4);
            self.buf[i..i + 4].copy_from_slice(&to.to_le_bytes());
        }
        for (i, l) in core::mem::take(&mut self.env.addrs) {
            let to = self.env.base + place(self.labels[l]);
            self.buf[i..i + 4].copy_from_slice(&to.to_le_bytes());
        }
        core::mem::take(&mut self.buf)
    }

    /// レジスタとメモリの命令。op は 0x0F を含めてよい。w は 64 ビット版のためのもの
    pub(super) fn m(&mut self, pre: u8, _w: bool, op: &[u8], r: u8, m: M) {
        if pre != 0 {
            self.b(&[pre]);
        }
        self.b(op);
        let r = r << 3;
        let fixed = |a: u32| (ABS, a.wrapping_add(m.2 as u32) as i32);
        let (base, disp) = match m.0 {
            HEAP => fixed(self.env.heap),
            VM => fixed(self.env.vm),
            ICS => fixed(self.env.ics),
            ABS => fixed(0),
            CTX => (4, m.2 + CTX_AT as i32 + self.env.depth),
            b => (b, m.2),
        };
        debug_assert!(base != CTX && r < 64 && m.1.is_none_or(|(i, _)| i < 8));
        let (md, small) = match base {
            ABS => (0, false),
            _ if (-128..128).contains(&disp) => (0x40, true),
            _ => (0x80, false),
        };
        match (m.1, base) {
            (Some((i, 0)), ABS) => self.b(&[0x80 | r | i]),
            (Some((i, s)), ABS) => self.b(&[r | 4, s << 6 | i << 3 | 5]),
            (None, ABS) => self.b(&[r | 5]),
            (Some((i, s)), b) => self.b(&[md | r | 4, s << 6 | i << 3 | b]),
            (None, 4) => self.b(&[md | r | 4, 0x24]),
            (None, b) => self.b(&[md | r | b]),
        }
        if small { self.b(&[disp as u8]) } else { self.i32(disp) }
    }

    /// レジスタどうしの命令
    pub(super) fn r(&mut self, pre: u8, _w: bool, op: &[u8], r: u8, rm: u8) {
        debug_assert!(r < 8 && rm < 8);
        if pre != 0 {
            self.b(&[pre]);
        }
        self.b(op);
        self.b(&[0xc0 | r << 3 | rm]);
    }

    pub(super) fn imm(&mut self, d: u8, v: u32) {
        self.b(&[0xb8 | d]);
        self.i32(v as i32);
    }
    pub(super) fn peek(&mut self, d: u8, at: *const u8) {
        self.load(d, M(ABS, None, at as i32));
    }
    pub(super) fn addr(&mut self, d: u8, at: *const u8) {
        self.imm(d, at as u32);
    }
    /// ラベルの番地
    pub(super) fn lea(&mut self, d: u8, l: Label) {
        self.b(&[0xb8 | d]);
        self.env.addrs.push((self.buf.len(), l));
        self.i32(0);
    }
    /// d にヒープの先頭の番地を足す
    pub(super) fn add_heap(&mut self, d: u8) {
        let heap = self.env.heap;
        self.r(0, false, &[0x81], 0, d);
        self.i32(heap as i32);
    }
    /// Rust の関数に渡す最後の引数。定数だけ
    pub(super) fn arg4(&mut self, at: &Value) {
        self.konst(DI, at);
        self.store(ARG4, DI);
    }
    /// call_stub に渡す番地
    pub(super) fn returns(&mut self, ret: Label, slow: Label) {
        for (m, l) in [(RET_AT, ret), (SLOW, slow)] {
            self.store_imm(m, 0);
            self.env.addrs.push((self.buf.len() - 4, l));
        }
    }

    /// esp を n バイト下げる（負なら戻す）
    fn grow(&mut self, n: i32) {
        self.r(0, false, &[0x83], 5, 4);
        self.b(&[n as u8]);
        self.env.depth += n;
    }

    pub(super) fn call(&mut self, f: usize) {
        // eax = Ctx
        self.m(0, false, &[0x8d], AX, ctx(0));
        let l = self.helpers.iter().find(|h| h.0 == f).unwrap().1;
        self.call_label(l);
    }
    /// 共通の機械語の始め。スタックを 16 の倍数に合わせる
    pub(super) fn open(&mut self) {
        self.env.depth = 4;
        self.grow(12);
    }
    pub(super) fn close(&mut self) {
        self.grow(-12);
    }
    pub(super) fn ret(&mut self) {
        self.b(&[0xc3]);
        self.env.depth = 0;
    }
    /// 呼んだ所に戻らずに続ける
    pub(super) fn leave_stub(&mut self) {
        self.env.depth = 16;
        self.grow(-16);
    }
    /// Rust の関数 f を呼ぶ機械語。引数は eax（Ctx）、esi、edx、ecx、ARG4
    pub(super) fn helper(&mut self, f: usize) {
        self.m(0, false, &[0xff], 6, M(AX, None, ARG4.2));
        for r in [CX, DX, SI, AX] {
            self.b(&[0x50 | r]);
        }
        self.imm(AX, f as u32);
        self.b(&[0xff, 0xd0]);
        self.b(&[0x83, 0xc4, 20, 0xc3]);
    }

    /// x87 の、メモリとの命令
    fn fm(&mut self, op: u8, n: u8, m: M) {
        self.m(0, false, &[op], n, m);
    }
    /// 数だと分かっている v を st0 に積む
    fn fload(&mut self, v: u8) {
        let (r, done) = (self.label(), self.label());
        self.test1(v);
        self.jcc(NE, r);
        self.mov(CX, v);
        self.shift(7, CX, 1);
        self.store(NUM, CX);
        self.fm(0xdb, 0, NUM);
        self.jmp(done);
        self.bind(r);
        self.fm(0xdd, 0, cell(v, 8));
        self.bind(done);
    }
}

impl Jit {
    /// 入口: esp + 4 = Ctx、esp + 8 = 飛び先
    pub(super) fn entry(&mut self) {
        let a = &mut self.a;
        for r in [ACC, REGS, SI, DI] {
            a.b(&[0x50 | r]);
        }
        a.b(&[0x83, 0xec, FRAME as u8]);
        let arg = |n: i32| M(CTX, None, (FRAME - CTX_AT) as i32 + 16 + 4 * n);
        a.load(AX, arg(1));
        for o in (0..size_of::<Ctx>()).step_by(4) {
            a.load(CX, M(AX, None, o as i32));
            a.store(ctx(o), CX);
        }
        a.load(REGS, ctx(offset_of!(Ctx, regs)));
        a.load(ACC, ctx(offset_of!(Ctx, acc)));
        a.m(0, false, &[0xff], 4, arg(2));
    }

    /// インタプリタに戻る。eax は続きの pc
    pub(super) fn leave(&mut self) {
        let a = &mut self.a;
        a.store(ctx(offset_of!(Ctx, pc)), AX);
        a.store(ctx(offset_of!(Ctx, acc)), ACC);
        a.load(AX, M(CTX, None, (FRAME - CTX_AT) as i32 + 20));
        for o in [offset_of!(Ctx, acc), offset_of!(Ctx, pc), offset_of!(Ctx, env), offset_of!(Ctx, ctx_depth), offset_of!(Ctx, threw), offset_of!(Ctx, error)] {
            a.load(CX, ctx(o));
            a.store(M(AX, None, o as i32), CX);
        }
        a.b(&[0x83, 0xc4, FRAME as u8, 0x5f, 0x5e, 0x5d, 0x5b, 0xc3]);
    }

    /// v が数でなければ exit へ
    fn check(&mut self, v: u8, exit: Label) {
        let ok = self.a.label();
        self.a.test1(v);
        self.a.jcc(E, ok);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        self.a.bind(ok);
    }

    /// 左（eax）と右（acc）の数の計算。結果は st0
    pub(super) fn float_op(&mut self, op: Op, exit: Label) {
        self.check(AX, exit);
        self.check(ACC, exit);
        self.a.fload(AX);
        self.a.fload(ACC);
        self.a.b(&[
            0xde,
            match op {
                Op::Add => 0xc1,
                Op::Sub => 0xe9,
                Op::Mul => 0xc9,
                _ => 0xf9,
            },
        ]);
    }

    /// 比較。成り立つときの条件を返す
    pub(super) fn float_cmp(&mut self, op: Op, exit: Label) -> u8 {
        self.check(AX, exit);
        self.check(ACC, exit);
        // st0 が大きいかを見る
        let (x, y) = if matches!(op, Op::Lt | Op::Le) { (AX, ACC) } else { (ACC, AX) };
        self.a.fload(x);
        self.a.fload(y);
        // fucomip st0, st1 / fstp st0
        self.a.b(&[0xdf, 0xe9, 0xdd, 0xd8]);
        if matches!(op, Op::Lt | Op::Gt) { A } else { AE }
    }

    /// acc に 1 を足すか引く
    pub(super) fn float_step(&mut self, op: Op, exit: Label) {
        self.check(ACC, exit);
        self.a.fload(ACC);
        self.a.b(&[0xd9, 0xe8, 0xde, if op == Op::Inc { 0xc1 } else { 0xe9 }]);
    }

    pub(super) fn float_neg(&mut self, exit: Label) {
        self.check(ACC, exit);
        self.a.fload(ACC);
        self.a.b(&[0xd9, 0xe0]);
    }

    /// v を ToInt32 して d に（数だけ）。ecx・edx のうち d でないほうは残す
    pub(super) fn int(&mut self, v: u8, d: u8, exit: Label) {
        let (r, slow, done) = (self.a.label(), self.a.label(), self.a.label());
        self.a.test1(v);
        self.a.jcc(NE, r);
        self.a.mov(d, v);
        self.a.shift(7, d, 1);
        self.a.jmp(done);
        self.a.bind(r);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        // 64 ビットの整数にして、戻しても同じなら、その下位
        self.a.fm(0xdd, 0, cell(v, 8));
        self.a.b(&[0xd9, 0xc0]);
        self.a.fm(0xdf, 7, NUM);
        self.a.fm(0xdf, 5, NUM);
        self.a.b(&[0xdf, 0xe9, 0xdd, 0xd8]);
        self.a.jcc(NE, slow);
        self.a.jcc(P, slow);
        self.a.load(d, NUM);
        self.a.jmp(done);
        self.a.bind(slow);
        let other = if d == CX { DX } else { CX };
        self.a.mov(DI, other);
        self.a.mov(SI, v);
        self.a.call(h_int as *const () as usize);
        self.a.mov(d, AX);
        self.a.mov(other, DI);
        self.a.bind(done);
    }

    /// st0 を値にして acc に。fresh の側のセルは使い回す（左は eax、右は acc）
    pub(super) fn box_num(&mut self, fresh: u32) {
        let (cell_, zero, done) = (self.a.label(), self.a.label(), self.a.label());
        self.a.fm(0xdb, 2, NUM);
        self.a.fm(0xdb, 0, NUM);
        self.a.b(&[0xdf, 0xe9]);
        self.a.jcc(NE, cell_);
        self.a.jcc(P, cell_);
        self.a.load(CX, NUM);
        self.a.r(0, false, &[0x85], CX, CX);
        self.a.jcc(E, zero);
        self.a.alu(0, CX, CX);
        self.a.jcc(O, cell_);
        self.a.b(&[0xdd, 0xd8]);
        self.a.mov(ACC, CX);
        self.a.jmp(done);
        self.a.bind(zero);
        // -0 は f32 の符号で分かる
        self.a.fm(0xd9, 2, NUM);
        self.a.test_m_imm(NUM, 0x8000_0000);
        self.a.jcc(NE, cell_);
        self.a.b(&[0xdd, 0xd8]);
        self.a.r(0, false, &[0x33], ACC, ACC);
        self.a.jmp(done);
        self.a.bind(cell_);
        for (bit, r) in [(FRESH_LEFT, AX), (FRESH_RIGHT, ACC)] {
            if fresh & bit != 0 {
                let next = self.a.label();
                self.a.test1(r);
                self.a.jcc(E, next);
                self.a.fm(0xdd, 3, cell(r, 8));
                if r != ACC {
                    self.a.mov(ACC, r);
                }
                self.a.jmp(done);
                self.a.bind(next);
            }
        }
        self.new_cell();
        self.a.bind(done);
    }

    /// st0 を新しいセルに
    fn new_cell(&mut self) {
        self.stub(CELL);
    }

    pub(super) fn cell_stub(&mut self) {
        let (slow, starts) = (self.a.label(), self.starts as i32);
        let a = &mut self.a;
        a.env.depth = 4;
        let heap = |o: usize| vmf(offset_of!(Vm, heap) + o);
        a.cmp_m_imm(vmf(offset_of!(Vm, gc_stress)), 0);
        a.jcc(NE, slow);
        a.load(DI, heap(Heap::ALLOCATED));
        a.cmp_m(DI, heap(Heap::NEXT_GC));
        a.jcc(AE, slow);
        a.load(AX, heap(Heap::CUR));
        a.m(0, false, &[0x8d], SI, M(AX, None, 16));
        a.cmp_m(SI, heap(Heap::CUR_END));
        a.jcc(A, slow);
        a.store(heap(Heap::CUR), SI);
        a.alu_imm(0, DI, 16);
        a.store(heap(Heap::ALLOCATED), DI);
        // starts のビット。32 ビットずつ見る
        a.mov(CX, AX);
        a.shift(5, CX, 3);
        a.mov(DX, AX);
        a.shift(5, DX, 8);
        a.imm(DI, 1);
        a.r(0, false, &[0xd3], 4, DI);
        a.m(0, false, &[0x09], DI, M(ABS, Some((DX, 2)), starts));
        let at = |o: i32| M(HEAP, Some((AX, 0)), o);
        a.store_imm(at(0), header(Kind::Number, 0));
        a.store_imm(at(4), 0);
        a.fm(0xdd, 3, at(8));
        a.m(0, false, &[0x8d], ACC, M(AX, None, 1));
        a.b(&[0xc3]);
        a.bind(slow);
        // h_number(ctx, st0)。引数を esp + 0 から並べる
        a.grow(20);
        a.m(0, false, &[0x8d], AX, ctx(0));
        a.m(0, false, &[0x89], AX, M(CTX, None, -(CTX_AT as i32) - 24));
        a.fm(0xdd, 3, M(CTX, None, -(CTX_AT as i32) - 20));
        a.imm(AX, h_number as *const () as u32);
        a.b(&[0xff, 0xd0]);
        a.grow(-20);
        a.mov(ACC, AX);
        a.b(&[0xc3]);
        a.env.depth = 0;
    }

    /// ecx の i32 を acc に
    pub(super) fn box_int(&mut self) {
        let (big, done) = (self.a.label(), self.a.label());
        self.a.mov(DX, CX);
        self.a.alu(0, DX, DX);
        self.a.jcc(O, big);
        self.a.mov(ACC, DX);
        self.a.jmp(done);
        self.a.bind(big);
        self.a.store(NUM, CX);
        self.a.fm(0xdb, 0, NUM);
        self.new_cell();
        self.a.bind(done);
    }

    /// ecx の u32 を acc に
    pub(super) fn box_u32(&mut self) {
        self.a.store(NUM, CX);
        self.a.store_imm(NUM_HIGH, 0);
        self.a.fm(0xdf, 5, NUM);
        self.new_cell();
    }

    /// IC の番地は、機械語に書いてある
    pub(super) fn set_ics(&mut self, _: &Code) {}

    /// 機械語どうしの呼び出し。
    /// eax 関数、edx this、esi 引数の先頭、edi 引数の数、ecx 戻る pc、RET 戻る番地、SLOW ここで済まないときの番地
    pub(super) fn call_stub(&mut self) {
        let a = &mut self.a;
        let (slow, ok, global) = (a.label(), a.label(), a.label());
        let stack = |o: usize| vmf(offset_of!(Vm, stack) + o);
        let frames = |o: usize| vmf(offset_of!(Vm, frames) + o);
        let (ptr, len, cap) = (offset_of!(Pile<Value>, ptr), offset_of!(Pile<Value>, len), offset_of!(Pile<Value>, cap));
        // ecx = Info、ebp = Code のセル
        let info = |o: usize| M(CX, None, o as i32);
        a.store(PC, CX);
        a.test1(AX);
        a.jcc(E, slow);
        a.load(CX, cell(AX, 0));
        a.test1(CX);
        a.jcc(E, slow);
        a.cmp8_m_imm(cell(CX, 24), ObjKind::Function as u8);
        a.jcc(NE, slow);
        a.load(REGS, cell(AX, shape::fixed_offset(0)));
        a.load(CX, cell(REGS, 4));
        a.r(0, false, &[0x85], CX, CX);
        a.jcc(S, slow);
        a.shift(4, CX, INFO_SHIFT);
        a.add64(CX, vmf(offset_of!(Vm, infos) + offset_of!(Pile<Info>, ptr)));
        a.cmp_m_imm(info(offset_of!(Info, entry)), 0);
        a.jcc(E, slow);
        a.load(ACC, info(offset_of!(Info, realm)));
        a.cmp_m(ACC, vmf(offset_of!(Vm, realm)));
        a.jcc(NE, slow);
        a.cmp_m_imm(vmf(offset_of!(Vm, pulse)), 0);
        a.jcc(LE, slow);
        a.cmp_m(DI, info(offset_of!(Info, nparams)));
        a.jcc(A, slow);
        a.cmp_m_imm(info(offset_of!(Info, sloppy)), 0);
        a.jcc(E, ok);
        for v in [Value::UNDEFINED, Value::NULL] {
            a.alu_imm(7, DX, v.0 as i32);
            a.jcc(E, global);
        }
        a.test1(DX);
        a.jcc(E, slow);
        a.load(ACC, cell(DX, 0));
        a.test1(ACC);
        a.jcc(E, slow);
        a.jmp(ok);
        a.bind(global);
        a.load(DX, vmf(offset_of!(Vm, intr) + offset_of!(crate::vm::Intrinsics, global_this)));
        a.bind(ok);
        a.load(ACC, info(offset_of!(Info, nregs)));
        a.add64(ACC, stack(len));
        a.cmp_m(ACC, stack(cap));
        a.jcc(A, slow);
        a.load(ACC, frames(len));
        a.alu_imm(7, ACC, MAX_FRAMES as i32);
        a.jcc(AE, slow);

        a.m(0, false, &[0x83], 5, vmf(offset_of!(Vm, pulse)));
        a.b(&[1]);
        a.m(0, false, &[0xff], 0, frames(len));
        a.shift(4, ACC, FRAME_SHIFT);
        a.add64(ACC, frames(ptr));
        let f = |o: usize| M(ACC, None, o as i32);
        a.store(f(offset_of!(Frame, code)), REGS);
        // 呼ぶ側
        let caller = |o: usize| M(ACC, None, o as i32 - (1 << FRAME_SHIFT));
        a.load(REGS, PC);
        a.store(caller(offset_of!(Frame, pc)), REGS);
        a.load(REGS, ctx(offset_of!(Ctx, env)));
        a.store(caller(offset_of!(Frame, env)), REGS);
        a.load(REGS, ctx(offset_of!(Ctx, ctx_depth)));
        a.m(0x66, false, &[0x89], REGS, caller(offset_of!(Frame, ctx_depth)));
        // 呼ばれる側
        a.store(f(offset_of!(Frame, func)), AX);
        a.store(ctx(offset_of!(Ctx, func)), AX);
        a.store(f(offset_of!(Frame, argc)), DI);
        a.store(f(offset_of!(Frame, this)), DX);
        a.store(ctx(offset_of!(Ctx, this)), DX);
        a.load(REGS, cell(AX, shape::fixed_offset(1)));
        a.store(f(offset_of!(Frame, env)), REGS);
        a.store(ctx(offset_of!(Ctx, env)), REGS);
        a.load(REGS, RET_AT);
        a.store(f(offset_of!(Frame, ret)), REGS);
        a.load(REGS, vmf(offset_of!(Vm, realm)));
        a.m(0x66, false, &[0x89], REGS, f(offset_of!(Frame, caller_realm)));
        a.r(0, false, &[0x33], AX, AX);
        a.store(f(offset_of!(Frame, pc)), AX);
        a.store(f(offset_of!(Frame, genr)), AX);
        a.m(0x66, false, &[0x89], AX, f(offset_of!(Frame, ctx_depth)));
        a.m(0x66, false, &[0x89], AX, f(offset_of!(Frame, construct)));
        a.m(0, false, &[0x88], AX, f(offset_of!(Frame, resume_mode)));
        a.store(ctx(offset_of!(Ctx, ctx_depth)), AX);
        a.store_imm(info(offset_of!(Info, used)), 1);
        a.store_imm(f(offset_of!(Frame, new_target)), Value::UNDEFINED.0);
        a.store_imm(f(offset_of!(Frame, acc)), Value::UNDEFINED.0);
        a.load(AX, stack(len));
        a.store(f(offset_of!(Frame, base)), AX);
        // レジスタ: 引数を写し、残りを undefined に
        a.load(REGS, stack(ptr));
        a.m(0, false, &[0x8d], REGS, M(REGS, Some((AX, 2)), 0));
        a.store(ctx(offset_of!(Ctx, regs)), REGS);
        a.load(ACC, info(offset_of!(Info, nregs)));
        a.alu(0, AX, ACC);
        a.store(stack(len), AX);
        let (copy, copied, fill, filled) = (a.label(), a.label(), a.label(), a.label());
        a.r(0, false, &[0x33], AX, AX);
        a.r(0, false, &[0x85], DI, DI);
        a.jcc(E, copied);
        a.bind(copy);
        a.load(DX, M(SI, Some((AX, 2)), 0));
        a.store(M(REGS, Some((AX, 2)), 0), DX);
        a.alu_imm(0, AX, 1);
        a.alu(7, AX, DI);
        a.jcc(NE, copy);
        a.bind(copied);
        a.imm(DX, Value::UNDEFINED.0);
        a.bind(fill);
        a.alu(7, AX, ACC);
        a.jcc(AE, filled);
        a.store(M(REGS, Some((AX, 2)), 0), DX);
        a.alu_imm(0, AX, 1);
        a.jmp(fill);
        a.bind(filled);
        a.mov(ACC, DX);
        a.m(0, false, &[0xff], 4, info(offset_of!(Info, entry)));
        a.bind(slow);
        // 途中で使った整数を、GC が見る acc に残さない
        a.imm(ACC, Value::UNDEFINED.0);
        a.load(REGS, ctx(offset_of!(Ctx, regs)));
        a.m(0, false, &[0xff], 4, SLOW);
    }

    /// esi の pc の命令を Rust で実行する。済めば呼んだ所に戻り、そうでなければインタプリタに戻る
    pub(super) fn op_stub(&mut self) {
        let (ok, common) = (self.a.label(), self.stubs[COMMON]);
        let a = &mut self.a;
        a.env.depth = 4;
        // スタックを 16 の倍数に合わせる
        a.grow(12);
        a.store(ctx(offset_of!(Ctx, acc)), ACC);
        a.call(h_op as *const () as usize);
        a.grow(-12);
        a.load(ACC, ctx(offset_of!(Ctx, acc)));
        // test al, al
        a.b(&[0x84, 0xc0]);
        a.jcc(NE, ok);
        a.grow(-4);
        a.load(AX, ctx(offset_of!(Ctx, pc)));
        a.jmp(common);
        a.bind(ok);
        a.b(&[0xc3]);
    }

    pub(super) fn jump_loaded(&mut self) {
        self.a.load(REGS, ctx(offset_of!(Ctx, regs)));
        self.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        self.a.b(&[0xff, 0xe0]);
    }
}
