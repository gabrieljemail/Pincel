//! C ABI consumed by `src/pincel/cpp/include/Pincel/ffi.h`. Keep both in sync.
//!
//! Ownership: a `PincelCanvas` is created and freed by the caller, and freeing it frees every element in it.
//!
//! Elements are named by an id (a `u64`, 0 meaning "none"), not a pointer. Ids are never reused, so an id for an
//! element that has since been removed, or whose canvas was freed, just finds nothing: setters do nothing, getters
//! return a default, and functions that return an id return 0. That is what makes removing elements safe when other
//! code still holds a handle to one.
//!
//! A canvas, and the elements in it, must not be used from two threads at the same time. Taking turns is fine.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::anim::Transition;
use crate::canvas::Canvas;
use crate::dirty::set;
use crate::draw_cmd::DrawCmdList;
use crate::element::{Element, ElementKind, Image, Orientation, TextSpan};
use crate::font;
use crate::input::{Key, KeyAction, KeyEvent};
use crate::registry;
use crate::style::{
    Align, Color, Easing, FontFamily, FontStyle, ImageFilter, Overflow, PointerEvents, Position,
    Spacing, TextShadow,
};
use crate::text_input::InputKind;
use crate::tree;

static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// The version of the C interface and the C++ headers on top of it. It has to be the same as `PINCEL_ABI_VERSION` in
/// `ffi.h` (a test checks), and goes up whenever either changes in a way that code built against the old one can't use.
pub const ABI_VERSION: u32 = 14;

#[no_mangle]
pub extern "C" fn pincel_abi_version() -> u32 {
    ABI_VERSION
}

/// Like `pincel_init`, after checking that the headers the caller was built with are for this version of the library.
#[no_mangle]
pub extern "C" fn pincel_init_checked(header_version: u32) -> bool {
    if header_version != ABI_VERSION {
        set_last_error(&format!(
            "the Pincel library is interface version {ABI_VERSION}, but this program was built with headers for version {header_version}. Rebuild one to match the other."
        ));
        return false;
    }
    pincel_init();
    true
}

/// Initializes global state. Safe to call more than once.
#[no_mangle]
pub extern "C" fn pincel_init() {
    INITIALIZED.store(true, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn pincel_is_initialized() -> bool {
    INITIALIZED.load(Ordering::SeqCst)
}

/// Returns a static, NUL-terminated version string.
#[no_mangle]
pub extern "C" fn pincel_version() -> *const c_char {
    crate::VERSION.as_ptr().cast()
}

// ---- Handles and errors ----------------------------------------------------------------------

/// The element an id names, if it still exists.
///
/// # Safety
/// The caller must have the canvas to itself, as the module docs say.
unsafe fn element<'a>(id: u64) -> Option<&'a mut Element> {
    let uid = u32::try_from(id).ok()?;
    registry::lookup(uid).map(|ptr| &mut *ptr)
}

unsafe fn element_ptr(id: u64) -> Option<*mut Element> {
    element(id).map(|el| el as *mut Element)
}

fn id_of(el: &Element) -> u64 {
    u64::from(el.uid)
}

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_last_error(message: &str) {
    // Interior NULs can't be in a C string, so they are dropped.
    let message = CString::new(message.replace('\0', "")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = message);
}

/// The message from the last call on this thread that failed, as a NUL-terminated string.
/// Valid until the next call into Pincel on this thread that fails.
#[no_mangle]
pub extern "C" fn pincel_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ptr())
}

unsafe fn string(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    CStr::from_ptr(text).to_string_lossy().into_owned()
}

// ---- Canvas ----------------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn pincel_canvas_new() -> *mut Canvas {
    Box::into_raw(Box::new(Canvas::new()))
}

/// Frees the canvas and every element in it, so every id from it becomes invalid.
///
/// # Safety
/// `canvas` must come from `pincel_canvas_new` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_free(canvas: *mut Canvas) {
    if !canvas.is_null() {
        drop(Box::from_raw(canvas));
    }
}

/// The root element of the canvas, a vertical stack. It can't be removed.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_root(canvas: *mut Canvas) -> u64 {
    id_of(&(*canvas).root)
}

/// The first element with this id (see `pincel_element_set_id`), going down the tree in order. 0 if there is none.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_find(canvas: *const Canvas, id: *const c_char) -> u64 {
    (*canvas).root.find(&string(id)).map_or(0, id_of)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_background(canvas: *mut Canvas, color: Color) {
    set(&mut (*canvas).background, color);
}

/// Sets the size in pixels of the texture `pincel_canvas_draw` produces.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_size(canvas: *mut Canvas, width: u32, height: u32) {
    (*canvas).width = width;
    (*canvas).height = height;
}

/// Sets the display scale: physical pixels per logical pixel (2.0 for Retina, 1.25 for 125%, times the user's own UI
/// scale if the program has one). The tree is in logical pixels; the size and the mouse given to the canvas are in
/// physical ones. Anything that isn't a positive number counts as 1.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_scale(canvas: *mut Canvas, scale: f32) {
    (*canvas).scale = scale;
}

/// The scale the canvas is drawn at, which is the set one unless snapping rounded it down.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_get_scale(canvas: *const Canvas) -> f32 {
    (*canvas).effective_scale()
}

/// Rounds the scale down to a whole number (at least 1), for pixel art and bitmap fonts that blur at fractions.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_snap_scale(canvas: *mut Canvas, snap: bool) {
    (*canvas).snap_scale = snap;
}

/// Draws text with per-channel (subpixel, LCD) coverage where the background is opaque. Off by default.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_subpixel_text(canvas: *mut Canvas, subpixel: bool) {
    if (*canvas).subpixel_text != subpixel {
        (*canvas).subpixel_text = subpixel;
        crate::dirty::invalidate(); // The glyphs change, so everything is drawn again.
    }
}

/// The size of the canvas in logical pixels, which is what the tree is laid out to fit.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_get_logical_size(canvas: *const Canvas, width: *mut i32, height: *mut i32) {
    if !width.is_null() {
        *width = (*canvas).logical_width();
    }
    if !height.is_null() {
        *height = (*canvas).logical_height();
    }
}

/// The text color that elements inherit when nothing between them and the canvas sets one.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_foreground(canvas: *mut Canvas, color: Color) {
    set(&mut (*canvas).text.foreground, color);
}

/// The text shadow that text inherits when nothing between it and the canvas sets one. A fully transparent color
/// (the default) means no shadow, and then none is drawn.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_text_shadow(
    canvas: *mut Canvas,
    color: Color,
    offset_x: i32,
    offset_y: i32,
) {
    set(
        &mut (*canvas).text.text_shadow,
        TextShadow {
            color,
            offset_x,
            offset_y,
        },
    );
}

/// Sets the canvas's clock, in seconds, which transitions run on. It has to only go forward. Without it the canvas
/// uses a clock of its own.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_time(canvas: *mut Canvas, seconds: f64) {
    (*canvas).set_time(seconds);
}

/// Whether a transition was still running as of the last draw. Keep drawing while it is.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_is_animating(canvas: *const Canvas) -> bool {
    (*canvas).is_animating()
}

// ---- Input and scrolling ---------------------------------------------------------------------

#[repr(C)]
pub struct PincelMouseInput {
    /// Position in canvas pixels from the top-left. NaN when the cursor isn't over the canvas.
    pub x: f32,
    pub y: f32,
    /// Buttons that are down: 1 left, 2 right, 4 middle.
    pub buttons: u8,
    /// Wheel movement since the last frame, in notches. Positive is up and right.
    pub scroll_x: f32,
    pub scroll_y: f32,
}

#[repr(C)]
pub struct PincelKeyEvent {
    /// A `PincelKey`.
    pub key: u8,
    /// 0 press, 1 repeat, 2 release.
    pub action: u8,
}

#[repr(C)]
pub struct PincelKeyboardInput {
    pub events: *const PincelKeyEvent,
    pub event_count: usize,
    /// Unicode code points typed since the last frame.
    pub text: *const u32,
    pub text_count: usize,
    /// Modifiers held: 1 shift, 2 control, 4 alt, 8 super.
    pub modifiers: u8,
}

/// Gives the canvas this frame's input. Call once per frame, before `pincel_canvas_draw`.
/// Either pointer may be null to say nothing changed for that device. The arrays are copied.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_input(
    canvas: *mut Canvas,
    mouse: *const PincelMouseInput,
    keyboard: *const PincelKeyboardInput,
) {
    let input = &mut (*canvas).input;
    if let Some(m) = mouse.as_ref() {
        input.set_mouse(m.x, m.y, m.buttons, m.scroll_x, m.scroll_y);
    }
    if let Some(k) = keyboard.as_ref() {
        let events = if k.events.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(k.events, k.event_count)
        };
        let events = events
            .iter()
            .filter_map(|e| {
                Some(KeyEvent {
                    key: Key::from_u8(e.key),
                    action: KeyAction::from_u8(e.action)?,
                })
            })
            .collect();
        let codes = if k.text.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(k.text, k.text_count)
        };
        // Code points that aren't valid characters (surrogates, out of range) are dropped.
        let text = codes.iter().filter_map(|&c| char::from_u32(c)).collect();
        input.set_keyboard(events, text, k.modifiers);
    }
}

/// Whether an input has keyboard focus. While it does, the keyboard is Pincel's: don't also use the keys for the
/// host's own shortcuts.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_wants_keyboard(canvas: *const Canvas) -> bool {
    (*canvas).wants_keyboard()
}

/// How far the page is scrolled up, in pixels.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_get_scroll(canvas: *const Canvas) -> f32 {
    (*canvas).scroll_y
}

