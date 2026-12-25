// contenteditable の編集: 文字の入力、削除、改行、カーソルの移動、変換中の文字列、元に戻す
// Input Events Level 2 の inputType ごとに、beforeinput → DOM の変更 → input の順に行う
const targets = new WeakMap(); // beforeinput → getTargetRanges() の範囲
def(InputEvent.prototype, 'getTargetRanges', function getTargetRanges() { return (targets.get(this) || []).slice(); });

const isText = n => n.nodeType === TEXT;
const styleOf = el => getComputedStyle(el);
const inlineDisplay = /^(inline|contents|none|ruby)/;
const isBlock = el => el.nodeType === ELEMENT && !inlineDisplay.test(styleOf(el).display);
const preserves = n => /^(pre|break-spaces)/.test(styleOf(n.nodeType === ELEMENT ? n : n.parentNode).whiteSpace);
const atomNames = /^(img|video|audio|canvas|svg|iframe|object|embed|input|textarea|select|button|hr|math)$/;
const isBr = n => n.nodeType === ELEMENT && n.localName === 'br';
const isAtom = n => n.nodeType === ELEMENT && (atomNames.test(n.localName) || !n.isContentEditable);
const editable = n => { const el = n && (n.nodeType === ELEMENT ? n : n.parentElement); return !!el && el.isContentEditable; };

function hostOf(n) {
  if (!editable(n)) return null;
  let el = n.nodeType === ELEMENT ? n : n.parentElement;
  while (el.parentElement && el.parentElement.isContentEditable) el = el.parentElement;
  return el;
}
function plainOnly(host) {
  return host.contentEditable === 'plaintext-only';
}
// フォーカスのある編集できる要素。選択がその外にあれば、先頭に置く
function current() {
  const host = hostOf(document.activeElement);
  if (!host) return null;
  const s = theSelection;
  if (!s.rangeCount || !host.contains(s.anchorNode) || !host.contains(s.focusNode)) s.collapse(...startOf(host));
  return host;
}
function blockOf(n, host) {
  let el = n.nodeType === ELEMENT ? n : n.parentNode;
  while (el !== host && !isBlock(el)) el = el.parentNode;
  return el;
}
const before = n => [n.parentNode, indexOf(n)];
const after = n => [n.parentNode, indexOf(n) + 1];

// 空白だけで、描かれない Text か（ブロックの間や端の改行・字下げ）
function hidden(t) {
  if (!t.data) return true;
  if (/[^ \t\n\r\f]/.test(t.data) || preserves(t)) return false;
  const edge = n => !n || isBr(n) || isBlock(n);
  return edge(t.previousSibling) || edge(t.nextSibling);
}

// (node, offset) から back の向きに、host の中の葉（描かれる Text・br・置換要素）を順に返す。crossed は、間にブロックの境目があるか
function* leaves(host, node, offset, back) {
  let p = node, ref, crossed = false;
  const side = n => (back ? n.previousSibling : n.nextSibling);
  if (isCharData(node)) { p = node.parentNode; ref = side(node); }
  else ref = node.childNodes[back ? offset - 1 : offset] || null;
  for (;;) {
    while (!ref) {
      if (p === host) return;
      if (isBlock(p)) crossed = true;
      ref = side(p);
      p = p.parentNode;
    }
    if (ref.nodeType === ELEMENT) {
      if (isBr(ref) || isAtom(ref)) {
        if (isBlock(ref)) crossed = true;
        yield { n: ref, crossed };
      } else if (styleOf(ref).display !== 'none') {
        if (isBlock(ref)) crossed = true;
        p = ref;
        ref = back ? p.lastChild : p.firstChild;
        continue;
      }
    } else if (isText(ref) && !hidden(ref)) yield { n: ref, crossed };
    ref = side(ref);
  }
}
const nextLeaf = (host, n, o, back) => { for (const leaf of leaves(host, n, o, back)) return leaf; return null; };
// 行の終わりにあって、それ自身は行を増やさない br か
function trailing(host, br) {
  const next = nextLeaf(host, ...after(br), false);
  return !next || next.crossed;
}
function startOf(el) {
  const leaf = nextLeaf(el, el, 0, false);
  return !leaf ? [el, 0] : isText(leaf.n) ? [leaf.n, edgeIn(leaf.n, false)] : before(leaf.n);
}
// 詰められる空白を除いた、Text の端
function edgeIn(t, end) {
  if (preserves(t)) return end ? t.length : 0;
  const s = t.data;
  if (end) return s.length - (nextSpace(t, false) ? /[ \t\n\r\f]*$/.exec(s)[0].length : 0);
  return nextSpace(t, true) ? /^[ \t\n\r\f]*/.exec(s)[0].length : 0;
}
// t の端が、行の端に当たるか
function nextSpace(t, back) {
  const host = hostOf(t) || t.parentNode;
  const leaf = nextLeaf(host, t, 0, back);
  return !leaf || leaf.crossed || isBr(leaf.n);
}
// 要素の中の位置を、隣の Text の中の位置にする
function settle([n, o]) {
  if (isText(n)) return [n, o];
  const prev = n.childNodes[o - 1], next = n.childNodes[o];
  if (prev && isText(prev) && !hidden(prev)) return [prev, prev.length];
  if (next && isText(next) && !hidden(next)) return [next, 0];
  return [n, o];
}

