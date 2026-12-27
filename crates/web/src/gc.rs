//! ラッパーとタイマーの生き死にを JS の GC に教える
//!
//! - 文書につながったノードのラッパーは生かす（足したプロパティやリスナーを失わないため）
//! - 外れた木は、その木のラッパーのどれかが生きていれば、木の全部のラッパーを生かす
//! - 印のつかなかったラッパーは表から消す（ノードは次に使われたとき作り直す）

use alloc::vec::Vec;

use engine::{Document, NodeId};
use i3engine_js::{Gc, Host, Value, Vm};

use crate::Page;

/// Vm の user と同じ Page を指す（Host のメソッドには Vm が渡されないため）
pub(crate) struct Link {
    page: *mut Page,
    /// GC の途中だけある（1回の GC で trace は何度も呼ばれる。その間、木は変わらない）
    trees: Option<Trees>,
}

impl Link {
    pub(crate) fn new(page: *mut Page) -> Self {
        Link { page, trees: None }
    }

    fn page(&mut self) -> Option<&'static mut Page> {
        unsafe { self.page.as_mut() }
    }
}

const UNKNOWN: u32 = u32::MAX;

/// 木ごとの生き死に
struct Trees {
    /// ノードの木の根（親をたどった先。shadow root なら host の側へ続ける）
    roots: Vec<u32>,
    /// 根の番号の木に、生きているラッパーがあるか
    live: Vec<bool>,
    /// まだ印のないラッパーのノード
    pending: Vec<u32>,
    path: Vec<u32>,
}

impl Trees {
    fn new(p: &Page) -> Self {
        let mut t = Trees { roots: Vec::new(), live: Vec::new(), pending: Vec::new(), path: Vec::new() };
        t.set_live(p.doc.root().index() as u32);
        t.pending.extend(p.wrappers.iter().enumerate().filter(|(_, w)| w.0 != 0).map(|(i, _)| i as u32));
        t
    }

    fn root_of(&mut self, doc: &Document, n: u32) -> u32 {
        let mut at = n;
        let root = loop {
            match self.roots.get(at as usize) {
                Some(&r) if r != UNKNOWN => break r,
                _ => {}
            }
            self.path.push(at);
            let id = NodeId::from_index(at as usize);
            match doc.parent(id).or_else(|| doc.shadow_host(id)) {
                Some(up) => at = up.index() as u32,
                None => break at,
            }
        };
        for n in self.path.drain(..) {
            let i = n as usize;
            if self.roots.len() <= i {
                self.roots.resize(i + 1, UNKNOWN);
            }
            self.roots[i] = root;
        }
        root
    }

    fn set_live(&mut self, root: u32) {
        let i = root as usize;
        if self.live.len() <= i {
            self.live.resize(i + 1, false);
        }
        self.live[i] = true;
    }

    fn is_live(&mut self, doc: &Document, n: u32) -> bool {
        let r = self.root_of(doc, n);
        self.live.get(r as usize).copied().unwrap_or(false)
    }
}

impl Host for Link {
    fn uncaught(&mut self, message: &str) {
        if let Some(p) = self.page() {
            p.embedder.console(2, &alloc::format!("Uncaught {}", message));
        }
    }

    fn console(&mut self, level: u8, message: &str) {
        if let Some(p) = self.page() {
            p.embedder.console(level, message);
        }
    }

    fn import_requested(&mut self) -> bool {
        true
    }

    fn imports_pending(&mut self, vm: &mut Vm) {
        crate::script::take_imports(vm);
    }

    fn trace(&mut self, gc: &Gc, out: &mut Vec<Value>) {
        let Some(p) = self.page() else { return };
        let trees = self.trees.get_or_insert_with(|| Trees::new(p));
        let extra = p.doc.has_extra_docs();
        // 生きているノードの文書のラッパーも生かす
        let keep_owner = |n: u32, out: &mut Vec<Value>| {
            let n = NodeId::from_index(n as usize);
            if extra
                && p.doc.is_alive(n)
                && let Some(&dw) = p.wrappers.get(p.doc.owner(n).index())
                && dw.0 != 0
                && !gc.is_marked(dw)
            {
                out.push(dw);
            }
        };
        let mut pending = core::mem::take(&mut trees.pending);
        pending.retain(|&n| {
            let marked = gc.is_marked(p.wrappers[n as usize]);
            if marked {
                let r = trees.root_of(&p.doc, n);
                trees.set_live(r);
                keep_owner(n, out);
            }
            !marked
        });
        pending.retain(|&n| {
            let live = trees.is_live(&p.doc, n);
            if live {
                out.push(p.wrappers[n as usize]);
                keep_owner(n, out);
            }
            !live
        });
        trees.pending = pending;
        // 生きている要素の Attr（スクリプトが付けたプロパティを失わないように）
        for (&(n, what), &map) in p.node_cache.iter() {
            if what == crate::attrs::CACHE_ATTRS && !gc.is_marked(map) && p.wrappers.get(n as usize).is_some_and(|&w| w.0 != 0 && gc.is_marked(w)) {
                out.push(map);
            }
        }
        // 生きている木を見ている MutationObserver
        for o in p.mutation.observers(|n| trees.is_live(&p.doc, n.index() as u32)) {
            if !gc.is_marked(o) {
                out.push(o);
            }
        }
        // 読み込み中のスクリプト（文書から外されても onload を失わないように）
        for n in p.scripts.loading() {
            if let Some(&w) = p.wrappers.get(n.index()) {
                if w.0 != 0 && !gc.is_marked(w) {
                    out.push(w);
                }
            }
        }
        for v in p.scripts.error_values() {
            if !gc.is_marked(v) {
                out.push(v);
            }
        }
        p.canvas.trace(gc, &p.wrappers, out);
        for t in p.timers.iter() {
            if !gc.is_marked(t.callback) {
                out.push(t.callback);
            }
            for &a in t.args.iter() {
                if !gc.is_marked(a) {
                    out.push(a);
                }
            }
        }
        for &(_, f) in p.frame_callbacks.iter().chain(p.frame_running.iter()) {
            if !gc.is_marked(f) {
                out.push(f);
            }
        }
    }

    fn after_mark(&mut self, gc: &Gc) {
        self.trees = None;
        let Some(p) = self.page() else { return };
        for w in p.wrappers.iter_mut() {
            if w.0 != 0 && !gc.is_marked(*w) {
                *w = Value(0);
            }
        }
        p.canvas.sweep(gc);
        p.lists.sweep(gc);
        p.mutation.sweep(|v| gc.is_marked(v));
        p.node_cache.retain(|_, v| gc.is_marked(*v));
        crate::dom::sweep_orphans(p);
    }
}
