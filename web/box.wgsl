// A rounded box, drawn the way Pincel's CPU rasterizer draws it: the rule in raster.rs ('box_coverage'). One draw per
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
