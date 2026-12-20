// fMP4 を乱数の大きさに区切って追加し、最後まで再生した結果を h264・aac の直接の復号と比べる
mod common;
use common::*;
use media::*;

const AV: &str = "video/mp4; codecs=\"avc1.64001e, mp4a.40.2\"";
const V: &str = "video/mp4; codecs=\"avc1.64001e\"";
const A: &str = "audio/mp4; codecs=\"mp4a.40.2\"";

#[test]
fn local_mp4_playback() {
    for name in ["plain.mp4", "frag_all.mp4"] {
        let Some(bytes) = need("mp4", name) else { continue };
        let source = MediaSource::from_mp4(&bytes, Limits::default(), DEFAULT_QUOTA).unwrap();
        let mut s = Sim::new(PlayerConfig::default());
        s.keep_frames = false;
        s.ms = std::rc::Rc::new(std::cell::RefCell::new(source));
        s.p.attach(s.ms.clone());
        s.tick(10);
        let duration = s.p.duration();
        assert!(duration > 1.0);
        s.p.seek(duration / 2.0);
        assert!(s.run_until(10, 1000, |s| !s.p.seeking()));
        play_to_end(&mut s, (duration * 1000.0) as u64);
        assert!(s.p.quality().total_video_frames > 1);
        assert!(s.pcm.iter().flatten().any(|&sample| sample != 0));
        s.p.seek(duration);
        assert!(s.run_until(10, 1000, |s| s.p.ended() && !s.p.seeking()));
        s.p.play();
        assert!(s.run_until(10, 1000, |s| !s.p.seeking() && s.p.current_time() < 1.0));
    }
}

/// 最後まで再生する（最大 limit ms）
fn play_to_end(s: &mut Sim, limit: u64) {
    s.p.play();
    assert!(
        s.run_until(10, limit, |s| s.p.ended()),
        "終わらない: t={} rs={:?} d={} seeking={} paused={} ms={:?}",
        s.p.current_time(),
        s.p.ready_state(),
        s.p.duration(),
        s.p.seeking(),
        s.p.paused(),
        s.ms.borrow().ready_state()
    );
}

/// 映像のフレームを直接の復号と比べる（表示した順・欠けなし）
fn check_frames(s: &Sim, expect: &[h264::Frame], skip_before: f64) {
    let exp: Vec<&h264::Frame> = expect.iter().collect();
    assert!(!s.frames.is_empty());
    // 最初に表示したフレームから順に一致
    let first = exp.iter().position(|f| same_frame(&s.frames[0], f)).expect("最初のフレームが見つからない");
    for (k, f) in s.frames.iter().enumerate() {
        assert!(same_frame(f, exp[first + k]), "フレーム {k}（{}s）が違う", f.time);
    }
    assert_eq!(first + s.frames.len(), exp.len(), "フレームの数");
    let _ = skip_before;
}

/// PCM を、直接の復号を同じ変換器に通したものと比べる。(始まりの入力標本, 比べた数, 最大誤差)
fn check_pcm(ours: &[i16], direct_stereo: &[i16], rate: u32) -> (usize, usize, i32) {
    let full = resample(direct_stereo, rate, 1.0);
    let lag = find_lag(&full, &ours[..ours.len().min(40000)], 20000);
    let est = (lag as u64 * rate as u64 / 48000) as usize;
    let mut best = (0, 0, i32::MAX);
    for s0 in est.saturating_sub(4)..est + 5 {
        let conv = resample(&direct_stereo[s0 * 2..], rate, 1.0);
        let (n, max, _) = compare_at(&conv, ours, 0);
        if max < best.2 {
            best = (s0, n, max);
        }
    }
    best
}

