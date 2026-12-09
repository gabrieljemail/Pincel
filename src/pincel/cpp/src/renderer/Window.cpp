#include <iostream>
#include <chrono>
#include <algorithm>
#include <cstdlib>
#include <limits>
#include <thread>
#include <unordered_set>
#include <vector>
// glad loads the GL functions, so GLFW must not include the system's GL header.
#define GLFW_INCLUDE_NONE
#include <glad.h>
#include <GLFW/glfw3.h>
#include <Pincel/Window.hpp>
#include <Pincel/Pincel.hpp>

namespace Pincel {

namespace {

/// How many windows are using GLFW, so the last one to close is the one that terminates it.
int glfwUsers = 0;

/// Translates GLFW's key codes to Pincel's.
Key ToPincelKey(int key) {
	if (key >= GLFW_KEY_A && key <= GLFW_KEY_Z) return static_cast<Key>(static_cast<int>(Key::A) + (key - GLFW_KEY_A));
	switch (key) {
		case GLFW_KEY_BACKSPACE: return Key::Backspace;
		case GLFW_KEY_DELETE: return Key::Delete;
		case GLFW_KEY_ENTER: case GLFW_KEY_KP_ENTER: return Key::Enter;
		case GLFW_KEY_TAB: return Key::Tab;
		case GLFW_KEY_ESCAPE: return Key::Escape;
		case GLFW_KEY_LEFT: return Key::Left;
		case GLFW_KEY_RIGHT: return Key::Right;
		case GLFW_KEY_UP: return Key::Up;
		case GLFW_KEY_DOWN: return Key::Down;
		case GLFW_KEY_HOME: return Key::Home;
		case GLFW_KEY_END: return Key::End;
		case GLFW_KEY_PAGE_UP: return Key::PageUp;
		case GLFW_KEY_PAGE_DOWN: return Key::PageDown;
		case GLFW_KEY_SPACE: return Key::Space;
		default: return Key::Unknown;
	}
}

/// Prints a shader's or program's info log. `object` is the shader or program.
void PrintLog(const char* what, GLuint object, bool isProgram) {
	GLint length = 0;
	if (isProgram) glGetProgramiv(object, GL_INFO_LOG_LENGTH, &length);
	else glGetShaderiv(object, GL_INFO_LOG_LENGTH, &length);
	std::vector<GLchar> log(length > 1 ? length : 1, '\0');
	if (isProgram) glGetProgramInfoLog(object, static_cast<GLsizei>(log.size()), nullptr, log.data());
	else glGetShaderInfoLog(object, static_cast<GLsizei>(log.size()), nullptr, log.data());
	std::cerr << "[ERROR] Pincel: " << what << ":\n" << log.data() << std::endl;
}

/// Compiles one shader stage. 0 on failure, with the log printed.
GLuint CompileShader(GLenum type, const char* source, const char* what) {
	GLuint shader = glCreateShader(type);
	glShaderSource(shader, 1, &source, nullptr);
	DebugLog(what);
	glCompileShader(shader);
	GLint success = 0;
	glGetShaderiv(shader, GL_COMPILE_STATUS, &success);
	if (!success) {
		PrintLog("Shader compilation error", shader, false);
		glDeleteShader(shader);
		return 0;
	}
	return shader;
}

bool SameClip(const DrawCommand& a, const DrawCommand& b) {
	return a.hasClip == b.hasClip && (!a.hasClip || a.clip == b.clip);
}

bool CanBatch(const DrawCommand& a, const DrawCommand& b) {
	if (a.kind != b.kind || !SameClip(a, b)) return false;
	switch (a.kind) {
		case DrawCommandKind::Box:
			return a.radius == b.radius && a.border == b.border && a.borderColor == b.borderColor;
		case DrawCommandKind::Image:
			return a.imageId == b.imageId && a.radius == b.radius && a.imageFilter == b.imageFilter;
		case DrawCommandKind::Glyph:
		case DrawCommandKind::SubpixelGlyph:
			return true;
	}
	return false;
}

} // namespace

inline void DebugLog(const char* msg) {
	#ifndef NDEBUG

	std::cout << "[INFO] Pincel: " << msg << std::endl;

	#endif
}

inline void FatalAssert(bool condition, const char* failMsg) {
	if (!condition) {
		std::cerr << "[ERROR] Pincel: " << failMsg << std::endl;
		std::exit(-1);
	}
}

Window::Window(const WindowOptions& options) {
	title  = options.title;
	width  = options.width;
	height = options.height;
	vsync  = options.vsync;
	smoothScroll = options.smoothScroll;
	// GLFW isn't initialized yet, so the monitor is looked up in Init().
}
Window::~Window() { Shutdown(); }

bool Window::Init() {
	if (!glfwInit()) {
		std::cerr << "[ERROR] Pincel: Failed to initialize GLFW." << std::endl;
		return false;
	}
	glfwStarted = true;
	glfwUsers++;

	vmode = glfwGetVideoMode(glfwGetPrimaryMonitor());
	if (vmode && vsync && vmode->refreshRate > 0) targetFPS = vmode->refreshRate;

	glfwWindowHint(GLFW_CONTEXT_VERSION_MAJOR, 3);
	glfwWindowHint(GLFW_CONTEXT_VERSION_MINOR, 3);
	glfwWindowHint(GLFW_OPENGL_PROFILE, GLFW_OPENGL_COMPAT_PROFILE);

	window = glfwCreateWindow(width, height, title.c_str(), nullptr, nullptr);
	if (!window) {
		std::cerr << "[ERROR] Pincel: Failed to create window and OpenGL 3.3 context." << std::endl;
		Shutdown();
		return false;
	}

	glfwMakeContextCurrent(window);

	// Load the GL functions for the context that is current on this thread.
	if (!gladLoadGLLoader(reinterpret_cast<GLADloadproc>(glfwGetProcAddress))) {
		std::cerr << "[ERROR] Pincel: Failed to load OpenGL functions with GLAD." << std::endl;
		Shutdown();
		return false;
	}
	if (!GLAD_GL_VERSION_3_3) {
		std::cerr << "[ERROR] Pincel: OpenGL 3.3 is required, but the driver gave " << glGetString(GL_VERSION) << "." << std::endl;
		Shutdown();
		return false;
	}
	glfwSwapInterval(vsync ? 1 : 0);

	// Input that only comes as events. Pincel wants a snapshot per frame, so these collect it until the next PollEvents().
	glfwSetWindowUserPointer(window, this);
	glfwSetScrollCallback(window, [](GLFWwindow* w, double x, double y) {
		Window* self = static_cast<Window*>(glfwGetWindowUserPointer(w));
		self->mouseInput.scrollX += static_cast<float>(x);
		self->mouseInput.scrollY += static_cast<float>(y);
	});
	glfwSetCharCallback(window, [](GLFWwindow* w, unsigned int codepoint) {
		static_cast<Window*>(glfwGetWindowUserPointer(w))->keyboardInput.text.push_back(static_cast<char32_t>(codepoint));
	});
	glfwSetKeyCallback(window, [](GLFWwindow* w, int glfwKey, int, int glfwAction, int) {
		Key key = ToPincelKey(glfwKey);
		if (key == Key::Unknown) return;
		KeyAction action = glfwAction == GLFW_PRESS ? KeyAction::Press
			: glfwAction == GLFW_REPEAT ? KeyAction::Repeat : KeyAction::Release;
		static_cast<Window*>(glfwGetWindowUserPointer(w))->keyboardInput.events.push_back({key, action});
	});

	// Shader program for boxes, images, and glyph atlas quads.
	GLuint vertexShader = CompileShader(GL_VERTEX_SHADER, DRAW_VERTEX_SHADER, "Compiling draw-data vertex shader...");
	GLuint fragmentShader = vertexShader ? CompileShader(GL_FRAGMENT_SHADER, DRAW_FRAGMENT_SHADER, "Compiling draw-data fragment shader...") : 0;
	if (!vertexShader || !fragmentShader) {
		if (vertexShader) glDeleteShader(vertexShader);
		Shutdown();
		return false;
	}

	drawProgram = glCreateProgram();
	glAttachShader(drawProgram, vertexShader);
	glAttachShader(drawProgram, fragmentShader);
	glLinkProgram(drawProgram);

	GLint success = 0;
	glGetProgramiv(drawProgram, GL_LINK_STATUS, &success);
	glDetachShader(drawProgram, vertexShader);
	glDetachShader(drawProgram, fragmentShader);
	glDeleteShader(vertexShader);
	glDeleteShader(fragmentShader);
	if (!success) {
		PrintLog("Draw-data shader linking error", drawProgram, true);
		Shutdown();
		return false;
	}

	viewportUniform = glGetUniformLocation(drawProgram, "viewport");
	imageUniform = glGetUniformLocation(drawProgram, "image");
	rectUniform = glGetUniformLocation(drawProgram, "rect");
	bordersUniform = glGetUniformLocation(drawProgram, "borders");
	borderColorUniform = glGetUniformLocation(drawProgram, "borderColor");
	radiusUniform = glGetUniformLocation(drawProgram, "radius");
	kindUniform = glGetUniformLocation(drawProgram, "kind");
	glUseProgram(drawProgram);
	glUniform1i(imageUniform, 0);

	glGenVertexArrays(1, &vao);
	glGenBuffers(1, &vertexBuffer);
	glGenBuffers(1, &indexBuffer);
	glBindVertexArray(vao);
	glBindBuffer(GL_ARRAY_BUFFER, vertexBuffer);
	glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, indexBuffer);
	glEnableVertexAttribArray(0);
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, sizeof(DrawVertex), reinterpret_cast<void*>(offsetof(DrawVertex, x)));
	glEnableVertexAttribArray(1);
	glVertexAttribPointer(1, 2, GL_FLOAT, GL_FALSE, sizeof(DrawVertex), reinterpret_cast<void*>(offsetof(DrawVertex, u)));
	glEnableVertexAttribArray(2);
	glVertexAttribPointer(2, 4, GL_FLOAT, GL_FALSE, sizeof(DrawVertex), reinterpret_cast<void*>(offsetof(DrawVertex, color)));
	glBindVertexArray(0);

	// This window draws the library's one canvas, and its inputs use the operating system's clipboard through GLFW.
	canvas = Pincel::GetCanvas();
	canvas->SetSmoothScroll(smoothScroll);
	GLFWwindow* handle = window;
	canvas->SetClipboard(
		[handle] { const char* text = glfwGetClipboardString(handle); return std::string(text ? text : ""); },
		[handle](const std::string& text) { glfwSetClipboardString(handle, text.c_str()); });

	return true;
}

