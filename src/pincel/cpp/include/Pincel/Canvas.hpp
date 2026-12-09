#pragma once
#ifndef PINCEL_CANVAS
#define PINCEL_CANVAS

#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <Pincel/Export.hpp>
#include <Pincel/ffi.h>
#include <Pincel/Element.hpp>
#include <Pincel/Input.hpp>
#include <Pincel/DrawData.hpp>
#include <Pincel/Style.hpp>
#include <Pincel/Texture.hpp>

namespace Pincel {

/// Represents a page containing elements that should be drawn to the screen.
class PINCEL_API Canvas {
public:
	Canvas();
	~Canvas();

	// The Rust canvas is owned by exactly one Canvas.
	Canvas(const Canvas&) = delete;
	Canvas& operator=(const Canvas&) = delete;

	/// The top of the element tree, a vertical Stack. Add your elements to this.
	Element Root();

	void SetBackground(Color color);

	/// The text color that elements inherit when nothing between them and the canvas sets one. Black by default.
	void SetForeground(Color color);

	/// The text shadow that text inherits when nothing between it and the canvas sets one: a copy of the text in
	/// `color`, moved by (dx, dy) pixels. By default there is none, and a color with no opacity draws nothing, so a
	/// shadow only costs anything once you turn one on. See Element::SetTextShadow().
	void SetTextShadow(Color color, int dx = 2, int dy = 2);

	/// The element with this id (see Element::SetId()), going down the tree in order. Nothing if there is none.
	std::optional<Element> Find(const std::string& id) const;

	/// Replaces everything in the canvas with the layout in an XML file (see docs/XML.md). Images are found relative to
	/// the file. Returns false, changing nothing, if the file can't be read or has any mistake; Pincel::LastError() then
	/// lists every mistake, one per line as `file:line:column: message`. On success the old elements are gone, so
	/// handles to them (Element) become invalid; look elements up again with Find().
	bool LoadFrom(const std::string& path);

	/// The same, from XML in memory. `baseDir` is what an image's `src` is relative to ("" for the working directory).
	bool LoadFromString(const std::string& xml, const std::string& baseDir = "");

	/// What a layout's `emit(name)` trigger tells the host (`on:click="emit(play)"`): the name, and the id of the element whose
	/// trigger raised it.
	struct Event
	{
		std::string name;
		std::string element;
	};

	/// Takes the oldest event a layout raised, or nothing if none is waiting. Call it in a loop once a frame.
	std::optional<Event> PollEvent();

	/// Where the responsive states change, in logical pixels: narrower than `compactBelow` is `compact`, at least
	/// `expandedFrom` is `expanded`, and between is `medium`. 600 and 900 unless the layout file says its own
	/// (`<Canvas compactBelow="480">`).
	void SetBreakpoints(std::uint32_t compactBelow, std::uint32_t expandedFrom);

	/// Gives a variable (`$name` in a layout) a value that wins over the layout's own <Var> and exists even if no layout declares
	/// it, and loads the layout again so everything that uses it follows. Returns false, with the reason in Pincel::LastError(), if
	/// the layout can't load with it (nothing changes then). Handles to elements from before become invalid, as after any load.
	bool SetVariable(const std::string& name, const std::string& value);
	/// Takes the host's value away, so the layout's own <Var> applies again.
	bool ClearVariable(const std::string& name);
	/// Picks which <Variant> of every <Stylesheet> is used ("" for each stylesheet's default), and loads again.
	bool SetVariant(const std::string& variant);
	/// Loads the last layout again, reading its files again (so a changed <Include>d file shows up).
	bool Reload();

	/// Declares which layout file is this canvas's default, and loads it. LoadDefault() fails like LoadFrom() does.
	void SetDefaultLayout(const std::string& path);
	bool LoadDefault();

	/// The clock transitions run on, in seconds, which has to only go forward. Without it the canvas uses a clock of
	/// its own, which is right for most programs. Give it your own to run transitions on game time, so they pause
	/// when the game does.
	void SetTime(double seconds);

	/// Whether a transition was still running as of the last Draw(). A program that only draws when something
	/// changed should keep drawing while this is true.
	bool IsAnimating() const;

	/// Sets the size in pixels of the texture Draw() produces. Usually the size of your framebuffer.
	void SetSize(std::uint32_t width, std::uint32_t height);

	/// Physical pixels per logical pixel: your display's scale (2 on Retina, 1.25 at 125%) times the user's own UI scale if
	/// you have one. Everything in the tree (sizes, margins, font sizes, scroll, Element::GetRect()) is in logical
	/// pixels, while SetSize(), the mouse position in SetInput() and the draw data are in physical ones, so there is no
	/// unit conversion to write. It can change between frames, such as when a window moves to another display.
	/// 1 by default; anything that isn't a positive number counts as 1.
	void SetScale(float scale);

	/// Rounds the scale down to a whole number (never below 1), for screens of pixel art and bitmap fonts that blur at a
	/// scale like 1.25. At 1.5 the canvas is drawn at 1 and takes the whole texture, so there is more room in it.
	/// See also SetFontPixelGrid().
	void SetSnapScale(bool snap);

	/// Draws text with per-channel (subpixel, LCD) coverage, which is sharper on RGB-stripe LCD panels. Off by default.
	/// Only where the text sits on an opaque background does it look right, so a renderer should only turn it on for an
	/// opaque framebuffer. The managed renderer does; a host with its own renderer decides for itself.
	void SetSubpixelText(bool subpixel);

