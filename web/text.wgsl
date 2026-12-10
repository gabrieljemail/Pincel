// One glyph quad from the engine's glyph atlas, drawn the way the CPU rasterizer blends it (`blit_glyphs` and
// `blit_lcd_glyph` in raster.rs). One draw per quad, over what is there, with premultiplied "over" blending.
//
// Three modes, set per quad in `Quad.mode`:
//   0  grayscale: one coverage byte per pixel, the colour's alpha scaled by it.
//   1  subpixel over an opaque target: three coverages, one per channel. Draw it three times with the pipeline for each
//      channel (`colorWriteMask` set to that channel only), passing that channel as `Quad.channel`. Each pass then
//      blends only its channel, which is what the CPU's per-channel blend does.
//   2  subpixel over a translucent target: the three coverages are averaged, as the CPU does, and drawn like grayscale.
//
// The atlas is an r8unorm texture of the engine's atlas size (bytes wide). Quads are integer-placed, so `textureLoad`
// reads the exact atlas bytes with no filtering.

struct Quad {
    // The quad's top-left pixel in the target, and its size in pixels: x, y, w, h.
    dest: vec4<f32>,
    // The top-left byte of the quad in the atlas: x, y. Subpixel quads read three bytes per pixel from x.
    atlas: vec4<f32>,
    // The text colour, straight (not premultiplied), 0 to 1.
    color: vec4<f32>,
    // The clip: x, y, w, h. The whole target when there is none.
    clip: vec4<f32>,
    // The target size: w, h; then the mode (0, 1 or 2) and the channel for mode 1 (0 red, 1 green, 2 blue).
    target_mode: vec4<f32>,
}

@group(0) @binding(0) var<uniform> quad: Quad;
@group(0) @binding(1) var atlas: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // The part of the quad inside its clip and the target, as a quad.
    let x0 = max(max(quad.dest.x, quad.clip.x), 0.0);
    let y0 = max(max(quad.dest.y, quad.clip.y), 0.0);
    let x1 = min(min(quad.dest.x + quad.dest.z, quad.clip.x + quad.clip.z), quad.target_mode.x);
    let y1 = min(min(quad.dest.y + quad.dest.w, quad.clip.y + quad.clip.w), quad.target_mode.y);
    var corners = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 1.0));
    let c = corners[index];
    let p = vec2<f32>(mix(x0, x1, c.x), mix(y0, y1, c.y));
    let ndc = vec2<f32>(p.x / quad.target_mode.x * 2.0 - 1.0, 1.0 - p.y / quad.target_mode.y * 2.0);
    var out: VertexOut;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    // The target pixel, and where it is in the quad.
    let p = floor(frag.xy);
    let local = p - quad.dest.xy;
    let mode = i32(quad.target_mode.z);
    let col = i32(local.x);
    let row = i32(local.y);
    let ax = i32(quad.atlas.x);
    let ay = i32(quad.atlas.y);

    var cov = vec3<f32>(0.0);
    if (mode == 0 || mode == 2) {
        let g = textureLoad(atlas, vec2<i32>(ax + col, ay + row), 0).r;
        cov = vec3<f32>(g);
    } else {
        let base = ax + 3 * col;
        cov = vec3<f32>(
            textureLoad(atlas, vec2<i32>(base, ay + row), 0).r,
            textureLoad(atlas, vec2<i32>(base + 1, ay + row), 0).r,
            textureLoad(atlas, vec2<i32>(base + 2, ay + row), 0).r,
        );
    }

    var a = quad.color.a * cov.x;
    if (mode == 1) {
        a = quad.color.a * cov[i32(quad.target_mode.w)];
    } else if (mode == 2) {
        a = quad.color.a * (cov.x + cov.y + cov.z) / 3.0;
    }
    // Premultiplied colour and alpha for "over". In mode 1 only the masked channel is written.
    return vec4<f32>(quad.color.rgb * a, a);
}