bool Window::ShouldClose() const { return window == nullptr || glfwWindowShouldClose(window); }

void Window::PollEvents() {
	FatalAssert(window != nullptr, "Attempted to poll events before a window was created!");

	// Last frame's events were consumed by Render(), so start collecting this frame's.
	mouseInput.scrollX = mouseInput.scrollY = 0;
	keyboardInput.events.clear();
	keyboardInput.text.clear();

	glfwPollEvents(); // Runs the callbacks from Init().

	// Set the FPS to IDLE_FPS if unfocused.
	// Hovering counts as active too: an unfocused window under the cursor still needs to feel responsive.
	focused = glfwGetWindowAttrib(window, GLFW_FOCUSED) == GLFW_TRUE || glfwGetWindowAttrib(window, GLFW_HOVERED) == GLFW_TRUE;
	eTargetFPS = focused ? targetFPS : Window::IDLE_FPS;

	int fbW = 0, fbH = 0, winW = 0, winH = 0;
	glfwGetFramebufferSize(window, &fbW, &fbH);
	glfwGetWindowSize(window, &winW, &winH);

	// Position: window units -> framebuffer pixels. NaN means "not over the canvas".
	mouseInput.x = mouseInput.y = std::numeric_limits<float>::quiet_NaN();
	if (winW > 0 && winH > 0 && fbW > 0 && fbH > 0) {
		double x, y;
		glfwGetCursorPos(window, &x, &y);
		if (x >= 0.0 && y >= 0.0 && x < winW && y < winH) {
			mouseInput.x = static_cast<float>(x * static_cast<double>(fbW) / winW);
			mouseInput.y = static_cast<float>(y * static_cast<double>(fbH) / winH);
		}
	}

	// Buttons are "down right now", a mask of MouseButton values.
	mouseInput.buttons = 0;
	if (glfwGetMouseButton(window, GLFW_MOUSE_BUTTON_LEFT)   == GLFW_PRESS) mouseInput.buttons |= MouseButton::Left;
	if (glfwGetMouseButton(window, GLFW_MOUSE_BUTTON_RIGHT)  == GLFW_PRESS) mouseInput.buttons |= MouseButton::Right;
	if (glfwGetMouseButton(window, GLFW_MOUSE_BUTTON_MIDDLE) == GLFW_PRESS) mouseInput.buttons |= MouseButton::Middle;

	// Modifiers are also "held right now", so poll them rather than trusting the last key event's mods.
	auto down = [&](int k) { return glfwGetKey(window, k) == GLFW_PRESS; };
	const bool control = down(GLFW_KEY_LEFT_CONTROL) || down(GLFW_KEY_RIGHT_CONTROL);
	const bool super_ = down(GLFW_KEY_LEFT_SUPER) || down(GLFW_KEY_RIGHT_SUPER);
	keyboardInput.modifiers = static_cast<std::uint8_t>(
		(down(GLFW_KEY_LEFT_SHIFT) || down(GLFW_KEY_RIGHT_SHIFT)     ? Modifier::Shift   : 0) |
		(control && !controlAsSuper                                  ? Modifier::Control : 0) |
		(down(GLFW_KEY_LEFT_ALT) || down(GLFW_KEY_RIGHT_ALT)         ? Modifier::Alt     : 0) |
		(super_ || (control && controlAsSuper)                       ? Modifier::Super   : 0));
}