	/// The scale the canvas is drawn at: SetScale()'s, rounded down if snapping is on.
	float GetScale() const;

	/// The size of the canvas in logical pixels, which is what the tree is laid out to fit.
	struct LogicalSize { std::int32_t width = 0; std::int32_t height = 0; };
	LogicalSize GetLogicalSize() const;

	/// Gives the canvas this frame's input. Call it once per frame, before Draw() or DrawCommands(). Mouse positions are in
	/// physical pixels (the same space as SetSize()), so if your canvas is your framebuffer they are the cursor position in
	/// framebuffer pixels; the canvas converts them to logical ones using the scale.
	/// The wheel, button edges, key events and typed text only last one draw call, so there is no need to clear them.
	void SetInput(const MouseInput& mouse, const KeyboardInput& keyboard);

	/// Whether the cursor is over something that takes the mouse (as of the last Draw()), or a press that began on
	/// something is still held. While it is, a click or drag belongs to the canvas, so don't also act on it: that is how
	/// a menu stops a click from reaching the game below it. Over empty canvas, or an element whose pointer events are
	/// None (see Element::SetPointerEvents()), it is false and the mouse is yours, so a HUD that covers the whole screen
	/// can leave the game clickable. A press that began on the canvas is still the canvas's, including its release.
	bool WantsMouse() const;

	/// The mouse cursor the canvas wants as of the last Draw(): the one set on the element under the mouse (see
	/// Element::SetCursor()), or the one a held press began on, so a drag keeps its cursor. Apply it to your window only while
	/// WantsMouse() is true; over nothing, the cursor is yours.
	Cursor GetCursor() const;

	/// Which platform's conventions text editing follows: which modifier is for copy and paste (Ctrl, or Cmd on a Mac), how
	/// the caret moves by word and to line ends, and what Home and End do. Auto, the default, is the Mac's on macOS and the
	/// standard ones elsewhere. Report the Super key (Cmd) in KeyboardInput::modifiers for the Mac ones to work.
	void SetShortcutStyle(ShortcutStyle style);

	/// What the last Draw() did with the mouse wheel.
	struct WheelUse { bool horizontal = false; bool vertical = false; };
	/// The wheel is used by a scrolling element under the cursor that could still move (or the page, if the cursor is
	/// over something), and what it didn't use is yours: a game's hotbar scrolls when the wheel is over empty canvas,
	/// or the list under it is already at its end.
	WheelUse WheelConsumed() const;

	/// Gives the canvas the host's clipboard for its inputs: `get` is asked for the text when the user pastes
	/// (Ctrl+V), and `set` is given the text when they copy or cut (Ctrl+C, Ctrl+X). Either can be empty. They are
	/// called during Draw(), on the thread that calls it, so use whatever your window library's clipboard needs
	/// there. Without this, copy and paste still work between the inputs in the canvas, through a clipboard of its own.
	void SetClipboard(std::function<std::string()> get, std::function<void(const std::string&)> set);

	/// Whether an Input has keyboard focus. While it does, the keyboard is Pincel's, so don't also use the keys
	/// for your own shortcuts (movement, hotkeys). Check it before acting on a key press.
	bool WantsKeyboard() const;

	/// Scrolling moves everything up and down. The mouse wheel does it by itself, `SetScrollStep()` pixels per
	/// notch, and it stops at the ends of the content. These are for doing it yourself, such as with a scrollbar.
	float GetScroll() const;
	/// Takes effect, clamped to the content, at the next Draw().
	void SetScroll(float y);
	void SetScrollStep(float pixels);
	/// Makes the mouse wheel ease instead of jumping a notch at a time: each notch glides to its place over about `seconds`,
	/// and quick notches pile up into one movement. Only whole notches are eased. A touchpad reports fractions of a notch and
	/// moves the page exactly with the fingers, so it is never delayed. Keep drawing while IsAnimating() is true. Off by
	/// default on a Canvas; Pincel::Window turns it on.
	void SetSmoothScroll(bool enabled, float seconds = 0.18f);
	/// The height of all the content as of the last Draw(), which can be more than the canvas's height.
	/// The most you can scroll is this minus the height.
	std::int32_t ContentHeight() const;

	/// Lays out the canvas, lets elements react to the input, and rasterizes it. The returned texture is owned
	/// by this Canvas and is overwritten by the next Draw(), so upload it before drawing again.
	Texture* Draw();

	/// Lays out the canvas and returns ordered commands without rasterizing a texture. Use once per frame instead
	/// of Draw(). The command and payload pointers are borrowed until the next draw call.
	PincelDrawCmdList DrawCommands();

	/// Emits GPU-oriented vertices, indices, and borrowed image/font texture views. Use once per frame instead of Draw().
	DrawData BuildDrawData();

private:
	PincelCanvas* handle;
	Texture texture;

	// The host's clipboard functions, which the C side calls back into through `this`. A Canvas can't be copied or
	// moved, so that pointer stays good.
	std::function<std::string()> clipboardGet;
	std::function<void(const std::string&)> clipboardSet;
	std::string clipboardText; // What was last handed over, which has to stay valid until the next paste.
};

} // namespace Pincel

#endif
