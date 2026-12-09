#pragma once
// C ABI exported by the Rust core (src/pincel/rust/src/ffi.rs). Keep both in sync.
//
// A canvas is created and freed by the caller, and freeing it frees every element in it.
//
// Elements are named by an id (a PincelElement, 0 meaning "none"), not a pointer. Ids are never reused, so the id of
// an element that has been removed, or whose canvas was freed, just finds nothing: setters do nothing, getters return
// a default, and functions that return an id return 0. That makes removing elements safe while other code still holds
// a handle to one.
//
// A canvas, and the elements in it, must not be used from two threads at the same time. Taking turns is fine.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// The version of this interface: every function and struct in this file, and the layout of the C++ classes in the other
// headers. It goes up whenever any of that changes in a way that code built against the old headers can't use. The
// library (pincel.dll) has the version it was built with, and Pincel::Init() (or pincel_init_checked) refuses to start if
// that isn't the version of the headers the program was built with, which catches a DLL that wasn't rebuilt to match.
#define PINCEL_ABI_VERSION 14u

uint32_t pincel_abi_version(void);
// Like pincel_init, but first checks `header_version` (pass PINCEL_ABI_VERSION) against the library's. Returns false,
// and sets the last error, if they differ, in which case nothing else may be called.
bool pincel_init_checked(uint32_t header_version);
void pincel_init(void);
bool pincel_is_initialized(void);
const char* pincel_version(void);
// The message from the last call on this thread that failed (returned 0 or -1 where that means failure).
const char* pincel_last_error(void);

typedef struct PincelCanvas PincelCanvas;
typedef uint64_t PincelElement;

// Straight (not premultiplied) alpha, 0.0 to 1.0.
typedef struct PincelColor {
	uint8_t r, g, b;
	float a;
} PincelColor;

// RGBA8, premultiplied alpha, tightly packed rows, row 0 at the top.
// `data` is owned by the canvas and valid until the next draw or until the canvas is freed.
// `version` goes up whenever the pixels are redrawn, so a host that keeps the last version on the GPU can skip
// uploading when it hasn't changed.
// `dirty_*` is the part of the texture that the draw which made this `version` changed (all of it when the whole canvas
// was redrawn). A host can upload just that rectangle, as long as it uploaded every version before it.
typedef struct PincelTexture {
	uint32_t width, height;
	const uint8_t* data;
	uint64_t version;
	uint32_t dirty_x, dirty_y, dirty_width, dirty_height;
} PincelTexture;

typedef struct PincelRect {
	int32_t x, y, w, h;
} PincelRect;

typedef struct PincelDrawCmdBox {
	PincelRect rect;
	PincelColor background;
	int32_t border[4];
	PincelColor border_color;
	// The largest of `radii`, for a consumer that only draws one radius.
	int32_t radius;
	uint8_t has_clip;
	PincelRect clip;
	// Top-left, top-right, bottom-right, bottom-left.
	int32_t radii[4];
	// When 1, the box is filled with a gradient from gradient_from to gradient_to instead of `background`.
	uint8_t has_gradient;
	PincelColor gradient_from, gradient_to;
	// CSS's angle in degrees: 0 runs bottom to top, 90 left to right, 180 top to bottom.
	float gradient_angle;
} PincelDrawCmdBox;

typedef struct PincelDrawCmdFont {
	uint16_t family;
	// 1 to 1000, on the CSS scale.
	uint16_t weight;
	uint8_t italic;
} PincelDrawCmdFont;

typedef struct PincelDrawCmdTextShadow {
	PincelColor color;
	int32_t offset_x, offset_y;
} PincelDrawCmdTextShadow;

typedef struct PincelDrawCmdText {
	int32_t x, y;
	// UTF-8 bytes, not NUL-terminated.
	const uint8_t* text;
	size_t text_len;
	PincelDrawCmdFont font;
	uint16_t font_size;
	PincelColor color;
	uint8_t has_clip;
	PincelRect clip;
	uint8_t has_shadow;
	PincelDrawCmdTextShadow shadow;
	// Ranges into PincelDrawCmdList::glyphs: the shadow's quads first, then the text's. Empty when the line is off-screen.
	size_t shadow_glyph_start, shadow_glyph_count;
	size_t glyph_start, glyph_count;
} PincelDrawCmdText;

