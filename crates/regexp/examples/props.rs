// \p{...} の表を JS エンジンの出力と比べる (stdin: 名前 TAB 範囲列)
use regexp::{Regex, Scratch};
use std::io::BufRead;

fn main() {
    let mut sc = Scratch::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (name, exp) = line.split_once('\t').unwrap();
        let pat: Vec<u16> = format!("^\\p{{{}}}$", name).encode_utf16().collect();
        let re = match Regex::new(&pat, "u") {
            Ok(r) => r,
            Err(e) => {
                println!("{}: ours error ({}), expected {}", name, e, if exp == "ERR" { "ERR" } else { "ok" });
                continue;
            }
        };
        let mut caps = vec![None; 1];
        let mut ranges: Vec<String> = Vec::new();
        let mut st: i64 = -1;
        let mut buf = [0u16; 2];
        for c in 0..=0x10FFFFu32 {
            let ok = match char::from_u32(c) {
                Some(ch) => re.exec(ch.encode_utf16(&mut buf), 0, &mut caps, &mut sc),
                None => {
                    buf[0] = c as u16;
                    re.exec(&buf[..1], 0, &mut caps, &mut sc)
                }
            };
            if ok && st < 0 {
                st = c as i64;
            }
            if !ok && st >= 0 {
                ranges.push(format!("{}-{}", st, c - 1));
                st = -1;
            }
        }
        if st >= 0 {
            ranges.push(format!("{}-1114111", st));
        }
        let got = ranges.join(",");
        if got != exp {
            // 差の概要
            let a: Vec<&str> = got.split(',').collect();
            let b: Vec<&str> = exp.split(',').collect();
            let bits = |v: &[&str]| {
                let mut m = vec![false; 0x110000];
                for r in v {
                    if let Some((x, y)) = r.split_once('-') {
                        for c in x.parse::<usize>().unwrap()..=y.parse::<usize>().unwrap() {
                            m[c] = true;
                        }
                    }
                }
                m
            };
            let (ma, mb) = (bits(&a), bits(&b));
            let mut d = Vec::new();
            let mut c = 0;
            while c < 0x110000 {
                if ma[c] != mb[c] {
                    let st = c;
                    let who = ma[c];
                    while c < 0x110000 && ma[c] != mb[c] && ma[c] == who {
                        c += 1;
                    }
                    d.push(format!("{}{:X}-{:X}", if who { "+" } else { "-" }, st, c - 1));
                } else {
                    c += 1;
                }
            }
            println!("{}: ours {} js {} ranges; diff(+ours only/-js only): {}", name, a.len(), b.len(), d.iter().take(14).cloned().collect::<Vec<_>>().join(" "));
        }
    }
    println!("done");
}