void Window::Render() {
	FatalAssert(window != nullptr, "Attempted to render before a window was created!");
	FatalAssert(drawProgram != 0, "Missing the OpenGL draw-data shader program!");
	FatalAssert(canvas != nullptr, "Pincel Canvas was not initialized!");

	double frameStart = glfwGetTime();

	// The framebuffer size is in pixels, which differs from the window size on high-DPI displays.
	int fbW = 0, fbH = 0;
	glfwGetFramebufferSize(window, &fbW, &fbH);
	if (fbW <= 0 || fbH <= 0) return; // Minimized.
	width = fbW;
	height = fbH;

	// Layout and build GPU data directly; this path does not rasterize or upload a CPU framebuffer.
	canvas->SetSize(width, height);
	// The display's scale comes from the window each frame, so moving it to another monitor changes it.
	float contentScaleX = 1.0f, contentScaleY = 1.0f;
	glfwGetWindowContentScale(window, &contentScaleX, &contentScaleY);
	canvas->SetScale(std::max(contentScaleX, 0.0f) * uiScale);
	canvas->SetSnapScale(snapScale);
	canvas->SetSubpixelText(subpixelText);
	canvas->SetInput(mouseInput, keyboardInput);
	DrawData data = canvas->BuildDrawData();
	// The canvas's cursor applies while the mouse is over something of its, and otherwise the plain arrow.
	ApplyCursor(canvas->WantsMouse() ? canvas->GetCursor() : Cursor::Default);
	double drawEnd = glfwGetTime();

	glViewport(0, 0, width, height);
	glDisable(GL_SCISSOR_TEST);
	glClearColor(data.background.r * data.background.a, data.background.g * data.background.a,
		data.background.b * data.background.a, data.background.a);
	glClear(GL_COLOR_BUFFER_BIT);

	glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
	glActiveTexture(GL_TEXTURE0);
	double uploadStart = glfwGetTime();
	if (data.fontAtlas.pixels && data.fontAtlas.width && data.fontAtlas.height
		&& (fontAtlasVersion != data.fontAtlas.version
			|| fontAtlasWidth != data.fontAtlas.width || fontAtlasHeight != data.fontAtlas.height)) {
		if (!fontAtlasTexture) glGenTextures(1, &fontAtlasTexture);
		glBindTexture(GL_TEXTURE_2D, fontAtlasTexture);
		glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
		glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
		glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
		glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
		if (fontAtlasWidth != data.fontAtlas.width || fontAtlasHeight != data.fontAtlas.height) {
			glTexImage2D(GL_TEXTURE_2D, 0, GL_R8, data.fontAtlas.width, data.fontAtlas.height, 0,
				GL_RED, GL_UNSIGNED_BYTE, data.fontAtlas.pixels);
			fontAtlasWidth = data.fontAtlas.width;
			fontAtlasHeight = data.fontAtlas.height;
		} else {
			// Upload the full append-only atlas so skipped command frames cannot lose an earlier dirty region.
			glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, data.fontAtlas.width, data.fontAtlas.height,
				GL_RED, GL_UNSIGNED_BYTE, data.fontAtlas.pixels);
		}
		fontAtlasVersion = data.fontAtlas.version;
	}

	std::unordered_set<std::uint64_t> liveImages;
	for (const ImageTextureView& image : data.images) {
		liveImages.insert(image.id);
		auto found = imageTextures.find(image.id);
		if (found == imageTextures.end()) {
			CachedImage cached;
			glGenTextures(1, &cached.texture);
			cached.width = image.width;
			cached.height = image.height;
			glBindTexture(GL_TEXTURE_2D, cached.texture);
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR_MIPMAP_LINEAR);
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
			glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, image.width, image.height, 0,
				GL_RGBA, GL_UNSIGNED_BYTE, image.pixels);
			glGenerateMipmap(GL_TEXTURE_2D);
			imageTextures.emplace(image.id, cached);
		}
	}
	for (auto it = imageTextures.begin(); it != imageTextures.end();) {
		if (!liveImages.contains(it->first)) {
			GLuint texture = it->second.texture;
			glDeleteTextures(1, &texture);
			it = imageTextures.erase(it);
		} else {
			++it;
		}
	}

	glBindVertexArray(vao);
	glBindBuffer(GL_ARRAY_BUFFER, vertexBuffer);
	glBufferData(GL_ARRAY_BUFFER, static_cast<GLsizeiptr>(data.vertices.size() * sizeof(DrawVertex)),
		data.vertices.empty() ? nullptr : data.vertices.data(), GL_STREAM_DRAW);
	glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, indexBuffer);
	glBufferData(GL_ELEMENT_ARRAY_BUFFER, static_cast<GLsizeiptr>(data.indices.size() * sizeof(std::uint32_t)),
		data.indices.empty() ? nullptr : data.indices.data(), GL_STREAM_DRAW);
	double uploadEnd = glfwGetTime();

	glUseProgram(drawProgram);
	glUniform2f(viewportUniform, static_cast<float>(width), static_cast<float>(height));
	glActiveTexture(GL_TEXTURE0);
	glEnable(GL_BLEND);
	glBlendEquation(GL_FUNC_ADD);
	glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
	glDisable(GL_DEPTH_TEST);
	for (std::size_t commandIndex = 0; commandIndex < data.commands.size();) {
		const DrawCommand& command = data.commands[commandIndex];
		if (command.indexCount == 0) {
			++commandIndex;
			continue;
		}
		std::size_t batchIndexCount = command.indexCount;
		std::size_t nextIndex = commandIndex + 1;
		while (nextIndex < data.commands.size()) {
			const DrawCommand& next = data.commands[nextIndex];
			if (next.indexCount == 0) {
				++nextIndex;
				continue;
			}
			if (next.firstIndex != command.firstIndex + batchIndexCount || !CanBatch(command, next)) break;
			batchIndexCount += next.indexCount;
			++nextIndex;
		}
		// Subpixel text blends each channel by its own coverage, which takes the second source of a dual-source blend.
		if (command.kind == DrawCommandKind::SubpixelGlyph) {
			glBlendFuncSeparate(GL_ONE, GL_ONE_MINUS_SRC1_COLOR, GL_ZERO, GL_ONE);
		} else {
			glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
		}
		if (command.hasClip) {
			const std::int64_t left = std::max<std::int64_t>(0, command.clip.x);
			const std::int64_t top = std::max<std::int64_t>(0, command.clip.y);
			const std::int64_t right = std::min<std::int64_t>(width,
				static_cast<std::int64_t>(command.clip.x) + command.clip.width);
			const std::int64_t bottom = std::min<std::int64_t>(height,
				static_cast<std::int64_t>(command.clip.y) + command.clip.height);
			if (right <= left || bottom <= top) continue;
			glEnable(GL_SCISSOR_TEST);
			glScissor(static_cast<GLint>(left), height - static_cast<GLint>(bottom),
				static_cast<GLsizei>(right - left), static_cast<GLsizei>(bottom - top));
		} else {
			glDisable(GL_SCISSOR_TEST);
		}

		if (command.kind == DrawCommandKind::Box) {
			glUniform1i(kindUniform, 0);
			glUniform4f(rectUniform, static_cast<float>(command.rect.x), static_cast<float>(command.rect.y),
				static_cast<float>(command.rect.width), static_cast<float>(command.rect.height));
			glUniform1f(radiusUniform, static_cast<float>(command.radius));
			glUniform4f(bordersUniform, static_cast<float>(command.border[0]), static_cast<float>(command.border[1]),
				static_cast<float>(command.border[2]), static_cast<float>(command.border[3]));
			glUniform4f(borderColorUniform, command.borderColor.r, command.borderColor.g,
				command.borderColor.b, command.borderColor.a);
		} else if (command.kind == DrawCommandKind::Image) {
			const auto image = imageTextures.find(command.imageId);
			if (image == imageTextures.end()) continue;
			glUniform1i(kindUniform, 1);
			glUniform4f(rectUniform, static_cast<float>(command.rect.x), static_cast<float>(command.rect.y),
				static_cast<float>(command.rect.width), static_cast<float>(command.rect.height));
			glUniform1f(radiusUniform, static_cast<float>(command.radius));
			glBindTexture(GL_TEXTURE_2D, image->second.texture);
			const GLint filter = command.imageFilter == 1 ? GL_NEAREST : GL_LINEAR;
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);
			glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER,
				command.imageFilter == 1 ? GL_NEAREST : GL_LINEAR_MIPMAP_LINEAR);
		} else if (command.kind == DrawCommandKind::SubpixelGlyph) {
			if (!fontAtlasTexture) continue;
			glUniform1i(kindUniform, 3);
			glBindTexture(GL_TEXTURE_2D, fontAtlasTexture);
		} else {
			if (!fontAtlasTexture) continue;
			glUniform1i(kindUniform, 2);
			glBindTexture(GL_TEXTURE_2D, fontAtlasTexture);
		}

		const auto indexOffset = reinterpret_cast<const void*>(command.firstIndex * sizeof(std::uint32_t));
		glDrawElements(GL_TRIANGLES, static_cast<GLsizei>(batchIndexCount), GL_UNSIGNED_INT, indexOffset);
		commandIndex = nextIndex;
	}
	glDisable(GL_SCISSOR_TEST);
	glDisable(GL_BLEND);

	double swapStart = glfwGetTime();
	glfwSwapBuffers(window);
	double swapEnd = glfwGetTime();

	// Smooth the numbers (an exponential average) so they are readable as text.
	auto blend = [](double& average, double sampleMs) { average += (sampleMs - average) * 0.1; };
	blend(stats.draw, (drawEnd - frameStart) * 1000);
	blend(stats.upload, (uploadEnd - uploadStart) * 1000);
	blend(stats.swap, (swapEnd - swapStart) * 1000);
	if (lastFrameStart != 0.0) blend(stats.frame, (frameStart - lastFrameStart) * 1000);
	lastFrameStart = frameStart;
	Element::DispatchClickHandlers();
}