typedef struct PincelDrawCmdImage {
	PincelRect rect;
	// Straight-alpha RGBA8 pixels.
	const uint8_t* image_data;
	size_t image_len;
	uint32_t image_width, image_height;
	// Identifies these pixels for a texture cache; it changes whenever the image is replaced.
	uint64_t image_id;
	// The largest of `radii`, for a consumer that only draws one radius.
	int32_t radius;
	// 0 smooth, 1 nearest.
	uint8_t filter;
	uint8_t has_clip;
	PincelRect clip;
	// Top-left, top-right, bottom-right, bottom-left.
	int32_t radii[4];
	// Multiplies the image's alpha, 0.0 to 1.0.
	float opacity;
} PincelDrawCmdImage;

typedef union PincelDrawCmdPayload {
	PincelDrawCmdBox box_cmd;
	PincelDrawCmdText text_cmd;
	PincelDrawCmdImage image_cmd;
} PincelDrawCmdPayload;

#define PINCEL_DRAW_CMD_BOX 0u
#define PINCEL_DRAW_CMD_TEXT 1u
#define PINCEL_DRAW_CMD_IMAGE 2u

typedef struct PincelDrawCmd {
	// One of PINCEL_DRAW_CMD_*.
	uint32_t kind;
	PincelDrawCmdPayload payload;
} PincelDrawCmd;

// One positioned glyph from the font atlas. The destination rect is in canvas pixels; the atlas rect is in
// coverage-map pixels. Color comes from the text command that owns the glyph range.
// `flags` has PINCEL_GLYPH_SUBPIXEL for per-channel coverage: then the atlas holds three bytes per pixel (red, green,
// blue), so the atlas rect is 3 * atlas_width bytes wide. Ordinary glyphs have 0.
#define PINCEL_GLYPH_SUBPIXEL 1u
typedef struct PincelGlyphQuad {
	int32_t x, y, w, h;
	uint32_t atlas_x, atlas_y, atlas_width, atlas_height;
	uint32_t flags;
} PincelGlyphQuad;

// A view of the canvas's glyph atlas. `data` is owned by the canvas and valid until the next draw call.
typedef struct PincelFontAtlas {
	uint32_t width, height;
	const uint8_t* data;
	// Changes when glyph pixels are written or the atlas grows.
	uint64_t version;
	// Pixels written since the previous command draw. Upload the whole atlas when `version` changes unless your
	// host has consumed every command draw since the version you last uploaded.
	uint32_t dirty_x, dirty_y, dirty_width, dirty_height;
} PincelFontAtlas;

typedef struct PincelDrawCmdList {
	uint32_t width, height;
	PincelColor background;
	// Flow commands first, followed by fixed commands, preserving paint order within each group.
	const PincelDrawCmd* commands;
	size_t count;
	// Positioned glyph quads for every text command, in command order. Borrowed like `commands`.
	const PincelGlyphQuad* glyphs;
	size_t glyph_count;
	// The glyph atlas those quads point into.
	PincelFontAtlas font_atlas;
	// The display scale the commands were made at. Everything above is already in physical pixels, width and height
	// included, so draw it as it is.
	float scale;
} PincelDrawCmdList;

// ---- Canvas ----
PincelCanvas* pincel_canvas_new(void);
void pincel_canvas_free(PincelCanvas* canvas);
// The root element, a vertical stack. It can't be removed.
PincelElement pincel_canvas_root(PincelCanvas* canvas);
// The first element with this name (see pincel_element_set_id), going down the tree in order. 0 if there is none.
PincelElement pincel_canvas_find(const PincelCanvas* canvas, const char* id);

