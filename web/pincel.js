// Upload accounting for the probe overlay: per kind, the count, bytes and CPU time of the writes.
const uploadStats = {};
function upload(kind, bytes, write) {
  const t0 = performance.now();
  const out = write();
  const u = (uploadStats[kind] ??= { n: 0, bytes: 0, ms: 0, worst: 0 });
  const ms = performance.now() - t0;
  u.n++; u.bytes += bytes; u.ms += ms; u.worst = Math.max(u.worst, ms);
  return out;
}
window.pincelUploads = () => uploadStats;
// Pincel for the browser: loads pincel.wasm, draws a layout into a <canvas>, and forwards the mouse, touch, wheel and
// keyboard to it. No build step and no dependencies.
//
//   <canvas id="ui"></canvas>
//   <script type="module">
//     import { Pincel } from "./pincel.js";
//     const ui = await Pincel.start(document.getElementById("ui"), { layout: "layout.xml" });
//     ui.on("play", () => startGame());          // `emit(play)` in a trigger
//     ui.setVar("score", "120");                 // `$score` in the layout follows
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

/** A path with `.` and `..` worked out and `/` between the parts, as the engine names files. */
function normalize(path) {
  const parts = [];
  for (const part of path.split(/[\/\\]/)) {
    if (part === "" || part === ".") continue;
    if (part === ".." && parts.length && parts[parts.length - 1] !== "..") parts.pop();
    else parts.push(part);
  }
  return parts.join("/");
}

const dirOf = (path) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
const joinPath = (dir, path) => normalize(dir ? dir + "/" + path : path);
const isPlain = (src) => src && !src.includes("$") && !/^([a-z][a-z0-9+.-]+:|\/)/i.test(src);

/**
 * Presents RGBA pixels with WebGPU: the texture is written straight from the wasm memory and drawn with one full-screen
 * triangle. Null when WebGPU isn't available, so the caller falls back to WebGL2 or the 2D canvas. A canvas takes only
 * one kind of context, so this is decided before any other is asked for.
 */
// The engine's GPU records: words per record, per image and per glyph quad (see Canvas::gpu_records in canvas.rs).
const GPU_RECORD = 32, GPU_IMAGE = 6, GPU_QUAD = 8;
// The shaders are the files in web/ (box.wgsl, text.wgsl), kept as text so they are checked by naga as they are.
const BOX_WGSL = `// A rounded box, drawn the way Pincel's CPU rasterizer draws it: the rule in raster.rs ('box_coverage'). One draw per
// box, over whatever is already in the target, with premultiplied "over" blending. The border is painted first, then the
// background over it. Clipping is done by the quad, which covers only the part of the box inside its clip.

struct Canvas {
    // The target size in pixels; the page's scroll (the page's y at the top of the target); the text mode (text only).
    size: vec2<f32>,
    scroll: f32,
    mode: f32,
}

struct Box {
    // x, y, w, h in pixels.
    rect: vec4<f32>,
    // top, right, bottom, left, in pixels (the same order as the engine's border).
    border: vec4<f32>,
    // top-left, top-right, bottom-right, bottom-left, in pixels.
    radii: vec4<f32>,
    // Straight (not premultiplied) colours, 0 to 1.
    background: vec4<f32>,
    border_color: vec4<f32>,
    // x, y, w, h: the clip, which is far bigger than the page when there is none. The rect and clip are in page
    // coordinates, so the target shows them moved up by the canvas's scroll.
    clip: vec4<f32>,
}

@group(0) @binding(0) var<uniform> canvas: Canvas;
@group(0) @binding(1) var<uniform> box: Box;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // The part of the box inside its clip, as a quad.
    let x0 = max(box.rect.x, box.clip.x);
    let y0 = max(box.rect.y, box.clip.y);
    let x1 = min(box.rect.x + box.rect.z, box.clip.x + box.clip.z);
    let y1 = min(box.rect.y + box.rect.w, box.clip.y + box.clip.w);
    var corners = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0));
    let c = corners[index];
    let q = vec2<f32>(mix(x0, x1, c.x), mix(y0, y1, c.y));
    let ndc = vec2<f32>(q.x / canvas.size.x * 2.0 - 1.0, 1.0 - (q.y - canvas.scroll) / canvas.size.y * 2.0);
    var out: VertexOut;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    return out;
}

// How much of the pixel centred at 'p' is inside the rounded rect 'rect' (x, y, w, h) with corner radii 'radii' (top-left,
// top-right, bottom-right, bottom-left). The distance to the edge, offset by half a pixel, estimates the covered area.
fn rounded_coverage(p: vec2<f32>, rect: vec4<f32>, radii: vec4<f32>) -> f32 {
    let centre = rect.xy + rect.zw * 0.5;
    let half_size = rect.zw * 0.5;
    let limit = min(rect.z, rect.w) / 2.0;
    let r4 = clamp(radii, vec4<f32>(0.0), vec4<f32>(limit));
    let q = p - centre;
    // The corner the point is nearest decides which radius shapes the edge there.
    var r: f32;
    if (q.x >= 0.0) {
        if (q.y >= 0.0) {
            r = r4.z;
        } else {
            r = r4.y;
        }
    } else {
        if (q.y >= 0.0) {
            r = r4.w;
        } else {
            r = r4.x;
        }
    }
    let d = abs(q) - (half_size - vec2<f32>(r));
    let distance = length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0) - r;
    return clamp(0.5 - distance, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    // The page point under this pixel centre (the position is at x + 0.5, y + 0.5).
    let p = vec2<f32>(frag.x, frag.y + canvas.scroll);
    let w = box.rect.z;
    let h = box.rect.w;
    // The same clamping as the CPU: borders fit the box, and radii fit half its smaller side (whole pixels).
    let top = min(max(box.border.x, 0.0), h);
    let right = min(max(box.border.y, 0.0), w - 0.0);
    let bottom = min(max(box.border.z, 0.0), h - top);
    let left = min(max(box.border.w, 0.0), w);
    let right_fit = min(right, w - left);
    let half_small = floor(min(w, h) / 2.0);
    let radii = clamp(box.radii, vec4<f32>(0.0), vec4<f32>(half_small));

    let outside = rounded_coverage(p, box.rect, radii);
    let widest = max(max(top, right_fit), max(bottom, left));
    let inner_rect = vec4<f32>(box.rect.x + left, box.rect.y + top, w - left - right_fit, h - top - bottom);
    var inside = 0.0;
    if (inner_rect.z > 0.0 && inner_rect.w > 0.0) {
        inside = rounded_coverage(p, inner_rect, max(radii - vec4<f32>(widest), vec4<f32>(0.0)));
    }
    inside = min(inside, outside);

    // Border first, then the background over it, both premultiplied "over" the target.
    let border_a = box.border_color.a * (outside - inside);
    let background_a = box.background.a * inside;
    let out_a = background_a + border_a * (1.0 - background_a);
    let out_rgb = box.background.rgb * background_a + box.border_color.rgb * border_a * (1.0 - background_a);
    return vec4<f32>(out_rgb, out_a);
}
`;
const TEXT_WGSL = `// Glyph quads from the engine's glyph atlas, drawn the way the CPU rasterizer blends them ('blit_glyphs' and
// 'blit_lcd_glyph' in raster.rs). One text run is one draw: an instance per quad, with the quads in a storage buffer
// (the engine's 'GPU_QUAD' words per quad, laid out as 'Glyph'). Premultiplied "over" blending.
//
// The quads and the clip are in page coordinates: the target shows the page from 'Canvas.scroll' down.
// The run's mode comes from 'Canvas.mode', set from the engine's subpixel setting:
//   0  grayscale: the colour's alpha scaled by the coverage.
//   1  subpixel over an opaque target: three coverages, one per channel. The run is drawn three times, each with the
//      pipeline that writes only one channel ('colorWriteMask') and sets the override 'channel' (0 red, 1 green, 2
//      blue). Each pass then blends only its channel, which is what the CPU's per-channel blend does.
//   2  subpixel over a translucent target: the three coverages are averaged, as the CPU does.
// A quad's own flag (bit 0 of 'Glyph.atlas.z') says whether its atlas bytes are per channel, three bytes a pixel, or
// one coverage byte a pixel. Grayscale quads read the same in every mode.
//
// The atlas is an r8unorm texture of the engine's atlas size (bytes wide). Quads are integer-placed, so 'textureLoad'
// reads the exact atlas bytes with no filtering.

struct Canvas {
    // The target size in pixels; the page's scroll (the page's y at the top of the target); the text mode.
    size: vec2<f32>,
    scroll: f32,
    mode: f32,
}

// The channel of a mode 1 pass, set by the pipeline (0 red, 1 green, 2 blue).
override channel: u32 = 0u;

struct Text {
    // The straight (not premultiplied) text colour, 0 to 1.
    color: vec4<f32>,
    // The clip: x, y, w, h, in page coordinates. Far bigger than the page when there is none.
    clip: vec4<f32>,
}

struct Glyph {
    // The quad's top-left pixel in the page, and its size in pixels: x, y, w, h (signed).
    dest: vec4<i32>,
    // The top-left byte of the quad in the atlas: x, y; then the flags (bit 0: per channel) and a pad word.
    atlas: vec4<u32>,
}

@group(0) @binding(0) var<uniform> text: Text;
@group(0) @binding(1) var<storage, read> glyphs: array<Glyph>;
@group(0) @binding(2) var atlas: texture_2d<f32>;
@group(0) @binding(3) var<uniform> canvas: Canvas;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) glyph: u32,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> VertexOut {
    let g = glyphs[instance];
    let dest = vec4<f32>(g.dest);
    // The target shows the page from 'top' down. The part of the quad inside its clip and the target, in page coordinates.
    let top = canvas.scroll;
    let x0 = max(max(dest.x, text.clip.x), 0.0);
    let y0 = max(max(dest.y, text.clip.y), top);
    let x1 = min(min(dest.x + dest.z, text.clip.x + text.clip.z), canvas.size.x);
    let y1 = min(min(dest.y + dest.w, text.clip.y + text.clip.w), top + canvas.size.y);
    var corners = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0));
    let c = corners[index];
    let p = vec2<f32>(mix(x0, x1, c.x), mix(y0, y1, c.y));
    let ndc = vec2<f32>(p.x / canvas.size.x * 2.0 - 1.0, 1.0 - (p.y - top) / canvas.size.y * 2.0);
    var out: VertexOut;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.glyph = instance;
    return out;
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>, @location(0) @interpolate(flat) glyph: u32) -> @location(0) vec4<f32> {
    let g = glyphs[glyph];
    // The page pixel under this target pixel, and where it is in the quad.
    let p = vec2<i32>(floor(frag.xy)) + vec2<i32>(0, i32(canvas.scroll));
    let local = p - g.dest.xy;
    let ax = i32(g.atlas.x);
    let row = i32(g.atlas.y) + local.y;
    let subpixel = (g.atlas.z & 1u) != 0u;

    var cov = vec3<f32>(0.0);
    if (subpixel) {
        let base = ax + 3 * local.x;
        cov = vec3<f32>(
            textureLoad(atlas, vec2<i32>(base, row), 0).r,
            textureLoad(atlas, vec2<i32>(base + 1, row), 0).r,
            textureLoad(atlas, vec2<i32>(base + 2, row), 0).r,
        );
    } else {
        cov = vec3<f32>(textureLoad(atlas, vec2<i32>(ax + local.x, row), 0).r);
    }

    let mode = i32(canvas.mode);
    var a = text.color.a * cov.x;
    if (mode == 1) {
        a = text.color.a * cov[channel];
    } else if (mode == 2) {
        a = text.color.a * (cov.x + cov.y + cov.z) / 3.0;
    }
    // Premultiplied colour and alpha for "over". In mode 1 the pass's colour write mask keeps only its channel.
    return vec4<f32>(text.color.rgb * a, a);
}
`;