#[test]
fn muxed_av_play_through() {
    let Some(data) = need("mp4", "frag_all.mp4") else { return };
    let plain = need("mp4", "plain.mp4").unwrap();
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(AV);
    s.append_chunked(id, &data, &mut Lcg(7), 5000);
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    play_to_end(&mut s, 20_000);
    println!(
        "duration {} frames {} pcm {:?}",
        s.p.duration(),
        s.frames.len(),
        s.pcm.iter().map(|p| p.len()).collect::<Vec<_>>()
    );
    // 映像: 同じ標本を直接復号した結果と一致
    let mut dm = mp4::Demuxer::new();
    dm.push(&data).unwrap();
    let mut vs = vec![];
    let mut aus = vec![];
    while let Some(e) = dm.next_event() {
        if let mp4::Event::Sample(x) = e {
            let ms = MuxSample { dts: x.dts, pts: x.pts, dur: x.duration, key: x.keyframe, data: x.data };
            if x.track_id == 1 { vs.push(ms) } else { aus.push(ms) }
        }
    }
    let tr = dm.tracks().to_vec();
    let (mp4::Codec::Avc { avcc, .. }, mp4::Codec::Aac { asc, .. }) = (&tr[0].codec, &tr[1].codec) else { panic!() };
    let direct = decode_video(avcc, &vs);
    check_frames(&s, &direct, 0.0);
    assert_eq!(s.frames.len(), 180);
    // 音声: 直接の復号 → 同じ変換
    let (pcm, ch, rate) = decode_audio(asc, &aus);
    let ours: Vec<i16> = s.pcm.concat();
    let (s0, n, max) = check_pcm(&ours, &to_stereo(&pcm, ch), rate);
    println!("pcm start {s0} compared {n} of {} max {max}", ours.len() / 2);
    assert!(n * 2 == ours.len() && max == 0, "PCM が違う: start {s0} n {n} max {max}");
    // 始まりは映像の最初（0.048 秒）。音声もそこから
    assert!((s0 as f64 / rate as f64 - 29.0 / 600.0).abs() < 0.0001, "start {s0}");
    // afconvert の基準を同じ位置から同じ変換器に通したものとも近い
    if let Some(w) = crate_data("aac", "plain.ref.wav") {
        let (rch, _, r) = read_wav(&w);
        let (lag, snr) = check_ref(&ours, s0, &to_stereo(&pcm, ch), &to_stereo(&r, rch), rate);
        println!("vs afconvert: priming {lag} snr {snr:.1}");
        assert!(lag == 2112 && snr > 60.0); // plain.mp4 は別の符号化
    }
    let _ = plain;
    // イベント
    let names: Vec<&str> = s.events.iter().map(|e| e.name()).collect();
    println!("{names:?}");
    for e in [
        MediaEvent::LoadStart,
        MediaEvent::LoadedMetadata,
        MediaEvent::LoadedData,
        MediaEvent::CanPlay,
        MediaEvent::Play,
        MediaEvent::Playing,
        MediaEvent::Ended,
        MediaEvent::Pause,
    ] {
        assert!(s.has(e), "{e:?} がない");
    }
    let pos = |e| s.events.iter().position(|x| *x == e).unwrap();
    assert!(pos(MediaEvent::LoadedMetadata) < pos(MediaEvent::LoadedData));
    assert!(pos(MediaEvent::LoadedData) < pos(MediaEvent::CanPlay));
    assert!(s.count(MediaEvent::TimeUpdate) >= 20);
    assert!(s.p.paused());
    assert!((s.p.current_time() - s.p.duration()).abs() < 1e-6);
    assert_eq!(s.underrun, 0, "音が途切れた");
}

fn yuv(name: &str) -> Vec<u8> {
    crate_data("h264", &format!("{name}.yuv")).unwrap()
}

/// afconvert の基準と比べる。ours は direct[s0..] を変換したもの。(先頭の遅れ, SNR)
fn check_ref(ours: &[i16], s0: usize, direct: &[i16], r: &[i16], rate: u32) -> (usize, f64) {
    let lag = find_lag(direct, r, 4096);
    let (a, b) = if s0 >= lag {
        (resample(&r[(s0 - lag) * 2..], rate, 1.0), ours.to_vec())
    } else {
        (resample(r, rate, 1.0), resample(&direct[lag * 2..], rate, 1.0))
    };
    // 終わりは変換器の延ばした分が違うので除く
    let n = a.len().min(b.len()).saturating_sub(64);
    let (_, _, snr) = compare_at(&a[..n], &b, 0);
    (lag, snr)
}

