//! Realm: 組み込みオブジェクトと大域オブジェクトの組。Vm は今の Realm の状態を持ち、切り替えるときに入れ替える

use crate::object::R;
use crate::shape::ObjKind;
use crate::value::Value;
use crate::vm::{MAX_REALMS, NATIVE_INDEX_BITS, Vm};
use alloc::boxed::Box;
use alloc::string::String;
use core::any::Any;

pub(crate) const INDEX_MASK: u32 = (1 << NATIVE_INDEX_BITS) - 1;

/// Realm の使われ方
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RealmState {
    #[default]
    Live,
    /// 外は使い終えた。中のものが届くところに残っている間だけ生かす
    Retired,
    /// 番号が空いている
    Free,
}

/// 切り替えても入れ替えない、Realm ごとの情報
#[derive(Default)]
pub struct RealmInfo {
    /// Host と user を持つ Realm（ShadowRealm の中なら、それを作った側）
    pub(crate) owner: u32,
    pub(crate) state: RealmState,
    /// GC の途中で、中のものに印がついた
    pub(crate) used: bool,
    /// retire で預かったもの
    pub(crate) kept: Option<Box<dyn Any>>,
}

impl Vm {
    /// 組み込み関数の番号（今の Realm のもの）を固定フィールド 0 の値にする
    #[inline]
    pub fn native_value(&self, index: u32) -> Value {
        debug_assert!(index <= INDEX_MASK);
        Value::smi((index | self.realm << NATIVE_INDEX_BITS) as i32)
    }

    /// 組み込み関数の natives の番号
    #[inline]
    pub fn native_index_of(&self, f: Value) -> usize {
        (self.fixed(f, 0).as_smi() as u32 & INDEX_MASK) as usize
    }

    /// 組み込み関数を呼ぶ前に、その Realm へ移る（natives の番号を返す）。
    /// 埋め込む側の関数で、this が別の Realm の Host オブジェクトなら、中身を持つそちらへ移る
    #[inline]
    pub(crate) fn native_enter(&mut self, f: Value, this: Value) -> usize {
        self.spend(16);
        let v = self.fixed(f, 0).as_smi() as u32;
        if self.multi_realm {
            let host = self.natives[(v & INDEX_MASK) as usize].host;
            let realm = if host { self.host_realm(this) } else { None }.unwrap_or(v >> NATIVE_INDEX_BITS);
            self.switch_realm(realm);
        }
        (v & INDEX_MASK) as usize
    }

    /// 組み込み関数 f が、今の Realm のままで動くか
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[inline]
    pub(crate) fn same_realm(&self, f: Value, this: Value) -> bool {
        !self.multi_realm || {
            let v = self.fixed(f, 0).as_smi() as u32;
            let host = self.natives[(v & INDEX_MASK) as usize].host;
            if host { self.host_realm(this) } else { None }.unwrap_or(v >> NATIVE_INDEX_BITS) == self.realm
        }
    }

    /// Host オブジェクトの種類を、今の Realm のものとして固定フィールド 0 に入れる値。
    /// 別の Realm のものとは値が違うので、比べれば中身を取り違えない
    #[inline]
    pub fn host_value(&self, tag: i32) -> Value {
        self.native_value(tag as u32)
    }

    /// Host オブジェクトの Realm
    #[inline]
    pub fn host_realm(&self, o: Value) -> Option<u32> {
        if !self.heap_is_object(o) || self.obj_kind(o) != ObjKind::Host {
            return None;
        }
        let tag = self.fixed(o, 0);
        tag.is_smi().then(|| tag.as_smi() as u32 >> NATIVE_INDEX_BITS)
    }

    /// Host オブジェクトの種類（host_value に渡した値）
    #[inline]
    pub fn host_tag(&self, o: Value) -> Option<i32> {
        let tag = self.fixed(o, 0);
        tag.is_smi().then(|| (tag.as_smi() as u32 & INDEX_MASK) as i32)
    }

    /// コードの Realm へ移る
    #[inline]
    pub(crate) fn enter_code_realm(&mut self, code: Value) {
        if self.multi_realm {
            let r = self.code_realm(code);
            self.switch_realm(r);
        }
    }