let graphemes = null;
// Text の o から、1 文字か 1 単語進んだ位置。進めなければ null
function stepIn(t, o, back, word) {
  const s = t.data;
  if (back ? o <= 0 : o >= s.length) return null;
  if (word) {
    const m = back ? /(?:[\p{L}\p{N}\p{M}_]+|[^\p{L}\p{N}\p{M}_\s]+)?\s*$/u.exec(s.slice(0, o)) : /^\s*(?:[\p{L}\p{N}\p{M}_]+|[^\p{L}\p{N}\p{M}_\s]+)?/u.exec(s.slice(o));
    return back ? m.index : o + m[0].length;
  }
  if (!preserves(t)) {
    const m = back ? /[ \t\n\r\f]{2,}$/.exec(s.slice(0, o)) : /^[ \t\n\r\f]{2,}/.exec(s.slice(o));
    if (m) return back ? m.index : o + m[0].length;
  }
  graphemes ||= new Intl.Segmenter(undefined, { granularity: 'grapheme' });
  // 1 文字が長くなりすぎることはないので、近くだけを調べる
  if (back) {
    let from = Math.max(0, o - 64);
    if (from && /[\uDC00-\uDFFF]/.test(s[from])) from--;
    let last = from;
    for (const seg of graphemes.segment(s.slice(from, o))) last = from + seg.index;
    return last;
  }
  for (const seg of graphemes.segment(s.slice(o, o + 64))) return o + seg.segment.length;
  return null;
}

// (n, o) から 1 つ動いた位置
function step(host, n, o, back, word) {
  [n, o] = settle([n, o]);
  if (isText(n)) {
    const to = stepIn(n, o, back, word);
    // 行の端の詰められる空白は、飛ばす
    if (to !== null && (preserves(n) || (back ? o > edgeIn(n, false) : o < edgeIn(n, true)))) return [n, to];
  }
  for (const { n: leaf, crossed } of leaves(host, n, o, back)) {
    if (isText(leaf)) {
      const edge = edgeIn(leaf, back);
      return [leaf, crossed ? edge : stepIn(leaf, back ? leaf.length : 0, back, word) ?? edge];
    }
    if (isBr(leaf)) {
      if (back || crossed) return before(leaf);
      if (trailing(host, leaf)) continue;
      return after(leaf);
    }
    return back === crossed ? after(leaf) : before(leaf);
  }
  return null;
}