/// 映像だけ（壁時計）。基準 YUV とビット単位で一致
#[test]
fn h264_reference_yuv() {
    for name in [
        "360p_high_cabac_b",
        "360p_main_cavlc_b",
        "360p_base",
        "qcif_high_cabac_b",
        "crop_high_cabac_b",
        "720p_high_cabac_b",
    ] {
        let Some((t, init, segs)) = mux("h264", &format!("{name}.mp4"), true, false) else { return };
        let reference = yuv(name);
        let mut s = Sim::new(PlayerConfig::default());
        let id = s.add(V);
        let mut rng = Lcg(name.len() as u64);
        s.append_chunked(id, &init, &mut rng, 300);
        for seg in &segs {
            s.append_chunked(id, seg, &mut rng, 20000);
        }
        s.ms.borrow_mut().end_of_stream(None).unwrap();
        play_to_end(&mut s, 60_000);
        let n = t[0].samples.len();
        assert_eq!(s.frames.len(), n, "{name}: フレームの数");
        for (i, f) in s.frames.iter().enumerate() {
            assert!(same_as_yuv(f, &reference, i), "{name}: フレーム {i} が基準と違う");
        }
        // 編集リストの分だけ前に寄せてある
        assert!(s.frames[0].time.abs() < 1e-9, "{name}: 先頭 {}", s.frames[0].time);
        println!("{name}: {n} フレーム一致 {:?}", s.p.quality());
    }
}

/// 48kHz の AAC は周波数変換を通らず、直接の復号とビット単位で一致。基準 WAV とも近い
#[test]
fn aac_48k_bit_exact_and_mono() {
    for name in ["music48_st_160", "sweep48_mono_48", "music44_mono_64"] {
        let Some((t, init, segs)) = mux("aac", &format!("{name}.m4a"), false, true) else { return };
        let mut s = Sim::new(PlayerConfig::default());
        let id = s.add(A);
        let mut rng = Lcg(3);
        s.append_chunked(id, &init, &mut rng, 100);
        for seg in &segs {
            s.append_chunked(id, seg, &mut rng, 3000);
        }
        s.ms.borrow_mut().end_of_stream(None).unwrap();
        play_to_end(&mut s, 30_000);
        let (pcm, ch, rate) = decode_audio(asc_of(&t[0]), &t[0].samples);
        let direct = to_stereo(&pcm, ch);
        let ours = s.pcm.concat();
        let (s0, n, max) = check_pcm(&ours, &direct, rate);
        println!("{name}: rate {rate} ch {ch} start {s0} n {n}/{} max {max}", ours.len() / 2);
        assert_eq!(s0, 0);
        assert!(max == 0 && n * 2 == ours.len());
        if rate == 48000 {
            assert_eq!(&ours[..], &direct[..ours.len()], "48kHz はそのまま");
        }
        let (rch, _, r) = read_wav(&crate_data("aac", &format!("{name}.ref.wav")).unwrap());
        let (lag, snr) = check_ref(&ours, s0, &direct, &to_stereo(&r, rch), rate);
        println!("  vs afconvert: priming {lag} snr {snr:.1}");
        assert!(snr > 90.0);
    }
}

