// TextTrack / VTTCue / TextTrackList と、<track> の track（WebVTT を読んで cues にする）
{
  const kT = Symbol('track'), kList = Symbol('tracks');
  class TextTrackCue extends EventTarget {
    constructor(t) { if (t !== tok) illegal(); super(); this[kT] = { track: null, id: '', start: 0, end: 0, pause: false }; }
    get track() { return this[kT].track; }
    get id() { return this[kT].id; } set id(v) { this[kT].id = String(v); }
    get startTime() { return this[kT].start; } set startTime(v) { this[kT].start = +v; }
    get endTime() { return this[kT].end; } set endTime(v) { this[kT].end = +v; }
    get pauseOnExit() { return this[kT].pause; } set pauseOnExit(v) { this[kT].pause = !!v; }
  }
  onProps(TextTrackCue.prototype, ['enter', 'exit']);
  class VTTCue extends TextTrackCue {
    constructor(startTime, endTime, text) {
      if (arguments.length < 3) throw new TypeError(`Failed to construct 'VTTCue': 3 arguments required, but only ${arguments.length} present.`);
      super(tok);
      const s = this[kT];
      s.start = +startTime; s.end = +endTime; s.text = String(text);
      Object.assign(s, { region: null, vertical: '', snapToLines: true, line: 'auto', lineAlign: 'start', position: 'auto', positionAlign: 'auto', size: 100, align: 'center' });
    }
    getCueAsHTML() { const f = document.createDocumentFragment(); f.append(this[kT].text); return f; }
  }
  for (const k of ['text', 'region', 'vertical', 'snapToLines', 'line', 'lineAlign', 'position', 'positionAlign', 'size', 'align']) {
    Object.defineProperty(VTTCue.prototype, k, { get() { return this[kT][k]; }, set(v) { this[kT][k] = k === 'snapToLines' ? !!v : k === 'size' ? +v : k === 'text' ? String(v) : v; }, enumerable: true, configurable: true });
  }
  class TextTrackCueList {
    constructor(t, items) { if (t !== tok) illegal(); this[kList] = items; for (let i = 0; i < items.length; i++) this[i] = items[i]; }
    get length() { return this[kList].length; }
    getCueById(id) { return this[kList].find((c) => c.id === id) || null; }
    [Symbol.iterator]() { return this[kList][Symbol.iterator](); }
  }
  const kinds = ['subtitles', 'captions', 'descriptions', 'chapters', 'metadata'];
  class TextTrack extends EventTarget {
    constructor(t, init) {
      if (t !== tok) illegal();
      super();
      this[kT] = { kind: init.kind, label: init.label || '', language: init.language || '', id: init.id || '', mode: init.mode || 'disabled', cues: [], el: init.el || null, loaded: !init.el };
    }
    get kind() { return this[kT].kind; }
    get label() { return this[kT].label; }
    get language() { return this[kT].language; }
    get id() { return this[kT].id; }
    get inBandMetadataTrackDispatchType() { return ''; }
    get mode() { return this[kT].mode; }
    set mode(v) {
      v = String(v);
      if (v !== 'disabled' && v !== 'hidden' && v !== 'showing') return;
      this[kT].mode = v;
      if (v !== 'disabled') trackLoad(this);
    }
    get cues() { const s = this[kT]; return s.mode === 'disabled' || !s.loaded ? null : new TextTrackCueList(tok, s.cues.slice()); }
    get activeCues() { return this.cues && new TextTrackCueList(tok, []); }
    addCue(cue) { if (!(cue instanceof TextTrackCue)) throw new TypeError("Failed to execute 'addCue' on 'TextTrack': parameter 1 is not of type 'TextTrackCue'."); cue[kT].track = this; this[kT].cues.push(cue); }
    removeCue(cue) { const l = this[kT].cues, i = l.indexOf(cue); if (i < 0) throw dom("Failed to execute 'removeCue' on 'TextTrack': The specified cue is not listed in the TextTrack's list of cues.", 'NotFoundError'); l.splice(i, 1); cue[kT].track = null; }
  }
  onProps(TextTrack.prototype, ['cuechange']);
  class TextTrackList extends EventTarget {
    constructor(t, items) { if (t !== tok) illegal(); super(); this[kList] = items; for (let i = 0; i < items.length; i++) this[i] = items[i]; }
    get length() { return this[kList].length; }
    getTrackById(id) { return this[kList].find((t) => t.id === id) || null; }
    [Symbol.iterator]() { return this[kList][Symbol.iterator](); }
  }
  onProps(TextTrackList.prototype, ['change', 'addtrack', 'removetrack']);
  for (const [c, n] of [[TextTrackCue, 'TextTrackCue'], [VTTCue, 'VTTCue'], [TextTrackCueList, 'TextTrackCueList'], [TextTrack, 'TextTrack'], [TextTrackList, 'TextTrackList']]) {
    Object.defineProperty(c.prototype, Symbol.toStringTag, { value: n, configurable: true });
    defG(n, c);
  }

  // WebVTT（タイミングとテキストだけ。タグやスタイルは読み飛ばす）
  const ts = (s) => {
    const m = /^(?:(\d+):)?(\d{2}):(\d{2})\.(\d{3})$/.exec(s);
    return m ? (+(m[1] || 0)) * 3600 + (+m[2]) * 60 + (+m[3]) + (+m[4]) / 1000 : null;
  };
  function parseVtt(text, track) {
    text = text.replace(/^﻿/, '').replace(/\r\n?/g, '\n');
    if (!/^WEBVTT(?:[ \t\n]|$)/.test(text)) return null;
    const cues = [];
    for (const block of text.split(/\n{2,}/).slice(1)) {
      const lines = block.split('\n');
      const at = lines.findIndex((l) => l.includes('-->'));
      if (at < 0 || at > 1) continue;
      const m = /^\s*([\d:.]+)\s+-->\s+([\d:.]+)(.*)$/.exec(lines[at]);
      if (!m) continue;
      const a = ts(m[1].includes(':') && m[1].split(':').length === 2 ? '00:' + m[1] : m[1]), b = ts(m[2].includes(':') && m[2].split(':').length === 2 ? '00:' + m[2] : m[2]);
      if (a === null || b === null || b <= a) continue;
      const cue = new VTTCue(a, b, lines.slice(at + 1).join('\n'));
      if (at === 1) cue.id = lines[0];
      cue[kT].track = track;
      cues.push(cue);
    }
    return cues;
  }
  function trackLoad(track) {
    const s = track[kT], el = s.el;
    if (!el || s.started) return;
    const src = el.getAttribute('src');
    if (!src) return;
    s.started = true;
    const cors = el.parentElement ? el.parentElement.getAttribute('crossorigin') : null;
    fetch(el.src, { [kDest]: 'track', mode: cors === null ? 'same-origin' : 'cors', credentials: cors === 'use-credentials' ? 'include' : 'same-origin' }).then((r) => (r.ok ? r.text() : Promise.reject(0))).then((t) => {
      const cues = parseVtt(t, track);
      if (!cues) throw 0;
      s.cues = cues; s.loaded = true; s.ready = 2;
      el.dispatchEvent(new Event('load'));
    }).catch(() => { s.ready = 3; el.dispatchEvent(new Event('error')); });
  }

  const TE = HTMLTrackElement.prototype;
  const trackOf = (el) => {
    const s = el[kT] || (el[kT] = {});
    if (!s.track) {
      const kind = (el.getAttribute('kind') || 'subtitles').toLowerCase();
      s.track = new TextTrack(tok, { kind: kinds.includes(kind) ? kind : 'metadata', label: el.getAttribute('label'), language: el.getAttribute('srclang'), id: el.id, mode: el.hasAttribute('default') ? 'showing' : 'disabled', el });
      if (el.hasAttribute('default')) trackLoad(s.track);
    }
    return s.track;
  };
  Object.defineProperty(TE, 'track', { get() { return trackOf(this); }, enumerable: true, configurable: true });
  Object.defineProperty(TE, 'readyState', { get() { const t = trackOf(this)[kT]; return t.ready || (t.started ? 1 : 0); }, enumerable: true, configurable: true });
  for (const [k, v] of [['NONE', 0], ['LOADING', 1], ['LOADED', 2], ['ERROR', 3]]) Object.defineProperty(HTMLTrackElement, k, { value: v, enumerable: true });

  // video.textTracks は、子の <track> と addTextTrack のもの
  const ME = HTMLMediaElement.prototype;
  Object.defineProperty(ME, 'textTracks', {
    get() {
      const own = this[kT] || (this[kT] = { added: [] });
      const items = [...this.querySelectorAll('track')].map(trackOf).concat(own.added);
      return new TextTrackList(tok, items);
    },
    enumerable: true, configurable: true,
  });
  Object.defineProperty(ME, 'addTextTrack', {
    value: function addTextTrack(kind, label = '', language = '') {
      kind = String(kind);
      if (!kinds.includes(kind)) throw new TypeError(`Failed to execute 'addTextTrack' on 'HTMLMediaElement': The provided value '${kind}' is not a valid enum value of type TextTrackKind.`);
      const own = this[kT] || (this[kT] = { added: [] });
      const t = new TextTrack(tok, { kind, label: String(label), language: String(language), mode: 'hidden' });
      own.added.push(t);
      return t;
    },
    writable: true, enumerable: true, configurable: true,
  });
}