// Replaces everything in the canvas with the XML layout in `xml` (`len` bytes of UTF-8, no NUL needed). `base_dir` is
// what an image's `src` is relative to (NULL for the current directory). Returns false, changing nothing, if the layout
// has any mistake; pincel_last_error() then lists them all, one per line as `file:line:column: message`.
// See docs/XML.md.
bool pincel_canvas_load_xml(PincelCanvas* canvas, const uint8_t* xml, size_t len, const char* base_dir);
// The same, reading the layout from a file. Images are found relative to the file.
bool pincel_canvas_load_xml_file(PincelCanvas* canvas, const char* path);
// Everything a layout can say, as NUL-terminated JSON: the elements, and every attribute with its type, group, default,
// description and the elements it applies to. For tools such as a visual editor. Valid for the life of the program.
const char* pincel_markup_schema_json(void);
void pincel_canvas_set_background(PincelCanvas* canvas, PincelColor color);
void pincel_canvas_set_size(PincelCanvas* canvas, uint32_t width, uint32_t height);
// Physical pixels per logical pixel. The tree is in logical pixels, the size and mouse are in physical ones.
void pincel_canvas_set_scale(PincelCanvas* canvas, float scale);
// The scale actually drawn at: the set one, rounded down to a whole number if snapping is on.
float pincel_canvas_get_scale(const PincelCanvas* canvas);
void pincel_canvas_set_snap_scale(PincelCanvas* canvas, bool snap);
// Draws text with per-channel (subpixel) coverage where the background is opaque. Off by default.
void pincel_canvas_set_subpixel_text(PincelCanvas* canvas, bool subpixel);
void pincel_canvas_get_logical_size(const PincelCanvas* canvas, int32_t* width, int32_t* height);
// The text color that elements inherit when nothing between them and the canvas sets one.
void pincel_canvas_set_foreground(PincelCanvas* canvas, PincelColor color);
// The text shadow that text inherits. A fully transparent color (the default) means no shadow, and none is drawn.
void pincel_canvas_set_text_shadow(PincelCanvas* canvas, PincelColor color, int32_t offset_x, int32_t offset_y);
// The clock transitions run on, in seconds, which only goes forward. Without it the canvas uses one of its own.
void pincel_canvas_set_time(PincelCanvas* canvas, double seconds);
// Whether a transition was still running as of the last draw. Keep drawing while it is.
bool pincel_canvas_is_animating(const PincelCanvas* canvas);
PincelTexture pincel_canvas_draw(PincelCanvas* canvas);
// Processes one frame's input and layout, returning ordered C-compatible commands without rasterizing a texture.
// Use instead of pincel_canvas_draw for the frame. The command, glyph and atlas pointers are borrowed until the next
// draw call or canvas free.
PincelDrawCmdList pincel_canvas_draw_commands(PincelCanvas* canvas);

// ---- Input and scrolling ----
typedef struct PincelMouseInput {
	// Position in canvas pixels from the top-left. NaN when the cursor isn't over the canvas.
	float x, y;
	// Buttons that are down: 1 left, 2 right, 4 middle.
	uint8_t buttons;
	// Wheel movement since the last frame, in notches. Positive is up and right.
	float scroll_x, scroll_y;
} PincelMouseInput;

// The numbers are part of the ABI. A is 32 and the letters follow in order up to Z (57).
typedef enum PincelKey {
	PINCEL_KEY_UNKNOWN = 0,
	PINCEL_KEY_BACKSPACE = 1,
	PINCEL_KEY_DELETE = 2,
	PINCEL_KEY_ENTER = 3,
	PINCEL_KEY_TAB = 4,
	PINCEL_KEY_ESCAPE = 5,
	PINCEL_KEY_LEFT = 6,
	PINCEL_KEY_RIGHT = 7,
	PINCEL_KEY_UP = 8,
	PINCEL_KEY_DOWN = 9,
	PINCEL_KEY_HOME = 10,
	PINCEL_KEY_END = 11,
	PINCEL_KEY_PAGE_UP = 12,
	PINCEL_KEY_PAGE_DOWN = 13,
	PINCEL_KEY_SPACE = 14,
	PINCEL_KEY_A = 32,
	PINCEL_KEY_Z = 57,
} PincelKey;

typedef struct PincelKeyEvent {
	uint8_t key;    // A PincelKey.
	uint8_t action; // 0 press, 1 repeat, 2 release.
} PincelKeyEvent;

typedef struct PincelKeyboardInput {
	const PincelKeyEvent* events;
	size_t event_count;
	// Unicode code points typed since the last frame.
	const uint32_t* text;
	size_t text_count;
	// Modifiers held: 1 shift, 2 control, 4 alt, 8 super.
	uint8_t modifiers;
} PincelKeyboardInput;

