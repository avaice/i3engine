// canPlayType・色変換・周波数変換・エラー
mod common;
use common::*;
use media::*;

#[test]
fn can_play_type_table() {
    for (m, want) in [
        ("video/mp4; codecs=\"avc1.42E01E\"", "probably"),
        ("video/mp4; codecs=\"avc1.4d401f, mp4a.40.2\"", "probably"),
        ("video/mp4; codecs=\"avc1.640028\"", "probably"),
        ("video/mp4; codecs=\"avc1.640029\"", ""),
        ("video/mp4; codecs=\"avc1.6e001e\"", ""),
        ("audio/mp4; codecs=\"mp4a.40.2\"", "probably"),
        ("audio/mp4; codecs=\"mp4a.40.5\"", ""),
        ("audio/mp4; codecs=\"mp4a.40.29\"", ""),
        ("audio/mp4; codecs=\"avc1.42E01E\"", ""),
        ("video/mp4", "maybe"),
        ("audio/mp4", "maybe"),
        ("video/webm; codecs=\"vp9\"", ""),
        ("video/webm; codecs=\"vp09.00.10.08\"", ""),
        ("video/mp4; codecs=\"av01.0.05M.08\"", ""),
        ("audio/webm; codecs=\"opus\"", ""),
        ("audio/mp4; codecs=\"opus\"", ""),
        ("video/mp4; codecs=\"hev1.1.6.L93.B0\"", ""),
        ("", ""),
        ("garbage", ""),
    ] {
        assert_eq!(can_play_type(m), want, "{m}");
    }
    assert!(is_type_supported("video/mp4; codecs=\"avc1.4d401e\"; width=854; height=480; framerate=30"));
    assert!(is_type_supported("video/mp4; codecs=\"avc1.4d401e\"; width=720; height=1280"));
    assert!(!is_type_supported("video/mp4; codecs=\"avc1.640028\"; width=1920; height=1080"));
    assert!(!is_type_supported("video/mp4; codecs=\"avc1.4d401e\"; framerate=60"));
    assert!(!is_type_supported("video/webm; codecs=\"vp9\""));
    let mut ms = MediaSource::new();
    assert_eq!(ms.add_source_buffer("video/mp4; codecs=\"avc1.4d401e\""), Err(Error::InvalidState));
    let mut p = Player::new(PlayerConfig::default());
    let rc = std::rc::Rc::new(std::cell::RefCell::new(ms));
    p.attach(rc.clone());
    ms = std::mem::take(&mut *rc.borrow_mut());
    assert_eq!(ms.ready_state(), SourceReadyState::Open);
    assert_eq!(ms.add_source_buffer("video/webm; codecs=\"vp9\""), Err(Error::NotSupported));
    assert!(ms.add_source_buffer("video/mp4; codecs=\"avc1.4d401e\"").is_ok());
    assert!(ms.add_source_buffer("audio/mp4; codecs=\"mp4a.40.2\"").is_ok());
    assert_eq!(ms.add_source_buffer("audio/mp4; codecs=\"mp4a.40.2\""), Err(Error::QuotaExceeded));
}

fn float_rgb(y: u8, u: u8, v: u8, m: Matrix, full: bool) -> [f64; 3] {
    let (kr, kb) = if m == Matrix::Bt601 { (0.299, 0.114) } else { (0.2126, 0.0722) };
    let kg = 1.0 - kr - kb;
    let (yy, uu, vv) = if full {
        (y as f64, u as f64 - 128.0, v as f64 - 128.0)
    } else {
        ((y as f64 - 16.0) * 255.0 / 219.0, (u as f64 - 128.0) * 255.0 / 224.0, (v as f64 - 128.0) * 255.0 / 224.0)
    };
    let r = yy + 2.0 * (1.0 - kr) * vv;
    let b = yy + 2.0 * (1.0 - kb) * uu;
    let g = (yy - kr * r - kb * b) / kg;
    [r, g, b].map(|x| x.round().clamp(0.0, 255.0))
}

#[test]
fn color_conversion_matches_float() {
    let mut rng = Lcg(5);
    for m in [Matrix::Bt601, Matrix::Bt709] {
        for full in [false, true] {
            for layout in [PixelLayout::BGRA, PixelLayout::RGBA, PixelLayout::XRGB] {
                let c = Converter::new(m, full, layout);
                let (w, h) = (16, 8);
                let y: Vec<u8> = (0..w * h).map(|_| rng.next(256) as u8).collect();
                let u: Vec<u8> = (0..w * h / 4).map(|_| rng.next(256) as u8).collect();
                let v: Vec<u8> = (0..w * h / 4).map(|_| rng.next(256) as u8).collect();
                let src = Yuv { width: w, height: h, y: &y, u: &u, v: &v, y_stride: w, c_stride: w / 2 };
                let mut dst = vec![0u32; w * h];
                c.convert(&src, &mut dst, w, w, h, Filter::Nearest);
                for py in 0..h {
                    for px in 0..w {
                        let p = dst[py * w + px];
                        let ch = |s: u8| ((p >> s) & 255) as f64;
                        let want =
                            float_rgb(y[py * w + px], u[py / 2 * w / 2 + px / 2], v[py / 2 * w / 2 + px / 2], m, full);
                        for (k, s) in [layout.r, layout.g, layout.b].into_iter().enumerate() {
                            assert!((ch(s) - want[k]).abs() <= 1.0, "{m:?} {full} {:?} {} {}", layout, ch(s), want[k]);
                        }
                        assert_eq!((p >> layout.a) & 255, layout.alpha as u32);
                    }
                }
            }
        }
    }
    // 黒・白・灰
    let c = Converter::new(Matrix::Bt709, false, PixelLayout::XRGB);
    for (yv, want) in [(16u8, 0u32), (235, 0xffffff), (126, 0x808080)] {
        let y = vec![yv; 4];
        let uv = vec![128u8; 1];
        let mut d = vec![0u32; 4];
        c.convert(
            &Yuv { width: 2, height: 2, y: &y, u: &uv, v: &uv, y_stride: 2, c_stride: 1 },
            &mut d,
            2,
            2,
            2,
            Filter::Bilinear,
        );
        assert!(d.iter().all(|&p| p == want), "{yv}: {:x}", d[0]);
    }
}

