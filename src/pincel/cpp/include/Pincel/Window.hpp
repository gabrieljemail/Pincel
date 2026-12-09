#pragma once
#ifndef PINCEL_WINDOW
#define PINCEL_WINDOW

// The optional managed renderer. Include this header only if you want Pincel to own the window, the OpenGL 3.3
// Compatibility context and the frame loop; otherwise fetch DrawData from Canvas::BuildDrawData() or the texture
// from Canvas::Draw() and render it yourself.
// It is part of the library when PINCEL_BUILD_RENDERER is ON (CMake defines PINCEL_RENDERER for you when it is).

#include <functional>
#include <memory>
#include <string>
#include <cstdint>
#include <unordered_map>
#include "Export.hpp"
#include "Canvas.hpp"
#include "DrawData.hpp"

// <windows.h> defines CreateWindow as a macro for CreateWindowA/W, which would rename Pincel::CreateWindow.
#ifdef CreateWindow
#undef CreateWindow
#endif

// GLFW is the library's own business: only these two names are needed here, so users don't need its headers.
struct GLFWwindow;
struct GLFWvidmode;

namespace Pincel {

inline void DebugLog(const char* msg);
inline void FatalAssert(bool condition, const char* failMsg = "Assertion failed.");

/// Where the last frames' time went, in milliseconds, smoothed over about ten frames. Show it in your UI to find lag.
struct FrameStats {
	double frame = 0;  // Start of one Render() to the start of the next, which is what the screen sees.
	double draw = 0;   // Pincel's layout and draw-data emission.
	double upload = 0; // Sending changed texture and frame data to the GPU.
	double swap = 0;   // glfwSwapBuffers(), which waits for the display when vsync is on.
};

struct WindowOptions {
	std::string title = "Pincel";
	int width = 854;
	int height = 480;
	bool vsync = true;
	/// Whether the mouse wheel eases instead of jumping (a touchpad never does). See Canvas::SetSmoothScroll().
	bool smoothScroll = true;
};

/// A window with an OpenGL 3.3 Compatibility context that draws a Canvas's commands for you. Get one from CreateWindow().
///
/// Run() loops PollEvents() and Render() for you; call them yourself instead to run your own loop.
class PINCEL_API Window {
public:
	Window(const WindowOptions& options);
	virtual ~Window();
	Window(const Window&) = delete;
	Window& operator=(const Window&) = delete;

	/// Creates the native window and the GL context, and loads the GL functions. False, with LastError() set, on failure.
	virtual bool Init();

	/// True once the user has asked to close the window.
	virtual bool ShouldClose() const;

	/// Handles the operating system's events and gives Pincel this frame's input.
	virtual void PollEvents();

	/// Draws the canvas and shows the frame.
	virtual void Render();

	/// Runs the render loop until the window should close. Each frame, after drawing, it calls the frame callback.
	virtual void Run();

	/// What Run() calls once per frame, right after Render(): the place to read what Pincel found out about the
	/// mouse (Element::WasClicked(), IsHovered(), ...) and to change the tree in response. It runs on the thread that
	/// calls Run(). If you write your own loop instead, do the same work between your Render() calls.
	void SetFrameCallback(std::function<void()> callback) { frameCallback = std::move(callback); }

	/// Destroys the window and the GL context. The destructor calls this too.
	virtual void Shutdown();

	/// The canvas this window draws: put your elements on it.
	virtual Canvas* GetCanvas();

	/// The size in physical pixels of the last frame rendered, which is the size of the canvas's texture and of the
	/// mouse's space. Elements are sized in logical pixels instead: see LogicalWidth() and Scale().
	int Width() const { return width; }
	int Height() const { return height; }

	/// The size of the window in logical pixels as of the last frame, which is what the element tree has to fit.
	int LogicalWidth() const { return canvas ? canvas->GetLogicalSize().width : width; }
	int LogicalHeight() const { return canvas ? canvas->GetLogicalSize().height : height; }

