#include <Pincel/Canvas.hpp>
#include <algorithm>
#include <cmath>
#include <limits>
#include <unordered_map>
#include <stdexcept>

namespace Pincel {

namespace {

DrawColor ConvertColor(PincelColor color) {
	return {
		static_cast<float>(color.r) / 255.0f,
		static_cast<float>(color.g) / 255.0f,
		static_cast<float>(color.b) / 255.0f,
		color.a
	};
}

DrawRect ConvertRect(PincelRect rect) {
	return {rect.x, rect.y, rect.w, rect.h};
}

// A quad whose corners can have different colors, in the order top-left, top-right, bottom-right, bottom-left. The
// GPU blends between them, which is exactly a linear gradient, so a Box with a gradient needs no shader of its own.
void AddQuad(DrawData& data, DrawCommand& command,
	float x, float y, float width, float height,
	float u0, float v0, float u1, float v1, const DrawColor (&colors)[4]) {
	const auto base = static_cast<std::uint32_t>(data.vertices.size());
	if (command.indexCount == 0) command.firstIndex = data.indices.size();
	data.vertices.insert(data.vertices.end(), {
		{x,          y,           u0, v0, colors[0]},
		{x + width,  y,           u1, v0, colors[1]},
		{x + width,  y + height,  u1, v1, colors[2]},
		{x,          y + height,  u0, v1, colors[3]},
	});
	data.indices.insert(data.indices.end(), {
		base, base + 1, base + 2,
		base + 2, base + 3, base,
	});
	command.indexCount += 6;
}

void AddQuad(DrawData& data, DrawCommand& command,
	float x, float y, float width, float height,
	float u0, float v0, float u1, float v1, DrawColor color) {
	const DrawColor colors[4] = {color, color, color, color};
	AddQuad(data, command, x, y, width, height, u0, v0, u1, v1, colors);
}

// The color of a gradient at one point of a box (px, py from the box's top-left), as a vertex color. The mix is of
// premultiplied colors, so fading from a transparent color doesn't pass through gray.
DrawColor GradientAt(const PincelDrawCmdBox& box, float px, float py) {
	const float w = static_cast<float>(box.rect.w), h = static_cast<float>(box.rect.h);
	const float radians = box.gradient_angle * 3.14159265358979f / 180.0f;
	const float dx = std::sin(radians), dy = -std::cos(radians);
	const float length = std::fabs(w * dx) + std::fabs(h * dy);
	float t = length > 0.0f ? ((px - w / 2.0f) * dx + (py - h / 2.0f) * dy) / length + 0.5f : 0.0f;
	t = std::min(1.0f, std::max(0.0f, t));
	const DrawColor from = ConvertColor(box.gradient_from), to = ConvertColor(box.gradient_to);
	const float a = from.a + (to.a - from.a) * t;
	if (a <= 0.0f) return {0, 0, 0, 0};
	auto mix = [&](float f, float g) { return (f * from.a + (g * to.a - f * from.a) * t) / a; };
	return {mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b), a};
}

DrawCommand NewCommand(DrawCommandKind kind, bool hasClip, PincelRect clip) {
	DrawCommand command;
	command.kind = kind;
	command.hasClip = hasClip != 0;
	if (command.hasClip) command.clip = ConvertRect(clip);
	return command;
}

void AddGlyphRange(DrawData& data, const PincelDrawCmdList& frame, std::size_t start, std::size_t count,
	DrawColor color, bool hasClip, PincelRect clip) {
	if (count == 0) return;
	if (start > frame.glyph_count || count > frame.glyph_count - start || frame.glyphs == nullptr) {
		throw std::runtime_error("Pincel returned an invalid glyph range.");
	}
	if (!frame.font_atlas.data || frame.font_atlas.width == 0 || frame.font_atlas.height == 0) {
		throw std::runtime_error("Pincel returned glyphs without a font atlas.");
	}
	// A run of quads with the same kind of coverage is one command, so a line of text is one draw.
	const auto finish = [&data](DrawCommand& run) {
		run.indexCount = data.indices.size() - run.firstIndex;
		if (run.indexCount != 0) data.commands.push_back(run);
	};
	const float atlasWidth = static_cast<float>(frame.font_atlas.width);
	const float atlasHeight = static_cast<float>(frame.font_atlas.height);
	DrawCommand command = NewCommand(DrawCommandKind::Glyph, hasClip, clip);
	command.firstIndex = data.indices.size();
	for (std::size_t i = start; i < start + count; ++i) {
		const PincelGlyphQuad& glyph = frame.glyphs[i];
		if (glyph.w <= 0 || glyph.h <= 0) continue;
		// Subpixel glyphs keep three bytes per pixel in the atlas, so their rect is three times as wide in bytes.
		const bool subpixel = (glyph.flags & PINCEL_GLYPH_SUBPIXEL) != 0;
		const std::uint64_t atlasSpan = subpixel ? 3ull * glyph.atlas_width : glyph.atlas_width;
		if (static_cast<std::uint64_t>(glyph.atlas_x) + atlasSpan > frame.font_atlas.width
			|| static_cast<std::uint64_t>(glyph.atlas_y) + glyph.atlas_height > frame.font_atlas.height) {
			throw std::runtime_error("Pincel returned a glyph outside its font atlas.");
		}
		const DrawCommandKind kind = subpixel ? DrawCommandKind::SubpixelGlyph : DrawCommandKind::Glyph;
		if (kind != command.kind) {
			finish(command);
			command = NewCommand(kind, hasClip, clip);
			command.firstIndex = data.indices.size();
		}
		if (subpixel) {
			// The subpixel shader reads the atlas texel by texel, so its coordinates stay in bytes and pixels.
			AddQuad(data, command, static_cast<float>(glyph.x), static_cast<float>(glyph.y),
				static_cast<float>(glyph.w), static_cast<float>(glyph.h),
				static_cast<float>(glyph.atlas_x), static_cast<float>(glyph.atlas_y),
				static_cast<float>(glyph.atlas_x + atlasSpan), static_cast<float>(glyph.atlas_y + glyph.atlas_height),
				color);
			continue;
		}
		AddQuad(data, command, static_cast<float>(glyph.x), static_cast<float>(glyph.y),
			static_cast<float>(glyph.w), static_cast<float>(glyph.h),
			static_cast<float>(glyph.atlas_x) / atlasWidth,
			static_cast<float>(glyph.atlas_y) / atlasHeight,
			static_cast<float>(glyph.atlas_x + glyph.atlas_width) / atlasWidth,
			static_cast<float>(glyph.atlas_y + glyph.atlas_height) / atlasHeight,
			color);
	}
	finish(command);
}

} // namespace

