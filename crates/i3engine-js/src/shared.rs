//! SharedArrayBuffer のデータ（Vm をまたいで共有する）と、Atomics.wait / notify の待ち合わせ

use alloc::alloc::{Layout, alloc_zeroed, dealloc};

/// ヒープの外に確保したデータ。参照カウントで Vm の間を渡す
pub struct SharedBlock {
    ptr: *mut u8,
    cap: usize,
}

unsafe impl Send for SharedBlock {}
unsafe impl Sync for SharedBlock {}

impl SharedBlock {
    /// 0 で埋めた cap バイト
    pub fn new(cap: usize) -> SharedBlock {
        let layout = Layout::from_size_align(cap.max(8), 8).unwrap();
        let ptr = unsafe { alloc_zeroed(layout) };
        assert!(!ptr.is_null(), "shared block");
        SharedBlock { ptr, cap }
    }
    pub fn addr(&self) -> usize {
        self.ptr as usize
    }
    pub fn cap(&self) -> usize {
        self.cap
    }
}

impl Drop for SharedBlock {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, Layout::from_size_align(self.cap.max(8), 8).unwrap()) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitOutcome {
    NotEqual,
    Ok,
    TimedOut,
}

/// Atomics.wait / notify の待ち合わせ（スレッドを止められる環境が実装する）。
/// Vm::blocker が None なら、その Vm は止まれない（[[CanBlock]] が false）
pub trait Blocker: Send + Sync {
    /// key（要素のアドレス）で待つ。待ち行列に入る前に still_equal を（ロックの中で）調べ、false なら NotEqual。
    /// timeout_ms が None なら notify まで待つ
    fn wait(&self, key: usize, still_equal: &mut dyn FnMut() -> bool, timeout_ms: Option<f64>) -> WaitOutcome;
    /// key で待っているものを先頭から count 個起こす。起こした数を返す
    fn notify(&self, key: usize, count: usize) -> usize;
}
