# Image port: decisions

Status: decided. The WebGPU rasterizer is written in Pincel. Volcano Client is read only, as the reference for the Vulkan image path; it is not edited.

## Decisions

1. **One GPU texture per image.** The cache key is `ImageTextureView::id` (and `DrawCommand::imageId`), which the
   engine changes whenever an `Image` is made. Same pixels with a new id are a new texture; that is accepted.

2. **A byte budget, not a count.** The host keeps image textures under a budget of bytes (width × height × 4 per
   texture, plus mip levels if a host adds them). The budget is a host constant, so it is visible in the host's code
   and does not change with the number of images on a page. A count limit was rejected because it does not bound VRAM:
   a few large images can use more memory than many small ones, and the reason for the cap is to avoid taking VRAM
   that other passes and mods use.

3. **Eviction.** When an upload would exceed the budget, evict least-recently-used textures whose ids are not in the
   current frame's `DrawData::images`. If the textures still needed this frame exceed the budget, let the budget be
   exceeded for that frame and log it once; do not drop images that are being drawn.

4. **No pointers into growing containers across frames.** Store ids, never `ImageTextureView*` or references into
   `DrawData::images`, because that vector can reallocate. Look each id up again every frame. Pixel pointers are valid
   only until the next Canvas draw (per `DrawData.hpp`), so upload during the frame that receives them.

5. **Filters.** `imageFilter` 0 (smooth) uses the linear sampler, 1 (nearest) uses the nearest sampler. Each texture
   gets both or the sampler is chosen per draw; either is fine.

## Phases

1. Contract: exists (`DrawData.hpp`: `ImageTextureView`, `DrawCommand` with `kind == Image`). No change.
2. Engine reference: golden scenes for images (smooth enlarged and shrunk, pixel-art enlarged, rounded with
   opacity, inside a clip). Add to `tests/golden.rs` with blessed PNGs.
3. Read the Vulkan image path in Volcano (`PincelRasterizer.cpp`, `PincelRasterizerVulkan.hpp`) as the reference for the
   WebGPU design: the id-keyed cache, the upload path, the two samplers, and how radii, opacity and clip reach the shader.
   Volcano's descriptor cap is a Magma constraint and does not carry over; the WebGPU cache uses the byte budget.
4. WebGPU presenter (in `web/pincel.js`; pinned images only so far, the in-flow images are the next step): one `rgba8unorm` texture per id, the byte-budget eviction rule, an image pass
   between the shadow pass and the pinned picture. Compared against the phase 2 PNGs on the phone.
5. Web loader: decode with `createImageBitmap`, read RGBA8, call `pincel_web_image`.

## Tests required for the WebGPU host

- Budget: uploading past the budget evicts only textures not used this frame.
- Budget: textures used this frame are never evicted, even over budget.
- Stale ids: an id that is no longer drawn is freed only when the budget needs the room, least recently used first.
- Growth: a frame with more images than the previous one does not read freed pixels.
