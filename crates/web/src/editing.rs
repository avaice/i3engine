//! contenteditable の編集（domjs/edit.js）を、アプリから呼ぶ
use alloc::string::String;
use engine::NodeId;
use i3engine_js::{Value, Vm};

use crate::events;
use crate::page;
use crate::permissions::Feature;

const EDIT: usize = 0;
const COMPOSE: usize = 1;
const COMMIT: usize = 2;
const COMPOSITION: usize = 3;
const MOVE: usize = 4;
const HOST: usize = 5;
const TEXT: usize = 6;
const COPY: usize = 7;
const PASTE: usize = 8;
const EXPOSE: usize = 9;

fn call(vm: &mut Vm, which: usize, args: &[Value]) -> Value {
    vm.note_stack();
    let f = page(vm).elems.edits[which];
    match vm.call(f, Value::UNDEFINED, args) {
        Ok(v) => v,
        Err(e) => {
            events::report_exception(vm, e);
            Value::UNDEFINED
        }
    }
}

/// 文書の URL が決まった。安全な文脈なら navigator.clipboard を足す
pub(crate) fn url_changed(vm: &mut Vm) {
    call(vm, EXPOSE, &[]);
}

fn act(vm: &mut Vm, which: usize, args: &[Value]) -> bool {
    let done = call(vm, which, args);
    let done = vm.to_boolean(done);
    events::checkpoint(vm);
    done
}

fn with_text(vm: &mut Vm, which: usize, text: &str) -> bool {
    let text = vm.new_str(text);
    vm.roots.push(text);
    let done = act(vm, which, &[text]);
    vm.roots.pop();
    done
}

/// node を含む、いちばん外側の編集できる要素
pub fn editing_host(vm: &mut Vm, node: NodeId) -> Option<NodeId> {
    if !page(vm).doc.is_alive(node) || !crate::reflect::is_editable(vm, node) {
        return None;
    }
    let node = crate::binding::wrap(vm, node);
    let host = call(vm, HOST, &[node]);
    crate::binding::node_of(vm, host)
}

/// フォーカスのある編集できる要素を、Input Events の inputType に従って編集する（beforeinput → 変更 → input）。
/// 編集できる所にフォーカスがなければ false
pub fn edit(vm: &mut Vm, input_type: &str, data: Option<&str>) -> bool {
    let kind = vm.new_str(input_type);
    vm.roots.push(kind);
    let data = data.map_or(Value::NULL, |data| vm.new_str(data));
    vm.roots.push(data);
    let done = act(vm, EDIT, &[kind, data]);
    vm.roots.pop();
    vm.roots.pop();
    done
}

/// 変換中の文字列を text にする（空なら取り消す）
pub fn compose(vm: &mut Vm, text: &str) -> bool {
    with_text(vm, COMPOSE, text)
}

/// 変換中の文字列を text で確定する。変換中でなければ false
pub fn commit(vm: &mut Vm, text: &str) -> bool {
    with_text(vm, COMMIT, text)
}

/// 変換中の文字列の場所（Text と、UTF-16 の始まり・終わり）
pub fn composition(vm: &mut Vm) -> Option<(NodeId, u32, u32)> {
    let r = call(vm, COMPOSITION, &[]);
    if !vm.heap_is_object(r) {
        return None;
    }
    vm.roots.push(r);
    let item = |i: u32| {
        let e = vm.elems(r);
        vm.array_get(e, i)
    };
    let (node, start, end) = (item(0), item(1), item(2));
    vm.roots.pop();
    let node = crate::binding::node_of(vm, node)?;
    Some((node, vm.to_number(start).ok()? as u32, vm.to_number(end).ok()? as u32))
}

/// カーソルを 1 文字（word なら 1 単語）動かす。extend なら選択を広げる
pub fn move_caret(vm: &mut Vm, back: bool, word: bool, extend: bool) -> bool {
    act(vm, MOVE, &[Value::bool(back), Value::bool(word), Value::bool(extend)])
}