void Window::Run() {
	while (!ShouldClose()) {
	    using csc = std::chrono::steady_clock;
	    csc::time_point before = csc::now();

	    PollEvents();
	    Render();
	    if (frameCallback) frameCallback();

	    // With vsync on, swapping the buffers already waits for the display, so there is nothing left to pace.
	    if (vsync && focused) continue;

	    csc::time_point after = csc::now();

	    // Calculate work time in milliseconds.
	    std::chrono::duration<double, std::milli> workTime = after - before;

	    // Calculate target frame time in milliseconds.
	    double targetFrameTime = 1000.0 / eTargetFPS;

	    // Compute sleep time.
	    auto targetDuration = std::chrono::duration<double, std::milli>(targetFrameTime);
	    auto waitTime = targetDuration - workTime;

	    if (waitTime > std::chrono::milliseconds(5)) {
	        std::this_thread::sleep_for(waitTime - std::chrono::milliseconds(5));
	    }

	    // And finally, do a barrel roll 1e? times...
	    csc::time_point targetEndTime = before + std::chrono::duration_cast<csc::duration>(targetDuration);

	    while (csc::now() < targetEndTime) {
	        std::this_thread::yield();
	    }
	}
}

void Window::ApplyCursor(Cursor cursor) {
	const int index = static_cast<int>(cursor);
	if (window == nullptr || index < 0 || index > static_cast<int>(Cursor::Hidden) || index == appliedCursor) return;
	appliedCursor = index;
	if (cursor == Cursor::Hidden) {
		glfwSetInputMode(window, GLFW_CURSOR, GLFW_CURSOR_HIDDEN);
		return;
	}
	glfwSetInputMode(window, GLFW_CURSOR, GLFW_CURSOR_NORMAL);
	if (cursors[index] == nullptr) {
		int shape = GLFW_ARROW_CURSOR;
		switch (cursor) {
			case Cursor::Pointer: shape = GLFW_POINTING_HAND_CURSOR; break;
			case Cursor::Text: shape = GLFW_IBEAM_CURSOR; break;
			case Cursor::Grab: case Cursor::Grabbing: shape = GLFW_RESIZE_ALL_CURSOR; break; // GLFW has no hand-grab shape.
			case Cursor::NotAllowed: shape = GLFW_NOT_ALLOWED_CURSOR; break;
			case Cursor::Crosshair: shape = GLFW_CROSSHAIR_CURSOR; break;
			case Cursor::ResizeHorizontal: shape = GLFW_RESIZE_EW_CURSOR; break;
			case Cursor::ResizeVertical: shape = GLFW_RESIZE_NS_CURSOR; break;
			case Cursor::ResizeNwse: shape = GLFW_RESIZE_NWSE_CURSOR; break;
			case Cursor::ResizeNesw: shape = GLFW_RESIZE_NESW_CURSOR; break;
			case Cursor::Move: shape = GLFW_RESIZE_ALL_CURSOR; break;
			case Cursor::Wait: shape = GLFW_ARROW_CURSOR; break; // GLFW has no busy cursor either.
			default: break;
		}
		cursors[index] = glfwCreateStandardCursor(shape);
	}
	// A shape this platform doesn't have stays null, which is the arrow.
	glfwSetCursor(window, static_cast<GLFWcursor*>(cursors[index]));
}