// Call once per frame, before pincel_canvas_draw. Either pointer may be NULL to say nothing changed for that
// device. The arrays are copied. The per-frame parts are cleared by the draw.
void pincel_canvas_set_input(PincelCanvas* canvas, const PincelMouseInput* mouse, const PincelKeyboardInput* keyboard);
// Whether an input has keyboard focus. While it does, the keyboard is Pincel's: don't also use the keys for your own
// shortcuts.
bool pincel_canvas_wants_keyboard(const PincelCanvas* canvas);
// How far the page is scrolled up, in pixels.
float pincel_canvas_get_scroll(const PincelCanvas* canvas);
// Takes effect, clamped to the content, at the next draw.
void pincel_canvas_set_scroll(PincelCanvas* canvas, float y);
// Smooth scrolling for the mouse wheel: whole notches ease over about `seconds` (0 or less keeps the default, 0.18), and
// quick notches pile up. A touchpad (fractions of a notch) is never eased. is_animating is true while it moves.
void pincel_canvas_set_smooth_scroll(PincelCanvas* canvas, bool enabled, float seconds);
// Pixels scrolled per notch of the mouse wheel, for the page and for scrolling elements.
void pincel_canvas_set_scroll_step(PincelCanvas* canvas, float pixels);
// The height of all the content as of the last draw, which can be more than the canvas's height.
int32_t pincel_canvas_content_height(const PincelCanvas* canvas);

// ---- Adding elements (each returns the new element, or 0 if `parent` doesn't exist or it couldn't be made) ----
PincelElement pincel_element_add_switch(PincelElement parent, bool on);
// Adds a Select with `count` options (NUL-terminated UTF-8, copied), `selected` of them picked to start with.
PincelElement pincel_element_add_select(PincelElement parent, const char* const* options, uint32_t count, uint32_t selected);
// Adds one more option to a Select. Returns the new option, or 0 if `select` isn't a Select.
PincelElement pincel_element_add_option(PincelElement select, const char* text);
PincelElement pincel_element_add_stack(PincelElement parent, bool vertical);
// A clickable container with a look of its own: rounded, and lighter under the cursor and darker while pressed.
// `vertical` stacks its children in a column instead of a row. Read clicks with pincel_element_was_clicked.
PincelElement pincel_element_add_button(PincelElement parent, bool vertical);
// `text` is NUL-terminated UTF-8 and is copied.
PincelElement pincel_element_add_text(PincelElement parent, const char* text);
// kind: 0 one line of text, 1 several lines, 2 a number.
PincelElement pincel_element_add_input(PincelElement parent, uint8_t kind);
// `rgba` is width * height * 4 bytes of straight-alpha RGBA8 and is copied.
PincelElement pincel_element_add_image(PincelElement parent, const uint8_t* rgba, uint32_t width, uint32_t height);
// `path` is NUL-terminated UTF-8 to a PNG or JPEG.
PincelElement pincel_element_add_image_file(PincelElement parent, const char* path);


// ---- Switch, Select and scale ----
bool pincel_element_switch_on(PincelElement el);
bool pincel_element_set_switch(PincelElement el, bool on);
// The picked option of a Select, counting from 0, or -1 for anything that isn't one.
int32_t pincel_element_selected(PincelElement el);
bool pincel_element_set_selected(PincelElement el, uint32_t index);
// True for one draw after the user flipped a Switch or picked a different option of a Select.
bool pincel_element_widget_changed(PincelElement el);
// How many times as big the element is drawn, about its center, without changing the room it takes.
void pincel_element_set_scale(PincelElement el, float scale);

// ---- Editing the tree ----
// Removes the element, and everything inside it, from its canvas and frees them. Their ids become invalid.
// Returns false, doing nothing, if it doesn't exist or is a canvas's root.
bool pincel_element_remove(PincelElement el);
void pincel_element_clear_children(PincelElement el);
// Moves the element, with what is inside it, to be child number `index` of `new_parent` (the last, for an index past
// the end). The same parent just reorders it. Its id stays the same. Returns false, changing nothing, if either
// doesn't exist, it is a canvas's root, or `new_parent` is the element or is inside it.
bool pincel_element_move_to(PincelElement el, PincelElement new_parent, uint32_t index);
// Which child of its parent it is, from 0. -1 if it doesn't exist or is a canvas's root.
int32_t pincel_element_index(PincelElement el);
uint32_t pincel_element_child_count(PincelElement el);
PincelElement pincel_element_child_at(PincelElement el, uint32_t index); // 0 if there is none.
PincelElement pincel_element_parent(PincelElement el);                   // 0 for a canvas's root.
// Names the element, for pincel_canvas_find. Names don't have to be unique.
void pincel_element_set_id(PincelElement el, const char* name);
bool pincel_element_exists(PincelElement el);
// A hidden element is as if it weren't in the tree (no room, no drawing, no input), but keeps its place and state.
void pincel_element_set_visible(PincelElement el, bool visible);

