// A window for testing Pincel's features by hand: display scale, state styles (hover:border_width and friends), font weights
// from a TrueType Collection, per-element cursors, pixel fonts and text-editing shortcuts. Run it, then work down the page.
//
//   PincelShowcase.exe [path\to\Inter.ttc]
//
// With no argument it looks for Inter.ttc in your Downloads folder, and falls back to the built-in font if it isn't there.

#include <Pincel/Pincel.hpp>
#include <Pincel/Window.hpp>
#include <cstdlib>
#include <filesystem>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

using namespace Pincel;

namespace {

const Color kBackground = Color::Hex("#1f1f1f");
const Color kPanel = Color::Hex("#2b2b2b");
const Color kText = Color::Hex("#f1f1f1");
const Color kDim = Color::Hex("#9a9a9a");
const Color kAccent = Color::Hex("#0060cb");
const Color kAccentLight = Color::Hex("#9ac8ff");

/// A titled panel on the page. Returns the panel to put things in.
Element Section(Element& page, const std::string& title, const std::string& hint) {
	Element panel = page.AddStack(Orientation::Vertical);
	panel.SetBackground(kPanel).SetCornerRadius(10).SetPadding(14).SetGap(8);
	Element heading = panel.AddText(title);
	heading.SetFontSize(20).SetFontWeight(700);
	Element note = panel.AddText(hint);
	note.SetForeground(kDim).SetFontSize(14);
	return panel;
}

/// A clickable button with a label.
Element Button(Element& parent, const std::string& label) {
	Element button = parent.AddButton(label);
	button.SetCornerRadius(8).SetPadding(8, 14, 8, 14);
	return button;
}

std::string Format(float value) {
	char text[32];
	std::snprintf(text, sizeof text, "%.2f", value);
	return text;
}

const char* CursorName(Cursor cursor) {
	switch (cursor) {
		case Cursor::Default: return "default";
		case Cursor::Pointer: return "pointer";
		case Cursor::Text: return "text";
		case Cursor::Grab: return "grab";
		case Cursor::Grabbing: return "grabbing";
		case Cursor::NotAllowed: return "not-allowed";
		case Cursor::Crosshair: return "crosshair";
		case Cursor::ResizeHorizontal: return "ew-resize";
		case Cursor::ResizeVertical: return "ns-resize";
		case Cursor::ResizeNwse: return "nwse-resize";
		case Cursor::ResizeNesw: return "nesw-resize";
		case Cursor::Move: return "move";
		case Cursor::Wait: return "wait";
		case Cursor::Hidden: return "hidden";
	}
	return "?";
}

} // namespace

