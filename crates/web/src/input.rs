//! 利用者の入力（ポインタ・キー）を、イベントと既定の動作にする。入口は host.rs
//!
//! ポインタ: pointer*・mouse* の順序、enter・leave、mousedown でのフォーカス、click・auxclick・dblclick。
//! キー: keydown・keypress・keyup、Tab の逐次フォーカス移動、文字の入力（beforeinput・input）、Enter・Space の起動

use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, NodeId, NodeKind, names};
use i3engine_js::{R, Value, Vm};

use crate::events::{self, KeyInit, MouseInit, Target};
use crate::page;

#[derive(Default)]
pub struct State {
    /// ポインタが最後に乗った要素と、そのときの祖先（近い順）
    hover: Vec<NodeId>,
    /// 出している最中のイベントの対象と祖先（近い順）
    path: Vec<NodeId>,
    down: [Option<NodeId>; 3],
    /// 直前の click の (対象, 回数, 時刻)
    last_click: Option<(NodeId, i32, f64)>,
    /// 押している最中のボタン（bit）
    pub(crate) buttons: i32,
    /// keydown 済みで keyup を待っている Space の対象
    space: Option<NodeId>,
    /// 最後に伝えたポインタの場所
    pointer: (f64, f64),
    /// 押したとき、closedby=any の dialog の外だったなら、その dialog
    down_outside: Option<NodeId>,
    /// 直近の user activation の時刻（消費したら None）
    activation: Option<f64>,
    /// 一度でも user activation があったか
    has_been_active: bool,
}

impl State {
    /// イベントの対象を選ぶために、外されても解放しない要素
    pub(crate) fn pinned(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.path.iter().chain(&self.hover).copied()
    }

    /// 解放された要素を忘れる（番号が次の要素に使われる前に呼ぶ）
    pub(crate) fn forget_dead(&mut self, doc: &Document) {
        for n in self.down.iter_mut().chain([&mut self.space, &mut self.down_outside]) {
            *n = n.filter(|&n| doc.is_alive(n));
        }
        self.last_click = self.last_click.filter(|c| doc.is_alive(c.0));
    }
}

/// transient activation の続く時間（ミリ秒）
const ACTIVATION_MS: f64 = 5000.0;

/// activation を起こす入力イベントが来た（Escape のほかの keydown をアプリが自分で出すときは、その前に呼ぶ）
pub fn activate(vm: &mut Vm) {
    let now = page(vm).embedder.now();
    let st = &mut page(vm).input;
    st.activation = Some(now);
    st.has_been_active = true;
}

/// 直近に利用者の操作があったか
pub fn active(vm: &Vm) -> bool {
    let now = page(vm).embedder.now();
    page(vm).input.activation.is_some_and(|t| now - t < ACTIVATION_MS)
}

/// 利用者の操作が 1 度でもあったか
pub fn has_been_active(vm: &Vm) -> bool {
    page(vm).input.has_been_active
}

/// N.userActivation() -> bit0 hasBeenActive, bit1 isActive
fn user_activation(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let has = page(vm).input.has_been_active;
    Ok(Value::smi((has as i32) | (active(vm) as i32) << 1))
}

/// N.consumeActivation() -> 消費できたか
fn consume_activation(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(consume(vm)))
}

pub(crate) fn consume(vm: &mut Vm) -> bool {
    let active = active(vm);
    page(vm).input.activation = None;
    active
}

pub(crate) fn register_activation(vm: &mut Vm, n: Value) {
    i3engine_js::builtins::method(vm, n, "userActivation", 0, user_activation);
    i3engine_js::builtins::method(vm, n, "consumeActivation", 0, consume_activation);
}

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

fn mouse_init(x: f64, y: f64, button: i32, buttons: i32, detail: i32, m: &Mods) -> MouseInit {
    MouseInit { client_x: x, client_y: y, screen_x: x, screen_y: y, button, buttons, detail, ctrl: m.ctrl, shift: m.shift, alt: m.alt, meta: m.meta, ..MouseInit::default() }
}

