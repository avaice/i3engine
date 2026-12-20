//! tc39/test262-parser-tests（tools/fetch-testdata.sh で取得）。なければ飛ばす

use jsparse::{Options, parse};
use std::path::Path;

fn run_dir(dir: &str, lazy: bool, expect_ok: bool) -> (usize, Vec<String>) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testdata/test262-parser-tests").join(dir);
    let mut total = 0;
    let mut bad = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(&base).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".js") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let Ok(src) = String::from_utf8(bytes) else { continue };
        let module = name.ends_with(".module.js");
        total += 1;
        let r = parse(&src, Options { module, lazy });
        if r.is_ok() != expect_ok {
            let msg = match r {
                Err(e) => e.message,
                Ok(_) => String::new(),
            };
            bad.push(format!("{}/{} {}", dir, name, msg));
        }
    }
    (total, bad)
}

fn available() -> bool {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testdata/test262-parser-tests/pass").is_dir()
}

fn in_big_thread<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap();
}

#[test]
fn test262_parser_tests() {
    if !available() {
        eprintln!("skip: run tools/fetch-testdata.sh");
        return;
    }
    in_big_thread(|| {
        let mut report = String::new();
        let mut hard_fail = false;
        for (dir, expect_ok) in [("pass", true), ("pass-explicit", true), ("fail", false), ("early", false)] {
            for lazy in [false, true] {
                let (total, bad) = run_dir(dir, lazy, expect_ok);
                report += &format!("{dir} lazy={lazy}: {}/{} ok\n", total - bad.len(), total);
                if expect_ok && !bad.is_empty() {
                    hard_fail = true;
                }
                if !lazy {
                    for b in bad.iter().take(60) {
                        report += &format!("   {b}\n");
                    }
                }
            }
        }
        println!("{report}");
        assert!(!hard_fail, "pass/ に失敗がある\n{report}");
    });
}