int main(int argc, char** argv) {
	Pincel::Init();
	std::unique_ptr<Window> window = CreateWindow({.title = "Pincel Showcase", .width = 1100, .height = 800});
	if (!window) {
		std::cerr << "[ERROR] CreateWindow failed: " << Pincel::LastError() << std::endl;
		return -1;
	}
	Canvas* canvas = window->GetCanvas();

	// ---- Fonts: Inter.ttc, one file holding every weight.
	std::filesystem::path ttc = argc > 1 ? argv[1] : "";
	if (ttc.empty()) {
		const char* home = std::getenv("USERPROFILE");
		if (home) ttc = std::filesystem::path(home) / "Downloads" / "Inter.ttc";
	}
	std::optional<FontFamily> inter;
	std::string fontNote;
	if (std::filesystem::exists(ttc)) {
		inter = LoadFontFamilyCollectionFile("Inter", ttc.string(), "Inter");
		fontNote = inter ? "Loaded " + ttc.string() + " as one family (36 faces in the file, 18 of them in \"Inter\")."
		                 : "Could not load " + ttc.string() + ": " + std::string(LastError());
	} else {
		fontNote = "No Inter.ttc found (pass its path as the first argument), so these use the built-in Sans, which has only regular and bold.";
	}
	const FontFamily textFont = inter.value_or(FontFamily::Sans);

	Element root = canvas->Root();
	root.SetBackground(kBackground).SetForeground(kText).SetPadding(18).SetGap(14);
	root.SetFontFamily(textFont);

	// ---- Header with live readouts.
	Element title = root.AddText("Pincel showcase");
	title.SetFontSize(30).SetFontWeight(700);
	Element status = root.AddText("");
	status.SetForeground(kDim).SetFontSize(14);
	Element cursorStatus = root.AddText("");
	cursorStatus.SetForeground(kDim).SetFontSize(14);

	// ---- Controls.
	static const float scales[] = {0.75f, 1.0f, 1.25f, 1.5f, 2.0f, 3.0f};
	static int scaleIndex = 1;
	static bool snap = false;
	static int shortcutIndex = 0;
	static bool controlAsSuper = false;
	static bool pixelFont = false;
	const char* const shortcutNames[] = {"Auto", "Standard", "Mac"};

	Element controls = Section(root, "Controls", "Scale and snapping first: everything below should stay the same size apart from sharpness. Scroll the page with a mouse wheel (eased) and a touchpad (exact) to compare.");
	Element row = controls.AddStack(Orientation::Horizontal);
	row.SetGap(8);
	Element smaller = Button(row, "UI scale -");
	Element bigger = Button(row, "UI scale +");
	Element snapButton = Button(row, "Snap to whole scale: off");
	Element shortcutButton = Button(row, "Shortcuts: Auto");
	Element remapButton = Button(row, "Ctrl acts as Cmd: off");
	Element smoothButton = Button(row, "Smooth wheel: on");
	smaller.OnClick([&] { if (scaleIndex > 0) window->SetUiScale(scales[--scaleIndex]); });
	bigger.OnClick([&] { if (scaleIndex < 5) window->SetUiScale(scales[++scaleIndex]); });
	snapButton.OnClick([&] {
		snap = !snap;
		window->SetSnapScale(snap);
		snapButton.SetText(std::string("Snap to whole scale: ") + (snap ? "on" : "off"));
	});
	shortcutButton.OnClick([&] {
		shortcutIndex = (shortcutIndex + 1) % 3;
		canvas->SetShortcutStyle(static_cast<ShortcutStyle>(shortcutIndex));
		shortcutButton.SetText(std::string("Shortcuts: ") + shortcutNames[shortcutIndex]);
	});
	remapButton.OnClick([&] {
		controlAsSuper = !controlAsSuper;
		window->SetControlAsSuper(controlAsSuper);
		remapButton.SetText(std::string("Ctrl acts as Cmd: ") + (controlAsSuper ? "on" : "off"));
	});

	static bool smoothWheel = true;
	smoothButton.OnClick([&] {
		smoothWheel = !smoothWheel;
		canvas->SetSmoothScroll(smoothWheel);
		smoothButton.SetText(std::string("Smooth wheel: ") + (smoothWheel ? "on" : "off"));
	});

	// ---- State styles.
	Element states = Section(root, "State styles",
		"Hover and press each button. The first two have a 1px border that becomes 3px: the label must not move at all, "
		"because borders draw inside the box. The third changes padding, so it does move things.");
	Element stateRow = states.AddStack(Orientation::Horizontal);
	stateRow.SetGap(14).SetAlign(Align::Start, Align::Center);
	auto stateButton = [&](const std::string& label) {
		Element button = Button(stateRow, label);
		button.SetBackground(kAccent).SetBorder(1, kAccentLight).SetTransition(0.15f);
		button.SetHoverBackground(kAccent).SetPressedBackground(kAccent); // Clear the built-in hover so only the new rules show.
		return button;
	};
	Element paintOnly = stateButton("hover:border_width = 3");
	paintOnly.SetStyle("hover:border_width", "3");
	Element oldSpelling = stateButton("border_color:hover (old spelling)");
	oldSpelling.SetStyle("border_width:hover", "3");
	oldSpelling.SetStyle("border_color:hover", "#ffffff");
	oldSpelling.SetStyle("active:background", "#00498f");
	Element layoutChange = stateButton("hover:padding = 18 (relayout)");
	layoutChange.SetStyle("hover:padding", "18");
	layoutChange.SetStyle("hover:corner_radius", "20");
	layoutChange.SetStyle("hover:background", "#2282ed");

	// ---- Fonts.
	Element fonts = Section(root, "Font weights", fontNote);
	for (int weight : {100, 200, 300, 400, 500, 600, 700, 800, 900}) {
		Element line = fonts.AddText(std::to_string(weight) + "  Hamburgefonstiv - the quick brown fox");
		line.SetFontSize(20).SetFontWeight(static_cast<std::uint16_t>(weight));
	}
	Element italic = fonts.AddText("500 italic  Hamburgefonstiv - the quick brown fox");
	italic.SetFontSize(20).SetFontWeight(500).SetFontStyle(FontStyle::Italic);
	Element italicBold = fonts.AddText("700 italic  Hamburgefonstiv - the quick brown fox");
	italicBold.SetFontSize(20).SetFontWeight(700).SetFontStyle(FontStyle::Italic);

	// ---- Cursors.
	Element cursors = Section(root, "Cursors", "Move over each box: the arrow should change to match its label (and the readout at the top follows).");
	Element cursorRow = cursors.AddStack(Orientation::Horizontal);
	cursorRow.SetGap(8);
	const std::pair<Cursor, const char*> cursorList[] = {
		{Cursor::Pointer, "pointer"}, {Cursor::Text, "text"}, {Cursor::Crosshair, "crosshair"}, {Cursor::Move, "move"},
		{Cursor::NotAllowed, "not-allowed"}, {Cursor::ResizeHorizontal, "ew-resize"}, {Cursor::ResizeVertical, "ns-resize"},
		{Cursor::ResizeNwse, "nwse"}, {Cursor::ResizeNesw, "nesw"}, {Cursor::Grab, "grab"},
	};
	for (const auto& [cursor, name] : cursorList) {
		Element cell = cursorRow.AddStack(Orientation::Vertical);
		cell.SetBackground(Color::Hex("#3a3a3a")).SetCornerRadius(6).SetPadding(10).SetCursor(cursor);
		cell.AddText(name).SetFontSize(13);
	}
	Element inherited = cursors.AddStack(Orientation::Vertical);
	inherited.SetBackground(Color::Hex("#3a3a3a")).SetCornerRadius(6).SetPadding(10).SetCursor(Cursor::Pointer);
	inherited.AddText("This box says pointer, and so does its text (inherited):").SetFontSize(13);
	Element nested = inherited.AddStack(Orientation::Vertical);
	nested.SetBackground(Color::Hex("#505050")).SetCornerRadius(4).SetPadding(8).SetCursor(Cursor::Crosshair);
	nested.AddText("...but this inner box says crosshair").SetFontSize(13);

	// ---- Editing shortcuts.
	Element editing = Section(root, "Text editing shortcuts",
		"Click in the box. Standard: Ctrl+A/C/X/V, Ctrl+Left/Right by word, Home/End line ends. Mac: Cmd+A/C/X/V, Option(Alt)+Left/Right "
		"by word, Cmd+Left/Right line ends, Cmd+Up/Down text ends, Cmd+Backspace deletes to line start. Switch the style above; "
		"turn on \"Ctrl acts as Cmd\" to try Cmd shortcuts without a Mac.");
	Element input = editing.AddInput(InputKind::Multiline);
	input.SetSize(0, 130).SetBackground(Color::Hex("#1f1f1f")).SetBorder(1, Color::Hex("#555555")).SetPadding(8).SetCornerRadius(6);
	input.SetText("The quick brown fox\njumps over the lazy dog.\nTry the word and line movements here.");
	input.SetOverflow(Overflow::Scroll);

	// ---- Pixel fonts.
	Element pixels = Section(root, "Pixel font and snapping",
		"Turn this on and use \"Snap to whole scale\" with a scale like 1.5: the Mono text becomes hard-edged pixels at whole multiples of 10px, "
		"instead of soft anti-aliased text.");
	Element pixelButton = Button(pixels, "Mono as a 10px pixel font: off");
	pixelButton.OnClick([&] {
		pixelFont = !pixelFont;
		SetFontPixelGrid(FontFamily::Mono, pixelFont ? 10 : 0);
		pixelButton.SetText(std::string("Mono as a 10px pixel font: ") + (pixelFont ? "on" : "off"));
	});
	for (int size : {10, 20, 30}) {
		Element line = pixels.AddText("Pixels at " + std::to_string(size) + "px");
		line.SetFontFamily(FontFamily::Mono).SetFontSize(static_cast<std::uint16_t>(size));
	}

	// Readouts, updated every frame. Setting the same text again costs nothing.
	window->SetFrameCallback([&] {
		const Canvas::LogicalSize logical = canvas->GetLogicalSize();
		status.SetText("scale " + Format(window->Scale()) + "   texture " + std::to_string(window->Width()) + "x" +
			std::to_string(window->Height()) + "   logical " + std::to_string(logical.width) + "x" + std::to_string(logical.height) +
			"   snap " + (snap ? "on" : "off") + "   shortcuts " + shortcutNames[shortcutIndex]);
		cursorStatus.SetText(std::string("cursor wanted: ") + CursorName(canvas->GetCursor()) +
			(canvas->WantsMouse() ? "" : "  (mouse is over nothing: the host's)"));
	});

	window->Run();
	return 0;
}