	/// Physical pixels per logical pixel, as of the last frame: the display's content scale (2 on Retina, 1.25 at 125%)
	/// times SetUiScale(). Each frame it is given to the canvas, so a window moved to another display follows it.
	float Scale() const { return canvas ? canvas->GetScale() : 1.0f; }

	/// The user's own UI scale on top of the display's, such as a GUI scale setting. 1 by default.
	void SetUiScale(float scale) { uiScale = scale; }

	/// Reports the Control key as Super (Cmd) instead, and not as Control. For trying a Mac's shortcuts on a keyboard
	/// without a Cmd key: with Canvas::SetShortcutStyle(ShortcutStyle::Mac), Ctrl+C then copies the way Cmd+C does on a Mac.
	void SetControlAsSuper(bool remap) { controlAsSuper = remap; }

	/// Rounds the scale down to a whole number, for pixel art and bitmap fonts. See Canvas::SetSnapScale().
	void SetSnapScale(bool snap) { snapScale = snap; }

	/// Subpixel (LCD) text. See Canvas::SetSubpixelText(). The window draws to an opaque framebuffer, so it is safe.
	void SetSubpixelText(bool subpixel) { subpixelText = subpixel; }

	const FrameStats& Stats() const { return stats; }

	const MouseInput& GetMouseInput() const { return mouseInput; }
	const KeyboardInput& GetKeyboardInput() const { return keyboardInput; }

private:
	static constexpr const char* DRAW_VERTEX_SHADER = R"(#version 330 compatibility
layout(location = 0) in vec2 position;
layout(location = 1) in vec2 uv;
layout(location = 2) in vec4 color;
uniform vec2 viewport;
out vec2 fragmentUv;
out vec4 fragmentColor;
void main() {
	vec2 p = vec2(position.x * 2.0 / viewport.x - 1.0, 1.0 - position.y * 2.0 / viewport.y);
	gl_Position = vec4(p, 0.0, 1.0);
	fragmentUv = uv;
	fragmentColor = color;
}
)";

