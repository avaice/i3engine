//! ヒープ。1 つの連続した領域に 8 バイト境界でセルを置き、位置（u32。先頭は ORIGIN）で指す
//!
//! GC は動かさない mark-sweep。根は VM の持つもの（レジスタ、組み込みオブジェクトなど）と、
//! ネイティブのスタックを保守的に走査して見つけたもの。だから Rust のコードは GC を気にせず Value を持てる。
//! ただし Rust のヒープ（Vec など）に置いた Value は根にならないので、VM の roots に積むこと。
//!
//! セルの先頭 4 バイト（ヘッダ）:
//! - 最下位ビットが 1: オブジェクト。ヘッダは形（Shape）への参照。残りの語はすべて Value
//! - 最下位ビットが 0: 内部のセル。`kind << 1 | flags << 8`

use crate::value::Value;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    Free = 0,
    Oddball,
    /// [h][pad][f64]
    Number,
    /// Latin1 の文字列。[h][len][hash][bytes]
    Str1,
    /// UTF-16 の文字列。[h][len][hash][u16...]
    Str2,
    /// 連結の途中（ロープ）。[h][len][hash][left][right]
    Cons,
    /// [h][description][hash]
    Symbol,
    /// [h][len|sign][u64...]
    BigInt,
    /// Value の並び。[h][len][Value...]
    Array,
    /// バイト列。[h][len][u8...]
    Bytes,
    /// 形（hidden class）。shape.rs
    Shape,
    /// getter と setter の組。[h][get][set][pad]
    Accessor,
    /// 関数のコード（VM の codes の番号）。[h][index]
    Code,
    /// クロージャの環境。Array と同じ形（要素 0 が外側の環境）
    Context,
    /// 弱い参照の入れ物（WeakRef、WeakMap のキー）。[h][target]
    Weak,
    /// オブジェクト（ヘッダが形への参照）。内部の種類としては使わない
    Object = 127,
}

impl Kind {
    fn from(n: u32) -> Kind {
        // ヘッダは kind << 1 で、0..=14 の範囲しか書かない
        unsafe { core::mem::transmute(n as u8) }
    }
}

/// 内部のセルのヘッダ
#[inline(always)]
pub const fn header(kind: Kind, flags: u32) -> u32 {
    (kind as u32) << 1 | flags << 8
}

pub const ODDBALL_UNDEFINED: u32 = 0;
pub const ODDBALL_NULL: u32 = 1;
pub const ODDBALL_TRUE: u32 = 2;
pub const ODDBALL_FALSE: u32 = 3;
pub const ODDBALL_HOLE: u32 = 4;

/// Array のフラグ: 中身を GC でたどらない（形の遷移表など。死んだものは VM が消す）
pub const ARRAY_WEAK: u32 = 1;

const SMALL_MAX: usize = 256;
const CLASSES: usize = SMALL_MAX / 8 + 1;
const FREE_LIST_END: u32 = 0;

#[inline(always)]
pub const fn align8(n: usize) -> usize {
    (n + 7) & !7
}

pub struct Heap {
    /// 位置 0 に当たる番地。領域は ORIGIN から始まるので、足すまでは領域の外を指す
    base: *mut u8,
    /// 領域の終わりの位置
    limit: usize,
    /// ここから先はまだ一度も使っていない
    bump: usize,
    /// いま切り出している空きの区間 [cur, cur_end)（ここから順に確保する）
    cur: usize,
    cur_end: usize,
    /// 大きさごとの空きセル（8 バイト単位）。セルの 2 語目に次の空きセルを持つ
    small: [u32; CLASSES],
    large: Vec<u32>,
    /// 大きなセルの領域 [top, limit)。末尾から下へ伸ばす。
    /// 小さなセルと混ぜると、空きが細切れになって大きなセルを取れなくなる
    top: usize,
    /// 大きなセルの領域の空き（位置, 大きさ）
    big: Vec<(u32, u32)>,
    /// 8 バイトごとに 1 ビット: セルの先頭か
    starts: Vec<u64>,
    /// 8 バイトごとに 1 ビット: 印（生きている）
    marks: Vec<u64>,
    pub allocated: usize,
    pub live_after_gc: usize,
    /// Some なら、次の GC で種類ごとの (個数, バイト数) を数える（調査用）
    pub census: Option<alloc::vec::Vec<(usize, usize)>>,
    pub next_gc: usize,
    /// 直前の GC で空きにしたバイト数（未使用に戻した所を除く）
    freed: usize,
    pub gc_count: usize,
    /// 確保できなくて回した GC の数
    pub gc_fail: usize,
    /// 空きになったページを OS に返す（返したページは 0 で埋まって戻る）。(先頭, バイト数) はページ境界
    discard: Option<fn(*mut u8, usize)>,
    /// 返したページの印（4KB ごと）。空きのまま触れていない
    clean: Vec<u64>,
    /// 返したバイト数の合計
    pub discarded: usize,
}