// カーソルを動かす。動いたら true
function caretMove(back, word, extend) {
  const host = current();
  if (!host) return false;
  const s = theSelection;
  if (!extend && !s.isCollapsed) {
    back ? s.collapseToStart() : s.collapseToEnd();
    return true;
  }
  const to = step(host, s.focusNode, s.focusOffset, back, word);
  if (to) extend ? s.extend(...to) : s.collapse(...to);
  return !!to;
}
def(Selection.prototype, 'modify', function modify(alter, direction, granularity) {
  const back = /^(backward|left)$/i.test(direction);
  if (!/^(character|word)$/i.test(granularity) || !current()) return;
  caretMove(back, /^word$/i.test(granularity), /^extend$/i.test(alter));
});

// ---- 元に戻す ----
// 1 回の編集で変わった所を、MutationRecord から覚える
const histories = new WeakMap(); // host → { undo, redo }
const historyOf = host => { let h = histories.get(host); if (!h) histories.set(host, h = { undo: [], redo: [] }); return h; };
function points() { const s = theSelection; return [s.anchorNode, s.anchorOffset, s.focusNode, s.focusOffset]; }
function record(host, typing, change) {
  const observer = new MutationObserver(() => {});
  observer.observe(host, { childList: true, characterData: true, characterDataOldValue: true, subtree: true });
  const from = points();
  change();
  const records = observer.takeRecords();
  observer.disconnect();
  if (!records.length) return;
  const latest = new Map();
  const steps = [];
  for (let i = records.length - 1; i >= 0; i--) {
    const r = records[i];
    if (r.type === 'characterData') {
      steps.unshift({ n: r.target, old: r.oldValue, now: latest.has(r.target) ? latest.get(r.target) : r.target.data });
      latest.set(r.target, r.oldValue);
    } else steps.unshift({ p: r.target, added: [...r.addedNodes], removed: [...r.removedNodes], next: r.nextSibling });
  }
  const h = historyOf(host);
  h.redo.length = 0;
  const last = h.undo[h.undo.length - 1];
  const one = steps.length === 1 && steps[0].n ? steps[0] : null;
  if (typing && last && last.typing && one && last.steps.at(-1).n === one.n && last.to[2] === from[2] && last.to[3] === from[3]) {
    last.steps.at(-1).now = one.now;
    last.to = points();
    return;
  }
  h.undo.push({ steps, from, to: points(), typing });
  if (h.undo.length > 200) h.undo.shift();
}
// 変わった所を戻す（redo ならやり直す）。ページがほかの変更をしていて戻せなければ false
function replay(entry, redo) {
  const steps = redo ? entry.steps : [...entry.steps].reverse();
  for (const s of steps) {
    if (s.n) {
      if (s.n.data !== (redo ? s.old : s.now)) return false;
      s.n.data = redo ? s.now : s.old;
      continue;
    }
    const [out, back] = redo ? [s.removed, s.added] : [s.added, s.removed];
    if (out.some(n => n.parentNode !== s.p) || (s.next && s.next.parentNode !== s.p)) return false;
    for (const n of out) s.p.removeChild(n);
    for (const n of back) s.p.insertBefore(n, s.next);
  }
  return true;
}
function travel(host, redo) {
  const h = historyOf(host);
  const entry = (redo ? h.redo : h.undo).pop();
  if (!entry) return;
  if (!replay(entry, redo)) { h.undo.length = h.redo.length = 0; return; }
  (redo ? h.undo : h.redo).push(entry);
  entry.typing = false;
  const [an, ao, fn, fo] = redo ? entry.to : entry.from;
  if (host.contains(an) && host.contains(fn) && ao <= nodeLength(an) && fo <= nodeLength(fn)) theSelection.setBaseAndExtent(an, ao, fn, fo);
}

