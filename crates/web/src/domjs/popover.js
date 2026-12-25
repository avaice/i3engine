// popover と、ボタンからの操作（popovertarget・commandfor）。手順は HTML の仕様の名前に合わせる
const pops = new WeakMap();
const pState = el => {
  let s = pops.get(el);
  if (!s) pops.set(el, s = { showing: false, busy: false, mode: null, invoker: null, previous: null });
  return s;
};
const autos = [], hints = [];
let pointerPopover = null, pointerDown = false;
const typeOf = el => {
  if (el.namespaceURI !== HTML_NS || !el.hasAttribute('popover')) return null;
  const v = el.getAttribute('popover').toLowerCase();
  return v === '' || v === 'auto' ? 'auto' : v === 'hint' ? 'hint' : 'manual';
};
const isShowing = el => { const s = pops.get(el); return s !== undefined && s.showing; };
// 自分から flat tree をたどって、f に当てはまる最初の要素
const flatFind = (n, f) => { for (; n; n = N.flatParent(n)) if (n.nodeType === ELEMENT && f(n)) return n; return null; };
const contains = (a, b) => { for (; b; b = b.parentNode || (b instanceof ShadowRoot ? b.host : null)) if (a === b) return true; return false; };
const invalidState = m => dom(m, 'InvalidStateError');

// check popover validity
function validity(el, showing, fail) {
  if (typeOf(el) === null) {
    if (fail) throw dom("The element does not have a valid 'popover' attribute.", 'NotSupportedError');
    return false;
  }
  if (isShowing(el) !== showing) return false;
  if (!el.isConnected || (isH(el, 'dialog') && dState(el).modal)) {
    if (fail) throw invalidState('The element is not connected or is already open as a modal dialog.');
    return false;
  }
  return true;
}
// topmost popover ancestor
function topmostAncestor(el, list, source, isPopover) {
  const at = new Map(list.map((p, i) => [p, i]));
  if (isPopover) at.set(el, list.length);
  const hintLike = !isPopover || typeOf(el) === 'hint';
  let top = null;
  const check = c => {
    c = flatFind(c, p => at.has(p) && isShowing(p) && (hintLike || pState(p).mode === 'auto'));
    if (c && (top === null || at.get(top) < at.get(c))) top = c;
  };
  check(N.flatParent(el));
  check(source);
  return top;
}
function closeList(list, focusPrevious, fire) {
  while (list.length) hidePopover(list[list.length - 1], focusPrevious, fire, false);
}
// hide popover stack until
function hideStack(end, list, focusPrevious, fire) {
  let again;
  do {
    const i = list.indexOf(end), last = list[i + 1];
    if (last === undefined) return;
    while (isShowing(last) && list.length) hidePopover(list[list.length - 1], focusPrevious, fire, false);
    again = list.includes(end) && list[list.length - 1] !== end;
    if (again) fire = false;
  } while (again);
}
// hide all popovers until。end が null なら文書
function hideUntil(end, focusPrevious, fire) {
  if (end === null) {
    closeList(hints, focusPrevious, fire);
    closeList(autos, focusPrevious, fire);
  } else if (hints.includes(end)) {
    hideStack(end, hints, focusPrevious, fire);
  } else {
    closeList(hints, focusPrevious, fire);
    if (autos.includes(end)) hideStack(end, autos, focusPrevious, fire);
  }
}
const drop = el => { for (const l of [autos, hints]) { const i = l.indexOf(el); if (i >= 0) l.splice(i, 1); } };
// show popover
function showPopover(el, fail, invoker) {
  if (!validity(el, false, fail)) return;
  const st = pState(el);
  const nested = st.busy;
  const fire = !nested;
  st.busy = true;
  try {
    if (!fireToggle(el, 'beforetoggle', true, 'closed', 'open', invoker) || !validity(el, false, fail)) return;
    let restore = false;
    const type = typeOf(el);
    let list = null;
    if (type === 'auto') {
      closeList(hints, false, fire);
      hideUntil(topmostAncestor(el, autos, invoker, true), false, fire);
      list = autos;
    } else if (type === 'hint') {
      const hint = topmostAncestor(el, hints, invoker, true), auto = topmostAncestor(el, autos, invoker, true);
      if (hint) hideUntil(hint, false, fire);
      else {
        closeList(hints, false, fire);
        if (auto) hideUntil(auto, false, fire);
      }
      list = hints;
    }
    if (list) {
      if (typeOf(el) !== type) {
        if (fail) throw invalidState('The popover attribute changed while showing.');
        return;
      }
      if (!validity(el, false, fail)) return;
      restore = autos.length + hints.length === 0;
      drop(el);
      list.push(el);
    }
    st.mode = type;
    st.previous = null;
    const focused = N.focusedNode();
    st.invoker = invoker;
    st.showing = true;
    N.topLayer(el, true);
    N.popoverFocus(el);
    if (restore && typeOf(el) !== null) st.previous = focused;
    queueToggle(el, 'closed', 'open', invoker, popoverTasks);
  } finally {
    if (!nested) st.busy = false;
  }
}
// hide popover
function hidePopover(el, focusPrevious, fire, fail, source = null) {
  if (!validity(el, true, fail)) {
    if (!isShowing(el)) drop(el);
    else if (typeOf(el) === null || !el.isConnected) finish();
    return;
  }
  const st = pState(el);
  const nested = st.busy;
  st.busy = true;
  if (nested) fire = false;
  try {
    const list = st.mode === 'auto' ? autos : st.mode === 'hint' ? hints : null;
    if (list) {
      hideUntil(el, focusPrevious, fire);
      if (!validity(el, true, fail)) return;
    }
    if (fire) {
      fireToggle(el, 'beforetoggle', false, 'open', 'closed', source);
      if (list && list.includes(el) && list[list.length - 1] !== el) hideUntil(el, focusPrevious, false);
      if (!validity(el, true, fail)) return;
    }
    finish();
  } finally {
    if (!nested) st.busy = false;
  }
  function finish() {
    const st = pState(el);
    drop(el);
    st.invoker = st.mode = null;
    st.showing = false;
    N.topLayer(el, false);
    queueToggle(el, 'open', 'closed', source, popoverTasks);
    const previous = st.previous;
    st.previous = null;
    if (previous && focusPrevious && contains(el, N.focusedNode())) previous.focus({ preventScroll: true });
  }
}