/// Scrolls the page to `y` pixels, which takes effect (and is clamped to the content) at the next draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_scroll(canvas: *mut Canvas, y: f32) {
    (*canvas).scroll_y = y;
}

/// Pixels scrolled per notch of the mouse wheel, for the page and for scrolling elements.
/// Turns on smooth scrolling for the mouse wheel: each whole notch eases to where it is going over about `seconds`
/// (0 or less keeps the default, 0.18), and quick notches pile up. Only the wheel is eased. A touchpad, or anything that
/// reports fractions of a notch, moves the page exactly and at once. While it runs, `pincel_canvas_is_animating` is true.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_smooth_scroll(canvas: *mut Canvas, enabled: bool, seconds: f32) {
    (*canvas).smooth_scroll = enabled;
    if seconds > 0.0 {
        (*canvas).smooth_scroll_time = seconds;
    }
}

#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_scroll_step(canvas: *mut Canvas, pixels: f32) {
    (*canvas).scroll_step = pixels;
}

/// The height of all the content as of the last draw, which can be more than the canvas's height.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_content_height(canvas: *const Canvas) -> i32 {
    (*canvas).content_height
}

/// A view of RGBA8 pixels (premultiplied alpha, tightly packed rows, row 0 at the top).
/// `data` is owned by the canvas and valid until the next draw or until the canvas is freed.
/// `version` goes up whenever the pixels are redrawn, so a host that keeps the previous version's texture on the
/// GPU can skip uploading when it hasn't changed.
#[repr(C)]
pub struct PincelTexture {
    pub width: u32,
    pub height: u32,
    pub data: *const u8,
    pub version: u64,
    /// The part the draw that made `version` changed; the whole texture when it was redrawn from scratch.
    pub dirty_x: u32,
    pub dirty_y: u32,
    pub dirty_width: u32,
    pub dirty_height: u32,
}

#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_draw(canvas: *mut Canvas) -> PincelTexture {
    let canvas = &mut *canvas;
    let (width, height, data) = {
        let texture = canvas.draw();
        (texture.width, texture.height, texture.data.as_ptr())
    };
    let dirty = canvas.dirty;
    PincelTexture {
        width,
        height,
        data,
        version: canvas.version,
        dirty_x: dirty.x.max(0) as u32,
        dirty_y: dirty.y.max(0) as u32,
        dirty_width: dirty.w.max(0) as u32,
        dirty_height: dirty.h.max(0) as u32,
    }
}

/// Lays out the canvas and returns ordered commands without rasterizing a texture.
/// Use this instead of `pincel_canvas_draw` for a frame, not after it: both functions process that frame's input.
/// The command array and all payload pointers are borrowed and valid until the next draw call or canvas free.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_draw_commands(canvas: *mut Canvas) -> DrawCmdList {
    let canvas = &mut *canvas;
    let (width, height, background, scale) = (canvas.width, canvas.height, canvas.background, canvas.effective_scale());
    let (commands, glyphs, font_atlas) = canvas.draw_command_frame();
    DrawCmdList {
        width,
        height,
        background,
        commands: commands.as_ptr(),
        count: commands.len(),
        glyphs: glyphs.as_ptr(),
        glyph_count: glyphs.len(),
        font_atlas,
        scale,
    }
}

// ---- Adding elements -------------------------------------------------------------------------

unsafe fn add(parent: u64, child: Element) -> u64 {
    element(parent).map_or(0, |parent| id_of(parent.add_child(child)))
}

/// `vertical` is true for a vertical stack. Returns the new child, or 0 if `parent` doesn't exist.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_stack(parent: u64, vertical: bool) -> u64 {
    add(
        parent,
        Element::stack(if vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        }),
    )
}

/// Adds a Switch (a pill that slides a knob when clicked), on or off to start with. Returns the new child, or 0 if
/// `parent` doesn't exist.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_switch(parent: u64, on: bool) -> u64 {
    add(parent, Element::switch(on))
}

/// Adds a Select with `count` options (NUL-terminated UTF-8, copied), `selected` of them picked to start with. More can be
/// added with `pincel_element_add_option`. Returns the new child, or 0 if `parent` doesn't exist.
///
/// # Safety
/// `options` must point at `count` valid NUL-terminated strings, unless `count` is 0.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_select(parent: u64, options: *const *const c_char, count: u32, selected: u32) -> u64 {
    let texts: Vec<String> = (0..count as usize).map(|i| string(*options.add(i))).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    add(parent, Element::select(&refs, selected as usize))
}

/// Adds one more option to a Select. Returns the new option (Text), or 0 if `select` isn't a Select.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_option(select: u64, text: *const c_char) -> u64 {
    let Some(el) = element(select) else { return 0 };
    if !matches!(el.widget, crate::element::Widget::Select(_)) {
        set_last_error("that element isn't a Select");
        return 0;
    }
    let id = id_of(el.add_child(Element::select_option(&string(text))));
    el.sync_options();
    id
}

/// Whether a Switch is on (false for anything else).
#[no_mangle]
pub unsafe extern "C" fn pincel_element_switch_on(el: u64) -> bool {
    element(el).is_some_and(|e| e.switch_on())
}

/// Turns a Switch on or off (it slides there). Returns false for anything else.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_switch(el: u64, on: bool) -> bool {
    element(el).is_some_and(|e| e.set_switch(on))
}

/// Which option of a Select is picked, counting from 0, or -1 for anything that isn't a Select.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_selected(el: u64) -> i32 {
    element(el).and_then(|e| e.selected()).map_or(-1, |i| i as i32)
}

/// Picks an option of a Select (and closes it). Returns false for anything else, or an option that isn't there.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_selected(el: u64, index: u32) -> bool {
    element(el).is_some_and(|e| e.set_selected(index as usize))
}

/// Whether the user just flipped this Switch or picked a different option of this Select. True for one draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_widget_changed(el: u64) -> bool {
    element(el).is_some_and(|e| e.widget_changed())
}

/// How many times as big the element is drawn, about its center (1 is as laid out), without changing the room it takes.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_scale(el: u64, scale: f32) {
    if let Some(el) = element(el) {
        set(&mut el.style.scale, if scale.is_finite() && scale > 0.0 { scale } else { 1.0 });
    }
}

/// Adds a Button, a clickable container with a look of its own. `vertical` is true to stack its children
/// vertically (the default is a row, for an icon and a label). Returns the new child, or 0 if `parent` doesn't exist.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_button(parent: u64, vertical: bool) -> u64 {
    add(
        parent,
        Element::button(if vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        }),
    )
}

/// Adds a Text child. `text` is a NUL-terminated UTF-8 string, which is copied.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_text(parent: u64, text: *const c_char) -> u64 {
    add(parent, Element::text(string(text)))
}

/// Adds an Input child. `kind` is 0 for one line of text, 1 for several lines, and 2 for a number.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_input(parent: u64, kind: u8) -> u64 {
    let kind = match kind {
        1 => InputKind::Multiline,
        2 => InputKind::Number,
        _ => InputKind::Text,
    };
    add(parent, Element::input(kind))
}

/// Adds an Image child from RGBA8 pixels (straight alpha, tightly packed rows, row 0 at the top), which are copied.
/// `rgba` must point to `width * height * 4` bytes. Returns 0, and sets the last error, if the size is 0 or too big.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_image(
    parent: u64,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> u64 {
    let Some(len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        set_last_error("image dimensions are too large");
        return 0;
    };
    if rgba.is_null() || width == 0 || height == 0 {
        set_last_error("image needs pixels and a non-zero width and height");
        return 0;
    }
    match Image::from_rgba(
        width,
        height,
        std::slice::from_raw_parts(rgba, len).to_vec(),
    ) {
        Some(image) => add(parent, Element::image(image)),
        None => {
            set_last_error("image buffer doesn't match its dimensions");
            0
        }
    }
}

/// Adds an Image child decoded from a PNG or JPEG file. `path` is a NUL-terminated UTF-8 string.
/// Returns 0, and sets the last error, if the file can't be read or decoded.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_image_file(parent: u64, path: *const c_char) -> u64 {
    match Image::from_file(&string(path)) {
        Ok(image) => add(parent, Element::image(image)),
        Err(message) => {
            set_last_error(&message);
            0
        }
    }
}

// ---- Editing the tree ------------------------------------------------------------------------

/// Removes the element, and everything inside it, from its canvas and frees them. Their ids become invalid.
/// Returns false, doing nothing, if it doesn't exist or is a canvas's root.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_remove(el: u64) -> bool {
    element_ptr(el).is_some_and(|ptr| tree::remove(ptr))
}

/// Removes everything inside the element, freeing it.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_clear_children(el: u64) {
    if let Some(el) = element(el) {
        el.clear_children();
    }
}

/// Moves the element, with what is inside it, to be child number `index` of `new_parent` (the last, for an index
/// past the end). The same parent just reorders it. Its id stays the same. Returns false, changing nothing, if either
/// doesn't exist, it is a canvas's root, or `new_parent` is the element or is inside it.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_move_to(el: u64, new_parent: u64, index: u32) -> bool {
    match (element_ptr(el), element_ptr(new_parent)) {
        (Some(el), Some(parent)) => tree::move_to(el, parent, index as usize),
        _ => false,
    }
}

/// Which child of its parent the element is, from 0. -1 if it doesn't exist or is a canvas's root.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_index(el: u64) -> i32 {
    element_ptr(el)
        .and_then(|ptr| tree::index_of(ptr))
        .map_or(-1, |i| i as i32)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_child_count(el: u64) -> u32 {
    element(el).map_or(0, |el| el.children.len() as u32)
}

/// Child number `index`, from 0. 0 if there is none.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_child_at(el: u64, index: u32) -> u64 {
    element(el)
        .and_then(|el| el.children.get(index as usize))
        .map_or(0, |child| id_of(child))
}

