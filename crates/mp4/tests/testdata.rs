// target/testdata（tools/gen_testdata.sh が作る）を使った検査。無ければ飛ばす
mod common;
use common::*;
use mp4::{Demuxer, Event, Mp4File, Sample};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testdata")
}

fn load(name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir().join(name)).ok()
}

fn reference() -> Option<J> {
    let s = std::fs::read_to_string(dir().join("reference.json")).ok()?;
    Some(parse(&s))
}

fn demux(data: &[u8], chunks: &mut dyn FnMut() -> usize) -> (Vec<Sample>, Vec<mp4::Track>) {
    let mut d = Demuxer::new();
    let mut out = vec![];
    let mut i = 0;
    while i < data.len() {
        let n = chunks().max(1).min(data.len() - i);
        d.push(&data[i..i + n]).unwrap();
        i += n;
        while let Some(e) = d.next_event() {
            if let Event::Sample(s) = e {
                out.push(s);
            }
        }
    }
    d.finish().unwrap();
    (out, d.tracks().to_vec())
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self, m: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % m
    }
}

fn same_time(ours: i64, ts: u32, v: &J) -> bool {
    // ours/ts == value/timescale
    (ours as i128) * (v.get("timescale").i() as i128) == (v.get("value").i() as i128) * (ts as i128)
}

fn check_against(samples: &[Sample], tracks: &[mp4::Track], refs: &J, name: &str) {
    let ft = refs.get("files").get(name);
    for rt in ft.get("tracks").arr() {
        let id = rt.get("trackID").i() as u32;
        let t = tracks.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{name}: track {id}"));
        let mine: Vec<&Sample> = samples.iter().filter(|s| s.track_id == id).collect();
        let rs = rt.get("samples").arr();
        assert_eq!(mine.len(), rs.len(), "{name} track {id} count");
        for (k, (a, b)) in mine.iter().zip(rs).enumerate() {
            assert_eq!(a.data.len() as i64, b.get("size").i(), "{name} t{id} #{k} size");
            assert_eq!(a.keyframe, b.get("isSync").bool(), "{name} t{id} #{k} sync");
            assert_eq!(sha256(&a.data), b.get("sha256").str(), "{name} t{id} #{k} hash");
            // AVFoundation は先頭の標本を 0 に寄せるので、先頭からの差で比べる
            let (d0, r0) = (mine[0].dts, &rs[0]);
            let shift = |x: &J, y: &J| {
                J::Obj(vec![
                    ("value".into(), J::Num((x.get("value").i() - y.get("value").i()) as f64)),
                    ("timescale".into(), x.get("timescale").clone()),
                ])
            };
            let _ = d0;
            assert!(
                same_time(a.dts - mine[0].dts, t.timescale, &shift(b.get("dts"), r0.get("dts"))),
                "{name} t{id} #{k} dts {} vs {:?}",
                a.dts,
                b.get("dts")
            );
            assert!(
                same_time(a.pts - mine[0].dts, t.timescale, &shift(b.get("pts"), r0.get("dts"))),
                "{name} t{id} #{k} pts {} vs {:?}",
                a.pts,
                b.get("pts")
            );
            assert!(
                same_time(a.duration as i64, t.timescale, b.get("duration")),
                "{name} t{id} #{k} dur {} vs {:?}",
                a.duration,
                b.get("duration")
            );
        }
    }
}

#[test]
fn fragmented_chunking_matches_reference() {
    let Some(refs) = reference() else { return eprintln!("no testdata") };
    for name in ["frag_all.mp4", "frag_video_all.mp4", "frag_audio_all.mp4"] {
        let data = load(name).unwrap();
        let (whole, tracks) = demux(&data, &mut || usize::MAX);
        check_against(&whole, &tracks, &refs, name);
        let mut rng = Lcg(1);
        let sizes: Vec<Box<dyn FnMut() -> usize>> = vec![
            Box::new(|| 1),
            Box::new(|| 7),
            Box::new(|| 1000),
            Box::new(|| 65536),
            Box::new(move || 1 + rng.next(5000)),
        ];
        for mut f in sizes {
            let (s, _) = demux(&data, &mut *f);
            assert_eq!(s, whole, "{name} chunked differs");
        }
    }
}