/// node から根へ（shadow をまたぐ。node が先）
fn chain(vm: &Vm, node: Option<NodeId>) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    let mut out = Vec::new();
    let mut at = node.filter(|&n| doc.is_alive(n));
    while let Some(n) = at {
        if doc.kind(n) == NodeKind::Element {
            out.push(n);
        }
        at = doc.parent(n).or_else(|| doc.shadow_host(n));
    }
    out
}

/// ポインタが target の上へ動いた（None は外へ出た）。buttons は押しているボタン（None なら入力口が覚えている分）。
/// 乗っている要素を返す
pub fn pointer_move(vm: &mut Vm, target: Option<NodeId>, x: f64, y: f64, buttons: Option<i32>, m: &Mods) -> Option<NodeId> {
    vm.note_stack();
    let target = target.map(|t| crate::dialog::pointer_target(vm, t));
    page(vm).input.path = chain(vm, target);
    moved(vm, target, x, y, buttons, m);
    page(vm).input.path.clear();
    events::checkpoint(vm);
    target
}

/// ポインタが動いたときのイベントを出す。path は chain(target) にしておく
fn moved(vm: &mut Vm, target: Option<NodeId>, x: f64, y: f64, buttons: Option<i32>, m: &Mods) {
    let buttons = buttons.unwrap_or(page(vm).input.buttons);
    let prev = page(vm).input.pointer;
    let (x, y) = if target.is_some() { (x, y) } else { prev };
    page(vm).input.pointer = (x, y);
    let mut init = mouse_init(x, y, -1, buttons, 0, m);
    init.movement_x = x - prev.0;
    init.movement_y = y - prev.1;
    boundary(vm, target, &init);
    if let Some(t) = target {
        let t = remaining(vm, t);
        events::fire_mouse(vm, Target::Node(t), "pointermove", &init);
        let t = remaining(vm, t);
        init.button = 0;
        events::fire_mouse(vm, Target::Node(t), "mousemove", &init);
    }
}

/// path（近い順）のうち、いちばん近い、文書につながっている要素
fn connected(vm: &Vm, path: &[NodeId]) -> Option<NodeId> {
    path.iter().copied().find(|&n| crate::shadow::is_connected(&page(vm).doc, n))
}

/// 次のイベントの対象。前のイベントの中で文書から外されていたら、残っているいちばん近い祖先にする
/// （Pointer Events 3 §11 Compatibility mapping with mouse events）
fn remaining(vm: &Vm, target: NodeId) -> NodeId {
    connected(vm, &page(vm).input.path).unwrap_or(target)
}

/// ポインタの乗っている要素が target に変わったなら、over・enter・out・leave を出す。
/// 前の要素が外されていたら、残っているいちばん近い祖先から動いたことにする。path は chain(target) にしておく
fn boundary(vm: &mut Vm, target: Option<NodeId>, init: &MouseInit) {
    let old = connected(vm, &page(vm).input.hover);
    let removed = page(vm).input.hover.first().copied() != old;
    let path = page(vm).input.path.clone();
    let mut init = MouseInit { related: None, button: -1, ..init.clone() };
    if old != target || removed {
        let (leaving, entering) = (chain(vm, old), &path);
        if let Some(o) = old.filter(|_| old != target) {
            init.related = target;
            events::fire_mouse(vm, Target::Node(o), "pointerout", &init);
            for &n in leaving.iter().filter(|n| !entering.contains(n)) {
                events::fire_mouse(vm, Target::Node(n), "pointerleave", &init);
            }
            init.button = 0;
            events::fire_mouse(vm, Target::Node(o), "mouseout", &init);
            for &n in leaving.iter().filter(|n| !entering.contains(n)) {
                events::fire_mouse(vm, Target::Node(n), "mouseleave", &init);
            }
        }
        if let Some(t) = target {
            init.related = old.filter(|_| old != target);
            init.button = -1;
            events::fire_mouse(vm, Target::Node(t), "pointerover", &init);
            for &n in entering.iter().rev().filter(|n| !leaving.contains(n)) {
                events::fire_mouse(vm, Target::Node(n), "pointerenter", &init);
            }
            init.button = 0;
            events::fire_mouse(vm, Target::Node(t), "mouseover", &init);
            for &n in entering.iter().rev().filter(|n| !leaving.contains(n)) {
                events::fire_mouse(vm, Target::Node(n), "mouseenter", &init);
            }
        }
    }
    page(vm).input.hover = path;
}

