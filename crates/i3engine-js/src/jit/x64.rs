//! x86-64 の機械語の書き方

use super::*;

const R8: u8 = 8;
const R9: u8 = 9;
const R10: u8 = 10;
const R11: u8 = 11;
pub(super) const HEAP: u8 = 12;
pub(super) const CTX: u8 = 13;
pub(super) const ICS: u8 = 14;
pub(super) const VM: u8 = 15;
/// 呼び出しから戻る番地の控え
pub(super) const RET_AT: M = M(CTX, None, offset_of!(Ctx, ret) as i32);

pub(super) fn supported() -> bool {
    true
}

/// 共通のもののほかに、よく呼ぶ Rust の関数
pub(super) const HELPERS: [fn() -> usize; 0] = [];

/// 番地はレジスタに持つので、覚えておくものはない
pub(super) struct Env;

impl Env {
    pub fn new(_: &Vm, _: usize) -> Env {
        Env
    }
    pub fn with_ics(self, _: &Code) -> Env {
        self
    }
    pub fn moved(&mut self, _: &dyn Fn(u32) -> u32) {}
}

#[inline(always)]
pub(super) unsafe fn enter(entry: usize, cx: &mut Ctx, to: *const u8) {
    let f: extern "sysv64" fn(*mut Ctx, *const u8) = unsafe { core::mem::transmute(entry) };
    f(cx, to);
}

impl Asm {
    /// 領域の先頭から at バイト目に置く機械語を仕上げる
    pub(super) fn finish(&mut self, at: u32) -> Vec<u8> {
        for Fix { at: i, to, .. } in core::mem::take(&mut self.fixes) {
            let to = self.labels[to];
            debug_assert!(to != u32::MAX);
            let to = if to & OUTSIDE != 0 { (to & !OUTSIDE) as i32 - at as i32 } else { to as i32 };
            self.buf[i..i + 4].copy_from_slice(&(to - i as i32 - 4).to_le_bytes());
        }
        core::mem::take(&mut self.buf)
    }
    /// レジスタとメモリの命令。op は 0x0F を含めてよい
    pub(super) fn m(&mut self, pre: u8, w: bool, op: &[u8], r: u8, m: M) {
        if pre != 0 {
            self.b(&[pre]);
        }
        let (x, idx) = m.1.map_or((0, None), |(i, s)| (i >> 3, Some((i & 7, s))));
        let rex = 0x40 | (w as u8) << 3 | (r >> 3) << 2 | x << 1 | m.0 >> 3;
        if rex != 0x40 {
            self.b(&[rex]);
        }
        self.b(op);
        let small = (-128..128).contains(&m.2);
        let md = if small { 0x40 } else { 0x80 };
        match idx {
            Some((i, s)) => self.b(&[md | (r & 7) << 3 | 4, s << 6 | i << 3 | m.0 & 7]),
            None if m.0 & 7 == 4 => self.b(&[md | (r & 7) << 3 | 4, 0x24]),
            None => self.b(&[md | (r & 7) << 3 | m.0 & 7]),
        }
        if small { self.b(&[m.2 as u8]) } else { self.i32(m.2) }
    }
    /// レジスタどうしの命令
    pub(super) fn r(&mut self, pre: u8, w: bool, op: &[u8], r: u8, rm: u8) {
        if pre != 0 {
            self.b(&[pre]);
        }
        let rex = 0x40 | (w as u8) << 3 | (r >> 3) << 2 | rm >> 3;
        if rex != 0x40 {
            self.b(&[rex]);
        }
        self.b(op);
        self.b(&[0xc0 | (r & 7) << 3 | rm & 7]);
    }
    pub(super) fn imm(&mut self, d: u8, v: u32) {
        if d >= 8 {
            self.b(&[0x41]);
        }
        self.b(&[0xb8 | d & 7]);
        self.i32(v as i32);
    }
    pub(super) fn peek(&mut self, d: u8, at: *const u8) {
        self.b(&[0x48 | d >> 3, 0xb8 | d & 7]);
        self.b(&(at as u64).to_le_bytes());
        self.load(d, M(d, None, 0));
    }
    /// ラベルの番地
    pub(super) fn lea(&mut self, d: u8, l: Label) {
        self.b(&[0x48 | (d >> 3) << 2, 0x8d, (d & 7) << 3 | 5]);
        self.fixes.push(Fix { at: self.buf.len(), to: l, op: 0 });
        self.i32(0);
    }
    pub(super) fn call(&mut self, f: usize) {
        if let Some(&(_, l)) = self.helpers.iter().find(|h| h.0 == f) {
            return self.call_label(l);
        }
        // rdi = ctx、rax = 関数
        self.r(0, true, &[0x8b], DI, CTX);
        self.b(&[0x48, 0xb8]);
        self.b(&(f as u64).to_le_bytes());
        self.b(&[0xff, 0xd0]);
    }
    /// Rust の関数に渡す最後の引数。定数だけ
    pub(super) fn arg4(&mut self, at: &Value) {
        self.konst(R8, at);
    }
    pub(super) fn addr(&mut self, d: u8, at: *const u8) {
        self.b(&[0x48 | d >> 3, 0xb8 | d & 7]);
        self.b(&(at as u64).to_le_bytes());
    }
    /// d にヒープの先頭の番地を足す
    pub(super) fn add_heap(&mut self, d: u8) {
        self.r(0, true, &[0x03], d, HEAP);
    }
    /// call_stub に渡す番地
    pub(super) fn returns(&mut self, ret: Label, slow: Label) {
        self.lea(R11, ret);
        self.lea(R10, slow);
    }
    /// 共通の機械語の始め。スタックを 16 の倍数に合わせる
    pub(super) fn open(&mut self) {
        self.b(&[0x48, 0x83, 0xec, 8]);
    }
    pub(super) fn close(&mut self) {
        self.b(&[0x48, 0x83, 0xc4, 8]);
    }
    pub(super) fn ret(&mut self) {
        self.b(&[0xc3]);
    }
    /// 呼んだ所に戻らずに続ける
    pub(super) fn leave_stub(&mut self) {
        self.b(&[0x48, 0x83, 0xc4, 16]);
    }
    /// Rust の関数 f を呼ぶ機械語
    pub(super) fn helper(&mut self, f: usize) {
        self.r(0, true, &[0x8b], DI, CTX);
        self.addr(AX, f as *const u8);
        self.b(&[0xff, 0xe0]);
    }
}

