//! 外がプロパティを持つ Host オブジェクト（host_hooks）
use i3engine_js::shape::ObjKind;
use i3engine_js::vm::HostHooks;
use i3engine_js::{R, Value, Vm};
use std::cell::RefCell;

thread_local! {
    static NAMED: RefCell<Vec<(String, String)>> = RefCell::new(Vec::new());
}

const LIST: [&str; 3] = ["a", "b", "c"];

fn get(vm: &mut Vm, _o: Value, key: Value) -> R<Option<Value>> {
    if key.is_smi() {
        let i = key.as_smi() as usize;
        return Ok(LIST.get(i).map(|s| vm.new_str(s)));
    }
    let k = vm.to_rust(key);
    let v = NAMED.with(|n| n.borrow().iter().find(|(a, _)| *a == k).map(|(_, b)| b.clone()));
    Ok(v.map(|s| vm.new_str(&s)))
}

fn set(vm: &mut Vm, _o: Value, key: Value, v: Value) -> R<bool> {
    if key.is_smi() {
        return Ok(false);
    }
    let k = vm.to_rust(key);
    let s = vm.to_string(v)?;
    let s = vm.to_rust(s);
    NAMED.with(|n| {
        let mut n = n.borrow_mut();
        match n.iter_mut().find(|(a, _)| *a == k) {
            Some(e) => e.1 = s,
            None => n.push((k, s)),
        }
    });
    Ok(true)
}

fn delete(vm: &mut Vm, _o: Value, key: Value) -> R<Option<bool>> {
    if key.is_smi() {
        return Ok(Some((key.as_smi() as usize) >= LIST.len()));
    }
    let k = vm.to_rust(key);
    NAMED.with(|n| n.borrow_mut().retain(|(a, _)| *a != k));
    Ok(Some(true))
}

fn keys(vm: &mut Vm, _o: Value, out: &mut Vec<Value>) -> R<()> {
    for i in 0..LIST.len() {
        out.push(Value::smi(i as i32));
    }
    let names: Vec<String> = NAMED.with(|n| n.borrow().iter().map(|(a, _)| a.clone()).collect());
    for k in names {
        out.push(vm.new_str(&k));
    }
    Ok(())
}

fn length(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::smi(LIST.len() as i32))
}

#[test]
fn exotic_host_object() {
    let mut vm = Vm::new(64 << 20);
    vm.host_hooks = Some(HostHooks { get, set, delete, keys, caps: |_, _| 0, call: |_, _, _, _| Ok(Value::UNDEFINED) });
    let proto = vm.new_plain();
    i3engine_js::builtins::method(&mut vm, proto, "getItem", 1, length);
    i3engine_js::builtins::accessor(&mut vm, proto, "length", Some(length), None);
    let s = vm.exotic_shape(proto, 2);
    let o = vm.new_object(s);
    vm.set_fixed(o, 0, Value::smi(99));
    assert_eq!(vm.obj_kind(o), ObjKind::Host);
    let g = vm.global;
    vm.put_str(g, "store", o, i3engine_js::shape::WRITABLE);
    let src = r#"
        var out = [];
        out.push(store[0], store[2], store[3], store.length, 1 in store, 5 in store);
        store.foo = "bar"; store.n = 5;
        out.push(store.foo, store.n, typeof store.n, "foo" in store, Object.keys(store).join("|"));
        store.getItem = 1;            // 名前の setter はプロトタイプにある名前でも呼ばれる。プロトタイプにある名前は見えない
        out.push(typeof store.getItem, Object.keys(store).join("|"));
        delete store.foo;
        out.push(store.foo, "foo" in store, delete store[0], delete store[7]);
        var sum = ""; for (var k in store) sum += k + ","; out.push(sum);
        function f(x) { return x.foo } store.foo = "again"; for (var i = 0; i < 5; i++) f(store);
        store.foo = "changed"; out.push(f(store));
        out.join(" ");
    "#;
    let r = vm.eval_script(src, "t").unwrap();
    let r = vm.to_rust(r);
    assert_eq!(
        r,
        "a c  3 true false bar 5 string true 0|1|2|foo|n function 0|1|2|foo|n  false false true 0,1,2,n, changed"
    );
}