void Window::Shutdown() {
	if (window != nullptr) {
		for (void*& cursor : cursors) {
			if (cursor != nullptr) glfwDestroyCursor(static_cast<GLFWcursor*>(cursor));
			cursor = nullptr;
		}
		appliedCursor = -1;
		// GL objects go while their context is still current.
		glfwMakeContextCurrent(window);
		if (drawProgram != 0) glDeleteProgram(drawProgram);
		if (vao != 0) { GLuint v = vao; glDeleteVertexArrays(1, &v); }
		if (vertexBuffer != 0) { GLuint v = vertexBuffer; glDeleteBuffers(1, &v); }
		if (indexBuffer != 0) { GLuint v = indexBuffer; glDeleteBuffers(1, &v); }
		if (fontAtlasTexture != 0) { GLuint t = fontAtlasTexture; glDeleteTextures(1, &t); }
		for (const auto& [id, image] : imageTextures) {
			(void)id;
			GLuint t = image.texture;
			glDeleteTextures(1, &t);
		}
		glfwDestroyWindow(window);
	}
	drawProgram = vao = vertexBuffer = indexBuffer = fontAtlasTexture = 0;
	viewportUniform = imageUniform = rectUniform = bordersUniform = borderColorUniform = radiusUniform = kindUniform = -1;
	window = nullptr;
	canvas = nullptr;         // The library's canvas outlives the window.
	imageTextures.clear();
	fontAtlasVersion = 0;
	fontAtlasWidth = fontAtlasHeight = 0;

	if (glfwStarted) {
		glfwStarted = false;
		if (--glfwUsers == 0) glfwTerminate();
	}
}

Canvas* Window::GetCanvas() { return canvas; }

std::unique_ptr<Window> CreateWindow(const WindowOptions& options) {
	std::unique_ptr<Window> window = std::make_unique<Window>(options);
	if (!window->Init()) return nullptr;
	return window;
}

} // namespace Pincel