impl Jit {
    /// 入口: rdi = Ctx、rsi = 飛び先
    pub(super) fn entry(&mut self) {
        let a = &mut self.a;
        a.b(&[0x53, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xec, 8]);
        a.r(0, true, &[0x8b], CTX, DI);
        a.load64(VM, ctx(offset_of!(Ctx, vm)));
        a.load64(HEAP, vmf(offset_of!(Vm, heap) + Heap::BASE));
        a.load64(REGS, ctx(offset_of!(Ctx, regs)));
        a.load64(ICS, ctx(offset_of!(Ctx, ics)));
        a.load(ACC, ctx(offset_of!(Ctx, acc)));
        a.b(&[0xff, 0xe6]);
    }

    /// インタプリタに戻る。eax は続きの pc
    pub(super) fn leave(&mut self) {
        let a = &mut self.a;
        a.store(ctx(offset_of!(Ctx, pc)), AX);
        a.store(ctx(offset_of!(Ctx, acc)), ACC);
        a.b(&[0x48, 0x83, 0xc4, 8, 0x41, 0x5f, 0x41, 0x5e, 0x41, 0x5d, 0x41, 0x5c, 0x5d, 0x5b, 0xc3]);
    }

    /// 左（eax）と右（acc）の数の計算
    pub(super) fn float_op(&mut self, op: Op, exit: Label) {
        self.num(AX, 0, CX, exit);
        self.num(ACC, 1, CX, exit);
        let o = match op {
            Op::Add => 0x58,
            Op::Sub => 0x5c,
            Op::Mul => 0x59,
            _ => 0x5e,
        };
        self.a.r(0xf2, false, &[0x0f, o], 0, 1);
    }

    /// 比較。成り立つときの条件を返す
    pub(super) fn float_cmp(&mut self, op: Op, exit: Label) -> u8 {
        self.num(AX, 0, CX, exit);
        self.num(ACC, 1, CX, exit);
        let (x, y) = if matches!(op, Op::Lt | Op::Le) { (1, 0) } else { (0, 1) };
        self.a.r(0x66, false, &[0x0f, 0x2e], x, y);
        if matches!(op, Op::Lt | Op::Gt) { A } else { AE }
    }

    /// acc に 1 を足すか引く
    pub(super) fn float_step(&mut self, op: Op, exit: Label) {
        self.num(ACC, 0, CX, exit);
        self.a.imm(CX, if op == Op::Inc { 1 } else { -1i32 as u32 });
        self.a.r(0xf2, false, &[0x0f, 0x2a], 1, CX);
        self.a.r(0xf2, false, &[0x0f, 0x58], 0, 1);
    }

