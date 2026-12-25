//! アプリ（ブラウザ）が、利用者の操作を文書に伝える入口

use alloc::string::String;

use engine::css::Pseudo;
use engine::{NodeId, NodeKind, names};
use i3engine_js::{Value, Vm};

use crate::events::{self, MouseInit, Target};
use crate::page;

/// activation behavior を持つ要素か
pub(crate) fn has_activation(vm: &Vm, n: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.kind(n) != NodeKind::Element {
        return false;
    }
    let link = (doc.is_html(n, names::A) || doc.is_html(n, names::AREA)) && doc.attr(n, names::HREF).is_some();
    let input = doc.is_html(n, names::INPUT) && !doc.attr(n, names::TYPE).is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
    link || input || doc.is_html(n, names::BUTTON) || doc.is_html(n, names::LABEL) || crate::reflect::is_details_summary(vm, n)
}

/// HTML の interactive content か
pub(crate) fn is_interactive(vm: &Vm, n: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.kind(n) != NodeKind::Element || doc.namespace(n) != engine::Namespace::Html {
        return false;
    }
    match doc.tag(n) {
        names::BUTTON | names::DETAILS | names::EMBED | names::IFRAME | names::LABEL | names::SELECT | names::TEXTAREA => true,
        names::A => doc.attr(n, names::HREF).is_some(),
        names::AUDIO | names::VIDEO => doc.attr(n, names::CONTROLS).is_some(),
        names::IMG => doc.attr(n, names::USEMAP).is_some(),
        names::INPUT => !doc.attr(n, names::TYPE).is_some_and(|t| t.eq_ignore_ascii_case("hidden")),
        _ => false,
    }
}

/// クリックで既定の動作をする要素（target か、その祖先）
fn activation_target(vm: &Vm, target: NodeId) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let mut at = Some(target);
    while let Some(n) = at {
        if has_activation(vm, n) {
            return Some(n);
        }
        at = doc.parent(n);
    }
    None
}

/// Escape の既定の動作（dialog と popover を閉じる）。閉じる相手がなければ false
pub fn escape(vm: &mut Vm) -> bool {
    vm.note_stack();
    let done = crate::dialog::escape(vm);
    events::checkpoint(vm);
    done
}

/// 利用者のクリック（mousedown・mouseup の後に呼ぶ）。click を出し、キャンセルされなければ既定の動作
/// （チェックの切り替え、送信、ラベル、リンクの移動）をする。
/// 既定の動作をした要素（なければ target）を返す。キャンセルされたら None
pub fn click(vm: &mut Vm, target: NodeId, init: &MouseInit) -> Option<NodeId> {
    vm.note_stack();
    if !page(vm).doc.is_alive(target) {
        return None;
    }
    let act = activation_target(vm, target);
    let ok = events::fire_mouse(vm, Target::Node(target), "click", init);
    events::checkpoint(vm);
    if !ok {
        return None;
    }
    Some(act.unwrap_or(target))
}

/// リンクやフォームの行き先（target）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Destination {
    /// この文書の場所
    Here,
    /// この文書の iframe
    Frame(NodeId),
    /// この文書の外（一番上の文書の場所になる）
    Outer,
    /// 新しいウィンドウ（開けないアプリでは、一番上の文書の場所になる）
    New,
}

pub fn destination(doc: &engine::Document, el: NodeId, attr: engine::Atom) -> Destination {
    let target = doc.attr(el, attr).or_else(|| {
        let base = doc.descendants(doc.root()).find(|&n| doc.is_html(n, names::BASE) && doc.attr(n, names::TARGET).is_some())?;
        doc.attr(base, names::TARGET)
    });
    let Some(name) = target.filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("_self")) else { return Destination::Here };
    if ["_top", "_parent"].iter().any(|outer| name.eq_ignore_ascii_case(outer)) {
        return Destination::Outer;
    }
    let frame = doc.descendants(doc.root()).find(|&n| doc.is_html(n, names::IFRAME) && doc.attr(n, names::NAME) == Some(name));
    frame.map_or(Destination::New, Destination::Frame)
}

/// リンクなら、その行き先へ移る（location に任せる）
pub(crate) fn follow_link(vm: &mut Vm, el: NodeId, trusted: bool) {
    let to = destination(&page(vm).doc, el, names::TARGET);
    let raw = {
        let doc = &page(vm).doc;
        if !(doc.is_html(el, names::A) || doc.is_html(el, names::AREA)) {
            return;
        }
        match doc.attr(el, names::HREF) {
            Some(href) => String::from(href),
            None => return,
        }
    };
    let Some(url) = crate::reflect::with_base(vm, |base| crate::url::Url::parse(raw.trim(), base)) else { return };
    if ((trusted || crate::input::active(vm)) && page(vm).embedder.handle_link(&url)) || page(vm).doc.attr(el, names::DOWNLOAD).is_some() {
        return;
    }
    let href = url.href();
    if to == Destination::New && crate::frames::opens(&href) && page(vm).embedder.has_windows() {
        let doc = &page(vm).doc;
        let referrer = !doc.attr(el, names::REL).is_some_and(|rel| rel.split_ascii_whitespace().any(|word| word.eq_ignore_ascii_case("noreferrer")));
        return crate::frames::follow(vm, &href, referrer, trusted);
    }
    let away = match to {
        Destination::Here => None,
        Destination::Frame(frame) => Some(frame.index() as u32),
        Destination::Outer => page(vm).frames.inner().then_some(crate::frames::TOP),
        Destination::New => page(vm).frames.inner().then_some(crate::frames::POPUP),
    };
    if let Some(to) = away {
        return page(vm).embedder.frame_navigate(to, &href);
    }
    let url = vm.new_str(&href);
    vm.roots.push(url);
    crate::location::call_prelude(vm, "followLink", &[url]);
    vm.roots.pop();
}