	static constexpr const char* DRAW_FRAGMENT_SHADER = R"(#version 330 compatibility
in vec2 fragmentUv;
in vec4 fragmentColor;
uniform sampler2D image;
uniform vec2 viewport;
uniform vec4 rect;
uniform vec4 borders;
uniform vec4 borderColor;
uniform float radius;
uniform int kind;
layout(location = 0, index = 0) out vec4 outputColor;
// For subpixel text: the per-channel coverage, which the blend uses as its second source.
layout(location = 0, index = 1) out vec4 channelCoverage;

float roundedDistance(vec2 point, vec2 size, float cornerRadius) {
	vec2 q = abs(point - size * 0.5) - (size * 0.5 - vec2(cornerRadius));
	return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - cornerRadius;
}

float coverage(float distance) {
	float antialias = max(fwidth(distance), 0.0001);
	return 1.0 - smoothstep(-antialias, antialias, distance);
}

void main() {
	channelCoverage = vec4(0.0);
	if (kind == 0) {
		vec2 local = vec2(gl_FragCoord.x - rect.x, viewport.y - gl_FragCoord.y - rect.y);
		float outer = coverage(roundedDistance(local, rect.zw, max(radius, 0.0)));
		vec2 inset = vec2(borders.w, borders.x);
		vec2 innerSize = rect.zw - vec2(borders.y + borders.w, borders.x + borders.z);
		float inner = 0.0;
		if (innerSize.x > 0.0 && innerSize.y > 0.0) {
			float insetRadius = max(0.0, radius - max(max(borders.x, borders.y), max(borders.z, borders.w)));
			inner = coverage(roundedDistance(local - inset, innerSize, insetRadius));
		}
		vec4 fillColor = vec4(fragmentColor.rgb * fragmentColor.a, fragmentColor.a);
		vec4 edgeColor = vec4(borderColor.rgb * borderColor.a, borderColor.a);
		outputColor = fillColor * inner + edgeColor * max(outer - inner, 0.0);
	} else if (kind == 1) {
		vec4 sampleColor = texture(image, fragmentUv);
		float mask = radius > 0.0
			? coverage(roundedDistance(vec2(gl_FragCoord.x - rect.x, viewport.y - gl_FragCoord.y - rect.y), rect.zw, radius))
			: 1.0;
		float alpha = sampleColor.a * mask;
		outputColor = vec4(sampleColor.rgb * alpha, alpha);
	} else if (kind == 2) {
		float alpha = texture(image, fragmentUv).r * fragmentColor.a;
		outputColor = vec4(fragmentColor.rgb * alpha, alpha);
	} else {
		// Subpixel text. fragmentUv is in atlas bytes: this pixel's red, green and blue are three bytes next to each
		// other, and the pixel centre sits half a byte past the first of them. Each channel's own coverage is blended
		// as its source, so the result is color * coverage, and the destination's alpha is kept.
		int first = int(floor(fragmentUv.x - 1.5));
		int row = int(floor(fragmentUv.y));
		vec3 coverage = vec3(texelFetch(image, ivec2(first, row), 0).r,
			texelFetch(image, ivec2(first + 1, row), 0).r,
			texelFetch(image, ivec2(first + 2, row), 0).r) * fragmentColor.a;
		outputColor = vec4(fragmentColor.rgb * coverage, 0.0);
		channelCoverage = vec4(coverage, 0.0);
	}
}
)";

	static constexpr const uint16_t IDLE_FPS = 10;

	GLFWwindow* window = nullptr;
	const GLFWvidmode* vmode = nullptr;
	Pincel::Canvas* canvas = nullptr;
	std::uint32_t drawProgram = 0;
	std::int32_t viewportUniform = -1;
	std::int32_t imageUniform = -1;
	std::int32_t rectUniform = -1;
	std::int32_t bordersUniform = -1;
	std::int32_t borderColorUniform = -1;
	std::int32_t radiusUniform = -1;
	std::int32_t kindUniform = -1;
	std::uint32_t vao = 0;
	std::uint32_t vertexBuffer = 0;
	std::uint32_t indexBuffer = 0;
	std::uint32_t fontAtlasTexture = 0;
	std::uint64_t fontAtlasVersion = 0;
	std::uint32_t fontAtlasWidth = 0;
	std::uint32_t fontAtlasHeight = 0;
	struct CachedImage {
		std::uint32_t texture = 0;
		std::uint32_t width = 0;
		std::uint32_t height = 0;
	};
	std::unordered_map<std::uint64_t, CachedImage> imageTextures;
	/// Whether this window holds a reference to GLFW, which the last window to shut down terminates.
	bool glfwStarted = false;
	/// Window title.
	std::string title;
	/// Window/texture width.
	int width;
	/// Window/texture height.
	int height;
	float uiScale = 1.0f;
	bool snapScale = false;
	bool subpixelText = false;
	bool controlAsSuper = false;
	bool smoothScroll = true;
	/// GLFW's standard cursors by Cursor value, made when first needed (GLFWcursor*, kept opaque like the window), and which
	/// is showing now so the window is only told when it changes.
	void* cursors[14] = {};
	int appliedCursor = -1;
	void ApplyCursor(Cursor cursor);
	/// VSync: Waits for display refresh cycles to present, limiting FPS to the monitor's refresh rate.
	bool vsync = true;
	/// The target FPS. This is always the refresh rate when VSync is on.
	uint16_t targetFPS = 60;
	uint16_t eTargetFPS = targetFPS; // This is what's actually used. It is set to IDLE_FPS when unfocused.
	/// Whether or not the window is focused or the mouse is inside it.
	/// When this is true, we should run at `targetFPS`.
	/// When this is false, we should run at `IDLE_FPS`.
	bool focused = false;
	/// Mouse and keyboard input data.
	Pincel::MouseInput mouseInput;
	Pincel::KeyboardInput keyboardInput;
	FrameStats stats;
	std::function<void()> frameCallback;
	double lastFrameStart = 0.0;
};

/// Makes a window, ready to draw on. Returns null, and sets LastError(), if it can't.
/// Pincel::Init() must have been called first.
PINCEL_API std::unique_ptr<Window> CreateWindow(const WindowOptions& options = {});

} // namespace Pincel

#endif
