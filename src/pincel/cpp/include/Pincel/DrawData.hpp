#pragma once
#ifndef PINCEL_DRAW_DATA
#define PINCEL_DRAW_DATA

#include <array>
#include <cstddef>
#include <cstdint>
#include <vector>

namespace Pincel {

struct DrawRect {
	std::int32_t x = 0;
	std::int32_t y = 0;
	std::int32_t width = 0;
	std::int32_t height = 0;
	bool operator==(const DrawRect&) const = default;
};

/// Straight-alpha color with RGB channels normalized to 0..1.
struct DrawColor {
	float r = 0;
	float g = 0;
	float b = 0;
	float a = 0;
	bool operator==(const DrawColor&) const = default;
};

struct DrawVertex {
	float x = 0;
	float y = 0;
	float u = 0;
	float v = 0;
	DrawColor color;
};

enum class DrawCommandKind : std::uint8_t {
	Box,
	Image,
	Glyph,
	SubpixelGlyph, // Per-channel coverage: the vertex UVs are atlas bytes and pixels, not normalized.
};

struct DrawCommand {
	DrawCommandKind kind = DrawCommandKind::Box;
	DrawRect rect;
	DrawRect clip; // Canvas pixels, origin at the top-left.
	bool hasClip = false;
	std::size_t firstIndex = 0;
	std::size_t indexCount = 0;
	std::uint64_t imageId = 0;
	std::int32_t radius = 0; // The largest of `radii`, for a renderer that draws one radius for every corner.
	std::array<std::int32_t, 4> radii{}; // top-left, top-right, bottom-right, bottom-left
	std::array<std::int32_t, 4> border{}; // top, right, bottom, left
	DrawColor borderColor;
	std::uint8_t imageFilter = 0; // 0 smooth, 1 nearest
	// A Box with a gradient: the quad's vertex colors already hold it (so a renderer that multiplies the fill by the
	// vertex color needs nothing more), and these say what it is for a renderer that wants to draw it another way.
	bool hasGradient = false;
	DrawColor gradientFrom, gradientTo;
	float gradientAngle = 180.0f; // CSS's: 0 runs bottom to top, 90 left to right, 180 top to bottom.
};

struct ImageTextureView {
	std::uint64_t id = 0; // Stable for these pixels; use as the GPU texture-cache key.
	std::uint32_t width = 0;
	std::uint32_t height = 0;
	const std::uint8_t* pixels = nullptr; // Straight-alpha RGBA8, tightly packed, row 0 at the top.
	std::size_t byteCount = 0;
};

struct FontAtlasView {
	std::uint32_t width = 0;
	std::uint32_t height = 0;
	const std::uint8_t* pixels = nullptr;
	std::uint64_t version = 0; // Changes when glyph pixels are added or the atlas grows.
	// Upload the full atlas whenever version changes unless every prior BuildDrawData() frame was consumed.
	std::uint32_t dirtyX = 0;
	std::uint32_t dirtyY = 0;
	std::uint32_t dirtyWidth = 0;
	std::uint32_t dirtyHeight = 0;
};

/// Vertex/index data plus borrowed source textures for a custom renderer. Coordinates and clip rectangles are in physical pixels (the canvas size, with the display scale already applied), with
/// the origin at top-left; glyph atlas UVs are normalized from the atlas's top-left.
/// Commands are in paint order and must not be reordered across overlapping elements.
/// Image and atlas pixels remain valid until the next Canvas draw or the Canvas is destroyed. Consumers own texture
/// creation/uploads, clip/scissor setup, and drawing. Vertex and texture colors are straight-alpha; premultiply shader
/// output and use ONE / ONE_MINUS_SRC_ALPHA blending when compositing. Cache image textures by `ImageTextureView::id`
/// and refresh the font texture when `FontAtlasView::version` changes; upload the whole atlas unless every intervening
/// BuildDrawData() frame was consumed.
struct DrawData {
	std::uint32_t width = 0;  // Physical pixels, like everything below.
	std::uint32_t height = 0;
	/// The display scale the commands were made at. Informational: coordinates, radii, borders and clips are already
	/// in physical pixels, so draw them as they are. Use it for anything of your own that should match the UI's size.
	float scale = 1.0f;
	DrawColor background;
	std::vector<DrawVertex> vertices;
	std::vector<std::uint32_t> indices;
	std::vector<DrawCommand> commands;
	std::vector<ImageTextureView> images;
	FontAtlasView fontAtlas;
};

} // namespace Pincel

#endif