/// 入力欄の値をアプリが書き換えた（user_value は書き換え済み）。input と change を出す
pub fn edited(vm: &mut Vm, el: NodeId, data: &str) {
    vm.note_stack();
    if !page(vm).doc.is_alive(el) {
        return;
    }
    events::fire_input(vm, Target::Node(el), "input", Some(data), "insertText");
    events::fire(vm, Target::Node(el), "change", true, false);
    events::checkpoint(vm);
}

/// 利用者が入力欄に打つ前のイベント（beforeinput、textInput、変換中なら composition の各イベント）を出す。
/// 編集してよければ true。変換中の文字列は input_type を insertCompositionText に、確定した文字列は insertText にする
pub fn before_input(vm: &mut Vm, el: NodeId, data: Option<&str>, input_type: &str) -> bool {
    vm.note_stack();
    if !page(vm).doc.is_alive(el) {
        return true;
    }
    let target = Target::Node(el);
    let text = data.unwrap_or("");
    let started = page(vm).elems.composing == Some(el);
    let going = input_type == "insertCompositionText";
    let ok = if going || started && input_type == "insertText" {
        if !started {
            page(vm).elems.composing = Some(el);
            events::fire_text(vm, target, "compositionstart", "");
        }
        events::fire_composing(vm, target, "beforeinput", text);
        events::fire_text(vm, target, "compositionupdate", text);
        (going && !text.is_empty()) || events::fire_text(vm, target, "textInput", text)
    } else {
        let text = if input_type == "insertLineBreak" { "\n" } else { text };
        events::fire_input(vm, target, "beforeinput", data, input_type)
            && (!input_type.starts_with("insert") || events::fire_text(vm, target, "textInput", text))
    };
    if !ok && started {
        page(vm).elems.composing = None;
        events::fire_text(vm, target, "compositionend", "");
    }
    events::checkpoint(vm);
    ok
}

/// 利用者が入力欄に打った（値は先に Document に入れておく）。input を出す。change はフォーカスが外れるときか Enter で出す
/// 選択は (始まり, 終わり, 後ろ向きか)
pub fn typed(vm: &mut Vm, el: NodeId, data: Option<&str>, input_type: &str, (start, end, backward): (u32, u32, bool)) {
    vm.note_stack();
    if !page(vm).doc.is_alive(el) {
        return;
    }
    crate::form::set_selection(vm, el, start, end, if backward { 2 } else { 1 });
    page(vm).elems.typed = Some(el);
    let text = data.unwrap_or("");
    if page(vm).elems.composing != Some(el) {
        events::fire_input(vm, Target::Node(el), "input", data, input_type);
    } else {
        events::fire_composing(vm, Target::Node(el), "input", text);
        if input_type != "insertCompositionText" || text.is_empty() {
            page(vm).elems.composing = None;
            events::fire_text(vm, Target::Node(el), "compositionend", text);
        }
    }
    events::checkpoint(vm);
}

/// 入力欄のカーソルと選択（始まり, 終わり, 後ろ向きか）
pub fn field_selection(vm: &Vm, el: NodeId) -> (u32, u32, bool) {
    let (start, end, dir) = crate::form::selection(vm, el);
    (start, end, dir == 2)
}

/// 入力欄のカーソルと選択が動いた（start..end は UTF-16 の位置）。変わったら selectionchange を出す
pub fn selected(vm: &mut Vm, el: NodeId, start: u32, end: u32, backward: bool) {
    vm.note_stack();
    if !page(vm).doc.is_alive(el) {
        return;
    }
    let dir = if backward { 2 } else { 1 };
    if crate::form::selection(vm, el) == (start, end, dir) {
        return;
    }
    crate::form::set_selection(vm, el, start, end, dir);
    events::fire(vm, Target::Node(el), "selectionchange", true, false);
    events::checkpoint(vm);
}

/// ページか、要素 el の中がスクロールした。done は、続けて動かさないとき
pub fn scrolled(vm: &mut Vm, el: Option<NodeId>, done: bool) {
    vm.note_stack();
    let doc = &page(vm).doc;
    if el.is_some_and(|el| !doc.is_alive(el)) {
        return;
    }
    let target = Target::Node(el.unwrap_or(doc.root()));
    // 文書の scroll だけが、ウィンドウまで上がる
    events::fire(vm, target, "scroll", el.is_none(), false);
    if done {
        events::fire(vm, target, "scrollend", el.is_none(), false);
    }
    events::checkpoint(vm);
}

