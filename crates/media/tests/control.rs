// シーク・途中からの追加・重ねた追加・remove・上限・遅い復号・壊れた入力
mod common;
use common::*;
use media::*;

const V: &str = "video/mp4; codecs=\"avc1.4d401e\"";
const AV: &str = "video/mp4; codecs=\"avc1.64001e, mp4a.40.2\"";

fn yuv(name: &str) -> Vec<u8> {
    crate_data("h264", &format!("{name}.yuv")).unwrap()
}

/// 表示されたフレームの、基準 YUV での番号
fn index_in(f: &VideoFrame, reference: &[u8]) -> Option<usize> {
    let fs = (f.width * f.height * 3 / 2) as usize;
    (0..reference.len() / fs).find(|&i| same_as_yuv(f, reference, i))
}

/// キーフレームでない所へのシーク。目標のフレームが最初に出て、そこから最後まで基準と一致
#[test]
fn seek_to_non_keyframe() {
    let name = "360p_main_cabac_b";
    let Some((_, init, segs)) = mux("h264", &format!("{name}.mp4"), true, false) else { return };
    let reference = yuv(name);
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(V);
    s.append(id, &init).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 2000, |s| s.p.ready_state() >= ReadyState::HaveEnoughData));
    assert_eq!(index_in(&s.frames[0], &reference), Some(0));
    for (target, frame) in [(2.0 + 1.0 / 60.0, 60), (0.5, 15), (1.49, 44), (1.5, 45), (2.99, 89)] {
        s.frames.clear();
        s.p.seek(target);
        assert!(s.p.seeking());
        assert!(s.run_until(10, 2000, |s| !s.p.seeking()), "シークが終わらない");
        assert!(s.has(MediaEvent::Seeking) && s.has(MediaEvent::Seeked));
        assert_eq!(s.frames.len(), 1, "{target}");
        assert_eq!(index_in(&s.frames[0], &reference), Some(frame), "{target}");
        assert!((s.p.current_time() - target).abs() < 1e-6);
    }
    // 目標から最後まで
    s.frames.clear();
    s.p.seek(2.0 + 1.0 / 60.0);
    s.p.play();
    assert!(s.run_until(10, 5000, |s| s.p.ended()));
    let idx: Vec<usize> = s.frames.iter().map(|f| index_in(f, &reference).unwrap()).collect();
    assert_eq!(idx, (60..90).collect::<Vec<_>>());
    // 終わったあとの play は先頭から
    s.frames.clear();
    s.p.play();
    assert!(s.run_until(10, 5000, |s| s.p.ended()));
    assert_eq!(s.frames.len(), 90);
}

/// 音声のシーク: 目標の時刻ちょうどから出る
#[test]
fn seek_audio_exact() {
    let Some(data) = need("mp4", "frag_all.mp4") else { return };
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(AV);
    s.append(id, &data).unwrap();
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    s.p.play();
    s.run_until(10, 1000, |_| false);
    let target = 3.3;
    s.p.seek(target);
    assert!(s.run_until(10, 3000, |s| s.p.ended()));
    // 直接の復号（44.1kHz）の target の位置から変換したものと、シーク後の PCM が一致
    let mut dm = mp4::Demuxer::new();
    dm.push(&data).unwrap();
    let mut aus = vec![];
    while let Some(e) = dm.next_event() {
        if let mp4::Event::Sample(x) = e
            && x.track_id == 2
        {
            aus.push(MuxSample { dts: x.dts, pts: x.pts, dur: x.duration, key: x.keyframe, data: x.data });
        }
    }
    let mp4::Codec::Aac { asc, .. } = &dm.tracks()[1].codec else { panic!() };
    let (pcm, ch, rate) = decode_audio(asc, &aus);
    let after = s.pcm.iter().rev().find(|p| !p.is_empty()).unwrap();
    let est = (target * rate as f64).round() as usize;
    let st = to_stereo(&pcm, ch);
    let (s0, n, max) = (est - 3..est + 4)
        .map(|s0| {
            let (n, max, _) = compare_at(&resample(&st[s0 * 2..], rate, 1.0), after, 0);
            (s0, n, max)
        })
        .min_by_key(|x| x.2)
        .unwrap();
    println!("seek: start {s0} (target {est}) n {n} of {} max {max}", after.len() / 2);
    assert!(n * 2 == after.len() && max == 0 && s0.abs_diff(est) <= 1);
}

