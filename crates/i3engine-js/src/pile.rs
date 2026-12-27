//! 大きさを変えない配列。機械語から直接読み書きするので、並びを決めておく

use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};

#[repr(C)]
pub struct Pile<T: Copy> {
    pub(crate) ptr: *mut T,
    pub(crate) len: usize,
    pub(crate) cap: usize,
}

unsafe impl<T: Copy + Send> Send for Pile<T> {}

impl<T: Copy> Pile<T> {
    pub fn new(v: Vec<T>) -> Pile<T> {
        let mut v = core::mem::ManuallyDrop::new(v);
        Pile { ptr: v.as_mut_ptr(), len: v.len(), cap: v.capacity() }
    }
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.cap
    }
    #[inline(always)]
    pub fn push(&mut self, v: T) {
        assert!(self.len < self.cap);
        unsafe { self.ptr.add(self.len).write(v) };
        self.len += 1;
    }
    #[inline(always)]
    pub fn pop(&mut self) -> Option<T> {
        self.len = self.len.checked_sub(1)?;
        Some(unsafe { self.ptr.add(self.len).read() })
    }
    #[inline(always)]
    pub fn truncate(&mut self, n: usize) {
        self.len = self.len.min(n);
    }
    #[inline(always)]
    pub fn extend_from_slice(&mut self, s: &[T]) {
        assert!(self.len + s.len() <= self.cap);
        unsafe { core::ptr::copy(s.as_ptr(), self.ptr.add(self.len), s.len()) };
        self.len += s.len();
    }
    #[inline(always)]
    pub fn resize(&mut self, n: usize, v: T) {
        assert!(n <= self.cap);
        for i in self.len..n {
            unsafe { self.ptr.add(i).write(v) };
        }
        self.len = n;
    }
}

impl<T: Copy> Drop for Pile<T> {
    fn drop(&mut self) {
        drop(unsafe { Vec::from_raw_parts(self.ptr, self.len, self.cap) });
    }
}

impl<T: Copy> Deref for Pile<T> {
    type Target = [T];
    #[inline(always)]
    fn deref(&self) -> &[T] {
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl<T: Copy> DerefMut for Pile<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}