// ---- DOM の変更 ----
const caret = p => theSelection.collapse(...p);
const visible = el => !!nextLeaf(el, el, 0, false);
// 空の行だけのブロックか
function blank(el) {
  const all = leaves(el, el, 0, false);
  const one = all.next().value;
  return !one || (isBr(one.n) && !all.next().value);
}
// 中身のないブロックに、行の高さを保つ br を入れる
function fill(block) {
  if (visible(block)) return;
  let at = block;
  while (at.firstElementChild && !isAtom(at.firstElementChild)) at = at.firstElementChild;
  at.replaceChildren(document.createElement('br'));
}
// 空になった Text とインライン要素を除いて、そこにカーソルを置く
function tidy(host, [n, o]) {
  while (n !== host && !nodeLength(n) && (isText(n) || !isBlock(n))) {
    const p = before(n);
    n.remove();
    [n, o] = p;
  }
  const block = blockOf(n, host);
  if (!visible(block)) { fill(block); [n, o] = startOf(block); }
  if (isText(n)) o = spaces(n, o);
  caret([n, o]);
}
// 詰められる空白が続いたり行の端に来たりして消えないように、改行しない空白を混ぜる。o の周りだけを直す
function spaces(t, o) {
  if (preserves(t)) return o;
  const s = t.data;
  const sp = i => s[i] === ' ' || s[i] === '\u00a0';
  let a = o, b = o;
  while (a > 0 && sp(a - 1)) a--;
  while (b < s.length && sp(b)) b++;
  if (a === b) {
    // 字の後ろに続けて打ったら、その手前の空白を直す
    b = a = o - 1;
    while (a > 0 && sp(a - 1)) a--;
    if (o < 1 || a === b) return o;
  }
  const head = a === 0 && nextSpace(t, true), tail = b === s.length && nextSpace(t, false);
  let run = '';
  for (let i = a; i < b; i++) run += (i === a && head) || (i === b - 1 && tail) || run.endsWith(' ') ? '\u00a0' : ' ';
  if (run !== s.slice(a, b)) t.replaceData(a, b - a, run);
  return o;
}

// 範囲を消して、始まりと終わりのブロックをつなぐ
function remove(host, [sn, so], [en, eo]) {
  const first = blockOf(sn, host), last = blockOf(en, host);
  const range = new Range();
  range.setStart(sn, so);
  range.setEnd(en, eo);
  if (first === last) {
    range.deleteContents();
    return tidy(host, range.collapsed && sn.isConnected ? [sn, Math.min(so, nodeLength(sn))] : [range.startContainer, range.startOffset]);
  }
  // 終わりの後ろに残る、同じ行の中身
  let node = en;
  const tail = [];
  range.deleteContents();
  if (last.isConnected) {
    if (node === last) node = last.childNodes[range.endContainer === last ? range.endOffset : 0] || null;
    else while (node.parentNode !== last) node = node.parentNode;
    for (; node && !isBlock(node); node = node.nextSibling) {
      tail.push(node);
      if (isBr(node)) break;
    }
  }
  // 前の行の終わりの br は、つなぐと改行になってしまう
  const holder = nextLeaf(first, sn, so, false);
  if (holder && isBr(holder.n) && !holder.crossed && tail.length) holder.n.remove();
  let ref;
  if (sn === first) ref = first.childNodes[so] || null;
  else { let top = sn; while (top.parentNode !== first) top = top.parentNode; ref = top.nextSibling; }
  for (const n of tail) first.insertBefore(n, ref);
  // 行の高さを保つだけだった br は、字のある行につないだら要らない
  if (tail.length === 1 && isBr(tail[0])) {
    const lead = nextLeaf(first, ...before(tail[0]), true);
    if (lead && !lead.crossed && !isBr(lead.n)) tail[0].remove();
  }
  let empty = last;
  while (empty !== host && empty.isConnected && !empty.contains(first) && !visible(empty)) {
    const p = empty.parentNode;
    empty.remove();
    empty = p;
  }
  tidy(host, [sn, so]);
}

function clear(host) {
  const s = theSelection;
  if (!s.isCollapsed) { const r = s.getRangeAt(0); remove(host, [r.startContainer, r.startOffset], [r.endContainer, r.endOffset]); }
}