/// 先頭のない状態から始める。0 秒は HAVE_METADATA のまま、区間の先頭へシークすれば最後まで再生できる
#[test]
fn start_without_head() {
    let name = "360p_main_cabac_b";
    let Some((_, init, segs)) = mux("h264", &format!("{name}.mp4"), true, false) else { return };
    let reference = yuv(name);
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(V);
    s.append(id, &init).unwrap();
    s.append(id, &segs[1]).unwrap();
    s.p.play();
    s.run_until(10, 500, |_| false);
    assert_eq!(s.p.ready_state(), ReadyState::HaveMetadata);
    assert!(s.frames.is_empty() && s.p.current_time() == 0.0);
    let b = s.p.buffered();
    assert_eq!(b.len(), 1);
    assert!((b.start(0).unwrap() - 1.5).abs() < 1e-6);
    s.p.seek(b.start(0).unwrap());
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 5000, |s| s.p.ended()));
    let idx: Vec<usize> = s.frames.iter().map(|f| index_in(f, &reference).unwrap()).collect();
    assert_eq!(idx, (45..90).collect::<Vec<_>>());
    // 先頭の小さな隙間（0.5 秒以内）は自動で飛ぶ
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(V);
    s.append(id, &init).unwrap();
    s.ms.borrow_mut().set_timestamp_offset(id, 0.3).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    s.p.play();
    assert!(s.run_until(10, 5000, |s| s.p.ended()));
    assert_eq!(s.frames.len(), 90);
    assert!((s.frames[0].time - 0.3).abs() < 1e-6);
}

/// 画質の切り替え: 別の初期化セグメントで後半を重ねて追加すると、そこから新しい方が出る
#[test]
fn overlapping_append_quality_switch() {
    let (a, b) = ("360p_main_cabac_b", "360p_main_cavlc_b");
    let Some((_, ainit, asegs)) = mux("h264", &format!("{a}.mp4"), true, false) else { return };
    let (_, binit, bsegs) = mux("h264", &format!("{b}.mp4"), true, false).unwrap();
    let (aref, bref) = (yuv(a), yuv(b));
    for while_playing in [false, true] {
        let mut s = Sim::new(PlayerConfig::default());
        let id = s.add(V);
        s.append(id, &ainit).unwrap();
        asegs.iter().for_each(|x| s.append(id, x).unwrap());
        let before = s.ms.borrow().memory_used();
        if while_playing {
            s.p.play();
            s.run_until(10, 700, |_| false);
        }
        s.append(id, &binit).unwrap();
        s.append(id, &bsegs[1]).unwrap();
        let after = s.ms.borrow().memory_used();
        println!("memory {before} -> {after}");
        assert_eq!(s.p.buffered().len(), 1);
        s.ms.borrow_mut().end_of_stream(None).unwrap();
        s.p.play();
        assert!(s.run_until(10, 5000, |s| s.p.ended()));
        let src: Vec<(char, usize)> = s
            .frames
            .iter()
            .map(|f| match index_in(f, &aref) {
                Some(i) if i < 45 => ('a', i),
                _ => ('b', index_in(f, &bref).expect("どちらとも違う")),
            })
            .collect();
        let expect: Vec<(char, usize)> = (0..45).map(|i| ('a', i)).chain((45..90).map(|i| ('b', i))).collect();
        assert_eq!(src, expect);
    }
    // 同じものを重ねても増えない
    let s = Sim::new(PlayerConfig::default());
    let id = s.add(V);
    s.append(id, &ainit).unwrap();
    asegs.iter().for_each(|x| s.append(id, x).unwrap());
    let m = s.ms.borrow().memory_used();
    let r = s.p.buffered();
    asegs.iter().for_each(|x| s.append(id, x).unwrap());
    assert_eq!(s.ms.borrow().memory_used(), m);
    assert_eq!(s.p.buffered(), r);
}

