//! テスト用: 非断片化 MP4 から映像トラックの avcC とサンプルを取り出す
#![allow(dead_code)]
use std::path::PathBuf;

fn be32(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

/// (種類, 中身の開始, 終わり)
fn children(d: &[u8], mut o: usize, e: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut v = Vec::new();
    while o + 8 <= e {
        let mut sz = be32(d, o) as usize;
        let t = [d[o + 4], d[o + 5], d[o + 6], d[o + 7]];
        let mut h = 8;
        if sz == 1 {
            sz = u64::from_be_bytes(d[o + 8..o + 16].try_into().unwrap()) as usize;
            h = 16;
        } else if sz == 0 {
            sz = e - o;
        }
        if sz < h || o + sz > e {
            break;
        }
        v.push((t, o + h, o + sz));
        o += sz;
    }
    v
}

fn find(d: &[u8], s: usize, e: usize, t: &[u8; 4]) -> Option<(usize, usize)> {
    children(d, s, e).into_iter().find(|c| &c.0 == t).map(|c| (c.1, c.2))
}

pub struct Track {
    pub avcc: Vec<u8>,
    pub samples: Vec<Vec<u8>>,
}

pub fn read_mp4(d: &[u8]) -> Track {
    let (ms, me) = find(d, 0, d.len(), b"moov").expect("moov");
    for (t, ts, te) in children(d, ms, me) {
        if &t != b"trak" {
            continue;
        }
        let (ds, de) = find(d, ts, te, b"mdia").unwrap();
        let (hs, _) = find(d, ds, de, b"hdlr").unwrap();
        if &d[hs + 8..hs + 12] != b"vide" {
            continue;
        }
        let (ns, ne) = find(d, ds, de, b"minf").unwrap();
        let (ss, se) = find(d, ns, ne, b"stbl").unwrap();
        let (sds, sde) = find(d, ss, se, b"stsd").unwrap();
        let (_, es, ee) = children(d, sds + 8, sde)[0];
        let (cs, ce) = find(d, es + 78, ee, b"avcC").expect("avcC");
        let avcc = d[cs..ce].to_vec();
        let (zs, _) = find(d, ss, se, b"stsz").unwrap();
        let fixed = be32(d, zs + 4) as usize;
        let n = be32(d, zs + 8) as usize;
        let sizes: Vec<usize> = (0..n).map(|i| if fixed != 0 { fixed } else { be32(d, zs + 12 + 4 * i) as usize }).collect();
        let offs: Vec<usize> = if let Some((os, _)) = find(d, ss, se, b"stco") {
            (0..be32(d, os + 4) as usize).map(|i| be32(d, os + 8 + 4 * i) as usize).collect()
        } else {
            let (os, _) = find(d, ss, se, b"co64").unwrap();
            (0..be32(d, os + 4) as usize)
                .map(|i| u64::from_be_bytes(d[os + 8 + 8 * i..os + 16 + 8 * i].try_into().unwrap()) as usize)
                .collect()
        };
        let (cs2, _) = find(d, ss, se, b"stsc").unwrap();
        let nc = be32(d, cs2 + 4) as usize;
        let stsc: Vec<(usize, usize)> =
            (0..nc).map(|i| (be32(d, cs2 + 8 + 12 * i) as usize, be32(d, cs2 + 12 + 12 * i) as usize)).collect();
        let mut samples = Vec::new();
        let mut si = 0;
        for (ci, &off) in offs.iter().enumerate() {
            let chunk = ci + 1;
            let per = stsc.iter().rev().find(|e| e.0 <= chunk).map(|e| e.1).unwrap_or(0);
            let mut o = off;
            for _ in 0..per {
                if si >= n {
                    break;
                }
                samples.push(d[o..o + sizes[si]].to_vec());
                o += sizes[si];
                si += 1;
            }
        }
        return Track { avcc, samples };
    }
    panic!("no video track");
}

pub fn testdata(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testdata").join(name);
    if p.exists() { Some(p) } else { None }
}
