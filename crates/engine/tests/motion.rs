// CSS アニメーションとトランジション

use engine::css::{Color, Env, Len, MotionEvent, MotionEventKind as Ev, ONE, Origin, PX, Pseudo, States, StyleSheets, Styles, TransformFn};
use engine::{Document, NodeId, names};

struct Page {
    doc: Document,
    sheets: StyleSheets,
    styles: Option<Styles>,
    now: f64,
}

impl Page {
    fn new(css: &str, html: &str) -> Page {
        let doc = engine::parse(format!("<!DOCTYPE html><body>{html}").as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(css, Origin::Author, None);
        let mut p = Page { doc, sheets, styles: None, now: 0.0 };
        p.doc.take_changes();
        let s = p.sheets.cascade(&Env::default()).compute_moving(&p.doc, &States::default(), 0.0, None);
        p.styles = Some(s);
        p
    }

    fn at(&mut self, now: f64) -> &Styles {
        self.now = now;
        let changes = self.doc.take_changes();
        let s = self.styles.as_mut().unwrap();
        s.set_time(now);
        self.sheets.cascade(&Env::default()).update(s, &self.doc, &States::default(), &changes);
        s
    }

    fn el(&self, id: &str) -> NodeId {
        self.doc.descendants(self.doc.root()).find(|&n| self.doc.attr(n, names::ID) == Some(id)).unwrap()
    }

    fn class(&mut self, id: &str, class: &str) {
        let n = self.el(id);
        self.doc.set_attr(n, names::CLASS, class);
    }

    fn opacity(&mut self, id: &str, now: f64) -> f64 {
        let n = self.el(id);
        self.at(now).get(n).unwrap().boxs.opacity as f64 / ONE as f64
    }

    fn events(&mut self) -> Vec<(Ev, String, f64)> {
        self.styles.as_mut().unwrap().take_motion_events().into_iter().map(|e: MotionEvent| (e.kind, e.name, e.elapsed)).collect()
    }
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.01, "{a} {b}");
}

#[test]
fn fade_in() {
    let mut p = Page::new(
        "@keyframes in { from { opacity: 0 } to { opacity: 1 } } #a { opacity: 0; animation: in 1s linear 100ms forwards }",
        "<p id=a>x",
    );
    near(p.opacity("a", 0.0), 0.0);
    assert!(p.events().is_empty());
    assert_eq!(p.styles.as_ref().unwrap().next_frame(), Some(100.0));
    near(p.opacity("a", 600.0), 0.5);
    assert_eq!(p.events(), [(Ev::AnimationStart, "in".into(), 0.0)]);
    near(p.opacity("a", 1200.0), 1.0);
    assert_eq!(p.events(), [(Ev::AnimationEnd, "in".into(), 1.0)]);
    assert_eq!(p.styles.as_ref().unwrap().next_frame(), None);
    near(p.opacity("a", 9999.0), 1.0);
}

#[test]
fn keyframe_segments() {
    let mut p = Page::new(
        "@keyframes k { 0%, 50% { opacity: .2; color: var(--c) } 75% { opacity: 1; animation-timing-function: step-end } }
         #a { --c: red; opacity: .6; animation: k 1s linear infinite alternate }",
        "<p id=a><b id=b>x</b>",
    );
    near(p.opacity("a", 250.0), 0.2);
    near(p.opacity("a", 625.0), 0.6);
    near(p.opacity("a", 900.0), 1.0);
    near(p.opacity("a", 1500.0), 0.2);
    let b = p.el("b");
    assert_eq!(p.at(1600.0).get(b).unwrap().text.color, Color(0xFF00_00FF));
    assert_eq!(p.events().len(), 2);
}

#[test]
fn inherited_values_reach_children() {
    let mut p = Page::new("@keyframes k { from { color: #000 } to { color: #fff } } #a { animation: k 1s linear }", "<div id=a><p><b id=b>x</b></div>");
    let b = p.el("b");
    assert_eq!(p.at(500.0).get(b).unwrap().text.color, Color(0x8080_80FF));
    assert_eq!(p.at(1000.0).get(b).unwrap().text.color, Color(0x0000_00FF));
}