    pub(super) fn float_neg(&mut self, exit: Label) {
        self.num(ACC, 1, CX, exit);
        self.a.imm(CX, 0x8000_0000);
        self.a.r(0, true, &[0xc1], 4, CX);
        self.a.b(&[32]);
        self.a.r(0x66, true, &[0x0f, 0x6e], 0, CX);
        self.a.r(0x66, false, &[0x0f, 0x57], 0, 1);
    }

    /// ecx の u32 を acc に
    pub(super) fn box_u32(&mut self) {
        self.a.r(0, false, &[0x0f, 0x57], 0, 0);
        self.a.r(0xf2, true, &[0x0f, 0x2a], 0, CX);
        self.new_cell();
    }

    /// v の数を xmm x に。数でなければ exit へ
    pub(super) fn num(&mut self, v: u8, x: u8, t: u8, exit: Label) {
        let (r, done) = (self.a.label(), self.a.label());
        self.a.test1(v);
        self.a.jcc(NE, r);
        self.a.mov(t, v);
        self.a.shift(7, t, 1);
        self.a.r(0, false, &[0x0f, 0x57], x, x);
        self.a.r(0xf2, false, &[0x0f, 0x2a], x, t);
        self.a.jmp(done);
        self.a.bind(r);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        self.a.m(0xf2, false, &[0x0f, 0x10], x, cell(v, 8));
        self.a.bind(done);
    }

    /// v を ToInt32 して d に（数だけ）
    pub(super) fn int(&mut self, v: u8, d: u8, exit: Label) {
        let (r, done) = (self.a.label(), self.a.label());
        self.a.test1(v);
        self.a.jcc(NE, r);
        if d != v {
            self.a.mov(d, v);
        }
        self.a.shift(7, d, 1);
        self.a.jmp(done);
        self.a.bind(r);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        self.a.m(0xf2, true, &[0x0f, 0x2c], d, cell(v, 8));
        // 表せない値（i64::MIN）なら戻る
        self.a.r(0, true, &[0x83], 7, d);
        self.a.b(&[1]);
        self.a.jcc(O, exit);
        self.a.bind(done);
    }