async function createWebGPUPresenter(canvas) {
  if (!navigator.gpu) return null;
  const adapter = await navigator.gpu.requestAdapter().catch(() => null);
  // Timestamp queries give the GPU's own time for the pass, when the device offers them.
  const timed = adapter?.features.has("timestamp-query");
  const device = adapter && (await adapter.requestDevice({ requiredFeatures: timed ? ["timestamp-query"] : [] }).catch(() => null));
  if (!device) return null;
  const stamps = timed ? device.createQuerySet({ type: "timestamp", count: 2 }) : null;
  const resolve = stamps ? device.createBuffer({ size: 16, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC }) : null;
  const readback = stamps ? device.createBuffer({ size: 16, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ }) : null;
  // The last measurements; the loader averages them.
  const timing = { cpu: 0, gpu: -1, done: 0 };
  const context = canvas.getContext("webgpu");
  if (!context) return null;
  const format = navigator.gpu.getPreferredCanvasFormat();
  // The engine's pixels are straight alpha; the canvas wants premultiplied, so the shader multiplies.
  context.configure({ device, format, alphaMode: "premultiplied" });
  const module = device.createShaderModule({
    code: `
      @group(0) @binding(0) var tex: texture_2d<f32>;
      struct VOut { @builtin(position) pos: vec4f };
      @vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
        let x = f32((i << 1u) & 2u);
        let y = f32(i & 2u);
        var o: VOut;
        o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
        return o;
      }
      @fragment fn fs(v: VOut) -> @location(0) vec4f {
        let c = textureLoad(tex, vec2i(v.pos.xy), 0);
        return vec4f(c.rgb * c.a, c.a);
      }`,
  });
  const pipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: { module, entryPoint: "vs" },
    fragment: { module, entryPoint: "fs", targets: [{ format }] },
    primitive: { topology: "triangle-list" },
  });
  // Tiles: each is a textured rectangle placed by a uniform, drawn as a strip of four corners.
  const tileModule = device.createShaderModule({
    code: `
      struct U { rect: vec4f, top: vec4f };
      @group(0) @binding(0) var tex: texture_2d<f32>;
      @group(0) @binding(1) var<uniform> u: U;
      struct VOut { @builtin(position) pos: vec4f };
      @vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
        let cx = f32(i & 1u);
        let cy = f32((i >> 1u) & 1u);
        var o: VOut;
        o.pos = vec4f(mix(u.rect.x, u.rect.z, cx), mix(u.rect.y, u.rect.w, cy), 0.0, 1.0);
        return o;
      }
      @fragment fn fs(v: VOut) -> @location(0) vec4f {
        let c = textureLoad(tex, vec2i(i32(v.pos.x), i32(v.pos.y - u.top.x)), 0);
        return vec4f(c.rgb * c.a, c.a);
      }`,
  });
  const tilePipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: tileModule, entryPoint: "vs" },
    fragment: { module: tileModule, entryPoint: "fs", targets: [{ format }] },
    primitive: { topology: "triangle-strip" },
  });
  // The pinned picture: premultiplied, transparent where nothing is pinned, so it blends over the tiles with "over".
  // It has its own shader because the tile one multiplies by alpha, which is right only for opaque tiles.
  const fixedModule = device.createShaderModule({
    code: `
      struct U { rect: vec4f, top: vec4f };
      @group(0) @binding(0) var tex: texture_2d<f32>;
      @group(0) @binding(1) var<uniform> u: U;
      struct VOut { @builtin(position) pos: vec4f };
      @vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
        let cx = f32(i & 1u);
        let cy = f32((i >> 1u) & 1u);
        var o: VOut;
        o.pos = vec4f(mix(u.rect.x, u.rect.z, cx), mix(u.rect.y, u.rect.w, cy), 0.0, 1.0);
        return o;
      }
      @fragment fn fs(v: VOut) -> @location(0) vec4f {
        return textureLoad(tex, vec2i(i32(v.pos.x), i32(v.pos.y)), 0);
      }`,
  });
  const over = { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" };
  const fixedPipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: fixedModule, entryPoint: "vs" },
    fragment: { module: fixedModule, entryPoint: "fs", targets: [{ format, blend: { color: over, alpha: over } }] },
    primitive: { topology: "triangle-strip" },
  });
  // The shadow pass: one quad per shadow, its colour from the Gaussian of the distance to the shape's rounded edge.
  // It is the same function as the engine's raster (erfc of the distance over sigma * sqrt 2), one pixel at a time.
  const shadowModule = device.createShaderModule({
    code: `
      struct S { area: vec4f, shape: vec4f, radii: vec4f, blur: vec4f, color: vec4f, clip: vec4f, canvas: vec4f };
      @group(0) @binding(0) var<uniform> s: S;
      struct VOut { @builtin(position) pos: vec4f };
      @vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
        let cx = f32(i & 1u);
        let cy = f32((i >> 1u) & 1u);
        let x = s.area.x + cx * s.area.z;
        let y = s.area.y + cy * s.area.w;
        var o: VOut;
        o.pos = vec4f(x / s.canvas.x * 2.0 - 1.0, 1.0 - y / s.canvas.y * 2.0, 0.0, 1.0);
        return o;
      }
      // erfc for x >= 0 (Abramowitz and Stegun 7.1.26); erfc of a negative x is 2 minus erfc of its magnitude.
      fn erfc_pos(x: f32) -> f32 {
        let t = 1.0 / (1.0 + 0.3275911 * x);
        let poly = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
        return poly * exp(-x * x);
      }
      fn erfc_any(x: f32) -> f32 {
        let e = erfc_pos(abs(x));
        return select(e, 2.0 - e, x < 0.0);
      }
      @fragment fn fs(v: VOut) -> @location(0) vec4f {
        let p = v.pos.xy;
        if (p.x < s.clip.x || p.y < s.clip.y || p.x >= s.clip.x + s.clip.z || p.y >= s.clip.y + s.clip.w) { discard; }
        let hsz = s.shape.zw * 0.5;
        let d = p - (s.shape.xy + hsz);
        var r = s.radii.x;
        if (d.x >= 0.0 && d.y < 0.0) { r = s.radii.y; }
        if (d.x >= 0.0 && d.y >= 0.0) { r = s.radii.z; }
        if (d.x < 0.0 && d.y >= 0.0) { r = s.radii.w; }
        let q = abs(d) - (hsz - vec2f(r));
        let dist = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
        let sigma = s.blur.x * 0.5;
        var coverage = select(0.0, 1.0, dist <= 0.0);
        if (sigma > 0.0) { coverage = 0.5 * erfc_any(dist / (sigma * 1.41421356)); }
        let a = s.color.a * min(coverage, 1.0);
        return vec4f(s.color.rgb * a, a);
      }`,
  });
  const shadowPipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: shadowModule, entryPoint: "vs" },
    fragment: { module: shadowModule, entryPoint: "fs", targets: [{ format, blend: { color: over, alpha: over } }] },
    primitive: { topology: "triangle-strip" },
  });
  // One uniform buffer per shadow: the writes are queued before the pass runs, so a shared one would draw the last.
  const shadowSlots = [];
  const shadowSlot = (i) => {
    while (shadowSlots.length <= i) {
      const buffer = device.createBuffer({ size: 112, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
      const bind = device.createBindGroup({ layout: shadowPipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer } }] });
      shadowSlots.push({ buffer, bind });
    }
    return shadowSlots[i];
  };

  // The image pass: the pinned images the engine leaves to the host (see Canvas::image_pass_list). One texture per image,
  // kept by its id under a byte budget. When an upload goes over the budget, the least recently used textures that this
  // frame does not draw are freed first; textures in use are never freed.
  const IMAGE_BUDGET = 64 * 1024 * 1024;
  const imageModule = device.createShaderModule({
    code: `
      struct I { rect: vec4f, radii: vec4f, opts: vec4f, clip: vec4f, canvas: vec4f };
      @group(0) @binding(0) var<uniform> im: I;
      @group(0) @binding(1) var tex: texture_2d<f32>;
      @group(0) @binding(2) var lin: sampler;
      @group(0) @binding(3) var near: sampler;
      struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f };
      @vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
        let cx = f32(i & 1u);
        let cy = f32((i >> 1u) & 1u);
        let x = im.rect.x + cx * im.rect.z;
        let y = im.rect.y + cy * im.rect.w;
        var o: VOut;
        o.pos = vec4f(x / im.canvas.x * 2.0 - 1.0, 1.0 - y / im.canvas.y * 2.0, 0.0, 1.0);
        o.uv = vec2f(cx, cy);
        return o;
      }
      @fragment fn fs(v: VOut) -> @location(0) vec4f {
        let p = v.pos.xy;
        if (p.x < im.clip.x || p.y < im.clip.y || p.x >= im.clip.x + im.clip.z || p.y >= im.clip.y + im.clip.w) { discard; }
        // The rounded corners: the same rule as the shadow pass, one pixel of antialiasing at the edge.
        let hsz = im.rect.zw * 0.5;
        let d = p - (im.rect.xy + hsz);
        var r = im.radii.x;
        if (d.x >= 0.0 && d.y < 0.0) { r = im.radii.y; }
        if (d.x >= 0.0 && d.y >= 0.0) { r = im.radii.z; }
        if (d.x < 0.0 && d.y >= 0.0) { r = im.radii.w; }
        let q = abs(d) - (hsz - vec2f(r));
        let dist = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
        let mask = clamp(0.5 - dist, 0.0, 1.0);
        // Both samplers are read and one kept, so the choice needs no uniform control flow.
        let s = select(textureSampleLevel(tex, lin, v.uv, 0.0), textureSampleLevel(tex, near, v.uv, 0.0), im.opts.y > 0.5);
        let a = s.a * im.opts.x * mask;
        return vec4f(s.rgb * a, a);
      }`,
  });
  const imagePipeline = device.createRenderPipeline({
    layout: "auto",
    vertex: { module: imageModule, entryPoint: "vs" },
    fragment: { module: imageModule, entryPoint: "fs", targets: [{ format, blend: { color: over, alpha: over } }] },
    primitive: { topology: "triangle-strip" },
  });
  const linearSampler = device.createSampler({ magFilter: "linear", minFilter: "linear" });
  const nearestSampler = device.createSampler({ magFilter: "nearest", minFilter: "nearest" });
  const images = new Map(); // key (the id) -> { texture, bytes, used: the frame it was last drawn in }
  let imageFrame = 0;
  // One uniform buffer per image drawn: the writes are queued before the pass runs, as for the shadows.
  const imageSlots = [];
  const imageSlot = (i) => {
    while (imageSlots.length <= i) imageSlots.push(device.createBuffer({ size: 80, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }));
    return imageSlots[i];
  };
  // The in-flow images have their own uniforms, so the two lists never write the same buffer in one pass.
  const contentSlots = [];
  const contentSlot = (i) => {
    while (contentSlots.length <= i) contentSlots.push(device.createBuffer({ size: 80, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }));
    return contentSlots[i];
  };
  const uploadImage = (key, w, h, pixels) => {
    const texture = device.createTexture({ size: [w, h], format: "rgba8unorm", usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    upload('image-upload', w * h * 4, () => device.queue.writeTexture({ texture }, pixels, { bytesPerRow: w * 4, rowsPerImage: h }, [w, h]));
    const entry = { texture, bytes: w * h * 4, used: 0 };
    images.set(key, entry);
    return entry;
  };
  /**
   * Draws one list of images the engine leaves to the host (see `pincel_web_image_build` and
   * `pincel_web_content_image_build`), each with its own uniform, in the list's order. `api` says where the list is.
   */
  const pixelsOf = (wasm, api, i) => {
    const [ptr, len] = api.pixels(i);
    return new Uint8Array(wasm.memory.buffer, ptr, len);
  };
  const drawImages = (wasm, pass, width, height, api) => {
    const count = api.build();
    if (!count) return;
    const floats = new Float32Array(wasm.memory.buffer, api.floats(), count * 16).slice();
    const info = new Uint32Array(wasm.memory.buffer, api.info(), count * 4).slice();
    pass.setPipeline(imagePipeline);
    for (let i = 0; i < count; i++) {
      // The id's two words make an exact key; a number would lose the high bits past 2^53.
      const key = `${info[i * 4 + 1]}:${info[i * 4]}`;
      const entry = images.get(key) ?? uploadImage(key, info[i * 4 + 2], info[i * 4 + 3], pixelsOf(wasm, api, i));
      entry.used = imageFrame;
      // The engine's 16 floats are rect, radii, (opacity, filter, has-clip, unused), clip; then the canvas size.
      const f = floats.subarray(i * 16, i * 16 + 16);
      const u = new Float32Array(20);
      u.set(f.subarray(0, 4), 0);
      u.set(f.subarray(4, 8), 4);
      u.set([f[8], f[9], f[10], 0], 8);
      u.set(f.subarray(12, 16), 12);
      u[16] = width;
      u[17] = height;
      const slot = api.slot(i);
      upload('image', 80, () => device.queue.writeBuffer(slot.buffer, 0, u));
      const bind = device.createBindGroup({
        layout: imagePipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: slot.buffer } },
          { binding: 1, resource: entry.texture.createView() },
          { binding: 2, resource: linearSampler },
          { binding: 3, resource: nearestSampler },
        ],
      });
      pass.setBindGroup(0, bind);
      pass.draw(4);
    }
  };

  const evictImages = () => {
    let total = 0;
    for (const e of images.values()) total += e.bytes;
    if (total <= IMAGE_BUDGET) return;
    const idle = [...images.entries()].filter(([, e]) => e.used !== imageFrame).sort((a, b) => a[1].used - b[1].used);
    for (const [key, e] of idle) {
      if (total <= IMAGE_BUDGET) break;
      e.texture.destroy();
      images.delete(key);
      total -= e.bytes;
    }
  };

  // It covers the whole canvas and doesn't scroll, so its placement never changes.
  const fixedPlacement = device.createBuffer({ size: 32, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  device.queue.writeBuffer(fixedPlacement, 0, new Float32Array([-1, 1, 1, -1, 0, 0, 0, 0]));
  let fixed = null; // The pinned picture on the GPU: its texture, size, generation uploaded and bind group.

  // The tiles on the GPU, by number: their texture, the generation uploaded, the size, and their placement.
  const tiles = new Map();

  // The pinned parts, drawn over whatever the pass has drawn so far: the shadows and images the engine leaves to the host,
  // then the pinned picture (which holds the parts themselves).
  // With `picture` false the pinned parts are drawn as records (see drawRecords), so only their shadows and images are here.
  const drawPinned = (wasm, pass, width, height, picture = true) => {
    // The shadows of the pinned parts go over the tiles and under the pinned picture (which holds the parts themselves).
    const shadowCount = wasm.pincel_web_shadow_count();
    if (shadowCount) {
      const floats = new Float32Array(wasm.memory.buffer, wasm.pincel_web_shadow_ptr(), shadowCount * 24).slice();
      pass.setPipeline(shadowPipeline);
      for (let i = 0; i < shadowCount; i++) {
        // The engine's 24 floats are the uniform's first 24: area, shape, radii, blur (padded), colour, clip. Then the canvas size.
        const u = new Float32Array(28);
        u.set(floats.subarray(i * 24, i * 24 + 24), 0);
        u[24] = width;
        u[25] = height;
        const slot = shadowSlot(i);
        upload('shadow', 112, () => device.queue.writeBuffer(slot.buffer, 0, u));
        pass.setBindGroup(0, slot.bind);
        pass.draw(4);
      }
    }
    // The pinned images the engine leaves to the host go over the tiles and under the pinned picture, in paint order
    // with the shadows before them.
    drawImages(wasm, pass, width, height, {
      build: () => wasm.pincel_web_image_build(),
      floats: () => wasm.pincel_web_image_floats_ptr(),
      info: () => wasm.pincel_web_image_info_ptr(),
      pixels: (i) => [wasm.pincel_web_image_pixels_ptr(i), wasm.pincel_web_image_pixels_len(i)],
      slot: imageSlot,
    });
    evictImages();
    if (!picture) return;
    // The pinned parts go over the tiles. A page without them has none, and the picture is the tiles alone.
    if (wasm.pincel_web_fixed_ptr()) {
      const gen = wasm.pincel_web_fixed_generation();
      if (!fixed || fixed.width !== width || fixed.height !== height) {
        upload('destroy', 0, () => fixed?.texture.destroy());
        const texture = device.createTexture({ size: [width, height], format: "rgba8unorm", usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
        const bind = upload('bind-group', 0, () => device.createBindGroup({
          layout: fixedPipeline.getBindGroupLayout(0),
          entries: [{ binding: 0, resource: texture.createView() }, { binding: 1, resource: { buffer: fixedPlacement } }],
        }));
        fixed = { texture, width, height, gen: -1, bind };
      }
      if (fixed.gen !== gen) {
        const pixels = new Uint8Array(wasm.memory.buffer, wasm.pincel_web_fixed_ptr(), width * height * 4);
        upload('pinned', pixels.byteLength, () => device.queue.writeTexture({ texture: fixed.texture }, pixels, { bytesPerRow: width * 4, rowsPerImage: height }, [width, height]));
        fixed.gen = gen;
      }
      pass.setPipeline(fixedPipeline);
      pass.setBindGroup(0, fixed.bind);
      pass.draw(4);
    } else if (fixed) {
      upload('destroy', 0, () => fixed.texture.destroy());
      fixed = null;
    }
  };

  // ---- The records: the page's flow drawn from the engine's records (see Canvas::gpu_records), in paint order ----
  // One draw per box, image or run of glyphs. Each draw has its own uniform (the writes are queued before the pass runs,
  // as the shadows' are), and the uniforms are reused from frame to frame.
  let recordPipes = null;
  const canvasUniform = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  // The pinned records are in viewport coordinates, so their uniform has no scroll.
  const canvasUniformPinned = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  const recordSlots = [];
  const recordSlot = (i) => {
    while (recordSlots.length <= i) {
      recordSlots.push({ buffer: device.createBuffer({ size: 128, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }), box: null });
    }
    return recordSlots[i];
  };
  // The records live on the GPU in slots of RECORD_STRIDE bytes: record r's box, or its shadow run, is slot 2r, and its text
  // run is slot 2r + 1. They are written only when the engine's generation changes (its content, not its scroll), and each
  // draw binds its slot with a dynamic offset. The image draws keep their own uniforms (see recordSlot).
  const RECORD_STRIDE = 256, RECORD_FLOATS = RECORD_STRIDE / 4;
  let recordBuffer = null, recordCapacity = 0, recordCpu = null;
  // The bind groups for each uniform: the flow (scrolled) and the pinned (not). Each is rebuilt when the buffers change.
  const flowBinds = { uniform: canvasUniform, box: null, text: null, key: null };
  const pinnedBinds = { uniform: canvasUniformPinned, box: null, text: null, key: null };
  let gpuGeneration = -1;
  // Each record's vertical extent in page pixels, for culling against the view.
  let recordY0 = new Float64Array(0), recordY1 = new Float64Array(0);
  const ensureRecordBuffer = (slots) => {
    if (recordBuffer && recordCapacity >= slots) return;
    upload('destroy', 0, () => recordBuffer?.destroy());
    recordCapacity = Math.max(slots, 2 * recordCapacity, 64);
    recordBuffer = device.createBuffer({ size: recordCapacity * RECORD_STRIDE, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
    recordCpu = new Float32Array(recordCapacity * RECORD_FLOATS);
    for (const b of [flowBinds, pinnedBinds]) { b.box = null; b.text = null; b.key = null; }
  };
  let glyphBuffer = null, glyphCapacity = 0;
  let atlas = null; // { texture, width, height, version }
  const ensureRecordPipes = () => {
    if (recordPipes) return recordPipes;
    const visibility = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT;
    const boxModule = device.createShaderModule({ code: BOX_WGSL });
    const textModule = device.createShaderModule({ code: TEXT_WGSL });
    const boxLayout = device.createBindGroupLayout({ entries: [
      { binding: 0, visibility, buffer: { type: "uniform" } },
      { binding: 1, visibility, buffer: { type: "uniform", hasDynamicOffset: true, minBindingSize: 96 } },
    ] });
    const textLayout = device.createBindGroupLayout({ entries: [
      { binding: 0, visibility, buffer: { type: "uniform", hasDynamicOffset: true, minBindingSize: 32 } },
      { binding: 1, visibility, buffer: { type: "read-only-storage" } },
      { binding: 2, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
      { binding: 3, visibility, buffer: { type: "uniform" } },
    ] });
    const box = device.createRenderPipeline({
      layout: device.createPipelineLayout({ bindGroupLayouts: [boxLayout] }),
      vertex: { module: boxModule, entryPoint: "vs_main" },
      fragment: { module: boxModule, entryPoint: "fs_main", targets: [{ format, blend: { color: over, alpha: over } }] },
      primitive: { topology: "triangle-strip" },
    });
    const textPipeLayout = device.createPipelineLayout({ bindGroupLayouts: [textLayout] });
    const textPipe = (writeMask, channel = 0) => device.createRenderPipeline({
      layout: textPipeLayout,
      vertex: { module: textModule, entryPoint: "vs_main" },
      fragment: { module: textModule, entryPoint: "fs_main", targets: [{ format, writeMask, blend: { color: over, alpha: over } }], constants: { channel } },
      primitive: { topology: "triangle-strip" },
    });
    recordPipes = {
      box,
      boxLayout,
      textLayout,
      text: textPipe(GPUColorWrite.ALL),
      // Subpixel over an opaque target draws each run once per channel, each pass writing only its channel.
      channels: [GPUColorWrite.RED, GPUColorWrite.GREEN, GPUColorWrite.BLUE].map((mask, channel) => textPipe(mask, channel)),
    };
    return recordPipes;
  };
  // The glyph quads, as the engine lays them out: one storage element per quad, copied as they are.
  const uploadGlyphs = (wasm, ptr, count) => {
    const bytes = count * GPU_QUAD * 4;
    if (!glyphBuffer || glyphCapacity < bytes) {
      upload('destroy', 0, () => glyphBuffer?.destroy());
      glyphCapacity = Math.max(bytes, 2 * glyphCapacity, 4096);
      glyphBuffer = device.createBuffer({ size: glyphCapacity, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
    }
    const words = new Uint32Array(wasm.memory.buffer, ptr, count * GPU_QUAD);
    upload('glyphs', bytes, () => device.queue.writeBuffer(glyphBuffer, 0, words));
    return glyphBuffer;
  };
  // The glyph atlas, one byte a texel, uploaded again only when its version changes. Rows are padded to 256 bytes.
  const uploadAtlas = (wasm, width, height, version) => {
    if (atlas && atlas.width === width && atlas.height === height && atlas.version === version) return atlas.texture;
    upload('destroy', 0, () => atlas?.texture.destroy());
    const src = new Uint8Array(wasm.memory.buffer, wasm.pincel_web_gpu_atlas_ptr(), width * height);
    const stride = Math.ceil(width / 256) * 256;
    let data = src;
    if (stride !== width) {
      data = new Uint8Array(stride * height);
      for (let y = 0; y < height; y++) data.set(src.subarray(y * width, (y + 1) * width), y * stride);
    }
    const texture = device.createTexture({ size: [width, height], format: "r8unorm", usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    upload('atlas', data.byteLength, () => device.queue.writeTexture({ texture }, data, { bytesPerRow: stride, rowsPerImage: height }, [width, height]));
    atlas = { texture, width, height, version };
    return texture;
  };

  // Writes the records into their slots, the glyph quads, and each record's page extent. Runs when the generation changes.
  const rebuildRecords = (wasm, count, U, I, F, quadCount, quadsPtr) => {
    ensureRecordBuffer(2 * count + 2);
    if (quadCount) uploadGlyphs(wasm, quadsPtr, quadCount);
    if (recordY0.length < count) {
      recordY0 = new Float64Array(count);
      recordY1 = new Float64Array(count);
    }
    const Q = quadCount ? new Int32Array(wasm.memory.buffer, quadsPtr, quadCount * GPU_QUAD) : new Int32Array(0);
    // A run's vertical extent in page pixels, from its quads (y at word 1, h at word 3).
    const extent = (first, n) => {
      let lo = Infinity, hi = -Infinity;
      for (let q = first * GPU_QUAD; q < (first + n) * GPU_QUAD; q += GPU_QUAD) {
        lo = Math.min(lo, Q[q + 1]);
        hi = Math.max(hi, Q[q + 1] + Q[q + 3]);
      }
      return [lo, hi];
    };
    for (let r = 0; r < count; r++) {
      const o = r * GPU_RECORD, kind = U[o];
      const box = 2 * r * RECORD_FLOATS, label = (2 * r + 1) * RECORD_FLOATS;
      if (kind === 0) {
        // Box layout: rect, border, radii, background, border colour, clip (see the record notes in canvas.rs).
        recordCpu.set([I[o + 6], I[o + 7], I[o + 8], I[o + 9]], box);
        recordCpu.set([U[o + 18], U[o + 19], U[o + 20], U[o + 21]], box + 4);
        recordCpu.set([U[o + 22], U[o + 23], U[o + 24], U[o + 25]], box + 8);
        recordCpu.set([F[o + 10], F[o + 11], F[o + 12], F[o + 13]], box + 12);
        recordCpu.set([F[o + 14], F[o + 15], F[o + 16], F[o + 17]], box + 16);
        recordCpu.set([I[o + 2], I[o + 3], I[o + 4], I[o + 5]], box + 20);
        recordY0[r] = I[o + 7];
        recordY1[r] = I[o + 7] + I[o + 9];
      } else if (kind === 1) {
        const clip = [I[o + 2], I[o + 3], I[o + 4], I[o + 5]];
        const shadow = U[o + 7] ? extent(U[o + 6], U[o + 7]) : null;
        const text = U[o + 9] ? extent(U[o + 8], U[o + 9]) : null;
        // Slot 2r holds the shadow run's colour and clip, slot 2r + 1 the text's.
        if (shadow) {
          recordCpu.set([F[o + 14], F[o + 15], F[o + 16], F[o + 17]], box);
          recordCpu.set(clip, box + 4);
        }
        if (text) {
          recordCpu.set([F[o + 10], F[o + 11], F[o + 12], F[o + 13]], label);
          recordCpu.set(clip, label + 4);
        }
        recordY0[r] = Math.min(shadow ? shadow[0] : Infinity, text ? text[0] : Infinity);
        recordY1[r] = Math.max(shadow ? shadow[1] : -Infinity, text ? text[1] : -Infinity);
      } else if (kind === 2) {
        recordY0[r] = I[o + 7];
        recordY1[r] = I[o + 7] + I[o + 9];
      } else {
        recordY0[r] = 0;
        recordY1[r] = 0;
      }
    }
    upload('records', 2 * count * RECORD_STRIDE, () => device.queue.writeBuffer(recordBuffer, 0, recordCpu, 0, 2 * count * RECORD_FLOATS));
  };

  let texture = null, bind = null, size = "";
  return {
    backend: "webgpu",
    timing,
    /** Bytes the presenter holds on the GPU: the tiles, the whole-page texture, and the canvas's own swapchain (estimated: three buffers). */
    memory() {
      let tilesBytes = 0;
      for (const t of tiles.values()) tilesBytes += t.width * (t.height ?? 0) * 4;
      const page = texture ? canvas.width * canvas.height * 4 : 0;
      let imageBytes = 0;
      for (const e of images.values()) imageBytes += e.bytes;
      return { tiles: tilesBytes, tileCount: tiles.size, page, images: imageBytes, imageCount: images.size, swapchain: canvas.width * canvas.height * 4 * 3 };
    },
    /**
     * Draws the tiles the engine shows, at the engine's scroll. Returns false when there are none to draw (the engine then
     * drew the whole page, which `draw` shows).
     */
    drawTiles(wasm, width, height) {
      const first = wasm.pincel_web_tile_first(), end = wasm.pincel_web_tile_end();
      if (end <= first || canvas.width !== width || canvas.height !== height) return false;
      const t0 = performance.now();
      const tileH = wasm.pincel_web_tile_height();
      const scroll = wasm.pincel_web_tile_scroll();
      // A tiled page never shows the whole-page texture, so its memory goes back.
      if (texture) { upload('destroy', 0, () => texture.destroy()); texture = null; bind = null; size = ""; }
      for (const [index, tile] of tiles) {
        if (index < first || index >= end || tile.width !== width) {
          upload('destroy', 0, () => tile.texture.destroy());
          upload('destroy', 0, () => tile.placement.destroy());
          tiles.delete(index);
        }
      }
      const encoder = upload('encoder', 0, () => device.createCommandEncoder());
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: upload('acquire', 0, () => context.getCurrentTexture()).createView(), loadOp: "clear", storeOp: "store", clearValue: { r: 0, g: 0, b: 0, a: 0 } }],
        timestampWrites: stamps ? { querySet: stamps, beginningOfPassWriteIndex: 0, endOfPassWriteIndex: 1 } : undefined,
      });
      pass.setPipeline(tilePipeline);
      for (let index = first; index < end; index++) {
        let tile = tiles.get(index);
        if (!tile) {
          const texture = upload('tile-create', 0, () => device.createTexture({ size: [width, tileH], format: "rgba8unorm", usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST }));
          // One placement per tile: the writes below are queued in order, so a shared buffer would give every tile the last one's place.
          const placement = device.createBuffer({ size: 32, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
          tile = { texture, width, height: tileH, gen: -1, placement, bind: null };
          tile.bind = upload('bind-group', 0, () => device.createBindGroup({
            layout: tilePipeline.getBindGroupLayout(0),
            entries: [{ binding: 0, resource: texture.createView() }, { binding: 1, resource: { buffer: placement } }],
          }));
          tiles.set(index, tile);
        }
        const gen = wasm.pincel_web_tile_generation(index);
        if (tile.gen !== gen) {
          const ptr = wasm.pincel_web_tile_ptr(index);
          if (ptr) {
            const pixels = new Uint8Array(wasm.memory.buffer, ptr, width * tileH * 4);
            upload('tile', pixels.byteLength, () => device.queue.writeTexture({ texture: tile.texture }, pixels, { bytesPerRow: width * 4, rowsPerImage: tileH }, [width, tileH]));
          }
          tile.gen = gen;
        }
        // Where the tile sits on screen: its top row, and its edges in clip space (y runs up, rows run down).
        const top = index * tileH - scroll;
        const y0 = 1 - (2 * top) / height, y1 = 1 - (2 * (top + tileH)) / height;
        upload('placement', 32, () => device.queue.writeBuffer(tile.placement, 0, new Float32Array([-1, y0, 1, y1, top, 0, 0, 0])));
        pass.setBindGroup(0, tile.bind);
        pass.draw(4);
      }
      // The in-flow images the engine leaves to the host go over the tiles, where they are, and under the shadows and the
      // pinned parts (which come after them in paint order).
      imageFrame++;
      drawImages(wasm, pass, width, height, {
        build: () => wasm.pincel_web_content_image_build(),
        floats: () => wasm.pincel_web_content_image_floats_ptr(),
        info: () => wasm.pincel_web_content_image_info_ptr(),
        pixels: (i) => [wasm.pincel_web_content_image_pixels_ptr(i), wasm.pincel_web_content_image_pixels_len(i)],
        slot: contentSlot,
      });
      drawPinned(wasm, pass, width, height);
      pass.end();
      if (stamps && readback.mapState === "unmapped") {
        encoder.resolveQuerySet(stamps, 0, 2, resolve, 0);
        encoder.copyBufferToBuffer(resolve, 0, readback, 0, 16);
      }
      upload('submit', 0, () => device.queue.submit([encoder.finish()]));
      timing.cpu = performance.now() - t0;
      const submitted = performance.now();
      device.queue.onSubmittedWorkDone().then(() => { timing.done = performance.now() - submitted; });
      if (stamps && readback.mapState === "unmapped") {
        readback.mapAsync(GPUMapMode.READ).then(() => {
          const [start, end] = new BigUint64Array(readback.getMappedRange());
          readback.unmap();
          timing.gpu = Number(end - start) / 1e6;
        }).catch(() => {});
      }
      return true;
    },
    /**
     * Draws the page from the engine's GPU records (`pincel_web_gpu_build`): the flow in paint order, then the pinned parts as
     * the tiles path draws them. Returns false when the canvas is another size, so the caller can draw the page another way.
     */
    drawRecords(wasm, width, height) {
      if (canvas.width !== width || canvas.height !== height) return false;
      const t0 = performance.now();
      const pipes = ensureRecordPipes();
      // Everything the records point into is read after the build, the last call that can grow the wasm memory.
      const count = wasm.pincel_web_gpu_build();
      const generation = wasm.pincel_web_gpu_generation();
      const scroll = wasm.pincel_web_gpu_scroll();
      const mode = wasm.pincel_web_gpu_text_mode();
      const quadCount = wasm.pincel_web_gpu_quad_count();
      const quadsPtr = wasm.pincel_web_gpu_quads_ptr();
      const imageCount = wasm.pincel_web_gpu_image_count();
      const imagesPtr = wasm.pincel_web_gpu_images_ptr();
      const atlasWidth = wasm.pincel_web_gpu_atlas_width(), atlasHeight = wasm.pincel_web_gpu_atlas_height();
      const atlasVersion = wasm.pincel_web_gpu_atlas_version();
      const buffer = wasm.memory.buffer;
      const recordsPtr = wasm.pincel_web_gpu_words_ptr();
      const U = count ? new Uint32Array(buffer, recordsPtr, count * GPU_RECORD) : new Uint32Array(0);
      const I = count ? new Int32Array(buffer, recordsPtr, count * GPU_RECORD) : new Int32Array(0);
      const F = count ? new Float32Array(buffer, recordsPtr, count * GPU_RECORD) : new Float32Array(0);
      const IMG = imageCount ? new Uint32Array(buffer, imagesPtr, imageCount * GPU_IMAGE) : null;
      // The records are in page coordinates, so a scroll changes none of them: they are rewritten only when the content does.
      if (generation !== gpuGeneration || !recordBuffer) {
        rebuildRecords(wasm, count, U, I, F, quadCount, quadsPtr);
        gpuGeneration = generation;
      }
      const glyphs = quadCount ? glyphBuffer : null;
      const atlasTexture = glyphs && atlasWidth ? uploadAtlas(wasm, atlasWidth, atlasHeight, atlasVersion) : null;
      // The page's background, when it has one, is the clear colour: its record is kind 3 and draws nothing.
      const clear = count && U[0] === 3 ? { r: F[10] * F[13], g: F[11] * F[13], b: F[12] * F[13], a: F[13] } : { r: 0, g: 0, b: 0, a: 0 };

      const encoder = upload('encoder', 0, () => device.createCommandEncoder());
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: upload('acquire', 0, () => context.getCurrentTexture()).createView(), loadOp: "clear", storeOp: "store", clearValue: clear }],
        timestampWrites: stamps ? { querySet: stamps, beginningOfPassWriteIndex: 0, endOfPassWriteIndex: 1 } : undefined,
      });
      // The canvas: the target size, the scroll (the page's y at its top) and the text mode. The only thing a scroll writes.
      upload('record', 16, () => device.queue.writeBuffer(canvasUniform, 0, new Float32Array([width, height, scroll, mode])));
      imageFrame++;
      let slotIndex = 0;
      const nextSlot = () => recordSlot(slotIndex++);
      // Only the records whose page extent overlaps the view are drawn.
      const inView = (r, top, bottom) => recordY1[r] > top && recordY0[r] < bottom;

      // A box, from its slot.
      const boxDraw = (r, binds) => {
        binds.box ??= device.createBindGroup({ layout: pipes.boxLayout, entries: [
          { binding: 0, resource: { buffer: binds.uniform } },
          { binding: 1, resource: { buffer: recordBuffer, size: 96 } },
        ] });
        pass.setPipeline(pipes.box);
        pass.setBindGroup(0, binds.box, [2 * r * RECORD_STRIDE]);
        pass.draw(4);
      };

      // A run of glyph quads, one instance each, from its slot. Subpixel over opaque draws it once per channel.
      const textRun = (first, n, slot, binds) => {
        if (!n || !glyphs || !atlasTexture) return;
        if (!binds.text || binds.key[0] !== glyphs || binds.key[1] !== atlasTexture) {
          binds.text = device.createBindGroup({ layout: pipes.textLayout, entries: [
            { binding: 0, resource: { buffer: recordBuffer, size: 32 } },
            { binding: 1, resource: { buffer: glyphs } },
            { binding: 2, resource: atlasTexture.createView() },
            { binding: 3, resource: { buffer: binds.uniform } },
          ] });
          binds.key = [glyphs, atlasTexture];
        }
        for (const channel of mode === 1 ? [0, 1, 2] : [0]) {
          pass.setPipeline(mode === 1 ? pipes.channels[channel] : pipes.text);
          pass.setBindGroup(0, binds.text, [slot * RECORD_STRIDE]);
          pass.draw(4, n, 0, first);
        }
      };

      // An image: the same uniform as the host's other image draws, with the record's values in it. Its rect and clip are
      // in page coordinates, so they are moved up by the scroll here.
      const imageDraw = (o) => {
        const p = U[o + 16] * GPU_IMAGE;
        const ptr = IMG[p], len = IMG[p + 1];
        const key = `${IMG[p + 3]}:${IMG[p + 2]}`;
        const entry = images.get(key) ?? uploadImage(key, IMG[p + 4], IMG[p + 5], new Uint8Array(buffer, ptr, len));
        entry.used = imageFrame;
        const slot = nextSlot();
        // rect, radii, (opacity, filter, has-clip, unused), clip, then the canvas size.
        const u = new Float32Array(20);
        u.set([I[o + 6], I[o + 7] - scroll, I[o + 8], I[o + 9]], 0);
        u.set([U[o + 10], U[o + 11], U[o + 12], U[o + 13]], 4);
        u.set([F[o + 14], U[o + 15], U[o + 1], 0], 8);
        u.set([I[o + 2], I[o + 3] - scroll, I[o + 4], I[o + 5]], 12);
        u[16] = width;
        u[17] = height;
        upload('image', 80, () => device.queue.writeBuffer(slot.buffer, 0, u));
        const bind = device.createBindGroup({ layout: imagePipeline.getBindGroupLayout(0), entries: [
          { binding: 0, resource: { buffer: slot.buffer } },
          { binding: 1, resource: entry.texture.createView() },
          { binding: 2, resource: linearSampler },
          { binding: 3, resource: nearestSampler },
        ] });
        pass.setPipeline(imagePipeline);
        pass.setBindGroup(0, bind);
        pass.draw(4);
      };

      // The flow comes first, in paint order, then the pinned shadows and images, then the pinned boxes and text on top.
      const pinnedStart = wasm.pincel_web_gpu_pinned_start();
      const flowEnd = Math.min(count, pinnedStart);
      for (let r = 0; r < flowEnd; r++) {
        const o = r * GPU_RECORD, kind = U[o];
        if (kind === 3 || !inView(r, scroll, scroll + height)) continue;
        if (kind === 0) boxDraw(r, flowBinds);
        else if (kind === 1) {
          // The shadow first, then the text, as the CPU paints them.
          textRun(U[o + 6], U[o + 7], 2 * r, flowBinds);
          textRun(U[o + 8], U[o + 9], 2 * r + 1, flowBinds);
        } else if (kind === 2) imageDraw(o);
      }
      drawPinned(wasm, pass, width, height, false);
      upload('record', 16, () => device.queue.writeBuffer(canvasUniformPinned, 0, new Float32Array([width, height, 0, mode])));
      for (let r = pinnedStart; r < count; r++) {
        const o = r * GPU_RECORD, kind = U[o];
        if (kind === 3 || !inView(r, 0, height)) continue;
        if (kind === 0) boxDraw(r, pinnedBinds);
        else if (kind === 1) {
          textRun(U[o + 6], U[o + 7], 2 * r, pinnedBinds);
          textRun(U[o + 8], U[o + 9], 2 * r + 1, pinnedBinds);
        }
      }
      pass.end();
      if (stamps && readback.mapState === "unmapped") {
        encoder.resolveQuerySet(stamps, 0, 2, resolve, 0);
        encoder.copyBufferToBuffer(resolve, 0, readback, 0, 16);
      }
      upload('submit', 0, () => device.queue.submit([encoder.finish()]));
      timing.cpu = performance.now() - t0;
      const submitted = performance.now();
      device.queue.onSubmittedWorkDone().then(() => { timing.done = performance.now() - submitted; });
      if (stamps && readback.mapState === "unmapped") {
        readback.mapAsync(GPUMapMode.READ).then(() => {
          const [start, end] = new BigUint64Array(readback.getMappedRange());
          readback.unmap();
          timing.gpu = Number(end - start) / 1e6;
        }).catch(() => {});
      }
      return true;
    },
    draw(width, height, pixels) {
      if (canvas.width !== width || canvas.height !== height) return;
      const t0 = performance.now();
      if (size !== `${width}x${height}`) {
        upload('destroy', 0, () => texture?.destroy());
        texture = device.createTexture({ size: [width, height], format: "rgba8unorm", usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
        bind = upload('bind-group', 0, () => device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: texture.createView() }] }));
        size = `${width}x${height}`;
      }
      upload('page', pixels.byteLength, () => device.queue.writeTexture({ texture }, pixels, { bytesPerRow: width * 4, rowsPerImage: height }, [width, height]));
      const encoder = upload('encoder', 0, () => device.createCommandEncoder());
      const pass = encoder.beginRenderPass({
        colorAttachments: [{ view: upload('acquire', 0, () => context.getCurrentTexture()).createView(), loadOp: "clear", storeOp: "store", clearValue: { r: 0, g: 0, b: 0, a: 0 } }],
        timestampWrites: stamps ? { querySet: stamps, beginningOfPassWriteIndex: 0, endOfPassWriteIndex: 1 } : undefined,
      });
      pass.setPipeline(pipeline);
      pass.setBindGroup(0, bind);
      pass.draw(3);
      pass.end();
      if (stamps && readback.mapState === "unmapped") {
        encoder.resolveQuerySet(stamps, 0, 2, resolve, 0);
        encoder.copyBufferToBuffer(resolve, 0, readback, 0, 16);
      }
      upload('submit', 0, () => device.queue.submit([encoder.finish()]));
      timing.cpu = performance.now() - t0;
      // Work is finished when the queue says so: this is the submit-to-done time, which includes waiting in the queue.
      const submitted = performance.now();
      device.queue.onSubmittedWorkDone().then(() => { timing.done = performance.now() - submitted; });
      if (stamps && readback.mapState === "unmapped") {
        readback.mapAsync(GPUMapMode.READ).then(() => {
          const [start, end] = new BigUint64Array(readback.getMappedRange());
          readback.unmap();
          timing.gpu = Number(end - start) / 1e6;
        }).catch(() => {});
      }
    },
  };
}

/** Presents RGBA pixels with WebGL2 through a texture and one full-screen triangle. Null when there is no WebGL2. */
function createPresenter(canvas) {
  const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: false, antialias: false });
  if (!gl) return null;
  const compile = (type, src) => {
    const sh = gl.createShader(type);
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(sh));
    return sh;
  };
  const program = gl.createProgram();
  gl.attachShader(program, compile(gl.VERTEX_SHADER, `#version 300 es
    out vec2 uv;
    void main() {
      vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2)) * 2.0 - 1.0;
      uv = p * 0.5 + 0.5;
      gl_Position = vec4(p, 0.0, 1.0);
    }`));
  gl.attachShader(program, compile(gl.FRAGMENT_SHADER, `#version 300 es
    precision mediump float;
    uniform sampler2D tex;
    in vec2 uv;
    out vec4 color;
    void main() { color = texture(tex, vec2(uv.x, 1.0 - uv.y)); }`));
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
  const texture = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  let allocated = "";
  return {
    draw(width, height, pixels) {
      if (canvas.width !== width || canvas.height !== height) return;
      gl.viewport(0, 0, width, height);
      gl.bindTexture(gl.TEXTURE_2D, texture);
      // Reallocate only when the size changes; the rest of the time the pixels are overwritten in place.
      if (allocated !== `${width}x${height}`) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        allocated = `${width}x${height}`;
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      }
      gl.useProgram(program);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
  };
}

