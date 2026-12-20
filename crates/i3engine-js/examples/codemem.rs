//! スクリプトを実行したあとの、コードまわりのメモリを測る: cargo run --release --example codemem -- file.js...
use i3engine_js::{Host, Vm};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        CUR.fetch_add(l.size(), Relaxed);
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, n: usize) -> *mut u8 {
        if n > l.size() { CUR.fetch_add(n - l.size(), Relaxed); } else { CUR.fetch_sub(l.size() - n, Relaxed); }
        unsafe { std::alloc::System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;
struct Quiet;
impl Host for Quiet {
    fn uncaught(&mut self, _m: &str) {}
    fn console(&mut self, _level: u8, _m: &str) {}
}
fn mb(n: usize) -> f64 {
    n as f64 / 1048576.0
}
fn main() {
    let base = CUR.load(Relaxed);
    let mut vm = Vm::new(256 << 20);
    vm.host = Some(Box::new(Quiet));
    let vm_base = CUR.load(Relaxed) - base;
    let t = std::time::Instant::now();
    for p in std::env::args().skip(1) {
        let src = std::fs::read_to_string(&p).unwrap();
        let r = vm.eval_script(&src, &p);
        if let Err(e) = r {
            println!("{}: {}", p, e.chars().take(100).collect::<String>());
        }
    }
    let el = t.elapsed();
    let total = CUR.load(Relaxed) - base;
    let lazy = vm.lazies.iter().filter(|l| l.cell.0 != 0).count();
    let n = vm.codes.iter().flatten().count() + lazy;
    println!("flushed {}", vm.flushed);
    println!("time {:?}  codes {} (lazy {})  js heap {:.1}MB", el, n, lazy, mb(vm.heap.used()));
    println!("rust alloc total {:.2}MB (vm base {:.2}MB)", mb(total), mb(vm_base));
    let (mut bc, mut ic, mut pos, mut k, mut h) = (0, 0, 0, 0, 0);
    for c in vm.codes.iter().flatten() {
        bc += c.bytecode.capacity();
        ic += c.ics.capacity() * std::mem::size_of::<i3engine_js::bytecode::Ic>();
        pos += c.positions.capacity();
        k += c.consts.capacity() * 4;
        h += c.handlers.capacity() * std::mem::size_of::<i3engine_js::bytecode::Handler>();
    }
    println!("lazy pool {} entries (dead rest) rec {}B  Code {}B", vm.lazy_free.len(), std::mem::size_of::<i3engine_js::bytecode::LazyRec>(), std::mem::size_of::<i3engine_js::bytecode::Code>());
    let with = vm.codes.iter().flatten().filter(|c| !c.ics.is_empty()).count();
    let nics: usize = vm.codes.iter().flatten().map(|c| c.nics as usize).sum();
    let nics_with: usize = vm.codes.iter().flatten().filter(|c| !c.ics.is_empty()).map(|c| c.nics as usize).sum();
    println!("compiled {} with ic table {}  ic slots total {} in tables {}", vm.codes.iter().flatten().count(), with, nics, nics_with);
    println!("bytecode {:.2} ics {:.2} positions {:.2} consts {:.2} handlers {:.2} MB", mb(bc), mb(ic), mb(pos), mb(k), mb(h));
}
