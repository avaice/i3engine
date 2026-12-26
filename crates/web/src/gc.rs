//! ラッパーとタイマーの生き死にを JS の GC に教える
//!
//! - 文書につながったノードのラッパーは生かす（足したプロパティやリスナーを失わないため）
//! - 外れた木は、その木のラッパーのどれかが生きていれば、木の全部のラッパーを生かす
//! - 印のつかなかったラッパーは表から消す（ノードは次に使われたとき作り直す）

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use engine::NodeId;
use i3engine_js::{Gc, Host, Value, Vm};

use crate::Page;

/// Vm の user と同じ Page を指す（Host のメソッドには Vm が渡されないため）
pub(crate) struct Link(pub(crate) *mut Page);

impl Link {
    fn page(&mut self) -> Option<&'static mut Page> {
        unsafe { self.0.as_mut() }
    }
}

/// 木の根（親をたどった先。shadow root なら host の側へ続ける）
fn root_of(p: &Page, n: NodeId) -> NodeId {
    crate::shadow::including_root(&p.doc, n)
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
        let doc_root = p.doc.root();
        // 木ごとに、生きているラッパーがあるか
        let mut alive: BTreeMap<u32, bool> = BTreeMap::new();
        for (i, &w) in p.wrappers.iter().enumerate() {
            if w.0 == 0 {
                continue;
            }
            let r = root_of(p, NodeId::from_index(i));
            let e = alive.entry(r.index() as u32).or_insert(r == doc_root);
            *e |= gc.is_marked(w);
        }
        let extra = p.doc.has_extra_docs();
        for (i, &w) in p.wrappers.iter().enumerate() {
            if w.0 == 0 {
                continue;
            }
            let n = NodeId::from_index(i);
            let live = if gc.is_marked(w) {
                true
            } else {
                let r = root_of(p, n);
                let a = alive.get(&(r.index() as u32)).copied().unwrap_or(false);
                if a {
                    out.push(w);
                }
                a
            };
            // 生きているノードの文書のラッパーも生かす
            if extra && live && p.doc.is_alive(n) {
                let d = p.doc.owner(n);
                if let Some(&dw) = p.wrappers.get(d.index()) {
                    if dw.0 != 0 && !gc.is_marked(dw) {
                        out.push(dw);
                    }
                }
            }
        }
        // 生きている要素の Attr（スクリプトが付けたプロパティを失わないように）
        for (&(n, what), &map) in p.node_cache.iter() {
            if what == crate::attrs::CACHE_ATTRS && !gc.is_marked(map) && p.wrappers.get(n as usize).is_some_and(|&w| w.0 != 0 && gc.is_marked(w)) {
                out.push(map);
            }
        }
        // 生きている木を見ている MutationObserver
        for o in p.mutation.observers(|n| alive.get(&(root_of(p, n).index() as u32)).copied().unwrap_or(n == doc_root)) {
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
