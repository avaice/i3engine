// 差分テスト: tools/gen_diff.js の出力を stdin から読み、本エンジンの結果と比べる
use regexp::{Regex, Scratch};
use std::io::BufRead;

fn unhex(s: &str) -> Vec<u16> {
    (0..s.len() / 4).map(|i| u16::from_str_radix(&s[i * 4..i * 4 + 4], 16).unwrap()).collect()
}

fn main() {
    let (mut total, mut bad) = (0, 0);
    let mut sc = Scratch::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 5 {
            continue;
        }
        total += 1;
        let (pat, flags, inp, li, exp) = (unhex(f[0]), f[1], unhex(f[2]), f[3].parse::<usize>().unwrap(), f[4]);
        let got = match Regex::new(&pat, flags) {
            Err(_) => "ERR".to_string(),
            Ok(re) => {
                let fl = re.flags();
                let start = if fl.global || fl.sticky { li } else { 0 };
                let mut caps = vec![None; re.capture_count()];
                if re.exec(&inp, start, &mut caps, &mut sc) {
                    caps.iter()
                        .map(|c| match c {
                            Some((a, b)) => format!("{}-{}", a, b),
                            None => "u".to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                } else {
                    "-".to_string()
                }
            }
        };
        if got != exp {
            bad += 1;
            if bad <= 40 {
                println!(
                    "MISMATCH /{}/{} on {:?} @{}: expected {} got {}",
                    String::from_utf16_lossy(&pat),
                    flags,
                    String::from_utf16_lossy(&inp),
                    li,
                    exp,
                    got
                );
            }
        }
    }
    println!("{} cases, {} mismatches", total, bad);
}
