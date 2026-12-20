//! WebIDL の legacy platform object と WindowProperties（global → Window.prototype → WindowProperties → EventTarget.prototype）
use i3engine_js::vm::*;
use i3engine_js::{Value, Vm, R};

const NAMES: [&str; 2] = ["foo", "bar"];

fn get(vm: &mut Vm, _o: Value, key: Value) -> R<Option<Value>> {
    if key.is_smi() {
        let i = key.as_smi() as usize;
        return Ok(["i0", "i1"].get(i).map(|s| vm.new_str(s)));
    }
    let k = vm.to_rust(key);
    Ok(NAMES.iter().find(|n| **n == k).map(|n| vm.new_str(&format!("v-{n}"))))
}
fn set(_: &mut Vm, _: Value, _: Value, _: Value) -> R<bool> {
    Ok(false)
}
fn delete(_: &mut Vm, _: Value, key: Value) -> R<Option<bool>> {
    Ok(if key.is_smi() { None } else { Some(false) })
}
fn keys(vm: &mut Vm, _: Value, out: &mut Vec<Value>) -> R<()> {
    out.push(Value::smi(0));
    out.push(Value::smi(1));
    for n in NAMES {
        out.push(vm.new_str(n));
    }
    Ok(())
}
fn caps(vm: &mut Vm, o: Value) -> u16 {
    vm.fixed(o, 1).as_smi() as u16
}

fn call(_: &mut Vm, _: Value, _: Value, args: &[Value]) -> R<Value> {
    Ok(Value::smi(args.len() as i32))
}

fn run(flags: u16, src: &str) -> String {
    let mut vm = Vm::new(64 << 20);
    vm.host_hooks = Some(HostHooks { get, set, delete, keys, caps, call });
    let g = vm.global;
    let et = vm.new_plain();
    let s = vm.exotic_shape(et, 2);
    let wp = vm.new_object(s);
    vm.set_fixed(wp, 0, Value::smi(1));
    vm.set_fixed(wp, 1, Value::smi(flags as i32));
    vm.put_str(g, "WP", wp, i3engine_js::shape::WRITABLE);
    vm.put_str(g, "ET", et, i3engine_js::shape::WRITABLE);
    let r = vm
        .eval_script(
            &format!("var wp = WP; Object.setPrototypeOf(globalThis, Object.create(wp)); (function(){{ {src} }})()"),
            "t",
        )
        .unwrap();
    vm.to_rust(r)
}

const WINDOW_PROPS: u16 = HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES | HOST_NAMED_PROPERTIES_OBJECT;

#[test]
fn global_chain_lookup() {
    let r = run(
        WINDOW_PROPS,
        "return [foo, typeof bar, typeof nope, 'foo' in globalThis, delete globalThis.foo].join(',')",
    );
    assert_eq!(r, "v-foo,string,undefined,true,true");
}

#[test]
fn unresolved_global_throws() {
    let r = run(WINDOW_PROPS, "try { nope; return 'no' } catch (e) { return e.name }");
    assert_eq!(r, "ReferenceError");
}

#[test]
fn window_properties_methods() {
    let r = run(
        WINDOW_PROPS,
        "var o = [];
         o.push(Reflect.defineProperty(wp, 'foo', {value: 1}), Reflect.deleteProperty(wp, 'foo'));
         o.push(Reflect.preventExtensions(wp), Reflect.isExtensible(wp));
         o.push(Reflect.setPrototypeOf(wp, {}), Reflect.setPrototypeOf(wp, ET));
         var d = Object.getOwnPropertyDescriptor(wp, 'foo');
         o.push(d && d.enumerable, d && d.configurable, d && d.value);
         o.push(Object.keys(wp).length, Reflect.ownKeys(wp).join('|'));
         return o.join(',')",
    );
    assert_eq!(r, "false,false,false,true,false,true,false,true,v-foo,0,");
}

#[test]
fn shadowing_and_set() {
    let r = run(
        WINDOW_PROPS,
        "var o = [];
         o.push(Object.prototype.hasOwnProperty.call(globalThis, 'foo'));
         foo = 5; // グローバルに自分のプロパティができる
         o.push(Object.prototype.hasOwnProperty.call(globalThis, 'foo'), foo, Object.getOwnPropertyDescriptor(wp, 'foo'));
         o.push(Object.getOwnPropertyDescriptor(wp, 'foo') === undefined ? 'hidden' : 'visible');
         globalThis.bar = 7; o.push(bar);
         return o.join(',')",
    );
    assert_eq!(r, "false,true,5,,hidden,7");
}

const LEGACY: u16 = HOST_INDEXED_GETTER | HOST_NAMED_GETTER;

