// Glyph quads from the engine's glyph atlas, drawn the way the CPU rasterizer blends them ('blit_glyphs' and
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
