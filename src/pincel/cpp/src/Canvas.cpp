#include <Pincel/Canvas.hpp>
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

void AddQuad(DrawData& data, DrawCommand& command,
	float x, float y, float width, float height,
	float u0, float v0, float u1, float v1, DrawColor color) {
	const auto base = static_cast<std::uint32_t>(data.vertices.size());
	if (command.indexCount == 0) command.firstIndex = data.indices.size();
	data.vertices.insert(data.vertices.end(), {
		{x,          y,           u0, v0, color},
		{x + width,  y,           u1, v0, color},
		{x + width,  y + height,  u1, v1, color},
		{x,          y + height,  u0, v1, color},
	});
	data.indices.insert(data.indices.end(), {
		base, base + 1, base + 2,
		base + 2, base + 3, base,
	});
	command.indexCount += 6;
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
	DrawCommand command = NewCommand(DrawCommandKind::Glyph, hasClip, clip);
	command.firstIndex = data.indices.size();
	for (std::size_t i = start; i < start + count; ++i) {
		const PincelGlyphQuad& glyph = frame.glyphs[i];
		if (glyph.w <= 0 || glyph.h <= 0) continue;
		if (static_cast<std::uint64_t>(glyph.atlas_x) + glyph.atlas_width > frame.font_atlas.width
			|| static_cast<std::uint64_t>(glyph.atlas_y) + glyph.atlas_height > frame.font_atlas.height) {
			throw std::runtime_error("Pincel returned a glyph outside its font atlas.");
		}
		const float atlasWidth = static_cast<float>(frame.font_atlas.width);
		const float atlasHeight = static_cast<float>(frame.font_atlas.height);
		AddQuad(data, command, static_cast<float>(glyph.x), static_cast<float>(glyph.y),
			static_cast<float>(glyph.w), static_cast<float>(glyph.h),
			static_cast<float>(glyph.atlas_x) / atlasWidth,
			static_cast<float>(glyph.atlas_y) / atlasHeight,
			static_cast<float>(glyph.atlas_x + glyph.atlas_width) / atlasWidth,
			static_cast<float>(glyph.atlas_y + glyph.atlas_height) / atlasHeight,
			color);
	}
	command.indexCount = data.indices.size() - command.firstIndex;
	if (command.indexCount != 0) data.commands.push_back(command);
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

void Canvas::SetSize(std::uint32_t width, std::uint32_t height) {
	pincel_canvas_set_size(handle, width, height);
}

Cursor Canvas::GetCursor() const { return static_cast<Cursor>(pincel_canvas_get_cursor(handle)); }
void Canvas::SetShortcutStyle(ShortcutStyle style) { pincel_canvas_set_shortcut_style(handle, static_cast<std::uint8_t>(style)); }

void Canvas::SetScale(float scale) { pincel_canvas_set_scale(handle, scale); }
void Canvas::SetSnapScale(bool snap) { pincel_canvas_set_snap_scale(handle, snap); }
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
				command.border = {box.border[0], box.border[1], box.border[2], box.border[3]};
				command.borderColor = ConvertColor(box.border_color);
				AddQuad(data, command, static_cast<float>(box.rect.x), static_cast<float>(box.rect.y),
					static_cast<float>(box.rect.w), static_cast<float>(box.rect.h), 0, 0, 1, 1,
					ConvertColor(box.background));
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
				command.imageFilter = image.filter;
				AddQuad(data, command, static_cast<float>(image.rect.x), static_cast<float>(image.rect.y),
					static_cast<float>(image.rect.w), static_cast<float>(image.rect.h), 0, 0, 1, 1,
					{1, 1, 1, 1});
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
