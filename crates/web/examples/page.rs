//! HTML ファイルを読んで、中の <script> とタイマーを動かし、console の出力を表示する
//! cargo run --example page -- file.html [仮想の秒数]
//! http://test/<path> への通信は、HTML と同じフォルダのファイルから返す（tests/common/fakenet.rs）
#[path = "../tests/common/fakenet.rs"]
mod fakenet;

// MEM_TRACE=1 のとき、Rust 側の確保量を数えて出す
struct Counting;
static CUR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
// MEM_TRACE=2: 256KB 以上の確保を、呼び出し元つきで覚えておく
static BIG: std::sync::Mutex<Vec<(usize, usize, String)>> = std::sync::Mutex::new(Vec::new());
static AT_PEAK: std::sync::Mutex<(usize, Vec<(usize, String)>)> = std::sync::Mutex::new((0, Vec::new()));
static DETAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
thread_local! { static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
const BIG_MIN: usize = 256 << 10;

fn caller() -> String {
    let bt = std::backtrace::Backtrace::force_capture().to_string();
    let skip = ["backtrace", "page::caller", "GlobalAlloc", "__rust", "alloc::", "__rg_", "core::", "hashbrown", "RawVec", "std::"];
    bt.lines()
        .map(str::trim)
        .filter(|l| l.contains(": ") && !l.starts_with("at "))
        .map(|l| l.split_once(": ").unwrap().1)
        .filter(|l| !skip.iter().any(|k| l.contains(k)))
        .take(4)
        .collect::<Vec<_>>()
        .join(" < ")
}

unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        use std::sync::atomic::Ordering::Relaxed;
        let c = CUR.fetch_add(l.size(), Relaxed) + l.size();
        let old = PEAK.fetch_max(c, Relaxed);
        let p = unsafe { std::alloc::System.alloc(l) };
        if DETAIL.load(Relaxed) && !BUSY.with(|b| b.replace(true)) {
            if l.size() >= BIG_MIN {
                BIG.lock().unwrap().push((p as usize, l.size(), caller()));
            }
            let mut at = AT_PEAK.lock().unwrap();
            if c > old && c > at.0 + (4 << 20) {
                *at = (c, BIG.lock().unwrap().iter().map(|(_, n, w)| (*n, w.clone())).collect());
            }
            drop(at);
            BUSY.with(|b| b.set(false));
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        use std::sync::atomic::Ordering::Relaxed;
        CUR.fetch_sub(l.size(), Relaxed);
        if l.size() >= BIG_MIN && DETAIL.load(Relaxed) && !BUSY.with(|b| b.replace(true)) {
            let mut big = BIG.lock().unwrap();
            if let Some(i) = big.iter().position(|e| e.0 == p as usize) {
                big.swap_remove(i);
            }
            drop(big);
            BUSY.with(|b| b.set(false));
        }
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        let q = unsafe { self.alloc(std::alloc::Layout::from_size_align_unchecked(new, l.align())) };
        unsafe { std::ptr::copy_nonoverlapping(p, q, l.size().min(new)) };
        unsafe { self.dealloc(p, l) };
        q
    }
}

fn report(title: &str, list: &[(usize, String)]) {
    let mut by: std::collections::HashMap<&str, (usize, usize)> = std::collections::HashMap::new();
    for (n, w) in list {
        let e = by.entry(w.as_str()).or_default();
        e.0 += n;
        e.1 += 1;
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    eprintln!("[big] {} 合計 {:.1}MB", title, list.iter().map(|e| e.0).sum::<usize>() as f64 / 1048576.0);
    for (w, (n, k)) in v.into_iter().take(22) {
        eprintln!("[big] {:7.1}MB x{:<3} {}", n as f64 / 1048576.0, k, w);
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// (今の確保量, 前に聞かれてからの最大)
fn mem_probe() -> (usize, usize) {
    use std::sync::atomic::Ordering::Relaxed;
    let c = CUR.load(Relaxed);
    (c, PEAK.swap(c, Relaxed))
}

fn steady() {
    if DETAIL.load(std::sync::atomic::Ordering::Relaxed) {
        BUSY.with(|b| b.set(true));
        let list: Vec<(usize, String)> = BIG.lock().unwrap().iter().map(|(_, n, w)| (*n, w.clone())).collect();
        report("終わりのとき", &list);
        BUSY.with(|b| b.set(false));
    }
}

fn main() {
    unsafe { fakenet::MEM_PROBE = Some(mem_probe) };
    unsafe { fakenet::MEM_REPORT = Some(steady) };
    let args: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&args[1]).expect("read");
    let limit: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0) * 1000.0;
    let p = std::path::Path::new(&args[1]);
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let name = p.file_name().unwrap().to_string_lossy().to_string();
    let detail = std::env::var("MEM_TRACE").is_ok_and(|v| v == "2");
    DETAIL.store(detail, std::sync::atomic::Ordering::Relaxed);
    // STACK_KB: スタックの大きさを決めて動かす（Kingy のアプリのスタックで足りるかを見る）
    match std::env::var("STACK_KB").ok().and_then(|s| s.parse::<usize>().ok()) {
        Some(kb) => {
            let t = std::thread::Builder::new().stack_size(kb << 10);
            t.spawn(move || fakenet::run_page(&html, dir, &name, fakenet::Out::Stdout, limit)).unwrap().join().unwrap();
        }
        None => fakenet::run_page(&html, dir, &name, fakenet::Out::Stdout, limit),
    }
    if detail {
        DETAIL.store(false, std::sync::atomic::Ordering::Relaxed);
        let at = AT_PEAK.lock().unwrap();
        report(&format!("最大のとき（{:.1}MB）", at.0 as f64 / 1048576.0), &at.1);
    }
}
