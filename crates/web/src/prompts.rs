//! alert・confirm・prompt（HTML の simple dialogs）

use alloc::string::String;

use i3engine_js::builtins;
use i3engine_js::{R, Value, Vm};

use crate::binding::str_arg;
use crate::{Abort, page};
use crate::security::{Sandbox, origin};

/// cannot show simple dialogs
fn refused(vm: &Vm) -> bool {
    let why = if page(vm).security.sandbox.blocks(Sandbox::MODALS) {
        "the document is sandboxed, and the 'allow-modals' keyword is not set."
    } else if page(vm).frames.top().is_some_and(|top| top != origin(vm) || top == "null") {
        "a different origin subframe tried to create a JavaScript dialog."
    } else {
        return false;
    };
    page(vm).embedder.console(2, &alloc::format!("Ignored call to a JavaScript dialog: {why}"));
    true
}

/// normalize newlines
fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn alert(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let message = normalize(&str_arg(vm, args, 0)?);
    if !refused(vm) {
        page(vm).embedder.alert(&message).map_err(|Abort| vm.abort())?;
    }
    Ok(Value::UNDEFINED)
}

fn confirm(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let message = normalize(&str_arg(vm, args, 0)?);
    let yes = !refused(vm) && page(vm).embedder.confirm(&message).map_err(|Abort| vm.abort())?;
    Ok(Value::bool(yes))
}

fn prompt(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let message = normalize(&str_arg(vm, args, 0)?);
    let default = str_arg(vm, args, 1)?;
    if refused(vm) {
        return Ok(Value::NULL);
    }
    Ok(match page(vm).embedder.prompt(&message, &default).map_err(|Abort| vm.abort())? {
        Some(text) => vm.new_str(&text),
        None => Value::NULL,
    })
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "alert", 1, alert);
    builtins::method(vm, n, "confirm", 1, confirm);
    builtins::method(vm, n, "prompt", 2, prompt);
}