/// remove で穴を開けると、そこで止まって waiting。足し直すと続きから最後まで
#[test]
fn remove_then_refill() {
    let name = "360p_main_cabac_b";
    let Some((_, init, segs)) = mux("h264", &format!("{name}.mp4"), true, false) else { return };
    let reference = yuv(name);
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(V);
    s.append(id, &init).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    let m = s.ms.borrow().memory_used();
    s.ms.borrow_mut().remove(id, 1.5, 2.2).unwrap();
    // 1.5 からのキーフレームが消えるので、次のキーフレームまで（=最後まで）消える
    let b = s.p.buffered();
    assert_eq!((b.len(), b.end(0).unwrap()), (1, 1.5));
    assert!(s.ms.borrow().memory_used() < m);
    s.p.play();
    s.run_until(10, 3000, |_| false);
    assert!(s.has(MediaEvent::Waiting));
    assert!(s.p.ready_state() <= ReadyState::HaveCurrentData);
    assert!((s.p.current_time() - 1.5).abs() < 0.11, "{}", s.p.current_time());
    s.append(id, &segs[1]).unwrap();
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 5000, |s| s.p.ended()));
    let idx: Vec<usize> = s.frames.iter().map(|f| index_in(f, &reference).unwrap()).collect();
    assert_eq!(idx, (0..90).collect::<Vec<_>>());
    assert!(s.count(MediaEvent::Playing) >= 2);
}

/// 上限を超える追加は QuotaExceeded。再生が進めば前の分を捨てて受けられる
#[test]
fn quota_exceeded_and_eviction() {
    let Some((_, init, segs)) = mux("mp4", "plain_640x360.mp4", true, true) else { return };
    let total: usize = segs.iter().map(|x| x.len()).sum();
    let quota = total / 2;
    let mut s = Sim::new(PlayerConfig::default());
    s.ms.borrow_mut().set_quota(quota);
    let id = s.add(AV);
    s.append(id, &init).unwrap();
    let mut next = 0;
    let mut refused = 0;
    s.p.play();
    let mut guard = 0;
    while next < segs.len() {
        guard += 1;
        assert!(
            guard < 500,
            "進まない: t={} used={} next={next} rs={:?}",
            s.p.current_time(),
            s.ms.borrow().memory_used(),
            s.p.ready_state()
        );
        match s.append(id, &segs[next]) {
            Ok(()) => next += 1,
            Err(Error::QuotaExceeded) => refused += 1,
            Err(e) => panic!("{e:?}"),
        }
        assert!(s.ms.borrow().memory_used() <= quota);
        s.run_until(10, 100, |_| false);
    }
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 20_000, |s| s.p.ended()));
    println!("quota {quota} total {total} refused {refused} frames {}", s.frames.len());
    assert!(refused > 0);
    assert_eq!(s.frames.len(), 180);
    assert_eq!(s.underrun, 0);
    // 1 回で上限を超えるものは受けない
    let s = Sim::new(PlayerConfig::default());
    s.ms.borrow_mut().set_quota(5000);
    let id = s.add(AV);
    s.append(id, &init).unwrap();
    assert_eq!(s.append(id, &segs[0]), Err(Error::QuotaExceeded));
}

