//! 解析や実行が長く続く間に、埋め込む側へ一定の仕事の量ごとに戻る口。
//! 呼ばれた側は、スクリプトから見える状態を変えてはいけない
use core::sync::atomic::{AtomicUsize, Ordering};

/// 次に呼ぶまでの仕事の量（関数の呼び出しや、繰り返しの 1 回が 1）
pub const WORK: i32 = 4096;

static HOOK: AtomicUsize = AtomicUsize::new(0);

/// 呼ぶ関数を決める（None なら呼ばない）。プロセスに 1 つで、どのスレッドの Vm からも呼ばれる
pub fn set(hook: Option<fn()>) {
    HOOK.store(hook.map_or(0, |hook| hook as usize), Ordering::Relaxed);
}

/// left から work を引く。なくなったら関数を呼ぶ
#[inline(always)]
pub fn spend(left: &mut i32, work: i32) {
    *left -= work;
    if *left < 0 {
        beat(left);
    }
}

/// 量を戻し、関数を呼ぶ
#[cold]
#[inline(never)]
pub fn beat(left: &mut i32) {
    *left = WORK;
    let hook = HOOK.load(Ordering::Relaxed);
    if hook != 0 {
        // SAFETY: set が入れた fn() だけが入っている
        unsafe { core::mem::transmute::<usize, fn()>(hook)() }
    }
}