Canvas::Canvas() : handle(pincel_canvas_new()) {}
Canvas::~Canvas() { pincel_canvas_free(handle); }

Element Canvas::Root() { return Element(pincel_canvas_root(handle)); }

void Canvas::SetBackground(Color color) {
	pincel_canvas_set_background(handle, PincelColor{color.r, color.g, color.b, color.a});
}

void Canvas::SetForeground(Color color) {
	pincel_canvas_set_foreground(handle, PincelColor{color.r, color.g, color.b, color.a});
}

void Canvas::SetTextShadow(Color color, int dx, int dy) {
	pincel_canvas_set_text_shadow(handle, PincelColor{color.r, color.g, color.b, color.a}, dx, dy);
}

void Canvas::SetTime(double seconds) { pincel_canvas_set_time(handle, seconds); }
bool Canvas::IsAnimating() const { return pincel_canvas_is_animating(handle); }

std::optional<Element> Canvas::Find(const std::string& id) const {
	PincelElement found = pincel_canvas_find(handle, id.c_str());
	if (found == 0) return std::nullopt;
	return Element(found);
}

bool Canvas::LoadFrom(const std::string& path) {
	return pincel_canvas_load_xml_file(handle, path.c_str());
}

bool Canvas::LoadFromString(const std::string& xml, const std::string& baseDir) {
	return pincel_canvas_load_xml(handle, reinterpret_cast<const std::uint8_t*>(xml.data()), xml.size(),
		baseDir.empty() ? nullptr : baseDir.c_str());
}

std::optional<Canvas::Event> Canvas::PollEvent() {
	char name[256];
	char element[256];
	if (!pincel_canvas_take_event(handle, name, sizeof(name), element, sizeof(element))) return std::nullopt;
	return Event{ name, element };
}

void Canvas::SetBreakpoints(std::uint32_t compactBelow, std::uint32_t expandedFrom) {
	pincel_canvas_set_breakpoints(handle, compactBelow, expandedFrom);
}

void Canvas::SetDefaultLayout(const std::string& path) { pincel_canvas_set_default_layout(handle, path.c_str()); }
bool Canvas::LoadDefault() { return pincel_canvas_load_default_layout(handle); }

bool Canvas::SetVariable(const std::string& name, const std::string& value) { return pincel_canvas_set_variable(handle, name.c_str(), value.c_str()); }
bool Canvas::ClearVariable(const std::string& name) { return pincel_canvas_clear_variable(handle, name.c_str()); }
bool Canvas::SetVariant(const std::string& variant) { return pincel_canvas_set_variant(handle, variant.c_str()); }
bool Canvas::Reload() { return pincel_canvas_reload(handle); }

