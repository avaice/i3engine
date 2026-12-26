//! 映像を別のスレッドで復号しても、tick の中で復号したときと同じフレームになる。
//! 素材は ffmpeg の testsrc（64×64、3 秒、20 フレームごとにキーフレーム、B フレームあり）
mod common;
use common::*;
use media::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

static JOBS: LazyLock<Mutex<Sender<Job>>> = LazyLock::new(|| {
    let (jobs, queue) = channel::<Job>();
    std::thread::spawn(move || {
        for job in queue {
            job();
        }
    });
    Mutex::new(jobs)
});

fn background(job: Job) {
    JOBS.lock().unwrap().send(job).unwrap();
}

/// tick より遅い復号
fn slow(job: Job) {
    background(Box::new(move || {
        std::thread::sleep(Duration::from_millis(3));
        job();
    }));
}

fn open(background: Option<Background>) -> Sim {
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/pattern.mp4")).unwrap();
    let source = MediaSource::from_mp4(&data, Limits::default(), DEFAULT_QUOTA).unwrap();
    let mut s = Sim::new(PlayerConfig { background, ..PlayerConfig::default() });
    s.ms = Rc::new(RefCell::new(source));
    s.p.attach(s.ms.clone());
    s
}

/// 模擬の時計の 5ms ごとに、別のスレッドに 1ms 譲る
fn run(s: &mut Sim, mut done: impl FnMut(&Sim) -> bool) {
    assert!(s.run_until(5, 10_000, |s| {
        std::thread::sleep(Duration::from_millis(1));
        done(s)
    }));
}

fn play(background: Option<Background>) -> Sim {
    let mut s = open(background);
    s.p.play();
    run(&mut s, |s| s.p.ended());
    s
}

#[test]
fn same_frames() {
    let (here, there) = (play(None), play(Some(background)));
    assert_eq!(here.frames.len(), 90);
    assert_eq!(there.frames.len(), 90);
    for (a, b) in here.frames.iter().zip(&there.frames) {
        assert!(a.time == b.time && a.y == b.y && a.u == b.u && a.v == b.v, "{} と {}", a.time, b.time);
    }
}

#[test]
fn seek_while_decoding() {
    let want = play(None);
    let mut s = open(Some(slow));
    s.p.play();
    for t in [2.0, 0.5, 2.5, 1.0, 1.7] {
        // 復号の途中で飛ぶ
        s.tick(5);
        s.p.seek(t);
        s.tick(5);
        s.frames.clear();
        s.p.seek(t + 0.1);
        run(&mut s, |s| !s.p.seeking() && !s.frames.is_empty());
        let first = &s.frames[0];
        let same = want.frames.iter().find(|f| f.time == first.time).unwrap();
        assert!(first.y == same.y, "{t}: {} のフレームが違う", first.time);
        assert!(first.time <= t + 0.1 && t + 0.1 < first.time + 0.05, "{t}: {}", first.time);
    }
    run(&mut s, |s| s.p.ended());
}

#[test]
fn drop_while_decoding() {
    for _ in 0..20 {
        let mut s = open(Some(slow));
        s.p.play();
        s.tick(5);
        s.tick(5);
    }
}
