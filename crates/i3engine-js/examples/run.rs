//! JS のファイルを実行する: cargo run --example run -- file.js
use i3engine_js::{Host, Vm};

struct Stdout;
impl Host for Stdout {
    fn uncaught(&mut self, m: &str) {
        println!("Uncaught {}", m);
    }
    fn console(&mut self, _level: u8, m: &str) {
        println!("{}", m);
    }
}

fn main() {
    let mut vm = Vm::new(512 << 20);
    vm.host = Some(Box::new(Stdout));
    // JS_DISCARD=1: 返したページを 0 で埋めて確かめる（2 なら範囲も出す）
    if let Ok(v) = std::env::var("JS_DISCARD") {
        if v == "2" {
            vm.set_discard(|p, n| {
                eprintln!("discard {:#x} {}K", p as usize, n >> 10);
                unsafe { core::ptr::write_bytes(p, 0, n) }
            });
        } else {
            vm.set_discard(|p, n| unsafe { core::ptr::write_bytes(p, 0, n) });
        }
    }
    vm.gc_stress = std::env::var("JS_GC_STRESS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    if let Some(n) = std::env::var("JS_STREAM_MIN").ok().and_then(|s| s.parse().ok()) {
        vm.stream_min = n;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (src, name) = if args[0] == "-e" {
        (args[1].clone(), "<eval>".to_string())
    } else {
        (std::fs::read_to_string(&args[0]).unwrap(), args[0].clone())
    };
    let t = std::time::Instant::now();
    match vm.eval_script(&src, &name) {
        Ok(_) => {}
        Err(e) => println!("Uncaught {}", e),
    }
    if std::env::var("JS_DISCARD").is_ok() {
        vm.gc();
        eprintln!("discarded {}K live {}K used {}K", vm.discarded_bytes() >> 10, vm.heap.live_after_gc >> 10, vm.heap.used() >> 10);
    }
    if std::env::var("JS_DIS").is_ok() {
        for c in vm.codes.iter().flatten() {
            eprintln!("{}", i3engine_js::bytecode::disassemble(c));
        }
    }
    for (_, reason, handled) in vm.take_rejections() {
        if !handled {
            let t = vm.error_text(reason);
            eprintln!("Uncaught (in promise) {}", t);
        }
    }
    eprintln!("[{:?}, heap {} KB, flushed {}]", t.elapsed(), vm.heap.used() / 1024, vm.flushed);
}
