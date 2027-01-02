//! JS で書いた Web API（js/*.js）を起動時に読み込む
//!
//! 下請けの関数（N.*）を渡した 1 つの関数としてコンパイルし、グローバルへ定義させる。

use i3engine_js::builtins;
use i3engine_js::shape::{CONFIGURABLE, WRITABLE};
use i3engine_js::{Value, Vm};

use crate::page;

const SOURCE: &str = concat!(
    "(function(N){'use strict';\n",
    include_str!("js/core.js"),
    include_str!("js/url.js"),
    include_str!("js/encoding.js"),
    include_str!("js/streams.js"),
    include_str!("js/file.js"),
    include_str!("js/fetch.js"),
    include_str!("js/observable.js"),
    include_str!("js/xhr.js"),
    include_str!("js/eventsource.js"),
    include_str!("js/link.js"),
    include_str!("js/env.js"),
    include_str!("js/message.js"),
    include_str!("js/websocket.js"),
    include_str!("js/frame.js"),
    include_str!("js/worker.js"),
    include_str!("js/fonts.js"),
    include_str!("js/idb.js"),
    include_str!("js/media.js"),
    include_str!("js/texttrack.js"),
    include_str!("js/animation.js"),
    include_str!("js/misc.js"),
    include_str!("js/img.js"),
    include_str!("js/geometry.js"),
    include_str!("js/svg.js"),
    include_str!("js/canvas.js"),
    include_str!("js/credentials.js"),
    "\n})"
);

pub(crate) fn init(vm: &mut Vm) {
    // Uint8Array のコンストラクタ（本文の受け渡し用）
    let g = vm.global;
    let k = vm.key_from_str("Uint8Array");
    if let Ok(c) = vm.get(g, k, g) {
        vm.persistent.push(c);
        page(vm).u8_ctor = c;
    }
    crate::storage::init(vm);
    let n = vm.new_plain();
    vm.roots.push(n);
    crate::encoding::natives(vm, n);
    crate::zip::natives(vm, n);
    crate::style::natives(vm, n);
    crate::effect::natives(vm, n);
    crate::net::natives(vm, n);
    crate::websocket::natives(vm, n);
    crate::link::natives(vm, n);
    crate::frames::natives(vm, n);
    crate::prompts::natives(vm, n);
    crate::workers::natives(vm, n);
    crate::fonts::natives(vm, n);
    i3engine_js::builtins::method(vm, n, "setEventParent", 2, crate::events::set_event_parent);
    i3engine_js::builtins::method(vm, n, "setCheckpointHook", 1, crate::events::set_checkpoint_hook);
    i3engine_js::builtins::method(vm, n, "armCheckpoint", 0, crate::events::arm_checkpoint);
    i3engine_js::builtins::method(vm, n, "reportCount", 0, crate::events::report_count);
    crate::location::natives(vm, n);
    crate::media::natives(vm, n);
    crate::canvas::natives(vm, n);
    crate::img::natives(vm, n);
    crate::geometry::natives(vm, n);
    crate::credentials::natives(vm, n);
    let r = match crate::jscache::run(vm, crate::jscache::Slot::Prelude, SOURCE, "web-prelude", n) {
        Ok(r) => r,
        Err(e) => {
            page(vm).embedder.console(2, &alloc::format!("web prelude: {}", e));
            vm.roots.pop();
            return;
        }
    };
    if let Err(e) = r {
        let m = vm.error_text(e);
        page(vm).embedder.console(2, &alloc::format!("web prelude: {}", m));
    }
    vm.persistent.push(n);
    page(vm).prelude_n = n;
    vm.roots.pop();
    let _ = (builtins::arg as fn(&[Value], usize) -> Value, WRITABLE, CONFIGURABLE);
}
