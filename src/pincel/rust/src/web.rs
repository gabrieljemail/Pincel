//! The browser entry points: the same engine, built for `wasm32-unknown-unknown`, driven from JavaScript with a handful
//! of plain functions (no wasm-bindgen). `web/pincel.js` is the glue that calls them; this is the other half.
//!
//! One canvas lives in the module. JavaScript copies the layout and any strings in with [`pincel_web_alloc`], feeds it
//! input, calls [`pincel_web_frame`] once per animation frame, and copies the pixels out to a `<canvas>`.
//!
//! ```text
//! cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown --no-default-features --features web
//! ```

use std::cell::RefCell;
use std::path::Path;

use crate::canvas::Canvas;
use crate::input::{Key, KeyAction, KeyEvent};
use crate::style::Cursor;
use crate::testing::straight_rgba;

struct Web {
    canvas: Canvas,
    mouse: (f32, f32),
    buttons: u8,
    scroll: (f32, f32),
    keys: Vec<KeyEvent>,
    text: String,
    modifiers: u8,
    pixels: Vec<u8>,
    version: u64,
    dirty: [u32; 4],
    error: String,
    event_name: String,
    event_element: String,
    staged_vars: Vec<(String, String)>,
}

thread_local! {
    static WEB: RefCell<Option<Web>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Web) -> R, otherwise: R) -> R {
    WEB.with(|w| w.borrow_mut().as_mut().map_or(otherwise, f))
}

/// Memory for JavaScript to put bytes in (the layout, a string). Give it back with [`pincel_web_free`].
#[no_mangle]
pub extern "C" fn pincel_web_alloc(len: usize) -> *mut u8 {
    let mut buffer = vec![0u8; len.max(1)];
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// # Safety
/// `ptr` and `len` must be exactly what [`pincel_web_alloc`] returned and was asked for.
#[no_mangle]
pub unsafe extern "C" fn pincel_web_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, len.max(1), len.max(1)));
}

/// Makes the canvas (replacing one that exists). `width` and `height` are in physical pixels, `scale` is the device pixel
/// ratio.
#[no_mangle]
pub extern "C" fn pincel_web_init(width: u32, height: u32, scale: f32) {
    let mut canvas = Canvas::new();
    canvas.width = width.max(1);
    canvas.height = height.max(1);
    canvas.scale = scale;
    canvas.set_time(0.0);
    WEB.with(|w| {
        *w.borrow_mut() = Some(Web {
            canvas,
            mouse: (f32::NAN, f32::NAN),
            buttons: 0,
            scroll: (0.0, 0.0),
            keys: Vec::new(),
            text: String::new(),
            modifiers: 0,
            pixels: Vec::new(),
            version: u64::MAX,
            dirty: [0; 4],
            error: String::new(),
            event_name: String::new(),
            event_element: String::new(),
            staged_vars: Vec::new(),
        });
    });
}

#[no_mangle]
pub extern "C" fn pincel_web_resize(width: u32, height: u32, scale: f32) {
    with(
        |w| {
            w.canvas.width = width.max(1);
            w.canvas.height = height.max(1);
            w.canvas.scale = scale;
        },
        (),
    );
}

/// Loads a layout (UTF-8 XML in memory). Returns false, with the mistakes in [`pincel_web_error`], if it has any; the
/// canvas is left as it was.
///
/// # Safety
/// `ptr` and `len` must describe bytes JavaScript wrote into memory from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_load(ptr: *const u8, len: usize) -> bool {
    let xml = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned();
    with(
        |w| match w.canvas.load_xml(&xml, Path::new(".")) {
            Ok(()) => {
                w.error.clear();
                w.version = u64::MAX;
                true
            }
            Err(e) => {
                w.error = e.to_string();
                false
            }
        },
        false,
    )
}