// カーソルの所に入れて、入れた Text とその始まりを返す
function put(host, text) {
  clear(host);
  let [n, o] = settle([theSelection.focusNode, theSelection.focusOffset]);
  // リンクの終わりに続けて打った字は、リンクに入れない
  const link = (n.nodeType === ELEMENT ? n : n.parentNode).closest('a[href]');
  if (link && link !== host && host.contains(link) && o === nodeLength(n) && !nextLeaf(link, n, o, false)) [n, o] = settle(after(link));
  if (isText(n)) {
    n.insertData(o, text);
    return [n, o];
  }
  const t = document.createTextNode(text);
  const next = n.childNodes[o] || null;
  const hold = next && isBr(next) && trailing(host, next);
  n.insertBefore(t, next);
  if (hold) next.remove();
  return [t, 0];
}
function type(host, text) {
  const [t, o] = put(host, text);
  const end = o + text.length;
  if (/[ \u00a0]/.test(t.data.slice(Math.max(0, o - 1), end + 1))) spaces(t, end);
  caret([t, end]);
}

function lineBreak(host) {
  clear(host);
  const s = theSelection;
  let [n, o] = settle([s.focusNode, s.focusOffset]);
  const last = !(isText(n) && o < edgeIn(n, true)) && (l => !l || l.crossed)(nextLeaf(host, n, o, false));
  if (plainOnly(host) && preserves(n)) {
    const [t, at] = put(host, last && !(isText(n) && n.data.endsWith('\n') && o === n.length) ? '\n\n' : '\n');
    caret([t, at + 1]);
    return;
  }
  const br = document.createElement('br');
  const range = new Range();
  range.setStart(n, o);
  range.insertNode(br);
  if (last) br.after(document.createElement('br'));
  for (const side of [br.previousSibling, br.nextSibling]) if (side && isText(side) && !side.data) side.remove();
  caret(after(br));
}

// li をリストの外（入れ子なら 1 つ外）へ出す
function unlist(host, li) {
  const list = li.parentNode;
  const rest = list.cloneNode(false);
  while (li.nextSibling) rest.appendChild(li.nextSibling);
  let out = li;
  if (list.parentNode.localName === 'li' && list.parentNode !== host) {
    list.parentNode.after(li);
    if (visible(rest)) li.appendChild(rest);
  } else {
    out = document.createElement('div');
    out.append(...li.childNodes);
    fill(out);
    list.after(out);
    if (visible(rest)) out.after(rest);
    li.remove();
  }
  if (!list.querySelector('li')) list.remove();
  caret(startOf(out));
}
function item(block, host) {
  for (let el = block; el !== host; el = el.parentNode) if (el.localName === 'li') return el.parentNode !== host || /^(ul|ol)$/.test(host.localName) ? el : null;
  return null;
}

function paragraph(host) {
  if (plainOnly(host)) return lineBreak(host);
  clear(host);
  const s = theSelection;
  const [n, o] = settle([s.focusNode, s.focusOffset]);
  let block = blockOf(n, host);
  const li = item(block, host);
  if (li && blank(li)) return unlist(host, li);
  if (li && li.contains(block)) block = li;
  const range = new Range();
  range.setStart(n, o);
  if (block !== host && !/^(td|th|caption)$/.test(block.localName)) {
    const next = nextLeaf(block, n, o, false);
    const end = !(isText(n) && o < n.length) && (!next || (isBr(next.n) && trailing(block, next.n)));
    range.setEnd(block, block.childNodes.length);
    const made = /^h[1-6]$/.test(block.localName) && end ? document.createElement('div') : block.cloneNode(false);
    made.removeAttribute('id');
    made.append(range.extractContents());
    block.after(made);
    fill(block);
    fill(made);
    // すぐ後ろがブロックなら、新しい行にも高さを持たせる
    if (nextLeaf(made, made, 0, false).crossed) made.prepend(document.createElement('br'));
    caret(startOf(made));
    return;
  }
  // ブロックに入っていない行: カーソルから後ろを div に移す
  const lead = nextLeaf(host, n, o, true);
  const bare = !(isText(n) && o > 0) && (!lead || lead.crossed || isBr(lead.n));
  let top = n === block ? block.childNodes[o - 1] || null : n;
  while (top && top.parentNode !== block) top = top.parentNode;
  let end = top ? top.nextSibling : block.firstChild;
  while (end && !isBr(end) && !isBlock(end)) end = end.nextSibling;
  if (end) range.setEnd(...before(end)); else range.setEnd(block, block.childNodes.length);
  const made = document.createElement('div');
  made.append(range.extractContents());
  if (end && isBr(end)) end.remove();
  block.insertBefore(made, top && top.parentNode === block ? top.nextSibling : block.firstChild);
  if (top && isText(top) && !top.data) top.remove();
  if (bare) { const first = document.createElement('div'); first.append(document.createElement('br')); made.before(first); }
  fill(made);
  caret(startOf(made));
}

