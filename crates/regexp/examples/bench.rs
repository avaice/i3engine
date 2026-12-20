// cargo run --release --example bench
use regexp::{Regex, Scratch};
use std::time::Instant;

fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// 全一致を数える (global の exec 繰り返し)
fn count_all(re: &Regex, input: &[u16], sc: &mut Scratch) -> usize {
    let mut caps = vec![None; re.capture_count()];
    let mut pos = 0;
    let mut n = 0;
    while pos <= input.len() && re.exec(input, pos, &mut caps, sc) {
        let (s, e) = caps[0].unwrap();
        n += 1;
        pos = if e == s { e + 1 } else { e };
    }
    n
}

fn bench(name: &str, pat: &str, flags: &str, input: &[u16], iters: usize) {
    let t = Instant::now();
    let re = Regex::new(&u(pat), flags).unwrap();
    let compile = t.elapsed();
    let mut sc = Scratch::new();
    let mut total = 0;
    let t = Instant::now();
    for _ in 0..iters {
        total += count_all(&re, input, &mut sc);
    }
    let el = t.elapsed();
    let mb = (input.len() * 2 * iters) as f64 / 1e6;
    println!(
        "{:<28} {:>8} matches  {:>8.2} ms/iter  {:>8.1} MB/s  (compile {:?})",
        name,
        total / iters,
        el.as_secs_f64() * 1e3 / iters as f64,
        mb / el.as_secs_f64(),
        compile
    );
}

fn main() {
    // 擬似的な文章
    let words = ["the", "quick", "Brown", "fox", "jumps", "over", "lazy", "dog", "Hello", "World", "12345", "x=42"];
    let mut text = String::new();
    let mut seed = 12345u32;
    while text.len() < 1_000_000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        text.push_str(words[(seed >> 16) as usize % words.len()]);
        match (seed >> 8) % 23 {
            0 => text.push_str(" user.name+tag@example.co.jp, "),
            1 => text.push_str(" https://www.example.com:8080/path/to/page.html?q=1&r=2#frag "),
            2 => text.push_str("\n"),
            _ => text.push(' '),
        }
    }
    let t = u(&text);
    println!("input: {} UTF-16 units", t.len());
    bench("email", "[a-z0-9._%+-]+@[a-z0-9.-]+\\.[a-z]{2,}", "i", &t, 5);
    bench("url", "https?:\\/\\/[^\\s\"'<>]+", "", &t, 5);
    bench("url (captures)", "^(https?):\\/\\/([^\\/?#:]+)(?::(\\d+))?([^?#]*)(?:\\?([^#]*))?(?:#(.*))?$", "m", &t, 5);
    bench("split on \\s+", "\\s+", "", &t, 5);
    bench("\\d+", "\\d+", "", &t, 5);
    bench("word (i)", "\\bbrown\\b", "i", &t, 5);
    bench("literal 'jumps over'", "jumps over", "", &t, 5);
    bench("alternation", "fox|dog|lazy", "", &t, 5);
    bench("\\w+ (all words)", "\\w+", "", &t, 5);
    bench("[A-Z][a-z]+", "[A-Z][a-z]+", "", &t, 5);
    bench("unicode \\p{L}+", "\\p{L}+", "u", &t, 3);
    bench("lookbehind (?<=@)\\w+", "(?<=@)\\w+", "", &t, 5);
    bench("backref (\\w)\\1", "(\\w)\\1", "", &t, 5);
    // 失敗する照合
    let a = u(&"a".repeat(1_000_000));
    bench("fail: a*b (20k a)", "a*b", "", &u(&"a".repeat(20_000)), 1);
    bench("fail: ^.*x$", "^.*x$", "", &a, 3);
    bench("fail: needle absent", "needle", "", &a, 5);
    bench("fail: (?:a|b)*c", "(?:a|b)*c", "", &u(&"ab".repeat(2000)), 1);
    bench("fail: \\d+x on 12345..", "\\d+x", "", &u(&"1234567890".repeat(500)), 1);
}