void Canvas::SetSize(std::uint32_t width, std::uint32_t height) {
	pincel_canvas_set_size(handle, width, height);
}

Cursor Canvas::GetCursor() const { return static_cast<Cursor>(pincel_canvas_get_cursor(handle)); }
void Canvas::SetShortcutStyle(ShortcutStyle style) { pincel_canvas_set_shortcut_style(handle, static_cast<std::uint8_t>(style)); }

void Canvas::SetScale(float scale) { pincel_canvas_set_scale(handle, scale); }
void Canvas::SetSnapScale(bool snap) { pincel_canvas_set_snap_scale(handle, snap); }
void Canvas::SetSubpixelText(bool subpixel) { pincel_canvas_set_subpixel_text(handle, subpixel); }
float Canvas::GetScale() const { return pincel_canvas_get_scale(handle); }

Canvas::LogicalSize Canvas::GetLogicalSize() const {
	LogicalSize size;
	pincel_canvas_get_logical_size(handle, &size.width, &size.height);
	return size;
}

// These match the C structs field for field, so the arrays can be handed over without copying.
static_assert(sizeof(KeyEvent) == sizeof(PincelKeyEvent));
static_assert(sizeof(char32_t) == sizeof(std::uint32_t));

void Canvas::SetInput(const MouseInput& mouse, const KeyboardInput& keyboard) {
	PincelMouseInput m{mouse.x, mouse.y, mouse.buttons, mouse.scrollX, mouse.scrollY};
	PincelKeyboardInput k{
		reinterpret_cast<const PincelKeyEvent*>(keyboard.events.data()), keyboard.events.size(),
		reinterpret_cast<const std::uint32_t*>(keyboard.text.data()), keyboard.text.size(),
		keyboard.modifiers
	};
	pincel_canvas_set_input(handle, &m, &k);
}

bool Canvas::WantsKeyboard() const { return pincel_canvas_wants_keyboard(handle); }
bool Canvas::WantsMouse() const { return pincel_canvas_wants_mouse(handle); }

Canvas::WheelUse Canvas::WheelConsumed() const {
	std::uint8_t used = pincel_canvas_wheel_consumed(handle);
	return {(used & 1) != 0, (used & 2) != 0};
}

void Canvas::SetClipboard(std::function<std::string()> get, std::function<void(const std::string&)> set) {
	clipboardGet = std::move(get);
	clipboardSet = std::move(set);
	if (!clipboardGet && !clipboardSet) {
		pincel_canvas_set_clipboard(handle, nullptr, nullptr, nullptr);
		return;
	}
	pincel_canvas_set_clipboard(handle,
		clipboardGet ? +[](void* user) -> const char* {
			Canvas* canvas = static_cast<Canvas*>(user);
			canvas->clipboardText = canvas->clipboardGet();
			return canvas->clipboardText.c_str();
		} : nullptr,
		clipboardSet ? +[](void* user, const char* text) {
			static_cast<Canvas*>(user)->clipboardSet(text);
		} : nullptr,
		this);
}

float Canvas::GetScroll() const { return pincel_canvas_get_scroll(handle); }
void Canvas::SetScroll(float y) { pincel_canvas_set_scroll(handle, y); }
void Canvas::SetScrollStep(float pixels) { pincel_canvas_set_scroll_step(handle, pixels); }
void Canvas::SetSmoothScroll(bool enabled, float seconds) { pincel_canvas_set_smooth_scroll(handle, enabled, seconds); }
std::int32_t Canvas::ContentHeight() const { return pincel_canvas_content_height(handle); }

Texture* Canvas::Draw() {
	PincelTexture t = pincel_canvas_draw(handle);
	texture.width = t.width;
	texture.height = t.height;
	texture.data = t.data;
	texture.version = t.version;
	texture.dirty = { t.dirty_x, t.dirty_y, t.dirty_width, t.dirty_height };
	return &texture;
}

PincelDrawCmdList Canvas::DrawCommands() {
	return pincel_canvas_draw_commands(handle);
}