// 改行を含む字を入れる（貼り付け）
function lines(host, text) {
  clear(host);
  text.replace(/\r\n?/g, '\n').split('\n').forEach((line, i) => {
    if (i) paragraph(host);
    if (line) type(host, line);
  });
}

// 消す範囲 [始まり, 終わり]。リストから出すなら { li }。何もなければ null
function deleteRange(host, back, unit) {
  const s = theSelection;
  if (!s.isCollapsed) { const r = s.getRangeAt(0); return [[r.startContainer, r.startOffset], [r.endContainer, r.endOffset]]; }
  const from = settle([s.focusNode, s.focusOffset]);
  const [n, o] = from;
  const sort = to => (back ? [to, from] : [from, to]);
  if (unit === 'line') {
    // 段落の端まで
    let at = isText(n) ? [n, back ? 0 : n.length] : from;
    for (const leaf of leaves(host, n, o, back)) {
      if (leaf.crossed || isBr(leaf.n)) break;
      at = back ? before(leaf.n) : after(leaf.n);
    }
    if (at[0] !== n || at[1] !== o) return sort(at);
  }
  if (isText(n)) {
    const to = stepIn(n, o, back, unit === 'word');
    if (to !== null && (preserves(n) || (back ? o > edgeIn(n, false) : o < edgeIn(n, true)))) return sort([n, to]);
  }
  if (back) {
    const li = item(blockOf(n, host), host);
    const prev = nextLeaf(host, n, o, true);
    if (li && !prev && blank(li)) return { li };
  }
  for (const { n: leaf, crossed } of leaves(host, n, o, back)) {
    if (isText(leaf)) {
      const edge = edgeIn(leaf, back);
      return sort([leaf, crossed ? edge : stepIn(leaf, back ? leaf.length : 0, back, unit === 'word') ?? edge]);
    }
    if (isBr(leaf)) {
      if (!back && !crossed && trailing(host, leaf)) continue;
      if (crossed) return sort(before(leaf));
      return [before(leaf), after(leaf)];
    }
    if (!crossed || isBlock(leaf)) return [before(leaf), after(leaf)];
    return sort(back ? after(leaf) : before(leaf));
  }
  return null;
}