/// The mistakes from the last failed load, one per line as `line:column: message`.
#[no_mangle]
pub extern "C" fn pincel_web_error() -> *const u8 {
    with(|w| w.error.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_error_len() -> usize {
    with(|w| w.error.len(), 0)
}

/// The mouse in physical pixels from the top-left (NaN when it is outside), and the buttons down (1 left, 2 right, 4 middle).
#[no_mangle]
pub extern "C" fn pincel_web_mouse(x: f32, y: f32, buttons: u8) {
    with(
        |w| {
            w.mouse = (x, y);
            w.canvas.input.note_buttons(buttons);
            w.buttons = buttons;
        },
        (),
    );
}

/// Wheel movement in notches (positive is up and right), added up until the next frame.
#[no_mangle]
pub extern "C" fn pincel_web_wheel(dx: f32, dy: f32) {
    with(
        |w| {
            w.scroll.0 += dx;
            w.scroll.1 += dy;
        },
        (),
    );
}

/// A key (see `Key`: 1 backspace, 2 delete, 3 enter, 4 tab, 5 escape, 6-9 arrows, 10 home, 11 end, 12-13 page, 14 space,
/// 32-57 A-Z) with an action of 0 press, 1 repeat or 2 release.
#[no_mangle]
pub extern "C" fn pincel_web_key(key: u8, action: u8) {
    with(
        |w| {
            if let Some(action) = KeyAction::from_u8(action) {
                w.keys.push(KeyEvent { key: Key::from_u8(key), action });
            }
        },
        (),
    );
}

/// A typed character (a Unicode code point).
#[no_mangle]
pub extern "C" fn pincel_web_text(code_point: u32) {
    with(
        |w| {
            if let Some(c) = char::from_u32(code_point) {
                w.text.push(c);
            }
        },
        (),
    );
}

/// The modifiers held: 1 shift, 2 control, 4 alt, 8 super.
#[no_mangle]
pub extern "C" fn pincel_web_modifiers(modifiers: u8) {
    with(|w| w.modifiers = modifiers, ());
}

/// Forgets the presses that began on elements: a touch that became a drag releases without clicking.
#[no_mangle]
pub extern "C" fn pincel_web_cancel_press() {
    with(|w| w.canvas.cancel_press(), ());
}

/// Runs one frame at `seconds` (a clock that only goes forward): input, animations, layout and drawing. Returns flags:
/// 1 the picture changed (copy the pixels), 2 something is still animating (keep calling), 4 the keyboard belongs to the
/// canvas (a text field has focus), 8 the mouse is over something that takes it.
#[no_mangle]
pub extern "C" fn pincel_web_frame(seconds: f64) -> u32 {
    with(
        |w| {
            let c = &mut w.canvas;
            c.set_time(seconds);
            c.input.set_mouse(w.mouse.0, w.mouse.1, w.buttons, std::mem::take(&mut w.scroll.0), std::mem::take(&mut w.scroll.1));
            c.input.set_keyboard(std::mem::take(&mut w.keys), std::mem::take(&mut w.text), w.modifiers);
            let (version, dirty) = {
                // The picture is converted only when it changed (or its size did): converting every frame, even an idle
                // one, costs more than the drawing a static page needs.
                let drawn = c.draw_changed();
                let texture = c.draw();
                let changed_all = w.pixels.len() != texture.data.len();
                if changed_all || drawn {
                    w.pixels = if changed_all { straight_rgba(texture) } else { straight_rgba_into(texture, std::mem::take(&mut w.pixels)) };
                }
                (c.version, c.dirty)
            };
            let changed = version != w.version;
            w.version = version;
            w.dirty = [dirty.x.max(0) as u32, dirty.y.max(0) as u32, dirty.w.max(0) as u32, dirty.h.max(0) as u32];
            u32::from(changed) | u32::from(c.is_animating()) << 1 | u32::from(c.wants_keyboard()) << 2 | u32::from(c.wants_mouse()) << 3
        },
        0,
    )
}

fn straight_rgba_into(texture: &crate::raster::Texture, mut out: Vec<u8>) -> Vec<u8> {
    out.copy_from_slice(&texture.data);
    for px in out.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

/// The picture from the last frame: `width * height * 4` bytes of straight RGBA, row 0 at the top.
#[no_mangle]
pub extern "C" fn pincel_web_pixels() -> *const u8 {
    with(|w| w.pixels.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_width() -> u32 {
    with(|w| w.canvas.width, 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_height() -> u32 {
    with(|w| w.canvas.height, 0)
}

/// Part of the picture the last frame changed: 0 x, 1 y, 2 width, 3 height (in pixels). All of it, after a resize.
#[no_mangle]
pub extern "C" fn pincel_web_dirty(part: u32) -> u32 {
    with(|w| w.dirty.get(part as usize).copied().unwrap_or(0), 0)
}

/// The cursor the canvas wants, as a `Cursor` number (0 default, 1 pointer, 2 text, 3 grab, 4 grabbing, 5 not-allowed,
/// 6 crosshair, 7 ew-resize, 8 ns-resize, 9 nwse-resize, 10 nesw-resize, 11 move, 12 wait, 13 none).
#[no_mangle]
pub extern "C" fn pincel_web_cursor() -> u32 {
    with(|w| if w.canvas.wants_mouse() { w.canvas.cursor() as u32 } else { Cursor::Default as u32 }, 0)
}

/// Takes the oldest event the layout raised with `emit(name)`. Returns false when there is none; otherwise read its name and
/// the id of the element that raised it with the functions below, before the next call.
#[no_mangle]
pub extern "C" fn pincel_web_event() -> bool {
    with(
        |w| match w.canvas.take_event() {
            Some(event) => {
                w.event_name = event.name;
                w.event_element = event.element;
                true
            }
            None => false,
        },
        false,
    )
}

#[no_mangle]
pub extern "C" fn pincel_web_event_name() -> *const u8 {
    with(|w| w.event_name.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_event_name_len() -> usize {
    with(|w| w.event_name.len(), 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_event_element() -> *const u8 {
    with(|w| w.event_element.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_event_element_len() -> usize {
    with(|w| w.event_element.len(), 0)
}

/// Registers an image the page fetched and decoded, under the name a layout's `<Image src>` uses: `width * height * 4`
/// bytes of straight RGBA, row 0 at the top. Do it before loading the layout that uses it. The pixels are copied.
/// Returns false for an empty size or a wrong byte count.
///
/// # Safety
/// `name` and `pixels` must describe bytes JavaScript wrote into memory from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_image(name: *const u8, name_len: usize, width: u32, height: u32, pixels: *const u8, pixels_len: usize) -> bool {
    let name = String::from_utf8_lossy(std::slice::from_raw_parts(name, name_len)).into_owned();
    match crate::element::Image::from_rgba(width, height, std::slice::from_raw_parts(pixels, pixels_len).to_vec()) {
        Some(image) => {
            crate::element::register_image(&name, image);
            true
        }
        None => false,
    }
}

/// Sets an attribute on the element with this `id`, as `Set` does from code (`name`, `value` and `id` are UTF-8 in memory).
/// Returns false, with the reason in [`pincel_web_error`], if there is no such element or the attribute is wrong.
///
/// # Safety
/// Each pointer and length must describe bytes written from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_set(id: *const u8, id_len: usize, name: *const u8, name_len: usize, value: *const u8, value_len: usize) -> bool {
    let text = |p: *const u8, n: usize| String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned();
    let (id, name, value) = (text(id, id_len), text(name, name_len), text(value, value_len));
    with(
        |w| match w.canvas.root.find_mut(&id) {
            None => {
                w.error = format!("there is no element with the id `{id}`");
                false
            }
            Some(el) => match crate::markup::set_attribute(el, &name, &value, Path::new(".")) {
                Ok(()) => true,
                Err(e) => {
                    w.error = e;
                    false
                }
            },
        },
        false,
    )
}

fn text(p: *const u8, n: usize) -> String {
    // SAFETY: callers pass memory JavaScript wrote from `pincel_web_alloc`.
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n) }).into_owned()
}

/// Gives `<Include>` a file the page fetched, by its path relative to the layout (`parts/header.xml`). Do it before loading
/// the layout that includes it.
///
/// # Safety
/// Each pointer and length must describe bytes written from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_file(name: *const u8, name_len: usize, content: *const u8, content_len: usize) {
    crate::markup::include::register_file(&text(name, name_len), &text(content, content_len));
}

/// Registers a font family the page's layouts can name in `fontFamily` (and `<Var name="font">`, for the theme). Each
/// face is a font file's contents, TrueType or OpenType: regular is needed, and italic, bold and bold italic may be
/// empty (length 0). Returns 0, or -1 with the reason in the error (`pincel_web_error`) if a file isn't a usable font or
/// the name is taken.
///
/// # Safety
/// Each pointer and length must describe bytes written from [`pincel_web_alloc`] (or be empty).
#[no_mangle]
pub unsafe extern "C" fn pincel_web_font_register(
    name: *const u8,
    name_len: usize,
    regular: *const u8,
    regular_len: usize,
    italic: *const u8,
    italic_len: usize,
    bold: *const u8,
    bold_len: usize,
    bold_italic: *const u8,
    bold_italic_len: usize,
) -> i32 {
    let face = |p: *const u8, n: usize| (n != 0).then(|| std::slice::from_raw_parts(p, n).to_vec());
    let faces = [face(regular, regular_len), face(italic, italic_len), face(bold, bold_len), face(bold_italic, bold_italic_len)];
    match crate::font::register_family(&text(name, name_len), faces) {
        Ok(_) => 0,
        Err(e) => {
            with(|w| w.error = e, ());
            -1
        }
    }
}

/// Draws text with per-channel (LCD) coverage where the background is opaque, or in grayscale. Off by default.
#[no_mangle]
pub extern "C" fn pincel_web_set_subpixel(on: bool) {
    with(|w| {
        if w.canvas.subpixel_text != on {
            w.canvas.subpixel_text = on;
            crate::dirty::invalidate();
        }
    }, ());
}

/// Forgets every registered file (before registering the ones a reload needs).
#[no_mangle]
pub extern "C" fn pincel_web_clear_files() {
    crate::markup::include::clear_registered_files();
}

/// Stages a variable value; [`pincel_web_apply_vars`] sets everything staged with one reload.
///
/// # Safety
/// Each pointer and length must describe bytes written from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_var(name: *const u8, name_len: usize, value: *const u8, value_len: usize) {
    let pair = (text(name, name_len), text(value, value_len));
    with(|w| w.staged_vars.push(pair), ());
}

/// Sets the staged variables and loads the layout again. Returns false, with the mistakes in [`pincel_web_error`], if the layout
/// can't load with them (then nothing changed).
#[no_mangle]
pub extern "C" fn pincel_web_apply_vars() -> bool {
    with(
        |w| {
            let pairs = std::mem::take(&mut w.staged_vars);
            match w.canvas.set_variables(&pairs) {
                Ok(()) => {
                    w.error.clear();
                    w.version = u64::MAX;
                    true
                }
                Err(e) => {
                    w.error = e.to_string();
                    false
                }
            }
        },
        false,
    )
}

/// Picks the stylesheet variant (an empty name for each stylesheet's default) and loads the layout again.
///
/// # Safety
/// The pointer and length must describe bytes written from [`pincel_web_alloc`].
#[no_mangle]
pub unsafe extern "C" fn pincel_web_set_variant(name: *const u8, name_len: usize) -> bool {
    let name = text(name, name_len);
    with(
        |w| match w.canvas.set_variant(if name.is_empty() { None } else { Some(&name) }) {
            Ok(()) => {
                w.error.clear();
                w.version = u64::MAX;
                true
            }
            Err(e) => {
                w.error = e.to_string();
                false
            }
        },
        false,
    )
}

/// Whether the host composites the page's content itself, from tiles (see `pincel_web_tile_ptr`). Set it before the
/// first frame, and only when the host can draw the tiles; a page the tiles don't apply to is drawn whole as before.
#[no_mangle]
pub extern "C" fn pincel_web_set_tiled(tiled: bool) {
    with(|w| w.canvas.tiled = tiled, ());
}

/// Whether the host draws the pinned shadows itself (from `pincel_web_shadow_ptr`), so they are left out of the pinned
/// picture. A tiled host turns this on.
#[no_mangle]
pub extern "C" fn pincel_web_set_shadow_pass(on: bool) {
    with(|w| w.canvas.set_shadow_pass(on), ());
}

/// The shadow pass's list, 24 floats a shadow (see `Canvas::shadow_pass_list`). Valid until the next call.
#[no_mangle]
pub extern "C" fn pincel_web_shadow_ptr() -> *const f32 {
    with(|w| w.canvas.shadow_pass_list().as_ptr(), std::ptr::null())
}

/// How many shadows are in the shadow pass's list.
#[no_mangle]
pub extern "C" fn pincel_web_shadow_count() -> u32 {
    with(|w| (w.canvas.shadow_pass_list().len() / 24) as u32, 0)
}

/// Whether the host draws the pinned images itself (from the image pass's list), so they are left out of the pinned picture.
#[no_mangle]
pub extern "C" fn pincel_web_set_image_pass(on: bool) {
    with(|w| w.canvas.set_image_pass(on), ());
}

/// Rebuilds the image pass's list and returns how many images it has. The pointers below are valid until the next call.
#[no_mangle]
pub extern "C" fn pincel_web_image_build() -> u32 {
    with(|w| w.canvas.image_pass_list() as u32, 0)
}

/// The image pass's floats, 16 an image (see `Canvas::image_pass_list`).
#[no_mangle]
pub extern "C" fn pincel_web_image_floats_ptr() -> *const f32 {
    with(|w| w.canvas.image_pass_floats().as_ptr(), std::ptr::null())
}

/// The image pass's `[id lo, id hi, width, height]`, 4 values an image.
#[no_mangle]
pub extern "C" fn pincel_web_image_info_ptr() -> *const u32 {
    with(|w| w.canvas.image_pass_info().as_ptr(), std::ptr::null())
}

/// The pixels of image `index` in the image pass's list (straight-alpha RGBA8), or null past the end.
#[no_mangle]
pub extern "C" fn pincel_web_image_pixels_ptr(index: u32) -> *const u8 {
    with(|w| w.canvas.image_pass_pixels(index as usize).map_or(std::ptr::null(), |p| p.as_ptr()), std::ptr::null())
}

/// The number of bytes of the pixels of image `index`.
#[no_mangle]
pub extern "C" fn pincel_web_image_pixels_len(index: u32) -> u32 {
    with(|w| w.canvas.image_pass_pixels(index as usize).map_or(0, |p| p.len() as u32), 0)
}

/// Rebuilds the in-flow images the host draws over the tiles (at the scroll of the last frame) and returns how many.
/// Their pointers are valid until the next call.
#[no_mangle]
pub extern "C" fn pincel_web_content_image_build() -> u32 {
    with(|w| w.canvas.content_image_list() as u32, 0)
}

/// The in-flow images' floats, 16 an image (see `Canvas::content_image_list`).
#[no_mangle]
pub extern "C" fn pincel_web_content_image_floats_ptr() -> *const f32 {
    with(|w| w.canvas.content_image_floats().as_ptr(), std::ptr::null())
}

/// The in-flow images' `[id lo, id hi, width, height]`, 4 values an image.
#[no_mangle]
pub extern "C" fn pincel_web_content_image_info_ptr() -> *const u32 {
    with(|w| w.canvas.content_image_info().as_ptr(), std::ptr::null())
}

/// The pixels of in-flow image `index` (straight-alpha RGBA8), or null past the end.
#[no_mangle]
pub extern "C" fn pincel_web_content_image_pixels_ptr(index: u32) -> *const u8 {
    with(|w| w.canvas.content_image_pixels(index as usize).map_or(std::ptr::null(), |p| p.as_ptr()), std::ptr::null())
}

/// The number of bytes of the pixels of in-flow image `index`.
#[no_mangle]
pub extern "C" fn pincel_web_content_image_pixels_len(index: u32) -> u32 {
    with(|w| w.canvas.content_image_pixels(index as usize).map_or(0, |p| p.len() as u32), 0)
}

/// Turns the GPU path on or off (see `Canvas::gpu_content`). A host with a GPU turns it on before the first frame.
#[no_mangle]
pub extern "C" fn pincel_web_set_gpu_content(on: bool) {
    with(|w| w.canvas.set_gpu_content(on), ());
}

/// Whether the last frame was left to the GPU path (the host then draws `pincel_web_gpu_build`'s records).
#[no_mangle]
pub extern "C" fn pincel_web_gpu_active() -> bool {
    with(|w| w.canvas.gpu_active(), false)
}

/// Rebuilds the GPU records from the last frame and returns how many there are. The pointers below are valid until the
/// next call. The layouts are in `canvas.rs` (`GPU_RECORD`, `GPU_QUAD`, `GPU_IMAGE`).
#[no_mangle]
pub extern "C" fn pincel_web_gpu_build() -> u32 {
    with(|w| w.canvas.gpu_records().records as u32, 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_words_ptr() -> *const u32 {
    with(|w| w.canvas.gpu_store().words.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_quads_ptr() -> *const u32 {
    with(|w| w.canvas.gpu_store().quads.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_images_ptr() -> *const u32 {
    with(|w| w.canvas.gpu_store().images.as_ptr(), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_image_count() -> u32 {
    with(|w| (w.canvas.gpu_store().images.len() / crate::canvas::GPU_IMAGE) as u32, 0)
}

/// 0 for grayscale text, 1 for subpixel over an opaque background, 2 for subpixel averaged over a translucent one.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_text_mode() -> u32 {
    with(|w| w.canvas.gpu_store().text_mode, 0)
}

/// The index of the first pinned record. Records before it scroll with the page; the ones from it on stay fixed.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_pinned_start() -> u32 {
    with(|w| w.canvas.gpu_store().pinned_start as u32, 0)
}

/// The page's scroll in physical pixels: the records are in page coordinates, so the target shows them moved up by this.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_scroll() -> i32 {
    with(|w| w.canvas.gpu_scroll(), 0)
}

/// Counts the changes to the GPU records. A host redraws its copy of them only when this changes.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_generation() -> u32 {
    with(|w| w.canvas.gpu_generation(), 0)
}

/// The glyph atlas the quads point into: its pixels (one byte each), its width and height in bytes, and its version.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_atlas_ptr() -> *const u8 {
    with(|w| w.canvas.gpu_store().atlas.map_or(std::ptr::null(), |a| a.data), std::ptr::null())
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_atlas_width() -> u32 {
    with(|w| w.canvas.gpu_store().atlas.map_or(0, |a| a.width), 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_gpu_atlas_height() -> u32 {
    with(|w| w.canvas.gpu_store().atlas.map_or(0, |a| a.height), 0)
}

/// The atlas's version: it changes when the glyphs in it do, so the host re-uploads it. Wraps after 2^32 changes.
#[no_mangle]
pub extern "C" fn pincel_web_gpu_atlas_version() -> u32 {
    with(|w| w.canvas.gpu_store().atlas.map_or(0, |a| a.version as u32), 0)
}

/// How many glyph quads the records point into (each `GPU_QUAD` words, at `pincel_web_gpu_quads_ptr`).
#[no_mangle]
pub extern "C" fn pincel_web_gpu_quad_count() -> u32 {
    with(|w| (w.canvas.gpu_store().quads.len() / crate::canvas::GPU_QUAD) as u32, 0)
}

/// The first tile the viewport shows at the last frame, and the tile after the last one.
#[no_mangle]
pub extern "C" fn pincel_web_tile_first() -> u32 {
    with(|w| w.canvas.visible().start, 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_tile_end() -> u32 {
    with(|w| w.canvas.visible().end, 0)
}

/// The pixels of a tile: `TILE_HEIGHT` rows of the canvas's width, straight RGBA, row 0 at the top of the tile.
#[no_mangle]
pub extern "C" fn pincel_web_tile_ptr(index: u32) -> *const u8 {
    with(|w| w.canvas.tile(index).map_or(std::ptr::null(), |t| t.data.as_ptr()), std::ptr::null())
}

/// Changes every time a tile is rendered again, so a host re-uploads only the tiles whose number changed.
#[no_mangle]
pub extern "C" fn pincel_web_tile_generation(index: u32) -> u64 {
    with(|w| w.canvas.tile_generation(index), 0)
}

#[no_mangle]
pub extern "C" fn pincel_web_tile_height() -> u32 {
    crate::canvas::TILE_HEIGHT
}

/// The page's scroll at the last frame, in pixels (the tiles sit at `tile * pincel_web_tile_height() - this`).
#[no_mangle]
pub extern "C" fn pincel_web_tile_scroll() -> i32 {
    with(|w| w.canvas.tile_scroll(), 0)
}

/// The pinned picture, premultiplied RGBA, drawn over the tiles, or null when the page has no pinned parts. Its size is
/// the canvas's; it is at the top left and doesn't scroll.
#[no_mangle]
pub extern "C" fn pincel_web_fixed_ptr() -> *const u8 {
    with(|w| w.canvas.fixed_layer().map_or(std::ptr::null(), |t| t.data.as_ptr()), std::ptr::null())
}

/// Changes every time the pinned picture is drawn again.
#[no_mangle]
pub extern "C" fn pincel_web_fixed_generation() -> u64 {
    with(|w| w.canvas.fixed_generation(), 0)
}

/// Full layouts run so far, for one cause (an index into `canvas::LAYOUT_CAUSES`). Returned as a number, not a 64-bit integer.
#[no_mangle]
pub extern "C" fn pincel_web_layout_cause(index: u32) -> f64 {
    with(|w| w.canvas.layout_causes.get(index as usize).copied().unwrap_or(0) as f64, 0.0)
}

/// Full layouts run so far. A patched change (a colour, an opacity or a scale) doesn't add one.
#[no_mangle]
pub extern "C" fn pincel_web_layouts() -> u64 {
    with(|w| w.canvas.layouts, 0)
}

/// Memory in bytes, by `part`: 0 the module's linear memory (it only grows), 1 the canvas's whole-page picture, 2 the
/// tiles it keeps, 3 how many tiles, 4 the converted picture handed to the host.
#[no_mangle]
pub extern "C" fn pincel_web_memory(part: u32) -> f64 {
    #[cfg(target_arch = "wasm32")]
    if part == 0 {
        return (core::arch::wasm32::memory_size(0) * 65536) as f64;
    }
    with(
        |w| {
            let (texture, tiles, count) = w.canvas.picture_bytes();
            match part {
                1 => texture as f64,
                2 => tiles as f64,
                3 => count as f64,
                4 => w.pixels.capacity() as f64,
                _ => 0.0,
            }
        },
        0.0,
    )
}