export class Pincel {
  /**
   * Starts Pincel in `canvas`. Options:
   *   wasm    where pincel.wasm is (default: next to this file)
   *   layout  the URL of a layout XML file, or its text if it starts with `<`
   *           (default: the canvas's `data-layout` attribute)
   *   fit     "window" resizes the canvas to the window, "parent" to its parent, "none" keeps its size attributes
   *           (default "parent")
   *   live    listen to a Pincel server for live updates: true (this page's own server), or the server's address
   *           (default: the canvas's `data-live` attribute)
   *   vars    variables to set before the layout loads, as an object
   */
  static async start(canvas, options = {}) {
    const wasmUrl = options.wasm ?? new URL("pincel.wasm", import.meta.url);
    const bytes = await (await fetch(wasmUrl)).arrayBuffer();
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const presenter = await createWebGPUPresenter(canvas).catch(() => null);
    const ui = new Pincel(canvas, instance.exports, options.fit ?? "parent", presenter);
    if (options.vars) ui.initialVars = options.vars;
    // `gpuRaster` (or the canvas's data-gpu-raster attribute) turns the GPU path on, once the presenter can draw it.
    const gpuRaster = options.gpuRaster ?? canvas.dataset.gpuRaster;
    if (gpuRaster !== undefined) ui.setGpuRaster(gpuRaster === true || gpuRaster === "" || gpuRaster === "true");
    const layout = options.layout ?? canvas.dataset.layout;
    if (layout) await ui.load(layout);
    ui.run();
    const live = options.live ?? canvas.dataset.live ?? (new URLSearchParams(location.search).has("live") ? true : undefined);
    if (live !== undefined && live !== false && live !== "false") ui.connect(live === true || live === "" || live === "true" ? "" : live);
    return ui;
  }