#[test]
fn legacy_platform_object() {
    let r = run(
        LEGACY,
        "var o = [];
         o.push(Reflect.preventExtensions(wp), Reflect.isExtensible(wp));
         o.push(Reflect.ownKeys(wp).join('|'), Object.keys(wp).join('|'));
         wp.own = 1; wp[5] = 1;
         o.push(Reflect.ownKeys(wp).join('|'));
         o.push(Reflect.set(wp, 0, 1), Reflect.set(wp, 'foo', 1), Reflect.defineProperty(wp, 'foo', {value: 1}));
         o.push(delete wp[0], delete wp[9], Reflect.deleteProperty(wp, 'own'));
         var d = Object.getOwnPropertyDescriptor(wp, 'foo'); o.push(d.writable, d.enumerable, d.configurable);
         var c = Object.create(wp); c.foo = 2; o.push(c.foo, Object.hasOwn(c, 'foo'));
         return o.join(',')",
    );
    assert_eq!(
        r,
        "false,true,0|1|foo|bar,0|1|foo|bar,0|1|foo|bar|own,false,false,false,false,true,true,false,true,true,v-foo,false"
    );
}

#[test]
fn inline_caches_see_changes() {
    let r = run(
        WINDOW_PROPS,
        "function f() { return foo } function g(w) { return w.foo }
         var a = []; for (var i = 0; i < 6; i++) a.push(f() + g(globalThis));
         globalThis.foo = 'own'; a.push(f(), g(globalThis));
         delete globalThis.foo; a.push(f(), g(globalThis));
         return a.slice(4).join(',')",
    );
    assert_eq!(r, "v-foov-foo,v-foov-foo,own,own,v-foo,v-foo");
}

#[test]
fn override_builtins() {
    let src = "ET.foo = 'proto'; var o = [wp.foo, 'foo' in wp, Object.getOwnPropertyDescriptor(wp, 'foo') !== undefined];
               wp.bar0 = 1; return o.join(',')";
    assert_eq!(run(LEGACY, src), "proto,true,false");
    assert_eq!(run(LEGACY | HOST_OVERRIDE_BUILTINS, src), "v-foo,true,true");
}

#[test]
fn named_properties_use_own_realm_global() {
    let mut vm = Vm::new(64 << 20);
    vm.host_hooks = Some(HostHooks { get, set, delete, keys, caps, call });
    let child = vm.create_realm();
    let wp = vm.with_realm(child, |vm| {
        let et = vm.new_plain();
        let s = vm.exotic_shape(et, 2);
        let wp = vm.new_object(s);
        vm.set_fixed(wp, 0, Value::smi(1));
        vm.set_fixed(wp, 1, Value::smi(WINDOW_PROPS as i32));
        let g = vm.global;
        vm.put_str(g, "WP", wp, i3engine_js::shape::WRITABLE);
        wp
    });
    vm.eval_script_in(child, "Object.setPrototypeOf(globalThis, Object.create(WP)); var bar = 1", "c").unwrap();
    let (g, inner) = (vm.global, vm.realm_global(child));
    vm.put_str(g, "wp", wp, i3engine_js::shape::WRITABLE);
    vm.put_str(g, "inner", inner, i3engine_js::shape::WRITABLE);
    // 親の foo は子の foo を隠さず、子の bar は子の名前を隠す
    let r = vm.eval_script("var foo = 1; [inner.foo, inner.bar, 'foo' in wp, 'bar' in wp].join(',')", "t").unwrap();
    assert_eq!(vm.to_rust(r), "v-foo,1,true,false");
}

/// document.all と同じ性質の Host オブジェクト
#[test]
fn html_dda() {
    let mut vm = Vm::new(64 << 20);
    vm.host_hooks = Some(HostHooks { get, set, delete, keys, caps, call });
    let proto = vm.new_plain();
    let s = vm.exotic_html_dda_shape(proto, 2);
    let o = vm.new_object(s);
    vm.set_fixed(o, 0, Value::smi(1));
    vm.set_fixed(o, 1, Value::smi((HOST_INDEXED_GETTER | HOST_NAMED_GETTER) as i32));
    let g = vm.global;
    vm.put_str(g, "all", o, i3engine_js::shape::WRITABLE);
    let r = vm
        .eval_script(
            "[typeof all, !all, all == null, all === undefined, undefined === all, (all ?? 1) === all, all[1], all.foo, all(), all(1, 2), Reflect.apply(all, null, [1])].join()",
            "t",
        )
        .unwrap();
    assert_eq!(vm.to_rust(r), "undefined,true,true,false,false,true,i1,v-foo,0,2,1");
}
