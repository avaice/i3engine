//! 360p の fMP4 を再生して、実時間の何倍で回るか（復号 + 色変換）と、再生中のメモリの最大値を出す
//! cargo run --release --example bench [-- 繰り返し回数]
#[path = "../tests/common/mod.rs"]
mod common;
use common::*;
use media::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let n = NOW.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(n, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
    }
}
#[global_allocator]
static A: Counting = Counting;

struct Case {
    name: &'static str,
    krate: &'static str,
    file: &'static str,
    audio: bool,
}

fn run(c: &Case, repeat: usize, out_size: (usize, usize), filter: Filter) {
    let Some(d) = need(c.krate, c.file) else { return };
    let t = read_tracks(&d, true, c.audio);
    let init = init_segment(&t);
    let segs = segments(&t);
    let v = t.iter().find(|x| x.video).unwrap();
    let clip = v.samples.len() as f64 * v.samples[0].dur as f64 / v.timescale as f64;
    let (w, h) = (v.width as usize, v.height as usize);
    let mbps = segs.iter().map(|x| x.len()).sum::<usize>() as f64 * 8.0 / clip / 1e6;
    let mime =
        if c.audio { "video/mp4; codecs=\"avc1.64001e, mp4a.40.2\"" } else { "video/mp4; codecs=\"avc1.64001e\"" };

    let base = NOW.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let mut s = Sim::new(PlayerConfig { max_decode_per_tick: 64, ..PlayerConfig::default() });
    s.keep_frames = false;
    let id = s.add(mime);
    s.append(id, &init).unwrap();
    let (dw, dh) = out_size;
    let mut screen = vec![0u32; dw * dh];
    let mut conv: Option<Converter> = None;
    let (mut t_tick, mut t_conv) = (Duration::ZERO, Duration::ZERO);
    let mut next = 0;
    let total = segs.len() * repeat;
    let mut shown = 0;
    s.p.play();
    loop {
        // 再生位置の 5 秒先まで足す（配信と同じく少しずつ）
        while next < total {
            let ahead = s.ms.borrow().media_buffered_us().last_end().unwrap_or(0) as f64 / 1e6 - s.p.current_time();
            if ahead > 5.0 {
                break;
            }
            let r = next / segs.len();
            s.ms.borrow_mut().set_timestamp_offset(id, r as f64 * clip).unwrap();
            s.append(id, &segs[next % segs.len()]).unwrap();
            next += 1;
            if next == total {
                s.ms.borrow_mut().end_of_stream(None).unwrap();
            }
        }
        // 16ms ごとの tick（時計は模擬。かかった時間だけ測る）
        s.now += 16;
        let c0 = (16 * 48) as usize;
        s.queued = s.queued.saturating_sub(c0);
        let t0 = Instant::now();
        let tk = s.p.tick(s.now, Some(s.queued));
        t_tick += t0.elapsed();
        s.queued += tk.pcm.len() / 2;
        if let Some(f) = tk.frame {
            let t1 = Instant::now();
            let cv = conv.get_or_insert_with(|| f.converter(PixelLayout::XRGB));
            cv.convert(&f.yuv(), &mut screen, dw, dw, dh, filter);
            t_conv += t1.elapsed();
            shown += 1;
        }
        if s.p.ended() || s.p.error().is_some() {
            break;
        }
    }
    let media = s.p.duration();
    let q = s.p.quality();
    let busy = (t_tick + t_conv).as_secs_f64();
    let peak = PEAK.load(Ordering::Relaxed) - base;
    println!(
        "{} {w}x{h} {mbps:.1}Mbps{} → {dw}x{dh} {:?}: {media:.1} 秒を {busy:.2} 秒（復号など {:.2} + 色変換 {:.2}）= 実時間の {:.1} 倍",
        c.name,
        if c.audio { " + AAC" } else { "" },
        filter,
        t_tick.as_secs_f64(),
        t_conv.as_secs_f64(),
        media / busy
    );
    println!(
        "    表示 {shown} / 復号 {} / 落とした {}、1 フレームの色変換 {:.2} ms、メモリの最大 {:.1} MB（標本の保持 {:.1} MB 込み）",
        q.total_video_frames - q.dropped_video_frames,
        q.dropped_video_frames,
        t_conv.as_secs_f64() * 1000.0 / shown.max(1) as f64,
        peak as f64 / 1048576.0,
        s.ms.borrow().memory_used() as f64 / 1048576.0
    );
}

/// h264 の復号器だけのメモリ（内訳の確認用）
fn decoder_memory(krate: &str, file: &str) {
    let Some(d) = need(krate, file) else { return };
    let t = read_tracks(&d, true, false);
    let base = NOW.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let mut dec = h264::Decoder::from_avcc(avcc_of(&t[0])).unwrap();
    for x in &t[0].samples {
        let _ = dec.decode_sample(&x.data, x.pts);
        while dec.next_frame().is_some() {}
    }
    println!("    （h264 の復号器だけで最大 {:.1} MB）", (PEAK.load(Ordering::Relaxed) - base) as f64 / 1048576.0);
}

fn main() {
    let repeat: usize = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(5);
    let cases = [
        Case { name: "mp4/plain_640x360（High・B あり）", krate: "mp4", file: "plain_640x360.mp4", audio: true },
        Case {
            name: "h264/360p_high_cabac_b_hi（High・B あり）",
            krate: "h264",
            file: "360p_high_cabac_b_hi.mp4",
            audio: false,
        },
        Case { name: "h264/360p_base（Baseline）", krate: "h264", file: "360p_base.mp4", audio: false },
    ];
    for c in &cases {
        run(c, repeat, (640, 360), Filter::Nearest);
    }
    decoder_memory("mp4", "plain_640x360.mp4");
    run(&cases[0], repeat, (1280, 720), Filter::Bilinear);
    run(&cases[0], repeat, (426, 240), Filter::Bilinear);
}
