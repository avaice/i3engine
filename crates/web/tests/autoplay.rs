//! 音の出る自動再生（Embedder::autoplay）と、navigator.permissions。期待値は Chromium と同じ
use std::cell::RefCell;
use std::rc::Rc;
use web::media::{self, Autoplay, ControlAction};

struct Host {
    out: Rc<RefCell<Vec<String>>>,
    policy: Autoplay,
    now: Rc<RefCell<f64>>,
    clipboard: Option<bool>,
}
impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        *self.now.borrow()
    }
    fn read_media_file(&mut self, _url: &str) -> Option<Vec<u8>> {
        // ffmpeg の testsrc と sine で作った 1 秒の動画
        Some(include_bytes!("media/tone.mp4").to_vec())
    }
    fn autoplay(&mut self) -> Autoplay {
        self.policy
    }
    fn has_windows(&mut self) -> bool {
        true
    }
    fn has_clipboard_write(&mut self) -> Option<bool> {
        self.clipboard
    }
}

struct Run {
    out: Rc<RefCell<Vec<String>>>,
    now: Rc<RefCell<f64>>,
    page: Box<web::Page>,
    vm: Box<i3engine_js::Vm>,
}

impl Run {
    fn new(policy: Autoplay, body: &str, code: &str) -> Run {
        let (out, now) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(0.0)));
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let host = Host { out: out.clone(), policy, now: now.clone(), clipboard: match policy {
            Autoplay::Allowed => Some(true),
            Autoplay::AfterActivation => None,
            Autoplay::Blocked => Some(false),
        } };
        let page = web::Page::new(&mut vm, engine::parse(body.as_bytes()), Box::new(host));
        web::Page::set_url(&mut vm, "file:///a.html");
        let mut r = Run { out, now, page, vm };
        r.js("const S = (v) => console.log(v.paused ? 'stop' : 'play'), P = (v) => v.play().then(() => S(v), (e) => { console.log(e.name); S(v); })");
        r.js(code);
        r.wait(100);
        r
    }
    fn js(&mut self, code: &str) {
        web::Page::run_script(&mut self.vm, code, "t");
        web::Page::run_timers(&mut self.vm);
    }
    fn wait(&mut self, ms: u32) {
        for _ in 0..ms / 10 {
            *self.now.borrow_mut() += 10.0;
            let now = *self.now.borrow() as u64;
            media::tick(&mut self.vm, now, None, |_| ());
            web::Page::run_timers(&mut self.vm);
        }
    }
    fn take(&mut self) -> String {
        self.out.borrow_mut().drain(..).collect::<Vec<_>>().join(" ")
    }
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn autoplay() {
    use Autoplay::*;
    let new = "const v = document.createElement('video'); v.src = 'a.mp4';";
    for (policy, body, code, then, want) in [
        (Allowed, "", "P(v)", "", "play"),
        (AfterActivation, "", "P(v)", "", "NotAllowedError stop"),
        (Blocked, "", "P(v)", "", "NotAllowedError stop"),
        (AfterActivation, "", "v.volume = 0; P(v)", "", "play"),
        (Blocked, "", "v.muted = true; P(v)", "", "play"),
        // 音を消した再生は、音を出すと止まる
        (AfterActivation, "", "v.muted = true; P(v)", "v.muted = false; S(v); P(v)", "play stop NotAllowedError stop"),
        (AfterActivation, "", "v.volume = 0; P(v)", "v.volume = 1; S(v)", "play stop"),
        (AfterActivation, "", "v.muted = true; v.volume = 0; P(v)", "v.muted = false; S(v); v.volume = 1; S(v)", "play play stop"),
        (Allowed, "", "v.muted = true; P(v)", "v.muted = false; S(v)", "play play"),
        // play() の途中で動くページのコードが音を出しても、抜けられない
        (Blocked, "", "v.muted = true; Object.defineProperty(v, 'loop', { get() { v.muted = false; return false; } }); P(v)", "", "NotAllowedError stop"),
        (Blocked, "", "const w = document.createElement('video'); w.muted = true; const has = w.hasAttribute; w.hasAttribute = (n) => { w.hasAttribute = has; w.src = 'a.mp4'; w.muted = false; return true; }; P(w)", "", "NotAllowedError stop"),
        // autoplay 属性は、データがそろったときに決まる
        (Allowed, "", "v.autoplay = true; S(v)", "S(v)", "stop play"),
        (AfterActivation, "", "v.autoplay = true", "S(v); v.muted = true", "stop"),
        (AfterActivation, "", "v.autoplay = true; v.muted = true", "S(v); v.muted = false; S(v)", "play stop"),
        (Allowed, "", "v.autoplay = true; v.pause()", "S(v)", "stop"),
        // 音声は、音を消しても操作が要る
        (AfterActivation, "", "const a = new Audio('a.mp4'); a.muted = true; P(a)", "", "NotAllowedError stop"),
        // muted 属性は、要素ができたときだけ効く
        (AfterActivation, "<video id=x muted autoplay src=a.mp4></video>", "x.load(); console.log(x.muted, x.cloneNode().muted)", "S(x)", "true true play"),
        (AfterActivation, "<div id=x></div>", "x.innerHTML = '<video muted>'; const e = x.firstChild; e.removeAttribute('muted'); console.log(e.muted)", "", "true"),
        (AfterActivation, "", "v.setAttribute('muted', ''); console.log(v.muted, v.defaultMuted); v.muted = true; v.defaultMuted = false; console.log(v.muted)", "", "false true true"),
    ] {
        let mut r = Run::new(policy, body, &format!("{new} {code}"));
        r.js(then);
        r.wait(100);
        assert_eq!(r.take(), want, "{policy:?} {code} / {then}");
    }

    // 操作のあと
    for (policy, later) in [(AfterActivation, "play play"), (Blocked, "NotAllowedError stop NotAllowedError stop")] {
        let mut r = Run::new(policy, "", new);
        web::input::activate(&mut r.vm);
        r.js("P(v)");
        assert_eq!(r.take(), "play", "{policy:?}");
        // 操作から時間がたっても、一度再生した要素は再開できる
        r.wait(6000);
        r.js("v.pause(); P(v)");
        assert_eq!(r.take(), "play", "{policy:?}");
        r.js("for (let i = 0; i < 2; i++) { const n = document.createElement('video'); n.src = 'b.mp4'; P(n); }");
        let got = r.take();
        let mut words: Vec<_> = got.split(' ').collect();
        words.sort();
        let mut want: Vec<_> = later.split(' ').collect();
        want.sort();
        assert_eq!(words, want, "{policy:?}");
    }

    // 動画のコントロールは、利用者の操作
    let mut r = Run::new(Blocked, "<video id=x controls src=a.mp4></video>", "x.load()");
    let x = r.page.doc.element_by_id(r.page.doc.root(), "x").unwrap();
    assert!(media::control(&r.vm, x, ControlAction::TogglePlayback));
    r.js("S(x); x.pause(); P(x)");
    assert_eq!(r.take(), "play play");
    // 文書への操作として数えれば、ほかの要素も再生できる
    let mut r = Run::new(AfterActivation, "<video id=x controls src=a.mp4></video>", &format!("x.load(); {new}"));
    let x = r.page.doc.element_by_id(r.page.doc.root(), "x").unwrap();
    web::input::activate(&mut r.vm);
    assert!(media::control(&r.vm, x, ControlAction::TogglePlayback));
    r.wait(6000);
    r.js("P(v)");
    assert_eq!(r.take(), "play");
    // 1 回の操作は、コントロールを使っても 1 回分（window.open などが使い切ったものを戻さない）
    let mut r = Run::new(AfterActivation, "<video id=x controls src=a.mp4></video>", "x.load()");
    let x = r.page.doc.element_by_id(r.page.doc.root(), "x").unwrap();
    web::input::activate(&mut r.vm);
    r.js("open('https://example.com/'); console.log(navigator.userActivation.isActive)");
    assert!(media::control(&r.vm, x, ControlAction::TogglePlayback));
    r.js("console.log(navigator.userActivation.isActive)");
    assert_eq!(r.take(), "false false");
    // 利用者が音を消しただけでは、ページがあとで音を出せるようにならない
    for (times, want) in [(1, "NotAllowedError stop"), (2, "play")] {
        let mut r = Run::new(Blocked, "<video id=x controls src=a.mp4></video>", "x.load()");
        let x = r.page.doc.element_by_id(r.page.doc.root(), "x").unwrap();
        for _ in 0..times {
            assert!(media::control(&r.vm, x, ControlAction::ToggleMute));
        }
        r.wait(6000);
        r.js("x.muted = false; P(x)");
        assert_eq!(r.take(), want, "{times}");
    }

    // どの要素のイベントより先に、全要素の音とフレームを渡す
    let mut r = Run::new(Allowed, "<video id=x src=a.mp4></video><video id=y src=a.mp4></video>", "for (const v of [x, y]) { v.onseeked = () => console.log('event'); v.load(); }");
    r.wait(6000);
    r.take();
    r.js("x.currentTime = y.currentTime = 0.3");
    let mut both = false;
    for _ in 0..10 {
        *r.now.borrow_mut() += 10.0;
        let (now, out) = (*r.now.borrow() as u64, r.out.clone());
        media::tick(&mut r.vm, now, None, |_| out.borrow_mut().push("put".into()));
        let got = r.take();
        both |= got.contains("put put event event");
        assert!(!got.contains("event put"), "{got}");
    }
    assert!(both);

    // 最初の再生は、次の tick を待たずに、スクリプトの間に始められる
    let mut r = Run::new(Allowed, "<video id=x src=a.mp4></video>", "x.load()");
    r.wait(3000);
    r.js("x.play()");
    let now = *r.now.borrow() as u64;
    assert!(media::advance(web::page(&r.vm), now, Some(0)).iter().any(|o| !o.pcm.is_empty()));

    // 前にある x を再生すると、音の機器が y から x に替わる。y の残りの音だけを捨てて、x の音は捨てない
    for pause in ["", "x.onplay = () => y.pause()"] {
        let mut r = Run::new(Allowed, "<video id=x src=a.mp4></video><video id=y src=a.mp4></video>", "x.load(); y.load()");
        r.wait(3000);
        let ids = ["x", "y"].map(|id| r.page.doc.element_by_id(r.page.doc.root(), id).unwrap());
        let tick = |r: &mut Run, queued: usize| {
            *r.now.borrow_mut() += 10.0;
            let (now, mut out) = (*r.now.borrow() as u64, Vec::new());
            media::tick(&mut r.vm, now, Some(queued), |o| out.push((o.node, o.pcm.len() / 2, o.stop_audio)));
            out.retain(|o| o.1 > 0 || o.2);
            out
        };
        r.js(&format!("{pause}; y.play()"));
        let out = tick(&mut r, 0);
        assert!(matches!(out[..], [(node, 1.., false)] if node == ids[1]), "{out:?}");
        let queued = out[0].1;
        tick(&mut r, queued - 480);
        r.js("x.play()");
        assert!(media::advance(web::page(&r.vm), *r.now.borrow() as u64, Some(queued)).iter().all(|o| o.pcm.is_empty()));
        let out = tick(&mut r, queued - 480);
        assert!(matches!(out[..], [(node, 4800.., true)] if node == ids[0]), "{out:?}");
        for _ in 0..5 {
            let out = tick(&mut r, out[0].1 - 480);
            assert!(out.iter().all(|&(node, _, stop)| node == ids[0] && !stop), "{out:?}");
        }
        r.js("x.pause()");
        let out = tick(&mut r, 4800);
        assert!(out.iter().any(|o| o.2), "{out:?}");
    }

    let query = "for (const d of [{ name: 'clipboard-write' }, { name: 'x' }, {}]) navigator.permissions.query(d).then((s) => console.log(s.name, s.state), (e) => console.log(e.name))";
    assert_eq!(Run::new(Allowed, "", query).take(), "clipboard-write granted TypeError TypeError");
    assert_eq!(Run::new(AfterActivation, "", query).take(), "clipboard-write prompt TypeError TypeError");
    assert_eq!(Run::new(Blocked, "", query).take(), "clipboard-write denied TypeError TypeError");
    // 文書の決まり（Permissions Policy）で使えない
    let mut denied = Run::new(Allowed, "", "");
    let mut permissions = web::permissions::Permissions::default();
    permissions.declare(&[("permissions-policy".into(), "clipboard-write=()".into())], "null");
    web::Page::set_security(&mut denied.vm, web::security::Context { permissions, ..Default::default() });
    denied.js(query);
    assert_eq!(denied.take(), "clipboard-write denied TypeError TypeError");
}
