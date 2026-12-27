//! メモリが足りないとき、Vm::try_new は途中で確保した分を放して None を返す
use i3engine_js::Vm;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

const BIG: usize = 64 << 10;

/// 大きいものを、LEFT 回まで確保できる
struct Limited;
static LEFT: AtomicIsize = AtomicIsize::new(isize::MAX);
static LIVE: AtomicIsize = AtomicIsize::new(0);

fn refuse(layout: Layout) -> bool {
    layout.size() >= BIG && LEFT.fetch_sub(1, Relaxed) <= 0
}

fn count(layout: Layout, n: isize) {
    if layout.size() >= BIG {
        LIVE.fetch_add(n, Relaxed);
    }
}

unsafe impl GlobalAlloc for Limited {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if refuse(layout) {
            return std::ptr::null_mut();
        }
        count(layout, 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if refuse(layout) {
            return std::ptr::null_mut();
        }
        count(layout, 1);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(layout, -1);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Limited = Limited;

#[test]
fn try_new_returns_none() {
    // starts・marks・本体・stack・frames。clean は小さい
    for left in 0..5 {
        let live = LIVE.load(Relaxed);
        LEFT.store(left, Relaxed);
        let vm = Vm::try_new(16 << 20);
        LEFT.store(isize::MAX, Relaxed);
        assert!(vm.is_none(), "{left}");
        assert_eq!(LIVE.load(Relaxed), live, "{left}");
    }
    assert!(Vm::try_new(16 << 20).is_some());
}