/// The element this one is inside. 0 for a canvas's root or an element that doesn't exist.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_parent(el: u64) -> u64 {
    element(el)
        .filter(|el| !el.parent.is_null())
        .map_or(0, |el| id_of(&*el.parent))
}

/// Gives the element a name, for `pincel_canvas_find`. Names don't have to be unique.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_id(el: u64, name: *const c_char) {
    if let Some(el) = element(el) {
        el.id = string(name);
    }
}

/// Whether the id names an element that exists.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_exists(el: u64) -> bool {
    element(el).is_some()
}

/// Hides or shows the element. A hidden element is as if it weren't in the tree (no room, no drawing, no input),
/// but it keeps its place and state.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_visible(el: u64, visible: bool) {
    if let Some(el) = element(el) {
        set(&mut el.style.visible, visible);
    }
}

// ---- Box model and colors --------------------------------------------------------------------

/// The border-box size in pixels. 0 for a dimension means "auto".
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_size(el: u64, width: u16, height: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.size.x, Some(width));
        set(&mut el.style.size.y, Some(height));
    }
}

/// The same margin on every side. Replaces any set by `pincel_element_set_margin_sides`.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_margin(el: u64, base: u16) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.margin,
            Spacing {
                base,
                ..Spacing::default()
            },
        );
    }
}

/// A margin for each side, in CSS's order.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_margin_sides(
    el: u64,
    top: u16,
    right: u16,
    bottom: u16,
    left: u16,
) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.margin,
            Spacing {
                sides: Some([top, right, bottom, left]),
                ..Spacing::default()
            },
        );
    }
}

/// The same padding on every side. Replaces any set by `pincel_element_set_padding_sides`.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_padding(el: u64, base: u16) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.padding,
            Spacing {
                base,
                ..Spacing::default()
            },
        );
    }
}

/// A padding for each side, in CSS's order.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_padding_sides(
    el: u64,
    top: u16,
    right: u16,
    bottom: u16,
    left: u16,
) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.padding,
            Spacing {
                sides: Some([top, right, bottom, left]),
                ..Spacing::default()
            },
        );
    }
}

/// For a stack: where its children go in the room left over, on x then on y (0 start, 1 center, 2 end).
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_align(el: u64, x: u8, y: u8) {
    if let Some(el) = element(el) {
        let align = |value: u8| match value {
            1 => Align::Center,
            2 => Align::End,
            _ => Align::Start,
        };
        set(&mut el.style.align_x, align(x));
        set(&mut el.style.align_y, align(y));
    }
}

/// For a stack: the space in pixels between its children.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_gap(el: u64, gap: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.gap, gap);
    }
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_border(el: u64, size: u16, color: Color) {
    if let Some(el) = element(el) {
        set(&mut el.style.border_size.base, size);
        set(&mut el.style.border_color, color);
    }
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_background(el: u64, color: Color) {
    if let Some(el) = element(el) {
        set(&mut el.style.background, color);
    }
}

/// The background while the cursor is over the element. `enabled` false goes back to the plain background.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_hover_background(el: u64, color: Color, enabled: bool) {
    if let Some(el) = element(el) {
        set(&mut el.style.hover_background, enabled.then_some(color));
    }
}

/// The background while the left button is down on the element. `enabled` false goes back to the hover one.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_pressed_background(
    el: u64,
    color: Color,
    enabled: bool,
) {
    if let Some(el) = element(el) {
        set(&mut el.style.pressed_background, enabled.then_some(color));
    }
}

/// Sets a style property by name, from text, such as `("hover:border_width", "2")` or `("padding:top", "8")`. The key
/// is a property with optional states (`hover`, `active`/`pressed`, `focus`) in any order, so `border_width:hover` works
/// too, and the value `unset` removes it. Returns false, setting `pincel_last_error`, if the key or value isn't
/// understood, and then changes nothing. See the `state_style` module for the properties.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_style(el: u64, key: *const c_char, value: *const c_char) -> bool {
    let Some(el) = element(el) else {
        set_last_error("no such element");
        return false;
    };
    match el.set_style(&string(key), &string(value)) {
        Ok(()) => true,
        Err(message) => {
            set_last_error(&message);
            false
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_corner_radius(el: u64, radius: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.corner_radius, radius);
    }
}

/// How the colors (background, border color, and the text color when set) change when they are set to something
/// else: a fade of `seconds`, or at once for 0. `easing` is 0 linear, 1 ease, 2 ease-in, 3 ease-out, 4 ease-in-out.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_transition(el: u64, seconds: f32, easing: u8) {
    if let Some(el) = element(el) {
        let easing = match easing {
            0 => Easing::Linear,
            2 => Easing::EaseIn,
            3 => Easing::EaseOut,
            4 => Easing::EaseInOut,
            _ => Easing::Ease,
        };
        set(
            &mut el.style.transition,
            Transition {
                duration: seconds.max(0.0),
                easing,
            },
        );
    }
}

// ---- Text ------------------------------------------------------------------------------------

/// Text properties are inherited: text uses the closest value set on it or an element it is inside.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_foreground(el: u64, color: Color) {
    if let Some(el) = element(el) {
        set(&mut el.style.foreground, Some(color));
    }
}

/// Font size in pixels.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_font_size(el: u64, size: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.font_size, Some(size));
    }
}

/// A font family id: 0 and 1 are the built-in sans-serif and monospace, and `pincel_font_register` gives more.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_font_family(el: u64, family: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.font_family, Some(FontFamily(family)));
    }
}

/// 100 to 900. 600 and up is drawn bold, and lower is regular.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_font_weight(el: u64, weight: u16) {
    if let Some(el) = element(el) {
        set(&mut el.style.font_weight, Some(weight));
    }
}

/// 0 is normal and 1 is italic.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_font_style(el: u64, style: u8) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.font_style,
            Some(if style == FontStyle::Italic as u8 {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            }),
        );
    }
}

/// A shadow behind text: a copy in `color`, `offset_x` and `offset_y` pixels away. A fully transparent `color` means
/// no shadow, including for text inside this element that would otherwise get one from further up.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_text_shadow(
    el: u64,
    color: Color,
    offset_x: i32,
    offset_y: i32,
) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.text_shadow,
            Some(TextShadow {
                color,
                offset_x,
                offset_y,
            }),
        );
    }
}

/// Goes back to taking the text shadow from the element's parent, which is the default.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_inherit_text_shadow(el: u64) {
    if let Some(el) = element(el) {
        set(&mut el.style.text_shadow, None);
    }
}

/// Replaces the text of a Text element, or the value of an Input. `text` is NUL-terminated UTF-8 and is copied.
/// Returns false, changing nothing, if the element isn't one of those.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_text(el: u64, text: *const c_char) -> bool {
    element(el).is_some_and(|el| el.set_text(string(text)))
}

/// Copies `text` into `buffer` (at most `capacity` bytes, including a terminating NUL, which is always written when
/// `capacity` is more than 0), and returns how many bytes the whole text is, not counting the NUL.
unsafe fn copy_out(text: &str, buffer: *mut c_char, capacity: usize) -> usize {
    if !buffer.is_null() && capacity > 0 {
        // Cut at a character boundary, so the copy is still valid UTF-8.
        let mut n = text.len().min(capacity - 1);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), buffer.cast::<u8>(), n);
        *buffer.add(n) = 0;
    }
    text.len()
}

/// Copies the text of a Text element, the value of an Input, or the spans of a rich text element put together into
/// `buffer` (at most `capacity` bytes, including a terminating NUL, which is always written when `capacity` is more
/// than 0), and returns how many bytes the whole text is, not counting the NUL. So a result of `capacity` or more means
/// it was cut short. `buffer` may be NULL to just ask the length. Returns 0 for an element with no text.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_text(
    el: u64,
    buffer: *mut c_char,
    capacity: usize,
) -> usize {
    let Some(el) = element(el) else { return 0 };
    let Some(text) = el.text_value() else {
        return 0;
    };
    copy_out(&text, buffer, capacity)
}

// ---- Fonts -----------------------------------------------------------------------------------

/// Font files in memory, for `pincel_font_register`. Only the regular face is needed: leave the others NULL, and a style
/// the family has no face for is drawn with the closest one it has.
#[repr(C)]
pub struct PincelFontFaces {
    pub regular: *const u8,
    pub regular_len: usize,
    pub italic: *const u8,
    pub italic_len: usize,
    pub bold: *const u8,
    pub bold_len: usize,
    pub bold_italic: *const u8,
    pub bold_italic_len: usize,
}

fn family_result(result: Result<FontFamily, String>) -> i32 {
    match result {
        Ok(family) => i32::from(family.0),
        Err(message) => {
            set_last_error(&message);
            -1
        }
    }
}

/// Adds a font family and returns its id, for `pincel_element_set_font_family`. The font data is copied. The name must
/// be new (ignoring case). Returns -1, and sets the last error, if a file isn't a usable font or the name is taken.
/// The built-in families are named "Sans" (0) and "Mono" (1).
#[no_mangle]
pub unsafe extern "C" fn pincel_font_register(
    name: *const c_char,
    faces: *const PincelFontFaces,
) -> i32 {
    let Some(faces) = faces.as_ref() else {
        set_last_error("no font faces given");
        return -1;
    };
    let face = |data: *const u8, len: usize| {
        (!data.is_null()).then(|| std::slice::from_raw_parts(data, len).to_vec())
    };
    family_result(font::register_family(
        &string(name),
        [
            face(faces.regular, faces.regular_len),
            face(faces.italic, faces.italic_len),
            face(faces.bold, faces.bold_len),
            face(faces.bold_italic, faces.bold_italic_len),
        ],
    ))
}