/// 復号が間に合わないとき、映像を落としても音声は止めず、ずれも広がらない
#[test]
fn slow_decoding_keeps_av_sync() {
    let Some((_, init, segs)) = mux("mp4", "plain_640x360.mp4", true, true) else { return };
    for (dt, budget) in [(50u64, 1usize), (100, 1), (16, 1)] {
        let cfg = PlayerConfig { max_decode_per_tick: budget, ..PlayerConfig::default() };
        let mut s = Sim::new(cfg);
        s.keep_frames = false;
        let id = s.add(AV);
        s.append(id, &init).unwrap();
        segs.iter().for_each(|x| s.append(id, x).unwrap());
        s.ms.borrow_mut().end_of_stream(None).unwrap();
        s.run_until(dt, 3000, |s| s.p.ready_state() >= ReadyState::HaveEnoughData);
        s.p.play();
        let start = s.now;
        assert!(s.run_until(dt, 20_000, |s| s.p.ended()));
        let elapsed = (s.now - start) as f64 / 1000.0;
        let lags: Vec<f64> = s.shown_at.iter().map(|(t, f)| t - f).collect();
        let max_lag = lags.iter().cloned().fold(0.0, f64::max);
        let late_half = lags[lags.len() / 2..].iter().cloned().fold(0.0, f64::max);
        let q = s.p.quality();
        println!(
            "tick {dt}ms budget {budget}: shown {} dropped {} max lag {max_lag:.3} (後半 {late_half:.3}) elapsed {elapsed:.2} underrun {}",
            lags.len(),
            q.dropped_video_frames,
            s.underrun
        );
        // 時計は音声のまま進み、途切れない
        assert_eq!(s.underrun, 0, "音が途切れた");
        assert!(elapsed < s.p.duration() + 0.3);
        // 表示が再生位置より前（未来のフレームは出さない）で、遅れは 1 GOP（約 1 秒）を超えない
        assert!(lags.iter().all(|&l| l >= -0.001));
        assert!(max_lag < 1.1, "{max_lag}");
        if dt <= 16 {
            assert!(q.dropped_video_frames < 180);
        } else {
            assert!(q.dropped_video_frames > 0);
        }
    }
}

/// 音声だけ・機器なし（壁時計）
#[test]
fn audio_only_without_device() {
    let Some((t, init, segs)) = mux("aac", "music44_st_128.m4a", false, true) else { return };
    let mut s = Sim::new(PlayerConfig::default());
    s.device = false;
    let id = s.add("audio/mp4; codecs=\"mp4a.40.2\"");
    s.append(id, &init).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    s.p.play();
    let start = s.now;
    assert!(s.run_until(10, 20_000, |s| s.p.ended()));
    let el = (s.now - start) as f64 / 1000.0;
    let d = t[0].samples.len() as f64 * 1024.0 / 44100.0;
    assert!((el - d).abs() < 0.05 && (s.p.duration() - d).abs() < 0.001, "{el} {d}");
    assert!(s.pcm.concat().is_empty());
}

/// 再生速度・音量・一時停止
#[test]
fn rate_volume_pause() {
    let Some((_, init, segs)) = mux("aac", "music48_st_160.m4a", false, true) else { return };
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add("audio/mp4; codecs=\"mp4a.40.2\"");
    s.append(id, &init).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    s.p.play();
    s.run_until(10, 1000, |_| false);
    let t0 = s.p.current_time();
    s.p.set_playback_rate(2.0).unwrap();
    s.run_until(10, 1000, |_| false);
    let t1 = s.p.current_time();
    assert!((t1 - t0 - 2.0).abs() < 0.2, "{}", t1 - t0);
    s.p.pause();
    s.run_until(10, 500, |_| false);
    assert_eq!(s.p.current_time(), t1.max(s.p.current_time()));
    let t2 = s.p.current_time();
    s.run_until(10, 500, |_| false);
    assert_eq!(s.p.current_time(), t2);
    assert!(s.has(MediaEvent::Pause) && s.has(MediaEvent::RateChange));
    s.p.set_volume(0.5).unwrap();
    s.p.set_playback_rate(1.0).unwrap();
    s.p.set_muted(true);
    let n = s.pcm.concat().len();
    s.p.play();
    s.run_until(10, 300, |_| false);
    let all = s.pcm.concat();
    assert!(all.len() > n && all[n..].iter().all(|&v| v == 0));
    assert!(s.p.set_volume(1.5).is_err() && s.p.set_playback_rate(-1.0).is_err());
}