// ---- Box model and colors ----
// The border-box size in pixels. 0 for a dimension means "auto".
void pincel_element_set_size(PincelElement el, uint16_t width, uint16_t height);
void pincel_element_set_margin(PincelElement el, uint16_t base);
void pincel_element_set_margin_sides(PincelElement el, uint16_t top, uint16_t right, uint16_t bottom, uint16_t left);
void pincel_element_set_padding(PincelElement el, uint16_t base);
void pincel_element_set_padding_sides(PincelElement el, uint16_t top, uint16_t right, uint16_t bottom, uint16_t left);
// For a stack: where its children go in the room left over, on x then on y (0 start, 1 center, 2 end).
void pincel_element_set_align(PincelElement el, uint8_t x, uint8_t y);
// For a stack: the space in pixels between its children.
void pincel_element_set_gap(PincelElement el, uint16_t gap);
void pincel_element_set_border(PincelElement el, uint16_t size, PincelColor color);
void pincel_element_set_background(PincelElement el, PincelColor color);
// The background while the cursor is over the element, and while the left button is down on it (which uses the hover
// color if there is no pressed one). `enabled` false removes it.
void pincel_element_set_hover_background(PincelElement el, PincelColor color, bool enabled);
void pincel_element_set_pressed_background(PincelElement el, PincelColor color, bool enabled);
// Sets a style property by name, from text: ("hover:border_width", "2"), ("padding:top", "8"), ("focus:background", "#223").
// States (hover, active or pressed, focus) go in any order, so "border_width:hover" works too. The value "unset" removes a
// property. Returns false, setting pincel_last_error, if the key or value isn't understood; nothing changes then.
bool pincel_element_set_style(PincelElement el, const char* key, const char* value);
void pincel_element_set_corner_radius(PincelElement el, uint16_t radius);
// How the colors (background, border color, and the text color when set) change when set to something else: a fade of
// `seconds`, or at once for 0. easing: 0 linear, 1 ease, 2 ease-in, 3 ease-out, 4 ease-in-out.
void pincel_element_set_transition(PincelElement el, float seconds, uint8_t easing);
// Sets one attribute exactly as the same attribute in a layout file would ("opacity" "0.5", "anchor:left" "@side.right",
// "padding" "8 12"), so everything a layout can say can be set from code. `base_dir` is what an image's `src` is
// relative to (NULL for the current directory). Returns false, and sets the last error, for an unknown attribute, a bad
// value, or one that doesn't apply to this kind of element.
bool pincel_element_set_attribute(PincelElement el, const char* name, const char* value, const char* base_dir);
// How opaque the element and everything in it is: 1 as drawn, 0 invisible. Cheap enough to set every frame.
void pincel_element_set_opacity(PincelElement el, float opacity);
// Moves the element, and what is in it, by (x, y) pixels when it is drawn, without changing the room it takes.
void pincel_element_set_translate(PincelElement el, float x, float y);
// Plays the element's keyframe animation again from the start. Does nothing if it has none.
void pincel_element_restart_animation(PincelElement el);

// ---- Text (these properties are inherited: text uses the closest value set on it or an element it is inside) ----
void pincel_element_set_foreground(PincelElement el, PincelColor color);
void pincel_element_set_font_size(PincelElement el, uint16_t size);
// A font family id: 0 and 1 are the built-in sans-serif and monospace, and pincel_font_register gives more.
void pincel_element_set_font_family(PincelElement el, uint16_t family);
// 100 to 900. The family's closest face is drawn, the way CSS picks: so a family with only regular and bold draws 500 as
// regular and 600 as bold, and one with Medium and SemiBold faces draws those.
void pincel_element_set_font_weight(PincelElement el, uint16_t weight);
// 0 is normal, 1 is italic.
void pincel_element_set_font_style(PincelElement el, uint8_t style);
// A copy of the text in `color`, offset by (offset_x, offset_y) pixels, drawn behind it. A fully transparent color
// means no shadow, including for text inside that would otherwise get one from further up.
void pincel_element_set_text_shadow(PincelElement el, PincelColor color, int32_t offset_x, int32_t offset_y);
// Goes back to taking the shadow from the parent, which is the default.
void pincel_element_inherit_text_shadow(PincelElement el);
// `text` is NUL-terminated UTF-8 and is copied. Returns false, changing nothing, if the element isn't Text or an Input.
bool pincel_element_set_text(PincelElement el, const char* text);
// Copies the text of a Text element or the value of an Input into `buffer` (at most `capacity` bytes, with a NUL), and
// returns how many bytes the whole text is. `buffer` may be NULL to just ask. Returns 0 for no text.
size_t pincel_element_get_text(PincelElement el, char* buffer, size_t capacity);