/// アニメーションやトランジションが始まった・終わったなど
pub fn motion(vm: &mut Vm, e: &engine::css::MotionEvent) {
    use engine::css::MotionEventKind as K;
    vm.note_stack();
    if !page(vm).doc.is_alive(e.node) {
        return;
    }
    let (name, transition) = match e.kind {
        K::AnimationStart => ("animationstart", false),
        K::AnimationIteration => ("animationiteration", false),
        K::AnimationEnd => ("animationend", false),
        K::AnimationCancel => ("animationcancel", false),
        K::TransitionRun => ("transitionrun", true),
        K::TransitionStart => ("transitionstart", true),
        K::TransitionEnd => ("transitionend", true),
        K::TransitionCancel => ("transitioncancel", true),
    };
    let pseudo = e.pseudo.map_or("", |p| match p {
        Pseudo::Before => "::before",
        Pseudo::After => "::after",
        Pseudo::Marker => "::marker",
        _ => "::placeholder",
    });
    events::fire_motion(vm, Target::Node(e.node), name, transition, &e.name, e.elapsed, pseudo);
    events::checkpoint(vm);
}

/// 利用者が select の選択肢 option を選んだ。変わったら input と change を出す
pub fn choose(vm: &mut Vm, option: NodeId) {
    vm.note_stack();
    if page(vm).doc.is_alive(option) {
        crate::form::option_command(vm, option);
    }
    events::checkpoint(vm);
}

/// 入力欄で Enter を押したときの送信（submit イベントを出し、キャンセルされなければ Embedder::submit_form）
pub fn submit(vm: &mut Vm, el: NodeId) {
    vm.note_stack();
    crate::reflect::commit_typed(vm, true);
    if page(vm).doc.is_alive(el) {
        crate::form::implicit_submit(vm, el);
    }
    events::checkpoint(vm);
}

/// 文書の中の位置（ノード, 位置）。位置は文字のノードなら UTF-16 の位置、ほかは子の番号
pub type Point = (NodeId, u32);

/// 文書の選択が変わるたびに増える数
pub fn selection_version(vm: &Vm) -> u32 {
    page(vm).elems.sel_version
}

/// 文書の選択（始まり, 終わり, 後ろ向きか）。なければ None
pub fn selection(vm: &mut Vm) -> Option<(Point, Point, bool)> {
    let f = page(vm).elems.sel_get;
    let r = vm.call(f, Value::UNDEFINED, &[]).ok()?;
    if !vm.heap_is_object(r) {
        return None;
    }
    vm.roots.push(r);
    if vm.array_length(r) < 5 {
        vm.roots.pop();
        return None;
    }
    let item = |vm: &mut Vm, i: u32| {
        let e = vm.elems(r);
        vm.array_get(e, i)
    };
    let (sn, so, en, eo, back) = (item(vm, 0), item(vm, 1), item(vm, 2), item(vm, 3), item(vm, 4));
    let (sn, en) = (crate::binding::node_of(vm, sn), crate::binding::node_of(vm, en));
    let so = vm.to_number(so).unwrap_or(0.0) as u32;
    let eo = vm.to_number(eo).unwrap_or(0.0) as u32;
    let back = vm.to_boolean(back);
    vm.roots.pop();
    Some(((sn?, so), (en?, eo), back))
}

/// 利用者の操作で、文書の選択を anchor から focus までにする（None は外す）。変わると selectionchange が出る
pub fn select(vm: &mut Vm, range: Option<(Point, Point)>) {
    vm.note_stack();
    let f = page(vm).elems.sel_set;
    let args = match range {
        Some(((an, ao), (fnode, fo))) => {
            let doc = &page(vm).doc;
            if !doc.is_alive(an) || !doc.is_alive(fnode) {
                return;
            }
            let an = crate::binding::wrap(vm, an);
            vm.roots.push(an);
            let fnode = crate::binding::wrap(vm, fnode);
            vm.roots.pop();
            [an, Value::smi(ao as i32), fnode, Value::smi(fo as i32)]
        }
        None => [Value::NULL, Value::smi(0), Value::NULL, Value::smi(0)],
    };
    if let Err(e) = vm.call(f, Value::UNDEFINED, &args) {
        events::report_exception(vm, e);
    }
    events::checkpoint(vm);
}

/// 利用者が新しく選び始める。selectstart を出し、キャンセルされたら false
pub fn select_start(vm: &mut Vm, node: NodeId) -> bool {
    vm.note_stack();
    if !page(vm).doc.is_alive(node) {
        return false;
    }
    let ok = events::fire(vm, Target::Node(node), "selectstart", true, true);
    events::checkpoint(vm);
    ok
}

pub use crate::editing::{commit, copy, paste, compose, composition, edit, edit_key, editing_host, move_caret, text_before};
pub use crate::input::{Mods, focus_element, key_down, key_up, pointer_down, pointer_move, pointer_up, wheel};

/// モーダルの dialog や inert のために、ポインタ操作を受けない要素か
pub fn blocked(vm: &Vm, node: NodeId) -> bool {
    crate::dialog::blocked(vm, node)
}
