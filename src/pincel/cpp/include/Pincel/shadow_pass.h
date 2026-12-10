#pragma once
// The shadow pass record: one box shadow of the pinned parts, as the Rust core hands it to a host that draws shadows itself
// (src/pincel/rust/src/canvas.rs, `shadow_pass_list`). A host that presents tiles draws these between the tiles and the
// pinned picture. The layout is part of the interface: a Rust test (`shadow_record_layout_is_pinned`) checks it, and the
// static_asserts below check the C++ side. Change it only with both.
//
// Each record is 24 floats (96 bytes), in six groups of four:
//   [0..4)   area: x, y, w, h. The pixels the shadow can reach, in canvas pixels (the blur included). Draw a quad over this.
//   [4..8)   shape: x, y, w, h. The rounded box the shadow is the blur of, offset and grown by the spread.
//   [8..12)  radii: top-left, top-right, bottom-right, bottom-left. Already grown by the spread and clamped to half the
//            shorter side of the shape.
//   [12]     blur: the blur radius in pixels; the Gaussian's sigma is blur / 2.
//   [13..16) unused, zero.
//   [16..20) colour: r, g, b, a. Every component is 0 to 1, `a` included.
//   [20..24) clip: x, y, w, h. Pixels outside it are not drawn. It is the area itself when there is no clip.
//
// The coverage of a pixel is 0.5 * erfc(d / (sigma * sqrt(2))), where d is the signed distance from the pixel centre to the
// rounded shape (negative inside). The colour is blended "over" with that coverage as its alpha.
#include <cstddef>

namespace Pincel {

struct ShadowRecord {
    float area[4];
    float shape[4];
    float radii[4];
    float blur;
    float unused[3];
    float color[4];
    float clip[4];
};

static_assert(sizeof(ShadowRecord) == 24 * sizeof(float), "a shadow record is 24 floats");
static_assert(offsetof(ShadowRecord, blur) == 12 * sizeof(float), "blur is float 12");
static_assert(offsetof(ShadowRecord, color) == 16 * sizeof(float), "colour is floats 16..20");
static_assert(offsetof(ShadowRecord, clip) == 20 * sizeof(float), "clip is floats 20..24");

}  // namespace Pincel