/// 映像と音声を別の SourceBuffer に（YouTube と同じ並び。再生しながら少しずつ足す）
#[test]
fn separate_source_buffers_streaming() {
    let (Some(vi), Some(ai)) = (need("mp4", "frag_video_init.mp4"), need("mp4", "frag_audio_init.mp4")) else { return };
    let load = |p: &str| (1..=4).filter_map(|n| crate_data("mp4", &format!("{p}{n:03}.m4s"))).collect::<Vec<_>>();
    let (vsegs, asegs) = (load("frag_video_seg_"), load("frag_audio_seg_"));
    let mut s = Sim::new(PlayerConfig::default());
    let v = s.add(V);
    let a = s.add(A);
    let styp = {
        let mut b = 16u32.to_be_bytes().to_vec();
        b.extend_from_slice(b"stypmsdhmsdh");
        b
    };
    let mut rng = Lcg(11);
    s.append_chunked(v, &vi, &mut rng, 100);
    s.append_chunked(a, &ai, &mut rng, 100);
    s.tick(10);
    assert_eq!(s.p.ready_state(), ReadyState::HaveMetadata);
    assert_eq!(s.p.video_size(), (320, 240));
    s.p.play();
    let mut k = 0;
    while k < vsegs.len().max(asegs.len()) {
        // 再生位置の 1.5 秒先まで足す
        let ahead = s.ms.borrow().media_buffered_us().last_end().unwrap_or(0) as f64 / 1e6 - s.p.current_time();
        if ahead < 1.5 {
            if let Some(x) = vsegs.get(k) {
                s.append(v, &styp).unwrap();
                s.append_chunked(v, x, &mut rng, 4000);
            }
            if let Some(x) = asegs.get(k) {
                s.append_chunked(a, x, &mut rng, 4000);
            }
            k += 1;
        }
        s.tick(10);
    }
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 20_000, |s| s.p.ended()));
    // 映像
    let mut all = vi.clone();
    vsegs.iter().for_each(|x| all.extend_from_slice(x));
    let mut dm = mp4::Demuxer::new();
    dm.push(&all).unwrap();
    let mut vs = vec![];
    while let Some(e) = dm.next_event() {
        if let mp4::Event::Sample(x) = e {
            vs.push(MuxSample { dts: x.dts, pts: x.pts, dur: x.duration, key: x.keyframe, data: x.data });
        }
    }
    let mp4::Codec::Avc { avcc, .. } = &dm.tracks()[0].codec else { panic!() };
    let direct = decode_video(avcc, &vs);
    check_frames(&s, &direct, 0.0);
    // 音声: 直接の復号と一致、afconvert の基準とも
    let mut all = ai.clone();
    asegs.iter().for_each(|x| all.extend_from_slice(x));
    let mut dm = mp4::Demuxer::new();
    dm.push(&all).unwrap();
    let mut aus = vec![];
    while let Some(e) = dm.next_event() {
        if let mp4::Event::Sample(x) = e {
            aus.push(MuxSample { dts: x.dts, pts: x.pts, dur: x.duration, key: x.keyframe, data: x.data });
        }
    }
    let mp4::Codec::Aac { asc, .. } = &dm.tracks()[0].codec else { panic!() };
    let (pcm, ch, rate) = decode_audio(asc, &aus);
    let ours = s.pcm.concat();
    let (s0, n, max) = check_pcm(&ours, &to_stereo(&pcm, ch), rate);
    println!("start {s0} n {n} max {max} underrun {}", s.underrun);
    assert!(max == 0 && n * 2 == ours.len());
    assert_eq!(s.underrun, 0);
    if let Some(w) = crate_data("aac", "frag_audio_all.ref.wav") {
        let (rch, _, r) = read_wav(&w);
        let (lag, snr) = check_ref(&ours, s0, &to_stereo(&pcm, ch), &to_stereo(&r, rch), rate);
        println!("vs afconvert: priming {lag} snr {snr:.1}");
        assert!(snr > 90.0);
    }
}

/// 編集リスト（映像は B フレームの遅れ、音声は 2112 標本の priming）を当てて、どちらも 0 秒から揃って始まる
#[test]
fn edit_lists_align_av() {
    let Some((t, init, segs)) = mux("mp4", "plain_640x360.mp4", true, true) else { return };
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(AV);
    let mut rng = Lcg(5);
    s.append_chunked(id, &init, &mut rng, 500);
    segs.iter().for_each(|x| s.append_chunked(id, x, &mut rng, 30000));
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    play_to_end(&mut s, 20_000);
    let v = t.iter().find(|x| x.video).unwrap();
    let a = t.iter().find(|x| !x.video).unwrap();
    check_frames(&s, &decode_video(avcc_of(v), &v.samples), 0.0);
    assert_eq!(s.frames[0].time, 0.0);
    let (pcm, ch, rate) = decode_audio(asc_of(a), &a.samples);
    let ours = s.pcm.concat();
    let (s0, n, max) = check_pcm(&ours, &to_stereo(&pcm, ch), rate);
    println!("start {s0} n {n}/{} max {max} duration {}", ours.len() / 2, s.p.duration());
    assert_eq!(s0, 2112);
    assert!(max == 0 && n * 2 == ours.len());
    assert_eq!(s.underrun, 0);
}