    /// xmm0 を値にして acc に。fresh の側のセルは使い回す（左は eax、右は acc）
    pub(super) fn box_num(&mut self, fresh: u32) {
        let (cell_, zero, done) = (self.a.label(), self.a.label(), self.a.label());
        self.a.r(0xf2, false, &[0x0f, 0x2c], CX, 0);
        self.a.r(0, false, &[0x0f, 0x57], 1, 1);
        self.a.r(0xf2, false, &[0x0f, 0x2a], 1, CX);
        self.a.r(0x66, false, &[0x0f, 0x2e], 0, 1);
        self.a.jcc(NE, cell_);
        self.a.jcc(P, cell_);
        self.a.r(0, false, &[0x85], CX, CX);
        self.a.jcc(E, zero);
        self.a.alu(0, CX, CX);
        self.a.jcc(O, cell_);
        self.a.mov(ACC, CX);
        self.a.jmp(done);
        self.a.bind(zero);
        self.a.r(0x66, true, &[0x0f, 0x7e], 0, DX);
        self.a.r(0, true, &[0x85], DX, DX);
        self.a.jcc(NE, cell_);
        self.a.r(0, false, &[0x33], ACC, ACC);
        self.a.jmp(done);
        self.a.bind(cell_);
        for (bit, r) in [(FRESH_LEFT, AX), (FRESH_RIGHT, ACC)] {
            if fresh & bit != 0 {
                let next = self.a.label();
                self.a.test1(r);
                self.a.jcc(E, next);
                self.a.m(0xf2, false, &[0x0f, 0x11], 0, cell(r, 8));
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

    /// xmm0 を新しいセルに
    pub(super) fn new_cell(&mut self) {
        self.stub(CELL);
    }

    pub(super) fn cell_stub(&mut self) {
        // スタックを 16 の倍数に合わせる
        self.a.b(&[0x48, 0x83, 0xec, 8]);
        let (slow, done) = (self.a.label(), self.a.label());
        let heap = |o: usize| vmf(offset_of!(Vm, heap) + o);
        self.a.cmp_m_imm(vmf(offset_of!(Vm, gc_stress)), 0);
        self.a.jcc(NE, slow);
        self.a.load64(DI, heap(Heap::ALLOCATED));
        self.a.m(0, true, &[0x3b], DI, heap(Heap::NEXT_GC));
        self.a.jcc(AE, slow);
        self.a.load64(AX, heap(Heap::CUR));
        self.a.m(0, true, &[0x8d], SI, M(AX, None, 16));
        self.a.m(0, true, &[0x3b], SI, heap(Heap::CUR_END));
        self.a.jcc(A, slow);
        self.a.store64(heap(Heap::CUR), SI);
        self.a.m(0, true, &[0x8d], DI, M(DI, None, 16));
        self.a.store64(heap(Heap::ALLOCATED), DI);
        // starts のビット
        self.a.mov(CX, AX);
        self.a.shift(5, CX, 3);
        self.a.mov(DX, AX);
        self.a.shift(5, DX, 9);
        self.a.imm(DI, 1);
        self.a.r(0, true, &[0xd3], 4, DI);
        self.a.b(&[0x48, 0xbe]);
        self.a.b(&(self.starts as u64).to_le_bytes());
        self.a.m(0, true, &[0x09], DI, M(SI, Some((DX, 3)), 0));
        self.a.store_imm(M(HEAP, Some((AX, 0)), 0), header(Kind::Number, 0));
        self.a.store_imm(M(HEAP, Some((AX, 0)), 4), 0);
        self.a.m(0xf2, false, &[0x0f, 0x11], 0, M(HEAP, Some((AX, 0)), 8));
        self.a.m(0, false, &[0x8d], ACC, M(AX, None, 1));
        self.a.jmp(done);
        self.a.bind(slow);
        self.a.call(h_number as *const () as usize);
        self.a.mov(ACC, AX);
        self.a.bind(done);
        self.a.b(&[0x48, 0x83, 0xc4, 8, 0xc3]);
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
        self.a.r(0, false, &[0x0f, 0x57], 0, 0);
        self.a.r(0xf2, false, &[0x0f, 0x2a], 0, CX);
        self.new_cell();
        self.a.bind(done);
    }

    /// 機械語どうしの呼び出し。
    /// eax 関数、edx this、rsi 引数の先頭、edi 引数の数、ecx 戻る pc、r11 戻る番地、r10 ここで済まないときの番地
    pub(super) fn call_stub(&mut self) {
        let a = &mut self.a;
        let (slow, ok, global) = (a.label(), a.label(), a.label());
        let stack = |o: usize| vmf(offset_of!(Vm, stack) + o);
        let frames = |o: usize| vmf(offset_of!(Vm, frames) + o);
        let (ptr, len, cap) = (offset_of!(Pile<Value>, ptr), offset_of!(Pile<Value>, len), offset_of!(Pile<Value>, cap));
        let info = |o: usize| M(R8, None, o as i32);
        a.test1(AX);
        a.jcc(E, slow);
        a.load(R8, cell(AX, 0));
        a.test_imm(R8, 1);
        a.jcc(E, slow);
        a.cmp8_m_imm(cell(R8, 24), ObjKind::Function as u8);
        a.jcc(NE, slow);
        a.load(R9, cell(AX, shape::fixed_offset(0)));
        a.load(R8, cell(R9, 4));
        a.r(0, false, &[0x85], R8, R8);
        a.jcc(S, slow);
        a.shl64(R8, INFO_SHIFT);
        a.add64(R8, vmf(offset_of!(Vm, infos) + offset_of!(Pile<Info>, ptr)));
        a.m(0, true, &[0x83], 7, info(offset_of!(Info, entry)));
        a.b(&[0]);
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
        // 書くときに 4 個ずつ書くので、その分の余裕も見る
        a.load(ACC, info(offset_of!(Info, nregs)));
        a.add64(ACC, stack(len));
        a.r(0, true, &[0x83], 0, ACC);
        a.b(&[4]);
        a.m(0, true, &[0x3b], ACC, stack(cap));
        a.jcc(A, slow);
        a.load64(ACC, frames(len));
        a.alu_imm(7, ACC, MAX_FRAMES as i32);
        a.jcc(AE, slow);

        a.m(0, false, &[0x83], 5, vmf(offset_of!(Vm, pulse)));
        a.b(&[1]);
        a.m(0, true, &[0xff], 0, frames(len));
        a.shl64(ACC, FRAME_SHIFT);
        a.add64(ACC, frames(ptr));
        // 呼ぶ側
        let caller = |o: usize| M(ACC, None, o as i32 - (1 << FRAME_SHIFT));
        a.store(caller(offset_of!(Frame, pc)), CX);
        a.load(CX, ctx(offset_of!(Ctx, env)));
        a.store(caller(offset_of!(Frame, env)), CX);
        a.load(CX, ctx(offset_of!(Ctx, ctx_depth)));
        a.m(0x66, false, &[0x89], CX, caller(offset_of!(Frame, ctx_depth)));
        // 呼ばれる側
        let f = |o: usize| M(ACC, None, o as i32);
        a.store(f(offset_of!(Frame, code)), R9);
        a.store(f(offset_of!(Frame, func)), AX);
        a.store(ctx(offset_of!(Ctx, func)), AX);
        a.store(f(offset_of!(Frame, argc)), DI);
        a.store(f(offset_of!(Frame, this)), DX);
        a.store(ctx(offset_of!(Ctx, this)), DX);
        a.load(CX, cell(AX, shape::fixed_offset(1)));
        a.store(f(offset_of!(Frame, env)), CX);
        a.store(ctx(offset_of!(Ctx, env)), CX);
        a.r(0, false, &[0x33], CX, CX);
        a.store(f(offset_of!(Frame, pc)), CX);
        a.store(f(offset_of!(Frame, genr)), CX);
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, ctx_depth)));
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, construct)));
        a.m(0, false, &[0x88], CX, f(offset_of!(Frame, resume_mode)));
        a.store(ctx(offset_of!(Ctx, ctx_depth)), CX);
        a.load(CX, vmf(offset_of!(Vm, realm)));
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, caller_realm)));
        a.store64(f(offset_of!(Frame, ret)), R11);
        a.imm(CX, 1);
        a.store(info(offset_of!(Info, used)), CX);
        a.imm(CX, Value::UNDEFINED.0);
        a.store(f(offset_of!(Frame, new_target)), CX);
        a.store(f(offset_of!(Frame, acc)), CX);
        a.load64(AX, stack(len));
        a.store(f(offset_of!(Frame, base)), AX);
        // レジスタ: 引数を写し、残りを undefined に
        a.load64(REGS, stack(ptr));
        a.m(0, true, &[0x8d], REGS, M(REGS, Some((AX, 2)), 0));
        a.store64(ctx(offset_of!(Ctx, regs)), REGS);
        a.load(R9, info(offset_of!(Info, nregs)));
        a.r(0, true, &[0x03], AX, R9);
        a.store64(stack(len), AX);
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
        a.r(0x66, false, &[0x0f, 0x6e], 0, CX);
        a.r(0x66, false, &[0x0f, 0x70], 0, 0);
        a.b(&[0]);
        a.bind(fill);
        a.alu(7, AX, R9);
        a.jcc(AE, filled);
        a.m(0, false, &[0x0f, 0x11], 0, M(REGS, Some((AX, 2)), 0));
        a.alu_imm(0, AX, 4);
        a.jmp(fill);
        a.bind(filled);
        a.mov(ACC, CX);
        a.m(0, false, &[0xff], 4, info(offset_of!(Info, entry)));
        a.bind(slow);
        // 途中で使った整数を、GC が見る acc に残さない
        a.imm(ACC, Value::UNDEFINED.0);
        // jmp r10
        a.b(&[0x41, 0xff, 0xe2]);
    }

    /// esi の pc の命令を Rust で実行する。済めば呼んだ所に戻り、そうでなければインタプリタに戻る
    pub(super) fn op_stub(&mut self) {
        let (ok, common) = (self.a.label(), self.stubs[COMMON]);
        // スタックを 16 の倍数に合わせる
        self.a.b(&[0x48, 0x83, 0xec, 8]);
        self.a.store(ctx(offset_of!(Ctx, acc)), ACC);
        self.a.call(h_op as *const () as usize);
        self.a.b(&[0x48, 0x83, 0xc4, 8]);
        self.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        // test al, al
        self.a.b(&[0x84, 0xc0]);
        self.a.jcc(NE, ok);
        self.a.b(&[0x48, 0x83, 0xc4, 8]);
        self.a.load(AX, ctx(offset_of!(Ctx, pc)));
        self.a.jmp(common);
        self.a.bind(ok);
        self.a.b(&[0xc3]);
    }

    pub(super) fn set_ics(&mut self, code: &Code) {
        self.a.b(&[0x49, 0xbe]);
        self.a.b(&(code.ics.as_ptr() as u64).to_le_bytes());
    }

    pub(super) fn jump_loaded(&mut self) {
        self.a.load64(REGS, ctx(offset_of!(Ctx, regs)));
        self.a.load64(ICS, ctx(offset_of!(Ctx, ics)));
        self.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        self.a.b(&[0xff, 0xe0]);
    }
}