/// カーソルと同じ Text にある、カーソルより前の字（変換の文脈）
pub fn text_before(vm: &mut Vm) -> String {
    let r = call(vm, TEXT, &[]);
    vm.to_string(r).map_or_else(|_| String::new(), |s| vm.to_rust(s))
}

/// 編集できる要素でのキーの既定の動作（文字、改行、削除、左右）。フォーカスがなければ、または使わないキーなら false
pub fn edit_key(vm: &mut Vm, key: &str, shift: bool, ctrl: bool) -> bool {
    if crate::Page::focused(vm).and_then(|el| editing_host(vm, el)).is_none() {
        return false;
    }
    match key {
        "Enter" if ctrl => false,
        "Enter" => edit(vm, if shift { "insertLineBreak" } else { "insertParagraph" }, None),
        "Backspace" => edit(vm, if ctrl { "deleteWordBackward" } else { "deleteContentBackward" }, None),
        "Delete" => edit(vm, if ctrl { "deleteWordForward" } else { "deleteContentForward" }, None),
        "ArrowLeft" | "ArrowRight" => {
            move_caret(vm, key == "ArrowLeft", ctrl, shift);
            true
        }
        _ if !ctrl && key.chars().count() == 1 => edit(vm, "insertText", Some(key)),
        _ => false,
    }
}

/// N.clipboardWrite(text) → 書けたか。書けるのは、利用者の操作の直後だけ。
pub(crate) fn clipboard_write(vm: &mut Vm, _this: Value, args: &[Value]) -> i3engine_js::R<Value> {
    let text = vm.to_rust_string(i3engine_js::builtins::arg(args, 0))?;
    let ok = crate::input::active(vm) && crate::security::context(vm).permissions.allows(Feature::ClipboardWrite) && page(vm).embedder.clipboard_write(&text);
    Ok(Value::bool(ok))
}

/// N.hasClipboardWrite() → 操作の直後なら書けるか（分からなければ undefined）
pub(crate) fn has_clipboard_write(vm: &mut Vm, _this: Value, _args: &[Value]) -> i3engine_js::R<Value> {
    if !crate::security::context(vm).permissions.allows(Feature::ClipboardWrite) {
        return Ok(Value::FALSE);
    }
    Ok(page(vm).embedder.has_clipboard_write().map_or(Value::UNDEFINED, Value::bool))
}

/// 利用者がコピー（cut なら切り取り）した。text は選んでいる字。クリップボードに書く文字列（書かないなら None）と、
/// ページがキャンセルしたかを返す。編集できる要素の切り取りは済ませる。キャンセルされなければ、入力欄の切り取りは呼び出し側がする
pub fn copy(vm: &mut Vm, cut: bool, text: &str) -> (Option<String>, bool) {
    let text = vm.new_str(text);
    vm.roots.push(text);
    let out = call(vm, COPY, &[Value::bool(cut), text]);
    vm.roots.pop();
    let mut found = (None, false);
    if vm.heap_is_object(out) {
        vm.roots.push(out);
        let list = vm.elems(out);
        let (text, prevented) = (vm.array_get(list, 0), vm.array_get(list, 1));
        found = (if text == Value::NULL { None } else { vm.to_rust_string(text).ok() }, vm.to_boolean(prevented));
        vm.roots.pop();
    }
    events::checkpoint(vm);
    found
}

/// 利用者が text と画像 png を貼り付けた。入力欄への貼り付けを、呼び出し側がするなら false
pub fn paste(vm: &mut Vm, text: &str, png: &[u8]) -> bool {
    let text = vm.new_str(text);
    vm.roots.push(text);
    let image = match i3engine_js::builtins::typed::new_uint8(vm, png.len()) {
        Ok((array, data)) if !png.is_empty() => {
            i3engine_js::builtins::typed::mem_mut(data, png.len()).copy_from_slice(png);
            array
        }
        _ => Value::NULL,
    };
    let done = act(vm, PASTE, &[text, image]);
    vm.roots.pop();
    done
}