/// i 番目のビットを立てる。前から立っていれば false
#[inline(always)]
fn set_bit(bits: &mut [u64], i: usize) -> bool {
    let bit = 1u64 << (i % 64);
    let word = &mut bits[i / 64];
    let new = *word & bit == 0;
    *word |= bit;
    new
}

const ORIGIN: usize = Value::ORIGIN as usize;
/// 終わりの位置が u32 に収まる大きさ
const MAX_SIZE: usize = u32::MAX as usize - ORIGIN & !(PAGE - 1);
const PAGE: usize = 4096;
/// これ以上続く空きだけ返す（システムコールを減らす）
const MIN_DISCARD: usize = 64 << 10;

const MIN_GC: usize = 4 << 20;
/// GC を繰り返すヒープの、GC の間隔の最小
const MIN_GC_BUSY: usize = 8 << 20;
/// これだけ GC したら MIN_GC_BUSY にする（少ししか動かない iframe や Worker のメモリを増やさない）
const BUSY: usize = 4;
const MIN_GC_TIGHT: usize = 1 << 20;
/// 未使用の所から一度に切り出す大きさ
const REGION: usize = 32 << 10;
/// これ以上の大きさのセルは、大きなセルの領域に置く
const LARGE_MIN: usize = 2048;

/// 0 が n 個の表。確保できなければ None
fn zeros(n: usize) -> Option<Vec<u64>> {
    let layout = core::alloc::Layout::array::<u64>(n).ok()?;
    // try_reserve と resize では、0 を書いて全部のページに触れてしまう
    let base = unsafe { alloc::alloc::alloc_zeroed(layout) } as *mut u64;
    (!base.is_null()).then(|| unsafe { Vec::from_raw_parts(base, n, n) })
}

impl Heap {
    pub fn new(limit: usize) -> Heap {
        Self::try_new(limit).expect("js heap")
    }