/// timestampOffset・append window・mode
#[test]
fn offset_and_window() {
    let Some((_, init, segs)) = mux("aac", "music48_st_160.m4a", false, true) else { return };
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add("audio/mp4; codecs=\"mp4a.40.2\"");
    let ms = s.ms.clone();
    ms.borrow_mut().set_timestamp_offset(id, 10.0).unwrap();
    ms.borrow_mut().set_append_window_start(id, 10.5).unwrap();
    ms.borrow_mut().set_append_window_end(id, 12.0).unwrap();
    s.append(id, &init).unwrap();
    segs.iter().for_each(|x| s.append(id, x).unwrap());
    let b = ms.borrow().buffered_us(id);
    assert_eq!(b.len(), 1);
    let (a, e) = b.get(0).unwrap();
    println!("{a} {e}");
    // 始まりは窓に合わせて切る（音声）、終わりは窓を超える標本を落とす
    assert_eq!(a, 10_500_000);
    assert!(e <= 12_000_000 && e > 11_970_000);
    assert_eq!(ms.borrow_mut().set_mode(id, true), Err(Error::NotSupported));
    assert_eq!(ms.borrow_mut().set_append_window_start(id, 13.0), Err(Error::Type));
    // 長さ
    assert_eq!(ms.borrow_mut().set_duration(5.0), Err(Error::InvalidState));
    ms.borrow_mut().set_duration(100.0).unwrap();
    s.tick(10);
    assert_eq!(s.p.duration(), 100.0);
    assert!(s.has(MediaEvent::DurationChange));
    ms.borrow_mut().end_of_stream(None).unwrap();
    assert!((ms.borrow().duration() - e as f64 / 1e6).abs() < 1e-9);
    // ended のあとの追加で open に戻る
    s.append(id, &segs[0]).unwrap();
    assert_eq!(ms.borrow().ready_state(), SourceReadyState::Open);
    let ev = ms.borrow_mut().take_events();
    assert!(
        ev.contains(&SourceEvent::SourceEnded) && ev.iter().filter(|e| **e == SourceEvent::SourceOpen).count() == 2
    );
    // detach で closed
    s.p.detach();
    assert_eq!(ms.borrow().ready_state(), SourceReadyState::Closed);
    assert_eq!(ms.borrow_mut().append(id, &segs[0]), Err(Error::InvalidState));
}

/// 壊れた入力・でたらめな操作でパニックしない
#[test]
fn robustness() {
    let Some(data) = need("mp4", "frag_all.mp4") else { return };
    let mut rng = Lcg(99);
    let rounds: usize = std::env::var("MEDIA_FUZZ_ROUNDS").ok().and_then(|x| x.parse().ok()).unwrap_or(60);
    for round in 0..rounds {
        let mut d = data.clone();
        let flips = 1 + rng.next(if round % 2 == 0 { 8 } else { 200 });
        for _ in 0..flips {
            let i = rng.next(d.len());
            d[i] = rng.next(256) as u8;
        }
        if round % 5 == 0 {
            d.truncate(rng.next(d.len()));
        }
        let mut s = Sim::new(PlayerConfig { max_decode_per_tick: 4, ..PlayerConfig::default() });
        let id = s.add(AV);
        s.p.play();
        let mut p = 0;
        while p < d.len() {
            let n = (1 + rng.next(30000)).min(d.len() - p);
            let r = s.append(id, &d[p..p + n]);
            p += n;
            match rng.next(12) {
                0 => s.p.seek(rng.next(7000) as f64 / 1000.0),
                1 => {
                    let _ = s.ms.borrow_mut().remove(
                        id,
                        rng.next(3000) as f64 / 1000.0,
                        3.0 + rng.next(4000) as f64 / 1000.0,
                    );
                }
                2 => {
                    let _ = s.ms.borrow_mut().abort(id);
                }
                3 => s.p.pause(),
                4 => s.p.play(),
                5 => {
                    let _ = s.p.set_playback_rate(rng.next(4) as f64 * 0.5);
                }
                _ => {}
            }
            s.run_until(10, 30 + rng.next(200) as u64, |_| false);
            if matches!(r, Err(Error::Parse(_))) {
                break;
            }
        }
        let _ = s.ms.borrow_mut().end_of_stream(None);
        s.run_until(10, 8000, |s| s.p.ended() || s.p.error().is_some());
    }
    // でたらめなバイト列
    for _ in 0..30 {
        let mut s = Sim::new(PlayerConfig::default());
        let id = s.add(AV);
        let mut init = data[..1132.min(data.len())].to_vec();
        let n = rng.next(4000);
        init.extend((0..n).map(|_| rng.next(256) as u8));
        let _ = s.append(id, &init);
        s.p.play();
        s.run_until(10, 300, |_| false);
    }
}