  constructor(canvas, wasm, fit, presenter = null) {
    this.canvas = canvas;
    this.w = wasm;
    this.fit = fit;
    // The engine's pixels are presented as a texture: WebGPU if the start-up found it, else WebGL2, else the 2D canvas.
    this.gl = presenter ?? createPresenter(canvas);
    this.ctx = this.gl ? null : canvas.getContext("2d");
    canvas.dataset.backend = this.gl ? (this.gl.backend ?? "webgl2") : "2d";
    // A presenter that can draw tiles gets them: the engine then draws only what is on screen, and scrolls move tiles.
    this.listeners = new Map();
    this.buttons = 0;
    this.modifiers = 0;
    this.flags = 0;
    this.running = false;
    this.image = null;
    this.dpr = 1;
    this.size = "";
    this.layout = null;
    this.initialVars = null;
    this.w.pincel_web_init(canvas.width || 300, canvas.height || 150, 1);
    // A presenter that can draw tiles gets them: the engine then draws only what is on screen, and scrolls move tiles.
    // `?notiles` in the page's address turns tiling off, to compare the two paths. A page can also call setTiling.
    this.setTiling(!new URLSearchParams(location.search).has("notiles"));
    this.resize();
    this.bind();
  }

  // ---- Loading ----

  /**
   * Finds what a layout's text needs from the network: the files it includes (`<Include src>`, `<Stylesheet src>`, and what
   * they include in turn) and the images it shows, each named as the engine will ask for it (a path relative to the layout).
   */
  async gather(xml, base, dir, seen, failed) {
    // Comments can show a tag as an example (a stylesheet's header does); those are not files to fetch.
    const live = xml.replace(/<!--[\s\S]*?-->/g, "");
    const found = [...live.matchAll(/<([A-Za-z]+)\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)')/g)];
    await Promise.all(found.map(async (m) => {
      const tag = m[1].toLowerCase(), src = (m[2] ?? m[3]).trim();
      if (!isPlain(src)) return;
      const name = joinPath(dir, src);
      if (seen.has(name)) return;
      seen.add(name);
      try {
        if (tag === "include" || tag === "stylesheet") {
          const response = await fetch(new URL(name, base));
          if (!response.ok) throw new Error(`${response.status} ${response.statusText}`);
          const text = await response.text();
          const [n, nl] = this.put(name), [t, tl] = this.put(text);
          this.w.pincel_web_file(n, nl, t, tl);
          this.w.pincel_web_free(n, nl);
          this.w.pincel_web_free(t, tl);
          await this.gather(text, base, dirOf(name), seen, failed);
        } else {
          await this.addImage(name, new URL(name, base));
        }
      } catch (e) {
        failed.push(`${name}: ${e.message}`);
      }
    }));
  }

  /**
   * Replaces the UI with a layout: a URL, or the XML itself when it starts with `<`. The files it includes and the images it
   * shows are fetched first (images decoded by the browser) and handed to the engine. Throws with every mistake, and keeps
   * the old picture.
   */
  async load(layoutOrUrl) {
    const isXml = layoutOrUrl.trimStart().startsWith("<");
    // Inline XML has no address of its own. On a page without one (about:blank, a srcdoc frame) there is no folder to
    // resolve files against, so they fail individually below instead of stopping the load.
    const folder = (u) => { try { return new URL(".", u); } catch { return null; } };
    const url = isXml ? folder(document.baseURI) : new URL(layoutOrUrl, document.baseURI);
    const xml = isXml ? layoutOrUrl : await (await fetch(url)).text();
    const base = isXml ? url : new URL(".", url);
    const failed = [];
    await this.gather(xml, base, "", new Set(), failed);
    this.stageVars(this.initialVars);
    this.initialVars = null;
    const [ptr, len] = this.put(xml);
    const ok = this.w.pincel_web_load(ptr, len);
    this.w.pincel_web_free(ptr, len);
    if (!ok) {
      const why = this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len());
      throw new Error(failed.length ? why + "\nFiles that could not be fetched:\n" + failed.join("\n") : why);
    }
    this.layout = layoutOrUrl;
    this.image = null;
    this.flags |= FLAG_CHANGED;
  }

