// ホストが渡す要素の状態で、状態の擬似クラスが判定されること

use engine::css::*;
use engine::{Document, ElementState, NodeId, NodeKind, names};

fn by_id(d: &Document, id: &str) -> NodeId {
    d.descendants(d.root()).find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::ID) == Some(id)).unwrap()
}

fn red(styles: &Styles, n: NodeId) -> bool {
    styles.get(n).unwrap().text.color == Color::from_rgba(255, 0, 0, 255)
}

fn same(d: &Document, a: &Styles, b: &Styles) {
    for n in d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element) {
        assert_eq!(a.get(n).map(|s| s.text.color), b.get(n).map(|s| s.text.color));
        assert_eq!(a.get(n).map(|s| s.boxs.display), b.get(n).map(|s| s.boxs.display));
    }
}

const CSS: &str = ":valid{color:red} :invalid{color:red} :user-invalid{color:red} :in-range{color:red} :out-of-range{color:red} \
    :indeterminate{color:red} :default{color:red} :autofill{color:red} :modal{color:red} :open{color:red} :popover-open{color:red} \
    :state(foo){color:red}";

#[test]
fn state_classes_follow_host_state() {
    let mut d = engine::parse(b"<!doctype html><html><body><div id=a></div><input id=b><div id=c><p id=d></p></div></body></html>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(CSS, Origin::Author, None);
    sheets.add("#c:has(:valid){background-color:blue} :is(#b):checked{color:red} #d:disabled{color:red} #d:enabled{color:blue}", Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let st = States::default();
    let mut styles = cascade.compute_live(&d, &st);
    let a = by_id(&d, "a");
    assert!(!red(&styles, a));
    for (bit, name) in [
        (ElementState::VALID, "valid"),
        (ElementState::INVALID, "invalid"),
        (ElementState::USER_INVALID, "ui"),
        (ElementState::IN_RANGE, "ir"),
        (ElementState::OUT_OF_RANGE, "or"),
        (ElementState::INDETERMINATE, "ind"),
        (ElementState::DEFAULT, "def"),
        (ElementState::AUTOFILL, "af"),
        (ElementState::MODAL, "m"),
        (ElementState::OPEN, "o"),
        (ElementState::POPOVER_OPEN, "po"),
    ] {
        d.set_element_state(a, bit);
        let ch = d.take_changes();
        cascade.update(&mut styles, &d, &st, &ch);
        assert!(red(&styles, a), "{name}");
        same(&d, &styles, &cascade.compute(&d, &st));
        d.clear_element_state(a);
        let ch = d.take_changes();
        cascade.update(&mut styles, &d, &st, &ch);
        assert!(!red(&styles, a), "{name} off");
    }
    d.set_custom_states(a, &["foo"]);
    let ch = d.take_changes();
    cascade.update(&mut styles, &d, &st, &ch);
    assert!(red(&styles, a));
    d.set_custom_states(a, &[]);
    let ch = d.take_changes();
    cascade.update(&mut styles, &d, &st, &ch);
    assert!(!red(&styles, a));
    // 部品の状態は、属性と、入力された値で決まる
    let b = by_id(&d, "b");
    let mut step = |d: &mut Document, want: bool| {
        let ch = d.take_changes();
        cascade.update(&mut styles, d, &st, &ch);
        assert_eq!(red(&styles, b), want);
        same(d, &styles, &cascade.compute(d, &st));
    };
    d.set_attr(b, names::CHECKED, "");
    step(&mut d, false);
    d.set_attr(b, names::TYPE, "checkbox");
    step(&mut d, true);
    d.set_user_value(b, "");
    step(&mut d, false);
    d.set_user_value(b, "1");
    step(&mut d, true);
    // :dir()
    sheets_dir_check();
    // :has() の中
    let c = by_id(&d, "c");
    let d_ = by_id(&d, "d");
    d.set_element_state(d_, ElementState::VALID);
    let ch = d.take_changes();
    cascade.update(&mut styles, &d, &st, &ch);
    assert_eq!(styles.get(c).unwrap().border.background_color, Color::from_rgba(0, 0, 255, 255));
    same(&d, &styles, &cascade.compute(&d, &st));
}

fn sheets_dir_check() {
    let mut d = engine::parse(b"<!doctype html><html><body><div id=a><p id=b></p></div></body></html>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(":dir(rtl){background-color:red}", Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let st = States::default();
    let mut styles = cascade.compute_live(&d, &st);
    let (a, b) = (by_id(&d, "a"), by_id(&d, "b"));
    d.set_element_state(a, ElementState::DIR_RTL);
    d.set_element_state(b, ElementState::DIR_LTR);
    let ch = d.take_changes();
    cascade.update(&mut styles, &d, &st, &ch);
    let bg = |n: NodeId| styles.get(n).unwrap().border.background_color == Color::from_rgba(255, 0, 0, 255);
    assert!(bg(a) && !bg(b));
    same(&d, &styles, &cascade.compute(&d, &st));
}

#[test]
fn form_state_classes() {
    let mut d = engine::parse(
        b"<!doctype html><fieldset id=f><legend><input id=l></legend><input id=i placeholder=x></fieldset><select id=s><option id=o1>a<option id=o2>b</select><details id=t></details><progress id=p></progress>",
    );
    let mut sheets = StyleSheets::with_ua();
    sheets.add("input:disabled{color:red} input:placeholder-shown{opacity:.5} option:checked{color:red} :open{color:red} :indeterminate{color:red}", Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let st = States::default();
    let mut styles = cascade.compute_live(&d, &st);
    let ids = ["l", "i", "o1", "o2", "t", "p"].map(|id| by_id(&d, id));
    let mut step = |d: &mut Document, want: [bool; 6]| {
        let ch = d.take_changes();
        cascade.update(&mut styles, d, &st, &ch);
        assert_eq!(ids.map(|n| red(&styles, n)), want);
        same(d, &styles, &cascade.compute(d, &st));
        styles.get(ids[1]).unwrap().boxs.opacity < ONE
    };
    assert!(step(&mut d, [false, false, true, false, false, true]));
    let f = by_id(&d, "f");
    d.set_attr(f, names::DISABLED, "");
    assert!(step(&mut d, [false, true, true, false, false, true]));
    d.remove_attr(f, names::DISABLED);
    d.set_user_value(ids[1], "v");
    d.set_attr(ids[4], names::OPEN, "");
    d.set_attr(ids[5], names::VALUE, "1");
    assert!(!step(&mut d, [false, false, true, false, true, false]));
}