fn button_bit(button: i32) -> i32 {
    match button {
        0 => 1,
        1 => 4,
        2 => 2,
        3 => 8,
        _ => 16,
    }
}

/// ボタンの操作の前に、ポインタの場所を合わせる。動いていなければ、乗っている要素が変わったとき（DOM の変更で外れたなど）だけ境界のイベントを出す
fn sync_hover(vm: &mut Vm, target: NodeId, x: f64, y: f64, m: &Mods) {
    if page(vm).input.hover.is_empty() {
        return;
    }
    if page(vm).input.pointer != (x, y) {
        moved(vm, Some(target), x, y, None, m);
    } else {
        let init = mouse_init(x, y, -1, page(vm).input.buttons, 0, m);
        boundary(vm, Some(target), &init);
    }
}

/// ボタンを押した。clicks は続けて押した回数（0 なら入力口が数える）。押した要素と、mousedown がキャンセルされなかったかを返す
pub fn pointer_down(vm: &mut Vm, target: NodeId, x: f64, y: f64, button: i32, clicks: i32, m: &Mods) -> (NodeId, bool) {
    vm.note_stack();
    page(vm).input.down_outside = if button == 0 { crate::dialog::light_dismiss_target(vm, target) } else { None };
    let target = crate::dialog::pointer_target(vm, target);
    page(vm).input.path = chain(vm, Some(target));
    sync_hover(vm, target, x, y, m);
    let target = remaining(vm, target);
    let bit = button_bit(button);
    let now = page(vm).embedder.now();
    let count = match page(vm).input.last_click {
        _ if clicks > 0 => clicks,
        Some((t, n, at)) if t == target && now - at < 500.0 && button == 0 => n + 1,
        _ => 1,
    };
    page(vm).input.buttons |= bit;
    activate(vm);
    let init = mouse_init(x, y, button, page(vm).input.buttons, 0, m);
    events::fire_mouse(vm, Target::Node(target), "pointerdown", &init);
    popover_pointer(vm, target, false);
    let target = remaining(vm, target);
    let init = MouseInit { detail: count, ..init };
    let ok = events::fire_mouse(vm, Target::Node(target), "mousedown", &init);
    if let Some(slot) = page(vm).input.down.get_mut(button as usize) {
        *slot = Some(target);
    }
    if button == 0 {
        page(vm).input.last_click = Some((target, count, now));
    }
    if ok {
        mouse_focus(vm, target);
    }
    if button == 2 {
        events::fire_mouse(vm, Target::Node(target), "contextmenu", &init);
    }
    page(vm).input.path.clear();
    events::checkpoint(vm);
    (target, ok)
}

/// 開いている popover の外を押したら閉じる（light dismiss）
fn popover_pointer(vm: &mut Vm, target: NodeId, up: bool) {
    if !page(vm).doc.top().is_empty() && page(vm).doc.is_alive(target) {
        crate::dialog::call(vm, crate::dialog::Call::Pointer, target, up.then_some(target));
    }
}