const HtmlEl = HTMLElement.prototype;
const pBrand = el => { if (!(el instanceof HTMLElement)) throw new TypeError('Illegal invocation'); return el; };
accessorsOf(HtmlEl, 'popover', function() { return typeOf(pBrand(this)); }, function(v) {
  pBrand(this);
  if (v === null || v === undefined) this.removeAttribute('popover'); else this.setAttribute('popover', String(v));
});
const sourceOf = (o, name) => {
  if (o === null || o === undefined || o.source === undefined) return null;
  if (!(o.source instanceof HTMLElement)) throw new TypeError(`Failed to execute '${name}' on 'HTMLElement': Failed to read the 'source' property: The provided value is not of type 'HTMLElement'.`);
  return o.source;
};
def(HtmlEl, 'showPopover', function showPopover_() { showPopover(pBrand(this), true, sourceOf(arguments[0], 'showPopover')); });
def(HtmlEl, 'hidePopover', function hidePopover_() { hidePopover(pBrand(this), true, true, true); });
def(HtmlEl, 'togglePopover', function togglePopover() {
  pBrand(this);
  const o = arguments[0];
  const dict = o !== null && (typeof o === 'object' || typeof o === 'function');
  const force = dict ? (o.force === undefined ? undefined : !!o.force) : o === undefined || o === null ? undefined : !!o;
  const source = dict ? sourceOf(o, 'togglePopover') : null;
  if (isShowing(this) && force !== true) hidePopover(this, true, true, true);
  else if (!isShowing(this) && force !== false) showPopover(this, true, source);
  else validity(this, isShowing(this), true);
  return isShowing(this);
});
for (const [k, n] of [['showPopover', 'showPopover'], ['hidePopover', 'hidePopover']]) Object.defineProperty(HtmlEl[k], 'name', { value: n, configurable: true });

// popovertargetaction
for (const C of [HTMLButtonElement, HTMLInputElement]) {
  accessorsOf(C.prototype, 'popoverTargetAction', function() {
    const v = (this.getAttribute('popovertargetaction') || '').toLowerCase();
    return v === 'show' || v === 'hide' ? v : 'toggle';
  }, function(v) { this.setAttribute('popovertargetaction', String(v)); });
}
// get the popover target element
const popoverTarget = b => {
  if (!isH(b, 'button') && !(isH(b, 'input') && /^(button|submit|reset|image)$/.test(b.type))) return null;
  if (b.matches(':disabled') || (b.form && (b.type === 'submit' || b.type === 'image'))) return null;
  const t = b.popoverTargetElement;
  return t && typeOf(t) !== null ? t : null;
};