/// Like `pincel_font_register`, reading the faces from files (NUL-terminated UTF-8 paths, NULL for a face the family
/// doesn't have). TrueType and OpenType files work.
#[no_mangle]
pub unsafe extern "C" fn pincel_font_register_files(
    name: *const c_char,
    regular: *const c_char,
    italic: *const c_char,
    bold: *const c_char,
    bold_italic: *const c_char,
) -> i32 {
    let paths = [regular, italic, bold, bold_italic].map(|p| (!p.is_null()).then(|| string(p)));
    family_result(font::register_family_files(
        &string(name),
        paths.each_ref().map(|p| p.as_deref()),
    ))
}

/// One font file for `pincel_font_register_faces`.
#[repr(C)]
pub struct PincelFontFace {
    pub data: *const u8,
    pub len: usize,
    /// Which font of a TrueType Collection (`.ttc`); 0 for a plain font file.
    pub index: u32,
    /// 1 to 1000, or 0 to read it from the font.
    pub weight: u16,
    /// 0 upright, 1 italic, anything else (such as -1) to read it from the font.
    pub italic: i8,
}

/// Adds a family of any number of faces at any weights (Thin to Black, regular and italic), copying the data. The weight
/// and italic of each are read from the font unless given. A request is matched to the closest face the way CSS does, so
/// the family doesn't need every weight. Returns the family id, or -1 with the last error set.
#[no_mangle]
pub unsafe extern "C" fn pincel_font_register_faces(name: *const c_char, faces: *const PincelFontFace, count: usize) -> i32 {
    if faces.is_null() && count > 0 {
        set_last_error("no font faces given");
        return -1;
    }
    let inputs = (0..count)
        .map(|i| {
            let face = &*faces.add(i);
            if face.data.is_null() {
                return Err(format!("face {i} has no data"));
            }
            Ok(font::FaceInput {
                bytes: std::slice::from_raw_parts(face.data, face.len).into(),
                index: face.index,
                weight: (face.weight != 0).then_some(face.weight),
                italic: match face.italic {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                },
            })
        })
        .collect::<Result<Vec<_>, String>>();
    family_result(inputs.and_then(|inputs| font::register_family_faces(&string(name), inputs)))
}

/// Adds a family from a TrueType Collection (or a plain font) in memory, taking every face that belongs to one family,
/// each at the weight and style the font says. `source_family` picks which family of the collection (Inter's holds
/// "Inter" and "Inter Display"), ignoring case; NULL takes the first font's. The data is copied once, shared by
/// all faces. Returns the family id, or -1 with the last error set.
#[no_mangle]
pub unsafe extern "C" fn pincel_font_register_collection(name: *const c_char, data: *const u8, len: usize, source_family: *const c_char) -> i32 {
    if data.is_null() {
        set_last_error("no font data given");
        return -1;
    }
    let source = (!source_family.is_null()).then(|| string(source_family));
    family_result(font::register_family_collection(&string(name), std::slice::from_raw_parts(data, len).to_vec(), source.as_deref()))
}

/// The same, reading the file at `path` (NUL-terminated UTF-8).
#[no_mangle]
pub unsafe extern "C" fn pincel_font_register_collection_file(name: *const c_char, path: *const c_char, source_family: *const c_char) -> i32 {
    let source = (!source_family.is_null()).then(|| string(source_family));
    family_result(font::register_family_collection_file(&string(name), &string(path), source.as_deref()))
}

/// The id of the family with this name (ignoring case), or -1.
#[no_mangle]
pub unsafe extern "C" fn pincel_font_find(name: *const c_char) -> i32 {
    font::find_family(&string(name)).map_or(-1, |family| i32::from(family.0))
}

/// Says to draw characters `family` has no glyph for from `fallback` instead (symbols and emoji a pixel font lacks,
/// say). Pass -1 for `fallback` to remove it. Returns false if either family doesn't exist.
#[no_mangle]
pub extern "C" fn pincel_font_set_fallback(family: u16, fallback: i32) -> bool {
    let fallback = if fallback < 0 {
        None
    } else {
        match u16::try_from(fallback) {
            Ok(id) => Some(FontFamily(id)),
            Err(_) => return false,
        }
    };
    font::set_fallback(FontFamily(family), fallback)
}

/// Marks a family as a pixel font drawn on a grid of `native_size` pixels (0 for an ordinary smooth one): glyphs are
/// rasterized at that size with hard edges and enlarged by whole numbers. See `font::set_pixel_grid`.
/// Returns false if the family doesn't exist.
#[no_mangle]
pub extern "C" fn pincel_font_set_pixel_grid(family: u16, native_size: u16) -> bool {
    font::set_pixel_grid(FontFamily(family), native_size)
}

// ---- Images ----------------------------------------------------------------------------------

/// Replaces the pixels of an Image element, such as with a new frame. `rgba` is `width * height * 4` bytes, as for
/// `pincel_element_add_image`, and is copied. Returns false, changing nothing, if the element isn't an Image or the
/// size is 0.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_image(
    el: u64,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> bool {
    let Some(len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return false;
    };
    if rgba.is_null() {
        return false;
    }
    let Some(image) = Image::from_rgba(
        width,
        height,
        std::slice::from_raw_parts(rgba, len).to_vec(),
    ) else {
        return false;
    };
    element(el).is_some_and(|el| el.set_image(image))
}

/// 0 is smooth (bilinear, averaging when shrunk), and 1 is nearest (crisp pixels, for pixel art and plain copies).
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_image_filter(el: u64, filter: u8) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.image_filter,
            if filter == 1 {
                ImageFilter::Nearest
            } else {
                ImageFilter::Smooth
            },
        );
    }
}

// ---- Positioning, overflow and scrolling -----------------------------------------------------

/// 0 is in the parent's flow, 1 is absolute (against the parent's padding box, scrolls), and 2 is fixed
/// (against the whole canvas, doesn't scroll). Anything else is in the flow.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_position(el: u64, position: u8) {
    if let Some(el) = element(el) {
        let position = match position {
            1 => Position::Absolute,
            2 => Position::Fixed,
            _ => Position::Flow,
        };
        set(&mut el.style.position, position);
    }
}

/// Sets, or with `has_value` false clears, how far in from one side an out-of-flow element is placed.
/// `side` is 0 left, 1 top, 2 right, 3 bottom.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_inset(el: u64, side: u8, has_value: bool, value: i32) {
    if let Some(el) = element(el) {
        let inset = &mut el.style.inset;
        let slot = match side {
            0 => &mut inset.left,
            1 => &mut inset.top,
            2 => &mut inset.right,
            _ => &mut inset.bottom,
        };
        set(slot, has_value.then_some(value));
    }
}

/// Centers an out-of-flow element on an axis, whatever its insets say.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_inset_center(el: u64, center_x: bool, center_y: bool) {
    if let Some(el) = element(el) {
        set(&mut el.style.inset.center_x, center_x);
        set(&mut el.style.inset.center_y, center_y);
    }
}

/// What happens to children that don't fit: 0 they are drawn outside the box, 1 they are cut off at it, and 2 they are
/// cut off and the user can scroll them into view with the mouse wheel. A scrolling element needs a size on the axis
/// it scrolls on.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_overflow(el: u64, overflow: u8) {
    if let Some(el) = element(el) {
        let overflow = match overflow {
            1 => Overflow::Hidden,
            2 => Overflow::Scroll,
            _ => Overflow::Visible,
        };
        set(&mut el.style.overflow, overflow);
    }
}

/// For a scrolling element: when the content grows while it is at the end, it follows. For a chat log.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_stick_to_end(el: u64, stick: bool) {
    if let Some(el) = element(el) {
        set(&mut el.style.stick_to_end, stick);
    }
}

#[repr(C)]
pub struct PincelScroll {
    /// How far the content is scrolled left and up, in pixels.
    pub x: i32,
    pub y: i32,
    /// The most it can be scrolled, as of the last draw.
    pub max_x: i32,
    pub max_y: i32,
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_scroll(el: u64) -> PincelScroll {
    let scroll = element(el).map(|el| el.scroll).unwrap_or_default();
    PincelScroll {
        x: scroll.x,
        y: scroll.y,
        max_x: scroll.max_x,
        max_y: scroll.max_y,
    }
}

/// Scrolls a scrolling element to `(x, y)` pixels. Asking for more than the content allows is fine, and goes to the end.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_scroll(el: u64, x: i32, y: i32) {
    if let Some(el) = element(el) {
        el.set_scroll(x, y);
    }
}

#[repr(C)]
pub struct PincelRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The element's border box as of the last draw, in canvas pixels with scrolling applied (so it matches the mouse).
#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_rect(el: u64) -> PincelRect {
    let rect = element(el)
        .map(|el| el.rect)
        .unwrap_or(crate::draw_cmd::Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        });
    PincelRect {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
    }
}

// ---- Interaction, input fields and focus -----------------------------------------------------

// What the mouse did to an element as of the last `pincel_canvas_draw`. Hover and press bubble up, so a
// container is hovered whenever something in it is.

#[no_mangle]
pub unsafe extern "C" fn pincel_element_is_hovered(el: u64) -> bool {
    element(el).is_some_and(|el| el.interaction.hovered)
}

/// The left button is down, and went down on this element or inside it.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_is_pressed(el: u64) -> bool {
    element(el).is_some_and(|el| el.interaction.pressed)
}