// ---- Fonts ----
// Font files in memory. Only the regular face is needed: leave the others NULL, and a style the family has no face for
// is drawn with the closest one it has.
typedef struct PincelFontFaces {
	const uint8_t* regular;
	size_t regular_len;
	const uint8_t* italic;
	size_t italic_len;
	const uint8_t* bold;
	size_t bold_len;
	const uint8_t* bold_italic;
	size_t bold_italic_len;
} PincelFontFaces;
// Adds a font family (TrueType or OpenType) and returns its id, for pincel_element_set_font_family. The data is
// copied. The name must be new, ignoring case. Returns -1, and sets the last error, if a face isn't a usable font or
// the name is taken. The built-in families are named "Sans" (0) and "Mono" (1).
int32_t pincel_font_register(const char* name, const PincelFontFaces* faces);
// The same, reading the faces from files (NUL-terminated UTF-8 paths, NULL for a face the family doesn't have).
int32_t pincel_font_register_files(const char* name, const char* regular, const char* italic, const char* bold, const char* bold_italic);
// One font file for pincel_font_register_faces.
typedef struct PincelFontFace {
	const uint8_t* data;
	size_t len;
	// Which font of a TrueType Collection (.ttc); 0 for a plain font file.
	uint32_t index;
	// 1 to 1000, or 0 to read it from the font.
	uint16_t weight;
	// 0 upright, 1 italic, anything else (such as -1) to read it from the font.
	int8_t italic;
} PincelFontFace;
// Adds a family of any number of faces at any weights (Thin to Black, regular and italic). The data is copied. Weight and
// italic are read from each font unless given. Returns the family id, or -1 with the last error set.
int32_t pincel_font_register_faces(const char* name, const PincelFontFace* faces, size_t count);
// Adds a family from a TrueType Collection (.ttc) or plain font, taking every face of one family at the weight and style
// the font says. source_family picks the family inside (Inter's collection holds "Inter" and "Inter Display"), or NULL
// for the first font's. The data is copied once and shared by the faces. Returns the family id, or -1.
int32_t pincel_font_register_collection(const char* name, const uint8_t* data, size_t len, const char* source_family);
// The same, reading the file at `path`.
int32_t pincel_font_register_collection_file(const char* name, const char* path, const char* source_family);
// The id of the family with this name, ignoring case, or -1.
int32_t pincel_font_find(const char* name);
// Draw characters `family` has no glyph for from `fallback` instead. -1 for `fallback` removes it. Returns false if
// either family doesn't exist.
bool pincel_font_set_fallback(uint16_t family, int32_t fallback);
// Marks a pixel font drawn on a grid of native_size pixels (0 for smooth). Returns false if the family doesn't exist.
bool pincel_font_set_pixel_grid(uint16_t family, uint16_t native_size);

// ---- Images ----
// Replaces the pixels of an Image element, such as with a new frame. Same buffer as pincel_element_add_image, copied.
// Returns false, changing nothing, if the element isn't an Image or the size is 0.
bool pincel_element_set_image(PincelElement el, const uint8_t* rgba, uint32_t width, uint32_t height);
// 0 smooth (bilinear, averaging when shrunk), 1 nearest (crisp pixels, and a plain copy at 1:1).
void pincel_element_set_image_filter(PincelElement el, uint8_t filter);

// ---- Positioning, overflow and scrolling ----
// 0 in the parent's flow, 1 absolute (against the parent's padding box, scrolls), 2 fixed (against the whole canvas,
// doesn't scroll). Anything else is in the flow.
void pincel_element_set_position(PincelElement el, uint8_t position);
// Sets, or with has_value false clears, how far in from one side an out-of-flow element is placed.
// side: 0 left, 1 top, 2 right, 3 bottom. Both sides of an axis with no size on it stretch the element.
void pincel_element_set_inset(PincelElement el, uint8_t side, bool has_value, int32_t value);
// Centers an out-of-flow element on an axis, whatever its insets say.
void pincel_element_set_inset_center(PincelElement el, bool center_x, bool center_y);
// What happens to children that don't fit: 0 drawn outside the box, 1 cut off at it, 2 cut off and scrollable with the
// mouse wheel (or pincel_element_set_scroll). A scrolling element needs a size on the axis it scrolls on.
void pincel_element_set_overflow(PincelElement el, uint8_t overflow);
// For a scrolling element: when the content grows while it is at the end, it follows. For a chat log.
void pincel_element_set_stick_to_end(PincelElement el, bool stick);