// ---- commandfor ----
const kCE = Symbol('commandEvent');
class CommandEvent extends Event {
  constructor(type, init = {}) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'CommandEvent': 1 argument required, but only 0 present.");
    super(type, init);
    init = init || {};
    const source = init.source === undefined ? null : init.source;
    if (source !== null && !(source instanceof Element)) throw new TypeError("Failed to construct 'CommandEvent': The 'source' property is not of type 'Element'.");
    def(this, kCE, { source, command: init.command === undefined ? '' : String(init.command) });
  }
  get source() { return this[kCE].source; }
  get command() { return this[kCE].command; }
}
for (const k of ['source', 'command']) Object.defineProperty(CommandEvent.prototype, k, { enumerable: true });
tag(CommandEvent, 'CommandEvent');
defG('CommandEvent', CommandEvent);
const COMMANDS = ['toggle-popover', 'show-popover', 'hide-popover', 'close', 'request-close', 'show-modal'];
const commandOf = b => {
  const v = b.getAttribute('command') || '';
  if (v.startsWith('--')) return v;
  return COMMANDS.includes(v.toLowerCase()) ? v.toLowerCase() : '';
};
accessorsOf(HTMLButtonElement.prototype, 'command', function() { return commandOf(this); }, function(v) { this.setAttribute('command', String(v)); });

// ボタンの activation behavior のうち、フォームの後の部分
const buttonActivated = (b, from) => {
  const target = isH(b, 'button') ? b.commandForElement : null;
  if (target) {
    const command = commandOf(b);
    const popover = command.endsWith('-popover') && !command.startsWith('--');
    if (command === '' || (popover && !(target instanceof HTMLElement))) return;
    if (!popover && !command.startsWith('--') && !isH(target, 'dialog')) return;
    const ev = N.event(CommandEvent.prototype, 'command', false, true);
    def(ev, kCE, { source: b, command });
    if (!N.fire(target, ev) || !target.isConnected || command.startsWith('--')) return;
    const value = b.hasAttribute('value') ? b.value : undefined;
    if (popover) {
      if (typeOf(target) === null) return;
      if (command !== 'show-popover' && isShowing(target)) hidePopover(target, true, true, false, b);
      else if (command !== 'hide-popover' && validity(target, false, false)) showPopover(target, false, b);
    } else if (command === 'show-modal') {
      if (!target.hasAttribute('open')) openModal.call(target, b);
    } else if (target.hasAttribute('open')) {
      if (command === 'close') closeDialog(target, value === undefined ? null : value, b); else askClose.call(target, value, b);
    }
    return;
  }
  const p = popoverTarget(b);
  // ボタンの中の popover を押したときは、何もしない
  if (!p || (p !== b && contains(b, p) && contains(p, from))) return;
  const action = b.popoverTargetAction, showing = isShowing(p);
  if ((action === 'show' && showing) || (action === 'hide' && !showing)) return;
  if (showing) hidePopover(p, true, true, false, b);
  else if (validity(p, false, false)) showPopover(p, false, b);
};

// topmost clicked popover
const clickedPopover = t => {
  const open = flatFind(t, p => isShowing(p) && pState(p).mode !== 'manual');
  let invoked = null;
  flatFind(t, b => {
    const p = isH(b, 'button') && b.commandForElement && commandOf(b).endsWith('-popover') ? b.commandForElement : popoverTarget(b);
    if (p && isShowing(p) && pState(p).mode !== 'manual') invoked = p;
    return invoked !== null;
  });
  const order = p => p === null ? 0 : hints.includes(p) ? hints.indexOf(p) + autos.length + 1 : autos.indexOf(p) + 1;
  return order(open) > order(invoked) ? open : invoked;
};
// light dismiss open popovers。押した所と離した所が同じなら、その外側を閉じる
const popoverPointer = (target, up) => {
  if (!up) {
    pointerDown = autos.length + hints.length > 0;
    pointerPopover = pointerDown ? clickedPopover(target) : null;
    return;
  }
  const p = pointerPopover, down = pointerDown;
  pointerPopover = null;
  pointerDown = false;
  if (down && autos.length + hints.length && clickedPopover(target) === p) hideUntil(p, false, true);
};
// Escape
const popoverCloseRequest = p => hidePopover(p, true, true, false);
// popover 属性の値が変わった
const popoverAttr = el => { if (isShowing(el) && typeOf(el) !== pState(el).mode) hidePopover(el, true, true, false); };
// 木から外れた（イベントは出さない）
const topRemoved = el => {
  if (isH(el, 'dialog')) dState(el).modal = false;
  const st = pops.get(el);
  if (!st || !st.showing) return;
  if (st.mode !== 'manual') hideUntil(el, false, false);
  drop(el);
  st.showing = false;
  st.invoker = st.mode = st.previous = null;
};
// method=dialog のフォームが送られた
const dialogSubmitted = (d, b) => {
  const value = b === null ? null : isH(b, 'input') && b.type === 'image' ? '0,0' : b.getAttribute('value');
  closeDialog(d, value, b);
};
// dialog を開く前に、その外側の popover を閉じる
hideForDialog = d => hideUntil(topmostAncestor(d, hints, null, false) || topmostAncestor(d, autos, null, false), false, true);
