// Pincel for the browser: loads pincel.wasm, draws a layout into a <canvas>, and forwards the mouse, touch, wheel and
// keyboard to it. No build step and no dependencies.
//
//   <canvas id="ui"></canvas>
//   <script type="module">
//     import { Pincel } from "./pincel.js";
//     const ui = await Pincel.start(document.getElementById("ui"), { layout: "layout.xml" });
//     ui.on("play", () => startGame());          // `emit(play)` in a trigger
//   </script>

const KEYS = {
  Backspace: 1, Delete: 2, Enter: 3, NumpadEnter: 3, Tab: 4, Escape: 5, ArrowLeft: 6, ArrowRight: 7, ArrowUp: 8,
  ArrowDown: 9, Home: 10, End: 11, PageUp: 12, PageDown: 13, Space: 14,
};
for (let i = 0; i < 26; i++) KEYS["Key" + String.fromCharCode(65 + i)] = 32 + i;

const CURSORS = ["default", "pointer", "text", "grab", "grabbing", "not-allowed", "crosshair", "ew-resize", "ns-resize",
  "nwse-resize", "nesw-resize", "move", "wait", "none"];

const FLAG_CHANGED = 1, FLAG_ANIMATING = 2, FLAG_KEYBOARD = 4;

/** Decodes an image file with the browser (SVG needs an <img>, which also gives it its natural size). */
async function decodeBlob(blob) {
  if (blob.type !== "image/svg+xml" && "createImageBitmap" in window) {
    try {
      return await createImageBitmap(blob);
    } catch {
      // Fall through to <img>, which accepts more.
    }
  }
  const url = URL.createObjectURL(blob);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    return img;
  } finally {
    URL.revokeObjectURL(url);
  }
}

export class Pincel {
  /**
   * Starts Pincel in `canvas`. Options:
   *   wasm    where pincel.wasm is (default: next to this file)
   *   layout  the URL of a layout XML file, or its text if it starts with `<`
   *           (default: the canvas's `data-layout` attribute)
   *   fit     "window" resizes the canvas to the window, "parent" to its parent, "none" keeps its size attributes
   *           (default "parent")
   */
  static async start(canvas, options = {}) {
    const wasmUrl = options.wasm ?? new URL("pincel.wasm", import.meta.url);
    const bytes = await (await fetch(wasmUrl)).arrayBuffer();
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const ui = new Pincel(canvas, instance.exports, options.fit ?? "parent");
    const layout = options.layout ?? canvas.dataset.layout;
    if (layout) await ui.load(layout);
    ui.run();
    return ui;
  }

  constructor(canvas, wasm, fit) {
    this.canvas = canvas;
    this.w = wasm;
    this.fit = fit;
    this.ctx = canvas.getContext("2d");
    this.listeners = new Map();
    this.buttons = 0;
    this.modifiers = 0;
    this.flags = 0;
    this.running = false;
    this.image = null;
    this.dpr = 1;
    this.w.pincel_web_init(canvas.width || 300, canvas.height || 150, 1);
    this.resize();
    this.bind();
  }

  // ---- Loading ----