// ---- 編集 ----
function fire(host, name, inputType, data, isComposing, ranges, dataTransfer = null) {
  const e = new InputEvent(name, { dataTransfer, bubbles: true, composed: true, cancelable: name === 'beforeinput' && inputType !== 'insertCompositionText', data, inputType, isComposing });
  if (ranges) targets.set(e, ranges.map(([a, b]) => sr(...a, ...b)));
  N.markTrusted(e);
  return host.dispatchEvent(e);
}
const deletes = {
  deleteContentBackward: [true, 'char'], deleteContentForward: [false, 'char'], deleteWordBackward: [true, 'word'], deleteWordForward: [false, 'word'],
  deleteSoftLineBackward: [true, 'line'], deleteSoftLineForward: [false, 'line'], deleteByCut: [true, 'char'],
};
// 前からある textInput（UI Events の legacy TextEvent）。キャンセルされたら false
function fireText(host, data) {
  const e = document.createEvent('TextEvent');
  e.initTextEvent('textInput', true, true, window, data);
  N.markTrusted(e);
  return host.dispatchEvent(e);
}
// 編集を 1 つする。編集できる所にフォーカスがなければ false。quiet なら beforeinput を出さない（execCommand）。
// 貼り付けの中身 dt は、書式を持てる要素では data の代わりに dataTransfer で伝える
function edit(inputType, data = null, quiet = false, dt = null) {
  const host = current();
  if (!host) return false;
  if (composing) commit(composing.text);
  const [back, unit] = deletes[inputType] || [];
  if (inputType === 'deleteByCut' && theSelection.isCollapsed) return true;
  if (dt && plainOnly(host)) dt = null;
  const told = dt ? null : data;
  const s = theSelection;
  const now = () => { const r = s.getRangeAt(0); return [[r.startContainer, r.startOffset], [r.endContainer, r.endOffset]]; };
  let gone = unit ? deleteRange(host, back, unit) : null;
  if (!quiet) {
    const range = !unit ? now() : Array.isArray(gone) ? gone : now();
    if (!fire(host, 'beforeinput', inputType, told, false, inputType.startsWith('history') ? [] : [range], dt)) return true;
    const text = inputType === 'insertParagraph' || inputType === 'insertLineBreak' ? '\n' : inputType.startsWith('insert') ? data || '' : null;
    if (text !== null && !fireText(host, text)) return true;
    // ページが文書か選択を変えたら、変えた後の所を編集する
    if (current() !== host) return true;
    if (unit) gone = deleteRange(host, back, unit);
  }
  if (inputType === 'historyUndo' || inputType === 'historyRedo') travel(host, inputType === 'historyRedo');
  else if (unit && !gone) return true;
  else {
    record(host, inputType === 'insertText', () => {
      if (gone) gone.li ? unlist(host, gone.li) : remove(host, ...gone);
      else if (inputType === 'insertParagraph') paragraph(host);
      else if (inputType === 'insertLineBreak') lineBreak(host);
      else lines(host, data || '');
    });
  }
  fire(host, 'input', inputType, told, false, null, dt);
  return true;
}

// ---- 変換中の文字列（日本語入力など） ----
let composing = null; // { host, t, at, text }
function fireComposition(host, name, data) {
  const e = new CompositionEvent(name, { bubbles: true, composed: true, cancelable: name === 'compositionstart', data });
  N.markTrusted(e);
  host.dispatchEvent(e);
}
function rewrite(text) {
  const c = composing;
  // ページが文書を書き換えて、変換中の文字列が見つからなければ、カーソルの所から始め直す
  const alive = c.t && c.t.isConnected && c.t.data.slice(c.at, c.at + c.text.length) === c.text;
  if (alive && c.text) c.t.replaceData(c.at, c.text.length, text);
  else if (text) [c.t, c.at] = put(c.host, text);
  c.text = text;
  if (!c.t) return;
  if (text) caret([c.t, c.at + text.length]);
  else { tidy(c.host, [c.t, c.at]); c.t = null; }
}
// 変換中の文字列を text にする
function compose(text) {
  const host = current();
  if (!host) return false;
  if (!composing) {
    if (!text) return true;
    fireComposition(host, 'compositionstart', theSelection.toString());
    composing = { host, t: null, at: 0, text: '' };
  }
  if (composing.text === text) return true;
  if (!text) { commit(''); return true; }
  change(text);
  return true;
}
// 変換中の文字列を書き換える。last なら、これで終わり
function change(text, last) {
  const c = composing;
  const s = theSelection.getRangeAt(0);
  const range = c.t ? [[c.t, c.at], [c.t, c.at + c.text.length]] : [[s.startContainer, s.startOffset], [s.endContainer, s.endOffset]];
  fire(c.host, 'beforeinput', 'insertCompositionText', text, true, [range]);
  fireComposition(c.host, 'compositionupdate', text);
  if (last && !fireText(c.host, text)) text = '';
  if (composing !== c) return;
  rewrite(text);
  fire(c.host, 'input', 'insertCompositionText', text, true);
}
// 変換を text で確定する
function commit(text) {
  const c = composing;
  if (!c) return false;
  change(text, true);
  if (composing !== c) return true;
  text = c.text;
  composing = null;
  if (text && c.t && c.t.isConnected) {
    // 元に戻すときは、確定した字をまとめて消す
    const h = historyOf(c.host);
    const t = c.t, at = c.at, now = t.data;
    if (now.slice(at, at + text.length) === text) h.undo.push({ steps: [{ n: t, old: now.slice(0, at) + now.slice(at + text.length), now }], from: [t, at, t, at], to: [t, at + text.length, t, at + text.length], typing: false });
    h.redo.length = 0;
  }
  fireComposition(c.host, 'compositionend', text);
  return true;
}
const composition = () => (composing && composing.t && composing.t.isConnected ? [composing.t, composing.at, composing.at + composing.text.length] : null);