#[test]
fn transition_on_class_change() {
    let mut p = Page::new(
        "#a { width: 100px; opacity: 1; transition: width 1s linear, opacity .5s linear .5s } #a.x { width: 50%; opacity: 0 }",
        "<p id=a>x<p id=b>y",
    );
    near(p.opacity("a", 0.0), 1.0);
    p.class("a", "x");
    near(p.opacity("a", 100.0), 1.0);
    assert_eq!(p.events().iter().map(|e| e.0).collect::<Vec<_>>(), [Ev::TransitionRun, Ev::TransitionRun, Ev::TransitionStart]);
    let a = p.el("a");
    let s = p.at(600.0);
    assert_eq!(s.resolve(s.get(a).unwrap().size.width, 400 * PX), Some(150 * PX));
    near(p.opacity("a", 850.0), 0.5);
    // 途中で戻すと、かかった分だけの時間で戻る
    p.class("a", "");
    near(p.opacity("a", 850.0), 0.5);
    assert!(p.events().contains(&(Ev::TransitionCancel, "opacity".into(), 0.25)));
    near(p.opacity("a", 1475.0), 0.75);
    near(p.opacity("a", 1600.0), 1.0);
    assert_eq!(p.at(1600.0).get(a).unwrap().size.width, Len::Px(100 * PX));
    assert_eq!(p.styles.as_ref().unwrap().next_frame(), None);
    let ev = p.events();
    assert_eq!(ev.iter().filter(|e| e.0 == Ev::TransitionEnd).count(), 2, "{ev:?}");
}

#[test]
fn transform_functions_and_matrices() {
    let mut p = Page::new(
        "@keyframes spin { to { transform: rotate(360deg) } } @keyframes m { from { transform: translateX(10px) } to { transform: rotate(90deg) } }
         #a { animation: spin 1s linear infinite } #b { animation: m 1s linear }",
        "<p id=a>x<p id=b>y",
    );
    let (a, b) = (p.el("a"), p.el("b"));
    let s = p.at(1250.0);
    let deg = |s: &Styles, n| match s.transform_list(s.get(n).unwrap().border.transform) {
        [TransformFn::Rotate { deg, .. }] => *deg as f64 / ONE as f64,
        l => panic!("{l:?}"),
    };
    near(deg(s, a), 90.0);
    let s = p.at(500.0);
    match s.transform_list(s.get(b).unwrap().border.transform) {
        [TransformFn::Matrix(m)] => {
            near(m[0] as f64 / ONE as f64, 0.7071);
            near(m[1] as f64 / ONE as f64, 0.7071);
            near(m[12] as f64 / ONE as f64, 5.0);
        }
        l => panic!("{l:?}"),
    }
}

#[test]
fn pseudo_elements() {
    let mut p = Page::new(
        "@keyframes k { to { opacity: 0 } } #a::before { content: 'x'; animation: k 1s linear both }
         #b::after { content: ''; width: 0; transition: width 1s linear } #b.x::after { width: 100px }",
        "<p id=a>x<p id=b>y",
    );
    let (a, b) = (p.el("a"), p.el("b"));
    near(p.at(500.0).pseudo(a, Pseudo::Before).unwrap().boxs.opacity as f64 / ONE as f64, 0.5);
    p.class("b", "x");
    p.at(500.0);
    assert_eq!(p.at(1000.0).pseudo(b, Pseudo::After).unwrap().size.width, Len::Px(50 * PX));
    assert_eq!(p.at(1500.0).pseudo(b, Pseudo::After).unwrap().size.width, Len::Px(100 * PX));
    near(p.at(1500.0).pseudo(a, Pseudo::Before).unwrap().boxs.opacity as f64 / ONE as f64, 0.0);
}

#[test]
fn siblings_move_on_their_own() {
    let mut p = Page::new("p { opacity: 1; transition: opacity 1s linear } p.x { opacity: 0 }", "<p id=a>x<p id=b>x<p id=c>x");
    p.class("a", "x");
    p.at(0.0);
    p.class("b", "x");
    p.at(500.0);
    near(p.opacity("a", 500.0), 0.5);
    near(p.opacity("b", 500.0), 1.0);
    near(p.opacity("b", 750.0), 0.75);
    near(p.opacity("c", 750.0), 1.0);
}