    /// メモリを確保できなければ None
    pub fn try_new(limit: usize) -> Option<Heap> {
        let size = align8(limit.max(1 << 20)).min(MAX_SIZE);
        let bits = size / 8 / 64 + 1;
        let (starts, marks, clean) = (zeros(bits)?, zeros(bits)?, zeros(size / PAGE / 64 + 1)?);
        let layout = core::alloc::Layout::from_size_align(size, 4096).unwrap();
        // 中身は確保したときに 0 にする（alloc_zeroed は OS が 0 のページを渡すので触れるまで実メモリを使わない）
        let base = unsafe { alloc::alloc::alloc_zeroed(layout) };
        if base.is_null() {
            return None;
        }
        let limit = ORIGIN + size;
        let mut heap = Heap {
            base: base.wrapping_sub(ORIGIN),
            limit,
            bump: Value::FIXED_END as usize,
            cur: 0,
            cur_end: 0,
            small: [FREE_LIST_END; CLASSES],
            large: Vec::new(),
            top: limit,
            big: Vec::new(),
            starts,
            marks,
            allocated: 0,
            live_after_gc: 0,
            census: None,
            next_gc: MIN_GC,
            freed: 0,
            gc_count: 0,
            gc_fail: 0,
            discard: None,
            clean,
            discarded: 0,
        };
        for (i, tag) in [ODDBALL_UNDEFINED, ODDBALL_NULL, ODDBALL_TRUE, ODDBALL_FALSE, ODDBALL_HOLE].into_iter().enumerate()
        {
            let off = Value::ORIGIN + 8 + i as u32 * 8;
            heap.set_start(off as usize);
            heap.w32(off, header(Kind::Oddball, 0));
            heap.w32(off + 4, tag);
        }
        Some(heap)
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub const BASE: usize = core::mem::offset_of!(Heap, base);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub const CUR: usize = core::mem::offset_of!(Heap, cur);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub const CUR_END: usize = core::mem::offset_of!(Heap, cur_end);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub const ALLOCATED: usize = core::mem::offset_of!(Heap, allocated);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub const NEXT_GC: usize = core::mem::offset_of!(Heap, next_gc);
    /// starts の、位置 0 に当たる番地。Heap がある間は動かない
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub fn starts_ptr(&self) -> *const u64 {
        self.starts.as_ptr().wrapping_sub(ORIGIN / 8 / 64)
    }

    // ---- 読み書き ----

    /// 領域の外を読み書きしていないか（リリース版では調べない）
    #[inline(always)]
    fn check(&self, off: u32, len: usize) {
        debug_assert!(len == 0 || off as usize >= ORIGIN && len <= self.limit - off as usize, "{off:x} {len}");
    }

    #[inline(always)]
    pub fn ptr(&self, off: u32) -> *mut u8 {
        self.base.wrapping_add(off as usize)
    }
    #[inline(always)]
    pub fn r32(&self, off: u32) -> u32 {
        self.check(off, 4);
        unsafe { (self.base.wrapping_add(off as usize) as *const u32).read() }
    }
    #[inline(always)]
    pub fn w32(&mut self, off: u32, v: u32) {
        self.check(off, 4);
        unsafe { (self.base.wrapping_add(off as usize) as *mut u32).write(v) }
    }
    #[inline(always)]
    pub fn rv(&self, off: u32) -> Value {
        Value(self.r32(off))
    }
    #[inline(always)]
    pub fn wv(&mut self, off: u32, v: Value) {
        self.w32(off, v.0)
    }
    #[inline(always)]
    pub fn rf64(&self, off: u32) -> f64 {
        self.check(off, 8);
        unsafe { (self.base.wrapping_add(off as usize) as *const f64).read() }
    }
    #[inline(always)]
    pub fn wf64(&mut self, off: u32, v: f64) {
        self.check(off, 8);
        unsafe { (self.base.wrapping_add(off as usize) as *mut f64).write(v) }
    }
    #[inline(always)]
    pub fn bytes(&self, off: u32, len: usize) -> &[u8] {
        self.check(off, len);
        unsafe { core::slice::from_raw_parts(self.base.wrapping_add(off as usize), len) }
    }
    #[inline(always)]
    pub fn bytes_mut(&mut self, off: u32, len: usize) -> &mut [u8] {
        self.check(off, len);
        unsafe { core::slice::from_raw_parts_mut(self.base.wrapping_add(off as usize), len) }
    }
    #[inline(always)]
    pub fn u16s(&self, off: u32, len: usize) -> &[u16] {
        self.check(off, len * 2);
        unsafe { core::slice::from_raw_parts(self.base.wrapping_add(off as usize) as *const u16, len) }
    }
    #[inline(always)]
    pub fn u16s_mut(&mut self, off: u32, len: usize) -> &mut [u16] {
        self.check(off, len * 2);
        unsafe { core::slice::from_raw_parts_mut(self.base.wrapping_add(off as usize) as *mut u16, len) }
    }

    /// セルの種類。オブジェクトなら Kind::Object
    #[inline(always)]
    pub fn kind(&self, v: Value) -> Kind {
        let h = self.r32(v.off());
        if h & 1 == 1 { Kind::Object } else { Kind::from((h >> 1) & 0x7f) }
    }
    #[inline(always)]
    pub fn flags(&self, v: Value) -> u32 {
        self.r32(v.off()) >> 8
    }
    #[inline(always)]
    pub fn set_flags(&mut self, v: Value, flags: u32) {
        let h = self.r32(v.off());
        self.w32(v.off(), (h & 0xff) | flags << 8)
    }
    #[inline(always)]
    pub fn is_object(&self, v: Value) -> bool {
        v.is_ref() && self.r32(v.off()) & 1 == 1
    }

    // ---- 確保 ----

    /// size バイトのセルを確保し、ヘッダを書いて残りを 0 にする。空きがなければ None（呼び出し側が GC する）
    pub fn alloc(&mut self, size: usize, head: u32) -> Option<Value> {
        let size = align8(size.max(8));
        let off = if size >= LARGE_MIN { self.take_large(size)? } else { self.take(size)? };
        self.allocated += size;
        unsafe {
            let p = self.base.wrapping_add(off);
            // よく使う大きさは、長さを決め打ちにして memset を呼ばずに済ませる
            match size {
                16 => core::ptr::write_bytes(p, 0, 16),
                24 => core::ptr::write_bytes(p, 0, 24),
                32 => core::ptr::write_bytes(p, 0, 32),
                40 => core::ptr::write_bytes(p, 0, 40),
                _ => core::ptr::write_bytes(p, 0, size),
            }
        }
        self.set_start(off);
        self.w32(off as u32, head);
        Some(Value::from_off(off as u32))
    }

    /// Number のセルを確保する。GC の時期か、空きがなければ None
    #[inline]
    pub fn alloc_number(&mut self, x: f64) -> Option<Value> {
        if self.wants_gc() {
            return None;
        }
        let off = self.take(16)?;
        self.allocated += 16;
        self.set_start(off);
        self.w32(off as u32, header(Kind::Number, 0));
        self.w32(off as u32 + 4, 0);
        self.wf64(off as u32 + 8, x);
        Some(Value::from_off(off as u32))
    }

    #[inline]
    pub fn wants_gc(&self) -> bool {
        self.allocated >= self.next_gc
    }

    #[inline(always)]
    fn take(&mut self, size: usize) -> Option<usize> {
        if self.cur + size <= self.cur_end {
            let off = self.cur;
            self.cur += size;
            return Some(off);
        }
        if size <= SMALL_MAX {
            let head = self.small[size / 8];
            if head != FREE_LIST_END {
                let next = self.r32(head + 4);
                self.small[size / 8] = next;
                self.prefetch(next);
                return Some(head as usize);
            }
        }
        self.take_slow(size)
    }

    /// 大きなセルを取る
    #[inline(never)]
    fn take_large(&mut self, size: usize) -> Option<usize> {
        // 空きのうち、収まるいちばん小さいもの
        let mut best: Option<usize> = None;
        for (i, &(_, n)) in self.big.iter().enumerate() {
            if n as usize >= size && best.is_none_or(|b| n < self.big[b].1) {
                best = Some(i);
            }
        }
        if let Some(i) = best {
            let (off, n) = self.big.swap_remove(i);
            self.dirty(off as usize, off as usize + size);
            self.give_back_big(off as usize + size, n as usize - size);
            return Some(off as usize);
        }
        if self.top - self.bump >= size {
            self.top -= size;
            self.dirty(self.top, self.top + size);
            return Some(self.top);
        }
        self.take_slow(size)
    }

    /// 新しい区間を用意する
    #[inline(never)]
    fn take_slow(&mut self, size: usize) -> Option<usize> {
        self.retire();
        // 大きな空き（GC でまとめたもの）を区間にする
        if let Some(i) = self.large.iter().rposition(|&off| self.free_size(off) >= size) {
            let off = self.large.swap_remove(i) as usize;
            let total = self.free_size(off as u32);
            self.dirty(off, off + total);
            self.cur = off + size;
            self.cur_end = off + total;
            return Some(off);
        }
        // 小さい空きを区間にする
        if size <= SMALL_MAX {
            for class in size / 8 + 1..CLASSES {
                let head = self.small[class];
                if head != FREE_LIST_END {
                    let next = self.r32(head + 4);
                    self.small[class] = next;
                    self.prefetch(next);
                    self.cur = head as usize + size;
                    self.cur_end = head as usize + class * 8;
                    return Some(head as usize);
                }
            }
        }
        // まだ使っていない所から区間を取る
        if self.top - self.bump >= size {
            let off = self.bump;
            let end = off + size.max(REGION).min(self.top - off);
            self.bump = end;
            self.dirty(off, end);
            self.cur = off + size;
            self.cur_end = end;
            return Some(off);
        }
        // 最後に、大きなセルの領域の空き
        if let Some(i) = self.big.iter().position(|&(_, n)| n as usize >= size) {
            let (off, n) = self.big.swap_remove(i);
            self.dirty(off as usize, (off + n) as usize);
            self.cur = off as usize + size;
            self.cur_end = (off + n) as usize;
            return Some(off as usize);
        }
        None
    }

    /// 大きなセルの領域の [off, off+size) を空きセルにする
    fn give_back_big(&mut self, off: usize, size: usize) {
        if size == 0 {
            return;
        }
        self.set_start(off);
        self.w32(off as u32, header(Kind::Free, 0));
        self.big.push((off as u32, size as u32));
    }

    /// off はセルのある範囲か
    #[inline(always)]
    fn in_use(&self, off: usize) -> bool {
        off >= ORIGIN && off < self.bump || (off >= self.top && off < self.limit)
    }

    /// 区間の残りを空きセルに戻す（GC の前にも呼ぶ）
    pub fn retire(&mut self) {
        if self.cur < self.cur_end {
            let (a, b) = (self.cur, self.cur_end);
            self.give_back(a, b - a);
        }
        self.cur = 0;
        self.cur_end = 0;
    }

    fn free_size(&self, off: u32) -> usize {
        self.r32(off + 4) as usize
    }

    /// [off, off+size) を空きセルにする
    fn give_back(&mut self, off: usize, size: usize) {
        if size == 0 {
            return;
        }
        self.set_start(off);
        let o = off as u32;
        self.w32(o, header(Kind::Free, 0));
        if size <= SMALL_MAX {
            self.w32(o + 4, self.small[size / 8]);
            self.small[size / 8] = o;
            // 小さい空きセルの大きさは、次のセルの先頭で分かる
        } else {
            self.w32(o + 4, size as u32);
            self.large.push(o);
        }
    }

    // ---- ページを返す ----

    pub fn set_discard(&mut self, f: Option<fn(*mut u8, usize)>) {
        self.discard = f;
    }

    /// [from, to) のページを「触れた」ことにする
    #[inline]
    fn dirty(&mut self, from: usize, to: usize) {
        if self.discard.is_none() || from >= to {
            return;
        }
        for p in (from - ORIGIN) / PAGE..(to - ORIGIN).div_ceil(PAGE) {
            self.clean[p / 64] &= !(1 << (p % 64));
        }
    }

    /// [from, to) の中の完全なページを返す。メタデータを含む範囲は渡さないこと
    fn give_pages(&mut self, from: usize, to: usize, force: bool) {
        let Some(f) = self.discard else { return };
        let (a, b) = (from.next_multiple_of(PAGE), to & !(PAGE - 1));
        if a >= b || (!force && b - a < MIN_DISCARD) {
            return;
        }
        // 返し済みでないページが 1 つでもあれば呼ぶ
        let pages = (a - ORIGIN) / PAGE..(b - ORIGIN) / PAGE;
        let fresh = pages.clone().any(|p| self.clean[p / 64] & (1 << (p % 64)) == 0);
        if !fresh {
            return;
        }
        f(self.base.wrapping_add(a), b - a);
        for p in pages {
            self.clean[p / 64] |= 1 << (p % 64);
        }
        self.discarded += b - a;
    }

    // ---- ビット表 ----

    /// 表の中の番号
    #[inline(always)]
    fn bit(off: usize) -> usize {
        (off - ORIGIN) / 8
    }
    #[inline(always)]
    fn set_start(&mut self, off: usize) {
        let i = Self::bit(off);
        self.starts[i / 64] |= 1 << (i % 64);
    }
    #[inline(always)]
    fn is_start(&self, off: usize) -> bool {
        let i = Self::bit(off);
        self.starts[i / 64] & (1 << (i % 64)) != 0
    }
    #[inline(always)]
    pub fn is_marked(&self, v: Value) -> bool {
        let i = Self::bit(v.off() as usize);
        self.marks[i / 64] & (1 << (i % 64)) != 0
    }
    /// 印をつける。前から印があれば false
    #[inline(always)]
    fn set_mark(&mut self, off: usize) -> bool {
        set_bit(&mut self.marks, Self::bit(off))
    }

    /// 本物のセルの先頭を指す参照か（保守的な走査や、壊れた値から守るため）
    pub fn is_cell(&self, v: Value) -> bool {
        let off = v.off() as usize;
        v.is_ref() && self.in_use(off) && self.is_start(off) && self.r32(off as u32) != header(Kind::Free, 0)
    }

    /// off を含むセルの先頭（なければ None）
    fn cell_containing(&self, off: usize) -> Option<usize> {
        if !self.in_use(off) {
            return None;
        }
        let mut i = Self::bit(off);
        loop {
            let word = self.starts[i / 64] & (u64::MAX >> (63 - i % 64));
            if word != 0 {
                let start = ORIGIN + (i / 64 * 64 + 63 - word.leading_zeros() as usize) * 8;
                return (self.r32(start as u32) != header(Kind::Free, 0)).then_some(start);
            }
            if i < 64 {
                return None;
            }
            i = (i / 64) * 64 - 1;
        }
    }

    // ---- GC ----

    /// 印つけの作業。push した値を drain でたどる
    pub fn mark_value(&mut self, work: &mut Vec<u32>, v: Value) {
        if v.is_ref() && v.off() >= Value::FIXED_END && self.set_mark(v.off() as usize) {
            work.push(v.off());
        }
    }

    /// セルの中の参照に印をつける
    #[inline]
    pub fn mark_children(&mut self, work: &mut Vec<u32>, off: u32) {
        // 中身を読む間も印の表を書けるように、表を借り出しておく
        let mut marks = core::mem::take(&mut self.marks);
        self.children(off, &mut |v| {
            if v.is_ref() && v.off() >= Value::FIXED_END && set_bit(&mut marks, Self::bit(v.off() as usize)) {
                work.push(v.off());
            }
        });
        self.marks = marks;
    }

    /// 保守的な走査: [from, to) の語のうち、セルを指していそうなものに印をつける
    pub fn scan_conservative(&mut self, work: &mut Vec<u32>, from: usize, to: usize) {
        let base = self.base as usize;
        let mut p = from & !3;
        while p + 4 <= to {
            let w = unsafe { (p as *const u32).read() };
            if self.is_cell(Value(w)) {
                self.mark_value(work, Value(w));
            } else if w & 3 == 0 && self.in_use(w as usize) {
                // 最適化で、印のビットを外したオフセットや、セルの途中を指すオフセットだけが残ることもある
                if let Some(start) = self.cell_containing(w as usize) {
                    self.mark_value(work, Value::from_off(start as u32));
                }
            }
            if p % size_of::<usize>() == 0 && p + size_of::<usize>() <= to {
                let q = unsafe { (p as *const usize).read() };
                if let Some(start) = self.cell_containing(q.wrapping_sub(base)) {
                    self.mark_value(work, Value::from_off(start as u32));
                }
            }
            p += 4;
        }
    }

    /// もうすぐ読むセルを、キャッシュに取り寄せておく
    #[inline(always)]
    pub fn prefetch(&self, off: u32) {
        #[cfg(all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse"))]
        unsafe {
            #[cfg(target_arch = "x86")]
            use core::arch::x86::{_MM_HINT_T0, _mm_prefetch};
            #[cfg(target_arch = "x86_64")]
            use core::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            _mm_prefetch::<_MM_HINT_T0>(self.ptr(off) as *const i8);
        }
        #[cfg(not(all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse")))]
        let _ = off;
    }

    /// セルの中の参照を列挙する（Code の中身は VM がたどる）
    pub fn children(&self, off: u32, out: &mut impl FnMut(Value)) {
        let h = self.r32(off);
        if h & 1 == 1 {
            out(Value(h));
            let size = crate::shape::instance_size(self, Value(h));
            let mut p = off + 4;
            while p < off + size as u32 {
                out(self.rv(p));
                p += 4;
            }
            return;
        }
        match Kind::from((h >> 1) & 0x7f) {
            Kind::Cons => {
                out(self.rv(off + 12));
                out(self.rv(off + 16));
            }
            Kind::Symbol => out(self.rv(off + 4)),
            Kind::Array if h >> 8 & ARRAY_WEAK != 0 => {}
            Kind::Array | Kind::Context => {
                let len = self.r32(off + 4);
                for i in 0..len {
                    out(self.rv(off + 8 + i * 4));
                }
            }
            Kind::Shape => crate::shape::children(self, Value::from_off(off), out),
            Kind::Accessor => {
                out(self.rv(off + 4));
                out(self.rv(off + 8));
            }
            _ => {}
        }
    }

    /// 印のないセルを空きにする。隣り合う空きはまとめる。印は消す
    pub fn sweep(&mut self) {
        self.retire();
        self.small = [FREE_LIST_END; CLASSES];
        self.large.clear();
        self.big.clear();
        self.freed = 0;
        let (end, top) = (self.bump, self.top);
        if let Some(c) = self.census.as_mut() {
            c.clear();
            c.resize(128, (0, 0));
            self.count_range(Value::FIXED_END as usize, end);
            self.count_range(top, self.limit);
        }
        self.sweep_range(Value::FIXED_END as usize, end, false);
        self.sweep_range(top, self.limit, true);
        let words = Self::bit(end).div_ceil(64).min(self.marks.len());
        for w in self.marks[..words].iter_mut() {
            *w = 0;
        }
        for w in self.marks[Self::bit(top) / 64..].iter_mut() {
            *w = 0;
        }
        let used = self.used() - self.freed;
        self.live_after_gc = used;
        self.allocated = 0;
        // 生きている量と同じだけ確保したら次の GC（メモリを優先して控えめに）。
        // ヒープの残りが少ないときは早めにする（未使用の所を使い切ると、大きなセルを置けなくなる）
        let min = if self.gc_count >= BUSY { MIN_GC_BUSY } else { MIN_GC };
        self.next_gc = used.max(min).min(((self.limit() - used) / 3).max(MIN_GC_TIGHT));
        self.gc_count += 1;
    }

    /// [from, end) のセルを見る。upper は大きなセルの領域
    fn sweep_range(&mut self, from: usize, end: usize, upper: bool) {
        const WORD: usize = 8 * 64;
        let at = |wi: usize, b: u32| ORIGIN + (wi * 64 + b as usize) * 8;
        let (first, last) = (from - ORIGIN, end - ORIGIN);
        let mut run: Option<usize> = None;
        for wi in first / WORD..last.div_ceil(WORD) {
            // 範囲の外のセルには触らない
            let mut inside = u64::MAX;
            if wi == first / WORD {
                inside &= u64::MAX << (first % WORD / 8);
            }
            if wi == last / WORD {
                inside &= (1 << (last % WORD / 8)) - 1;
            }
            let starts = self.starts[wi] & inside;
            let live = starts & self.marks[wi];
            let mut dead = starts & !live;
            // 空きの始まりの印は、まとめた空きを置くときに付け直す
            self.starts[wi] &= !dead;
            let mut left = live;
            loop {
                if run.is_none() {
                    if dead == 0 {
                        break;
                    }
                    let b = dead.trailing_zeros();
                    run = Some(at(wi, b));
                    left &= u64::MAX << b;
                }
                // 次に生きているセルまでが、ひと続きの空き
                if left == 0 {
                    break;
                }
                let b = left.trailing_zeros();
                self.free_run(run.take().unwrap(), at(wi, b), upper);
                dead &= u64::MAX << b;
            }
        }
        match run {
            Some(start) if upper => self.free_run(start, end, true),
            Some(start) => {
                // 末尾の空きは未使用に戻す
                self.bump = start;
                self.give_pages(start, end, false);
            }
            None => {}
        }
    }

    /// 調査用: [from, end) の生きているセルを、種類ごとに数える
    fn count_range(&mut self, from: usize, end: usize) {
        let mut cell: Option<(usize, usize)> = None;
        for off in (from..end).step_by(8).filter(|&off| self.is_start(off)).collect::<Vec<_>>() {
            if let Some((o, k)) = cell.take() {
                self.count_cell(k, off - o);
            }
            if self.is_marked(Value::from_off(off as u32)) {
                let h = self.r32(off as u32);
                cell = Some((off, if h & 1 == 1 { 127 } else { ((h >> 1) & 0x7f) as usize }));
            }
        }
        if let Some((o, k)) = cell {
            self.count_cell(k, end - o);
        }
    }

    /// まとめた空き [start, end) を空きセルにする。大きなセルの領域の先頭なら、領域を縮める
    fn free_run(&mut self, start: usize, end: usize, upper: bool) {
        if !upper {
            self.freed += end - start;
            self.give_back(start, end - start);
            self.give_pages(start + 8, end, false);
        } else if start == self.top {
            self.top = end;
            self.give_pages(start, end, false);
        } else {
            self.freed += end - start;
            self.give_back_big(start, end - start);
            self.give_pages(start + 8, end, false);
        }
    }

    fn count_cell(&mut self, kind: usize, size: usize) {
        let c = self.census.as_mut().unwrap();
        c[kind].0 += 1;
        c[kind].1 += size;
        if kind == Kind::Array as usize {
            // 大きさごと（64 + log2）
            let c = &mut c[64 + size.ilog2() as usize];
            c.0 += 1;
            c.1 += size;
        }
    }

    /// 使っている領域の大きさ（未使用の所を除く）
    pub fn used(&self) -> usize {
        self.bump - ORIGIN + (self.limit - self.top)
    }
    pub fn limit(&self) -> usize {
        self.limit - ORIGIN
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        let layout = core::alloc::Layout::from_size_align(self.limit(), 4096).unwrap();
        unsafe { alloc::alloc::dealloc(self.base.wrapping_add(ORIGIN), layout) };
    }
}

/// いまのスタックの位置。呼び出し側の callee-saved レジスタを buf に書き出してから返す
#[inline(never)]
pub fn spill_registers(buf: &mut [usize; 12]) -> usize {
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!(
            "mov [eax], ebx", "mov [eax + 4], ebp", "mov [eax + 8], esi", "mov [eax + 12], edi",
            in("eax") buf.as_mut_ptr(),
        );
    }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!(
            "mov [{b}], rbx", "mov [{b} + 8], rbp", "mov [{b} + 16], r12",
            "mov [{b} + 24], r13", "mov [{b} + 32], r14", "mov [{b} + 40], r15",
            b = in(reg) buf.as_mut_ptr(),
        );
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!(
            "stp x19, x20, [{b}]", "stp x21, x22, [{b}, #16]", "stp x23, x24, [{b}, #32]",
            "stp x25, x26, [{b}, #48]", "stp x27, x28, [{b}, #64]", "stp x29, x30, [{b}, #80]",
            b = in(reg) buf.as_mut_ptr(),
        );
    }
    core::hint::black_box(buf.as_ptr() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    // スタックにある普通の整数を、セルの位置と取り違えない
    #[test]
    fn integers_are_not_cells() {
        let mut heap = Heap::new(1 << 20);
        while heap.alloc(64, header(Kind::Bytes, 0)).is_some() {}
        for n in 0..1 << 20 {
            assert!(!heap.is_cell(Value(n)) && heap.cell_containing(n as usize).is_none());
        }
    }
}
