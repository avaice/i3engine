//! Annex B の String.prototype の HTML メソッド（CreateHTML）

use super::{arg, method};
use crate::builtins::string::Sb;
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

/// CreateHTML(string, tag, attribute, value)
fn create_html(vm: &mut Vm, this: Value, tag: &str, attr: &str, value: Value, name: &str) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error(&alloc::format!("String.prototype.{} called on null or undefined", name)));
    }
    let s = vm.to_string(this)?;
    let mut sb = Sb::new();
    sb.push(b'<' as u16);
    sb.push_ascii(tag);
    if !attr.is_empty() {
        let v = vm.to_string(value)?;
        let v = vm.flatten(v);
        let c = vm.flat_chars(v);
        sb.push(b' ' as u16);
        sb.push_ascii(attr);
        sb.push_ascii("=\"");
        for i in 0..c.len() {
            let u = c.at(i);
            if u == b'"' as u16 {
                sb.push_ascii("&quot;");
            } else {
                sb.push(u);
            }
        }
        sb.push(b'"' as u16);
    }
    sb.push(b'>' as u16);
    sb.push_value(vm, s);
    sb.push_ascii("</");
    sb.push_ascii(tag);
    sb.push(b'>' as u16);
    Ok(sb.finish(vm))
}

macro_rules! html_methods {
    ($($f:ident, $name:literal, $tag:literal, $attr:literal, $len:literal;)*) => {
        $(fn $f(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
            create_html(vm, this, $tag, $attr, arg(args, 0), $name)
        })*
        pub fn init(vm: &mut Vm, sp: Value) {
            $(method(vm, sp, $name, $len, $f);)*
        }
    };
}

html_methods! {
    anchor, "anchor", "a", "name", 1;
    big, "big", "big", "", 0;
    blink, "blink", "blink", "", 0;
    bold, "bold", "b", "", 0;
    fixed, "fixed", "tt", "", 0;
    fontcolor, "fontcolor", "font", "color", 1;
    fontsize, "fontsize", "font", "size", 1;
    italics, "italics", "i", "", 0;
    link, "link", "a", "href", 1;
    small, "small", "small", "", 0;
    strike, "strike", "strike", "", 0;
    sub, "sub", "sub", "", 0;
    sup, "sup", "sup", "", 0;
}