#[test]
fn hidden_elements_stop() {
    let mut p = Page::new(
        "@keyframes k { from { opacity: 0 } } #a { animation: k 1s linear } #a.h { display: none }",
        "<p id=a>x",
    );
    near(p.opacity("a", 500.0), 0.5);
    p.class("a", "h");
    p.at(600.0);
    assert_eq!(p.events().last().unwrap().0, Ev::AnimationCancel);
    p.class("a", "");
    near(p.opacity("a", 700.0), 0.0);
    near(p.opacity("a", 1200.0), 0.5);
}

#[test]
fn important_beats_keyframes() {
    let mut p = Page::new("@keyframes k { from { opacity: 0 } } #a { opacity: .7 !important; animation: k 1s linear }", "<p id=a>x");
    near(p.opacity("a", 500.0), 0.7);
}

#[test]
fn serialized() {
    let p = Page::new("#a { animation: 2s ease-in-out .5s infinite k, j; transition: color .2s cubic-bezier(.1, 0, 0, 1), width 1s steps(2, start) }", "<p id=a>x");
    let s = p.styles.as_ref().unwrap();
    let st = s.get(p.el("a")).unwrap();
    for (name, want) in [
        ("animation-name", "k, j"),
        ("animation-duration", "2s, 0s"),
        ("animation-iteration-count", "infinite, 1"),
        ("animation-timing-function", "ease-in-out, ease"),
        ("transition-property", "color, width"),
        ("transition-duration", "0.2s, 1s"),
        ("transition-timing-function", "cubic-bezier(0.1, 0, 0, 1), steps(2, start)"),
    ] {
        assert_eq!(s.serialize(st, name).as_deref(), Some(want), "{name}");
    }
}

#[test]
fn scroll_timelines() {
    use engine::css::{Scroller, Span};
    let css = "@keyframes a{from{opacity:0}to{opacity:1}} div{animation:a linear}
        #r{animation-timeline:scroll(root);animation-range:0 100px} #v{animation:a linear both;animation-timeline:view();animation-range:entry}";
    let mut p = Page::new(css, "<div id=r></div><div id=v></div>");
    let opacity = |p: &mut Page, y: f64| -> [i32; 2] {
        let s = p.styles.as_mut().unwrap();
        assert!(s.scroll_driven());
        s.set_spans(|_, line| {
            assert_eq!(line.scroller == Scroller::Root, !line.view);
            let px = 64.0;
            Some(Span { at: y * px, max: 1000.0 * px, view: 400.0 * px, subject: (500.0 * px, 100.0 * px) })
        });
        let (r, v) = (p.el("r"), p.el("v"));
        let s = p.at(0.0);
        [r, v].map(|n| s.get(n).unwrap().boxs.opacity * 100 / 65536)
    };
    assert_eq!(opacity(&mut p, 0.0), [0, 0]);
    assert_eq!(opacity(&mut p, 50.0), [50, 0]);
    // 範囲を過ぎると、fill がなければ元の値。要素は 100 から見え始めて、200 で見えきる
    assert_eq!(opacity(&mut p, 150.0), [100, 50]);
    assert_eq!(opacity(&mut p, 300.0), [100, 100]);
    assert_eq!(opacity(&mut p, 25.0), [25, 0]);
}

