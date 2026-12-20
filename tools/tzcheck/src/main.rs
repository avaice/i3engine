// cargo run --release （tools/tzcheck で）。各ゾーンの rule を timezone::offset で評価し、表の offset_at と比べる
use i3engine_js::builtins::tz;
use std::cell::RefCell;

#[path = "../../../kernel/src/timezone.rs"]
mod timezone;

mod fat32 {
    pub struct Fat32;
}

mod config {
    use super::fat32::Fat32;
    thread_local!(pub static TEXT: super::RefCell<Vec<u8>> = const { super::RefCell::new(Vec::new()) });

    pub fn read<'a>(_: &Fat32, _: &[u8], buf: &'a mut [u8]) -> Option<&'a [u8]> {
        TEXT.with(|t| {
            let t = t.borrow();
            buf[..t.len()].copy_from_slice(&t);
            Some(&buf[..t.len()])
        })
    }

    pub fn value<'a>(text: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
        text.split(|&c| c == b'\n').find_map(|line| {
            Some(line.trim_ascii().strip_prefix(key)?.trim_ascii_start().strip_prefix(b"=")?.trim_ascii_start())
        })
    }
}

fn load(text: &str) {
    config::TEXT.with(|t| *t.borrow_mut() = text.as_bytes().to_vec());
    timezone::apply(&fat32::Fat32);
}

fn main() {
    let (from, to) = (1767225600i64, 1893456000i64); // 2026-01-01 〜 2030-01-01
    let (mut zones, mut bad, mut samples) = (0, Vec::new(), 0u64);
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..tz::name_count() {
        let z = tz::zone_of(i);
        if !seen.insert(z) {
            continue;
        }
        let name = tz::primary(z);
        let rule = tz::rule(z);
        load(&format!("timezone={name}\nrule={rule}\n"));
        zones += 1;
        // 6 時間おきと、切り替えの前後
        let mut times = Vec::new();
        let mut t = from;
        while t < to {
            times.push(t);
            t += 6 * 3600 + 13;
        }
        let mut t = from;
        while let Some(n) = tz::next_transition(z, t).filter(|&n| n < to) {
            times.extend([n - 1, n, n + 1]);
            t = n;
        }
        let (mut first, mut last, mut count) = (None, 0, 0);
        for &t in &times {
            samples += 1;
            let (a, b) = (timezone::offset(t as u64), tz::offset_at(z, t) as i64);
            if a != b {
                first.get_or_insert((t, a, b));
                (last, count) = (t, count + 1);
            }
        }
        if let Some((t, a, b)) = first {
            bad.push(format!("{name} rule={rule:?} {count} samples from {t} to {last} (kernel={a} table={b})"));
        }
    }
    println!("{zones} zones, {samples} samples, {} disagree", bad.len());
    for b in &bad {
        println!("  {b}");
    }
    // 壊れた入力は UTC
    for text in ["", "timezone=X\nrule=garbage\n", "timezone=X\nrule=EST5EDT,M13.1.0,M11.1.0\n", "timezone=X\nrule=<+03\n", "rule=JST-9\n", "timezone=X\nrule=EST5EDT,M3.2.0\n"] {
        load(text);
        assert_eq!((timezone::offset(1_800_000_000), timezone::name()), (0, &b""[..]), "{text:?}");
    }
    load("timezone=Asia/Tokyo\nrule=JST-9\n");
    assert_eq!((timezone::offset(0), timezone::name()), (32400, &b"Asia/Tokyo"[..]));
    println!("fallback ok");
}
