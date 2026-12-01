// Smoke test for pincel.wasm without a browser: node web/test.mjs
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const bytes = readFileSync(new URL("pincel.wasm", import.meta.url));
const { instance } = await WebAssembly.instantiate(bytes, {});
const w = instance.exports;

const put = (s) => {
  const b = new TextEncoder().encode(s);
  const p = w.pincel_web_alloc(b.length);
  new Uint8Array(w.memory.buffer, p, b.length).set(b);
  return [p, b.length];
};
const text = (p, n) => new TextDecoder().decode(new Uint8Array(w.memory.buffer, p, n));
const pixel = (x, y) => {
  const width = w.pincel_web_width();
  const px = new Uint8Array(w.memory.buffer, w.pincel_web_pixels() + (y * width + x) * 4, 4);
  return [...px];
};

w.pincel_web_init(400, 300, 1);
let [p, n] = put(`<Canvas background="#102030">
  <Button id="go" width="120" height="40" background="#ff0000" on:click="emit(played); set(#go, background=#00ff00)"><Text>Go</Text></Button>
  <Stack id="side" width="50" height="50" compact:visible="false" background="#0000ff"/>
</Canvas>`);
assert.ok(w.pincel_web_load(p, n), text(w.pincel_web_error(), w.pincel_web_error_len()));

let flags = w.pincel_web_frame(0);
assert.ok(flags & 1, "the first frame draws");
assert.deepEqual(pixel(399, 299).slice(0, 3), [0x10, 0x20, 0x30], "the canvas background");
assert.deepEqual(pixel(5, 5).slice(0, 3), [255, 0, 0], "the button");
assert.deepEqual(pixel(10, 70).slice(0, 3), [0x10, 0x20, 0x30], "400px is compact, so the 50x50 box below the button is hidden");

// A click: move, press, release.
w.pincel_web_mouse(20, 20, 0);
w.pincel_web_frame(0.1);
w.pincel_web_mouse(20, 20, 1);
w.pincel_web_frame(0.2);
w.pincel_web_mouse(20, 20, 0);
w.pincel_web_frame(0.3);
w.pincel_web_frame(0.4);
assert.ok(w.pincel_web_event(), "the click's emit(played) reached the host");
assert.equal(text(w.pincel_web_event_name(), w.pincel_web_event_name_len()), "played");
assert.equal(text(w.pincel_web_event_element(), w.pincel_web_event_element_len()), "go");
assert.ok(!w.pincel_web_event());
w.pincel_web_mouse(NaN, NaN, 0); // off the button, so it shows its own color instead of the hover one
w.pincel_web_frame(0.45);
w.pincel_web_frame(0.8); // the button fades between colors over 0.1s
assert.deepEqual(pixel(5, 5).slice(0, 3), [0, 255, 0], "and its set() turned the button green");
assert.equal(w.pincel_web_cursor(), 0, "no custom cursor");

// Wide enough to be expanded: the hidden box comes back.
w.pincel_web_resize(1000, 300, 1);
w.pincel_web_frame(0.5);
assert.deepEqual(pixel(10, 70).slice(0, 3), [0, 0, 255], "responsive: the box is shown at 1000px");

// A broken layout is refused, with its mistakes, and changes nothing.
[p, n] = put('<Canvas><Stack nonsense="1"/></Canvas>');
assert.ok(!w.pincel_web_load(p, n));
assert.match(text(w.pincel_web_error(), w.pincel_web_error_len()), /unknown attribute `nonsense`/);
w.pincel_web_frame(0.6);
assert.deepEqual(pixel(10, 70).slice(0, 3), [0, 0, 255], "the last good picture stays");
// An image the page fetched and decoded: registered by name, then shown by <Image src>.
const px = new Uint8Array(2 * 2 * 4);
for (let i = 0; i < 4; i++) px.set([200, 30, 60, 255], i * 4);
const [nn, nl] = put("pics/logo.png");
const pp = w.pincel_web_alloc(px.length);
new Uint8Array(w.memory.buffer, pp, px.length).set(px);
assert.ok(w.pincel_web_image(nn, nl, 2, 2, pp, px.length));
assert.ok(!w.pincel_web_image(nn, nl, 3, 3, pp, px.length), "the wrong number of bytes is refused");
[p, n] = put(`<Canvas background="#102030"><Image src="pics/logo.png" width="40" height="40"/></Canvas>`);
assert.ok(w.pincel_web_load(p, n), text(w.pincel_web_error(), w.pincel_web_error_len()));
w.pincel_web_frame(0.7);
assert.deepEqual(pixel(20, 20).slice(0, 3), [200, 30, 60], "the registered image is drawn");
[p, n] = put(`<Canvas><Image src="pics/other.png" width="40" height="40"/></Canvas>`);
assert.ok(!w.pincel_web_load(p, n), "an image that was never registered is an error, not a blank");
assert.match(text(w.pincel_web_error(), w.pincel_web_error_len()), /other\.png/);

// Files for <Include>, variables and variants, handed over by the page.
w.pincel_web_clear_files();
const file = (name, content) => { const [a, al] = put(name), [b, bl] = put(content); w.pincel_web_file(a, al, b, bl); };
file("parts/box.xml", `<Stack id="box" width="30" height="30" background="$tint"/>`);
file("theme.xml", `<Stylesheet default="dark"><Variant name="dark"><Var name="tint" value="#111111"/></Variant><Variant name="light"><Var name="tint" value="#eeeeee"/></Variant></Stylesheet>`);
[p, n] = put(`<Canvas background="#000000"><Stylesheet src="theme.xml"/><Include src="parts/box.xml"/></Canvas>`);
assert.ok(w.pincel_web_load(p, n), text(w.pincel_web_error(), w.pincel_web_error_len()));
w.pincel_web_frame(0.8);
assert.deepEqual(pixel(5, 5).slice(0, 3), [0x11, 0x11, 0x11], "included box, themed by the default variant");
const [vn, vl] = put("light");
assert.ok(w.pincel_web_set_variant(vn, vl));
w.pincel_web_frame(0.9);
assert.deepEqual(pixel(5, 5).slice(0, 3), [0xee, 0xee, 0xee], "the variant switched without a new load");
const [kn, kl] = put("tint"), [kv, kvl] = put("#ff0000");
w.pincel_web_var(kn, kl, kv, kvl);
assert.ok(w.pincel_web_apply_vars());
w.pincel_web_frame(1.0);
assert.deepEqual(pixel(5, 5).slice(0, 3), [255, 0, 0], "a variable the host set beats the stylesheet's");
console.log("web smoke test passed");