/// The left button came up this frame over the element it went down on. True for one draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_was_clicked(el: u64) -> bool {
    element(el).is_some_and(|el| el.interaction.clicked)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_is_button_pressed(el: u64, btn: u8) -> bool {
    element(el).is_some_and(|el| el.interaction.pressed_buttons & btn != 0)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_is_button_clicked(el: u64, btn: u8) -> bool {
    element(el).is_some_and(|el| el.interaction.pressed_buttons & btn != 0)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_was_button_clicked(el: u64, btn: u8) -> bool {
    element(el).is_some_and(|el| el.interaction.clicked_buttons & btn != 0)
}

#[no_mangle]
pub unsafe extern "C" fn pincel_element_is_focused(el: u64) -> bool {
    element(el).is_some_and(|el| el.interaction.focused)
}

/// The grey text shown while an Input is empty. `text` is NUL-terminated UTF-8 and is copied.
/// Does nothing if the element isn't an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_placeholder(el: u64, text: *const c_char) {
    if let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    {
        set(&mut state.placeholder, string(text));
    }
}

/// The most characters an Input takes, or 0 for no limit. Does nothing if the element isn't an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_max_length(el: u64, max_chars: u32) {
    if let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    {
        set(
            &mut state.max_chars,
            (max_chars > 0).then_some(max_chars as usize),
        );
    }
}

/// The user changed the Input's value during the last draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_input_changed(el: u64) -> bool {
    matches!(element(el), Some(Element { kind: ElementKind::Input(state), .. }) if state.changed)
}

/// The user pressed Enter in a single-line Input during the last draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_input_submitted(el: u64) -> bool {
    matches!(element(el), Some(Element { kind: ElementKind::Input(state), .. }) if state.submitted)
}

/// Gives the element keyboard focus at the next draw, as if it were clicked. Only inputs can have focus. The key
/// press that made you ask is ignored by it, if it is still in that frame's input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_focus(el: u64) {
    if let Some(el) = element(el) {
        el.request_focus();
    }
}

/// Takes the element's keyboard focus away at the next draw, if it has it.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_blur(el: u64) {
    if let Some(el) = element(el) {
        el.request_blur();
    }
}

// ---- Pointer events and the mouse buttons ----------------------------------------------------

/// 0 the element is a target of the mouse (the default), 1 the mouse goes through it to whatever is under it, though
/// what is inside it can still be a target. Use 1 on containers that cover areas the host should still get clicks in.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_pointer_events(el: u64, mode: u8) {
    if let Some(el) = element(el) {
        set(
            &mut el.style.pointer_events,
            if mode == 1 {
                PointerEvents::None
            } else {
                PointerEvents::Auto
            },
        );
    }
}

/// The buttons that are down and went down on this element or inside it, as a mask: 1 left, 2 right, 4 middle.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_pressed_buttons(el: u64) -> u8 {
    element(el).map_or(0, |el| el.interaction.pressed_buttons)
}

/// The buttons that came up this frame over the element they went down on, as a mask: 1 left, 2 right, 4 middle.
/// A button is in it for one draw.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_clicked_buttons(el: u64) -> u8 {
    element(el).map_or(0, |el| el.interaction.clicked_buttons)
}

/// Whether the cursor is over something that takes the mouse, or a press that began on something is still held.
/// While it is, the mouse belongs to the canvas and the host shouldn't also act on it.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_wants_mouse(canvas: *const Canvas) -> bool {
    (*canvas).wants_mouse()
}

/// Sets the mouse cursor over an element (and what is inside it, unless that sets its own): a `PincelCursor`. `has_cursor`
/// false goes back to automatic, which is the cursor of what the element is inside, and an I-beam for an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_cursor(el: u64, cursor: u8, has_cursor: bool) {
    if let Some(el) = element(el) {
        let cursor = if has_cursor { crate::style::Cursor::from_u8(cursor) } else { None };
        set(&mut el.style.cursor, cursor);
    }
}

/// The cursor the canvas wants as of the last draw, as a `PincelCursor`. Apply it only while `pincel_canvas_wants_mouse`
/// is true: over nothing the mouse, and its cursor, are the host's.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_get_cursor(canvas: *const Canvas) -> u8 {
    (*canvas).cursor() as u8
}

/// Which platform's keyboard conventions text editing follows: 0 automatic (the Mac's on macOS, the standard ones
/// elsewhere), 1 standard (Ctrl is the shortcut modifier), 2 Mac (Cmd is, Option moves by word, Cmd by line).
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_shortcut_style(canvas: *mut Canvas, style: u8) {
    (*canvas).shortcut_style = match style {
        1 => crate::input::ShortcutStyle::Standard,
        2 => crate::input::ShortcutStyle::Mac,
        _ => crate::input::ShortcutStyle::Auto,
    };
}

/// Whether the last draw used the mouse wheel, as a mask: 1 horizontal, 2 vertical. A wheel the canvas didn't use is
/// the host's.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_wheel_consumed(canvas: *const Canvas) -> u8 {
    let (horizontal, vertical) = (*canvas).wheel_consumed();
    u8::from(horizontal) | (u8::from(vertical) << 1)
}

// ---- Rich text -------------------------------------------------------------------------------

/// One run of rich text. What isn't set is taken from the element's text style.
#[repr(C)]
pub struct PincelTextSpan {
    /// NUL-terminated UTF-8.
    pub text: *const c_char,
    pub has_color: bool,
    pub color: Color,
    /// 100 to 900, or 0 to take the element's.
    pub font_weight: u16,
    /// -1 takes the element's, 0 is normal, 1 is italic.
    pub font_style: i8,
    pub underline: bool,
    pub strikethrough: bool,
}

unsafe fn spans(spans: *const PincelTextSpan, count: usize) -> Vec<TextSpan> {
    if spans.is_null() {
        return Vec::new();
    }
    std::slice::from_raw_parts(spans, count)
        .iter()
        .map(|s| TextSpan {
            text: string(s.text),
            foreground: s.has_color.then_some(s.color),
            font_weight: (s.font_weight != 0).then_some(s.font_weight),
            font_style: match s.font_style {
                0 => Some(FontStyle::Normal),
                1 => Some(FontStyle::Italic),
                _ => None,
            },
            underline: s.underline,
            strikethrough: s.strikethrough,
        })
        .collect()
}

/// Adds rich text: spans that wrap together as one piece of text, each with its own color, weight, italic, underline and
/// strikethrough. The text is copied.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_add_rich_text(
    parent: u64,
    text_spans: *const PincelTextSpan,
    count: usize,
) -> u64 {
    add(parent, Element::rich(spans(text_spans, count)))
}

/// Replaces the spans of a rich text element. Returns false, changing nothing, if the element isn't one. The same
/// spans as before cost nothing.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_spans(
    el: u64,
    text_spans: *const PincelTextSpan,
    count: usize,
) -> bool {
    let new_spans = spans(text_spans, count);
    element(el).is_some_and(|el| el.set_spans(new_spans))
}

/// The index of the span of a rich text element under the point `(x, y)` (canvas pixels, like `pincel_element_get_rect`),
/// as of the last draw. Returns -1 if the point isn't on any text, or the element isn't rich text.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_span_at(el: u64, x: i32, y: i32) -> i64 {
    element(el)
        .and_then(|el| el.span_at(x, y))
        .map_or(-1, |span| span as i64)
}

// ---- Selection and the clipboard -------------------------------------------------------------

/// Selects from character `start` to `end` in an Input (counting characters, not bytes), with the caret at `end`.
/// They are clamped to the text. Does nothing for other elements.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_select(el: u64, start: u32, end: u32) {
    if let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    {
        let before = (state.anchor, state.caret);
        state.select(start as usize, end as usize);
        if (state.anchor, state.caret) != before {
            crate::dirty::invalidate();
        }
    }
}

/// The selection in an Input as character positions. Returns false, leaving the outputs alone, if nothing is selected.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_selection(
    el: u64,
    start: *mut u32,
    end: *mut u32,
) -> bool {
    let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    else {
        return false;
    };
    let Some((a, b)) = state.selection() else {
        return false;
    };
    if !start.is_null() {
        *start = a as u32;
    }
    if !end.is_null() {
        *end = b as u32;
    }
    true
}

/// Copies the selected text of an Input into `buffer`, the same way `pincel_element_get_text` does.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_selected_text(
    el: u64,
    buffer: *mut c_char,
    capacity: usize,
) -> usize {
    let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    else {
        return 0;
    };
    copy_out(&state.selected_text(), buffer, capacity)
}

/// The color behind selected text in an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_selection_color(el: u64, color: Color) {
    if let Some(el) = element(el) {
        set(&mut el.style.selection_color, color);
    }
}

/// One run of an Input's value drawn in its own color, as character positions (not bytes): `start` up to `end`.
#[repr(C)]
pub struct PincelHighlight {
    pub start: u32,
    pub end: u32,
    pub color: Color,
}

/// Replaces the colored runs of an Input's value. What they don't cover has the text color, and a later run wins where
/// they overlap. The same runs as before cost nothing. Does nothing if the element isn't an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_highlights(
    el: u64,
    items: *const PincelHighlight,
    count: usize,
) {
    let runs: Vec<crate::text_input::Highlight> = if items.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(items, count)
            .iter()
            .map(|h| crate::text_input::Highlight {
                start: h.start as usize,
                end: h.end as usize,
                color: h.color,
            })
            .collect()
    };
    if let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    {
        set(&mut state.highlights, runs);
    }
}