#[test]
fn segments_fed_separately() {
    let Some(refs) = reference() else { return };
    for (init, pre, name) in [
        ("frag_init.mp4", "frag_seg_", "frag_all.mp4"),
        ("frag_video_init.mp4", "frag_video_seg_", "frag_video_all.mp4"),
        ("frag_audio_init.mp4", "frag_audio_seg_", "frag_audio_all.mp4"),
    ] {
        let mut d = Demuxer::new();
        d.push(&load(init).unwrap()).unwrap();
        assert_eq!(d.next_event(), Some(Event::Init));
        let mut out = vec![];
        for n in 1..=4 {
            let Some(seg) = load(&format!("{pre}{n:03}.m4s")) else { break };
            d.push(&seg).unwrap();
            while let Some(e) = d.next_event() {
                if let Event::Sample(s) = e {
                    out.push(s);
                }
            }
        }
        check_against(&out, d.tracks(), &refs, name);
    }
}

#[test]
fn init_segment_info() {
    let Some(data) = load("frag_init.mp4") else { return };
    let mut d = Demuxer::new();
    d.push(&data).unwrap();
    let t = d.tracks();
    assert_eq!(t.len(), 2);
    let v = t.iter().find(|t| t.kind == mp4::TrackKind::Video).unwrap();
    assert_eq!((v.width, v.height), (320, 240));
    assert!(matches!(v.codec, mp4::Codec::Avc { .. }));
    let a = t.iter().find(|t| t.kind == mp4::TrackKind::Audio).unwrap();
    match &a.codec {
        mp4::Codec::Aac { object_type, channels, sample_rate, asc, .. } => {
            assert_eq!((*object_type, *channels, *sample_rate), (2, 2, 44100));
            assert_eq!(asc.len(), 2);
        }
        c => panic!("{c:?}"),
    }
    assert_eq!(a.timescale, 44100);
}

#[test]
fn plain_mp4_table() {
    let Some(refs) = reference() else { return };
    for name in ["plain.mp4", "plain_moovfirst.mp4", "plain_640x360.mp4"] {
        let data = load(name).unwrap();
        let f = Mp4File::open(&data).unwrap();
        for rt in refs.get("files").get(name).get("tracks").arr() {
            let id = rt.get("trackID").i() as u32;
            let (ti, t) = f.tracks().iter().enumerate().find(|(_, t)| t.id == id).unwrap();
            let rs = rt.get("samples").arr();
            assert_eq!(t.table.len(), rs.len(), "{name} count");
            let mut buf = vec![];
            for (k, b) in rs.iter().enumerate() {
                let i = t.table.info(k).unwrap();
                assert_eq!(i.size as i64, b.get("size").i());
                assert_eq!(i.keyframe, b.get("isSync").bool(), "{name} sync {k}");
                f.read_sample(&data, ti, k, &mut buf).unwrap();
                assert_eq!(sha256(&buf), b.get("sha256").str(), "{name} hash {k}");
                // 編集リストの分は reader が引いているので、生の dts は edit 分ずれうる
                let off = t.edit_media_time();
                let ok_raw = same_time(i.pts, t.timescale, b.get("pts")) && same_time(i.dts, t.timescale, b.get("dts"));
                let ok_edit = same_time(i.pts - off, t.timescale, b.get("pts"))
                    && same_time(i.dts - off, t.timescale, b.get("dts"));
                assert!(ok_raw || ok_edit, "{name} t{id} #{k} pts {} off {} vs {:?}", i.pts, off, b.get("pts"));
                assert!(same_time(i.duration as i64, t.timescale, b.get("duration")), "{name} t{id} #{k} dur");
            }
            // シーク: 全ての同期標本で自分自身に戻ること、直前の時刻では前の同期標本
            let sync: Vec<usize> = (0..t.table.len()).filter(|&k| t.table.is_keyframe(k)).collect();
            for (j, &k) in sync.iter().enumerate() {
                let p = t.table.info(k).unwrap().pts;
                assert_eq!(t.table.seek_keyframe(p), Some(k));
                if j > 0 {
                    assert_eq!(t.table.seek_keyframe(p - 1), Some(sync[j - 1]));
                }
            }
        }
    }
}

