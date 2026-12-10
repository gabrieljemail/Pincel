// Runs the loader's WebGPU presenter against a mock device, so the GPU record path executes in Node: every call the path
// makes is counted, and a JavaScript error would show here. It checks the calls, not the pixels (those need a real GPU).
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const src = readFileSync(new URL("pincel.js", import.meta.url), "utf8");
const end = src.indexOf("/** Presents RGBA pixels with WebGL2");
assert.ok(end > 0, "found the end of the WebGPU presenter");

// Any object: every property is another such object, every call returns one. Draw calls are counted by name.
const counts = {};
const count = (name) => { counts[name] = (counts[name] ?? 0) + 1; };
const anything = (name = "") => new Proxy(function () {}, {
  get(_, key) {
    if (key === Symbol.toPrimitive) return () => 0;
    // A callable that never calls back, so chained `.then(...)` on a mock promise does nothing.
    if (key === "then") return () => anything(name);
    if (key === "mapState") return "unmapped";
    if (key === "size") return 0;
    count(String(key));
    return anything(String(key));
  },
  apply() { return anything(name); },
});
const constants = new Proxy({}, { get: () => 1 });

globalThis.GPUBufferUsage = constants;
globalThis.GPUTextureUsage = constants;
globalThis.GPUShaderStage = constants;
globalThis.GPUMapMode = constants;
globalThis.GPUColorWrite = new Proxy({}, { get: (_, k) => ({ RED: 1, GREEN: 2, BLUE: 4, ALPHA: 8, ALL: 15 })[k] ?? 15 });

const device = anything("device");
// The device itself is not a thenable: awaiting it must resolve to it, not call its `then`.
const notThenable = (o) => new Proxy(o, { get: (t, k) => (k === "then" ? undefined : t[k]) });
const context = anything("context");
const canvas = { width: 400, height: 300, dataset: {}, getContext: (type) => (type === "webgpu" ? context : null) };
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { gpu: { getPreferredCanvasFormat: () => "bgra8unorm", requestAdapter: async () => ({ features: new Set(), requestDevice: async () => notThenable(device) }) } } });
Object.defineProperty(globalThis, "window", { configurable: true, value: globalThis });
Object.defineProperty(globalThis, "document", { configurable: true, value: anything("document") });
globalThis.location = { search: "" };

const code = src.slice(0, end) + "\nreturn { createWebGPUPresenter, uploadStats };";
const { createWebGPUPresenter, uploadStats } = new Function(code)();
const presenter = await createWebGPUPresenter(canvas);
assert.ok(presenter, "the presenter starts on the mock device");
assert.equal(typeof presenter.drawRecords, "function");

// The engine: the same layout as the smoke test, with the GPU path on.
const bytes = readFileSync(new URL("pincel.wasm", import.meta.url));
const { instance } = await WebAssembly.instantiate(bytes, {});
const w = instance.exports;
const put = (s) => {
  const b = new TextEncoder().encode(s);
  const p = w.pincel_web_alloc(b.length);
  new Uint8Array(w.memory.buffer, p, b.length).set(b);
  return [p, b.length];
};
w.pincel_web_init(400, 300, 1);
const [p, n] = put(`<Canvas background="#102030">
  <Stack id="card" width="200" height="120" background="#305070" padding="12" shadow="0 4 10 0 #000000">
    <Text foreground="#ffffff">Hello, Pincel</Text>
  </Stack>
  <Button id="go" width="120" height="40" background="#ff0000"><Text>Go</Text></Button>
  <Stack width="200" height="500" background="#203040"/>
</Canvas>`);
const text = (p, n) => new TextDecoder().decode(new Uint8Array(w.memory.buffer, p, n));
assert.ok(w.pincel_web_load(p, n), "the layout loads: " + text(w.pincel_web_error(), w.pincel_web_error_len()));

