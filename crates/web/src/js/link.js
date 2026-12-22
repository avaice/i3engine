// <link rel=stylesheet> と <style> の取得と load / error イベント（文書の変化は N.setLinkHook で Rust から届く）
// hook(要素, mode): 0 変わった、1 パーサーが入れた（読み終えた文書にあったもの）、2 パーサーがそこへ届いた
// hook(URL, mode): 先読みしたモジュールが 3 届いた、4 失敗した
const lkSt = new WeakMap();
const B_SCRIPT = 1, B_LOAD = 2;
const relOf = (el) => (el.getAttribute('rel') || '').toLowerCase().split(/[ \t\n\f\r]+/).filter(Boolean);
const mediaMatches = (el) => { try { return matchMedia(el.getAttribute('media') || 'all').matches; } catch (e) { return true; } };
const fireOn = (el, type) => { try { el.dispatchEvent(new Event(type)); } catch (e) { /* リスナーの例外は報告済み */ } };
// @import があれば、読み終わるまで後ろのスクリプトを止める
const styleImports = (el) => /@import/i.test(el.textContent);
function lkCancel(st, el) {
  st.gen++; st.key = null;
  if (st.id) { pending.delete(st.id); N.netAbort(st.id); st.id = 0; }
  if (st.blocked) { st.blocked = 0; N.linkState(el, 0); }
  N.linkSheetDrop(el);
}
function lkDecode(u8, ctype, doc) {
  let label = null;
  const m = ctype && /;\s*charset\s*=\s*"?([^";\s]+)/i.exec(ctype);
  if (m) label = m[1];
  if (!label && u8.length > 10) {
    const c = /^@charset "([^"]*)";/.exec(N.latin1(u8.subarray(0, Math.min(u8.length, 1024))));
    if (c) label = c[1];
  }
  if (u8.length >= 3 && u8[0] === 0xef && u8[1] === 0xbb && u8[2] === 0xbf) label = 'utf-8';
  for (const l of [label, doc.characterSet, 'utf-8']) {
    if (!l) continue;
    try { return new TextDecoder(l).decode(u8); } catch (e) { /* 次へ */ }
  }
  return '';
}
function lkSync(el, mode) {
  let st = lkSt.get(el);
  if (!st) lkSt.set(el, st = { key: null, gen: 0, id: 0, parser: mode === 1, blocked: 0, held: false });
  const rel = relOf(el);
  const href = el.getAttribute('href');
  // パーサーが入れた要素は、パーサーがそこへ届いてから（手前のスクリプトが動いたあと）取りに行く。待つあいだも後ろのスクリプトは止める
  if (mode === 1) {
    if (el.isConnected && !el.hasAttribute('disabled') && rel.indexOf('stylesheet') >= 0 && href !== null && href !== '') {
      st.held = true;
      const alt = rel.indexOf('alternate') >= 0;
      st.blocked = (alt ? 0 : B_LOAD) | (!alt && mediaMatches(el) ? B_SCRIPT : 0);
      if (st.blocked) N.linkState(el, st.blocked);
      N.linkWait(el, true);
    }
    return;
  }
  if (st.held) {
    if (mode !== 2) {
      if (!el.isConnected) { st.held = false; N.linkWait(el, false); if (st.blocked) { st.blocked = 0; N.linkState(el, 0); } }
      return;
    }
    st.held = false;
  }
  let url = null;
  if (el.isConnected && !el.hasAttribute('disabled') && rel.indexOf('stylesheet') >= 0 && href !== null && href !== '') {
    try { url = new URL(href, el.baseURI).href; } catch (e) { url = null; }
  }
  if (url === null) { if (st.key !== null || st.blocked) lkCancel(st, el); return; }
  const alt = rel.indexOf('alternate') >= 0;
  const key = url + '\n' + el.getAttribute('crossorigin');
  if (key === st.key && mode !== 2) {
    // media が変わっても取り直さない。ブロックだけ見直す
    if (st.blocked & B_SCRIPT && !mediaMatches(el)) { st.blocked &= ~B_SCRIPT; N.linkState(el, st.blocked); }
    return;
  }
  if (st.id) { pending.delete(st.id); N.netAbort(st.id); st.id = 0; }
  const g = ++st.gen;
  st.key = key;
  const flags = (alt ? 0 : B_LOAD) | (st.parser && !alt && mediaMatches(el) ? B_SCRIPT : 0);
  if (flags !== st.blocked) { st.blocked = flags; N.linkState(el, flags); }
  const finish = (ok, sheetText, opaque) => {
    if (st.gen !== g) return;
    st.id = 0;
    if (ok) {
      N.linkSheet(el, sheetText, url, opaque);
      fireOn(el, 'load');
    } else fireOn(el, 'error');
    if (st.gen === g && st.blocked) { st.blocked = 0; N.linkState(el, 0); }
    st.parser = false;
  };
  if (!/^https?:/i.test(url)) {
    if (/^data:/i.test(url)) {
      const loc = localResponse(url);
      setTimeout(() => finish(!!loc, loc ? lkDecode(loc.u8, loc.type, el.ownerDocument) : ''), 0);
    } else setTimeout(() => finish(false), 0);
    return;
  }
  const cors = el.hasAttribute('crossorigin');
  const integrity = el.getAttribute('integrity') || '';
  // crossorigin がなければ、別のサイトにも Cookie を付ける
  const creds = !cors || el.getAttribute('crossorigin') === 'use-credentials' ? 2 : 1;
  const id = nextId++;
  st.id = id;
  let status = 0, hs = null, opaque = false;
  const chunks = [];
  pending.set(id, (kind, a) => {
    if (kind === 0) { status = a[0]; opaque = (a[3] & 3) === 2; hs = netHeaders(a); } else if (kind === 1) chunks.push(a);
    else {
      pending.delete(id);
      if (st.gen !== g) return;
      // 別のサイトのシートは net.rs が確かめ、中身はここに来ない。integrity は CORS で取ったものだけ確かめられる
      let ok = a === undefined && (opaque ? !N.hasIntegrity(integrity) : status >= 200 && status < 300);
      let ctype = '';
      const u8 = chunks.length > 1 ? concatU8(chunks) : (chunks[0] || new Uint8Array(0));
      if (ok && !opaque) {
        ctype = hs.get('content-type') || '';
        const essence = ctype.split(';')[0].trim().toLowerCase();
        const valid = /^[^\s\/;]+\/[^\s\/;]+$/.test(essence);
        const same = N.sameOrigin(url);
        const quirks = el.ownerDocument.compatMode === 'BackCompat';
        if ((hs.get('x-content-type-options') || '').toLowerCase().indexOf('nosniff') >= 0 && essence !== 'text/css') ok = false;
        else if (valid && essence !== 'text/css' && !(quirks && same)) ok = false;
        if (ok && integrity !== '') ok = N.integrityOk(integrity, u8);
      }
      finish(ok, ok && !opaque ? lkDecode(u8, ctype, el.ownerDocument) : '', opaque);
    }
  });
  N.netFetch(id, 'GET', url, [], undefined, creds, 0, false, cors ? 'cors' : 'no-cors', 'style', el.referrerPolicy, false, el);
}
// rel=preload / modulepreload: 取っておき、実際に使うときに同じものを取り直さない。取り終えたら load か error
const plKey = new WeakMap();
const plModules = new Map();
const PL_DEST = { style: 'style', script: 'script', image: 'image', font: 'font', track: 'track', fetch: 'empty' };
const PL_ACCEPT = { style: 'text/css,*/*;q=0.1', image: 'image/webp,image/png,image/*;q=0.8,*/*;q=0.5' };
function plSync(el) {
  const rel = relOf(el);
  const module = rel.indexOf('modulepreload') >= 0;
  if (!el.isConnected || !module && rel.indexOf('preload') < 0) { plKey.delete(el); return; }
  const as = (el.getAttribute('as') || '').toLowerCase();
  if (module ? as !== '' && as !== 'script' : !Object.hasOwn(PL_DEST, as)) return;
  if (!mediaMatches(el)) return;
  let href = el.getAttribute('href');
  const type = (el.getAttribute('type') || '').split(';')[0].trim().toLowerCase();
  if (as === 'image') {
    if (type && !imageCandidate.supports(type)) return;
    if (el.getAttribute('imagesrcset')) href = imageCandidate(el.getAttribute('imagesrcset'), el.getAttribute('imagesizes'), href);
  }
  if (!href) return;
  let url;
  try { url = new URL(href, el.baseURI).href; } catch (e) { return; }
  const cors = el.getAttribute('crossorigin');
  const key = [module, as, url, cors].join('\n');
  if (plKey.get(el) === key) return;
  plKey.set(el, key);
  if (!/^https?:/i.test(url)) return;
  if (module) {
    const state = N.modulePreload(el, url);
    if (state) setTimeout(() => fireOn(el, state === 1 ? 'load' : 'error'), 0);
    else if (plModules.has(url)) plModules.get(url).push(el);
    else plModules.set(url, [el]);
    return;
  }
  const id = nextId++;
  let status = 0;
  pending.set(id, (kind, a) => {
    if (kind === 0) status = (a[3] & 3) === 2 ? 200 : a[0]; // 別のサイトの失敗は net.rs がエラーにする
    else if (kind === 2) {
      pending.delete(id);
      if (plKey.get(el) === key) fireOn(el, a === undefined && status >= 200 && status < 300 ? 'load' : 'error');
    }
  });
  const creds = cors === null || cors === 'use-credentials' ? 2 : 1;
  N.netFetch(id, 'GET', url, PL_ACCEPT[as] ? ['accept', PL_ACCEPT[as]] : [], undefined, creds, 0, false, cors === null ? 'no-cors' : 'cors', PL_DEST[as], el.referrerPolicy, true, el);
}
// <style>: シートはその場でできるので、load は別のタスクで出す
function stSync(el, mode) {
  let st = lkSt.get(el);
  if (!st) lkSt.set(el, st = { gen: 0, blocked: 0, parser: mode === 1, held: false });
  const ty = el.getAttribute('type');
  const ok = el.isConnected && !(ty !== null && ty !== '' && ty.trim().toLowerCase() !== 'text/css');
  if (mode === 1) {
    if (ok) {
      st.held = true;
      st.blocked = styleImports(el) && mediaMatches(el) ? B_SCRIPT | B_LOAD : B_LOAD;
      N.linkState(el, st.blocked);
      N.linkWait(el, true);
    }
    return;
  }
  if (st.held && mode !== 2) {
    if (!el.isConnected) { st.held = false; N.linkWait(el, false); if (st.blocked) { st.blocked = 0; N.linkState(el, 0); } }
    return;
  }
  st.held = false;
  const g = ++st.gen;
  const flags = ok ? (st.parser && styleImports(el) && mediaMatches(el) ? B_SCRIPT | B_LOAD : B_LOAD) : 0;
  if (flags !== st.blocked) { st.blocked = flags; N.linkState(el, flags); }
  if (!flags) return;
  st.parser = false;
  setTimeout(() => {
    if (st.gen !== g) return;
    fireOn(el, 'load');
    if (st.gen === g && st.blocked) { st.blocked = 0; N.linkState(el, 0); }
  }, 0);
}
N.setLinkHook((el, mode) => {
  if (mode > 2) {
    const list = plModules.get(el);
    if (list) { plModules.delete(el); for (const link of list) fireOn(link, mode === 3 ? 'load' : 'error'); }
  } else if (el.localName === 'link') { lkSync(el, mode); if (mode !== 2) plSync(el); } else stSync(el, mode);
});
