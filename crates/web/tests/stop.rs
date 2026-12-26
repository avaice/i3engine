//! Vm::stop を別のスレッドから立てると、イベントの処理を繰り返すページも終わる
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

struct Quiet;
impl web::Embedder for Quiet {
    fn console(&mut self, _level: u8, message: &str) {
        assert_ne!(message, "next", "打ち切った続きが動いた");
    }
    fn now(&mut self) -> f64 {
        0.0
    }
}

/// script が、stop を立てるまで終わらず、立てると終わる
fn stops(script: &'static str) {
    let stop = Arc::new(AtomicBool::new(false));
    let (done, ended) = channel();
    let flag = stop.clone();
    std::thread::spawn(move || {
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = web::Page::new(&mut vm, engine::parse(b""), Box::new(Quiet));
        vm.stop = Some(flag);
        web::Page::run_script(&mut vm, script, "t");
        done.send(()).unwrap();
    });
    assert!(ended.recv_timeout(Duration::from_millis(200)).is_err(), "止める前に終わった");
    stop.store(true, Ordering::Relaxed);
    ended.recv_timeout(Duration::from_secs(10)).expect("止まらない");
}

#[test]
fn stops_rejections() {
    // リスナーが 2 つあるので、1 つめを打ち切っても 2 つめが始まる
    stops("for (const _ of [1, 2]) addEventListener('unhandledrejection', () => { Promise.reject(); for (let i = 0; i < 1e5; i++); }); Promise.reject();");
}

#[test]
fn stops_regexps() {
    stops("/^(a+)+$/.test('a'.repeat(60) + 'b'); console.log('next')");
    stops("/(a+)+$/.test('a'.repeat(1e6) + 'b'); console.log('next')");
}