// ---- execCommand ----
const commands = {
  inserttext: v => edit('insertText', v, true), delete: () => edit('deleteContentBackward', null, true), forwarddelete: () => edit('deleteContentForward', null, true),
  insertparagraph: () => edit('insertParagraph', null, true), insertlinebreak: () => edit('insertLineBreak', null, true),
  undo: () => edit('historyUndo', null, true), redo: () => edit('historyRedo', null, true),
  selectall: () => { const host = current(); if (host) theSelection.selectAllChildren(host); return !!host; },
  inserthtml: v => {
    const host = current();
    if (!host) return false;
    record(host, false, () => {
      clear(host);
      const range = theSelection.getRangeAt(0);
      const f = range.createContextualFragment(v);
      const last = f.lastChild;
      const next = nextLeaf(host, range.startContainer, range.startOffset, false);
      range.insertNode(f);
      if (next && isBr(next.n) && !next.crossed && trailing(host, next.n) && last) next.n.remove();
      if (!last) return;
      let at = last;
      while (at.lastChild && !isAtom(at)) at = at.lastChild;
      caret(isText(at) ? [at, at.length] : after(at));
    });
    fire(host, 'input', 'insertHTML', null, false);
    return true;
  },
};
// 入力欄にフォーカスがあるときの insertText・delete・selectAll
function fieldCommand(el, name, v) {
  if (name === 'selectall') { el.select(); return true; }
  if (el.readOnly || el.disabled || !(name === 'inserttext' || name === 'delete' || name === 'forwarddelete')) return false;
  let { selectionStart: a, selectionEnd: b } = el;
  if (a === null) return false;
  if (name !== 'inserttext' && a === b) name === 'delete' ? a = Math.max(0, a - 1) : b = Math.min(el.value.length, b + 1);
  if (name !== 'inserttext' && a === b) return false;
  el.setRangeText(name === 'inserttext' ? v : '', a, b, 'end');
  fire(el, 'input', { inserttext: 'insertText', delete: 'deleteContentBackward', forwarddelete: 'deleteContentForward' }[name], name === 'inserttext' ? v : null, false);
  return true;
}
const isField = el => !!el && (el.localName === 'textarea' || (el.localName === 'input' && el.selectionStart !== null));
def(D, 'execCommand', function execCommand(name, ui, value = '') {
  name = String(name).toLowerCase();
  if (name === 'copy' || name === 'cut') return copyCommand(name === 'cut');
  if (!Object.hasOwn(commands, name)) return false;
  const el = document.activeElement;
  return isField(el) ? fieldCommand(el, name, String(value)) : commands[name](String(value));
});
def(D, 'queryCommandSupported', function queryCommandSupported(name) { return /^(copy|cut)$/i.test(name) || Object.hasOwn(commands, String(name).toLowerCase()); });
def(D, 'queryCommandEnabled', function queryCommandEnabled(name) {
  if (/^(copy|cut)$/i.test(name)) return navigator.userActivation.isActive;
  return Object.hasOwn(commands, String(name).toLowerCase()) && (isField(document.activeElement) || !!hostOf(document.activeElement));
});

return { edit, copy, paste, compose, commit, composition, caretMove, editHost: n => hostOf(n), editText: () => { if (composing && composing.t) return composing.t.data.slice(0, composing.at); const s = theSelection; const [n, o] = settle([s.focusNode, s.focusOffset]); return isText(n) ? n.data.slice(0, o) : ''; } };
