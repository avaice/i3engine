// 大きなスタイルシート 1 枚を解析するときのメモリ量（ピークと残り）を測る
//   cargo run --release --example cssmem [-- CSSファイル]  なければ約 2MB の合成 CSS
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use engine::css::{Origin, StyleSheets};

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static BIG: AtomicUsize = AtomicUsize::new(0); // 1 回の確保の最大

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let cur = CUR.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(cur, Relaxed);
        BIG.fetch_max(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let cur = if n >= l.size() {
            CUR.fetch_add(n - l.size(), Relaxed) + n - l.size()
        } else {
            CUR.fetch_sub(l.size() - n, Relaxed) - (l.size() - n)
        };
        PEAK.fetch_max(cur, Relaxed);
        BIG.fetch_max(n, Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Counting = Counting;

fn synthetic(target: usize) -> String {
    let mut s = String::with_capacity(target + 1024);
    let mut x: u32 = 12345;
    let mut next = || {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        x >> 8
    };
    let props = [
        "display:flex",
        "color:#1a2b3c",
        "margin:0 4px 0 8px",
        "padding:var(--yt-spec-a,12px)",
        "background:rgba(0,0,0,.5)",
        "font:500 14px/20px Roboto,Arial,sans-serif",
        "transition:opacity .2s cubic-bezier(.4,0,.2,1)",
        "width:calc(100% - 24px)",
        "border-radius:2px",
        "position:absolute",
        "--yt-x:1px solid #ccc",
        "flex:1 1 0",
        "overflow:hidden",
    ];
    let mut n = 0;
    while s.len() < target {
        let (a, b, c) = (next() % 5000, next() % 900, next() % 40);
        let sel = format!(".ytd-c{a} .yt-b{b}>a:hover,ytd-x{c}[hidden] #i{a}::after");
        let mut body = String::new();
        for _ in 0..(next() % 6 + 1) {
            body.push_str(props[next() as usize % props.len()]);
            body.push(';');
        }
        if n % 7 == 0 {
            s.push_str(&format!("@media (min-width:{}px){{{sel}{{{body}}}}}\n", 400 + next() % 800));
        } else {
            s.push_str(&format!("{sel}{{{body}}}\n"));
        }
        n += 1;
    }
    s
}

fn main() {
    let css = match std::env::args().nth(1) {
        Some(p) => std::fs::read_to_string(p).unwrap(),
        None => synthetic(1_940_000),
    };
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    BIG.store(0, Relaxed);
    let mut sheets = StyleSheets::new();
    sheets.add(&css, Origin::Author, None);
    let (rules, decls) = sheets.counts();
    println!("css {} bytes, rules {rules}, decls {decls}", css.len());
    println!(
        "peak +{} KB, retained +{} KB, largest alloc {} KB",
        (PEAK.load(Relaxed) - base) / 1024,
        (CUR.load(Relaxed) - base) / 1024,
        BIG.load(Relaxed) / 1024
    );
    println!("memory() {} KB", sheets.memory() / 1024);
    // 2 枚目
    let before = CUR.load(Relaxed);
    PEAK.store(before, Relaxed);
    sheets.add(&css, Origin::Author, None);
    println!("2nd add: peak +{} KB, retained +{} KB", (PEAK.load(Relaxed) - before) / 1024, (CUR.load(Relaxed) - before) / 1024);
}