/// Where character `index` of an Input is on the canvas as of the last draw: the top-left of the place the caret would be
/// there, in canvas pixels, and the height of a row. Returns false, leaving the outputs alone, if the element isn't an
/// Input or hasn't been drawn. An index past the end is the end, and one that is scrolled out of view is where it would be.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_get_input_position(
    el: u64,
    index: u32,
    x: *mut i32,
    y: *mut i32,
    height: *mut i32,
) -> bool {
    let Some(Element {
        kind: ElementKind::Input(state),
        rect,
        ..
    }) = element(el)
    else {
        return false;
    };
    let g = &state.geometry;
    if g.columns.is_empty() || g.line_height <= 0 {
        return false;
    }
    let index = (index as usize).min(state.len());
    let row = g
        .row_starts
        .iter()
        .rposition(|&start| start <= index)
        .unwrap_or(0)
        .min(g.columns.len() - 1);
    let column = (index - g.row_starts[row]).min(g.columns[row].len() - 1);
    if !x.is_null() {
        *x = rect.x + g.content_dx + g.columns[row][column].round() as i32 - g.scroll_x;
    }
    if !y.is_null() {
        *y = rect.y + g.content_dy + (row as i32 - g.first_row as i32) * g.line_height;
    }
    if !height.is_null() {
        *height = g.line_height;
    }
    true
}

/// Makes an Input carry a line that is too long for it on in a row below, instead of scrolling sideways. It grows taller
/// to hold the rows. Those rows are indented by the width of `marker` (NUL-terminated UTF-8, or NULL for none), which is
/// drawn dimmed in the indent. Does nothing if the element isn't an Input.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_wrap(el: u64, wrap: bool, marker: *const c_char) {
    let marker = if marker.is_null() {
        String::new()
    } else {
        string(marker)
    };
    if let Some(Element {
        kind: ElementKind::Input(state),
        ..
    }) = element(el)
    {
        set(&mut state.wrap, wrap);
        set(&mut state.wrap_marker, marker);
    }
}

/// Gives the canvas the host's clipboard, which inputs copy to (Ctrl+C and Ctrl+X) and paste from (Ctrl+V).
/// `get` returns the clipboard's text as NUL-terminated UTF-8 that stays valid until the next call (or NULL for none),
/// and `set` puts text on it. Either may be NULL. They are called during `pincel_canvas_draw`, on the calling thread.
/// Without callbacks, copy and paste still work between inputs in the canvas.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_clipboard(
    canvas: *mut Canvas,
    get: Option<crate::clipboard::GetFn>,
    set: Option<crate::clipboard::SetFn>,
    user: *mut std::ffi::c_void,
) {
    let hooks =
        (get.is_some() || set.is_some()).then_some(crate::clipboard::Hooks { get, set, user });
    (*canvas).clipboard.set_hooks(hooks);
}

// ---- Layout files ----------------------------------------------------------------------------

/// Reports a layout problem to the caller: every mistake, one per line as `file:line:column: message`, in the last error.
fn report_load(result: Result<(), crate::markup::LoadError>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            set_last_error(&error.to_string());
            false
        }
    }
}

/// Replaces everything in the canvas with the XML layout in `xml` (`len` bytes of UTF-8; no NUL needed). `base_dir`
/// (NUL-terminated, or NULL for the current directory) is what an image's `src` is relative to. Returns false, changing
/// nothing, if the layout has any mistake; the last error then lists them all. See docs/XML.md.
///
/// # Safety
/// `canvas` must be a live canvas, and `xml` must point at `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_load_xml(
    canvas: *mut Canvas,
    xml: *const u8,
    len: usize,
    base_dir: *const c_char,
) -> bool {
    let bytes = if xml.is_null() { &[][..] } else { std::slice::from_raw_parts(xml, len) };
    let Ok(source) = std::str::from_utf8(bytes) else {
        set_last_error("<xml>:1:1: the layout isn't valid UTF-8");
        return false;
    };
    let base = if base_dir.is_null() { ".".to_string() } else { string(base_dir) };
    report_load((*canvas).load_xml(source, std::path::Path::new(&base)))
}

/// Like `pincel_canvas_load_xml`, reading the layout from a file (a NUL-terminated UTF-8 path). Images are found
/// relative to the file.
///
/// # Safety
/// `canvas` must be a live canvas.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_load_xml_file(canvas: *mut Canvas, path: *const c_char) -> bool {
    report_load((*canvas).load_xml_file(std::path::Path::new(&string(path))))
}

/// Takes the oldest event a layout raised with `emit(name)` in a trigger, writing its name and the `id` of the element
/// that raised it as NUL-terminated UTF-8 into the buffers (cut short to fit; either buffer may be NULL with a capacity of 0).
/// Returns false when there is none. Call it in a loop once a frame.
///
/// # Safety
/// `canvas` must be live, and each buffer must have room for its capacity.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_take_event(canvas: *mut Canvas, name: *mut c_char, name_capacity: usize, element: *mut c_char, element_capacity: usize) -> bool {
    let Some(event) = (*canvas).take_event() else { return false };
    let write = |text: &str, out: *mut c_char, capacity: usize| {
        if out.is_null() || capacity == 0 {
            return;
        }
        let mut n = text.len().min(capacity - 1);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), out as *mut u8, n);
        *out.add(n) = 0;
    };
    write(&event.name, name, name_capacity);
    write(&event.element, element, element_capacity);
    true
}

/// Where the responsive states change: a canvas narrower than `compact_below` (logical pixels) is `compact`, at least
/// `expanded_from` is `expanded`, and between is `medium`. 600 and 900 by default; a layout file can say its own.
///
/// # Safety
/// `canvas` must be a live canvas.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_breakpoints(canvas: *mut Canvas, compact_below: u32, expanded_from: u32) {
    (*canvas).breakpoints = (compact_below.max(1), expanded_from.max(compact_below.max(1)));
}

/// Declares which layout file is the canvas's default (a NUL-terminated UTF-8 path).
///
/// # Safety
/// `canvas` must be live and `path` NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_default_layout(canvas: *mut Canvas, path: *const c_char) {
    (*canvas).set_default_layout(string(path));
}

/// Loads the layout declared with `pincel_canvas_set_default_layout`, as `pincel_canvas_load_xml_file` does. Returns false
/// (the reason is in `pincel_last_error`) if none was declared or the file has a mistake.
///
/// # Safety
/// `canvas` must be a live canvas.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_load_default_layout(canvas: *mut Canvas) -> bool {
    report_load((*canvas).load_default_layout())
}

/// Gives the variable `name` (a NUL-terminated name, as in `<Var name>`) the value `value`, which wins over any `<Var>` of that name,
/// and loads the layout again so everything that uses `$name` follows. Returns false (the reason is in `pincel_last_error`) if the
/// layout can't load with it; nothing changes then.
///
/// # Safety
/// `canvas` must be live and the strings NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_variable(canvas: *mut Canvas, name: *const c_char, value: *const c_char) -> bool {
    report_load((*canvas).set_variable(&string(name), &string(value)))
}

/// Takes the host's value for a variable away, so the layout's own `<Var>` applies again.
///
/// # Safety
/// `canvas` must be live and `name` NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_clear_variable(canvas: *mut Canvas, name: *const c_char) -> bool {
    report_load((*canvas).clear_variable(&string(name)))
}

/// Picks which `<Variant>` of every `<Stylesheet>` is used (NULL or empty for each stylesheet's own default) and loads again.
///
/// # Safety
/// `canvas` must be live and `variant` NULL or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_set_variant(canvas: *mut Canvas, variant: *const c_char) -> bool {
    let name = string(variant);
    report_load((*canvas).set_variant(if name.is_empty() { None } else { Some(&name) }))
}

/// Loads the last layout again, reading its files again (so a changed `<Include>`d file shows up).
///
/// # Safety
/// `canvas` must be a live canvas.
#[no_mangle]
pub unsafe extern "C" fn pincel_canvas_reload(canvas: *mut Canvas) -> bool {
    report_load((*canvas).reload())
}

/// Everything a layout can say, as JSON: the elements, and every attribute with its type, group, default, description
/// and the elements it applies to. For tools such as a visual editor. NUL-terminated, and valid for the life of the
/// program.
#[no_mangle]
pub extern "C" fn pincel_markup_schema_json() -> *const c_char {
    static SCHEMA: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    SCHEMA.get_or_init(|| CString::new(crate::markup::schema_json().replace('\0', "")).unwrap_or_default()).as_ptr()
}

/// Sets one attribute exactly as the same attribute in a layout file would (`"opacity"` `"0.5"`, `"anchor:left"`
/// `"@sidebar.right"`, `"padding"` `"8 12"`), so everything a layout can say can be set from code. `base_dir` is what
/// an image's `src` is relative to (NULL for the current directory). Returns false, and sets the last error, for an
/// unknown attribute, a bad value, or one that doesn't apply to this kind of element.
///
/// # Safety
/// `name` and `value` must be NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_attribute(el: u64, name: *const c_char, value: *const c_char, base_dir: *const c_char) -> bool {
    let Some(el) = element(el) else {
        set_last_error("that element doesn't exist");
        return false;
    };
    let base = if base_dir.is_null() { ".".to_string() } else { string(base_dir) };
    match crate::markup::set_attribute(el, &string(name), &string(value), std::path::Path::new(&base)) {
        Ok(()) => true,
        Err(message) => {
            set_last_error(&message);
            false
        }
    }
}

/// How opaque the element and everything in it is: 1 as drawn, 0 invisible. Cheap enough to set every frame.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_opacity(el: u64, opacity: f32) {
    if let Some(el) = element(el) {
        set(&mut el.style.opacity, if opacity.is_nan() { 1.0 } else { opacity.clamp(0.0, 1.0) });
    }
}

/// Moves the element, and what is in it, by `(x, y)` pixels when it is drawn, without changing the room it takes.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_set_translate(el: u64, x: f32, y: f32) {
    if let Some(el) = element(el) {
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        set(&mut el.style.translate_x, finite(x));
        set(&mut el.style.translate_y, finite(y));
    }
}