typedef struct PincelScroll {
	int32_t x, y;         // How far the content is scrolled left and up, in pixels.
	int32_t max_x, max_y; // The most it can be scrolled, as of the last draw.
} PincelScroll;
PincelScroll pincel_element_get_scroll(PincelElement el);
// Asking for more than the content allows is fine, and goes to the end.
void pincel_element_set_scroll(PincelElement el, int32_t x, int32_t y);
// The element's border box as of the last draw, in canvas pixels with scrolling applied (so it matches the mouse).
PincelRect pincel_element_get_rect(PincelElement el);

// ---- Interaction, input fields and focus ----
// What the mouse did to an element as of the last pincel_canvas_draw. Hover and press bubble up, so a container is
// hovered whenever something in it is.
bool pincel_element_is_hovered(PincelElement el);
bool pincel_element_is_pressed(PincelElement el); // The left button is down, and went down on or inside it.
bool pincel_element_was_clicked(PincelElement el); // The left button came up over the element it went down on. One draw.
bool pincel_element_is_button_pressed(PincelElement el, uint8_t button);
bool pincel_element_is_button_clicked(PincelElement el, uint8_t button);
bool pincel_element_was_button_clicked(PincelElement el, uint8_t button);
bool pincel_element_is_focused(PincelElement el);
// For an Input. These do nothing for other elements.
void pincel_element_set_placeholder(PincelElement el, const char* text);
void pincel_element_set_max_length(PincelElement el, uint32_t max_chars); // 0 for no limit.
bool pincel_element_input_changed(PincelElement el);   // The user changed the value during the last draw.
bool pincel_element_input_submitted(PincelElement el); // The user pressed Enter in a single-line Input.
// Takes effect at the next draw. The key press that made you ask is ignored by the input, if it is in that frame.
void pincel_element_focus(PincelElement el);
void pincel_element_blur(PincelElement el);

// ---- Pointer events and the mouse buttons ----
// 0 the element is a target of the mouse (the default), 1 the mouse goes through it to whatever is under it, though
// what is inside it can still be a target. Use 1 on containers that cover areas the host should still get clicks in.
void pincel_element_set_pointer_events(PincelElement el, uint8_t mode);
// The buttons down that went down on the element or inside it, and the buttons that came up this frame over the element
// they went down on, as masks: 1 left, 2 right, 4 middle. A button is in the second for one draw.
uint8_t pincel_element_pressed_buttons(PincelElement el);
uint8_t pincel_element_clicked_buttons(PincelElement el);
// Whether the cursor is over something that takes the mouse, or a press that began on something is still held. While it
// is, the mouse belongs to the canvas and the host shouldn't also act on it.
bool pincel_canvas_wants_mouse(const PincelCanvas* canvas);
// The mouse cursor over an element and what is inside it, a PincelCursor value. has_cursor false goes back to automatic.
void pincel_element_set_cursor(PincelElement el, uint8_t cursor, bool has_cursor);
// The cursor the canvas wants as of the last draw, a PincelCursor value. Apply it only while pincel_canvas_wants_mouse is true.
uint8_t pincel_canvas_get_cursor(const PincelCanvas* canvas);
// 0 automatic (Mac conventions on macOS, standard elsewhere), 1 standard (Ctrl is the shortcut modifier), 2 Mac (Cmd is).
void pincel_canvas_set_shortcut_style(PincelCanvas* canvas, uint8_t style);
// Whether the last draw used the mouse wheel, as a mask: 1 horizontal, 2 vertical. A wheel it didn't use is the host's.
uint8_t pincel_canvas_wheel_consumed(const PincelCanvas* canvas);

// ---- Rich text ----
// One run of rich text. What isn't set is taken from the element's text style.
typedef struct PincelTextSpan {
	const char* text;   // NUL-terminated UTF-8.
	bool has_color;
	PincelColor color;
	uint16_t font_weight; // 100 to 900, or 0 to take the element's.
	int8_t font_style;    // -1 takes the element's, 0 is normal, 1 is italic.
	bool underline;
	bool strikethrough;
} PincelTextSpan;
// Spans wrap together as one piece of text, each with its own look. The text is copied.
PincelElement pincel_element_add_rich_text(PincelElement parent, const PincelTextSpan* spans, size_t count);
// Returns false, changing nothing, if the element isn't rich text. The same spans as before cost nothing.
bool pincel_element_set_spans(PincelElement el, const PincelTextSpan* spans, size_t count);
// The index of the span under the point (x, y), in canvas pixels like pincel_element_get_rect, as of the last draw.
// Returns -1 if the point isn't on any text, or the element isn't rich text.
int64_t pincel_element_span_at(PincelElement el, int32_t x, int32_t y);