/// mousedown の既定の動作: フォーカスできる祖先（なければ body）へフォーカスを移す
fn mouse_focus(vm: &mut Vm, target: NodeId) {
    let mut found = None;
    for n in chain(vm, Some(target)) {
        if crate::reflect::focusable(vm, n) {
            found = Some(n);
            break;
        }
        if page(vm).doc.shadow_root(n).is_some() {
            if let Some(d) = crate::shadow::focus_delegate(vm, n) {
                found = Some(d);
                break;
            }
        }
    }
    crate::Page::set_focus(vm, found);
}

/// ボタンを離した。左なら click（押した要素との共通の祖先に）と dblclick。click の既定の動作をした要素を返す
pub fn pointer_up(vm: &mut Vm, target: NodeId, x: f64, y: f64, button: i32, clicks: i32, m: &Mods) -> Option<NodeId> {
    vm.note_stack();
    let dismiss = page(vm).input.down_outside.take().filter(|_| button == 0).and(crate::dialog::light_dismiss_target(vm, target));
    let target = crate::dialog::pointer_target(vm, target);
    page(vm).input.path = chain(vm, Some(target));
    sync_hover(vm, target, x, y, m);
    let target = remaining(vm, target);
    let bit = button_bit(button);
    let held = page(vm).input.buttons;
    page(vm).input.buttons &= !bit;
    let _ = held;
    let buttons = page(vm).input.buttons;
    let count = if clicks > 0 { clicks } else { page(vm).input.last_click.map_or(1, |c| c.1) };
    let init = mouse_init(x, y, button, buttons, 0, m);
    events::fire_mouse(vm, Target::Node(target), "pointerup", &init);
    popover_pointer(vm, target, true);
    let target = remaining(vm, target);
    let init = MouseInit { detail: count, ..init };
    events::fire_mouse(vm, Target::Node(target), "mouseup", &init);
    let mut done = None;
    let down = page(vm).input.down.get_mut(button as usize).and_then(|d| d.take());
    if let Some(down) = down.filter(|&d| page(vm).doc.is_alive(d)) {
        // click は押した要素と離した要素の共通の祖先に出す
        let up_chain = chain(vm, Some(target));
        let at = chain(vm, Some(down)).into_iter().find(|n| up_chain.contains(n));
        if let Some(at) = at {
            if button == 0 {
                done = crate::host::click(vm, at, &init);
                if count % 2 == 0 && page(vm).doc.is_alive(at) {
                    events::fire_mouse(vm, Target::Node(at), "dblclick", &init);
                }
            } else if button != 2 {
                events::fire_mouse(vm, Target::Node(at), "auxclick", &init);
            }
        }
    }
    if let Some(d) = dismiss {
        crate::dialog::light_dismiss(vm, d);
    }
    page(vm).input.path.clear();
    events::checkpoint(vm);
    done
}

/// ホイール
pub fn wheel(vm: &mut Vm, target: NodeId, x: f64, y: f64, dx: f64, dy: f64, m: &Mods) -> bool {
    vm.note_stack();
    let init = mouse_init(x, y, 0, page(vm).input.buttons, 0, m);
    let ok = events::fire_wheel(vm, Target::Node(target), dx, dy, 0, &init);
    events::checkpoint(vm);
    ok
}

// ---- キー ----

fn key_target(vm: &Vm) -> NodeId {
    if let Some(n) = crate::Page::focused(vm) {
        return n;
    }
    let doc = &page(vm).doc;
    doc.descendants(doc.root()).find(|&n| doc.is_html(n, names::BODY)).unwrap_or(doc.root())
}

fn is_text_control(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.is_html(el, names::TEXTAREA) {
        return true;
    }
    doc.is_html(el, names::INPUT)
        && matches!(crate::form::input_type(vm, el), "text" | "search" | "tel" | "url" | "email" | "password" | "number")
        && doc.attr(el, names::READONLY).is_none()
        && doc.attr(el, names::DISABLED).is_none()
}