/// 先のセグメントを先に足してから、手前を足す（順不同の追加）
#[test]
fn out_of_order_appends() {
    let Some((_, init, segs)) = mux("mp4", "plain_640x360.mp4", true, true) else { return };
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add(AV);
    s.append(id, &init).unwrap();
    s.append(id, &segs[4]).unwrap();
    s.append(id, &segs[2]).unwrap();
    s.p.play();
    s.run_until(10, 300, |_| false);
    assert_eq!(s.p.ready_state(), ReadyState::HaveMetadata);
    for k in [0, 1, 3, 5, 6] {
        if let Some(x) = segs.get(k) {
            s.append(id, x).unwrap();
        }
        s.run_until(10, 50, |_| false);
    }
    s.ms.borrow_mut().end_of_stream(None).unwrap();
    assert!(s.run_until(10, 20_000, |s| s.p.ended()));
    assert_eq!(s.frames.len(), 180);
    assert_eq!(s.underrun, 0);
    let pcm = s.pcm.concat().len() as f64 / 2.0 / 48000.0;
    assert!((pcm - s.p.duration()).abs() < 0.05, "{pcm}");
}

/// スクリプトが動いている間は、音とフレームだけが進む
#[test]
fn advances_behind_a_long_script() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../web/tests/media/tone.mp4")).unwrap();
    let mut s = Sim::new(PlayerConfig { audio_ahead_ms: 100, ..PlayerConfig::default() });
    s.ms = std::rc::Rc::new(std::cell::RefCell::new(MediaSource::from_mp4(&bytes, Limits::default(), DEFAULT_QUOTA).unwrap()));
    s.p.attach(s.ms.clone());
    s.p.play();
    assert!(s.run_until(10, 500, |s| s.p.current_time() > 0.2));
    let (time, size, ready) = (s.p.current_time(), s.p.video_size(), s.p.ready_state());
    let (mut samples, mut frames) = (0, 0);
    for _ in 0..50 {
        s.now += 10;
        s.queued = s.queued.saturating_sub(480);
        let t = s.p.advance(s.now, Some(s.queued));
        assert!(t.events.is_empty() && !t.stop_audio);
        s.queued += t.pcm.len() / 2;
        samples += t.pcm.len() / 2;
        frames += t.frame.is_some() as usize;
        assert!(s.queued > 0, "音が途切れた");
        assert_eq!((s.p.current_time(), s.p.video_size(), s.p.ready_state()), (time, size, ready));
    }
    assert!(samples >= 480 * 45, "{samples}");
    assert!(frames > 1, "{frames}");
    // 次の tick で追いつく
    s.tick(0);
    assert!((s.p.current_time() - time - 0.5).abs() < 0.05, "{time} → {}", s.p.current_time());
    // 止めると、進まない
    s.p.advance(s.now, Some(s.queued));
    s.p.pause();
    let time = s.p.current_time();
    let t = s.p.advance(s.now + 100, Some(0));
    assert!(t.pcm.is_empty() && t.frame.is_none());
    assert_eq!(s.p.current_time(), time);
}