#[test]
fn robustness_never_panics() {
    let Some(data) = load("frag_all.mp4") else { return };
    let mut rng = Lcg(7);
    for round in 0..300 {
        let mut d = data.clone();
        let n = 1 + rng.next(8);
        for _ in 0..n {
            let p = rng.next(if round % 2 == 0 { 3000 } else { d.len() });
            d[p] = rng.next(256) as u8;
        }
        let cut = if round % 3 == 0 { rng.next(d.len()) } else { d.len() };
        let mut dm = Demuxer::new();
        for c in d[..cut].chunks(1 + rng.next(4000)) {
            if dm.push(c).is_err() {
                break;
            }
            while dm.next_event().is_some() {}
        }
        let _ = Mp4File::open(&d[..cut]);
    }
}

fn bx(ty: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(ty);
    v.extend_from_slice(payload);
    v
}

/// YouTube の DASH と同じ並び（init の後に sidx、各セグメントの前に styp・sidx・emsg・free）
#[test]
fn youtube_like_stream() {
    let Some(refs) = reference() else { return };
    for (init, pre, name) in [
        ("frag_video_init.mp4", "frag_video_seg_", "frag_video_all.mp4"),
        ("frag_audio_init.mp4", "frag_audio_seg_", "frag_audio_all.mp4"),
    ] {
        let sidx = {
            let mut p = vec![0u8; 4]; // version 0, flags
            p.extend_from_slice(&1u32.to_be_bytes()); // reference_ID
            p.extend_from_slice(&1000u32.to_be_bytes());
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&[0, 0, 0, 1]); // reserved, reference_count=1
            p.extend_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x13, 0x88, 0x90, 0, 0, 0]);
            bx(b"sidx", &p)
        };
        let mut stream = load(init).unwrap();
        stream.extend_from_slice(&sidx);
        for n in 1..=4 {
            let Some(seg) = load(&format!("{pre}{n:03}.m4s")) else { break };
            stream.extend_from_slice(&bx(b"styp", b"msdhmsdh"));
            stream.extend_from_slice(&sidx);
            stream.extend_from_slice(&bx(b"emsg", &[0; 24]));
            stream.extend_from_slice(&bx(b"free", &[]));
            stream.extend_from_slice(&seg);
        }
        let (whole, tracks) = demux(&stream, &mut || usize::MAX);
        check_against(&whole, &tracks, &refs, name);
        let mut rng = Lcg(3);
        let (s, _) = demux(&stream, &mut || 1 + rng.next(300));
        assert_eq!(s, whole);
        let (s, _) = demux(&stream, &mut || 1);
        assert_eq!(s, whole);
    }
}

/// 長さ 0（末尾まで）の mdat と、途中で切れた入力
#[test]
fn finish_states() {
    let Some(data) = load("frag_audio_all.mp4") else { return };
    let mut d = Demuxer::new();
    d.push(&data[..data.len() - 1]).unwrap();
    assert_eq!(d.finish(), Err(mp4::Error::Truncated));
    let mut d = Demuxer::new();
    d.push(&data).unwrap();
    d.push(&bx(b"free", b"abc")).unwrap();
    d.push(&[0, 0, 0, 0, b'm', b'd', b'a', b't', 1, 2, 3]).unwrap();
    assert_eq!(d.finish(), Ok(()));
}

#[test]
fn robustness_plain_and_init() {
    let mut rng = Lcg(11);
    for name in ["plain.mp4", "plain_moovfirst.mp4", "frag_init.mp4"] {
        let Some(data) = load(name) else { return };
        // moov の位置
        let moov = data.windows(4).position(|w| w == b"moov").unwrap() - 4;
        for round in 0..400 {
            let mut d = data.clone();
            for _ in 0..1 + rng.next(6) {
                let p = if round % 4 == 0 { rng.next(d.len()) } else { moov + rng.next((d.len() - moov).min(4000)) };
                d[p] = match rng.next(4) {
                    0 => 0,
                    1 => 0xff,
                    _ => rng.next(256) as u8,
                };
            }
            if let Ok(f) = Mp4File::open(&d) {
                let mut buf = vec![];
                for (ti, t) in f.tracks().iter().enumerate() {
                    for k in 0..t.table.len().min(3000) {
                        let _ = t.table.info(k);
                        let _ = f.read_sample(&d, ti, k, &mut buf);
                    }
                    let _ = t.table.seek_keyframe(rng.next(100000) as i64);
                    let _ = t.table.find_by_dts(rng.next(100000) as i64);
                }
            }
            let mut dm = Demuxer::new();
            for c in d.chunks(1 + rng.next(2000)) {
                if dm.push(c).is_err() {
                    break;
                }
                while dm.next_event().is_some() {}
            }
            let _ = dm.finish();
        }
    }
}
