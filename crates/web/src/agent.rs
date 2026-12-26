//! 文書を動かす Vm。出どころが同じ iframe の文書は、外の文書と 1 つの Vm を使い、Realm だけを分ける
//!
//! Window は 1 つの文書（Page）の持ち主で、Vm として使うと、その文書の Realm に切り替わる。
//! 捨てたあとも、中のオブジェクトを外の文書のスクリプトが持っていれば、Page は Vm の中に残る（retire）。

use alloc::boxed::Box;
use alloc::rc::{Rc, Weak};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::mem::ManuallyDrop;
use core::ops::{Deref, DerefMut};

use engine::{Document, NodeId};
use i3engine_js::Vm;

use crate::security::Context;
use crate::{Embedder, Page, frames};

struct Agent {
    vm: UnsafeCell<Box<Vm>>,
}

impl Agent {
    #[allow(clippy::mut_from_ref)]
    fn vm(&self) -> &mut Vm {
        // SAFETY: Agent は Rc で 1 つのスレッドだけが持つ。Vm は Agent の中にあり、場所を変えない。
        // スクリプトの途中で呼ばれる Embedder は Vm に触れない約束なので、ほかの借用と同時には使われない
        unsafe { &mut *self.vm.get() }
    }

    /// realm に切り替えた Vm
    #[allow(clippy::mut_from_ref)]
    fn enter(&self, realm: u32) -> &mut Vm {
        let vm = self.vm();
        vm.switch_realm(realm);
        vm
    }
}

/// 文書を動かす所
struct Place {
    agent: Rc<Agent>,
    realm: u32,
}

impl Place {
    #[allow(clippy::mut_from_ref)]
    fn enter(&self) -> &mut Vm {
        self.agent.enter(self.realm)
    }
}

/// 1 つの文書と、それを動かす Vm。
/// 同じ Vm で動く Window（shares_vm）から借りた Vm は、同時に 1 つしか使えない。ほかの Window に触れると、
/// 前に借りた Vm も、あとから触れた文書に切り替わる。Embedder の中からは、どの Window の Vm にも触れない
pub struct Window {
    page: ManuallyDrop<Box<Page>>,
    place: Rc<Place>,
}

/// 文書の中の iframe。中の文書を開くときに渡す。文書を捨てたあとは、外の文書がないものとして開く
#[derive(Clone)]
pub struct Opener {
    place: Weak<Place>,
    el: NodeId,
}

impl Window {
    /// 一番上の文書を開く
    pub fn open(mut vm: Box<Vm>, doc: Document, embedder: Box<dyn Embedder>, url: &str, context: Context) -> Window {
        let page = Page::new(&mut vm, doc, embedder);
        Page::set_url(&mut vm, url);
        Page::set_security(&mut vm, context);
        let realm = vm.current_realm();
        let agent = Rc::new(Agent { vm: UnsafeCell::new(vm) });
        Window { page: ManuallyDrop::new(page), place: Rc::new(Place { agent, realm }) }
    }

    /// iframe の中の文書を開く。出どころが外の文書と同じなら同じ Vm の中に、違えば new_vm の Vm に作る。
    /// Vm を用意できなければ doc を返す
    pub fn open_inside(opener: &Opener, new_vm: impl FnOnce() -> Option<Box<Vm>>, doc: Document, embedder: Box<dyn Embedder>, url: &str, context: Context) -> Result<Window, Document> {
        let outer = opener.place.upgrade();
        if let Some(outer) = &outer {
            let vm = outer.enter();
            if frames::shares_agent(vm, url, &context)
                && let Some(realm) = vm.create_page_realm()
            {
                let proxy = frames::window_proxy(vm, opener.el);
                let place = Place { agent: outer.agent.clone(), realm };
                let vm = place.enter();
                if let Some(proxy) = proxy {
                    vm.attach_window_proxy(proxy);
                }
                let page = Page::new(vm, doc, embedder);
                Page::set_url(vm, url);
                Page::set_security(vm, context);
                frames::connect(vm, outer.realm, opener.el);
                return Ok(Window { page: ManuallyDrop::new(page), place: Rc::new(place) });
            }
        }
        let Some(vm) = new_vm() else { return Err(doc) };
        let mut window = Window::open(vm, doc, embedder, url, context);
        if let Some(outer) = &outer {
            window.page.storage.shelf = crate::page(outer.enter()).storage.shelf.clone();
        }
        Ok(window)
    }

    /// 文書の中の iframe el
    pub fn opener(&self, el: NodeId) -> Opener {
        Opener { place: Rc::downgrade(&self.place), el }
    }

    /// Page のある場所。Window を捨てるまで変わらない
    pub fn page_ptr(&mut self) -> *mut Page {
        &raw mut **self.page
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// other と同じ Vm で動いているか
    pub fn shares_vm(&self, other: &Window) -> bool {
        Rc::ptr_eq(&self.place.agent, &other.place.agent)
    }
}

impl Deref for Window {
    type Target = Vm;
    fn deref(&self) -> &Vm {
        self.place.enter()
    }
}

impl DerefMut for Window {
    fn deref_mut(&mut self) -> &mut Vm {
        self.place.enter()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: ここでだけ取り出す
        let mut page = unsafe { ManuallyDrop::take(&mut self.page) };
        let realm = self.place.realm;
        let before = self.place.agent.vm().current_realm();
        let vm = self.place.enter();
        frames::disconnect(vm);
        vm.detach_window_proxy();
        page.close();
        let size = page.doc.memory() + page.canvas.memory();
        vm.retire_realm(realm, page, size);
        // 今の Realm のままだと、GC が捨てられない
        vm.switch_realm(if before == realm { 0 } else { before });
    }
}

/// 使い終えた文書の Embedder。何も出さず、通信もしない
struct Closed;

impl Embedder for Closed {
    fn console(&mut self, _level: u8, _message: &str) {}
    fn now(&mut self) -> f64 {
        0.0
    }
}

impl Page {
    /// 外とのつながりを切る。DOM は、中のものを持っているスクリプトのために残す
    fn close(&mut self) {
        // Closed は乱数を出せないので、crypto の種を先に作っておく
        crate::encoding::random_seed(self);
        // Closed から読む空の保存データを、ほかの文書と共有しない
        self.storage.shelf = Default::default();
        self.embedder = Box::new(Closed);
        self.timers = Vec::new();
        self.frame_callbacks = Vec::new();
        self.frame_running = Vec::new();
    }
}