/// キーを押した。keydown → （キャンセルされなければ）keypress と既定の動作。keyup は key_up
pub fn key_down(vm: &mut Vm, init: &KeyInit) {
    vm.note_stack();
    let target = key_target(vm);
    if init.key != "Escape" {
        activate(vm);
    }
    let ok = events::fire_key(vm, Target::Node(target), "keydown", init);
    if ok {
        key_default(vm, target, init);
    }
    events::checkpoint(vm);
}

fn char_key(init: &KeyInit) -> bool {
    init.key.chars().count() == 1 && !init.ctrl && !init.meta
}

/// アクセスキー（Alt と Shift か Ctrl を押しながら）。見つかって動かしたら true
fn access_key(vm: &mut Vm, init: &KeyInit) -> bool {
    if !init.alt || !(init.shift || init.ctrl) || init.key.chars().count() != 1 {
        return false;
    }
    let key = init.key.to_lowercase();
    let doc = &page(vm).doc;
    let found = doc.descendants(doc.root()).filter(|&n| doc.kind(n) == NodeKind::Element).find(|&n| {
        doc.attr(n, names::ACCESSKEY).is_some_and(|a| a.split_ascii_whitespace().any(|k| k.to_lowercase() == key))
            && doc.attr(n, names::DISABLED).is_none()
            && !crate::dialog::blocked(vm, n)
    });
    let Some(el) = found else { return false };
    let doc = &page(vm).doc;
    if doc.is_html(el, names::OPTION) {
        crate::form::option_command(vm, el);
        return true;
    }
    let activatable = doc.is_html(el, names::BUTTON)
        || doc.is_html(el, names::LABEL)
        || doc.is_html(el, names::SUMMARY)
        || (doc.is_html(el, names::A) || doc.is_html(el, names::AREA)) && doc.attr(el, names::HREF).is_some()
        || doc.is_html(el, names::INPUT) && !matches!(crate::form::input_type(vm, el), "hidden");
    if crate::reflect::focusable(vm, el) {
        crate::Page::set_focus(vm, Some(el));
    }
    if activatable {
        let _ = crate::reflect::click_node(vm, el, true);
    }
    true
}

fn key_default(vm: &mut Vm, target: NodeId, init: &KeyInit) {
    let key = init.key;
    if access_key(vm, init) {
        return;
    }
    if key == "Tab" {
        crate::focus::sequential(vm, init.shift);
        return;
    }
    if key == "Escape" {
        crate::dialog::escape(vm);
        return;
    }
    let enter = key == "Enter";
    if !(enter || char_key(init)) {
        if (key == "Backspace" || key == "Delete") && is_text_control(vm, target) {
            edit_delete(vm, target, key == "Backspace");
        } else {
            crate::editing::edit_key(vm, key, init.shift, init.ctrl);
        }
        return;
    }
    let down_target = target;
    let target = key_target(vm);
    if !events::fire_key(vm, Target::Node(target), "keypress", init) {
        return;
    }
    if !is_text_control(vm, target) && crate::editing::edit_key(vm, key, init.shift, init.ctrl) {
        return;
    }
    if enter {
        enter_default(vm, target);
    } else if init.key == " " && !is_text_control(vm, down_target) {
        // Space は keyup で起動する（keydown を受けた要素が対象）
        page(vm).input.space = Some(down_target);
    } else if is_text_control(vm, target) {
        insert_text(vm, target, init.key, "insertText");
    }
}

/// キーを離した
pub fn key_up(vm: &mut Vm, init: &KeyInit) {
    vm.note_stack();
    let target = key_target(vm);
    events::fire_key(vm, Target::Node(target), "keyup", init);
    if init.key == " " {
        if let Some(t) = page(vm).input.space.take() {
            if page(vm).doc.is_alive(t) && crate::Page::focused(vm) == Some(t) && space_activates(vm, t) {
                let _ = crate::reflect::click_node(vm, t, true);
            }
        }
    }
    events::checkpoint(vm);
}