DrawData Canvas::BuildDrawData() {
	const PincelDrawCmdList frame = pincel_canvas_draw_commands(handle);
	if (frame.count != 0 && frame.commands == nullptr) {
		throw std::runtime_error("Pincel returned a null draw-command array.");
	}
	if ((frame.font_atlas.width != 0 || frame.font_atlas.height != 0) && frame.font_atlas.data == nullptr) {
		throw std::runtime_error("Pincel returned a null font atlas.");
	}
	DrawData data;
	data.width = frame.width;
	data.height = frame.height;
	data.scale = frame.scale;
	data.background = ConvertColor(frame.background);
	data.fontAtlas = {
		frame.font_atlas.width,
		frame.font_atlas.height,
		frame.font_atlas.data,
		frame.font_atlas.version,
		frame.font_atlas.dirty_x,
		frame.font_atlas.dirty_y,
		frame.font_atlas.dirty_width,
		frame.font_atlas.dirty_height,
	};
	data.commands.reserve(frame.count);
	data.vertices.reserve(frame.count * 4);
	data.indices.reserve(frame.count * 6);

	std::unordered_map<std::uint64_t, std::size_t> imageIndices;
	for (std::size_t i = 0; i < frame.count; ++i) {
		const PincelDrawCmd& source = frame.commands[i];
		switch (source.kind) {
			case PINCEL_DRAW_CMD_BOX: {
				const PincelDrawCmdBox& box = source.payload.box_cmd;
				DrawCommand command = NewCommand(DrawCommandKind::Box, box.has_clip, box.clip);
				command.rect = ConvertRect(box.rect);
				command.radius = box.radius;
				command.radii = {box.radii[0], box.radii[1], box.radii[2], box.radii[3]};
				command.border = {box.border[0], box.border[1], box.border[2], box.border[3]};
				command.borderColor = ConvertColor(box.border_color);
				if (box.has_gradient) {
					// The gradient's ends are at the corners; the GPU's interpolation fills in between.
					const float w = static_cast<float>(box.rect.w), h = static_cast<float>(box.rect.h);
					const DrawColor corners[4] = {GradientAt(box, 0, 0), GradientAt(box, w, 0), GradientAt(box, w, h), GradientAt(box, 0, h)};
					command.hasGradient = true;
					command.gradientFrom = ConvertColor(box.gradient_from);
					command.gradientTo = ConvertColor(box.gradient_to);
					command.gradientAngle = box.gradient_angle;
					AddQuad(data, command, static_cast<float>(box.rect.x), static_cast<float>(box.rect.y), w, h, 0, 0, 1, 1, corners);
				} else {
					AddQuad(data, command, static_cast<float>(box.rect.x), static_cast<float>(box.rect.y),
						static_cast<float>(box.rect.w), static_cast<float>(box.rect.h), 0, 0, 1, 1,
						ConvertColor(box.background));
				}
				data.commands.push_back(command);
				break;
			}
			case PINCEL_DRAW_CMD_TEXT: {
				const PincelDrawCmdText& text = source.payload.text_cmd;
				if (text.has_shadow) {
					DrawColor shadowColor = ConvertColor(text.shadow.color);
					shadowColor.a *= text.color.a;
					AddGlyphRange(data, frame, text.shadow_glyph_start, text.shadow_glyph_count,
						shadowColor, text.has_clip, text.clip);
				}
				AddGlyphRange(data, frame, text.glyph_start, text.glyph_count, ConvertColor(text.color),
					text.has_clip, text.clip);
				break;
			}
			case PINCEL_DRAW_CMD_IMAGE: {
				const PincelDrawCmdImage& image = source.payload.image_cmd;
				if (image.image_id == 0 || image.image_data == nullptr || image.image_width == 0
					|| image.image_height == 0 || image.filter > 1
					|| image.image_width > std::numeric_limits<std::size_t>::max() / 4 / image.image_height
					|| image.image_len != static_cast<std::size_t>(image.image_width) * image.image_height * 4) {
					throw std::runtime_error("Pincel returned an invalid image view.");
				}
				DrawCommand command = NewCommand(DrawCommandKind::Image, image.has_clip, image.clip);
				command.rect = ConvertRect(image.rect);
				command.imageId = image.image_id;
				command.radius = image.radius;
				command.radii = {image.radii[0], image.radii[1], image.radii[2], image.radii[3]};
				command.imageFilter = image.filter;
				// The vertex color tints the texture, so its alpha is the image's opacity.
				AddQuad(data, command, static_cast<float>(image.rect.x), static_cast<float>(image.rect.y),
					static_cast<float>(image.rect.w), static_cast<float>(image.rect.h), 0, 0, 1, 1,
					{1, 1, 1, std::min(1.0f, std::max(0.0f, image.opacity))});
				data.commands.push_back(command);
				if (!imageIndices.contains(image.image_id)) {
					imageIndices.emplace(image.image_id, data.images.size());
					data.images.push_back({
						image.image_id,
						image.image_width,
						image.image_height,
						image.image_data,
						image.image_len,
					});
				}
				break;
			}
			default:
				throw std::runtime_error("Pincel returned an unknown draw-command kind.");
		}
	}
	return data;
}

} // namespace Pincel
