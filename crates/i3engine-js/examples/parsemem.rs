//! スクリプト 1 本の解析とコンパイルで使うメモリを測る: cargo run --release --example parsemem -- file.js
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        let c = CUR.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(c, Relaxed);
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { std::alloc::System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

fn mb(n: usize) -> f64 {
    n as f64 / 1048576.0
}

fn main() {
    let path = std::env::args().nth(1).expect("file");
    let text = std::fs::read_to_string(&path).expect("read");
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    let t = std::time::Instant::now();
    let ast = jsparse::parse(&text, jsparse::Options { module: false, lazy: true });
    println!("source {:.1}MB  parse {:?}  AST {:.1}MB (peak {:.1}MB) ok={}", mb(text.len()), t.elapsed(), mb(CUR.load(Relaxed) - base), mb(PEAK.load(Relaxed) - base), ast.is_ok());
    drop(ast);
    let heap = 64 << 20;
    let mut vm = i3engine_js::Vm::new(heap);
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    let t = std::time::Instant::now();
    let r = vm.compile(&text, "t.js");
    println!("compile {:?}  kept {:.1}MB (peak {:.1}MB) js heap {:.1}MB ok={}", t.elapsed(), mb(CUR.load(Relaxed) - base), mb(PEAK.load(Relaxed) - base), mb(vm.heap.used()), r.is_ok());
}