/// Plays the element's keyframe animation again from the start. Does nothing if it has none.
#[no_mangle]
pub unsafe extern "C" fn pincel_element_restart_animation(el: u64) {
    if let Some(el) = element(el) {
        el.restart_animation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn c(text: &str) -> CString {
        CString::new(text).unwrap()
    }

    unsafe fn text(parent: u64, content: &str) -> u64 {
        pincel_element_add_text(parent, c(content).as_ptr())
    }

    const HEADER: &str = include_str!("../../cpp/include/Pincel/ffi.h");
    const SOURCE: &str = include_str!("ffi.rs");

    /// The names of the functions the header declares: every `pincel_*` that is followed by an opening parenthesis in a
    /// line of code (comments are skipped).
    fn declared_in_header() -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        for line in HEADER
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//") && !l.starts_with('#'))
        {
            let mut rest = line;
            while let Some(at) = rest.find("pincel_") {
                let tail = &rest[at..];
                let end = tail
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(tail.len());
                if tail[end..].trim_start().starts_with('(') {
                    names.insert(tail[..end].to_string());
                }
                rest = &tail[end..];
            }
        }
        names
    }

    /// The functions this file exports to C.
    fn exported_from_rust() -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        for line in SOURCE.lines().map(str::trim) {
            for prefix in ["pub unsafe extern \"C\" fn ", "pub extern \"C\" fn "] {
                if let Some(rest) = line.strip_prefix(prefix) {
                    names.insert(rest[..rest.find('(').unwrap()].to_string());
                }
            }
        }
        names
    }

    #[test]
    fn the_header_and_the_rust_exports_declare_the_same_functions() {
        let (header, rust) = (declared_in_header(), exported_from_rust());
        assert!(
            header.len() > 60,
            "the parser found the declarations: {}",
            header.len()
        );
        let only_header: Vec<_> = header.difference(&rust).collect();
        let only_rust: Vec<_> = rust.difference(&header).collect();
        assert!(only_header.is_empty(), "declared in ffi.h but not exported by Rust (the DLL would fail to link): {only_header:?}");
        assert!(
            only_rust.is_empty(),
            "exported by Rust but not declared in ffi.h (mods can't see them): {only_rust:?}"
        );
    }

    #[test]
    fn the_headers_abi_version_is_the_librarys() {
        let defined = HEADER
            .lines()
            .find_map(|l| l.trim().strip_prefix("#define PINCEL_ABI_VERSION"))
            .expect("ffi.h defines PINCEL_ABI_VERSION");
        let version: u32 = defined.trim().trim_end_matches('u').parse().unwrap();
        assert_eq!(version, ABI_VERSION, "bump both together");
        assert_eq!(pincel_abi_version(), ABI_VERSION);
    }

    #[test]
    fn draw_commands_are_exported_without_rasterizing_and_borrow_their_payloads() {
        unsafe {
            let canvas = pincel_canvas_new();
            pincel_canvas_set_size(canvas, 120, 40);
            let root = pincel_canvas_root(canvas);
            text(root, "first");
            text(root, "second");
            let pixel = [255, 0, 0, 255];
            pincel_element_add_image(root, pixel.as_ptr(), 1, 1);
            let frame = pincel_canvas_draw_commands(canvas);

            assert_eq!((frame.width, frame.height), (120, 40));
            assert_eq!((*canvas).paints, 0, "the command path must not rasterize");
            let commands = std::slice::from_raw_parts(frame.commands, frame.count);
            let text_commands: Vec<_> = commands
                .iter()
                .filter(|command| command.kind == 1)
                .map(|command| {
                    let text = command.payload.text_cmd;
                    let bytes = std::slice::from_raw_parts(text.text, text.text_len);
                    std::str::from_utf8(bytes).unwrap().to_string()
                })
                .collect();
            assert_eq!(text_commands, ["first", "second"]);

            let glyphs = std::slice::from_raw_parts(frame.glyphs, frame.glyph_count);
            assert!(!glyphs.is_empty(), "text commands export positioned glyph quads");
            assert!(glyphs.iter().all(|glyph| glyph.w > 0 && glyph.h > 0));
            assert!(glyphs.iter().all(|glyph| glyph.atlas_width as i32 == glyph.w && glyph.atlas_height as i32 == glyph.h));
            assert!(frame.font_atlas.version > 0 && frame.font_atlas.width > 0 && !frame.font_atlas.data.is_null());
            for command in commands.iter().filter(|command| command.kind == 1) {
                let text = command.payload.text_cmd;
                assert!(text.glyph_start + text.glyph_count <= glyphs.len());
                assert!(text.shadow_glyph_start + text.shadow_glyph_count <= glyphs.len());
            }
            let image = commands.iter().find(|command| command.kind == 2).expect("the image command").payload.image_cmd;
            assert_ne!(image.image_id, 0);
            assert_eq!((image.image_width, image.image_height), (1, 1));

            pincel_canvas_free(canvas);
            assert!(!pincel_element_exists(root));
        }
    }

    #[test]
    fn init_refuses_headers_from_a_different_version() {
        assert!(pincel_init_checked(ABI_VERSION));
        assert!(pincel_is_initialized());
        assert!(!pincel_init_checked(ABI_VERSION + 1));
        let why = unsafe { CStr::from_ptr(pincel_last_error()) }
            .to_str()
            .unwrap()
            .to_string();
        assert!(why.contains("Rebuild"), "{why}");
    }

    #[test]
    fn an_id_for_a_removed_element_is_ignored_not_followed() {
        unsafe {
            let canvas = pincel_canvas_new();
            let root = pincel_canvas_root(canvas);
            let group = pincel_element_add_stack(root, true);
            let inner = text(group, "hi");
            assert!(pincel_element_exists(group) && pincel_element_exists(inner));

            assert!(pincel_element_remove(group));
            assert!(
                !pincel_element_exists(group) && !pincel_element_exists(inner),
                "the contents went with it"
            );

            // Everything that takes a stale id does nothing, or says there is nothing there.
            pincel_element_set_margin(group, 5);
            assert!(!pincel_element_set_text(inner, c("x").as_ptr()));
            assert_eq!(pincel_element_add_stack(group, true), 0);
            assert_eq!(pincel_element_child_count(group), 0);
            assert_eq!(pincel_element_parent(inner), 0);
            assert_eq!(pincel_element_index(group), -1);
            assert!(!pincel_element_remove(group), "removing it twice");
            assert!(!pincel_element_is_hovered(group));
            assert_eq!(pincel_element_get_text(inner, std::ptr::null_mut(), 0), 0);
            assert_eq!(pincel_element_get_rect(group).w, 0);

            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn freeing_a_canvas_invalidates_all_its_ids_and_ids_are_not_reused() {
        unsafe {
            let first = pincel_canvas_new();
            let root = pincel_canvas_root(first);
            let child = pincel_element_add_stack(root, true);
            pincel_canvas_free(first);
            assert!(!pincel_element_exists(root) && !pincel_element_exists(child));

            let second = pincel_canvas_new();
            let new_root = pincel_canvas_root(second);
            let new_child = pincel_element_add_stack(new_root, true);
            assert!(
                new_root != root && new_child != child,
                "even though the memory may well be the same"
            );
            assert!(
                !pincel_element_exists(child),
                "so the old id still isn't some other element"
            );
            pincel_canvas_free(second);
        }
    }

    #[test]
    fn the_root_cannot_be_removed_and_zero_is_never_an_element() {
        unsafe {
            let canvas = pincel_canvas_new();
            let root = pincel_canvas_root(canvas);
            assert!(root != 0);
            assert!(!pincel_element_remove(root));
            assert!(!pincel_element_move_to(root, root, 0));
            assert!(pincel_element_exists(root));
            assert!(!pincel_element_exists(0));
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn elements_can_be_listed_found_and_moved_by_id() {
        unsafe {
            let canvas = pincel_canvas_new();
            let root = pincel_canvas_root(canvas);
            let a = text(root, "a");
            let b = text(root, "b");
            let group = pincel_element_add_stack(root, true);
            pincel_element_set_id(group, c("the group").as_ptr());

            assert_eq!(pincel_element_child_count(root), 3);
            assert_eq!(
                (
                    pincel_element_child_at(root, 0),
                    pincel_element_child_at(root, 2)
                ),
                (a, group)
            );
            assert_eq!(pincel_element_child_at(root, 3), 0);
            assert_eq!(pincel_canvas_find(canvas, c("the group").as_ptr()), group);
            assert_eq!(pincel_canvas_find(canvas, c("nobody").as_ptr()), 0);

            assert!(pincel_element_move_to(b, group, 0), "into the group");
            assert_eq!(
                (pincel_element_parent(b), pincel_element_index(b)),
                (group, 0)
            );
            assert_eq!(pincel_element_child_count(root), 2);
            assert!(
                !pincel_element_move_to(group, b, 0),
                "a group can't go inside what is inside it"
            );
            assert!(
                pincel_element_move_to(a, root, 99),
                "to the end of where it already is"
            );
            assert_eq!(pincel_element_index(a), 1);

            pincel_element_clear_children(group);
            assert!(!pincel_element_exists(b), "cleared");
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn text_is_copied_out_safely_and_never_cut_mid_character() {
        unsafe {
            let canvas = pincel_canvas_new();
            let root = pincel_canvas_root(canvas);
            let el = text(root, "héllo");
            assert_eq!(
                pincel_element_get_text(el, std::ptr::null_mut(), 0),
                6,
                "bytes, with é being two"
            );

            let mut buffer = [0x7f as c_char; 8];
            assert_eq!(
                pincel_element_get_text(el, buffer.as_mut_ptr(), buffer.len()),
                6
            );
            assert_eq!(CStr::from_ptr(buffer.as_ptr()).to_str().unwrap(), "héllo");

            // Room for 2 bytes and a NUL: "h" fits, and the half of é that would follow it must not be copied.
            let mut small = [0x7f as c_char; 3];
            assert_eq!(
                pincel_element_get_text(el, small.as_mut_ptr(), small.len()),
                6,
                "still says how long it really is"
            );
            assert_eq!(CStr::from_ptr(small.as_ptr()).to_str().unwrap(), "h");
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn fonts_register_by_name_and_report_why_not() {
        unsafe {
            assert_eq!(pincel_font_find(c("sans").as_ptr()), 0);
            assert_eq!(pincel_font_find(c("Mono").as_ptr()), 1);
            assert_eq!(pincel_font_find(c("Ffi Test Nothing").as_ptr()), -1);

            let jetbrains = include_bytes!("../assets/JetBrainsMono-Regular.ttf");
            let faces = PincelFontFaces {
                regular: jetbrains.as_ptr(),
                regular_len: jetbrains.len(),
                italic: std::ptr::null(),
                italic_len: 0,
                bold: std::ptr::null(),
                bold_len: 0,
                bold_italic: std::ptr::null(),
                bold_italic_len: 0,
            };
            let id = pincel_font_register(c("Ffi Test Family").as_ptr(), &faces);
            assert!(id >= 2);
            assert_eq!(pincel_font_find(c("ffi test family").as_ptr()), id);

            assert_eq!(
                pincel_font_register(c("Ffi Test Family").as_ptr(), &faces),
                -1,
                "the name is taken"
            );
            assert!(CStr::from_ptr(pincel_last_error())
                .to_str()
                .unwrap()
                .contains("already exists"));
            assert_eq!(
                pincel_font_register(c("Ffi Test Nothing").as_ptr(), std::ptr::null()),
                -1
            );

            assert!(pincel_font_set_fallback(id as u16, 0));
            assert!(pincel_font_set_fallback(id as u16, -1), "removing it");
            assert!(
                !pincel_font_set_fallback(id as u16, 60_000),
                "no such family"
            );
        }
    }

    #[test]
    fn style_setters_through_ids_take_effect_in_a_draw() {
        unsafe {
            let canvas = pincel_canvas_new();
            pincel_canvas_set_size(canvas, 100, 60);
            let root = pincel_canvas_root(canvas);
            let list = pincel_element_add_stack(root, true);
            pincel_element_set_size(list, 100, 40);
            pincel_element_set_overflow(list, 2);
            for _ in 0..4 {
                let item = pincel_element_add_stack(list, true);
                pincel_element_set_size(item, 100, 30);
            }
            pincel_canvas_draw(canvas);
            let scroll = pincel_element_get_scroll(list);
            assert_eq!(
                (scroll.max_y, pincel_element_get_rect(list).h),
                (80, 40),
                "120 of content in 40"
            );

            pincel_element_set_scroll(list, 0, 1_000);
            pincel_canvas_draw(canvas);
            assert_eq!(pincel_element_get_scroll(list).y, 80, "clamped to the end");

            pincel_element_set_visible(list, false);
            pincel_canvas_draw(canvas);
            assert_eq!(
                pincel_canvas_content_height(canvas),
                0,
                "hidden, so nothing in the page"
            );
            pincel_canvas_free(canvas);
        }
    }

    // ---- Layout files.

    fn last_error() -> String {
        unsafe { CStr::from_ptr(pincel_last_error()) }.to_string_lossy().into_owned()
    }

    unsafe fn load(canvas: *mut Canvas, xml: &str) -> bool {
        pincel_canvas_load_xml(canvas, xml.as_ptr(), xml.len(), std::ptr::null())
    }

    #[test]
    fn a_layout_can_be_loaded_found_by_id_and_replaced() {
        unsafe {
            let canvas = pincel_canvas_new();
            pincel_canvas_set_size(canvas, 200, 100);
            assert!(load(canvas, r##"<Canvas background="#102030"><Text id="hello">Hi</Text></Canvas>"##), "{}", last_error());
            let hello = pincel_canvas_find(canvas, c("hello").as_ptr());
            assert_ne!(hello, 0);
            assert_eq!((*canvas).background, Color { r: 0x10, g: 0x20, b: 0x30, a: 1.0 });

            // A second layout replaces the first, so the old handle is stale.
            assert!(load(canvas, r#"<Canvas><Stack id="other"/></Canvas>"#));
            assert!(!pincel_element_exists(hello));
            assert_ne!(pincel_canvas_find(canvas, c("other").as_ptr()), 0);
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn a_bad_layout_changes_nothing_and_lists_every_mistake() {
        unsafe {
            let canvas = pincel_canvas_new();
            assert!(load(canvas, r#"<Canvas><Stack id="keep"/></Canvas>"#));
            assert!(!load(canvas, "<Canvas>
<Stack nope=\"1\"/>
<Bogus/>
</Canvas>"));
            let error = last_error();
            assert_eq!(error.lines().count(), 2, "{error}");
            assert!(error.lines().next().unwrap().starts_with("<xml>:2:"), "{error}");
            assert_ne!(pincel_canvas_find(canvas, c("keep").as_ptr()), 0, "the old layout is still there");

            assert!(!pincel_canvas_load_xml(canvas, [0xff, 0xfe].as_ptr(), 2, std::ptr::null()));
            assert!(last_error().contains("UTF-8"));
            assert!(!pincel_canvas_load_xml_file(canvas, c("definitely/not/here.xml").as_ptr()));
            assert!(last_error().contains("definitely/not/here.xml") && last_error().contains("can't read"));
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn any_attribute_can_be_set_from_code_like_a_layout_would() {
        unsafe {
            let canvas = pincel_canvas_new();
            let root = pincel_canvas_root(canvas);
            let stack = pincel_element_add_stack(root, true);
            let set = |name: &str, value: &str| pincel_element_set_attribute(stack, c(name).as_ptr(), c(value).as_ptr(), std::ptr::null());

            assert!(set("padding", "8 12"));
            assert!(set("anchor:left", "@side.right"));
            assert!(set("shadow", "0 4 12 #00000066"));
            let el = element(stack).unwrap();
            assert_eq!(el.style.padding.resolve(), [8, 12, 8, 12]);
            assert!(!el.anchors.is_empty() && el.style.box_shadow.is_some());

            assert!(!set("paddin", "8"));
            assert!(last_error().contains("did you mean `padding`"), "{}", last_error());
            assert!(!set("padding", "lots"));
            assert!(!set("src", "a.png"), "an image attribute on a stack");
            assert!(!pincel_element_set_attribute(0, c("padding").as_ptr(), c("1").as_ptr(), std::ptr::null()));
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn opacity_and_translation_have_cheap_setters_that_clamp() {
        unsafe {
            let canvas = pincel_canvas_new();
            let stack = pincel_element_add_stack(pincel_canvas_root(canvas), true);
            pincel_element_set_opacity(stack, 2.0);
            assert_eq!(element(stack).unwrap().style.opacity, 1.0);
            pincel_element_set_opacity(stack, -1.0);
            assert_eq!(element(stack).unwrap().style.opacity, 0.0);
            pincel_element_set_opacity(stack, f32::NAN);
            assert_eq!(element(stack).unwrap().style.opacity, 1.0);
            pincel_element_set_translate(stack, 3.0, f32::INFINITY);
            let style = element(stack).unwrap().style;
            assert_eq!((style.translate_x, style.translate_y), (3.0, 0.0));

            let before = crate::dirty::revision();
            pincel_element_set_opacity(stack, 1.0);
            assert_eq!(crate::dirty::revision(), before, "setting what is already set costs nothing");
            pincel_canvas_free(canvas);
        }
    }

    #[test]
    fn the_schema_is_available_to_c() {
        let schema = unsafe { CStr::from_ptr(pincel_markup_schema_json()) }.to_str().unwrap();
        assert!(schema.starts_with("{\"version\":1") && schema.contains("\"name\":\"cornerRadius\""));
        assert_eq!(pincel_markup_schema_json(), pincel_markup_schema_json(), "one copy for the life of the program");
    }

    // ---- Switch, Select and scale.

    #[test]
    fn a_switch_and_a_select_can_be_made_read_and_set_from_c() {
        unsafe {
            let canvas = pincel_canvas_new();
            pincel_canvas_set_size(canvas, 200, 100);
            let root = pincel_canvas_root(canvas);
            let sw = pincel_element_add_switch(root, true);
            assert!(pincel_element_switch_on(sw));
            assert!(pincel_element_set_switch(sw, false) && !pincel_element_switch_on(sw));

            let (a, b) = (c("One"), c("Two"));
            let options = [a.as_ptr(), b.as_ptr()];
            let select = pincel_element_add_select(root, options.as_ptr(), 2, 1);
            assert_eq!(pincel_element_selected(select), 1);
            assert!(pincel_element_set_selected(select, 0) && !pincel_element_set_selected(select, 5));
            let extra = pincel_element_add_option(select, c("Three").as_ptr());
            assert_ne!(extra, 0);
            assert!(pincel_element_set_selected(select, 2));
            assert_eq!(pincel_element_selected(select), 2);

            // Neither is the other, and a stack is neither.
            assert!(!pincel_element_switch_on(select) && !pincel_element_set_switch(select, true));
            assert_eq!(pincel_element_selected(sw), -1);
            assert_eq!(pincel_element_add_option(sw, c("x").as_ptr()), 0);
            assert!(last_error().contains("isn't a Select"));
            assert!(!pincel_element_widget_changed(sw));
            pincel_element_set_scale(sw, 2.0);
            assert_eq!(element(sw).unwrap().style.scale, 2.0);
            pincel_element_set_scale(sw, -1.0);
            assert_eq!(element(sw).unwrap().style.scale, 1.0, "nonsense means no scaling");
            pincel_canvas_free(canvas);
        }
    }
}
