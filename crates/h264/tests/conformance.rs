//! AVFoundation（VideoToolbox）の復号結果とビット単位で比べる。
//! テストデータは tools/gen_testdata.sh で target/testdata/ に作る。なければスキップ
mod common;
use h264::Decoder;

/// 復号して基準と比べる。食い違いがあれば最初の場所を返す
fn check(name: &str) -> Result<usize, String> {
    let Some(mp4) = common::testdata(&format!("{name}.mp4")) else {
        eprintln!("{name}: テストデータがないのでスキップ");
        return Ok(0);
    };
    let reference = std::fs::read(mp4.with_extension("yuv")).unwrap();
    let t = common::read_mp4(&std::fs::read(&mp4).unwrap());
    let mut d = Decoder::from_avcc(&t.avcc).map_err(|e| format!("avcC: {e:?}"))?;
    let mut frames = Vec::new();
    for (i, s) in t.samples.iter().enumerate() {
        d.decode_sample(s, i as i64).map_err(|e| format!("sample {i}: {e:?}"))?;
        while let Some(f) = d.next_frame() {
            frames.push(f);
        }
    }
    d.flush();
    while let Some(f) = d.next_frame() {
        frames.push(f);
    }
    let (w, h) = (frames[0].width as usize, frames[0].height as usize);
    let fsize = w * h + 2 * (w / 2) * (h / 2);
    let nref = reference.len() / fsize;
    if nref != frames.len() {
        return Err(format!("フレーム数 {} != 基準 {}", frames.len(), nref));
    }
    for (i, f) in frames.iter().enumerate() {
        let r = &reference[i * fsize..(i + 1) * fsize];
        let planes = [(&f.y, &r[..w * h], w), (&f.u, &r[w * h..w * h + (w / 2) * (h / 2)], w / 2), (&f.v, &r[w * h + (w / 2) * (h / 2)..], w / 2)];
        for (pi, (a, b, pw)) in planes.iter().enumerate() {
            if let Some(k) = a.iter().zip(b.iter()).position(|(x, y)| x != y) {
                let (x, y) = (k % pw, k / pw);
                let n = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
                return Err(format!("frame {i} (pts {}) plane {pi} x={x} y={y}: {} != {} ({n} 画素)", f.pts, a[k], b[k]));
            }
        }
    }
    Ok(frames.len())
}

macro_rules! conf {
    ($($t:ident),*) => {$(
        #[test]
        fn $t() {
            match check(stringify!($t).trim_start_matches("s_")) {
                Ok(n) => eprintln!("{}: {n} フレーム一致", stringify!($t)),
                Err(e) => panic!("{}: {e}", stringify!($t)),
            }
        }
    )*};
}

conf!(
    qcif_base,
    qcif_base_cavlc_hi,
    qcif_main_cabac_b,
    qcif_main_cavlc_b,
    qcif_high_cabac_b,
    s_360p_base,
    s_360p_main_cavlc_b,
    s_360p_main_cabac_b,
    s_360p_high_cabac_b,
    s_360p_high_cabac_b_hi,
    s_360p_high_cabac_b_lo,
    s_360p_high_cavlc_b,
    s_720p_high_cabac_b,
    s_720p_base,
    crop_high_cabac_b,
    crop_main_cavlc_b,
    vt_hw_high_ref4,
    vt_hw_high_ltr,
    vt_hw_main_slices,
    vt_hw_base_slices,
    vt_hw_high_layers,
    vt_hw_high_fade,
    vt_sw_high_b,
    vt_sw_main_fade,
    vt_sw_base,
    vt_sw_high_cavlc_slices,
    vt_ll_high_ltr,
    vt_ll_base_ltr,
    synth_multiref,
    synth_slices,
    synth_wp_explicit,
    synth_wp_implicit,
    synth_temporal,
    synth_temporal_4x4,
    synth_ltr,
    synth_mix,
    synth_cip_ippp,
    synth_poc2,
    synth_poc1,
    synth_crop
);