fn space_activates(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.is_html(el, names::BUTTON) || doc.is_html(el, names::SUMMARY) {
        return true;
    }
    doc.is_html(el, names::INPUT) && matches!(crate::form::input_type(vm, el), "checkbox" | "radio" | "button" | "submit" | "reset" | "image" | "file" | "color")
}

fn enter_default(vm: &mut Vm, target: NodeId) {
    let doc = &page(vm).doc;
    if doc.is_html(target, names::TEXTAREA) {
        if is_text_control(vm, target) {
            insert_text(vm, target, "\n", "insertLineBreak");
        }
        return;
    }
    let link = (doc.is_html(target, names::A) || doc.is_html(target, names::AREA)) && doc.attr(target, names::HREF).is_some();
    let button = doc.is_html(target, names::BUTTON) || doc.is_html(target, names::SUMMARY);
    if link || button {
        let _ = crate::reflect::click_node(vm, target, true);
        return;
    }
    if doc.is_html(target, names::INPUT) {
        match crate::form::input_type(vm, target) {
            "button" | "submit" | "reset" | "image" | "checkbox" | "radio" | "file" | "color" => {
                let _ = crate::reflect::click_node(vm, target, true);
            }
            "hidden" | "range" => {}
            _ => crate::form::implicit_submit(vm, target),
        }
    }
}

fn utf16_to_byte(s: &str, units: u32) -> usize {
    let mut n = 0u32;
    for (i, c) in s.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16() as u32;
    }
    s.len()
}

/// 入力欄の選択範囲を text で置き換える（beforeinput → 値の変更 → input）
fn insert_text(vm: &mut Vm, el: NodeId, text: &str, input_type: &str) {
    let data = (input_type == "insertText").then_some(text);
    if !crate::host::before_input(vm, el, data, input_type) {
        return;
    }
    let value = crate::form::value_of(vm, el);
    let (s, e, _) = crate::form::selection(vm, el);
    let (a, b) = (utf16_to_byte(&value, s.min(e)), utf16_to_byte(&value, s.max(e)));
    let mut v = String::from(&value[..a]);
    v.push_str(text);
    v.push_str(&value[b..]);
    crate::form::user_edit(vm, el, &v, s.min(e) + text.encode_utf16().count() as u32);
    events::fire_input(vm, Target::Node(el), "input", data, input_type);
}

fn edit_delete(vm: &mut Vm, el: NodeId, backward: bool) {
    if !is_text_control(vm, el) {
        return;
    }
    let ty = if backward { "deleteContentBackward" } else { "deleteContentForward" };
    if !events::fire_input(vm, Target::Node(el), "beforeinput", None, ty) {
        return;
    }
    let value = crate::form::value_of(vm, el);
    let (s, e, _) = crate::form::selection(vm, el);
    let (mut lo, mut hi) = (s.min(e), s.max(e));
    if lo == hi {
        if backward && lo > 0 {
            lo -= 1;
        } else if !backward && (hi as usize) < value.encode_utf16().count() {
            hi += 1;
        }
    }
    if lo == hi {
        return;
    }
    let (a, b) = (utf16_to_byte(&value, lo), utf16_to_byte(&value, hi));
    let mut v = String::from(&value[..a]);
    v.push_str(&value[b..]);
    crate::form::user_edit(vm, el, &v, lo);
    events::fire_input(vm, Target::Node(el), "input", None, ty);
}

/// focus() と同じ（フォーカスできなければ、delegatesFocus の移し先へ）。できたら true
pub fn focus_element(vm: &mut Vm, el: NodeId) -> bool {
    vm.note_stack();
    if crate::Page::focused(vm) == Some(el) {
        return true;
    }
    let to = if crate::reflect::focusable(vm, el) { Some(el) } else { crate::shadow::focus_delegate(vm, el) };
    match to {
        Some(n) => {
            crate::Page::set_focus(vm, Some(n));
            true
        }
        None => false,
    }
}

pub fn focus_next(vm: &mut Vm, backward: bool) {
    crate::focus::sequential(vm, backward);
}
