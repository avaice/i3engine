// EventSource（Server-Sent Events）。fetch の本文を流れのまま読んで、text/event-stream として解釈する
{
  const kS = Symbol('es');
  const resolveES = (url) => {
    const h = N.urlParse(String(url), N.urlParse(curURL()));
    if (h === undefined) throw dom(`Failed to construct 'EventSource': Cannot resolve '${url}' against the base URL.`, 'SyntaxError');
    return h;
  };
  class EventSource extends EventTarget {
    constructor(url, init = undefined) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'EventSource': 1 argument required, but only 0 present.");
      super();
      const href = resolveES(url);
      const s = this[kS] = { url: href, withCredentials: !!(init && init.withCredentials), state: 0, last: '', retry: 3000, ctl: null, timer: 0, buf: '' };
      setTimeout(() => connect(this), 0);
    }
    get url() { return this[kS].url; }
    get withCredentials() { return this[kS].withCredentials; }
    get readyState() { return this[kS].state; }
    close() { const s = this[kS]; s.state = 2; if (s.ctl) s.ctl.abort(); clearTimeout(s.timer); }
  }
  for (const [k, v] of [['CONNECTING', 0], ['OPEN', 1], ['CLOSED', 2]]) { Object.defineProperty(EventSource, k, { value: v, enumerable: true }); Object.defineProperty(EventSource.prototype, k, { value: v, enumerable: true }); }
  onProps(EventSource.prototype, ['open', 'message', 'error']);
  Object.defineProperty(EventSource.prototype, Symbol.toStringTag, { value: 'EventSource', configurable: true });

  function fail(es, fatal) {
    const s = es[kS];
    if (s.state === 2) return;
    if (fatal) { s.state = 2; es.dispatchEvent(new Event('error')); return; }
    s.state = 0;
    es.dispatchEvent(new Event('error'));
    s.timer = setTimeout(() => connect(es), s.retry);
  }
  async function connect(es) {
    const s = es[kS];
    if (s.state === 2) return;
    s.ctl = new AbortController();
    const headers = { Accept: 'text/event-stream', 'Cache-Control': 'no-cache' };
    if (s.last) headers['Last-Event-ID'] = s.last;
    let res;
    try { res = await fetch(s.url, { headers, credentials: s.withCredentials ? 'include' : 'same-origin', signal: s.ctl.signal }); } catch { return fail(es, false); }
    if (s.state === 2) return;
    const type = (res.headers.get('content-type') || '').split(';')[0].trim().toLowerCase();
    if (res.status !== 200 || type !== 'text/event-stream' || !res.body) return fail(es, true);
    s.state = 1;
    es.dispatchEvent(new Event('open'));
    const reader = res.body.getReader(), dec = new TextDecoder();
    let data = '', ev = '', first = true;
    const line = (l) => {
      if (l === '') {
        if (data !== '') {
          if (data.endsWith('\n')) data = data.slice(0, -1);
          if (s.state !== 2) es.dispatchEvent(new MessageEvent(ev || 'message', { data, origin: new URL(s.url).origin, lastEventId: s.last }));
        }
        data = ''; ev = '';
        return;
      }
      if (l[0] === ':') return;
      const i = l.indexOf(':');
      const f = i < 0 ? l : l.slice(0, i);
      let v = i < 0 ? '' : l.slice(i + 1);
      if (v[0] === ' ') v = v.slice(1);
      if (f === 'data') data += v + '\n';
      else if (f === 'event') ev = v;
      else if (f === 'id') { if (!v.includes('\0')) s.last = v; }
      else if (f === 'retry' && /^\d+$/.test(v)) s.retry = Number(v);
    };
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        let t = dec.decode(value, { stream: true });
        if (first) { t = t.replace(/^﻿/, ''); first = false; }
        s.buf += t;
        let m;
        while ((m = /\r\n|\n|\r/.exec(s.buf))) {
          if (m[0] === '\r' && m.index + 1 === s.buf.length) break;
          const l = s.buf.slice(0, m.index);
          s.buf = s.buf.slice(m.index + m[0].length);
          line(l);
        }
      }
    } catch { /* 切れた */ }
    s.buf = '';
    if (s.state !== 2) fail(es, false);
  }
  defG('EventSource', EventSource);
}