// ---- Hooks, responsive layouts and the default layout ----
// Takes the oldest event a layout raised with `emit(name)` in a trigger (`on:click="emit(play)"`), writing its name and the
// id of the element that raised it as NUL-terminated UTF-8 into the buffers (cut short to fit). Returns false when none is
// waiting. Call it in a loop once a frame.
bool pincel_canvas_take_event(PincelCanvas* canvas, char* name, size_t name_capacity, char* element, size_t element_capacity);
// Where the responsive states change, in logical pixels: narrower than `compact_below` is `compact`, at least
// `expanded_from` is `expanded`, and between is `medium`. 600 and 900 unless the layout file says its own.
void pincel_canvas_set_breakpoints(PincelCanvas* canvas, uint32_t compact_below, uint32_t expanded_from);
// Declares which layout file is the canvas's default, and loads it. Loading fails like pincel_canvas_load_xml_file.
void pincel_canvas_set_default_layout(PincelCanvas* canvas, const char* path);
bool pincel_canvas_load_default_layout(PincelCanvas* canvas);

// ---- Variables, stylesheet variants and reloading ----
// Give a variable (`$name` in a layout) a value that wins over the layout's own <Var>, and load the layout again. False, with the
// reason in pincel_last_error(), if it can't load with it (nothing changes then).
bool pincel_canvas_set_variable(PincelCanvas* canvas, const char* name, const char* value);
bool pincel_canvas_clear_variable(PincelCanvas* canvas, const char* name);
// Picks the <Variant> of every <Stylesheet> (NULL or "" for each one's default) and loads again.
bool pincel_canvas_set_variant(PincelCanvas* canvas, const char* variant);
// Loads the last layout again, reading its files again.
bool pincel_canvas_reload(PincelCanvas* canvas);

// ---- Selection and the clipboard ----
// Character positions (not bytes) in an Input, with the caret at `end`. Clamped to the text.
void pincel_element_select(PincelElement el, uint32_t start, uint32_t end);
// Returns false, leaving the outputs alone, if nothing is selected.
bool pincel_element_get_selection(PincelElement el, uint32_t* start, uint32_t* end);
size_t pincel_element_get_selected_text(PincelElement el, char* buffer, size_t capacity); // As pincel_element_get_text.
void pincel_element_set_selection_color(PincelElement el, PincelColor color);

// ---- Input highlighting and wrapping ----
// One run of an Input's value in its own color, as character positions (not bytes): start up to end.
typedef struct PincelHighlight {
	uint32_t start, end;
	PincelColor color;
} PincelHighlight;
// What the runs don't cover has the text color, and a later run wins where they overlap. The same runs as before cost
// nothing. Does nothing for other elements.
void pincel_element_set_highlights(PincelElement el, const PincelHighlight* items, size_t count);
// Where character `index` of an Input was drawn, as of the last draw: the top-left of the caret's place there in canvas
// pixels, and a row's height. Returns false, leaving the outputs alone, for other elements or before the first draw.
bool pincel_element_get_input_position(PincelElement el, uint32_t index, int32_t* x, int32_t* y, int32_t* height);
// Makes an Input carry a long line on in a row below instead of scrolling sideways, growing taller to hold the rows.
// Those rows are indented by the width of `marker` (NUL-terminated UTF-8, or NULL for none), drawn dimmed in the indent.
void pincel_element_set_wrap(PincelElement el, bool wrap, const char* marker);

// The host's clipboard, which inputs copy to (Ctrl+C, Ctrl+X) and paste from (Ctrl+V). `get` returns the text as
// NUL-terminated UTF-8 that stays valid until the next call (or NULL for none), and `set` puts text on it. Either may
// be NULL. They are called during pincel_canvas_draw, on the calling thread. Without callbacks, copy and paste still
// work between inputs in the canvas.
typedef const char* (*PincelClipboardGet)(void* user);
typedef void (*PincelClipboardSet)(void* user, const char* text);
void pincel_canvas_set_clipboard(PincelCanvas* canvas, PincelClipboardGet get, PincelClipboardSet set, void* user);

#ifdef __cplusplus
}
#endif
