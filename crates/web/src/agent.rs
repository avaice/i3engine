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

/// 1 つの文書と、それを動かす Vm
pub struct Window {
    page: ManuallyDrop<Box<Page>>,
    agent: Rc<Agent>,
    realm: u32,
}

/// 文書の中の iframe。中の文書を開くときに渡す
#[derive(Clone)]
pub struct Opener {
    agent: Weak<Agent>,
    realm: u32,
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
        Window { page: ManuallyDrop::new(page), agent, realm }
    }

    /// iframe の中の文書を開く。出どころが外の文書と同じなら同じ Vm の中に、違えば new_vm の Vm に作る。
    /// Vm を用意できなければ doc を返す
    pub fn open_inside(opener: &Opener, new_vm: impl FnOnce() -> Option<Box<Vm>>, doc: Document, embedder: Box<dyn Embedder>, url: &str, context: Context) -> Result<Window, Document> {
        let outer = opener.agent.upgrade();
        if let Some(agent) = &outer {
            let vm = agent.enter(opener.realm);
            if frames::shares_agent(vm, url, &context)
                && let Some(realm) = vm.create_page_realm()
            {
                let proxy = frames::window_proxy(vm, opener.el);
                let vm = agent.enter(realm);
                if let Some(proxy) = proxy {
                    vm.attach_window_proxy(proxy);
                }
                let page = Page::new(vm, doc, embedder);
                Page::set_url(vm, url);
                Page::set_security(vm, context);
                frames::connect(vm, opener.realm, opener.el);
                return Ok(Window { page: ManuallyDrop::new(page), agent: agent.clone(), realm });
            }
        }
        let Some(vm) = new_vm() else { return Err(doc) };
        let mut window = Window::open(vm, doc, embedder, url, context);
        if let Some(agent) = &outer {
            window.page.storage.shelf = crate::page(agent.enter(opener.realm)).storage.shelf.clone();
        }
        Ok(window)
    }

    /// 文書の中の iframe el
    pub fn opener(&self, el: NodeId) -> Opener {
        Opener { agent: Rc::downgrade(&self.agent), realm: self.realm, el }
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
        Rc::ptr_eq(&self.agent, &other.agent)
    }
}

impl Deref for Window {
    type Target = Vm;
    fn deref(&self) -> &Vm {
        self.agent.enter(self.realm)
    }
}

impl DerefMut for Window {
    fn deref_mut(&mut self) -> &mut Vm {
        self.agent.enter(self.realm)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: ここでだけ取り出す
        let mut page = unsafe { ManuallyDrop::take(&mut self.page) };
        let before = self.agent.vm().current_realm();
        let vm = self.agent.enter(self.realm);
        frames::disconnect(vm);
        vm.detach_window_proxy();
        page.close();
        vm.retire_realm(self.realm, page);
        // 今の Realm のままだと、GC が捨てられない
        vm.switch_realm(if before == self.realm { 0 } else { before });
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
        self.embedder = Box::new(Closed);
        self.timers = Vec::new();
        self.frame_callbacks = Vec::new();
        self.frame_running = Vec::new();
    }
}
