//! 機械語を置くメモリ。ページは、書き込みか実行のどちらかだけを許す
#![cfg_attr(not(any(target_arch = "x86", target_arch = "x86_64")), allow(dead_code))]

use crate::vm::Vm;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::RefCell;

const PAGE: usize = 4096;
const ALIGN: u32 = 16;

/// 埋め込む側が渡す、メモリの扱い方。番地と長さはページの倍数
#[derive(Clone, Copy)]
pub struct CodeMemory {
    /// 予約するバイト数。機械語はこれを超えて作らない
    pub size: usize,
    /// 読み書きできて実行できない範囲を予約する
    pub reserve: fn(usize) -> Option<usize>,
    pub release: fn(usize, usize) -> bool,
    /// 中身を捨てて、ページを返す
    pub discard: fn(usize, usize) -> bool,
    /// 実行だけ（true）か、読み書きだけ（false）に切り替える
    pub executable: fn(usize, usize, bool) -> bool,
}

impl Vm {
    /// 何度も動く関数を機械語にする。x86 と x86-64 だけ。予約できなければ、これまでどおり動く
    pub fn set_code_memory(&mut self, memory: CodeMemory) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            self.jit = crate::jit::Shared::new(memory, self);
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        let _ = memory;
    }
}

/// 1 つの Vm が使う領域。Vm のスレッドだけがさわる
pub(crate) struct Space {
    memory: CodeMemory,
    pub base: usize,
    /// 空いている範囲（先頭、終わり）。番地順で、隣り合わない
    free: RefCell<Vec<(u32, u32)>>,
}

unsafe impl Send for Space {}
unsafe impl Sync for Space {}

impl Drop for Space {
    fn drop(&mut self) {
        (self.memory.release)(self.base, self.memory.size);
    }
}

impl Space {
    pub fn new(memory: CodeMemory) -> Option<Arc<Space>> {
        let base = (memory.reserve)(memory.size)?;
        Some(Arc::new(Space { memory, base, free: RefCell::new(alloc::vec![(0, memory.size as u32)]) }))
    }

    /// len バイトを続けて置ける
    pub fn fits(&self, len: usize) -> bool {
        self.free.borrow().iter().any(|&(from, to)| (to - from) as usize >= len)
    }

    /// 場所を取り、make が返した機械語を書く。make には先頭からの位置を渡す
    pub fn place(&self, len: usize, make: impl FnOnce(u32) -> Vec<u8>) -> Option<u32> {
        let size = (len as u32).next_multiple_of(ALIGN);
        let at = {
            let mut free = self.free.borrow_mut();
            let i = free.iter().position(|&(from, to)| to - from >= size)?;
            let at = free[i].0;
            free[i].0 += size;
            if free[i].0 == free[i].1 {
                free.remove(i);
            }
            at
        };
        let code = make(at);
        assert!(code.len() == len);
        let from = (self.base + at as usize) & !(PAGE - 1);
        let bytes = (self.base + at as usize + len).next_multiple_of(PAGE) - from;
        // 同じページにほかの関数もあるので、実行に戻せなければ続けられない
        assert!((self.memory.executable)(from, bytes, false));
        unsafe { core::ptr::copy_nonoverlapping(code.as_ptr(), (self.base + at as usize) as *mut u8, len) };
        assert!((self.memory.executable)(from, bytes, true));
        Some(at)
    }

    pub fn remove(&self, at: u32, len: usize) {
        let mut free = self.free.borrow_mut();
        let (start, end) = (at, at + (len as u32).next_multiple_of(ALIGN));
        let (mut from, mut to) = (start, end);
        let mut i = free.partition_point(|r| r.0 < from);
        if i < free.len() && free[i].0 == to {
            to = free.remove(i).1;
        }
        if i > 0 && free[i - 1].1 == from {
            i -= 1;
            from = free.remove(i).0;
        }
        free.insert(i, (from, to));
        // 何も置いていないページを返す
        let page = PAGE as u32;
        let first = from.next_multiple_of(page).max(start & !(page - 1));
        let last = (to & !(page - 1)).min(end.next_multiple_of(page));
        if first < last {
            (self.memory.discard)(self.base + first as usize, (last - first) as usize);
        }
    }
}

/// OS のメモリをそのまま使う。テストと計測のためのもの
#[cfg(feature = "jit-host")]
pub fn host() -> CodeMemory {
    // Kingy と同じように、x87 の精度を f64 に合わせる
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!("fldcw [{}]", in(reg) &0x027fu16)
    };
    unsafe extern "C" {
        fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
        fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
        fn munmap(addr: *mut u8, len: usize) -> i32;
        fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
    }
    CodeMemory {
        size: 16 << 20,
        reserve: |len| {
            let p = unsafe { mmap(core::ptr::null_mut(), len, 3, 0x22, -1, 0) };
            (p as isize != -1).then_some(p as usize)
        },
        release: |at, len| unsafe { munmap(at as *mut u8, len) == 0 },
        discard: |at, len| unsafe { madvise(at as *mut u8, len, 4) == 0 },
        executable: |at, len, on| unsafe { mprotect(at as *mut u8, len, if on { 5 } else { 3 }) == 0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    static DISCARDED: AtomicUsize = AtomicUsize::new(0);

    fn memory() -> CodeMemory {
        CodeMemory {
            size: 8 * PAGE,
            reserve: |len| {
                let v = alloc::vec![0u8; len + PAGE];
                Some((v.leak().as_ptr() as usize).next_multiple_of(PAGE))
            },
            release: |_, _| true,
            discard: |_, len| {
                DISCARDED.fetch_add(len, Relaxed);
                true
            },
            executable: |at, len, _| at % PAGE == 0 && len % PAGE == 0,
        }
    }

    #[test]
    fn places_and_reuses() {
        let s = Space::new(memory()).unwrap();
        let put = |len: usize| s.place(len, |_| alloc::vec![1; len]);
        let a = put(100).unwrap();
        let b = put(3 * PAGE).unwrap();
        let c = put(10).unwrap();
        assert_eq!((a, b, c), (0, 112, 112 + 3 * PAGE as u32));
        assert_eq!(put(5 * PAGE), None);
        // 両端のページは、ほかの関数も使っている
        s.remove(b, 3 * PAGE);
        assert_eq!(DISCARDED.load(Relaxed), 2 * PAGE);
        assert_eq!(put(50), Some(112));
        s.remove(112, 50);
        s.remove(c, 10);
        s.remove(a, 100);
        assert_eq!(*s.free.borrow(), [(0, 8 * PAGE as u32)]);
        assert!(s.fits(8 * PAGE));
    }
}