/// 再生中に音量などを変えると、先に出した音を捨てて、鳴っていた所から同じ長さだけ作り直す
#[test]
fn changes_apply_to_queued_audio() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../web/tests/media/tone.mp4")).unwrap();
    let cfg = PlayerConfig { audio_ahead_ms: 300, ..PlayerConfig::default() };
    let changes: [fn(&mut Player); 3] = [|p| p.set_muted(true), |p| p.set_volume(0.5).unwrap(), |p| p.set_playback_rate(1.5).unwrap()];
    for change in changes {
        let mut s = Sim::new(cfg.clone());
        s.ms = std::rc::Rc::new(std::cell::RefCell::new(MediaSource::from_mp4(&bytes, Limits::default(), DEFAULT_QUOTA).unwrap()));
        s.p.attach(s.ms.clone());
        s.p.play();
        assert!(s.run_until(10, 500, |s| s.p.current_time() > 0.2));
        let (time, before) = (s.p.current_time(), s.pcm.len());
        change(&mut s.p);
        s.tick(100);
        assert_eq!(s.pcm.len(), before + 1, "先に出した音を捨てる");
        assert!(s.queued >= 48 * 290, "{}", s.queued);
        assert!((s.p.current_time() - time - 0.1).abs() < 0.01, "{time} → {}", s.p.current_time());
        // 続けて変える間は、作り直さずに進める
        let (time, before) = (s.p.current_time(), s.pcm.len());
        for i in 0..20 {
            s.p.set_volume(f64::from(i) / 40.0).unwrap();
            s.p.set_playback_rate(1.0 + f64::from(i) / 100.0).unwrap();
            s.tick(10);
        }
        assert_eq!(s.pcm.len(), before);
        assert!(s.p.current_time() - time > 0.15, "{}", s.p.current_time() - time);
        s.tick(50);
        assert_eq!(s.pcm.len(), before + 1);
        // 終わった後や止めた後は、列にほかの要素の音があるかもしれないので、捨てない
        assert!(s.run_until(10, 2000, |s| s.p.ended()));
        s.p.set_muted(false);
        change(&mut s.p);
        assert!(!s.p.tick(s.now + 100, None).stop_audio);
    }
}

/// 音の機器をほかの要素に渡した後は、音量を変えても止めても、列の音を捨てない。戻ってきたら、今の位置から出す
#[test]
fn hands_the_device_over() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../web/tests/media/tone.mp4")).unwrap();
    let mut s = Sim::new(PlayerConfig { audio_ahead_ms: 300, ..PlayerConfig::default() });
    s.ms = std::rc::Rc::new(std::cell::RefCell::new(MediaSource::from_mp4(&bytes, Limits::default(), DEFAULT_QUOTA).unwrap()));
    s.p.attach(s.ms.clone());
    s.p.play();
    assert!(s.run_until(10, 500, |s| s.p.current_time() > 0.1));
    assert!(s.p.advance(s.now + 10, None).frame.is_none());
    let time = s.p.current_time();
    for i in 0..30 {
        s.now += 10;
        if i == 5 {
            s.p.set_muted(true);
            s.p.set_volume(0.5).unwrap();
        }
        let t = s.p.tick(s.now, None);
        assert!(!t.stop_audio && t.pcm.is_empty());
    }
    let now = s.p.current_time();
    assert!((now - time - 0.3).abs() < 0.03, "{time} → {now}");
    // 戻ってきた。列にはほかの要素の音が残っていない
    assert!(s.p.advance(s.now, Some(0)).pcm.is_empty());
    let t = s.p.tick(s.now, Some(0));
    assert!(!t.stop_audio && t.pcm.len() / 2 >= 48 * 290);
    let t = s.p.tick(s.now + 100, Some(t.pcm.len() / 2 - 4800));
    assert!(!t.stop_audio);
    assert!((s.p.current_time() - now - 0.1).abs() < 0.03, "{now} → {}", s.p.current_time());
    s.p.tick(s.now + 110, None);
    s.p.pause();
    assert!(!s.p.tick(s.now + 120, None).stop_audio);
}
