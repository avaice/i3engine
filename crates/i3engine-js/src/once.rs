//! 1 度だけ作る値。どのスレッドからも読める
use alloc::boxed::Box;
use core::marker::PhantomData;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};

pub struct Once<T>(AtomicPtr<T>, PhantomData<T>);

impl<T> Once<T> {
    pub const fn new() -> Self {
        Once(AtomicPtr::new(null_mut()), PhantomData)
    }

    pub fn get(&self) -> Option<&T> {
        // SAFETY: 1 度入れたら、捨てるまで替えない
        unsafe { self.0.load(Ordering::Acquire).as_ref() }
    }

    /// 入れて、入っている値を返す。先に入っていれば、value は捨てる
    pub fn set(&self, value: T) -> &T {
        let new = Box::into_raw(Box::new(value));
        // SAFETY: new は、入ればこの Once のもの、入らなければここで捨てる
        unsafe {
            match self.0.compare_exchange(null_mut(), new, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => &*new,
                Err(first) => {
                    drop(Box::from_raw(new));
                    &*first
                }
            }
        }
    }

    /// なければ作る。同時に作ったら、先にできたものを使う
    pub fn get_or_init(&self, make: impl FnOnce() -> T) -> &T {
        self.get().unwrap_or_else(|| self.set(make()))
    }
}

impl<T> Default for Once<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for Once<T> {
    fn drop(&mut self) {
        let value = *self.0.get_mut();
        if !value.is_null() {
            // SAFETY: set が Box から作った
            drop(unsafe { Box::from_raw(value) });
        }
    }
}

// SAFETY: 中の値は & でしか渡さず、別のスレッドが捨てることもある
unsafe impl<T: Send + Sync> Sync for Once<T> {}
unsafe impl<T: Send> Send for Once<T> {}