const draw = (label, fn) => {
  for (const k of Object.keys(counts)) delete counts[k];
  const result = fn();
  return { label, result, draws: counts.draw ?? 0, pipelines: counts.setPipeline ?? 0, writes: counts.writeBuffer ?? 0 };
};
const out = [];

w.pincel_web_set_tiled(true);
w.pincel_web_set_shadow_pass(true);
w.pincel_web_set_image_pass(true);
w.pincel_web_set_gpu_content(true);
w.pincel_web_frame(0);
assert.ok(w.pincel_web_gpu_active(), "the engine leaves the page to the records");
const records = draw("records, subpixel off", () => presenter.drawRecords(w, 400, 300));
assert.equal(records.result, true);
assert.ok(records.draws >= 2, `the background and the card are drawn (${records.draws} draws)`);
out.push(records);

// Subpixel over an opaque background: each run of glyphs is drawn once per channel, so the draws go up by two per run.
w.pincel_web_set_subpixel(true);
w.pincel_web_frame(0.1);
const subpixel = draw("records, subpixel over opaque", () => presenter.drawRecords(w, 400, 300));
assert.equal(subpixel.result, true);
assert.ok(subpixel.draws > records.draws, `subpixel draws more passes (${subpixel.draws} > ${records.draws})`);
out.push(subpixel);

// A scroll moves the view down the page, and writes no record: the records are in page coordinates.
const recordWrites = () => uploadStats.records?.n ?? 0;
const writesBefore = recordWrites();
w.pincel_web_mouse(200, 150, 0);
w.pincel_web_wheel(0, -40);
// The scroll glides, so the frames run on for a while.
for (let t = 0.3; t < 2; t += 0.1) w.pincel_web_frame(t);
assert.ok(w.pincel_web_gpu_scroll() > 0, "the page scrolled");
const scrolled = draw("records, scrolled", () => presenter.drawRecords(w, 400, 300));
assert.equal(scrolled.result, true);
assert.equal(recordWrites() - writesBefore, 0, "no record is written for a scroll");
out.push(scrolled);

// The tiles path still runs with the GPU path off.
w.pincel_web_set_gpu_content(false);
w.pincel_web_frame(0.2);
assert.equal(!!w.pincel_web_gpu_active(), false, "the engine is back on the tiles");
const tiles = draw("tiles", () => presenter.drawTiles(w, 400, 300));
assert.equal(tiles.result, true, "the tiles draw");
out.push(tiles);

// A dialog is pinned: its card is drawn as records after the flow, and the pinned picture is not uploaded.
const [mp, mn] = put(`<Canvas background="#102030">
  <Stack width="300" height="200" background="#203040"><Text>flow</Text></Stack>
  <Stack id="dialog" position="fixed" dock="top left" width="160" height="90" background="#305070" shadow="0 4 10 0 #000000"><Text>Modal</Text></Stack>
</Canvas>`);
assert.ok(w.pincel_web_load(mp, mn), "the dialog page loads: " + text(w.pincel_web_error(), w.pincel_web_error_len()));
w.pincel_web_set_gpu_content(true);
w.pincel_web_frame(0.5);
assert.ok(w.pincel_web_gpu_active(), "the dialog page is on the records");
const pinnedUploadsBefore = uploadStats.pinned?.n ?? 0;
const dialog = draw("records, dialog", () => presenter.drawRecords(w, 400, 300));
assert.equal(dialog.result, true);
assert.ok(w.pincel_web_gpu_pinned_start() < w.pincel_web_gpu_build(), "the dialog's records come after the flow's");
assert.equal((uploadStats.pinned?.n ?? 0) - pinnedUploadsBefore, 0, "the dialog uploads no pinned picture");
out.push(dialog);

for (const o of out) console.log(`${o.label}: draws ${o.draws}, pipelines ${o.pipelines}, writes ${o.writes}`);
console.log("upload kinds:", Object.keys(uploadStats).join(", "));
console.log("gpu record path: ok");
