//! 解析や実行が長く続く間に、埋め込む側へ一定の仕事の量ごとに戻る口。
//! 呼ばれた側は、スクリプトから見える状態を変えてはいけない
use core::sync::atomic::{AtomicUsize, Ordering};

/// 次に呼ぶまでの仕事の量（関数の呼び出しや、繰り返しの 1 回が 1）
pub const WORK: u32 = 4096;

static HOOK: AtomicUsize = AtomicUsize::new(0);

/// 呼ぶ関数を決める（None なら呼ばない）。プロセスに 1 つ
pub fn set(hook: Option<fn()>) {
    HOOK.store(hook.map_or(0, |hook| hook as usize), Ordering::Relaxed);
}

/// left から work を引く。なくなったら関数を呼ぶ
#[inline(always)]
pub fn spend(left: &mut u32, work: u32) {
    match left.checked_sub(work) {
        Some(rest) => *left = rest,
        None => beat(left),
    }
}

#[cold]
#[inline(never)]
fn beat(left: &mut u32) {
    *left = WORK;
    let hook = HOOK.load(Ordering::Relaxed);
    if hook != 0 {
        // SAFETY: set が入れた fn() だけが入っている
        unsafe { core::mem::transmute::<usize, fn()>(hook)() }
    }
}
