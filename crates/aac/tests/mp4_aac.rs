// crates/mp4 で分解した標本をそのまま復号する（target/testdata が無ければ飛ばす）
mod common;
use common::*;
use mp4::{Codec, Demuxer, Event, Mp4File, TrackKind};

fn asc_of(t: &mp4::Track) -> Vec<u8> {
    match &t.codec {
        Codec::Aac { asc, .. } => asc.clone(),
        c => panic!("{c:?}"),
    }
}

fn mp4_dir() -> std::path::PathBuf {
    dir().join("../../../mp4/target/testdata")
}

/// 通常の MP4。先頭の遅れは編集リストがあればそれで落とす（afconvert の m4a は iTunSMPB なので探す）
#[test]
fn plain_mp4_through_mp4() {
    for name in ["plain", "music44_st_128", "music48_st_160", "music44_mono_64", "sweep48_mono_48", "sweep44_st_96"] {
        let data = if name == "plain" {
            std::fs::read(mp4_dir().join("plain.mp4")).ok()
        } else {
            load(&format!("{name}.m4a"))
        };
        let (Some(data), Some(r)) = (data, load(&format!("{name}.ref.wav"))) else { continue };
        let (ch, _, reference) = read_wav(&r);
        let f = Mp4File::open(&data).unwrap();
        let (ti, t) = f.tracks().iter().enumerate().find(|(_, t)| t.kind == TrackKind::Audio).unwrap();
        let mut d = aac::Decoder::new(&asc_of(t)).unwrap();
        let mut pcm = vec![];
        let mut buf = vec![];
        for k in 0..t.table.len() {
            f.read_sample(&data, ti, k, &mut buf).unwrap();
            d.decode(&buf, &mut pcm).unwrap();
        }
        let skip = t.edit_media_time() as usize;
        let c = if t.edits.is_empty() { compare(&pcm, &reference, ch) } else { compare_at(&pcm, &reference, ch, skip) };
        println!("{name}: edit {skip} {c:?}");
        assert_eq!(c.lag, 2112);
        assert!(c.max_err <= 4 || c.snr_db >= 80.0, "{name}: {c:?}");
        assert!(c.compared + 1024 > reference.len() / ch);
    }
}

/// 断片化 MP4 を細切れに push し、出てきた標本を順に復号する
#[test]
fn fragmented_through_demuxer() {
    let Some(data) = std::fs::read(mp4_dir().join("frag_audio_all.mp4")).ok() else { return };
    let Some(r) = load("frag_audio_all.ref.wav") else { return };
    let (ch, _, reference) = read_wav(&r);
    let mut dm = Demuxer::new();
    let mut dec: Option<aac::Decoder> = None;
    let mut pcm = vec![];
    let mut first_pts = None;
    for chunk in data.chunks(777) {
        dm.push(chunk).unwrap();
        while let Some(e) = dm.next_event() {
            match e {
                Event::Init => {
                    let t = dm.tracks().iter().find(|t| t.kind == TrackKind::Audio).unwrap();
                    dec = Some(aac::Decoder::new(&asc_of(t)).unwrap());
                }
                Event::Sample(s) => {
                    first_pts.get_or_insert(s.pts);
                    dec.as_mut().unwrap().decode(&s.data, &mut pcm).unwrap();
                }
                Event::Fragment { .. } => {}
            }
        }
    }
    dm.finish().unwrap();
    let c = compare(&pcm, &reference, ch);
    println!("frag: first pts {first_pts:?} {c:?}");
    assert!(c.max_err <= 4 || c.snr_db >= 80.0, "{c:?}");
}

/// 明示的な HE-AAC / HE-AAC v2 の ASC（aot 5 / 29）でもコアを復号できる
#[test]
fn he_aac_m4a() {
    for (name, ch) in [("he_music44_st", 2), ("he2_music44_st", 1)] {
        let Some(data) = load(&format!("{name}.m4a")) else { return };
        let f = Mp4File::open(&data).unwrap();
        let (ti, t) = f.tracks().iter().enumerate().find(|(_, t)| t.kind == TrackKind::Audio).unwrap();
        let mut d = aac::Decoder::new(&asc_of(t)).unwrap();
        let cfg = *d.config();
        println!("{name}: {cfg:?} codec {:?}", t.codec);
        assert!(cfg.sbr);
        assert_eq!(cfg.ps, ch == 1);
        assert!(matches!(t.codec, Codec::Aac { sbr: true, ps, .. } if ps == (ch == 1)));
        assert_eq!((d.channels(), d.sample_rate()), (ch, 22050));
        let mut pcm = vec![];
        let mut buf = vec![];
        for k in 0..t.table.len() {
            f.read_sample(&data, ti, k, &mut buf).unwrap();
            d.decode(&buf, &mut pcm).unwrap();
        }
        assert!(rms(&pcm) > 500.0);
    }
}