    fn exchange_realm(&mut self, i: usize) {
        let r = &mut self.realms[i];
        core::mem::swap(&mut self.intr, &mut r.intr);
        core::mem::swap(&mut self.global, &mut r.global);
        core::mem::swap(&mut self.global_lex, &mut r.global_lex);
        core::mem::swap(&mut self.global_lex_names, &mut r.global_lex_names);
        core::mem::swap(&mut self.global_lex_values, &mut r.global_lex_values);
        core::mem::swap(&mut self.global_const, &mut r.global_const);
        core::mem::swap(&mut self.global_var_names, &mut r.global_var_names);
        core::mem::swap(&mut self.persistent, &mut r.persistent);
        core::mem::swap(&mut self.legacy, &mut r.legacy);
        core::mem::swap(&mut self.user, &mut r.user);
        core::mem::swap(&mut self.eval_allowed, &mut r.eval_allowed);
        core::mem::swap(&mut self.host, &mut r.host);
    }

    /// 今の Realm を切り替える
    pub fn switch_realm(&mut self, to: u32) {
        let from = self.realm;
        if from == to {
            return;
        }
        self.exchange_realm(from as usize);
        self.exchange_realm(to as usize);
        self.realm = to;
    }

    /// 新しい Realm を作って番号を返す（組み込みオブジェクトと大域オブジェクトは新しく作る）
    pub fn create_realm(&mut self) -> u32 {
        let id = self.free_realm().expect("js: too many realms");
        let (user, eval_allowed, owner) = (self.user, self.eval_allowed, self.owner());
        self.realm_info[id as usize].owner = owner;
        if self.realm_info[owner as usize].state == RealmState::Retired {
            self.realm_info[id as usize].state = RealmState::Retired;
            self.retired += 1;
        }
        self.with_realm(id, |vm| (vm.user, vm.eval_allowed) = (user, eval_allowed));
        self.fill_realm(id);
        id
    }

    /// 自分の Host と user を持つ Realm を作る（iframe の文書）。Realm が多すぎれば None
    pub fn create_page_realm(&mut self) -> Option<u32> {
        let id = self.free_realm()?;
        self.realm_info[id as usize].owner = id;
        self.fill_realm(id);
        Some(id)
    }

    fn free_realm(&mut self) -> Option<u32> {
        let free = |vm: &Vm| vm.realm_info.iter().position(|info| info.state == RealmState::Free);
        let mut found = free(self);
        if found.is_none() && self.realms.len() >= MAX_REALMS && self.gc_enabled {
            self.gc();
            found = free(self);
        }
        let id = match found {
            Some(id) => id,
            None if self.realms.len() < MAX_REALMS => {
                self.realms.push(Default::default());
                self.realm_info.push(Default::default());
                self.realms.len() - 1
            }
            None => return None,
        };
        self.realms[id].eval_allowed = true;
        self.realm_info[id] = RealmInfo::default();
        self.multi_realm = true;
        Some(id as u32)
    }

    fn fill_realm(&mut self, id: u32) {
        let gc = core::mem::replace(&mut self.gc_enabled, false);
        self.building = true;
        self.with_realm(id, crate::builtins::init_realm);
        self.building = false;
        self.gc_enabled = gc;
    }

    /// 外が Realm を使い終えた。中のものがどこからも届かなくなったら、GC が kept と一緒に捨てる。
    /// size は kept のおおよそのバイト数で、その分だけ次の GC を早める
    pub fn retire_realm(&mut self, realm: u32, kept: Box<dyn Any>, size: usize) {
        self.heap.next_gc = self.heap.next_gc.saturating_sub(size);
        self.realm_info[realm as usize].kept = Some(kept);
        for info in self.realm_info.iter_mut().filter(|info| info.owner == realm && info.state == RealmState::Live) {
            info.state = RealmState::Retired;
            self.retired += 1;
        }
    }

    /// 使っている Realm の数（空いた番号を除く）
    pub fn realm_count(&self) -> usize {
        self.realm_info.iter().filter(|info| info.state != RealmState::Free).count()
    }

    /// 今の Realm の Host と user を持つ Realm
    pub fn owner(&self) -> u32 {
        self.realm_info[self.realm as usize].owner
    }

    /// 自分の Host を持つ Realm の番号
    pub fn page_realms(&self) -> impl Iterator<Item = u32> + use<> {
        let own: alloc::vec::Vec<u32> =
            self.realm_info.iter().enumerate().filter(|(i, info)| info.owner == *i as u32 && info.state != RealmState::Free).map(|(i, _)| i as u32).collect();
        own.into_iter()
    }

    /// Host を取り出して f に渡す
    pub(crate) fn with_host<T>(&mut self, f: impl FnOnce(&mut Vm, &mut dyn crate::Host) -> T) -> Option<T> {
        let owner = self.owner();
        self.with_realm(owner, |vm| {
            let mut host = vm.host.take()?;
            let out = f(vm, &mut *host);
            vm.host = Some(host);
            Some(out)
        })
    }

