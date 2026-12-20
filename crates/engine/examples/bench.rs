// 大きな HTML を解析して、速さとメモリ量を表示する
//   cargo run --release --example bench [-- ファイル [回数]]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use engine::{NodeKind, Parser};

// 確保の回数と量を数えるアロケータ
struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(size: usize) {
    ALLOCS.fetch_add(1, Relaxed);
    let now = CURRENT.fetch_add(size, Relaxed) + size;
    PEAK.fetch_max(now, Relaxed);
}

// GlobalAlloc の実装には unsafe が要る。中身は System にそのまま渡すだけ
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grow(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        CURRENT.fetch_sub(layout.size(), Relaxed);
        grow(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn main() {
    let mut args = std::env::args().skip(1);
    let path =
        args.next().unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata/spec/whatwg.html").into());
    let runs: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{path}: {e} (run tools/fetch-testdata.sh)");
            return;
        }
    };
    let mb = data.len() as f64 / (1024.0 * 1024.0);
    println!("{path}: {:.2} MB", mb);

    // 1 回で渡す / 16KB ずつ渡す（ネットワークから届く想定）
    for (label, chunk) in [("whole", usize::MAX), ("16KB chunks", 16 * 1024)] {
        let mut best = f64::MAX;
        let mut stats = (0, 0, 0);
        for _ in 0..runs {
            let (a0, c0) = (ALLOCS.load(Relaxed), CURRENT.load(Relaxed));
            PEAK.store(c0, Relaxed);
            let start = Instant::now();
            let mut p = Parser::new();
            for part in data.chunks(chunk) {
                p.feed(part);
            }
            let doc = p.finish();
            best = best.min(start.elapsed().as_secs_f64());
            stats = (ALLOCS.load(Relaxed) - a0, PEAK.load(Relaxed) - c0, doc.memory());
            std::hint::black_box(&doc);
        }
        println!(
            "{label:12} {:7.1} MB/s  {:6.2} ms  allocs {:5}  peak heap {:6.1} MB  document {:6.1} MB",
            mb / best,
            best * 1000.0,
            stats.0,
            stats.1 as f64 / 1048576.0,
            stats.2 as f64 / 1048576.0
        );
    }

    if let Ok(text) = std::str::from_utf8(&data) {
        let mut best = f64::MAX;
        let mut tokens = 0;
        for _ in 0..runs {
            let start = Instant::now();
            tokens = engine::bench_tokenize(text);
            best = best.min(start.elapsed().as_secs_f64());
        }
        println!("tokenize only {:6.1} MB/s  {:6.2} ms  tokens {tokens}", mb / best, best * 1000.0);
    }

    let doc = engine::parse(&data);
    let mut kinds = [0usize; 7];
    let mut depth_max = 0;
    for i in 0..doc.len() {
        kinds[doc.kind(engine::NodeId::from_index(i)) as usize] += 1;
    }
    // 深さは、親をたどらずに文書順の走査で数える
    let mut depth = 0usize;
    let mut n = doc.first_child(doc.root());
    let mut cur_depth = 1;
    while let Some(id) = n {
        depth_max = depth_max.max(cur_depth);
        if let Some(c) = doc.first_child(id) {
            cur_depth += 1;
            n = Some(c);
            continue;
        }
        let mut up = id;
        loop {
            if let Some(s) = doc.next_sibling(up) {
                n = Some(s);
                break;
            }
            match doc.parent(up) {
                Some(p) if p != doc.root() => {
                    up = p;
                    cur_depth -= 1;
                }
                _ => {
                    n = None;
                    break;
                }
            }
        }
        depth += 1;
    }
    let _ = depth;
    let (attrs, text_bytes) = doc.stats();
    println!(
        "nodes {} (element {}, text {}, comment {}, other {})  attrs {}  strings {:.1} MB  names {}  max depth {}",
        doc.len(),
        kinds[NodeKind::Element as usize],
        kinds[NodeKind::Text as usize],
        kinds[NodeKind::Comment as usize],
        doc.len()
            - kinds[NodeKind::Element as usize]
            - kinds[NodeKind::Text as usize]
            - kinds[NodeKind::Comment as usize],
        attrs,
        text_bytes as f64 / 1048576.0,
        doc.atoms().len(),
        depth_max,
    );
    println!(
        "memory: {:.1} bytes/node, {:.2}x input (32 bytes/node + 16 bytes/attr + strings)",
        doc.memory() as f64 / doc.len() as f64,
        doc.memory() as f64 / data.len() as f64
    );
}