#[test]
fn scaling_sizes() {
    let (w, h) = (37usize, 21usize);
    let y: Vec<u8> = (0..w * h).map(|i| (i * 7) as u8).collect();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let u = vec![100u8; cw * ch];
    let v = vec![150u8; cw * ch];
    let src = Yuv { width: w, height: h, y: &y, u: &u, v: &v, y_stride: w, c_stride: cw };
    let c = Converter::new(Matrix::Bt601, false, PixelLayout::BGRA);
    for (dw, dh) in [(1, 1), (5, 3), (37, 21), (74, 42), (100, 13), (640, 360), (36, 22)] {
        for f in [Filter::Nearest, Filter::Bilinear] {
            let stride = dw + 3;
            let mut d = vec![0u32; stride * dh];
            c.convert(&src, &mut d, stride, dw, dh, f);
            assert!(d.chunks(stride).all(|r| r[..dw].iter().all(|&p| p >> 24 == 255)));
        }
    }
    // 一様な面は拡大縮小しても一様
    let y = vec![80u8; w * h];
    let src = Yuv { y: &y, ..src };
    let mut a = vec![0u32; 9 * 5];
    c.convert(&src, &mut a, 9, 9, 5, Filter::Bilinear);
    assert!(a.iter().all(|&p| p == a[0]));
    // 小さすぎる出力先は何もしない
    let mut small = vec![0u32; 3];
    c.convert(&src, &mut small, 2, 2, 2, Filter::Nearest);
}

#[test]
fn resampler() {
    // 48kHz はそのまま
    let x: Vec<i16> = (0..4000).map(|i| ((i * 37) % 2000 - 1000) as i16).collect();
    assert_eq!(resample(&x, 48000, 1.0), x);
    // 44.1kHz の 1kHz 正弦波 → 48kHz でも 1kHz（誤差が小さい）
    let sine = |rate: f64, n: usize| -> Vec<i16> {
        (0..n)
            .flat_map(|i| {
                let v = (20000.0 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / rate).sin()) as i16;
                [v, -v]
            })
            .collect()
    };
    let out = resample(&sine(44100.0, 44100), 44100, 1.0);
    assert!((out.len() as i64 / 2 - 48000).abs() <= 2);
    let want = sine(48000.0, 48000);
    let (_, _, snr) = compare_at(&out[..90000], &want, 0);
    println!("1kHz 44.1→48k: snr {snr:.1}");
    assert!(snr > 50.0);
    // 速度 2 倍は長さが半分
    let out = resample(&sine(48000.0, 48000), 48000, 2.0);
    assert!((out.len() as i64 / 2 - 24000).abs() <= 2);
}

#[test]
fn errors() {
    let Some(data) = need("mp4", "frag_all.mp4") else { return };
    // 初期化セグメントの前のメディアセグメント → append error → MEDIA_ERR_SRC_NOT_SUPPORTED
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add("video/mp4; codecs=\"avc1.64001e, mp4a.40.2\"");
    let moof = data.windows(4).position(|w| w == b"moof").unwrap() - 4;
    assert_eq!(s.append(id, &data[moof..]), Err(Error::Parse(ParseError::NoInit)));
    s.tick(10);
    assert_eq!(s.p.error(), Some(MediaErrorCode::SrcNotSupported));
    assert!(s.has(MediaEvent::Error));
    // メタデータのあとの endOfStream("network")
    let mut s = Sim::new(PlayerConfig::default());
    let id = s.add("video/mp4; codecs=\"avc1.64001e, mp4a.40.2\"");
    s.append(id, &data).unwrap();
    s.tick(10);
    s.ms.borrow_mut().end_of_stream(Some(EndOfStreamError::Network)).unwrap();
    s.tick(10);
    assert_eq!(s.p.error(), Some(MediaErrorCode::Network));
    // 途中の HE-AAC（周波数と標本数が 2 倍になる）も同じ長さで鳴る
    if let Some(he) = need("aac", "he_music44_st.m4a") {
        let t = read_tracks(&he, false, true);
        let mut s = Sim::new(PlayerConfig::default());
        let id = s.add("audio/mp4; codecs=\"mp4a.40.2\"");
        s.append(id, &init_segment(&t)).unwrap();
        segments(&t).iter().for_each(|x| s.append(id, x).unwrap());
        s.ms.borrow_mut().end_of_stream(None).unwrap();
        s.p.play();
        assert!(s.run_until(10, 20_000, |s| s.p.ended()));
        assert!((s.pcm.concat().len() as f64 / 2.0 / 48000.0 - s.p.duration()).abs() < 0.1);
    }
}