    /// 今のスクリプトを呼んだ側の Realm。組み込み関数の中では、それを呼んだスクリプトの Realm
    pub fn caller_realm(&self) -> Option<u32> {
        self.frames.last().map(|f| self.code(f.code).realm as u32)
    }

    /// 今のスクリプトの関数を呼んだ側の Realm
    pub fn outer_realm(&self) -> Option<u32> {
        self.frames.last().map(|f| f.caller_realm as u32)
    }

    // ---- WindowProxy ----

    /// 今の Realm の this と globalThis を proxy にし、proxy をその大域オブジェクトへ素通しにする。
    /// Realm のスクリプトを動かす前に呼ぶ
    pub fn attach_window_proxy(&mut self, proxy: Value) {
        self.intr.proxy_target = self.fixed(proxy, 0);
        self.intr.proxy_handler = self.fixed(proxy, 1);
        self.intr.global_this = proxy;
        let g = self.global;
        self.set_fixed(proxy, 0, g);
        self.set_fixed(proxy, 1, Value::UNDEFINED);
        self.put_str(g, "globalThis", proxy, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    }

    /// attach_window_proxy の前の動きに戻す
    pub fn detach_window_proxy(&mut self) {
        let proxy = self.intr.global_this;
        if proxy != self.global && self.fixed(proxy, 0) == self.global {
            let (target, handler) = (self.intr.proxy_target, self.intr.proxy_handler);
            self.set_fixed(proxy, 0, target);
            self.set_fixed(proxy, 1, handler);
        }
    }

    /// v が今の Realm の window か
    #[inline]
    pub fn is_global_this(&self, v: Value) -> bool {
        v == self.intr.global_this || v == self.global
    }

    /// v がどれかの Realm の window なら、その Realm
    pub fn window_realm(&self, v: Value) -> Option<u32> {
        if self.is_global_this(v) {
            return Some(self.realm);
        }
        (0..self.realms.len() as u32).find(|&r| r != self.realm && self.heap_is_object(v) && {
            let data = &self.realms[r as usize];
            v == data.global || v == data.intr.global_this && self.fixed(v, 0) == data.global
        })
    }

    /// 今の Realm の番号
    pub fn current_realm(&self) -> u32 {
        self.realm
    }

    /// Realm の大域オブジェクト
    pub fn realm_global(&self, realm: u32) -> Value {
        if realm == self.realm { self.global } else { self.realms[realm as usize].global }
    }

    /// 指定した Realm を今の Realm にして f を実行する（終わったら戻す）
    pub fn with_realm<T>(&mut self, realm: u32, f: impl FnOnce(&mut Vm) -> T) -> T {
        let saved = self.realm;
        self.realm_pins.push(saved);
        self.switch_realm(realm);
        let r = f(self);
        self.switch_realm(saved);
        self.realm_pins.pop();
        r
    }

    /// f の間、realms を GC に捨てさせない
    pub fn with_pinned<T>(&mut self, realms: &[u32], f: impl FnOnce(&mut Vm) -> T) -> T {
        let pins = self.realm_pins.len();
        self.realm_pins.extend_from_slice(realms);
        let r = f(self);
        self.realm_pins.truncate(pins);
        r
    }

    /// 指定した Realm でスクリプトを実行する。例外は文字列にして返す
    pub fn eval_script_in(&mut self, realm: u32, text: &str, name: &str) -> Result<Value, String> {
        self.with_realm(realm, |vm| vm.eval_script(text, name))
    }

    /// 関数の [[Realm]]（GetFunctionRealm）。呼べない値や Proxy の取り消しは TypeError
    pub fn function_realm(&mut self, f: Value) -> R<u32> {
        let mut f = f;
        loop {
            if !self.heap_is_object(f) {
                return Ok(self.realm);
            }
            match self.obj_kind(f) {
                ObjKind::Function => {
                    let c = self.fixed(f, 0);
                    return Ok(self.code_realm(c));
                }
                ObjKind::Native => return Ok(self.fixed(f, 0).as_smi() as u32 >> NATIVE_INDEX_BITS),
                ObjKind::Bound => f = self.fixed(f, 0),
                ObjKind::Wrapped => return Ok(self.fixed(f, 1).as_smi() as u32),
                ObjKind::Proxy => {
                    let handler = self.fixed(f, 1);
                    if handler == Value::NULL {
                        return Err(self.type_error("Cannot perform operation on a revoked proxy"));
                    }
                    f = self.fixed(f, 0);
                }
                _ => return Ok(self.realm),
            }
        }
    }
}
