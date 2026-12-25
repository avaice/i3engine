// 動画・音声: HTMLMediaElement / MediaSource / SourceBuffer（中身は N.me* / N.ms*）
{
  const KEY = Symbol('media');
  const kId = Symbol('id'), kEl = Symbol('element'), kMs = Symbol('source'), kErr = Symbol('error'), kObj = Symbol('srcObject');
  const kRate = Symbol('defaultRate'), kGone = Symbol('removed'), kSb = Symbol('buffer');
  const kFile = Symbol('file');
  const attached = (el) => el[kMs] || el[kFile];
  const live = new Map(); // 番号 → つながっている MediaSource
  const task = (f) => setTimeout(f, 0);
  const fire = (t, name) => t.dispatchEvent(new Event(name));
  const illegal = (key) => { if (key !== KEY) throw new TypeError('Illegal constructor'); };
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const consts = (C, o) => { for (const k in o) for (const t of [C, C.prototype]) Object.defineProperty(t, k, { value: o[k], enumerable: true }); };

  class TimeRanges {
    #r;
    constructor(key, r) { illegal(key); this.#r = r; }
    get length() { return this.#r.length >> 1; }
    start(i) { return this.#at(i, 0, 'start'); }
    end(i) { return this.#at(i, 1, 'end'); }
    #at(i, o, what) {
      i = i >>> 0;
      const n = this.#r.length >> 1;
      if (i >= n) throw dom(`Failed to execute '${what}' on 'TimeRanges': The index provided (${i}) is greater than or equal to the maximum bound (${n}).`, 'IndexSizeError');
      return this.#r[i * 2 + o];
    }
  }
  tag(TimeRanges, 'TimeRanges');
  const ranges = (r) => new TimeRanges(KEY, r);

  class MediaError {
    #c; #m;
    constructor(key, c, m) { illegal(key); this.#c = c; this.#m = m; }
    get code() { return this.#c; }
    get message() { return this.#m; }
  }
  tag(MediaError, 'MediaError');
  consts(MediaError, { MEDIA_ERR_ABORTED: 1, MEDIA_ERR_NETWORK: 2, MEDIA_ERR_DECODE: 3, MEDIA_ERR_SRC_NOT_SUPPORTED: 4 });

  // ---- SourceBuffer ----
  class SourceBuffer extends EventTarget {
    #ms; #id; #updating = false; #mode = 'segments'; #gen = 0;
    constructor(key, ms, id) { illegal(key); super(); this.#ms = ms; this.#id = id; this[kSb] = id; }
    #src(what, busy) {
      if (this[kGone] || this.#ms[kId] < 0) throw dom(`Failed to execute '${what}' on 'SourceBuffer': This SourceBuffer has been removed from the parent media source.`, 'InvalidStateError');
      if (busy && this.#updating) throw dom(`Failed to execute '${what}' on 'SourceBuffer': This SourceBuffer is still processing an 'appendBuffer' or 'remove' operation.`, 'InvalidStateError');
      return this.#ms[kId];
    }
    // 処理そのものは同期で済んでいる。イベントだけ後から順に出す
    #finish(ok) {
      this.#updating = true;
      const g = ++this.#gen;
      task(() => { if (g === this.#gen) fire(this, 'updatestart'); });
      task(() => {
        if (g !== this.#gen) return;
        this.#updating = false;
        fire(this, ok ? 'update' : 'error');
        fire(this, 'updateend');
      });
    }
    get updating() { return this.#updating; }
    get buffered() { return ranges(N.msBuffered(this.#src('buffered', false), this.#id)); }
    get mode() { return this.#mode; }
    set mode(v) {
      v = String(v);
      if (v !== 'segments' && v !== 'sequence') return;
      N.msSet(this.#src('mode', true), this.#id, 3, v === 'sequence');
      this.#mode = v;
    }
    get timestampOffset() { return this[kGone] || this.#ms[kId] < 0 ? 0 : N.msGet(this.#ms[kId], this.#id, 0); }
    set timestampOffset(v) { N.msSet(this.#src('timestampOffset', true), this.#id, 0, +v); }
    get appendWindowStart() { return this[kGone] || this.#ms[kId] < 0 ? 0 : N.msGet(this.#ms[kId], this.#id, 1); }
    set appendWindowStart(v) { N.msSet(this.#src('appendWindowStart', true), this.#id, 1, +v); }
    get appendWindowEnd() { return this[kGone] || this.#ms[kId] < 0 ? Infinity : N.msGet(this.#ms[kId], this.#id, 2); }
    set appendWindowEnd(v) { N.msSet(this.#src('appendWindowEnd', true), this.#id, 2, +v); }
    appendBuffer(data) {
      const ms = this.#src('appendBuffer', true);
      this.#finish(N.msAppend(ms, this.#id, data));
    }
    remove(start, end) {
      const ms = this.#src('remove', true);
      N.msRemove(ms, this.#id, +start, +end);
      this.#finish(true);
    }
    abort() {
      N.msAbort(this.#src('abort', false), this.#id);
      if (this.#updating) {
        this.#gen++;
        this.#updating = false;
        task(() => { fire(this, 'abort'); fire(this, 'updateend'); });
      }
    }
    changeType(type) {
      this.#src('changeType', true);
      if (!N.mediaSupported(String(type))) throw dom("Failed to execute 'changeType' on 'SourceBuffer': The type provided is not supported.", 'NotSupportedError');
    }
  }
  tag(SourceBuffer, 'SourceBuffer');
  onProps(SourceBuffer.prototype, ['updatestart', 'update', 'updateend', 'error', 'abort']);

  class SourceBufferList extends EventTarget {
    #l = [];
    constructor(key) { illegal(key); super(); }
    get length() { return this.#l.length; }
    [Symbol.iterator]() { return this.#l[Symbol.iterator](); }
    static _set(list, items) {
      for (let i = items.length; i < list.#l.length; i++) delete list[i];
      list.#l = items;
      items.forEach((b, i) => Object.defineProperty(list, i, { value: b, configurable: true, enumerable: true }));
    }
    static _items(list) { return list.#l; }
  }
  tag(SourceBufferList, 'SourceBufferList');
  onProps(SourceBufferList.prototype, ['addsourcebuffer', 'removesourcebuffer']);
  const setList = SourceBufferList._set, itemsOf = SourceBufferList._items;
  delete SourceBufferList._set; delete SourceBufferList._items;

  // ---- MediaSource ----
  class MediaSource extends EventTarget {
    #sbs = new SourceBufferList(KEY); #active = new SourceBufferList(KEY);
    constructor() { super(); this[kId] = -1; this[kEl] = null; }
    #open(what) {
      if (this[kId] < 0) throw dom(`Failed to execute '${what}' on 'MediaSource': The MediaSource's readyState is not 'open'.`, 'InvalidStateError');
      return this[kId];
    }
    get readyState() { return this[kId] < 0 ? 'closed' : ['closed', 'open', 'ended'][N.msState(this[kId])]; }
    get duration() { return this[kId] < 0 ? NaN : N.msDuration(this[kId]); }
    set duration(v) {
      v = +v;
      if (v < 0 || v !== v) throw new TypeError("Failed to set the 'duration' property on 'MediaSource': The value provided is invalid.");
      N.msSetDuration(this.#open('duration'), v);
    }
    get sourceBuffers() { return this.#sbs; }
    get activeSourceBuffers() { return this.#active; }
    addSourceBuffer(type) {
      type = String(type);
      if (type === '') throw new TypeError("Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided is empty.");
      if (!N.mediaSupported(type)) throw dom(`Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided ('${type}') is unsupported.`, 'NotSupportedError');
      const sb = new SourceBuffer(KEY, this, N.msAdd(this.#open('addSourceBuffer'), type));
      setList(this.#sbs, itemsOf(this.#sbs).concat([sb]));
      setList(this.#active, itemsOf(this.#active).concat([sb]));
      return sb;
    }
    removeSourceBuffer(sb) {
      const i = itemsOf(this.#sbs).indexOf(sb);
      if (i < 0) throw dom("Failed to execute 'removeSourceBuffer' on 'MediaSource': The SourceBuffer provided is not contained in this MediaSource.", 'NotFoundError');
      if (sb.updating) sb.abort();
      N.msRemoveBuffer(this[kId], sb[kSb]);
      sb[kGone] = true;
      setList(this.#sbs, itemsOf(this.#sbs).filter((x) => x !== sb));
      setList(this.#active, itemsOf(this.#active).filter((x) => x !== sb));
    }
    endOfStream(error) {
      let e = 0;
      if (error !== undefined) {
        e = { network: 1, decode: 2 }[String(error)];
        if (!e) throw new TypeError(`Failed to execute 'endOfStream' on 'MediaSource': The provided value '${error}' is not a valid enum value of type EndOfStreamError.`);
      }
      const id = this.#open('endOfStream');
      if (itemsOf(this.#sbs).some((b) => b.updating)) throw dom("Failed to execute 'endOfStream' on 'MediaSource': The 'updating' attribute is true on one or more of this MediaSource's SourceBuffers.", 'InvalidStateError');
      N.msEnd(id, e);
    }
    setLiveSeekableRange() { this.#open('setLiveSeekableRange'); }
    clearLiveSeekableRange() { this.#open('clearLiveSeekableRange'); }
    static isTypeSupported(type) { return N.mediaSupported(String(type)); }
    static get canConstructInDedicatedWorker() { return false; }
    // 閉じたとき: SourceBuffer を全部外す
    static _closed(ms) {
      for (const b of itemsOf(ms.#sbs)) b[kGone] = true;
      setList(ms.#sbs, []);
      setList(ms.#active, []);
    }
    static _lists(ms) { return ms.#sbs; }
  }
  tag(MediaSource, 'MediaSource');
  onProps(MediaSource.prototype, ['sourceopen', 'sourceended', 'sourceclose']);
  const closed = MediaSource._closed, listOf = MediaSource._lists;
  delete MediaSource._closed; delete MediaSource._lists;

  function forget(id) {
    const ms = live.get(id);
    if (!ms) return;
    live.delete(id);
    ms[kId] = -1;
    if (ms[kEl]) ms[kEl][kMs] = null;
    ms[kEl] = null;
    closed(ms);
  }

  // Rust から: MediaSource のイベント（状態はここですぐ直し、イベントは後から出す）
  function sourceEvents(id, list) {
    const ms = live.get(id);
    if (!ms) return;
    for (let i = 0; i < list.length; i += 2) {
      const name = list[i];
      if (name === 'sourceclose') forget(id);
      const target = name === 'addsourcebuffer' || name === 'removesourcebuffer' ? listOf(ms) : ms;
      task(() => fire(target, name));
    }
  }

  // ---- HTMLMediaElement ----
  const fail = (el) => {
    el[kErr] = new MediaError(KEY, 4, 'MEDIA_ELEMENT_ERROR: Format error');
    task(() => { if (el[kErr]) fire(el, 'error'); });
  };

  // 読み込みのやり直し（src・srcObject が変わった、load() が呼ばれた）
  function load(el) {
    forget(N.meDetach(el));
    el[kErr] = null;
    el[kFile] = false;
    let src = el[kObj];
    if (!src) {
      if (!el.hasAttribute('src')) return;
      const url = el.src;
      src = blobURLs.get(url);
      if (!src && url.startsWith('file:') && N.meLoadFile(el, url)) {
        el[kFile] = true;
        N.meSet(el, 12, el.loop);
        return;
      }
    }
    if (!(src instanceof MediaSource) || src[kId] >= 0) return fail(el);
    const id = N.meAttach(el);
    forget(id); // 同じ番号の古いものが残っていたら片づける
    src[kId] = id;
    src[kEl] = el;
    el[kMs] = src;
    live.set(id, src);
    N.msState(id); // たまっている sourceopen を受け取る
    N.meSet(el, 12, el.loop);
  }

  const ME = HTMLMediaElement.prototype;
  const get = (name, f) => Object.defineProperty(ME, name, { get: f, enumerable: true, configurable: true });
  const prop = (name, f, s) => Object.defineProperty(ME, name, { get: f, set: s, enumerable: true, configurable: true });
  const meth = (o, name, f) => Object.defineProperty(o, name, { value: f, writable: true, enumerable: true, configurable: true });
  const num = (v, name) => { v = +v; if (!isFinite(v)) throw new TypeError(`Failed to set the '${name}' property on 'HTMLMediaElement': The provided double value is non-finite.`); return v; };

  consts(HTMLMediaElement, { NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3, HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4 });

  meth(ME, 'canPlayType', function canPlayType(type) { return N.mediaCanPlay(String(type)); });
  meth(ME, 'load', function () { load(this); });
  meth(ME, 'play', function play() {
    const denied = () => Promise.reject(dom('play() failed because the user didn\'t interact with the document first.', 'NotAllowedError'));
    if (!N.meMayPlay(this)) return denied();
    if (!attached(this)) {
      if (!this[kErr] && (this[kObj] || this.hasAttribute('src'))) load(this);
      if (!attached(this)) return Promise.reject(dom('The element has no supported sources.', 'NotSupportedError'));
    }
    N.meSet(this, 12, this.loop);
    return N.mePlay(this) ? Promise.resolve() : denied();
  });
  meth(ME, 'pause', function pause() { N.mePause(this); });
  meth(ME, 'addTextTrack', function addTextTrack(kind, label = '', language = '') {
    return { kind: String(kind), label: String(label), language: String(language), id: '', mode: 'hidden', cues: null, activeCues: null, addCue() {}, removeCue() {}, addEventListener() {}, removeEventListener() {} };
  });

  prop('currentTime', function () { return N.meGet(this, 0); }, function (v) { N.meSet(this, 0, num(v, 'currentTime')); });
  get('duration', function () { return attached(this) ? N.meGet(this, 1) : NaN; });
  get('paused', function () { return N.meGet(this, 2); });
  get('ended', function () { return N.meGet(this, 3); });
  get('seeking', function () { return N.meGet(this, 4); });
  get('readyState', function () { return N.meGet(this, 5); });
  get('networkState', function () {
    if (this[kErr]) return 3;
    if (!attached(this)) return 0;
    return N.meGet(this, 5) < 4 ? 2 : 1;
  });
  get('error', function () {
    if (this[kErr]) return this[kErr];
    const c = N.meGet(this, 8);
    return c ? (this[kErr] = new MediaError(KEY, c, c === 3 ? 'PIPELINE_ERROR_DECODE' : '')) : null;
  });
  get('buffered', function () { return ranges(N.meRanges(this, 0)); });
  get('seekable', function () { return ranges(N.meRanges(this, 1)); });
  get('played', function () { return ranges([]); });
  get('currentSrc', function () { return this[kObj] ? '' : this.src; });
  prop('srcObject', function () { return this[kObj] || null; }, function (v) { this[kObj] = v || null; load(this); });
  prop('playbackRate', function () { return N.meGet(this, 9); }, function (v) { N.meSet(this, 9, num(v, 'playbackRate')); });
  prop('defaultPlaybackRate', function () { return this[kRate] === undefined ? 1 : this[kRate]; }, function (v) { this[kRate] = num(v, 'defaultPlaybackRate'); });
  prop('volume', function () { return N.meGet(this, 10); }, function (v) { N.meSet(this, 10, num(v, 'volume')); });
  prop('muted', function () { return N.meGet(this, 11); }, function (v) { N.meSet(this, 11, !!v); });
  prop('preservesPitch', function () { return true; }, function () {});
  prop('disableRemotePlayback', function () { return this.hasAttribute('disableremoteplayback'); }, function (v) { this.toggleAttribute('disableremoteplayback', !!v); });
  get('textTracks', function () {
    return this[KEY] || (this[KEY] = Object.assign(new EventTarget(), { length: 0, getTrackById() { return null; }, [Symbol.iterator]() { return [][Symbol.iterator](); } }));
  });
  get('webkitDecodedFrameCount', function () { return N.meQuality(this)[0]; });
  get('webkitDroppedFrameCount', function () { return N.meQuality(this)[1]; });

  const VE = HTMLVideoElement.prototype;
  Object.defineProperty(VE, 'videoWidth', { get() { return N.meGet(this, 6); }, enumerable: true, configurable: true });
  Object.defineProperty(VE, 'videoHeight', { get() { return N.meGet(this, 7); }, enumerable: true, configurable: true });
  meth(VE, 'getVideoPlaybackQuality', function getVideoPlaybackQuality() {
    const q = N.meQuality(this);
    return { creationTime: performance.now(), totalVideoFrames: q[0], droppedVideoFrames: q[1], corruptedVideoFrames: q[2] };
  });

  N.mediaHooks(sourceEvents, load);

  // どの種類なら再生できるか（MediaCapabilities）
  const describe = (c) => {
    if (!c) return true;
    let t = String(c.contentType);
    if (c.width) t += `; width=${c.width}; height=${c.height}`;
    if (c.framerate) t += `; framerate=${c.framerate}`;
    return N.mediaSupported(t);
  };
  const caps = {
    decodingInfo(cfg) {
      const ok = !!cfg && describe(cfg.video) && describe(cfg.audio);
      return Promise.resolve({ supported: ok, smooth: ok, powerEfficient: ok, configuration: cfg });
    },
    encodingInfo(cfg) { return Promise.resolve({ supported: false, smooth: false, powerEfficient: false, configuration: cfg }); },
  };
  Object.defineProperty(Object.getPrototypeOf(navigator), 'mediaCapabilities', { get() { return caps; }, enumerable: true, configurable: true });

  defG('MediaSource', MediaSource);
  defG('SourceBuffer', SourceBuffer);
  defG('SourceBufferList', SourceBufferList);
  defG('TimeRanges', TimeRanges);
  defG('MediaError', MediaError);
}