// スクリプトのアニメーション（Element.animate）
#[test]
fn script_effects() {
    use engine::css::{AnimationDirection, FillMode};
    use engine::{Effect, EffectFrame};
    let mut p = Page::new("#a{opacity:.2} #a.x{opacity:.6}", "<p id=a>x");
    let a = p.el("a");
    let frame = |offset: f64, css: &str| EffectFrame { offset, css: css.into(), easing: "linear".into() };
    let effect = Effect {
        id: 1,
        pseudo: String::new(),
        frames: vec![frame(0.0, "opacity:0"), frame(1.0, "opacity:1")],
        duration: 1000.0,
        delay: 100.0,
        end_delay: 0.0,
        count: 1.0,
        iteration_start: 0.0,
        direction: AnimationDirection::Normal,
        fill: FillMode::None,
        easing: "steps(2)".into(),
        local: 0.0,
        since: 1000.0,
        rate: 1.0,
    };
    near(p.opacity("a", 1000.0), 0.2);
    p.doc.set_effect(a, effect.clone());
    near(p.opacity("a", 1050.0), 0.2);
    near(p.opacity("a", 1200.0), 0.0);
    near(p.opacity("a", 1700.0), 0.5);
    // 終わったと伝わるまでは、最後の値のまま
    near(p.opacity("a", 2500.0), 1.0);
    p.doc.set_effect(a, Effect { local: 1100.0, rate: 0.0, ..effect.clone() });
    near(p.opacity("a", 2600.0), 0.2);
    // 止めたものは、時刻が進んでも変わらない。端のないものは、もとの値から始まる
    p.doc.set_effect(a, Effect { local: 600.0, rate: 0.0, easing: "linear".into(), frames: vec![frame(1.0, "opacity:1")], ..effect.clone() });
    near(p.opacity("a", 2700.0), 0.6);
    p.class("a", "x");
    near(p.opacity("a", 9000.0), 0.8);
    p.doc.remove_effect(a, 1);
    near(p.opacity("a", 9100.0), 0.6);
    assert_eq!(p.styles.as_ref().unwrap().next_frame(), None);
}

// 種類の違う変換は、行列を分けてから混ぜる
#[test]
fn mixed_transforms() {
    let mut p = Page::new("@keyframes k{from{transform:rotate(90deg)}to{transform:translateX(100px)}} #a{animation:k 1s linear}", "<p id=a>x");
    let a = p.el("a");
    let s = p.at(500.0);
    let list = s.transform_list(s.get(a).unwrap().border.transform);
    let [TransformFn::Matrix(m)] = list else { panic!("{list:?}") };
    let m = m.map(|v| v as f64 / ONE as f64);
    let h = 0.5f64.sqrt();
    for (i, want) in [(0, h), (1, h), (4, -h), (5, h), (10, 1.0), (12, 50.0), (15, 1.0)] {
        near(m[i], want);
    }
}

// スタイルシートが変わっても、動いているものは続き、キーフレームは新しいものになる
#[test]
fn stylesheets_change_while_moving() {
    let mut p = Page::new("#a { animation: k 1s linear } #b { opacity: 1; transition: opacity 1s linear } #b.x { opacity: 0 }", "<p id=a>x<p id=b>y");
    p.class("b", "x");
    near(p.opacity("b", 0.0), 1.0);
    near(p.opacity("a", 500.0), 1.0);
    let swap = |p: &mut Page, css: &str| {
        p.sheets.add(css, Origin::Author, None);
        let mut changes = p.doc.take_changes();
        changes.sheets = true;
        let cascade = p.sheets.cascade(&Env::default());
        let up = cascade.update(p.styles.as_mut().unwrap(), &p.doc, &States::default(), &changes);
        assert!(!up.damage_all);
    };
    // 後から書かれたキーフレームで動き始める。関係のないトランジションは続く
    swap(&mut p, "@keyframes k { from { opacity: 0 } to { opacity: 1 } }");
    near(p.opacity("b", 750.0), 0.25);
    near(p.opacity("a", 750.0), 0.25);
    // 同じ名前のキーフレームが後から来たら、時刻はそのままで入れ替わる
    swap(&mut p, "@keyframes k { from { opacity: .8 } to { opacity: .4 } }");
    near(p.opacity("a", 1000.0), 0.6);
}

// 論理プロパティは、箱の書く向きに合わせた辺に効く
#[test]
fn logical_properties_follow_the_writing_mode() {
    let mut p = Page::new(
        "@keyframes k { from { margin-inline-start: 0px } to { margin-inline-start: 100px } }
         div { writing-mode: vertical-rl }
         #a { animation: k 1s linear forwards }
         #b { transition: margin-inline-start 1s linear } #b.on { margin-inline-start: 100px }",
        "<div id=a></div><div id=b></div>",
    );
    p.at(0.0);
    p.class("b", "on");
    p.at(0.0);
    let (a, b) = (p.el("a"), p.el("b"));
    let s = p.at(500.0);
    for n in [a, b] {
        let m = s.get(n).unwrap().size.margin;
        // 上、右、下、左
        assert_eq!((m[0], m[3]), (Len::Px(50 * PX), Len::Px(0)));
    }
}