  /** Replaces the UI with a layout: a URL, or the XML itself when it starts with `<`. Throws with every mistake. */
  async load(layoutOrUrl) {
    const isXml = layoutOrUrl.trimStart().startsWith("<");
    const xml = isXml ? layoutOrUrl : await (await fetch(layoutOrUrl)).text();
    // Images are fetched and decoded by the browser, then handed to the engine under the name the layout uses.
    // Relative names are found next to the layout file (or the page, for XML given as text).
    const base = new URL(isXml ? "." : layoutOrUrl, document.baseURI);
    const names = [...new Set([...xml.matchAll(/\bsrc\s*=\s*(?:"([^"]+)"|'([^']+)')/g)].map((m) => m[1] ?? m[2]))].filter((n) => !n.includes("$"));
    const failed = [];
    await Promise.all(names.map((name) => this.addImage(name, new URL(name, base)).catch((e) => failed.push(`${name}: ${e.message}`))));
    const [ptr, len] = this.put(xml);
    const ok = this.w.pincel_web_load(ptr, len);
    this.w.pincel_web_free(ptr, len);
    if (!ok) {
      const why = this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len());
      throw new Error(failed.length ? why + '\nImages that could not be fetched:\n' + failed.join('\n') : why);
    }
    this.image = null;
    this.flags |= FLAG_CHANGED;
  }

  /**
   * Gives the engine an image under `name`, which an `<Image src="name">` in a layout then shows. `source` is a URL, a Blob,
   * or anything the browser can draw (an ImageBitmap, a canvas). The browser decodes it, so PNG, JPEG, WebP, GIF (first
   * frame), AVIF and SVG all work. A URL on another site has to allow cross-origin reads (CORS).
   */
  async addImage(name, source) {
    let bitmap = source;
    if (typeof source === "string" || source instanceof URL) {
      const response = await fetch(source);
      if (!response.ok) throw new Error(`${response.status} ${response.statusText}`);
      source = await response.blob();
    }
    if (source instanceof Blob) bitmap = await decodeBlob(source);
    const width = bitmap.naturalWidth ?? bitmap.width, height = bitmap.naturalHeight ?? bitmap.height;
    const scratch = document.createElement("canvas");
    scratch.width = width;
    scratch.height = height;
    const ctx = scratch.getContext("2d", { willReadFrequently: true });
    ctx.drawImage(bitmap, 0, 0);
    const pixels = ctx.getImageData(0, 0, width, height).data;
    const [n, nl] = this.put(name);
    const p = this.w.pincel_web_alloc(pixels.length);
    new Uint8Array(this.w.memory.buffer, p, pixels.length).set(pixels);
    const ok = this.w.pincel_web_image(n, nl, width, height, p, pixels.length);
    this.w.pincel_web_free(p, pixels.length);
    this.w.pincel_web_free(n, nl);
    if (!ok) throw new Error("the image is empty");
  }

  /** Sets an attribute on the element with this id, as `Set("opacity", "0.5")` does in C++. */
  set(id, name, value) {
    const [a, an] = this.put(id), [b, bn] = this.put(name), [c, cn] = this.put(value);
    const ok = this.w.pincel_web_set(a, an, b, bn, c, cn);
    [[a, an], [b, bn], [c, cn]].forEach(([p, n]) => this.w.pincel_web_free(p, n));
    if (!ok) throw new Error(this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len()));
  }

  /** Calls `callback(element)` when a trigger runs `emit(name)`; `element` is the id of the element that raised it. */
  on(name, callback) {
    if (!this.listeners.has(name)) this.listeners.set(name, []);
    this.listeners.get(name).push(callback);
    return this;
  }

  // ---- The frame loop ----

  run() {
    if (this.running) return;
    this.running = true;
    const tick = (ms) => {
      if (!this.running) return;
      this.frame(ms / 1000);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }

  stop() {
    this.running = false;
    this.observer?.disconnect();
    this.unbind?.();
  }

  frame(seconds) {
    this.flags = this.w.pincel_web_frame(seconds);
    const w = this.w;
    if (this.flags & FLAG_CHANGED || !this.image) this.paint();
    this.canvas.style.cursor = CURSORS[w.pincel_web_cursor()] ?? "default";
    while (w.pincel_web_event()) {
      const name = this.text(w.pincel_web_event_name(), w.pincel_web_event_name_len());
      const element = this.text(w.pincel_web_event_element(), w.pincel_web_event_element_len());
      for (const callback of this.listeners.get(name) ?? []) callback(element);
      for (const callback of this.listeners.get("*") ?? []) callback(element, name);
    }
  }

  paint() {
    const w = this.w;
    const width = w.pincel_web_width(), height = w.pincel_web_height();
    const pixels = new Uint8ClampedArray(w.memory.buffer, w.pincel_web_pixels(), width * height * 4);
    if (!this.image || this.image.width !== width || this.image.height !== height) {
      this.image = new ImageData(width, height);
    }
    this.image.data.set(pixels);
    this.ctx.putImageData(this.image, 0, 0);
  }

  // ---- Size ----

  resize() {
    const target = this.fit === "window" ? document.documentElement : this.fit === "parent" ? this.canvas.parentElement : null;
    const cssW = target ? target.clientWidth : this.canvas.clientWidth || this.canvas.width;
    const cssH = target ? target.clientHeight : this.canvas.clientHeight || this.canvas.height;
    this.dpr = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(cssW * this.dpr)), height = Math.max(1, Math.round(cssH * this.dpr));
    if (target) {
      this.canvas.style.width = cssW + "px";
      this.canvas.style.height = cssH + "px";
    }
    this.canvas.width = width;
    this.canvas.height = height;
    this.w.pincel_web_resize(width, height, this.dpr);
    this.image = null;
  }

  // ---- Input ----

  bind() {
    const c = this.canvas;
    const at = (e) => {
      const r = c.getBoundingClientRect();
      return [((e.clientX - r.left) * c.width) / r.width, ((e.clientY - r.top) * c.height) / r.height];
    };
    const mask = (e) => (e.shiftKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0);
    const buttons = (e) => (e.buttons & 1 ? 1 : 0) | (e.buttons & 2 ? 2 : 0) | (e.buttons & 4 ? 4 : 0);
    const w = this.w;
    const on = (target, type, handler, options) => {
      target.addEventListener(type, handler, options);
      return () => target.removeEventListener(type, handler, options);
    };
    const offs = [
      on(c, "pointermove", (e) => { const [x, y] = at(e); w.pincel_web_mouse(x, y, buttons(e)); }),
      on(c, "pointerdown", (e) => {
        c.setPointerCapture(e.pointerId);
        c.focus?.();
        const [x, y] = at(e);
        w.pincel_web_mouse(x, y, buttons(e) || 1);
      }),
      on(c, "pointerup", (e) => { const [x, y] = at(e); w.pincel_web_mouse(x, y, buttons(e)); }),
      on(c, "pointerleave", (e) => { if (!e.buttons) w.pincel_web_mouse(NaN, NaN, 0); }),
      on(c, "contextmenu", (e) => e.preventDefault()),
      on(c, "wheel", (e) => {
        const unit = e.deltaMode === 1 ? 1 : e.deltaMode === 2 ? 10 : 1 / 100;
        w.pincel_web_wheel(-e.deltaX * unit, -e.deltaY * unit);
        e.preventDefault();
      }, { passive: false }),
      on(window, "keydown", (e) => this.key(e, e.repeat ? 1 : 0, mask(e))),
      on(window, "keyup", (e) => this.key(e, 2, mask(e))),
      on(window, "resize", () => this.resize()),
    ];
    if (!c.hasAttribute("tabindex")) c.tabIndex = 0;
    if (this.fit !== "none" && "ResizeObserver" in window) {
      const target = this.fit === "window" ? document.documentElement : c.parentElement;
      this.observer = new ResizeObserver(() => this.resize());
      this.observer.observe(target);
    }
    this.unbind = () => offs.forEach((off) => off());
  }

  key(e, action, modifiers) {
    const w = this.w;
    w.pincel_web_modifiers(modifiers);
    const wants = this.flags & FLAG_KEYBOARD;
    const code = KEYS[e.code];
    if (code !== undefined) w.pincel_web_key(code, action);
    if (action !== 2 && e.key.length > 0 && [...e.key].length === 1 && !(modifiers & 10)) {
      w.pincel_web_text(e.key.codePointAt(0));
    }
    // While a text field has focus the keys are the canvas's: don't scroll the page or move focus.
    if (wants && (code !== undefined || (e.key.length === 1 && !(modifiers & 10)))) e.preventDefault();
  }

  // ---- Memory ----

  put(string) {
    const bytes = new TextEncoder().encode(string);
    const ptr = this.w.pincel_web_alloc(bytes.length);
    new Uint8Array(this.w.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }

  text(ptr, len) {
    return len === 0 ? "" : new TextDecoder().decode(new Uint8Array(this.w.memory.buffer, ptr, len));
  }
}
