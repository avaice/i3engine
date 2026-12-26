// <canvas> の 2D のうち、画像や ImageData を扱うメソッドと、クラスの定義。
// 状態・経路・塗りは canvas/context.rs、画素に触る所は canvas.rs（N.cv*）
{
  const P = gl.CanvasRenderingContext2D.prototype;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const need = (args, n, what, iface = 'CanvasRenderingContext2D') => {
    if (args.length < n) throw new TypeError(`Failed to execute '${what}' on '${iface}': ${n} argument${n > 1 ? 's' : ''} required, but only ${args.length} present.`);
  };
  const idx = (msg) => dom(msg, 'IndexSizeError');
  const toLong = (v) => {
    const n = +v;
    if (!Number.isFinite(n)) throw new TypeError('The provided value is not a finite number.');
    const t = Math.trunc(n);
    if (t < -2147483648 || t > 2147483647) throw new TypeError('The provided value is outside the range of a long.');
    return t + 0;
  };
  const toULong = (v) => {
    const n = +v;
    if (!Number.isFinite(n)) throw new TypeError('The provided value is not a finite number.');
    const t = Math.trunc(n);
    if (t < 0 || t > 4294967295) throw new TypeError('The provided value is outside the range of an unsigned long.');
    return t + 0;
  };
  const defs = (target, o) => {
    for (const k of Object.getOwnPropertyNames(o)) {
      const d = Object.getOwnPropertyDescriptor(o, k);
      d.enumerable = true; d.configurable = true;
      Object.defineProperty(target, k, d);
    }
  };

  // ---- メソッドを Rust で足すクラス ----
  class Path2D {
    constructor(path) { N.cvPath(this, path); }
  }
  const illegal = (name) => ({ [name]: class { constructor() { throw new TypeError('Illegal constructor'); } } })[name];
  const CanvasGradient = illegal('CanvasGradient'), CanvasPattern = illegal('CanvasPattern'), TextMetrics = illegal('TextMetrics');
  N.cvClasses(Path2D.prototype, CanvasGradient.prototype, CanvasPattern.prototype, TextMetrics.prototype);
  for (const C of [Path2D, CanvasGradient, CanvasPattern, TextMetrics]) { tag(C, C.name); defG(C.name, C); }

  // ---- ImageData ----
  const IDATA = new WeakMap();
  const SPACES = ['srgb', 'display-p3'];
  class ImageData {
    constructor(a, b, c, d) {
      need(arguments, 2, 'ImageData', 'ImageData');
      let data, w, h, settings;
      if (a !== null && typeof a === 'object' && ArrayBuffer.isView(a) || (a !== null && typeof a === 'object' && Object.prototype.toString.call(a) === '[object Uint8ClampedArray]')) {
        if (!(a instanceof Uint8ClampedArray)) throw new TypeError("Failed to construct 'ImageData': parameter 1 is not of type 'Uint8ClampedArray'.");
        data = a; w = toULong(b);
        if (c !== undefined && c !== null && typeof c !== 'object' && typeof c !== 'function') { h = toULong(c); settings = d; }
        else if (c === undefined) { h = undefined; settings = d; }
        else { h = undefined; settings = c; }
        if (w === 0) throw idx("Failed to construct 'ImageData': The source width is zero or not a number.");
        if (data.length === 0) throw idx("Failed to construct 'ImageData': The input data has zero elements.");
        if (data.length % 4) throw dom("Failed to construct 'ImageData': The input data length is not a multiple of 4.", 'InvalidStateError');
        const px = data.length / 4;
        if (px % w) throw idx("Failed to construct 'ImageData': The input data length is not a multiple of (4 * width).");
        const hh = px / w;
        if (h !== undefined && h !== hh) throw idx("Failed to construct 'ImageData': The input data length is not equal to (4 * width * height).");
        h = hh;
      } else {
        w = toULong(a); h = toULong(b); settings = c;
        if (w === 0) throw idx("Failed to construct 'ImageData': The source width is zero or not a number.");
        if (h === 0) throw idx("Failed to construct 'ImageData': The source height is zero or not a number.");
        if (w * h * 4 > 2147483647) throw idx("Failed to construct 'ImageData': The requested image size exceeds the supported range.");
        data = new Uint8ClampedArray(w * h * 4);
      }
      let space = 'srgb', fmt = 'rgba-unorm8';
      if (settings !== undefined && settings !== null) {
        if (typeof settings !== 'object' && typeof settings !== 'function') throw new TypeError("Failed to construct 'ImageData': The provided value is not of type 'ImageDataSettings'.");
        if (settings.colorSpace !== undefined) { space = String(settings.colorSpace); if (!SPACES.includes(space)) throw new TypeError(`The provided value '${space}' is not a valid enum value of type PredefinedColorSpace.`); }
        if (settings.pixelFormat !== undefined) { fmt = String(settings.pixelFormat); if (fmt !== 'rgba-unorm8' && fmt !== 'rgba-float16') throw new TypeError(`The provided value '${fmt}' is not a valid enum value of type ImageDataPixelFormat.`); }
      }
      if (fmt === 'rgba-float16') throw new TypeError("Failed to construct 'ImageData': rgba-float16 is not supported.");
      IDATA.set(this, { w, h, data, space, fmt });
    }
    get width() { return idata(this).w; }
    get height() { return idata(this).h; }
    get data() { return idata(this).data; }
    get colorSpace() { return idata(this).space; }
    get pixelFormat() { return idata(this).fmt; }
  }
  const idata = (o) => {
    const d = IDATA.get(o);
    if (!d) throw new TypeError('Illegal invocation');
    return d;
  };
  for (const n of ['width', 'height', 'data', 'colorSpace', 'pixelFormat']) {
    const d = Object.getOwnPropertyDescriptor(ImageData.prototype, n); d.enumerable = true; Object.defineProperty(ImageData.prototype, n, d);
  }
  tag(ImageData, 'ImageData');
  defG('ImageData', ImageData);

  // ---- ImageBitmap ----
  const BMP = new WeakMap();
  class ImageBitmap {
    constructor() { throw new TypeError('Illegal constructor'); }
    get width() { return bmp(this).w; }
    get height() { return bmp(this).h; }
    close() { const b = bmp(this); b.w = b.h = 0; b.px = null; }
  }
  const bmp = (o) => { const b = BMP.get(o); if (!b) throw new TypeError('Illegal invocation'); return b; };
  for (const n of ['width', 'height']) { const d = Object.getOwnPropertyDescriptor(ImageBitmap.prototype, n); d.enumerable = true; Object.defineProperty(ImageBitmap.prototype, n, d); }
  tag(ImageBitmap, 'ImageBitmap');
  defG('ImageBitmap', ImageBitmap);
  const newBitmap = (px, w, h) => { const o = Object.create(ImageBitmap.prototype); BMP.set(o, { px, w, h }); return o; };
  // 画素（RGBA）の取り出し
  const pixelsOf = async (image) => {
    if (image instanceof ImageBitmap) {
      const b = bmp(image);
      if (!b.px) throw dom('The ImageBitmap has been closed.', 'InvalidStateError');
      return { px: b.px, w: b.w, h: b.h };
    }
    if (image instanceof ImageData) { const d = idata(image); return { px: new Uint8Array(d.data), w: d.w, h: d.h }; }
    if (image instanceof Blob) {
      const u = new Uint8Array(await image.arrayBuffer());
      const r = N.cvDecode(u);
      if (!r) throw dom('The source image could not be decoded.', 'InvalidStateError');
      return { px: r[2], w: r[0], h: r[1] };
    }
    const s = sourceOf(image, 'createImageBitmap', true, true);
    if (!s) throw dom('The source image is not available.', 'InvalidStateError');
    return s;
  };
  gl.createImageBitmap = function createImageBitmap(image, a, b, c, d, e) {
    return (async () => {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'createImageBitmap' on 'Window': 1 argument required, but only 0 present.");
      let crop = null, opts;
      if (arguments.length >= 5) { crop = [toLong(a), toLong(b), toLong(c), toLong(d)]; opts = e; } else if (arguments.length === 2 || arguments.length === 3 || arguments.length === 4) { if (arguments.length !== 2) throw new TypeError("Failed to execute 'createImageBitmap' on 'Window': Valid arities are: [ 1, 2, 5, 6 ]."); opts = a; }
      if (crop && (crop[2] === 0 || crop[3] === 0)) throw new RangeError('The crop rect width or height is 0.');
      let o = {};
      if (opts !== undefined && opts !== null) {
        if (typeof opts !== 'object' && typeof opts !== 'function') throw new TypeError('The options argument is not an object.');
        const en = (k, list) => { if (opts[k] !== undefined) { const v = String(opts[k]); if (!list.includes(v)) throw new TypeError(`The provided value '${v}' is not a valid enum value of type ${k}.`); o[k] = v; } };
        en('imageOrientation', ['from-image', 'flipY', 'none']); en('premultiplyAlpha', ['none', 'premultiply', 'default']);
        en('colorSpaceConversion', ['none', 'default']); en('resizeQuality', ['pixelated', 'low', 'medium', 'high']);
        if (opts.resizeWidth !== undefined) o.resizeWidth = toULong(opts.resizeWidth);
        if (opts.resizeHeight !== undefined) o.resizeHeight = toULong(opts.resizeHeight);
        if (o.resizeWidth === 0 || o.resizeHeight === 0) throw new RangeError('resizeWidth/resizeHeight must not be 0.');
      }
      const src = await pixelsOf(image);
      let [sx, sy, sw, sh] = crop || [0, 0, src.w, src.h];
      if (sw < 0) { sx += sw; sw = -sw; }
      if (sh < 0) { sy += sh; sh = -sh; }
      let ow = sw, oh = sh;
      if (o.resizeWidth && o.resizeHeight) { ow = o.resizeWidth; oh = o.resizeHeight; }
      else if (o.resizeWidth) { ow = o.resizeWidth; oh = Math.max(1, Math.round(sh * ow / sw)); }
      else if (o.resizeHeight) { oh = o.resizeHeight; ow = Math.max(1, Math.round(sw * oh / sh)); }
      const out = N.cvScale(src.px, src.w, src.h, sx, sy, sw, sh, ow, oh, o.imageOrientation === 'flipY');
      return newBitmap(out, ow, oh);
    })();
  };

  // ---- context ----
  const M = {
    isContextLost() { N.cvCheck(this); return false; },
    getContextAttributes() { N.cvCheck(this); return { alpha: true, desynchronized: false, colorSpace: 'srgb', willReadFrequently: false }; },
    getTransform() { return new DOMMatrix(N.cvMatrix(this)); },
    createPattern(image, rep) {
      need(arguments, 2, 'createPattern'); N.cvCheck(this);
      let r = rep === null ? 'repeat' : String(rep);
      if (r === '') r = 'repeat';
      if (!['repeat', 'repeat-x', 'repeat-y', 'no-repeat'].includes(r)) throw dom(`Failed to execute 'createPattern' on 'CanvasRenderingContext2D': The provided type ('${r}') is not a valid repetition.`, 'SyntaxError');
      const src = sourceOf(image, 'createPattern');
      if (!src) return null;
      return N.cvPattern(src.px, src.w, src.h, r === 'repeat' || r === 'repeat-x', r === 'repeat' || r === 'repeat-y');
    },
    // 画素
    createImageData(a, b, c) {
      need(arguments, 1, 'createImageData'); N.cvCheck(this);
      if (a instanceof ImageData) { const d = idata(a); return new ImageData(d.w, d.h, { colorSpace: d.space }); }
      need(arguments, 2, 'createImageData');
      let w = toLong(a), h = toLong(b);
      if (!w || !h) throw idx("Failed to execute 'createImageData' on 'CanvasRenderingContext2D': The source width or height is zero.");
      return new ImageData(Math.abs(w), Math.abs(h), c);
    },
    getImageData(sx, sy, sw, sh, settings) {
      need(arguments, 4, 'getImageData'); N.cvCheck(this);
      sx = toLong(sx); sy = toLong(sy); sw = toLong(sw); sh = toLong(sh);
      if (!sw || !sh) throw idx("Failed to execute 'getImageData' on 'CanvasRenderingContext2D': The source width or height is zero.");
      if (sw < 0) { sx += sw; sw = -sw; }
      if (sh < 0) { sy += sh; sh = -sh; }
      const img = new ImageData(sw, sh, settings);
      N.cvGet(this, sx, sy, sw, sh, idata(img).data);
      return img;
    },
    putImageData(img, dx, dy, ddx, ddy, dw, dh) {
      need(arguments, 3, 'putImageData'); N.cvCheck(this);
      if (!(img instanceof ImageData)) throw new TypeError("Failed to execute 'putImageData' on 'CanvasRenderingContext2D': parameter 1 is not of type 'ImageData'.");
      dx = toLong(dx); dy = toLong(dy);
      const d = idata(img);
      let x = 0, y = 0, w = d.w, h = d.h;
      if (arguments.length > 3) {
        need(arguments, 7, 'putImageData');
        x = toLong(ddx); y = toLong(ddy); w = toLong(dw); h = toLong(dh);
        if (w < 0) { x += w; w = -w; }
        if (h < 0) { y += h; h = -h; }
        if (x < 0) { w += x; x = 0; }
        if (y < 0) { h += y; y = 0; }
        if (x + w > d.w) w = d.w - x;
        if (y + h > d.h) h = d.h - y;
        if (w <= 0 || h <= 0) return;
      }
      N.cvPut(this, d.data, d.w, d.h, dx, dy, x, y, w, h);
    },
    drawImage(image, a, b, c, d, e, f, g, h) {
      need(arguments, 3, 'drawImage');
      N.cvCheck(this);
      const src = sourceOf(image, 'drawImage', true);
      let sx, sy, sw, sh, dx, dy, dw, dh;
      const n = arguments.length;
      if (n === 3 || n === 5) { dx = +a; dy = +b; if (n === 5) { dw = +c; dh = +d; } }
      else if (n === 9) { [sx, sy, sw, sh, dx, dy, dw, dh] = [+a, +b, +c, +d, +e, +f, +g, +h]; }
      else throw new TypeError("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': Valid arities are: [ 3, 5, 9 ], but 4 arguments provided.".replace('4', String(n)));
      if (!src) return;
      if (n < 9) { sx = 0; sy = 0; sw = src.w; sh = src.h; if (n === 3) { dw = sw; dh = sh; } }
      N.cvImage(this, src.px, src.w, src.h, sx, sy, sw, sh, dx, dy, dw, dh);
    },
  };
  defs(P, M);

  // ソース（canvas など）の画素
  const sourceOf = (image, what, draw, bitmap) => {
    if (!bitmap && image instanceof ImageBitmap) {
      const b = bmp(image);
      if (!b.px) throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The ImageBitmap has been closed.`, 'InvalidStateError');
      return { px: b.px, w: b.w, h: b.h };
    }
    if (image !== null && typeof image === 'object' && image.nodeType === 1 && image.localName === 'canvas') {
      const w = image.width, h = image.height;
      if (!w || !h) {
        if (draw) throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The image argument is a canvas element with a width or height of 0.`, 'InvalidStateError');
        return null;
      }
      const c = image.getContext('2d');
      return { px: c ? N.cvPixels(c) : new Uint8Array(w * h * 4), w, h };
    }
    if (image instanceof ImageData && what === 'createPattern') {
      const d = idata(image);
      return { px: new Uint8Array(d.data.buffer, d.data.byteOffset, d.data.length), w: d.w, h: d.h };
    }
    if (image instanceof HTMLImageElement) {
      const r = imageSource(image);
      if (r === 'broken') throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The HTMLImageElement provided is in the 'broken' state.`, 'InvalidStateError');
      return r;
    }
    if (image !== null && typeof image === 'object' && image.nodeType === 1 && (image.localName === 'img' || image.localName === 'video' || image.localName === 'image')) return null;
    throw new TypeError(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The provided value is not of type '(CSSImageValue or HTMLImageElement or SVGImageElement or HTMLVideoElement or HTMLCanvasElement or ImageBitmap or OffscreenCanvas or VideoFrame)'.`);
  };

  tag(gl.CanvasRenderingContext2D, 'CanvasRenderingContext2D');

  // HTMLCanvasElement
  const HP = gl.HTMLCanvasElement.prototype;
  const b64 = (u8) => N.b64enc(u8);
  defs(HP, {
    toDataURL(type, quality) {
      const w = this.width, h = this.height;
      if (!w || !h) return 'data:,';
      return 'data:image/png;base64,' + b64(N.cvPng(this));
    },
    toBlob(callback, type, quality) {
      need(arguments, 1, 'toBlob', 'HTMLCanvasElement');
      if (typeof callback !== 'function') throw new TypeError("Failed to execute 'toBlob' on 'HTMLCanvasElement': The callback provided as parameter 1 is not a function.");
      const w = this.width, h = this.height;
      const png = w && h ? N.cvPng(this) : null;
      setTimeout(() => callback(png ? new Blob([png], { type: 'image/png' }) : null), 0);
    },
  });
}