  /** Loads the layout again, fetching its files again, so a changed file shows up. */
  reload() {
    return this.layout ? this.load(this.layout) : Promise.resolve();
  }

  stageVars(vars) {
    for (const [name, value] of Object.entries(vars ?? {})) {
      const [n, nl] = this.put(name), [v, vl] = this.put(String(value));
      this.w.pincel_web_var(n, nl, v, vl);
      this.w.pincel_web_free(n, nl);
      this.w.pincel_web_free(v, vl);
    }
  }

  /**
   * Sets variables (`{ score: 120 }`): `$score` in the layout and everything built from it follows. The values win over the
   * layout's own `<Var>`, and a variable the layout doesn't declare exists anyway. Throws, changing nothing, if the layout
   * can't load with them.
   */
  setVars(vars) {
    this.stageVars(vars);
    if (!this.w.pincel_web_apply_vars()) throw new Error(this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len()));
    this.image = null;
    this.flags |= FLAG_CHANGED;
  }

  setVar(name, value) {
    this.setVars({ [name]: value });
  }

  /** Picks the variant of every stylesheet (`"light"`), or `null` for each one's default. */
  setVariant(name) {
    const [n, nl] = this.put(name ?? "");
    const ok = this.w.pincel_web_set_variant(n, nl);
    this.w.pincel_web_free(n, nl);
    if (!ok) throw new Error(this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len()));
    this.image = null;
    this.flags |= FLAG_CHANGED;
  }

  /**
   * Listens to a Pincel server (`pincel_serve`, or `Server` in Rust) for live updates: variables, the stylesheet variant and
   * reloads, which it applies as they arrive. `base` is the server's address, or "" for the one that served this page.
   */
  connect(base = "") {
    this.events?.close();
    const events = new EventSource(base.replace(/\/$/, "") + "/_pincel/events");
    this.events = events;
    const guard = (what) => (e) => {
      try {
        what(e);
      } catch (err) {
        console.warn("Pincel live update failed:", err.message);
      }
    };
    events.addEventListener("vars", guard((e) => {
      const vars = JSON.parse(e.data);
      if (Object.keys(vars).length) this.setVars(vars);
    }));
    events.addEventListener("variant", guard((e) => this.setVariant(JSON.parse(e.data) || null)));
    events.addEventListener("reload", guard(() => this.reload().catch((err) => console.warn("Pincel reload failed:", err.message))));
    return this;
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

  /** Turns tiling on or off, when the presenter can draw tiles. Turning it off draws the whole page again. */
  setTiling(on) {
    // The GPU path is laid out by the tiles' engine state, so it keeps tiling on.
    this.tilingRequested = on;
    this.tiled = !!this.gl?.drawTiles && (on || !!this.gpuRaster);
    this.w.pincel_web_set_tiled(this.tiled);
    this.w.pincel_web_set_shadow_pass(this.tiled);
    this.w.pincel_web_set_image_pass(this.tiled);
    this.image = null;
  }

  /**
   * Draws the page's flow from the engine's GPU records instead of the CPU's tiles (WebGPU only). Off by default: the tiles are
   * what the other presenters draw. Turning it off goes back to the tiles.
   */
  setGpuRaster(on) {
    this.gpuRaster = !!this.gl?.drawRecords && !!on;
    this.w.pincel_web_set_gpu_content(this.gpuRaster);
    // Back to what tiling was asked for: the GPU path keeps it on only while it is on.
    this.setTiling(this.tilingRequested ?? false);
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
    this.events?.close();
    this.unbind?.();
  }

  frame(seconds) {
    const t0 = performance.now();
    this.flags = this.w.pincel_web_frame(seconds);
    const t1 = performance.now();
    const w = this.w;
    // Tiles are placed at the scroll every frame, so a tiled page is presented every frame.
    if (this.tiled || this.flags & FLAG_CHANGED || !this.image) this.paint();
    this.countFrame(t1 - t0, performance.now() - t1);
    this.canvas.style.cursor = CURSORS[w.pincel_web_cursor()] ?? "default";
    if (!(this.flags & FLAG_KEYBOARD) && document.activeElement === this.kbd) this.kbd.blur();
    while (w.pincel_web_event()) {
      const name = this.text(w.pincel_web_event_name(), w.pincel_web_event_name_len());
      const element = this.text(w.pincel_web_event_element(), w.pincel_web_event_element_len());
      for (const callback of this.listeners.get(name) ?? []) callback(element);
      for (const callback of this.listeners.get("*") ?? []) callback(element, name);
    }
  }

  // Frames per second, and the time an engine frame (layout and drawing) and the copy to the canvas take, averaged over
  // half a second. Written to the layout's element `stats`, if it has one.
  /**
   * What the page holds in memory, in bytes: the engine's linear memory (a high-water mark, it never shrinks), what its
   * pictures use inside that (the whole-page picture, the converted copy, the tiles kept), and what the presenter holds on the
   * GPU. `heap` is the JavaScript heap where the browser reports it.
   */
  memory() {
    const w = this.w;
    const gpu = this.gl?.memory?.() ?? null;
    return {
      wasm: w.pincel_web_memory(0),
      page: w.pincel_web_memory(1),
      converted: w.pincel_web_memory(4),
      tiles: w.pincel_web_memory(2),
      tileCount: w.pincel_web_memory(3),
      gpu,
      heap: performance.memory?.usedJSHeapSize ?? null,
    };
  }

  countFrame(engineMs, paintMs) {
    const s = (this.stats ??= { n: 0, engine: 0, paint: 0, upload: 0, gpu: 0, gpuN: 0, done: 0, since: performance.now() });
    s.n++;
    s.engine += engineMs;
    s.paint += paintMs;
    const t = this.gl?.timing;
    if (t) {
      s.upload += t.cpu;
      s.done += t.done;
      if (t.gpu >= 0) { s.gpu += t.gpu; s.gpuN++; }
    }
    const now = performance.now();
    if (now - s.since < 500) return;
    const seconds = (now - s.since) / 1000;
    // CPU: the engine's frame (layout and drawing), the copy into the presenter and the submit. GPU: the render pass's own
    // time when timestamps are available, else -1. Done: from submit until the GPU reports the work finished.
    this.timing = {
      fps: Math.round(s.n / seconds),
      engine: s.engine / s.n,
      paint: s.paint / s.n,
      upload: t ? s.upload / s.n : -1,
      gpu: s.gpuN ? s.gpu / s.gpuN : -1,
      done: t ? s.done / s.n : -1,
      backend: this.canvas.dataset.backend,
      // Full layouts so far, and how many ran in this second. A patched change (colour, opacity, scale) adds none.
      layouts: Number(this.w.pincel_web_layouts()),
      layoutsPerSecond: Number(this.w.pincel_web_layouts()) - (this.lastLayouts ?? 0),
      // Layouts in this second by cause, in the order of the engine's LAYOUT_CAUSES (first, size, animated, tree, unpatched).
      causes: [0, 1, 2, 3, 4].map((i) => Number(this.w.pincel_web_layout_cause(i)) - (this.lastCauses?.[i] ?? 0)),
    };
    this.lastLayouts = this.timing.layouts;
    this.lastCauses = [0, 1, 2, 3, 4].map((i) => Number(this.w.pincel_web_layout_cause(i)));
    const f = this.timing;
    const text = `${f.fps} fps · cpu ${(f.engine + f.paint).toFixed(1)} ms (engine ${f.engine.toFixed(1)}, upload ${f.upload.toFixed(1)}) · gpu ${f.gpu.toFixed(2)} ms`;
    try { this.set("stats", "text", text); } catch { /* the layout has no stats element */ }
    this.stats = { n: 0, engine: 0, paint: 0, upload: 0, gpu: 0, gpuN: 0, done: 0, since: now };
  }

  paint() {
    const w = this.w;
    const width = w.pincel_web_width(), height = w.pincel_web_height();
    if (this.gpuRaster && w.pincel_web_gpu_active() && this.gl.drawRecords(w, width, height)) {
      upload('frame-records', 0, () => 0);
      this.image = { width, height };
      return;
    }
    if (this.tiled && this.gl.drawTiles(w, width, height)) {
      upload('frame-tiles', 0, () => 0);
      this.image = { width, height };
      return;
    }
    if (this.gl) {
      const pixels = new Uint8Array(w.memory.buffer, w.pincel_web_pixels(), width * height * 4);
      upload('frame-pixels', 0, () => 0);
      this.gl.draw(width, height, pixels);
      this.image = { width, height };
      return;
    }
    const pixels = new Uint8ClampedArray(w.memory.buffer, w.pincel_web_pixels(), width * height * 4);
    if (!this.image || this.image.width !== width || this.image.height !== height) {
      this.image = new ImageData(width, height);
    }
    this.image.data.set(pixels);
    this.ctx.putImageData(this.image, 0, 0);
  }

  // ---- Size ----

  /**
   * Fits the canvas to its box. Setting a canvas's size clears it, so the new size is drawn in the same breath, before the
   * browser paints: otherwise every step of a window drag flashes an empty canvas, which looks like the content jittering.
   * It does nothing when neither the size nor the pixel ratio changed, so the observer and the window event can both call it.
   */
  resize() {
    const target = this.fit === "window" ? document.documentElement : this.fit === "parent" ? this.canvas.parentElement : null;
    const cssW = target ? target.clientWidth : this.canvas.clientWidth || this.canvas.width;
    const cssH = target ? target.clientHeight : this.canvas.clientHeight || this.canvas.height;
    const dpr = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(cssW * dpr)), height = Math.max(1, Math.round(cssH * dpr));
    const key = `${width}x${height}@${dpr}`;
    if (key === this.size) return;
    this.size = key;
    this.dpr = dpr;
    if (target) {
      // Only when they differ, so a layout of the page's own doesn't see its box change under it.
      if (this.canvas.style.width !== cssW + "px") this.canvas.style.width = cssW + "px";
      if (this.canvas.style.height !== cssH + "px") this.canvas.style.height = cssH + "px";
    }
    this.canvas.width = width;
    this.canvas.height = height;
    this.w.pincel_web_resize(width, height, dpr);
    this.image = null;
    // Draw now, in this task, so the browser never paints the cleared canvas.
    if (this.running) {
      this.frame(performance.now() / 1000);
      this.paint();
    }
  }

  // ---- Input ----

  bind() {
    const c = this.canvas;
    c.style.webkitTapHighlightColor = "transparent";
    // Phones only open the soft keyboard for a focused text field, so a hidden one takes the text typed on it.
    const kbd = (this.kbd = document.createElement("textarea"));
    Object.assign(kbd.style, { position: "fixed", left: "0", top: "0", width: "1px", height: "1px", opacity: "0", border: "0", padding: "0", margin: "0", resize: "none", fontSize: "16px", outline: "none" });
    kbd.setAttribute("autocapitalize", "off");
    kbd.setAttribute("autocorrect", "off");
    kbd.setAttribute("spellcheck", "false");
    kbd.setAttribute("aria-hidden", "true");
    kbd.tabIndex = -1;
    document.body.appendChild(kbd);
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
    // A finger that moves a few pixels is a drag, not a tap: it scrolls what is under it, the way the wheel does. The
    // press is held at the finger's place during the drag, so the engine finds the element under it, and it is released
    // where the finger lifts, so a drag never clicks what it started on. Mouse and pen are unchanged.
    // A touch has no hover before it lands, and the engine decides a press from the hover of the frame before it, so the
    // press comes one animation frame after the finger is first seen; a lift that comes sooner waits for the press.
    let touch = null; // { id, x, y, x0, y0, dragging, pressed, lifted, samples } while a finger is down
    const DRAG_SLOP = 8; // CSS pixels a finger may wander before it counts as a drag
    // The engine scrolls one wheel notch by this many CSS pixels (DEFAULT_SCROLL_STEP in canvas.rs), so a finger's
    // pixels are sent as notches of this size, which moves the content exactly as far as the finger does.
    const SCROLL_STEP = 48;
    // A fling carries on after the finger lifts, slowing exponentially: the distance it travels is about its speed
    // times FLING_TIME, and it stops when it is slower than FLING_MIN px/s.
    const FLING_TIME = 0.35, FLING_MIN = 30;
    let fling = null; // { v, last, id } while the content coasts after a flick
    const stopFling = () => { if (fling) cancelAnimationFrame(fling.id); fling = null; };
    const coast = (now) => {
      if (!fling) return;
      const dt = Math.min(0.05, (now - fling.last) / 1000);
      fling.last = now;
      const step = fling.v * dt; // CSS pixels this frame, with the sign the finger had
      fling.v *= Math.exp(-dt / FLING_TIME);
      w.pincel_web_wheel(0, step / SCROLL_STEP);
      if (Math.abs(fling.v) < FLING_MIN) { stopFling(); w.pincel_web_mouse(NaN, NaN, 0); return; } // Nothing stays hovered.
      fling.id = requestAnimationFrame(coast);
    };
    const offs = [
      on(c, "pointermove", (e) => {
        if (touch && e.pointerType === "touch" && e.buttons) {
          if (!touch.dragging && Math.hypot(e.clientX - touch.x0, e.clientY - touch.y0) < DRAG_SLOP) return;
          // A drag cancels the press, so it can't click what it started on: the content moves under the finger, and a
          // release there would land on the same button. The pointer stays on the canvas (the engine only scrolls for a
          // wheel over it), with no button held.
          touch.dragging = true;
          touch.pressed = false;
          const [x, y] = at(e);
          w.pincel_web_cancel_press(); // The release below must not click what the finger is still over.
          w.pincel_web_mouse(x, y, 0);
          // A finger moving up (negative) scrolls the content down, which is what a negative wheel does.
          const dy = e.clientY - (touch.cy ?? touch.y0);
          w.pincel_web_wheel(0, dy / SCROLL_STEP);
          touch.cx = e.clientX;
          touch.cy = e.clientY;
          const now = e.timeStamp;
          touch.samples = [...(touch.samples ?? []).filter((q) => now - q.t < 100), { t: now, y: e.clientY }];
          return;
        }
        const [x, y] = at(e);
        w.pincel_web_mouse(x, y, buttons(e));
      }),
      on(c, "pointerdown", (e) => {
        c.setPointerCapture(e.pointerId);
        c.focus?.();
        const [x, y] = at(e);
        if (e.pointerType !== "touch") {
          w.pincel_web_mouse(x, y, buttons(e) || 1);
          return;
        }
        const mine = { id: e.pointerId, x, y, x0: e.clientX, y0: e.clientY, dragging: false, pressed: false, lifted: false, cancelled: false, samples: [] };
        touch = mine;
        stopFling(); // A new touch stops a fling, as on Android.
        w.pincel_web_mouse(x, y, 0); // Where the finger is, first.
        // The press comes one frame later, even if the finger has already lifted: a quick tap still clicks. Only a drag
        // or a cancelled touch doesn't press.
        requestAnimationFrame(() => {
          if (mine.dragging || mine.cancelled) return;
          w.pincel_web_mouse(mine.x, mine.y, 1);
          mine.pressed = true;
        });
      }),
      on(c, "pointerup", (e) => {
        const [x, y] = at(e);
        if (e.pointerType !== "touch") {
          w.pincel_web_mouse(x, y, buttons(e));
          return;
        }
        const mine = touch;
        touch = null;
        if (!mine) return;
        if (mine.dragging) {
          // The speed over the last 100 ms, in CSS pixels per second, which is what the fling starts at.
          const recent = (mine.samples ?? []).filter((q) => e.timeStamp - q.t < 100);
          if (recent.length >= 2) {
            const first = recent[0], last = recent[recent.length - 1];
            const v = (last.y - first.y) / Math.max(0.001, (last.t - first.t) / 1000);
            if (Math.abs(v) >= FLING_MIN) { fling = { v, last: performance.now(), id: 0 }; fling.id = requestAnimationFrame(coast); }
          }
          // The press was cancelled when the drag began, so lifting it clicks nothing. A fling keeps the pointer on the
          // canvas (it scrolls with the wheel) and clears it when it stops; otherwise clear it now.
          if (!fling) w.pincel_web_mouse(NaN, NaN, 0);
          return;
        }
        if (mine.pressed) {
          w.pincel_web_mouse(x, y, 0);
        } else {
          // The press hasn't been seen yet: let it go by, then release the next frame, so the engine sees both.
          mine.lifted = true;
          requestAnimationFrame(() => requestAnimationFrame(() => w.pincel_web_mouse(x, y, 0)));
        }
      }),
      on(c, "pointercancel", (e) => { if (e.pointerType === "touch") { if (touch) touch.cancelled = true; touch = null; w.pincel_web_mouse(NaN, NaN, 0); } }),
      on(c, "pointerleave", (e) => { if (!e.buttons && e.pointerType !== "touch") w.pincel_web_mouse(NaN, NaN, 0); }),
      on(c, "contextmenu", (e) => e.preventDefault()),
      on(c, "click", () => { if (this.flags & FLAG_KEYBOARD) kbd.focus({ preventScroll: true }); }),
      on(kbd, "input", () => {
        for (const ch of kbd.value) w.pincel_web_text(ch.codePointAt(0));
        kbd.value = "";
      }),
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
      // The observer fires just before the browser paints, which is when the new size has to be drawn.
      const target = this.fit === "window" ? document.documentElement : c.parentElement;
      this.observer = new ResizeObserver(() => this.resize());
      this.observer.observe(target);
    }
    this.unbind = () => { offs.forEach((off) => off()); kbd.remove(); };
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
    return this.putBytes(new TextEncoder().encode(string));
  }

  putBytes(bytes) {
    const ptr = this.w.pincel_web_alloc(bytes.length);
    new Uint8Array(this.w.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }

  /**
   * Registers a font family the layouts can name in `fontFamily`, from font files (TrueType or OpenType). `faces` gives
   * the URLs of the regular face, and optionally `italic`, `bold` and `boldItalic`. Call it before loading a layout that
   * uses the family, since a layout names families as it loads. Throws if a file can't be fetched or isn't a font.
   */
  async registerFont(name, faces) {
    const load = async (url) => url ? new Uint8Array(await (await fetch(url)).arrayBuffer()) : null;
    const [regular, italic, bold, boldItalic] = await Promise.all([faces.regular, faces.italic, faces.bold, faces.boldItalic].map(load));
    if (!regular) throw new Error(`registerFont(${name}): a regular face is needed`);
    const [n, nl] = this.put(name);
    const parts = [regular, italic, bold, boldItalic].map((b) => (b ? this.putBytes(b) : [0, 0]));
    const status = this.w.pincel_web_font_register(n, nl, ...parts.flat());
    this.w.pincel_web_free(n, nl);
    for (const [p, l] of parts) if (l) this.w.pincel_web_free(p, l);
    if (status !== 0) throw new Error(this.text(this.w.pincel_web_error(), this.w.pincel_web_error_len()));
  }

  /** Draws text with LCD subpixel coverage (true) or in grayscale (false). Off by default. */
  setSubpixel(on) {
    this.w.pincel_web_set_subpixel(!!on);
  }

  text(ptr, len) {
    return len === 0 ? "" : new TextDecoder().decode(new Uint8Array(this.w.memory.buffer, ptr, len));
  }
}
