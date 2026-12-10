use std::cell::Cell;
use std::path::Path;

use crate::clipboard::Clipboard;
use crate::dirty;
use crate::draw_cmd::{text_px, DrawCmd, DrawCmdFfi, DrawCmdFontAtlas, DrawCmdGlyphQuad, Rect, DRAW_GLYPH_SUBPIXEL};
use crate::element::{Element, ElementKind, Orientation};
use crate::font::{glyph_box_origin, glyph_origin, FontKey, Fonts};
use crate::input::{Input, ShortcutStyle, UpdateCtx, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT};
use crate::layout::{layout, outer_size, View};
use crate::markup::{self, Diagnostic, LoadError, Page};
use crate::raster::{cmd_bounds, Texture};
use crate::registry;
use crate::style::{BoxShadow, Color, Cursor, Overflow, PointerEvents, Position, TextShadow, TextStyle};

/// The mouse buttons that are tracked, in the order of `press_targets`.
const BUTTONS: [u8; 3] = [BUTTON_LEFT, BUTTON_RIGHT, BUTTON_MIDDLE];

/// How far one notch of the mouse wheel scrolls, in pixels.
const DEFAULT_SCROLL_STEP: f32 = 48.0;

/// How long a smooth scroll takes to (nearly) arrive, in seconds.
const DEFAULT_SMOOTH_SCROLL_TIME: f32 = 0.18;

/// Whether a wheel movement is made of whole notches, as a mouse wheel's is, and so can be eased. Anything with a
/// fraction in it comes from a touchpad or a high-resolution wheel, which already reports smooth movement.
fn is_notches(wheel: f32) -> bool {
    wheel != 0.0 && (wheel - wheel.round()).abs() < 0.01
}

/// The height of a tile of the page's content, in pixels.
pub const TILE_HEIGHT: u32 = 256;

/// What the pinned picture was drawn for. Any change to it draws it again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct FixedKey {
    width: u32,
    height: u32,
    fonts: u64,
    subpixel: bool,
    shadow_pass: bool,
    image_pass: bool,
}

/// Why a full layout ran: the first one, a new size or scale, an element animating its layout (position, size or a
/// discrete state), any other edit to the tree (state styles, focus, set attributes), or a colour, opacity or scale
/// change that couldn't be patched into the commands.
pub const LAYOUT_CAUSES: [&str; 5] = ["first", "size", "animated", "tree", "unpatched"];

/// What the tiles were rendered for. Any change to it drops them all.
#[derive(Clone, Debug, PartialEq)]
struct TileKey {
    width: u32,
    height: u32,
    background: Color,
    fonts: u64,
    gpu: bool,
}

/// Words in one GPU record (see [`Canvas::gpu_records`]). The browser loader reads these offsets, so change them together:
///
/// | word | box (kind 0)            | text (kind 1)                  | image (kind 2)                   |
/// |------|-------------------------|--------------------------------|----------------------------------|
/// | 0    | 0                       | 1                              | 2                                |
/// | 1    | has clip                | has clip                       | has clip                         |
/// | 2-5  | clip x, y, w, h (i32)   | clip x, y, w, h (i32)          | clip x, y, w, h (i32)            |
/// | 6-9  | rect x, y, w, h (i32)   | shadow glyph start, count, glyph start, count | rect x, y, w, h (i32) |
/// | 10-13| background (f32 rgba)   | colour (f32 rgba)              | radii tl, tr, br, bl (u32)       |
/// | 14-17| border colour (f32 rgba)| shadow colour (f32 rgba)       | opacity (f32), filter, image index |
/// | 18-21| border top, right, bottom, left (u32) | -                | -                                |
/// | 22-25| radii tl, tr, br, bl (u32) | -                           | -                                |
///
/// Kind 3 is the page's background, first when there is one: its colour is at words 10-13 and it draws nothing, since the
/// loader clears the target to it. Rects, clips and glyph quads are in page coordinates: the target shows the page from
/// [`Canvas::gpu_scroll`] down, so a scroll changes no record. A record with no clip has the clip [`NO_CLIP`].
///
/// Colours are straight (not premultiplied), 0 to 1, and each channel is `byte / 255` except alpha.
pub const GPU_RECORD: usize = 32;
/// The clip of a record with none: far bigger than any page, so it never clips and never depends on the scroll.
const NO_CLIP: Rect = Rect { x: -1_000_000, y: -1_000_000, w: 2_000_000, h: 2_000_000 };
/// Words in one glyph quad: x, y, w, h, the atlas x and y, the flags, and a spare.
pub const GPU_QUAD: usize = 8;
/// Words in one image: the pixels' address in wasm memory, their length, the id's two words, width and height.
pub const GPU_IMAGE: usize = 6;

/// The flat lists a GPU path draws from. See [`Canvas::gpu_records`].
#[derive(Default)]
pub struct GpuRecords {
    /// `records` records of [`GPU_RECORD`] words, in paint order.
    pub words: Vec<u32>,
    /// The glyph quads of every text command (the records' glyph ranges index them), [`GPU_QUAD`] words each.
    pub quads: Vec<u32>,
    /// The images the records refer to, [`GPU_IMAGE`] words each.
    pub images: Vec<u32>,
    /// The glyph atlas the quads point into.
    pub atlas: Option<DrawCmdFontAtlas>,
    /// 0 for grayscale text, 1 for subpixel over an opaque background (three passes), 2 for subpixel averaged over a
    /// translucent one.
    pub text_mode: u32,
    /// How many records there are.
    pub records: usize,
    /// The first record of the pinned commands (boxes and text): they are drawn after the page's, without its scroll.
    /// Pinned images and shadows are drawn by the host (see `drawPinned`), so they have no records.
    pub pinned_start: usize,
}

/// A set of elements that should be drawn to the screen, and the texture they are drawn into.
///
/// Each frame, the host gives the canvas its input (the fields of [`Canvas::input`]) and calls either
/// [`Canvas::draw`] or [`Canvas::draw_commands`].
pub struct Canvas {
    pub background: Color,
    /// The text properties the root inherits, so this is where the default `foreground` comes from.
    pub text: TextStyle,
    /// The top of the element tree. Always a vertical stack.
    pub root: Box<Element>,
    /// The size of the texture and of the screen it is for, in physical pixels (your framebuffer's size). Layout, and
    /// everything else the elements see, is in logical pixels: this divided by [`Canvas::effective_scale`].
    pub width: u32,
    pub height: u32,
    /// Physical pixels per logical pixel: the display's scale (2.0 for Retina, 1.25 for 125%) times whatever scale the
    /// user asked of your UI. Everything in the tree (sizes, margins, font sizes, positions, scrolling, element rects)
    /// is in logical pixels, and the mouse the host gives in `input` is in physical ones, which the canvas converts.
    /// A scale that isn't a positive number counts as 1. It can change between frames, such as when a window is moved
    /// to another display.
    pub scale: f32,
    /// Rounds the scale down to a whole number (and never below 1) for screens made of pixel art and bitmap fonts,
    /// which blur at a scale like 1.25. At a scale of 1.5 everything is drawn at 1, and the canvas takes up the whole
    /// texture, so there is more logical room rather than empty margin. See also [`crate::font::set_pixel_grid`].
    pub snap_scale: bool,
    /// Draws text with subpixel (LCD) antialiasing in the software rasterizer, where the background is opaque.
    /// Off by default. See [`crate::font::Fonts::subpixel`].
    pub subpixel_text: bool,
    /// Where the responsive states change, in logical pixels: narrower than `.0` is `compact`, at least `.1` is
    /// `expanded`, and between is `medium`. See [`crate::state_style::StateMask`].
    pub breakpoints: (u32, u32),
    /// What a layout's `emit(...)` triggers have told the host, oldest first. Read them with [`Canvas::take_events`].
    events: std::collections::VecDeque<HostEvent>,
    /// The layout file this canvas loads when asked for its default. See [`Canvas::set_default_layout`].
    default_layout: Option<std::path::PathBuf>,
    /// What the canvas last loaded, so a change to a variable or the stylesheet variant can load it again.
    source: Option<LayoutSource>,
    /// What the host says about loads: values for variables, and the stylesheet variant.
    options: markup::LoadOptions,

    /// How far the content is scrolled up, in logical pixels. Always between 0 and the content's overflow after a draw.
    pub scroll_y: f32,
    /// Pixels scrolled per notch of the mouse wheel.
    pub scroll_step: f32,
    /// Whether a mouse wheel eases to where it is going instead of jumping a notch at a time. Only the wheel does: a
    /// touchpad (or any device whose movements aren't whole notches) is already smooth and moves the page exactly with
    /// the fingers, so it is never delayed. Off by default; hosts turn it on.
    pub smooth_scroll: bool,
    /// How long a smooth scroll takes to get (nearly) there, in seconds. 0.18 by default.
    pub smooth_scroll_time: f32,
    /// Where the page's smooth scroll is going, and what `scroll_y` was when this canvas last set it, so that a host
    /// that sets `scroll_y` itself is noticed and wins.
    scroll_target: f32,
    scroll_y_set: f32,
    scroll_clock: Option<f64>,
    scroll_gliding: bool,
    /// The height of the whole tree as of the last draw. Anything over `height` can be scrolled to.
    pub content_height: i32,

    /// What inputs copy to and paste from. Give it the host's clipboard with [`Clipboard::set_hooks`]; without one it
    /// keeps text in the canvas, so copying and pasting between its inputs still works.
    pub clipboard: Clipboard,

    /// Which platform's conventions text editing follows: whether Ctrl or Cmd is the modifier for copy and paste, and how
    /// the caret moves by word and to the ends of lines. `Auto` is the Mac's on macOS and the standard ones elsewhere.
    pub shortcut_style: ShortcutStyle,
    /// The cursor to show as of the last draw. See [`Canvas::cursor`].
    cursor: Cursor,

    /// What the host told the canvas about this frame. The per-frame parts (wheel, button edges, key events,
    /// typed text) are cleared by `draw`, once every element has seen them.
    pub input: Input,
    /// The element each mouse button (left, right, middle) went down on, until it comes back up.
    press_targets: [Option<u32>; 3],
    /// Whether the cursor is over something that takes the mouse. See [`Canvas::wants_mouse`].
    wants_mouse: bool,
    /// Whether the last draw used the wheel's vertical and horizontal movement. See [`Canvas::wheel_consumed`].
    wheel_used: (bool, bool),
    /// The element that has keyboard focus. See [`Canvas::wants_keyboard`].
    focus: Option<u32>,

    time: Option<f64>,
    epoch: Epoch,
    animating: bool,

    /// Goes up every time the texture is redrawn, so the host can tell when there are new pixels to upload.
    pub version: u64,
    /// How many times the tree has been laid out, and the texture redrawn. Frames where nothing changed add to neither.
    pub layouts: u64,
    pub paints: u64,

    // What the cached layout and texture were made from. Layout is expensive (it measures every piece of text),
    // so it is redone only when the tree changed (see `dirty`) or the width did, and moving the content for
    // scrolling is just a shift of the cached rects and commands. The texture is redrawn only when it would differ.
    laid_out_revision: Option<u64>,
    /// The rendered tiles of the page's content (see [`Canvas::visible_tiles`]), and what they were rendered for.
    tile_key: Option<TileKey>,
    /// The drawing commands the tiles were drawn from. A change to them drops only the tiles the changed commands reach.
    tile_cmds: Vec<DrawCmd>,
    /// Which commands the tiles leave out, because the host draws them over the tiles (in-flow images, with the image pass
    /// on). Computed with `tile_cmds`, and any change to it redraws the tiles it reaches.
    tile_skip: Vec<bool>,
    /// The in-flow images the host draws over the tiles, at the scroll of the last draw: 16 floats, 4 info values and
    /// the pixels, like the pinned image pass.
    content_floats: Vec<f32>,
    content_info: Vec<u32>,
    content_refs: Vec<std::sync::Arc<crate::element::Image>>,
    /// The pinned parts, drawn over the tiles on a transparent picture of their own. They don't scroll, so a scroll
    /// never draws them again; they are drawn again only when they or the canvas's size, fonts or subpixel setting change.
    fixed_tex: Texture,
    fixed_painted: Vec<DrawCmd>,
    fixed_key: Option<FixedKey>,
    fixed_gen: u64,
    /// Whether the host draws the fixed shadows itself (see [`Canvas::shadow_pass_list`]), so they are left out of the
    /// pinned picture.
    shadow_pass: bool,
    /// The shadow pass's list, rebuilt by [`Canvas::shadow_pass_list`].
    shadow_floats: Vec<f32>,
    /// Whether the host draws the pinned images itself (see `image_pass_list`).
    image_pass: bool,
    /// The image pass's list, rebuilt by `image_pass_list`: 16 floats an image, 4 info values an image, and the images
    /// themselves, which keep their pixels alive until the next rebuild.
    image_floats: Vec<f32>,
    image_info: Vec<u32>,
    image_refs: Vec<std::sync::Arc<crate::element::Image>>,
    /// The faded elements of the last layout, and the fraction of each command's alpha that its fades account for, so an
    /// opacity change can be applied without laying out again.
    fades: Vec<crate::layout::Fade>,
    /// The elements that move by themselves, with where their commands were drawn (see `Shift`).
    shifts: Vec<crate::layout::Shift>,
    /// The plain text elements, with the colour their text was drawn in (see `Paint`).
    text_paints: Vec<crate::layout::Paint>,
    out_factors: Vec<f32>,
    fixed_factors: Vec<f32>,
    /// The main box of each element that drew one at the last layout.
    boxes: Vec<crate::layout::BoxRecord>,
    /// The elements scaled at the last layout, with what they drew before the scale.
    transforms: Vec<crate::layout::Transform>,
    tiles: Vec<Option<Texture>>,
    /// How many tiles have been rendered in all, so a host can tell a tile was reused.
    pub tile_renders: u64,
    /// Full layouts by cause, in the order of [`LAYOUT_CAUSES`]. They add up to `layouts`.
    pub layout_causes: [u64; 5],
    /// The generation each tile was rendered in (`tile_renders` then), so a host can tell it changed.
    tile_gen: Vec<u64>,
    /// When set, the host composites the tiles itself: `draw` then renders only the tiles on screen, and not the whole
    /// page. The texture is then not the picture; see [`Canvas::visible`].
    pub tiled: bool,
    /// When set, a host with a GPU draws the page itself from [`Canvas::gpu_records`] instead of from tiles. Pages with
    /// a gradient box are still drawn as tiles, since the GPU path doesn't draw gradients yet.
    pub gpu_content: bool,
    /// Whether the GPU path is in use for the last draw (see `gpu_content`).
    gpu_active: bool,
    /// Counts the changes to the GPU records (see [`Canvas::gpu_generation`]).
    gpu_gen: u32,
    /// How many of the command frame's commands are in the flow (the rest are pinned).
    flow_count: usize,
    /// How many glyph quads belong to flow commands (the pinned ones come after, and do not scroll).
    flow_glyphs: usize,
    /// The command-frame indices of the box layers that pinned shadows were expanded into (drawn by the shadow pass).
    pinned_shadow_layers: Vec<usize>,
    /// The records of the last [`Canvas::gpu_records`].
    gpu: GpuRecords,
    /// The tiles the viewport shows at the last draw (empty when tiling doesn't apply).
    visible: std::ops::Range<u32>,
    laid_out_width: u32,
    laid_out_height: u32,
    laid_out_scale: f32,
    /// Whether the last layout placed something against the canvas (a `Fixed` element), so it depends on the height.
    layout_uses_viewport: bool,
    /// How far the cached rects are shifted for scrolling, in whole pixels.
    applied_scroll: i32,
    painted_size: (u32, u32),
    painted_scroll: i32,
    painted_scale: f32,
    painted_background: Color,
    painted_fonts: u64,
    /// The commands the texture currently shows, to find what a new set changes.
    painted_cmds: Vec<DrawCmd>,
    painted_fixed_cmds: Vec<DrawCmd>,
    /// The part of the texture the last draw changed. All of it when the whole canvas was redrawn.
    pub dirty: Rect,

    texture: Texture,
    fonts: Fonts,
    /// Draw commands from the last layout, where the content starts at y = 0 (before scrolling).
    cmds: Vec<DrawCmd>,
    /// Draw commands for `Fixed` elements, drawn over everything else and never scrolled.
    fixed_cmds: Vec<DrawCmd>,
    /// `cmds` and `fixed_cmds` in physical pixels, when the scale isn't 1. At a scale of 1 these are unused and the
    /// logical ones are drawn, so a canvas that doesn't scale pays nothing for scaling.
    scaled_cmds: Vec<DrawCmd>,
    scaled_fixed_cmds: Vec<DrawCmd>,
    uses_scaled: bool,
    /// Ordered, C-compatible views of the commands from the most recent command draw.
    ffi_cmds: Vec<DrawCmdFfi>,
    /// Glyph quads for the text commands in `ffi_cmds`, in the same order.
    ffi_glyphs: Vec<DrawCmdGlyphQuad>,
    /// The atlas snapshot returned with `ffi_cmds`.
    ffi_atlas: DrawCmdFontAtlas,
}

impl Canvas {
    pub fn new() -> Canvas {
        // Boxed so the root has an address that stays put, which its children's parent links and the id registry rely on.
        let mut root = Box::new(Element::stack(Orientation::Vertical));
        // Empty canvas isn't under the cursor: only what is put on it is.
        root.style.pointer_events = PointerEvents::None;
        registry::register(&mut root);
        Canvas {
            background: Color::WHITE,
            text: TextStyle::default(),
            root,
            width: 0,
            height: 0,
            scale: 1.0,
            snap_scale: false,
            subpixel_text: false,
            breakpoints: (600, 900),
            events: std::collections::VecDeque::new(),
            default_layout: None,
            source: None,
            options: markup::LoadOptions::default(),
            scroll_y: 0.0,
            scroll_step: DEFAULT_SCROLL_STEP,
            smooth_scroll: false,
            smooth_scroll_time: DEFAULT_SMOOTH_SCROLL_TIME,
            scroll_target: 0.0,
            scroll_y_set: 0.0,
            scroll_clock: None,
            scroll_gliding: false,
            content_height: 0,
            clipboard: Clipboard::default(),
            shortcut_style: ShortcutStyle::Auto,
            cursor: Cursor::Default,
            input: Input::default(),
            press_targets: [None; 3],
            wants_mouse: false,
            wheel_used: (false, false),
            focus: None,
            time: None,
            epoch: Epoch::now(),
            animating: false,
            version: 0,
            layouts: 0,
            paints: 0,
            laid_out_revision: None,
            tile_key: None,
            tile_cmds: Vec::new(),
            tile_skip: Vec::new(),
            content_floats: Vec::new(),
            content_info: Vec::new(),
            content_refs: Vec::new(),
            fixed_tex: Texture { width: 0, height: 0, data: Vec::new(), scissor: None },
            fixed_painted: Vec::new(),
            fixed_key: None,
            fixed_gen: 0,
            shadow_pass: false,
            shadow_floats: Vec::new(),
            image_pass: false,
            image_floats: Vec::new(),
            image_info: Vec::new(),
            image_refs: Vec::new(),
            fades: Vec::new(),
            shifts: Vec::new(),
            text_paints: Vec::new(),
            out_factors: Vec::new(),
            fixed_factors: Vec::new(),
            boxes: Vec::new(),
            transforms: Vec::new(),
            tiles: Vec::new(),
            tile_renders: 0,
            layout_causes: [0; 5],
            tile_gen: Vec::new(),
            tiled: false,
            gpu_content: false,
            gpu_active: false,
            gpu_gen: 0,
            flow_count: 0,
            flow_glyphs: 0,
            pinned_shadow_layers: Vec::new(),
            gpu: GpuRecords::default(),
            visible: 0..0,
            laid_out_width: 0,
            laid_out_height: 0,
            laid_out_scale: 1.0,
            layout_uses_viewport: false,
            applied_scroll: 0,
            painted_size: (0, 0),
            painted_scroll: 0,
            painted_scale: 1.0,
            painted_background: Color::WHITE,
            painted_fonts: 0,
            painted_cmds: Vec::new(),
            painted_fixed_cmds: Vec::new(),
            dirty: Rect { x: 0, y: 0, w: 0, h: 0 },
            texture: Texture::default(),
            fonts: Fonts::new(),
            cmds: Vec::new(),
            fixed_cmds: Vec::new(),
            scaled_cmds: Vec::new(),
            scaled_fixed_cmds: Vec::new(),
            uses_scaled: false,
            ffi_cmds: Vec::new(),
            ffi_glyphs: Vec::new(),
            ffi_atlas: DrawCmdFontAtlas {
                width: 0,
                height: 0,
                data: std::ptr::null(),
                version: 0,
                dirty_x: 0,
                dirty_y: 0,
                dirty_width: 0,
                dirty_height: 0,
            },
        }
    }

    /// Replaces everything in the canvas with the layout in `xml` (see `docs/XML.md`). `base_dir` is what an image's
    /// `src` is relative to. If the layout has any mistake, nothing is changed and every mistake is returned, with
    /// its line and column; otherwise the canvas has exactly what the file describes, and the animations it defines
    /// are available by name. Elements from before are gone, so ids and handles to them stop working.
    pub fn load_xml(&mut self, xml: &str, base_dir: &Path) -> Result<(), LoadError> {
        let page = markup::include::load_page(xml, base_dir, None, &self.options)?;
        self.install(page);
        self.source = Some(LayoutSource { text: xml.to_string(), base_dir: base_dir.to_path_buf(), file: None });
        Ok(())
    }

    /// [`Canvas::load_xml`] for a file. Images are found relative to the file.
    pub fn load_xml_file(&mut self, path: &Path) -> Result<(), LoadError> {
        let name = path.to_string_lossy().into_owned();
        let source = std::fs::read_to_string(path).map_err(|e| LoadError {
            file: Some(name.clone()),
            diagnostics: vec![Diagnostic { line: 0, column: 0, message: format!("can't read the file: {e}") }],
        })?;
        let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let page = markup::include::load_page(&source, &base, Some(&name), &self.options)?;
        self.install(page);
        self.source = Some(LayoutSource { text: source, base_dir: base, file: Some(path.to_path_buf()) });
        Ok(())
    }

    /// Loads what was loaded last again, reading files again (so a changed `<Include>`d file shows up). A layout that came from a
    /// file is read from it again. Changes nothing, and says why, if the layout now has a mistake; with nothing loaded yet it
    /// does nothing.
    pub fn reload(&mut self) -> Result<(), LoadError> {
        let Some(source) = self.source.clone() else { return Ok(()) };
        match source.file {
            Some(path) => self.load_xml_file(&path),
            None => self.load_xml(&source.text, &source.base_dir),
        }
    }

    /// Gives the variable `name` the value `value` from now on, which wins over a `<Var>` of that name in any layout (and exists even
    /// if no layout declares it), and loads the layout again so everything that uses `$name` follows. A way for a host, or a
    /// server pushing live updates, to drive a layout. If the layout can't load with it, nothing changes and the mistakes come back.
    pub fn set_variable(&mut self, name: &str, value: &str) -> Result<(), LoadError> {
        let before = self.options.vars.insert(name.to_string(), value.to_string());
        let result = self.reload();
        if result.is_err() {
            match before {
                Some(old) => self.options.vars.insert(name.to_string(), old),
                None => self.options.vars.remove(name),
            };
        }
        result
    }

    /// [`Canvas::set_variable`] for several at once, with one load. All or nothing.
    pub fn set_variables(&mut self, pairs: &[(String, String)]) -> Result<(), LoadError> {
        let before = self.options.vars.clone();
        for (k, v) in pairs {
            self.options.vars.insert(k.clone(), v.clone());
        }
        let result = self.reload();
        if result.is_err() {
            self.options.vars = before;
        }
        result
    }

    /// Takes the host's value for a variable away, so the layout's own `<Var>` applies again.
    pub fn clear_variable(&mut self, name: &str) -> Result<(), LoadError> {
        if self.options.vars.remove(name).is_none() {
            return Ok(());
        }
        self.reload()
    }

    /// The values the host gave for variables.
    pub fn variables(&self) -> &std::collections::BTreeMap<String, String> {
        &self.options.vars
    }

    /// Registers the element type `T` (see [`crate::element::ElementType`]) so layouts can use its tag, and loads the layout again.
    /// If it can't load with it, nothing changes and the mistakes come back.
    pub fn register_type<T: crate::element::ElementType>(&mut self) -> Result<(), LoadError> {
        let before = self.options.types.insert(T::NAME.to_string(), T::BASE.to_string());
        let result = self.reload();
        if result.is_err() {
            match before {
                Some(old) => self.options.types.insert(T::NAME.to_string(), old),
                None => self.options.types.remove(T::NAME),
            };
        }
        result
    }

    /// Picks which `<Variant>` of every stylesheet is used (`None` for each stylesheet's own `default`), and loads again. Changes
    /// nothing if the layout can't load with it.
    pub fn set_variant(&mut self, variant: Option<&str>) -> Result<(), LoadError> {
        let before = std::mem::replace(&mut self.options.variant, variant.map(str::to_string));
        let result = self.reload();
        if result.is_err() {
            self.options.variant = before;
        }
        result
    }

    pub fn variant(&self) -> Option<&str> {
        self.options.variant.as_deref()
    }

    /// Puts a loaded page in place of what the canvas holds.
    fn install(&mut self, mut page: Page) {
        for keyframes in &page.animations {
            crate::anim::define(keyframes.clone());
        }
        self.root.clear_children();
        // The root keeps its identity (its id, and the canvas's pointer to it), and takes the page root's look.
        self.root.style = page.root.style;
        self.root.kind = std::mem::replace(&mut page.root.kind, crate::element::ElementKind::Stack(Orientation::Vertical));
        self.root.animation = page.root.animation.take();
        self.root.anim_started = None;
        self.root.shown = None;
        self.root.state_styles = std::mem::take(&mut page.root.state_styles);
        self.root.triggers = std::mem::take(&mut page.root.triggers);
        self.root.trigger_flags = 0;
        self.breakpoints = page.root.breakpoints.unwrap_or((600, 900));
        for child in std::mem::take(&mut page.root.children) {
            self.root.add_child(*child);
        }
        if let Some(background) = page.background {
            self.background = background;
        }
        dirty::invalidate();
    }

    /// Whether the cursor is over something that takes the mouse (as of the last draw), or a press that began on
    /// something is still being held. While it is, a click or drag belongs to the canvas, so the host shouldn't also
    /// act on it. Over empty canvas, or an element with `pointer_events` of `None`, it is false and the host can have the
    /// mouse, which is how a HUD that covers the whole screen leaves the game clickable.
    pub fn wants_mouse(&self) -> bool {
        self.wants_mouse
    }

    /// The mouse cursor the canvas wants as of the last draw: the one set on (or inherited by) the element under the
    /// mouse, or on the one a held button was pressed on, so a drag keeps its cursor. Apply it only when
    /// [`Canvas::wants_mouse`] is true. Over nothing the mouse is the host's, and so is its cursor.
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Whether the last draw used the mouse wheel, as `(horizontal, vertical)`. It is used by a scrolling element under
    /// the cursor that could still move, or by the page when the cursor is in the canvas and the page could. A wheel the
    /// canvas didn't use (nothing could scroll, or everything is at its end, or the cursor is outside) is the host's,
    /// such as for a game's hotbar. This is separate from [`Canvas::wants_mouse`], which is about clicks.
    pub fn wheel_consumed(&self) -> (bool, bool) {
        self.wheel_used
    }

    /// Whether an element that takes keyboard input has focus. While it does, the host should treat the keyboard
    /// as Pincel's, and not also use the keys for its own shortcuts (movement keys in a game, say).
    pub fn wants_keyboard(&self) -> bool {
        self.focus.is_some()
    }

    /// Sets the canvas's clock, in seconds, which is what transitions run on. Call it every frame with a time that
    /// only goes forward, such as a game's own (so transitions pause with the game). Without it, the canvas uses a
    /// clock of its own that starts when it is created.
    pub fn set_time(&mut self, seconds: f64) {
        self.time = Some(seconds);
    }

    fn now(&self) -> f64 {
        self.time.unwrap_or_else(|| self.epoch.elapsed())
    }

    /// Whether a transition is still running as of the last draw. A host that only draws when something changed
    /// should keep drawing while this is true.
    pub fn is_animating(&self) -> bool {
        self.animating || self.scroll_gliding
    }

    /// The draw commands from the last layout, in logical pixels and before scrolling, which is how layout produced them.
    /// For tests and tools that want to look at what a tree turned into; renderers use [`Canvas::draw_commands`].
    pub fn commands(&self) -> &[DrawCmd] {
        &self.cmds
    }

    /// The scale the canvas is really drawn at: `scale`, unless it isn't a positive number (then 1), and rounded down to
    /// a whole number if `snap_scale` is set.
    pub fn effective_scale(&self) -> f32 {
        let scale = if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 };
        if self.snap_scale { scale.floor().max(1.0) } else { scale }
    }

    /// The width of the canvas in logical pixels, which is what layout is given to fit into.
    pub fn logical_width(&self) -> i32 {
        logical_len(self.width, self.effective_scale())
    }

    /// The height of the canvas in logical pixels.
    pub fn logical_height(&self) -> i32 {
        logical_len(self.height, self.effective_scale())
    }

    /// The most the content can be scrolled: how far it overflows the canvas, in logical pixels.
    pub fn max_scroll(&self) -> f32 {
        (self.content_height - self.logical_height()).max(0) as f32
    }

    /// How far the paint commands are moved up for scrolling: the logical scroll in physical pixels.
    fn paint_scroll(&self) -> i32 {
        if self.uses_scaled { (self.applied_scroll as f32 * self.effective_scale()).round() as i32 } else { self.applied_scroll }
    }

    /// Runs per-frame updates, input, and layout, returning whether layout changed. The mouse is given in physical
    /// pixels and everything inside works in logical ones, so it is converted for the duration and put back.
    fn prepare_draw(&mut self) -> bool {
        let scale = self.effective_scale();
        self.input.keyboard.mac_style = self.shortcut_style.is_mac();
        let physical = (self.input.mouse.x, self.input.mouse.y);
        self.input.mouse.x /= scale;
        self.input.mouse.y /= scale;
        let laid_out = self.prepare_draw_logical();
        (self.input.mouse.x, self.input.mouse.y) = physical;
        laid_out
    }

    fn prepare_draw_logical(&mut self) -> bool {
        // The responsive states first: they depend only on the canvas's size, and everything below reads them.
        crate::state_style::set_environment(crate::state_style::environment_for(
            self.logical_width(),
            self.logical_height(),
            self.breakpoints.0,
            self.breakpoints.1,
        ));
        // Colors first: a fade that moved a color needs the layout (which bakes colors into draw commands) redone.
        let now = self.now();
        let mut changes = Changes::default();
        let (colors_changed, moving, other) = advance_colors(&mut self.root, now, &self.text, true, &mut changes);
        self.animating = moving;
        // The wheel goes to a scrolling element under the mouse first, and only what it leaves goes to the page, which
        // takes it anywhere the cursor is in the canvas (not only over an element) if it has something to scroll.
        let (elements_used_x, elements_used_y) = self.scroll_elements();
        let mut laid_out = self.refresh_layout(colors_changed, other, &changes);
        let (logical_w, logical_h) = (self.logical_width() as f32, self.logical_height() as f32);
        let mouse = &self.input.mouse;
        let in_canvas = mouse.x >= 0.0 && mouse.x < logical_w && mouse.y >= 0.0 && mouse.y < logical_h; // False for NaN.

        // Scrolling moves the cached layout, so it needs no new layout.
        let wheel = self.input.mouse.scroll_y;
        // A host that set `scroll_y` itself (to jump somewhere) wins over where the glide was going.
        if self.scroll_y != self.scroll_y_set {
            self.scroll_target = self.scroll_y;
        }
        let max = self.max_scroll();
        self.scroll_target = self.scroll_target.clamp(0.0, max);
        let mut page_used_y = false;
        if in_canvas && wheel != 0.0 {
            if self.smooth_scroll && is_notches(wheel) {
                let target = (self.scroll_target - wheel * self.scroll_step).clamp(0.0, max);
                page_used_y = target != self.scroll_target;
                self.scroll_target = target;
            } else {
                let before = self.scroll_y;
                self.scroll_y = (self.scroll_y - wheel * self.scroll_step).clamp(0.0, max);
                self.scroll_target = self.scroll_y;
                page_used_y = self.scroll_y != before;
            }
        }
        self.wheel_used = (elements_used_x, elements_used_y || page_used_y);
        self.glide_scrolls(now);
        self.scroll_y_set = self.scroll_y;
        self.apply_scroll();

        self.update_elements();
        self.cursor = self.resolve_cursor();

        // What the mouse did to each element this draw (hovered, pressed) decides its color, so take the colors again
        // now, or a hover would only show on the draw after the one that saw the mouse.
        let mut changes = Changes::default();
        let (colors_changed, moving, other) = advance_colors(&mut self.root, now, &self.text, true, &mut changes);
        self.animating = moving;

        // An element that changed itself while reacting to input, or whose color just moved, needs the layout redone
        // before it is drawn.
        if self.refresh_layout(colors_changed, other, &changes) {
            self.apply_scroll();
            laid_out = true;
        }

        laid_out
    }

    /// Brings the canvas up to date and returns its ordered commands without rasterizing a texture.
    /// Pointer fields in the returned commands are valid until the next draw or command draw.
    pub fn draw_commands(&mut self) -> &[DrawCmdFfi] {
        self.draw_command_frame().0
    }

    /// The command frame: commands, their glyph quads, and the atlas those quads point into. All borrowed data is
    /// valid until the next draw or command draw.
    pub fn draw_command_frame(&mut self) -> (&[DrawCmdFfi], &[DrawCmdGlyphQuad], DrawCmdFontAtlas) {
        self.build_command_frame(true);
        (&self.ffi_cmds, &self.ffi_glyphs, self.ffi_atlas)
    }

    /// Fills the command frame (see [`Canvas::draw_command_frame`]) without borrowing it.
    /// `cull` drops the text outside the view. The GPU records are in page coordinates, so they are built without it.
    fn build_command_frame(&mut self, cull: bool) {
        self.prepare_draw();
        let scroll = self.paint_scroll();
        let view_height = cull.then_some(self.height as i32);
        self.ffi_cmds.clear();
        self.ffi_glyphs.clear();
        self.pinned_shadow_layers.clear();
        let (cmds, fixed_cmds) = if self.uses_scaled { (&self.scaled_cmds, &self.scaled_fixed_cmds) } else { (&self.cmds, &self.fixed_cmds) };
        let flow_len = cmds.len();
        let mut flow_end = None;
        for (index, (command, dy)) in cmds.iter().map(|cmd| (cmd, -scroll)).chain(fixed_cmds.iter().map(|cmd| (cmd, 0))).enumerate() {
            if index == flow_len && flow_end.is_none() {
                flow_end = Some(self.ffi_cmds.len());
                self.flow_glyphs = self.ffi_glyphs.len();
            }
            // The C ABI draws boxes only, so a shadow goes out as its stack of boxes (see `layout::shadow_layers`).
            if let DrawCmd::Shadow { rect, shadow, radii, clip } = command {
                let rect = Rect { y: rect.y + dy, ..*rect };
                let clip = clip.map(|c| Rect { y: c.y + dy, ..c });
                for layer in crate::layout::shadow_layers(shadow, rect, *radii, clip) {
                    if index >= flow_len {
                        self.pinned_shadow_layers.push(self.ffi_cmds.len());
                    }
                    self.ffi_cmds.push(DrawCmdFfi::from_command(&layer, 0));
                }
                continue;
            }
            let mut ffi = DrawCmdFfi::from_command(command, dy);
            if let DrawCmd::Text { x, y, text, font, font_size, scale, shadow, .. } = command {
                let (shadow_start, shadow_count, glyph_start, glyph_count) = text_glyph_ranges(
                    self.subpixel_text,
                    &mut self.fonts,
                    &mut self.ffi_glyphs,
                    *x,
                    *y + dy,
                    text,
                    *font,
                    text_px(*font_size, *scale),
                    *shadow,
                    view_height,
                );
                ffi.payload.text_cmd.shadow_glyph_start = shadow_start;
                ffi.payload.text_cmd.shadow_glyph_count = shadow_count;
                ffi.payload.text_cmd.glyph_start = glyph_start;
                ffi.payload.text_cmd.glyph_count = glyph_count;
            }
            self.ffi_cmds.push(ffi);
        }
        self.flow_count = flow_end.unwrap_or(self.ffi_cmds.len());
        if flow_end.is_none() {
            self.flow_glyphs = self.ffi_glyphs.len();
        }
        self.ffi_atlas = self.font_atlas_snapshot();
    }

    /// The flat records a GPU draws the page from, for the last command frame (see [`Canvas::gpu_records`]).
    pub fn gpu_store(&self) -> &GpuRecords {
        &self.gpu
    }

    /// Rebuilds the GPU records from the command frame: the page's background, then each flow command that can be seen
    /// (boxes, text, images), in paint order, at the scroll of the draw. Each record is [`GPU_RECORD`] words; the words
    /// are `u32`, floats as their bits. The glyph quads and the images are in their own lists, and the records index them.
    /// Pinned commands are not in it: the host draws those as it always does. Valid until the next call.
    pub fn gpu_records(&mut self) -> &GpuRecords {
        let (w, h) = (self.width as i32, self.height as i32);
        let viewport = Rect { x: 0, y: 0, w, h };
        let text_mode = if !self.subpixel_text {
            0
        } else if self.background.a >= 1.0 {
            1
        } else {
            2
        };
        let background = self.background;
        let (words, quads, images, atlas, pinned_start) = {
            self.build_command_frame(false);
            let scroll = self.paint_scroll();
            let (cmds, glyphs, atlas) = (&self.ffi_cmds[..], &self.ffi_glyphs[..], self.ffi_atlas);
            let flow = &cmds[..self.flow_count.min(cmds.len())];
            let pinned = &cmds[flow.len()..];
            let flow_glyphs = self.flow_glyphs;
            let pinned_shadows = &self.pinned_shadow_layers;
            let mut words: Vec<u32> = Vec::new();
            let mut images: Vec<u32> = Vec::new();
            let mut quads: Vec<u32> = Vec::with_capacity(glyphs.len() * GPU_QUAD);
            // Flow glyphs are in page coordinates; pinned ones are in place (they do not scroll).
            for (i, q) in glyphs.iter().enumerate() {
                let y = if i < flow_glyphs { q.y + scroll } else { q.y };
                quads.extend([q.x as u32, y as u32, q.w as u32, q.h as u32, q.atlas_x, q.atlas_y, q.flags, 0]);
            }
            let emitted = std::cell::Cell::new(0usize);
            let mut push = |kind: u32, has_clip: bool, clip: Rect, body: &[u32]| {
                let mut r = [0u32; GPU_RECORD];
                r[0] = kind;
                r[1] = u32::from(has_clip);
                r[2..6].copy_from_slice(&[clip.x as u32, clip.y as u32, clip.w as u32, clip.h as u32]);
                r[6..6 + body.len()].copy_from_slice(body);
                words.extend_from_slice(&r);
                emitted.set(emitted.get() + 1);
            };
            let color = |c: crate::style::Color| [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a].map(f32::to_bits);
            let seen = |bounds: Rect| bounds.w > 0 && bounds.h > 0;
            // The page's background is the first record (kind 3): the loader clears the target to its colour.
            if background.a > 0.0 {
                let body: Vec<u32> = [viewport.x as u32, viewport.y as u32, viewport.w as u32, viewport.h as u32]
                    .into_iter()
                    .chain(color(background))
                    .chain([0; 12])
                    .collect();
                push(3, false, NO_CLIP, &body);
            }
            let mut pinned_start = 0;
            // The flow, in page coordinates (the scroll of this draw is added back to every y), then the pinned commands in
            // place. A pinned shadow is drawn by the shadow pass, and a pinned image by the image pass, so neither has records.
            for (is_pinned, part) in [(false, flow), (true, pinned)] {
                if is_pinned {
                    pinned_start = emitted.get();
                }
                let offset = if is_pinned { 0 } else { scroll };
                let page = move |r: Rect| Rect { y: r.y + offset, ..r };
                let rect = |r: Rect| {
                    let r = page(r);
                    [r.x as u32, r.y as u32, r.w as u32, r.h as u32]
                };
                for (i, cmd) in part.iter().enumerate() {
                    if is_pinned && (pinned_shadows.binary_search(&(flow.len() + i)).is_ok() || cmd.kind == 2) {
                        continue;
                    }
                    let has_clip_and_clip = |clip: Option<Rect>| match clip {
                        Some(c) => (true, page(c)),
                        None => (false, NO_CLIP),
                    };
                    match cmd.kind {
                    0 => {
                        let b = unsafe { cmd.payload.box_cmd };
                        let clip = (b.has_clip != 0).then_some(b.clip);
                        let bounds = clip.map_or(Rect { x: b.rect.x, y: b.rect.y, w: b.rect.w, h: b.rect.h }, |c| b.rect.intersect(c));
                        if !seen(bounds) || b.has_gradient != 0 {
                            continue;
                        }
                        let body: Vec<u32> = rect(b.rect)
                            .into_iter()
                            .chain(color(b.background))
                            .chain(color(b.border_color))
                            .chain(b.border.map(|v| v as u32))
                            .chain(b.radii.map(|v| v as u32))
                            .collect();
                        let (has, c) = has_clip_and_clip(clip);
                        push(0, has, c, &body);
                    }
                    1 => {
                        let t = unsafe { cmd.payload.text_cmd };
                        if t.glyph_count == 0 && t.shadow_glyph_count == 0 {
                            continue;
                        }
                        let clip = (t.has_clip != 0).then_some(t.clip);
                        let body: Vec<u32> = [t.shadow_glyph_start as u32, t.shadow_glyph_count as u32, t.glyph_start as u32, t.glyph_count as u32]
                            .into_iter()
                            .chain(color(t.color))
                            .chain(color(t.shadow.color))
                            .collect();
                        let (has, c) = has_clip_and_clip(clip);
                        push(1, has, c, &body);
                    }
                    2 => {
                        let im = unsafe { cmd.payload.image_cmd };
                        let clip = (im.has_clip != 0).then_some(im.clip);
                        let bounds = clip.map_or(im.rect, |c| im.rect.intersect(c));
                        if !seen(bounds) {
                            continue;
                        }
                        let index = (images.len() / GPU_IMAGE) as u32;
                        images.extend([im.image_data as usize as u32, im.image_len as u32, im.image_id as u32, (im.image_id >> 32) as u32, im.image_width, im.image_height]);
                        let body: Vec<u32> = rect(im.rect)
                            .into_iter()
                            .chain(im.radii.map(|v| v as u32))
                            .chain([im.opacity.to_bits(), u32::from(im.filter), index])
                            .collect();
                        let (has, c) = has_clip_and_clip(clip);
                        push(2, has, c, &body);
                    }
                    _ => {}
                    }
                }
            }
            (words, quads, images, atlas, pinned_start)
        };
        if words != self.gpu.words || quads != self.gpu.quads || images != self.gpu.images {
            self.gpu_gen = self.gpu_gen.wrapping_add(1);
        }
        self.gpu = GpuRecords {
            records: words.len() / GPU_RECORD,
            words,
            quads,
            images,
            atlas: Some(atlas),
            text_mode,
            pinned_start,
        };
        &self.gpu
    }

    /// The atlas as the command frame sees it, and clears the dirty region it reports.
    fn font_atlas_snapshot(&mut self) -> DrawCmdFontAtlas {
        let atlas = &mut self.fonts.atlas;
        let (dirty_x, dirty_y, dirty_width, dirty_height) = atlas.take_dirty().unwrap_or((0, 0, 0, 0));
        DrawCmdFontAtlas {
            width: atlas.width,
            height: atlas.height,
            data: atlas.data.as_ptr(),
            version: atlas.version(),
            dirty_x,
            dirty_y,
            dirty_width,
            dirty_height,
        }
    }

    /// Brings the canvas up to date, and returns its texture, which is valid until the next call.
    ///
    /// Elements always get to see the input and the mouse state is always current, but the expensive parts happen
    /// only when needed: layout when the tree or the width changed, and rasterizing when the result would look
    /// different (it was laid out again, scrolled, or resized). A call where nothing changed costs almost nothing,
    /// and `version` stays the same, so the host can skip uploading.
    /// The tiles of the page's content that the viewport shows at the page's current scroll, plus one more on each side,
    /// rendering the ones not already rendered. Tiles stay until the layout, size, background or fonts change, so a
    /// scroll only renders the tiles it newly reveals. The pinned parts are not in the tiles: they are drawn over them
    /// by [`Canvas::fixed_layer`]. Empty when tiling doesn't apply, in which case the whole page is drawn as before.
    pub fn visible_tiles(&mut self) -> std::ops::Range<u32> {
        // Drawn from whichever list the canvas draws from: at a scale other than 1 that is the physical one, and the
        // scroll and content are in physical pixels too.
        let cmds = if self.uses_scaled { &self.scaled_cmds } else { &self.cmds };
        let gpu = self.gpu_content && !cmds.iter().any(|c| matches!(c, DrawCmd::Box { gradient: Some(_), .. }));
        self.gpu_active = gpu;
        let basics_same = self.tile_key.as_ref().is_some_and(|k| {
            k.width == self.width && k.height == self.height && k.background == self.background && k.fonts == crate::font::library_revision() && k.gpu == gpu
        });
        // The GPU path draws the in-flow images itself, so none are left to the host's image pass.
        let skip_on = self.image_pass && !gpu;
        if !basics_same {
            self.tiles.clear();
            self.tile_gen.clear();
            self.tile_key = Some(TileKey { width: self.width, height: self.height, background: self.background, fonts: crate::font::library_revision(), gpu });
            self.tile_cmds.clone_from(cmds);
            self.tile_skip = content_skip(cmds, skip_on, &mut self.fonts);
        } else if self.tile_cmds != *cmds {
            let skip = content_skip(cmds, skip_on, &mut self.fonts);
            // A colour that fades, or a hover that changes a fill, changes a few commands, not the page. Only the tiles
            // those commands reach are drawn again; the rest are kept. A command that moved or was inserted changes
            // everything after it, which is what its old and new bounds cover too.
            let mut changed = Vec::new();
            for i in 0..cmds.len().max(self.tile_cmds.len()) {
                let (now, before) = (cmds.get(i), self.tile_cmds.get(i));
                // A command that starts or stops being drawn by the host changes its tiles too, even when it is the same.
                if now == before && skip.get(i) == self.tile_skip.get(i) {
                    continue;
                }
                for cmd in now.into_iter().chain(before) {
                    changed.push(cmd_bounds(cmd, 0, &mut self.fonts));
                }
            }
            for (index, tile) in self.tiles.iter_mut().enumerate() {
                let top = index as i64 * i64::from(TILE_HEIGHT);
                let bottom = top + i64::from(TILE_HEIGHT);
                let reached = changed.iter().any(|r| r.w > 0 && r.h > 0 && i64::from(r.y) < bottom && i64::from(r.y + r.h) > top);
                if reached {
                    *tile = None;
                }
            }
            self.tile_cmds.clone_from(cmds);
            self.tile_skip = skip;
        }
        if gpu {
            self.visible = 0..0;
            return 0..0;
        }
        let content = if self.uses_scaled { (self.content_height as f32 * self.effective_scale()).ceil() as u32 } else { self.content_height.max(0) as u32 };
        let top = self.painted_scroll.max(0) as u32;
        let first = (top / TILE_HEIGHT).saturating_sub(1);
        let last = (((top + self.height) / TILE_HEIGHT) + 2).min(content.div_ceil(TILE_HEIGHT));
        for index in first..last {
            if self.tiles.len() <= index as usize {
                self.tiles.resize_with(index as usize + 1, || None);
            }
            if self.tiles[index as usize].is_none() {
                let tile = self.render_content_tile(index, TILE_HEIGHT);
                self.tiles[index as usize] = Some(tile);
                self.tile_renders += 1;
                if self.tile_gen.len() <= index as usize {
                    self.tile_gen.resize(index as usize + 1, 0);
                }
                self.tile_gen[index as usize] = self.tile_renders;
            }
        }
        // Tiles the viewport no longer needs are dropped, so the cache is the visible rows plus the margin however long the
        // page is. Scrolling back renders them again, which costs one tile's drawing.
        for (index, tile) in self.tiles.iter_mut().enumerate() {
            if (index as u32) < first || index as u32 >= last {
                *tile = None;
            }
        }
        first..last
    }

    /// Bytes the canvas holds for pictures: the whole-page texture, and the tiles kept (with how many there are).
    pub fn picture_bytes(&self) -> (usize, usize, usize) {
        let tiles = self.tiles.iter().flatten();
        (self.texture.data.capacity(), tiles.clone().map(|t| t.data.capacity()).sum(), tiles.count())
    }

    /// The page's scroll at the last draw, in pixels: the tiles are placed at `tile * TILE_HEIGHT - this`.
    pub fn tile_scroll(&self) -> i32 {
        self.painted_scroll
    }

    /// The generation of a tile: it changes every time the tile is rendered again.
    pub fn tile_generation(&self, index: u32) -> u64 {
        self.tile_gen.get(index as usize).copied().unwrap_or(0)
    }

    /// The tiles the viewport shows at the last draw, when the canvas is tiled.
    pub fn visible(&self) -> std::ops::Range<u32> {
        self.visible.clone()
    }

    /// A tile rendered by [`Canvas::visible_tiles`], if it is still there.
    pub fn tile(&self, index: u32) -> Option<&Texture> {
        self.tiles.get(index as usize).and_then(Option::as_ref)
    }

    /// The pinned parts as a picture with a transparent background, premultiplied, to be drawn over the tiles. `None`
    /// when the page has no pinned parts (then the tiles are the whole picture). It is drawn again only when the
    /// pinned commands, the size, the fonts or the subpixel setting change, and not on a scroll.
    pub fn fixed_layer(&mut self) -> Option<&Texture> {
        let fixed = if self.uses_scaled { &self.scaled_fixed_cmds } else { &self.fixed_cmds };
        if fixed.is_empty() {
            self.fixed_tex.data = Vec::new();
            self.fixed_key = None;
            self.fixed_painted.clear();
            return None;
        }
        let key = FixedKey {
            width: self.width,
            height: self.height,
            fonts: crate::font::library_revision(),
            subpixel: self.subpixel_text,
            shadow_pass: self.shadow_pass,
            image_pass: self.image_pass,
        };
        if self.fixed_key != Some(key) || self.fixed_painted != *fixed {
            self.fixed_tex.reset(self.width, self.height, Color { r: 0, g: 0, b: 0, a: 0.0 });
            self.fonts.subpixel = self.subpixel_text;
            if self.shadow_pass || self.image_pass {
                // The shadows and the images the host draws itself are left out; the rest is the pinned picture.
                let moved = if self.image_pass { movable_images(fixed, &mut self.fonts) } else { vec![false; fixed.len()] };
                let kept: Vec<DrawCmd> = fixed
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| !(self.shadow_pass && matches!(c, DrawCmd::Shadow { .. })) && !moved[*i])
                    .map(|(_, c)| c.clone())
                    .collect();
                self.fixed_tex.execute(&kept, 0, &mut self.fonts);
            } else {
                self.fixed_tex.execute(fixed, 0, &mut self.fonts);
            }
            self.fixed_tex.scissor = None;
            self.fixed_painted.clone_from(fixed);
            self.fixed_key = Some(key);
            self.fixed_gen += 1;
        }
        Some(&self.fixed_tex)
    }

    /// Turns the shadow pass on or off. When on, the shadows of the pinned parts are not drawn into the pinned picture:
    /// the host draws them from [`Canvas::shadow_pass_list`], between the tiles and the pinned picture.
    pub fn set_shadow_pass(&mut self, on: bool) {
        self.shadow_pass = on;
    }

    /// The shadows of the pinned parts, for a host to draw itself, 24 floats each: the area they can reach (`x y w h`),
    /// the shape they are the blur of (`x y w h`), its corner radii `tl tr br bl` (already grown by the spread), the blur,
    /// three unused floats, the colour as `r g b a` (every component 0 to 1), and the clip (`x y w h`, the area itself
    /// when there is none). The layout is pinned in `src/pincel/cpp/include/Pincel/shadow_pass.h`. Empty unless the
    /// shadow pass is on. Valid until the next call.
    pub fn shadow_pass_list(&mut self) -> &[f32] {
        self.shadow_floats.clear();
        if self.shadow_pass {
            let fixed = if self.uses_scaled { &self.scaled_fixed_cmds } else { &self.fixed_cmds };
            for cmd in fixed {
                if let DrawCmd::Shadow { rect, shadow, radii, clip } = cmd {
                    push_shadow_floats(&mut self.shadow_floats, *rect, *shadow, *radii, *clip);
                }
            }
        }
        &self.shadow_floats
    }

    /// Turns the image pass on or off. When on, the pinned images that nothing else overlaps are not drawn into the
    /// pinned picture: the host draws them from [`Canvas::image_pass_list`], between the tiles and the pinned picture.
    /// Turns the GPU path on or off (see [`Canvas::gpu_content`]).
    pub fn set_gpu_content(&mut self, on: bool) {
        if self.gpu_content != on {
            self.gpu_content = on;
            self.tile_key = None;
        }
    }

    /// Whether the last draw left the page to the GPU path (see [`Canvas::gpu_records`]).
    pub fn gpu_active(&self) -> bool {
        self.gpu_active
    }

    /// The page's scroll in physical pixels. The records are in page coordinates, so the target shows them moved up by this.
    pub fn gpu_scroll(&self) -> i32 {
        self.paint_scroll()
    }

    /// Counts the changes to the GPU records. It changes when the page's content does (a layout, or an animation), and not
    /// when it only scrolls, so a host keeps its records and moves them by [`Canvas::gpu_scroll`].
    pub fn gpu_generation(&self) -> u32 {
        self.gpu_gen
    }

    pub fn set_image_pass(&mut self, on: bool) {
        if self.image_pass != on {
            self.image_pass = on;
            self.tile_key = None; // The tiles leave out different commands now, so they are rendered again.
        }
    }

    /// Rebuilds the image pass's list and returns how many images it has. Each image is 16 floats: its rect (`x y w h`),
    /// its corner radii `tl tr br bl`, its opacity (0 to 1), its filter (0 smooth, 1 nearest), whether it has a clip (1
    /// or 0), one unused float, and the clip (`x y w h`, the rect itself when there is none). Its pixels are read with
    /// [`Canvas::image_pass_pixels`]. Valid until the next call.
    /// A pinned image is moved only when no other pinned part overlaps it, so drawing it over the tiles and under the
    /// pinned picture keeps the paint order; an image under another pinned part stays in the pinned picture.
    pub fn image_pass_list(&mut self) -> usize {
        self.image_floats.clear();
        self.image_info.clear();
        self.image_refs.clear();
        if self.image_pass {
            let fixed = if self.uses_scaled { &self.scaled_fixed_cmds } else { &self.fixed_cmds };
            let moved = movable_images(fixed, &mut self.fonts);
            for (cmd, _) in fixed.iter().zip(&moved).filter(|(_, m)| **m) {
                let DrawCmd::Image { rect, image, radii, opacity, filter, clip } = cmd else { continue };
                let c = clip.unwrap_or(*rect);
                self.image_floats.extend([rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32]);
                self.image_floats.extend(radii.map(|r| r as f32));
                self.image_floats.extend([*opacity, *filter as u8 as f32, clip.is_some() as u8 as f32, 0.0]);
                self.image_floats.extend([c.x as f32, c.y as f32, c.w as f32, c.h as f32]);
                let id = image.id;
                self.image_info.extend([id as u32, (id >> 32) as u32, image.width, image.height]);
                self.image_refs.push(image.clone());
            }
        }
        self.image_refs.len()
    }

    /// The image pass's list: 16 floats an image (see [`Canvas::image_pass_list`]).
    pub fn image_pass_floats(&self) -> &[f32] {
        &self.image_floats
    }

    /// The image pass's `[id lo, id hi, width, height]`, 4 values an image.
    pub fn image_pass_info(&self) -> &[u32] {
        &self.image_info
    }

    /// The pixels of image `index` in the image pass's list: straight-alpha RGBA8, row 0 at the top.
    pub fn image_pass_pixels(&self, index: usize) -> Option<&[u8]> {
        self.image_refs.get(index).map(|image| image.data.as_slice())
    }

    /// Changes every time the pinned picture is drawn again, so a host uploads it only then.
    pub fn fixed_generation(&self) -> u64 {
        self.fixed_gen
    }

    /// Draws one tile of the page's content: the rows `index * tile_h ..` of everything that scrolls, as they are when
    /// the page is not scrolled at all, into a texture `tile_h` rows tall. The fixed parts are not in it. This is the
    /// building block of a tiled layer: a scroll then moves tiles instead of drawing the whole page again.
    /// At a scale other than 1 it draws from the physical list, like the whole page does.
    pub fn render_content_tile(&mut self, index: u32, tile_h: u32) -> Texture {
        let (cmds, _) = if self.uses_scaled { (&self.scaled_cmds, &self.scaled_fixed_cmds) } else { (&self.cmds, &self.fixed_cmds) };
        let mut tile = Texture { width: 0, height: 0, data: Vec::new(), scissor: None };
        tile.reset(self.width, tile_h, self.background);
        self.fonts.subpixel = self.subpixel_text;
        let top = (index as i64 * i64::from(tile_h)).min(i64::from(i32::MAX)) as i32;
        // Runs of the commands the tile keeps, in paint order; a skipped command is drawn by the host instead.
        let mut start = 0;
        for (i, _) in cmds.iter().enumerate() {
            if self.tile_skip.get(i).copied().unwrap_or(false) {
                tile.execute(&cmds[start..i], -top, &mut self.fonts);
                start = i + 1;
            }
        }
        tile.execute(&cmds[start..], -top, &mut self.fonts);
        tile
    }

    /// Rebuilds the list of in-flow images the host draws over the tiles, at the scroll of the last draw: 16 floats an
    /// image, as the pinned image pass has them (see [`Canvas::image_pass_list`]), with the rect's y moved up by the scroll.
    /// Its pixels are read with [`Canvas::content_image_pixels`]. Valid until the next call.
    pub fn content_image_list(&mut self) -> usize {
        self.content_floats.clear();
        self.content_info.clear();
        self.content_refs.clear();
        if self.image_pass {
            let cmds = if self.uses_scaled { &self.scaled_cmds } else { &self.cmds };
            let scroll = self.painted_scroll as f32;
            for (i, cmd) in cmds.iter().enumerate() {
                if !self.tile_skip.get(i).copied().unwrap_or(false) {
                    continue;
                }
                let DrawCmd::Image { rect, image, radii, opacity, filter, clip } = cmd else { continue };
                let c = clip.unwrap_or(*rect);
                self.content_floats.extend([rect.x as f32, rect.y as f32 - scroll, rect.w as f32, rect.h as f32]);
                self.content_floats.extend(radii.map(|r| r as f32));
                self.content_floats.extend([*opacity, *filter as u8 as f32, clip.is_some() as u8 as f32, 0.0]);
                self.content_floats.extend([c.x as f32, c.y as f32 - scroll, c.w as f32, c.h as f32]);
                let id = image.id;
                self.content_info.extend([id as u32, (id >> 32) as u32, image.width, image.height]);
                self.content_refs.push(image.clone());
            }
        }
        self.content_refs.len()
    }

    /// The in-flow image list's floats: 16 an image (see [`Canvas::content_image_list`]).
    pub fn content_image_floats(&self) -> &[f32] {
        &self.content_floats
    }

    /// The in-flow image list's `[id lo, id hi, width, height]`, 4 values an image.
    pub fn content_image_info(&self) -> &[u32] {
        &self.content_info
    }

    /// The pixels of in-flow image `index`: straight-alpha RGBA8, row 0 at the top.
    pub fn content_image_pixels(&self, index: usize) -> Option<&[u8]> {
        self.content_refs.get(index).map(|image| image.data.as_slice())
    }

    /// Draws as [`Canvas::draw`] does, and says whether the picture changed.
    pub fn draw_changed(&mut self) -> bool {
        let before = self.version;
        self.draw();
        self.version != before
    }

    pub fn draw(&mut self) -> &Texture {
        let laid_out = self.prepare_draw();
        let scroll = self.paint_scroll();
        if self.tiled {
            self.painted_scroll = scroll;
            self.visible = self.visible_tiles();
            if !self.visible.is_empty() || self.gpu_active {
                // The texture is not the picture now, so the next full draw starts from nothing. Its memory goes back too:
                // a tiled page never shows it.
                self.paints = 0;
                if self.texture.data.capacity() != 0 {
                    self.texture.data = Vec::new();
                }
                return &self.texture;
            }
        }
        self.visible = 0..0;
        let scale = self.effective_scale();
        let size = (self.width, self.height);
        let fonts_revision = crate::font::library_revision();
        let might_differ = laid_out || size != self.painted_size || scroll != self.painted_scroll || self.paints == 0
            || self.background != self.painted_background || fonts_revision != self.painted_fonts || scale != self.painted_scale;
        if might_differ {
            let whole = Rect { x: 0, y: 0, w: self.width as i32, h: self.height as i32 };
            let everything = size != self.painted_size || scroll != self.painted_scroll || self.paints == 0
                || self.background != self.painted_background || fonts_revision != self.painted_fonts || scale != self.painted_scale;

            // Only the part that differs from what the texture shows is drawn again, which is most of the cost of a
            // large canvas (clearing and filling it moves megabytes). A change that touches most of the canvas is
            // not worth the bookkeeping, and is drawn from scratch.
            let region = if everything { Some(whole) } else { self.changed_region(scroll) };
            let region = region.map(|r| if i64::from(r.w) * i64::from(r.h) * 2 > i64::from(whole.w) * i64::from(whole.h) { whole } else { r });

            if let Some(region) = region {
                if region == whole {
                    self.texture.reset(self.width, self.height, self.background);
                } else {
                    self.texture.reset_region(region, self.background);
                }
                let (cmds, fixed_cmds) = if self.uses_scaled { (&self.scaled_cmds, &self.scaled_fixed_cmds) } else { (&self.cmds, &self.fixed_cmds) };
                self.fonts.subpixel = self.subpixel_text;
                self.texture.execute(cmds, -scroll, &mut self.fonts);
                self.texture.execute(fixed_cmds, 0, &mut self.fonts); // Pinned to the canvas, so no scroll.
                self.texture.scissor = None;
                self.dirty = region.intersect(whole);
                self.paints += 1;
                self.version += 1;
            }
            self.painted_size = size;
            self.painted_scroll = scroll;
            self.painted_scale = scale;
            self.painted_background = self.background;
            self.painted_fonts = fonts_revision;
            let (cmds, fixed_cmds) = if self.uses_scaled { (&self.scaled_cmds, &self.scaled_fixed_cmds) } else { (&self.cmds, &self.fixed_cmds) };
            self.painted_cmds.clone_from(cmds);
            self.painted_fixed_cmds.clone_from(fixed_cmds);
        }
        &self.texture
    }

    /// The smallest rectangle that has to be drawn again to turn what the texture shows into the current commands, or
    /// `None` if they look the same. Commands are compared by position in the list, so an insertion shifts everything
    /// after it and changes the rest of the page, which is what it does on screen too. The area of a command that
    /// differs, before and after, is what changes; everything that overlaps that area is drawn again, in order, when
    /// the region is painted, so overlapping elements need no tracking of their own.
    fn changed_region(&mut self, scroll: i32) -> Option<Rect> {
        let mut region: Option<Rect> = None;
        let mut add = |bounds: Rect| {
            if bounds.w <= 0 || bounds.h <= 0 {
                return;
            }
            region = Some(match region {
                None => bounds,
                Some(r) => {
                    let (x0, y0) = (r.x.min(bounds.x), r.y.min(bounds.y));
                    let (x1, y1) = ((r.x + r.w).max(bounds.x + bounds.w), (r.y + r.h).max(bounds.y + bounds.h));
                    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
                }
            });
        };
        let (cmds, fixed_cmds) = if self.uses_scaled { (&self.scaled_cmds, &self.scaled_fixed_cmds) } else { (&self.cmds, &self.fixed_cmds) };
        for (now, before, dy) in [(cmds, &self.painted_cmds, -scroll), (fixed_cmds, &self.painted_fixed_cmds, 0)] {
            for i in 0..now.len().max(before.len()) {
                let (a, b) = (now.get(i), before.get(i));
                if a == b {
                    continue;
                }
                if let Some(cmd) = a {
                    add(cmd_bounds(cmd, dy, &mut self.fonts));
                }
                if let Some(cmd) = b {
                    add(cmd_bounds(cmd, dy, &mut self.fonts));
                }
            }
        }
        region
    }

    /// Moves every smooth scroll (the page's and the elements') along to time `now`.
    fn glide_scrolls(&mut self, now: f64) {
        let dt = self.scroll_clock.map_or(0.0, |before| (now - before).clamp(0.0, 0.1)) as f32;
        self.scroll_clock = Some(now);
        let duration = self.smooth_scroll_time;

        let mut moving = glide_elements(&mut self.root, dt, duration);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
        if self.scroll_y != self.scroll_target {
            let blend = if duration > 0.0 { 1.0 - (-4.0 * dt / duration).exp() } else { 1.0 };
            let next = self.scroll_y + (self.scroll_target - self.scroll_y) * blend;
            self.scroll_y = if (self.scroll_target - next).abs() < 0.5 { self.scroll_target } else { next };
            moving |= self.scroll_y != self.scroll_target;
        }
        self.scroll_gliding = moving;
    }

    /// Gives this frame's mouse wheel to the deepest scrolling element under the cursor that can still move that way.
    /// An element at the end of its scroll hands the wheel on to the one it is inside, and then the page, as a web page
    /// does. Whatever gets used is taken out of the input, so the page doesn't scroll as well.
    fn scroll_elements(&mut self) -> (bool, bool) {
        let (x, y) = (self.input.mouse.x, self.input.mouse.y);
        let (wheel_x, wheel_y) = (self.input.mouse.scroll_x, self.input.mouse.scroll_y);
        let step = self.scroll_step;
        let mut used = (false, false);
        let smooth = |wheel: f32| self.smooth_scroll && is_notches(wheel);
        let (smooth_x, smooth_y) = (smooth(wheel_x), smooth(wheel_y));
        if wheel_y != 0.0 && scroll_under(&mut self.root, x, y, 0, (-wheel_y * step) as i32, smooth_y) {
            self.input.mouse.scroll_y = 0.0;
            used.1 = true;
        }
        if wheel_x != 0.0 && scroll_under(&mut self.root, x, y, (wheel_x * step) as i32, 0, smooth_x) {
            self.input.mouse.scroll_x = 0.0;
            used.0 = true;
        }
        used
    }

    /// Brings the commands up to date with what the elements show. Opacity and box colours are patched into the commands
    /// that were laid out; anything else, or a layout that is already out of date, takes a new layout. Returns whether the
    /// commands changed, which is what a draw looks at (a patch changes them without a layout).
    fn refresh_layout(&mut self, changed: bool, other: bool, changes: &Changes) -> bool {
        let scale = self.effective_scale();
        let current = self.laid_out_revision == Some(dirty::revision())
            && self.laid_out_width == self.width
            && (!self.layout_uses_viewport || self.laid_out_height == self.height)
            && self.laid_out_scale == scale;
        if changed && !other && current && self.patch(changes) {
            return true;
        }
        self.layout_if_changed(changed, other)
    }

    /// Applies opacity and box colour changes to the commands from the last layout, without laying out again. An affected
    /// command's alpha is scaled by the ratio of its new fade to its old one, which gives what a layout would; a box's colour
    /// takes its new value at its current fade. Returns false, with nothing changed, when that can't be done: an element that
    /// wasn't faded or drew no box at the last layout, a fade that was zero (it has no alpha left to scale), or a box that would
    /// stop being drawn.
    fn patch(&mut self, changes: &Changes) -> bool {
        if changes.opacity.is_empty() && changes.colours.is_empty() && changes.scales.is_empty() && changes.shifts.is_empty() && changes.paints.is_empty() {
            return true;
        }
        // Checks first, so a patch that can't be done changes nothing.
        let mut opacity: Vec<f32> = self.fades.iter().map(|f| f.opacity).collect();
        for &(uid, value) in &changes.opacity {
            let mut found = false;
            for (fade, o) in self.fades.iter().zip(opacity.iter_mut()) {
                if fade.uid == uid {
                    *o = value;
                    found = true;
                }
            }
            if !found {
                return false;
            }
        }
        // Every colour change needs a box to put it in, and a box that a layout would still draw: one with a visible background,
        // or a painted border in a visible colour (what layout draws a box for).
        let boxes: Option<Vec<crate::layout::BoxRecord>> = changes
            .colours
            .iter()
            .map(|&(uid, background, border)| {
                let mut matches = self.boxes.iter().filter(|b| b.uid == uid);
                let record = *matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                let list = if record.fixed { &self.fixed_cmds } else { &self.cmds };
                let painted = matches!(list.get(record.index), Some(DrawCmd::Box { border: widths, .. }) if widths.iter().any(|&w| w > 0));
                (background.a > 0.0 || (painted && border.a > 0.0)).then_some(record)
            })
            .collect();
        let Some(boxes) = boxes else { return false };
        // A scale is patched on an element that was scaled at the last layout, and isn't nested in another scaled one.
        // Its scale is one of 1.0 (within rounding) or the value itself, as layout reads it.
        let mut scales = Vec::new();
        for &(uid, k) in &changes.scales {
            let mut matches = self.transforms.iter().enumerate().filter(|(_, t)| t.uid == uid);
            let Some((index, transform)) = matches.next() else { return false };
            if matches.next().is_some() || transform.nested {
                return false;
            }
            scales.push((index, if (k - 1.0).abs() > 1e-3 { k } else { 1.0 }));
        }
        // A move is patched into the commands its element drew. Not one inside a scaled element: that scale is patched by
        // putting back what it drew, which would undo the move, so such a move takes a layout.
        let overlaps = |a: &std::ops::Range<usize>, b: &std::ops::Range<usize>| a.start < b.end && b.start < a.end;
        let mut moves = Vec::new();
        for &(uid, x, y) in &changes.shifts {
            let mut matches = self.shifts.iter().enumerate().filter(|(_, s)| s.uid == uid);
            let Some((index, shift)) = matches.next() else { return false };
            if matches.next().is_some() {
                return false;
            }
            let scaled_inside = self.transforms.iter().flat_map(|t| t.parts.iter()).any(|p| {
                let mine = if p.fixed { &shift.fixed } else { &shift.out };
                mine.iter().any(|r| overlaps(r, &p.range))
            });
            if scaled_inside {
                return false;
            }
            let (dx, dy) = (x - shift.applied.0, y - shift.applied.1);
            if (dx, dy) != (0, 0) {
                moves.push((index, dx, dy, (x, y)));
            }
        }
        // A colour is patched into the commands a plain text element drew, in the colour it drew them in, and not into any
        // other command (a decoration, say): those make a layout necessary.
        let mut paint_moves = Vec::new();
        for &(uid, color) in &changes.paints {
            let mut matches = self.text_paints.iter().enumerate().filter(|(_, p)| p.uid == uid);
            let Some((index, record)) = matches.next() else { return false };
            if matches.next().is_some() {
                return false;
            }
            let same = |c: &Color| c.r == record.applied.r && c.g == record.applied.g && c.b == record.applied.b;
            // Text in the colour it was drawn in, or the element's own box (its background is not its text's colour).
            let plain_text = |list: &[DrawCmd], ranges: &[std::ops::Range<usize>], fixed: bool| {
                ranges.iter().all(|r| {
                    r.clone().all(|i| match &list[i] {
                        DrawCmd::Text { color, .. } => same(color),
                        DrawCmd::Box { .. } => self.boxes.iter().any(|b| b.uid == uid && b.index == i && b.fixed == fixed),
                        _ => false,
                    })
                })
            };
            if !plain_text(&self.cmds, &record.out, false) || !plain_text(&self.fixed_cmds, &record.fixed, true) {
                return false;
            }
            let scaled_inside = self.transforms.iter().flat_map(|t| t.parts.iter()).any(|p| {
                let mine = if p.fixed { &record.fixed } else { &record.out };
                mine.iter().any(|r| r.start < p.range.end && p.range.start < r.end)
            });
            if scaled_inside {
                return false;
            }
            paint_moves.push((index, color));
        }
        let out = fade_factors(self.cmds.len(), &self.fades, &opacity, false);
        let fixed = fade_factors(self.fixed_cmds.len(), &self.fades, &opacity, true);
        let stuck = |old: &[f32], new: &[f32]| old.iter().zip(new).any(|(o, n)| *o < 1e-3 && o != n);
        if stuck(&self.out_factors, &out) || stuck(&self.fixed_factors, &fixed) {
            return false;
        }

        // Apply. Whatever is changed in the commands is changed in the copies a scale starts from too, so a later scale
        // starts from what is current.
        let uses_scaled = self.uses_scaled;
        let scale = self.effective_scale();
        for (i, (&old, &new)) in self.out_factors.iter().zip(&out).enumerate() {
            if old != new {
                let ratio = new / old;
                crate::layout::fade(&mut self.cmds[i..=i], ratio);
                if uses_scaled {
                    crate::layout::fade(&mut self.scaled_cmds[i..=i], ratio);
                }
                mirror(&mut self.transforms, false, i, |c| crate::layout::fade(std::slice::from_mut(c), ratio));
            }
        }
        for (i, (&old, &new)) in self.fixed_factors.iter().zip(&fixed).enumerate() {
            if old != new {
                let ratio = new / old;
                crate::layout::fade(&mut self.fixed_cmds[i..=i], ratio);
                if uses_scaled {
                    crate::layout::fade(&mut self.scaled_fixed_cmds[i..=i], ratio);
                }
                mirror(&mut self.transforms, true, i, |c| crate::layout::fade(std::slice::from_mut(c), ratio));
            }
        }
        self.out_factors = out;
        self.fixed_factors = fixed;
        // Moves: each element's commands and rectangles shift by the change in its offset, and the scaled copies follow.
        for (index, dx, dy, to) in moves {
            let (out_ranges, fixed_ranges, outer) = {
                let s = &self.shifts[index];
                (s.out.clone(), s.fixed.clone(), s.outer_clip)
            };
            for range in out_ranges {
                for i in range {
                    self.cmds[i].moved(dx, dy, outer);
                    if uses_scaled {
                        self.scaled_cmds[i] = self.cmds[i].scaled(scale);
                    }
                }
            }
            for range in fixed_ranges {
                for i in range {
                    self.fixed_cmds[i].moved(dx, dy, outer);
                    if uses_scaled {
                        self.scaled_fixed_cmds[i] = self.fixed_cmds[i].scaled(scale);
                    }
                }
            }
            let uid = self.shifts[index].uid;
            if let Some(el) = self.root.find_uid_mut(uid) {
                crate::layout::move_rects(el, dx, dy);
            }
            self.shifts[index].applied = to;
        }
        // Colours: the text takes the new colour at the fade it is now at, and its scaled copy follows.
        for (index, color) in paint_moves {
            let (out_ranges, fixed_ranges) = {
                let p = &self.text_paints[index];
                (p.out.clone(), p.fixed.clone())
            };
            for range in out_ranges {
                for i in range {
                    if let DrawCmd::Text { color: c, .. } = &mut self.cmds[i] {
                        *c = Color { r: color.r, g: color.g, b: color.b, a: color.a * self.out_factors[i] };
                    }
                    if uses_scaled {
                        self.scaled_cmds[i] = self.cmds[i].scaled(scale);
                    }
                }
            }
            for range in fixed_ranges {
                for i in range {
                    if let DrawCmd::Text { color: c, .. } = &mut self.fixed_cmds[i] {
                        *c = Color { r: color.r, g: color.g, b: color.b, a: color.a * self.fixed_factors[i] };
                    }
                    if uses_scaled {
                        self.scaled_fixed_cmds[i] = self.fixed_cmds[i].scaled(scale);
                    }
                }
            }
            self.text_paints[index].applied = color;
        }
        // Boxes take their new colour at the fade they are now at, and their scaled copy follows.
        for (&(_, background, border), record) in changes.colours.iter().zip(&boxes) {
            let (list, scaled, factors) = if record.fixed {
                (&mut self.fixed_cmds, &mut self.scaled_fixed_cmds, &self.fixed_factors)
            } else {
                (&mut self.cmds, &mut self.scaled_cmds, &self.out_factors)
            };
            let factor = factors[record.index];
            let (new_background, new_border) = (Color { a: background.a * factor, ..background }, Color { a: border.a * factor, ..border });
            if let DrawCmd::Box { background: bg, border_color, .. } = &mut list[record.index] {
                *bg = new_background;
                *border_color = new_border;
            }
            if uses_scaled {
                scaled[record.index] = list[record.index].scaled(scale);
            }
            mirror(&mut self.transforms, record.fixed, record.index, |c| {
                if let DrawCmd::Box { background: bg, border_color, .. } = c {
                    *bg = new_background;
                    *border_color = new_border;
                }
            });
        }
        // Scales: each scaled element's commands go back to what they were before the scale, and the scale is applied again
        // as layout applies it; its rectangles (for hit-testing) follow.
        for (index, k) in scales {
            let transform = &mut self.transforms[index];
            let (cx, cy) = transform.centre;
            for part in &transform.parts {
                let (list, scaled) = if part.fixed { (&mut self.fixed_cmds, &mut self.scaled_fixed_cmds) } else { (&mut self.cmds, &mut self.scaled_cmds) };
                let run = &mut list[part.range.clone()];
                run.clone_from_slice(&part.pre);
                if k != 1.0 {
                    for cmd in run.iter_mut() {
                        cmd.scaled_about(cx, cy, k, transform.outer_clip);
                    }
                }
                if uses_scaled {
                    for (dst, src) in scaled[part.range.clone()].iter_mut().zip(list[part.range.clone()].iter()) {
                        *dst = src.scaled(scale);
                    }
                }
            }
            transform.k = k;
            if let Some(el) = self.root.find_uid_mut(transform.uid) {
                crate::layout::set_rects(el, &mut transform.rects.iter());
                if k != 1.0 {
                    crate::layout::scale_rects(el, cx, cy, k);
                }
            }
        }
        for (fade, o) in self.fades.iter_mut().zip(opacity) {
            fade.opacity = o;
        }
        true
    }

    /// Lays the tree out again if it changed since the last time. Returns whether it did.
    fn layout_if_changed(&mut self, force: bool, other: bool) -> bool {
        let revision = dirty::revision();
        let scale = self.effective_scale();
        let size_matches = self.laid_out_width == self.width && (!self.layout_uses_viewport || self.laid_out_height == self.height) && self.laid_out_scale == scale;
        if !force && self.laid_out_revision == Some(revision) && size_matches {
            return false;
        }
        let cause = if self.laid_out_revision.is_none() {
            0
        } else if !size_matches {
            1
        } else if self.laid_out_revision != Some(revision) {
            if other { 2 } else { 3 }
        } else {
            4
        };

        let avail_w = self.logical_width();
        // Layout reads the style that state styles (hover, focus...) resolved to, and the elements get their own back.
        enter_layout_styles(&mut self.root);
        self.content_height = outer_size(&self.root, avail_w, &self.text, &mut self.fonts).1;
        self.cmds.clear();
        self.fixed_cmds.clear();
        let viewport = Rect { x: 0, y: 0, w: avail_w, h: self.logical_height() };
        let mut view = View::new(viewport, &mut self.fixed_cmds);
        layout(&mut self.root, 0, 0, avail_w, &self.text, &mut self.fonts, &mut self.cmds, &mut view);
        self.layout_uses_viewport = view.uses_viewport;
        let fades = std::mem::take(&mut view.fades);
        self.boxes = std::mem::take(&mut view.boxes);
        self.transforms = std::mem::take(&mut view.transforms);
        self.shifts = std::mem::take(&mut view.shifts);
        self.text_paints = std::mem::take(&mut view.paints);
        crate::layout::mark_nested(&mut self.transforms);
        exit_layout_styles(&mut self.root);
        let opacity: Vec<f32> = fades.iter().map(|f| f.opacity).collect();
        self.out_factors = fade_factors(self.cmds.len(), &fades, &opacity, false);
        self.fixed_factors = fade_factors(self.fixed_cmds.len(), &fades, &opacity, true);
        self.fades = fades;

        // Layout was in logical pixels. Everything drawn from here is in physical ones.
        self.uses_scaled = scale != 1.0;
        self.scaled_cmds.clear();
        self.scaled_fixed_cmds.clear();
        if self.uses_scaled {
            self.scaled_cmds.extend(self.cmds.iter().map(|cmd| cmd.scaled(scale)));
            self.scaled_fixed_cmds.extend(self.fixed_cmds.iter().map(|cmd| cmd.scaled(scale)));
        }

        // `layout` puts every rect at scroll 0, so the shift starts over.
        self.applied_scroll = 0;
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
        self.laid_out_revision = Some(revision);
        self.laid_out_width = self.width;
        self.laid_out_height = self.height;
        self.laid_out_scale = scale;
        self.layouts += 1;
        self.layout_causes[cause] += 1;
        true
    }

    /// Forgets the presses that began on elements, so the release that follows doesn't click what it lands on. A host
    /// uses this when a touch turns into a drag: the finger's release is then a cancel, not a click.
    pub fn cancel_press(&mut self) {
        self.press_targets = [None; 3];
    }

    /// Makes the elements' rects match `scroll_y`, which they do by moving the ones from the last layout.
    fn apply_scroll(&mut self) {
        let target = self.scroll_y.round() as i32;
        if target != self.applied_scroll {
            shift_rects(&mut self.root, self.applied_scroll - target);
            self.applied_scroll = target;
        }
    }

    /// The cursor for the element under the mouse, or for the one a held press began on.
    fn resolve_cursor(&self) -> Cursor {
        let held = self.press_targets[0].and_then(|uid| cursor_of(&self.root, uid, Cursor::Default));
        held.or_else(|| cursor_at(&self.root, self.input.mouse.x, self.input.mouse.y, Cursor::Default)).unwrap_or_default()
    }

    /// Works out what the mouse is doing to each element, lets each one react to the input, then clears
    /// what only lasts a frame.
    fn update_elements(&mut self) {
        // An element that was removed or hidden can't keep the focus or the press that began on it.
        if self.focus.is_some_and(|uid| !is_shown(&self.root, uid)) {
            self.focus = None;
        }
        for target in &mut self.press_targets {
            if target.is_some_and(|uid| !is_shown(&self.root, uid)) {
                *target = None;
            }
        }

        let focus_before = self.focus;
        let mouse = &self.input.mouse;
        for (target, button) in self.press_targets.iter_mut().zip(BUTTONS) {
            if mouse.pressed & button != 0 {
                *target = hit_test(&self.root, mouse.x, mouse.y);
            }
        }
        if mouse.pressed & BUTTON_LEFT != 0 {
            // Clicking something that takes keyboard input focuses it, and clicking anything else drops the focus.
            self.focus = hit_focusable(&self.root, mouse.x, mouse.y);
        }
        let released = mouse.released;
        self.wants_mouse = hit_test(&self.root, mouse.x, mouse.y).is_some() || self.press_targets.iter().any(Option::is_some);

        let just_focused = apply_focus_requests(&mut self.root, &mut self.focus);
        interact(&mut self.root, &self.input, self.press_targets, released, self.focus, None);
        run_updates(&mut self.root, &self.input, &self.clipboard, &mut self.focus, just_focused);
        self.run_triggers();

        // The caret shows only while focused, so a change of focus has to be drawn.
        if self.focus != focus_before {
            dirty::invalidate();
        }

        for (target, button) in self.press_targets.iter_mut().zip(BUTTONS) {
            if !self.input.mouse.down(button) {
                *target = None;
            }
        }
        let mouse = &mut self.input.mouse;
        (mouse.pressed, mouse.released, mouse.scroll_x, mouse.scroll_y) = (0, 0, 0.0, 0.0);
        self.input.keyboard.events.clear();
        self.input.keyboard.text.clear();
    }
}

impl Default for Canvas {
    fn default() -> Canvas {
        Canvas::new()
    }
}

/// Logical pixels that cover `physical` ones at `scale`, rounded up so the canvas is covered, with a little slack so
/// that 1100 / 1.1 is 1000 and not 1001.
fn logical_len(physical: u32, scale: f32) -> i32 {
    (physical as f32 / scale - 1e-3).ceil().max(0.0) as i32
}

/// The glyph ranges for one text command: shadow quads first, then the text's. `(x, y)` is the shifted line origin.
/// Off-screen lines get empty ranges, matching what the rasterizer would draw.
#[allow(clippy::too_many_arguments)]
fn text_glyph_ranges(
    subpixel: bool,
    fonts: &mut Fonts,
    glyphs: &mut Vec<DrawCmdGlyphQuad>,
    x: i32,
    y: i32,
    text: &str,
    font: FontKey,
    px: f32,
    shadow: Option<TextShadow>,
    view_height: Option<i32>,
) -> (usize, usize, usize, usize) {
    let metrics = fonts.line_metrics_px(font, px);
    let reach = shadow.map_or(0, |s| s.offset_y.abs());
    let top = y - reach;
    let height = metrics.height + 2 * reach;
    if view_height.is_some_and(|view_height| top >= view_height || top + height <= 0) {
        return (0, 0, 0, 0);
    }

    let baseline = y + metrics.ascent;
    let (placed, _) = fonts.place_px(font, px, text);

    let mut shadow_start = 0;
    let mut shadow_count = 0;
    if let Some(shadow) = shadow.filter(TextShadow::is_visible) {
        shadow_start = glyphs.len();
        push_glyph_quads(fonts, glyphs, &placed, x + shadow.offset_x, baseline + shadow.offset_y, font, px, subpixel);
        shadow_count = glyphs.len() - shadow_start;
    }

    let glyph_start = glyphs.len();
    push_glyph_quads(fonts, glyphs, &placed, x, baseline, font, px, subpixel);
    let glyph_count = glyphs.len() - glyph_start;
    (shadow_start, shadow_count, glyph_start, glyph_count)
}

/// Appends one quad per placed glyph, using the same snapping and offsets as the software rasterizer.
fn push_glyph_quads(
    fonts: &mut Fonts,
    glyphs: &mut Vec<DrawCmdGlyphQuad>,
    placed: &[(char, f32)],
    x: i32,
    baseline: i32,
    font: FontKey,
    px: f32,
    subpixel: bool,
) {
    for &(c, pen) in placed {
        if subpixel {
            if let Some(lcd) = fonts.lcd_glyph_px(font, c, px) {
                if lcd.width == 0 || lcd.height == 0 {
                    continue;
                }
                let (left, top) = glyph_box_origin(x, pen, baseline, lcd.left, lcd.bottom, lcd.height);
                glyphs.push(DrawCmdGlyphQuad {
                    x: left,
                    y: top,
                    w: lcd.width as i32,
                    h: lcd.height as i32,
                    atlas_x: lcd.x,
                    atlas_y: lcd.y,
                    atlas_width: lcd.width,
                    atlas_height: lcd.height,
                    flags: DRAW_GLYPH_SUBPIXEL,
                });
                continue;
            }
        }
        let glyph = fonts.glyph_px(font, c, px);
        if glyph.width == 0 || glyph.height == 0 {
            continue;
        }
        let (left, top) = glyph_origin(x, pen, baseline, &glyph);
        glyphs.push(DrawCmdGlyphQuad {
            x: left,
            y: top,
            w: glyph.width as i32,
            h: glyph.height as i32,
            atlas_x: glyph.x,
            atlas_y: glyph.y,
            atlas_width: glyph.width,
            atlas_height: glyph.height,
            flags: 0,
        });
    }
}

/// Updates what every element is showing (colors, numbers, opacity, position, animations). Returns whether any changed,
/// and whether any is still on its way. `inherited` is the text style the element inherits, and `shown_above` is whether
/// everything `el` is inside is shown.
/// What a frame changed that a patch can apply without a layout: opacity, and the colours of element boxes.
#[derive(Default)]
pub(crate) struct Changes {
    opacity: Vec<(u32, f32)>,
    colours: Vec<(u32, Color, Color)>,
    scales: Vec<(u32, f32)>,
    /// Elements that moved, with their new offset in whole pixels.
    shifts: Vec<(u32, i32, i32)>,
    /// Elements whose own text colour changed, with the new colour.
    paints: Vec<(u32, Color)>,
}

/// Returns whether anything changed, whether anything is still moving, and whether something besides opacity and box
/// colours changed. The changes that can be patched are added to `changes`.
fn advance_colors(el: &mut Element, now: f64, inherited: &TextStyle, shown_above: bool, changes: &mut Changes) -> (bool, bool, bool) {
    let (before_opacity, before_background, before_border, before_scale) = (el.opacity(), el.background(), el.border_color(), el.scale());
    let before_translate = el.translate();
    let before_foreground = el.own_foreground();
    let (mut changed, mut moving, mut other) = el.advance(now, inherited, shown_above);
    let after_translate = el.translate();
    if el.own_foreground() != before_foreground {
        match el.own_foreground() {
            Some(color) => changes.paints.push((el.uid, color)),
            // Without its own colour, text takes its parent's, which only a layout can resolve.
            None => other = true,
        }
    }
    if after_translate.0.round() != before_translate.0.round() || after_translate.1.round() != before_translate.1.round() {
        changes.shifts.push((el.uid, after_translate.0.round() as i32, after_translate.1.round() as i32));
    }
    if el.opacity() != before_opacity {
        changes.opacity.push((el.uid, el.opacity()));
    }
    if el.scale() != before_scale {
        changes.scales.push((el.uid, el.scale()));
    }
    if el.background() != before_background || el.border_color() != before_border {
        changes.colours.push((el.uid, el.background(), el.border_color()));
    }
    let shown = shown_above && el.style.visible;
    let text = el.text_style(inherited);
    for child in &mut el.children {
        let (child_changed, child_moving, child_other) = advance_colors(child, now, &text, shown, changes);
        changed |= child_changed;
        moving |= child_moving;
        other |= child_other;
    }
    (changed, moving, other)
}

/// Applies `edit` to the copy of command `index` in each scaled element that has one, so the copies follow the commands.
fn mirror(transforms: &mut [crate::layout::Transform], fixed: bool, index: usize, edit: impl Fn(&mut DrawCmd)) {
    for transform in transforms {
        for part in &mut transform.parts {
            if part.fixed == fixed && part.range.contains(&index) {
                edit(&mut part.pre[index - part.range.start]);
            }
        }
    }
}

/// The fraction of each command's alpha that the fades covering it account for, given each fade's opacity.
fn fade_factors(len: usize, fades: &[crate::layout::Fade], opacity: &[f32], fixed: bool) -> Vec<f32> {
    let mut out = vec![1.0; len];
    for (fade, &o) in fades.iter().zip(opacity) {
        for range in if fixed { &fade.fixed } else { &fade.out } {
            for x in &mut out[range.clone()] {
                *x *= o;
            }
        }
    }
    out
}

/// Puts each element's state-resolved style in place of its own for layout, and takes it out again.
fn enter_layout_styles(el: &mut Element) {
    el.enter_layout_style();
    el.children.iter_mut().for_each(|child| enter_layout_styles(child));
}

fn exit_layout_styles(el: &mut Element) {
    el.exit_layout_style();
    el.children.iter_mut().for_each(|child| exit_layout_styles(child));
}

/// Moves `el` and everything below it down by `dy`.
fn shift_rects(el: &mut Element, dy: i32) {
    if el.style.position == Position::Fixed {
        return; // Pinned to the canvas, so scrolling doesn't move it or anything inside it.
    }
    if !el.style.visible {
        // Hidden elements aren't laid out again until they show, so their rects must keep the value they were laid out at:
        // shifting them every frame would pile the scroll up in them.
        return;
    }
    el.rect.y += dy;
    for child in &mut el.children {
        shift_rects(child, dy);
    }
}

/// Scrolls the deepest scrolling element under the point that can move by `(dx, dy)` pixels. Returns whether one did.
/// An element that clips only has its children looked at if the point is inside it.
fn scroll_under(el: &mut Element, x: f32, y: f32, dx: i32, dy: i32, smooth: bool) -> bool {
    if !el.style.visible {
        return false;
    }
    let clips = el.style.overflow != Overflow::Visible;
    if clips && !el.rect.contains(x, y) {
        return false;
    }
    if el.children.iter_mut().rev().any(|child| scroll_under(child, x, y, dx, dy, smooth)) {
        return true;
    }
    el.style.overflow == Overflow::Scroll && if smooth { el.scroll_by_smooth(dx, dy) } else { el.scroll_by(dx, dy) }
}

/// Moves the smooth scrolls of `el` and everything in it along. Returns whether any is still going.
fn glide_elements(el: &mut Element, dt: f32, duration: f32) -> bool {
    let mut moving = el.glide_scroll(dt, duration);
    for child in &mut el.children {
        moving |= glide_elements(child, dt, duration);
    }
    moving
}

/// The deepest element under the point, or `None`. Later siblings are drawn on top, so they are checked first.
fn hit_test(el: &Element, x: f32, y: f32) -> Option<u32> {
    // Pinned elements paint over everything else, so they are looked at first, wherever they are in the tree.
    pinned_hit(el, x, y).or_else(|| hit_test_in(el, x, y, false))
}

/// The pinned elements' hit, searched through the whole tree: a fixed element is tried with the rules of `hit_test_in`.
fn pinned_hit(el: &Element, x: f32, y: f32) -> Option<u32> {
    if !el.style.visible {
        return None;
    }
    if el.style.position == Position::Fixed {
        return hit_test_in(el, x, y, false);
    }
    el.children.iter().rev().find_map(|child| pinned_hit(child, x, y))
}

/// `hit_test`, with `clipped` set when a clipping ancestor has cut the point off. Such a subtree can't be reached, except
/// through a fixed element: those are not clipped by their ancestors (as in CSS), and they don't move with the scroll,
/// so a fixed button inside a clipping box that has scrolled away is still tapped.
fn hit_test_in(el: &Element, x: f32, y: f32, clipped: bool) -> Option<u32> {
    if !el.style.visible {
        return None;
    }
    let clipped = clipped && el.style.position != Position::Fixed;
    let below = clipped || (el.style.overflow != Overflow::Visible && !el.rect.contains(x, y));
    // Children are looked at even when the point isn't in this element: one that is placed can be outside it.
    el.children
        .iter()
        .rev()
        .find_map(|child| hit_test_in(child, x, y, below))
        .or_else(|| (!clipped && el.style.pointer_events == PointerEvents::Auto && el.rect.contains(x, y)).then_some(el.uid))
}

/// The cursor an element shows: its own, or an I-beam for an Input, or what it is inside's.
fn own_cursor(el: &Element, inherited: Cursor) -> Cursor {
    el.style.cursor.unwrap_or(if matches!(el.kind, ElementKind::Input(_)) { Cursor::Text } else { inherited })
}

/// The cursor of the deepest element under the point (found the way `hit_test` does), or `None` if there is none.
fn cursor_at(el: &Element, x: f32, y: f32, inherited: Cursor) -> Option<Cursor> {
    cursor_pinned(el, x, y, inherited).or_else(|| cursor_at_in(el, x, y, inherited, false))
}

/// `pinned_hit` for the cursor: the cursor a fixed element shows, with what it inherits from the elements above it.
fn cursor_pinned(el: &Element, x: f32, y: f32, inherited: Cursor) -> Option<Cursor> {
    if !el.style.visible {
        return None;
    }
    if el.style.position == Position::Fixed {
        return cursor_at_in(el, x, y, inherited, false);
    }
    let own = own_cursor(el, inherited);
    el.children.iter().rev().find_map(|child| cursor_pinned(child, x, y, own))
}

/// `cursor_at`, with the clipping rule of `hit_test_in`.
fn cursor_at_in(el: &Element, x: f32, y: f32, inherited: Cursor, clipped: bool) -> Option<Cursor> {
    if !el.style.visible {
        return None;
    }
    let clipped = clipped && el.style.position != Position::Fixed;
    let below = clipped || (el.style.overflow != Overflow::Visible && !el.rect.contains(x, y));
    let own = own_cursor(el, inherited);
    el.children
        .iter()
        .rev()
        .find_map(|child| cursor_at_in(child, x, y, own, below))
        .or_else(|| (!clipped && el.style.pointer_events == PointerEvents::Auto && el.rect.contains(x, y)).then_some(own))
}

/// The cursor of the element with this id, or `None` if it isn't in the tree.
fn cursor_of(el: &Element, uid: u32, inherited: Cursor) -> Option<Cursor> {
    let own = own_cursor(el, inherited);
    if el.uid == uid {
        return Some(own);
    }
    el.children.iter().find_map(|child| cursor_of(child, uid, own))
}

/// The deepest element under the point that takes keyboard input, or `None`.
fn hit_focusable(el: &Element, x: f32, y: f32) -> Option<u32> {
    focusable_pinned(el, x, y).or_else(|| hit_focusable_in(el, x, y, false))
}

/// `pinned_hit` for focus: a fixed element that takes keyboard input under the point, found first.
fn focusable_pinned(el: &Element, x: f32, y: f32) -> Option<u32> {
    if !el.style.visible {
        return None;
    }
    if el.style.position == Position::Fixed {
        return hit_focusable_in(el, x, y, false);
    }
    el.children.iter().rev().find_map(|child| focusable_pinned(child, x, y))
}

/// `hit_focusable`, with the clipping rule of `hit_test_in`.
fn hit_focusable_in(el: &Element, x: f32, y: f32, clipped: bool) -> Option<u32> {
    if !el.style.visible {
        return None;
    }
    let clipped = clipped && el.style.position != Position::Fixed;
    let below = clipped || (el.style.overflow != Overflow::Visible && !el.rect.contains(x, y));
    el.children
        .iter()
        .rev()
        .find_map(|child| hit_focusable_in(child, x, y, below))
        .or_else(|| (!clipped && el.kind.takes_focus() && el.style.pointer_events == PointerEvents::Auto && el.rect.contains(x, y)).then_some(el.uid))
}

/// Carries out `request_focus` and `request_blur` calls made since the last draw. Returns the element that was
/// just given focus this way, if any.
fn apply_focus_requests(el: &mut Element, focus: &mut Option<u32>) -> Option<u32> {
    let mut just_focused = None;
    if std::mem::take(&mut el.blur_requested) && *focus == Some(el.uid) {
        *focus = None;
    }
    if std::mem::take(&mut el.focus_requested) && el.kind.takes_focus() {
        *focus = Some(el.uid);
        just_focused = Some(el.uid);
    }
    for child in &mut el.children {
        just_focused = apply_focus_requests(child, focus).or(just_focused);
    }
    just_focused
}

/// Sets `interaction` on `el` and everything below it. Returns which mouse buttons were pressed somewhere in this
/// subtree (as a mask), and whether the cursor is over any of it. An element counts as hovered when the cursor is over
/// it or over anything inside it, which matters for a placed child that sits outside its parent's box.
/// `released` is the mask of buttons that came up this frame.
fn interact(el: &mut Element, input: &Input, press_targets: [Option<u32>; 3], released: u8, focus: Option<u32>, clip: Option<Rect>) -> (u8, bool) {
    if !el.style.visible {
        clear_interaction(el);
        return (0, false);
    }
    // The part of the canvas this element can be seen in: not what a clipping ancestor cuts off, except that a
    // fixed element is pinned to the canvas and so isn't cut off by what it happens to be inside.
    let clip = if el.style.position == Position::Fixed { None } else { clip };
    let visible_here = clip.map_or(true, |c| c.contains(input.mouse.x, input.mouse.y));
    let child_clip = if el.style.overflow != Overflow::Visible { Some(clip.map_or(el.rect, |c| c.intersect(el.rect))) } else { clip };

    // Which buttons went down on this element itself.
    let mut holds_press = BUTTONS.iter().zip(press_targets).filter(|(_, target)| *target == Some(el.uid)).fold(0, |mask, (button, _)| mask | button);
    // An element the mouse passes through isn't a target itself, but what is inside it still can be.
    let mut hovered = visible_here && el.style.pointer_events == PointerEvents::Auto && input.mouse.over(el.rect);
    for child in &mut el.children {
        let (child_press, child_hover) = interact(child, input, press_targets, released, focus, child_clip);
        holds_press |= child_press;
        hovered |= child_hover;
    }

    el.interaction.hovered = hovered;
    el.interaction.pressed_buttons = holds_press & input.mouse.buttons;
    el.interaction.clicked_buttons = if hovered { holds_press & released } else { 0 };
    el.interaction.pressed = el.interaction.pressed_buttons & BUTTON_LEFT != 0;
    el.interaction.clicked = el.interaction.clicked_buttons & BUTTON_LEFT != 0;
    el.interaction.rmb_clicked = el.interaction.clicked_buttons & BUTTON_RIGHT != 0;
    el.interaction.mmb_clicked = el.interaction.clicked_buttons & BUTTON_MIDDLE != 0;
    el.interaction.focused = focus == Some(el.uid);
    (holds_press, hovered)
}

/// A hidden element, and everything in it, isn't being hovered, pressed, clicked or focused.
fn clear_interaction(el: &mut Element) {
    el.interaction = Default::default();
    for child in &mut el.children {
        clear_interaction(child);
    }
}

/// Whether the element with this id is in the tree and shown, which means it can have focus and be pressed.
fn is_shown(el: &Element, uid: u32) -> bool {
    el.style.visible && (el.uid == uid || el.children.iter().any(|child| is_shown(child, uid)))
}

/// A layout the canvas loaded: its text and where it was read from.
#[derive(Clone)]
struct LayoutSource {
    text: String,
    base_dir: std::path::PathBuf,
    /// The file it came from, when it did.
    file: Option<std::path::PathBuf>,
}

/// When the canvas was made, for the clock it keeps when the host doesn't give one. A browser build has no clock to ask
/// (`Instant::now` panics there), so it stands still at 0 and the host sets the time every frame.
#[derive(Clone, Copy)]
struct Epoch(#[cfg(not(target_arch = "wasm32"))] std::time::Instant);

impl Epoch {
    fn now() -> Epoch {
        #[cfg(not(target_arch = "wasm32"))]
        return Epoch(std::time::Instant::now());
        #[cfg(target_arch = "wasm32")]
        Epoch()
    }

    fn elapsed(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.0.elapsed().as_secs_f64();
        #[cfg(target_arch = "wasm32")]
        0.0
    }
}

/// A hook the layout raised for the host: `emit(name)` in a trigger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEvent {
    /// What the layout calls it.
    pub name: String,
    /// The `id` of the element whose trigger raised it (empty if it has none).
    pub element: String,
}

/// How many events wait for a host that isn't reading them before the oldest are dropped.
const MAX_HOST_EVENTS: usize = 1024;

impl Canvas {
    /// The events the layout's triggers raised with `emit(name)` since the last call, oldest first. A host that wants to
    /// react to the layout (start a game, save settings) reads these once a frame.
    pub fn take_events(&mut self) -> Vec<HostEvent> {
        self.events.drain(..).collect()
    }

    /// The oldest event the layout raised with `emit(name)`, if any (one at a time, for hosts that read them in a loop).
    pub fn take_event(&mut self) -> Option<HostEvent> {
        self.events.pop_front()
    }

    /// Declares which layout file is this canvas's default: the one [`Canvas::load_default_layout`] loads. A host sets
    /// it once at startup (and a visual editor can write it into a project), so "show the UI" doesn't need the path again.
    pub fn set_default_layout(&mut self, path: impl Into<std::path::PathBuf>) {
        self.default_layout = Some(path.into());
    }

    pub fn default_layout(&self) -> Option<&Path> {
        self.default_layout.as_deref()
    }

    /// Loads the layout declared with [`Canvas::set_default_layout`]. Like any load, it changes nothing if the file has a
    /// mistake. Without a default declared, that is an error too.
    pub fn load_default_layout(&mut self) -> Result<(), LoadError> {
        let Some(path) = self.default_layout.clone() else {
            return Err(LoadError { diagnostics: vec![Diagnostic { line: 0, column: 0, message: "no default layout was declared (set_default_layout)".to_string() }], file: None });
        };
        self.load_xml_file(&path)
    }

    /// Runs the actions of the triggers whose events the elements noticed this frame.
    fn run_triggers(&mut self) {
        use crate::trigger::{self, Action, Target};
        let fired = trigger::drain();
        for event in fired {
            let Some(source) = self.root.find_uid_mut(event.uid) else {
                // Another canvas's element: leave it for that canvas.
                trigger::fire(event.uid, event.event);
                continue;
            };
            let actions: Vec<Action> = source.triggers.iter().filter(|t| t.event == event.event).flat_map(|t| t.actions.clone()).collect();
            let source_id = source.id.clone();
            for action in &actions {
                fn target<'a>(root: &'a mut Element, uid: u32, t: &Target) -> Option<&'a mut Element> {
                    match t {
                        Target::This => root.find_uid_mut(uid),
                        Target::Id(id) => root.find_mut(id),
                    }
                }
                match action {
                    Action::Play { animation, target: t } => {
                        if let Some(el) = target(&mut self.root, event.uid, t) {
                            if markup::set_attribute(el, "animation", animation, Path::new(".")).is_ok() {
                                el.restart_animation();
                            }
                        }
                    }
                    Action::Set { name, value, target: t } => {
                        if let Some(el) = target(&mut self.root, event.uid, t) {
                            let _ = markup::set_attribute(el, name, value, Path::new("."));
                        }
                    }
                    Action::Toggle(t) | Action::Show(t) | Action::Hide(t) => {
                        if let Some(el) = target(&mut self.root, event.uid, t) {
                            el.style.visible = match action {
                                Action::Toggle(_) => !el.style.visible,
                                Action::Show(_) => true,
                                _ => false,
                            };
                            dirty::invalidate();
                        }
                    }
                    Action::Emit(name) => {
                        if self.events.len() >= MAX_HOST_EVENTS {
                            self.events.pop_front();
                        }
                        self.events.push_back(HostEvent { name: name.clone(), element: source_id.clone() });
                    }
                }
            }
        }
    }
}

/// Calls `Element::update` on each element, parents before children.
fn run_updates(el: &mut Element, input: &Input, clipboard: &Clipboard, focus: &mut Option<u32>, just_focused: Option<u32>) {
    if !el.style.visible {
        return;
    }
    let ctx = UpdateCtx {
        input,
        rect: el.rect,
        interaction: el.interaction,
        just_focused: just_focused == Some(el.uid),
        release_focus: Cell::new(false),
        clipboard,
    };
    el.update(&ctx);
    if ctx.release_focus.get() && *focus == Some(el.uid) {
        *focus = None;
    }
    for child in &mut el.children {
        run_updates(child, input, clipboard, focus, just_focused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Key, KeyAction, KeyEvent, BUTTON_MIDDLE, BUTTON_RIGHT};

    /// A canvas 100 wide and `height` tall with three 40px-tall boxes stacked in the root, so 120px of content.
    fn canvas(height: u32) -> Canvas {
        let mut canvas = Canvas::new();
        canvas.width = 100;
        canvas.height = height;
        for _ in 0..3 {
            let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
            el.style.size.x = Some(100);
            el.style.size.y = Some(40);
            el.style.background = Color::BLACK;
        }
        canvas
    }

    fn mouse(canvas: &mut Canvas, x: f32, y: f32, buttons: u8, wheel: f32) {
        canvas.input.set_mouse(x, y, buttons, 0.0, wheel);
    }

    fn box_y(canvas: &Canvas, index: usize) -> i32 {
        canvas.root.children[index].rect.y
    }

    #[test]
    fn nothing_scrolls_when_the_content_fits() {
        let mut canvas = canvas(200);
        mouse(&mut canvas, 5.0, 5.0, 0, -3.0);
        canvas.draw();
        assert_eq!((canvas.scroll_y, canvas.content_height, canvas.max_scroll()), (0.0, 120, 0.0));
        assert_eq!(box_y(&canvas, 0), 0);
    }

    #[test]
    fn the_wheel_moves_everything_up_and_down() {
        let mut canvas = canvas(60); // 120 tall content in a 60 tall canvas: 60px of scroll.
        canvas.scroll_step = 10.0;

        mouse(&mut canvas, 5.0, 5.0, 0, -2.0); // Two notches toward the user: content moves up.
        canvas.draw();
        assert_eq!(canvas.scroll_y, 20.0);
        assert_eq!((box_y(&canvas, 0), box_y(&canvas, 1)), (-20, 20));

        mouse(&mut canvas, 5.0, 5.0, 0, 1.0); // One notch back: content moves down.
        canvas.draw();
        assert_eq!(canvas.scroll_y, 10.0);
        assert_eq!(box_y(&canvas, 0), -10);
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut canvas = canvas(60);
        canvas.scroll_step = 100.0;
        mouse(&mut canvas, 5.0, 5.0, 0, -5.0);
        canvas.draw();
        assert_eq!(canvas.scroll_y, 60.0, "can't go past the end");

        mouse(&mut canvas, 5.0, 5.0, 0, 5.0);
        canvas.draw();
        assert_eq!(canvas.scroll_y, 0.0, "can't go above the start");
    }

    #[test]
    fn the_wheel_only_counts_once() {
        let mut canvas = canvas(60);
        canvas.scroll_step = 10.0;
        mouse(&mut canvas, 5.0, 5.0, 0, -1.0);
        canvas.draw();
        canvas.draw(); // Drawn again without new input.
        assert_eq!(canvas.scroll_y, 10.0);
    }

    #[test]
    fn resizing_larger_pulls_the_scroll_back_in_range() {
        let mut canvas = canvas(60);
        canvas.scroll_y = 60.0;
        canvas.height = 100;
        canvas.draw();
        assert_eq!(canvas.scroll_y, 20.0);
    }

    /// Not a test: prints where a frame's time goes for a page like the example's.
    /// Run with `cargo test bench_frame -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_frame_phases() {
        for (width, height) in [(854, 480), (1920, 1080), (2560, 1440), (3840, 2160)] {
            println!("--- {width} x {height}");
            bench_frame_at(width, height);
        }
    }

    fn bench_frame_at(width: u32, height: u32) {
        use std::time::Instant;

        let mut canvas = Canvas::new();
        canvas.width = width;
        canvas.height = height;
        canvas.root.style.padding.base = 24;
        let card = canvas.root.add_child(Element::stack(Orientation::Vertical));
        card.style.size.x = Some(380);
        card.style.padding.base = 14;
        card.style.background = Color::BLACK;
        card.style.corner_radius = 16;
        for line in ["Hello, World!", "This card sets no color on its text. It inherits the canvas's, and a container can override it.", "Italic, for emphasis."] {
            card.add_child(Element::text(line));
        }
        for i in 0..24 {
            let item = canvas.root.add_child(Element::stack(Orientation::Vertical));
            item.style.size.x = Some(380);
            item.style.padding.base = 10;
            item.style.background = Color::BLACK;
            item.style.corner_radius = 8;
            item.add_child(Element::text(format!("Row {i}: hover me")));
        }
        canvas.draw(); // Warm up: glyphs get rasterized into the atlas the first time.

        const N: u32 = 100;
        let time = |label: &str, mut f: Box<dyn FnMut() + '_>| {
            let start = Instant::now();
            for _ in 0..N {
                f();
            }
            println!("{label:>22}: {:>8.3} ms", start.elapsed().as_secs_f64() * 1000.0 / f64::from(N));
        };

        let mut cmds = Vec::new();
        let (w, h) = (canvas.width, canvas.height);
        time("full draw (invalidated)", Box::new(|| { crate::dirty::invalidate(); canvas.draw(); }));
        time("idle draw (nothing changed)", Box::new(|| { canvas.draw(); }));
        time("measure only", Box::new(|| { outer_size(&canvas.root, w as i32, &canvas.text, &mut canvas.fonts); }));
        time("layout (measure + emit)", Box::new(|| {
            cmds.clear();
            let mut fixed = Vec::new();
            let mut view = View::new(Rect { x: 0, y: 0, w: w as i32, h: h as i32 }, &mut fixed);
            layout(&mut canvas.root, 0, 0, w as i32, &canvas.text, &mut canvas.fonts, &mut cmds, &mut view);
        }));
        let mut texture = Texture::default();
        time("texture reset", Box::new(|| texture.reset(w, h, Color::WHITE)));
        time("raster cmds", Box::new(|| texture.execute(&cmds, 0, &mut canvas.fonts)));
    }

    /// What the incremental repaint is allowed to be: exactly what drawing everything from scratch gives.
    fn assert_matches_full_redraw(canvas: &mut Canvas, what: &str) {
        let incremental = canvas.draw().data.clone();
        canvas.painted_size = (0, 0); // Forces a repaint of everything.
        let full = canvas.draw().data.clone();
        assert!(incremental == full, "{what}: the partial repaint differs from a full one");
    }

    #[test]
    fn partial_repaint_always_matches_a_full_one() {
        let mut canvas = Canvas::new();
        canvas.width = 220;
        canvas.height = 160;
        canvas.background = Color { r: 30, g: 30, b: 30, a: 1.0 };
        canvas.text.foreground = Color::WHITE;
        // Overlapping, translucent, rounded, bordered boxes and text, so a wrong region would show.
        for i in 0..12 {
            let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
            el.style.size.x = Some(200 - i * 4);
            el.style.padding.base = 6;
            el.style.margin.base = 2;
            el.style.background = Color { r: (i * 20) as u8, g: 80, b: 160, a: 0.6 };
            el.style.corner_radius = (i % 4) as u16 * 3;
            el.style.border_size.base = (i % 3) as u16;
            el.add_child(Element::text(format!("Row {i} with some text")));
        }
        let badge = canvas.root.add_child(Element::stack(Orientation::Vertical));
        badge.style.position = Position::Fixed;
        badge.style.inset.top = Some(20);
        badge.style.inset.left = Some(100);
        badge.style.size.x = Some(70);
        badge.style.size.y = Some(40);
        badge.style.background = Color { r: 255, g: 180, b: 0, a: 0.8 };
        badge.style.corner_radius = 10;
        assert_matches_full_redraw(&mut canvas, "first draw");

        let mut seed = 12345u32;
        let mut next = move |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % n
        };
        let (mut partial, mut total) = (0, 0);
        for step in 0..300 {
            let rows = canvas.root.children.len() - 1;
            match next(5) {
                0 => {
                    let i = next(rows as u32) as usize;
                    canvas.root.children[i].style.background = Color { r: next(255) as u8, g: next(255) as u8, b: next(255) as u8, a: 0.2 + next(8) as f32 / 10.0 };
                }
                1 => {
                    let i = next(rows as u32) as usize;
                    canvas.root.children[i].children[0].set_text(format!("Changed {} {}", step, "x".repeat(next(12) as usize)));
                }
                2 => {
                    let badge = &mut canvas.root.children[rows];
                    badge.style.inset.top = Some(next(100) as i32);
                    badge.style.inset.left = Some(next(150) as i32);
                }
                3 => {
                    let i = next(rows as u32) as usize;
                    canvas.root.children[i].style.corner_radius = next(14) as u16;
                }
                _ => canvas.root.children[next(rows as u32) as usize].style.border_size.base = next(4) as u16,
            }
            crate::dirty::invalidate();
            let before = canvas.paints;
            let area = {
                canvas.draw();
                (canvas.dirty.w * canvas.dirty.h) as i64
            };
            total += 1;
            if canvas.paints != before && area < i64::from(canvas.width) * i64::from(canvas.height) {
                partial += 1;
            }
            assert_matches_full_redraw(&mut canvas, &format!("step {step}"));
        }
        assert!(partial > total / 3, "most edits here are small, so most repaints should be partial ({partial} of {total})");
    }

    #[test]
    fn a_change_that_looks_the_same_repaints_nothing() {
        let mut canvas = canvas(120);
        canvas.draw();
        let version = canvas.version;
        crate::dirty::invalidate(); // Layout again, with the very same result.
        canvas.draw();
        assert_eq!(canvas.version, version, "identical commands, so nothing to upload");
    }

    #[test]
    fn scrolled_elements_are_hit_where_they_are_drawn() {
        let mut canvas = canvas(60);
        canvas.scroll_y = 40.0; // The second box is now at the top.
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        let hovered: Vec<bool> = canvas.root.children.iter().map(|c| c.interaction.hovered).collect();
        assert_eq!(hovered, vec![false, true, false]);
    }

    #[test]
    fn hover_bubbles_up_and_leaves_with_the_cursor() {
        let mut canvas = canvas(200);
        mouse(&mut canvas, 5.0, 45.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.interaction.hovered && canvas.root.children[1].interaction.hovered);
        assert!(!canvas.root.children[0].interaction.hovered);

        mouse(&mut canvas, f32::NAN, f32::NAN, 0, 0.0); // The cursor left the window.
        canvas.draw();
        assert!(!canvas.root.interaction.hovered && !canvas.root.children[1].interaction.hovered);
    }

    #[test]
    fn a_click_is_a_press_and_release_on_the_same_element() {
        let mut canvas = canvas(200);
        let states = |canvas: &Canvas| canvas.root.children.iter().map(|c| (c.interaction.pressed, c.interaction.clicked)).collect::<Vec<_>>();

        mouse(&mut canvas, 5.0, 45.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        assert_eq!(states(&canvas), vec![(false, false), (true, false), (false, false)], "pressed while held");

        mouse(&mut canvas, 5.0, 45.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        assert_eq!(states(&canvas)[1], (true, false), "still held, not clicked yet");

        mouse(&mut canvas, 5.0, 45.0, 0, 0.0);
        canvas.draw();
        assert_eq!(states(&canvas), vec![(false, false), (false, true), (false, false)], "clicked on release");
        assert!(canvas.root.interaction.clicked, "and the click bubbles to the container");

        mouse(&mut canvas, 5.0, 45.0, 0, 0.0);
        canvas.draw();
        assert!(!canvas.root.children[1].interaction.clicked, "a click lasts one frame");
    }

    /// A 200x100 canvas the way a game HUD is: a full-screen container that the mouse passes through, holding a
    /// 40x20 "hotbar" at the top left that is a real target.
    fn hud() -> Canvas {
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 100;
        let screen = canvas.root.add_child(Element::stack(Orientation::Vertical));
        screen.style.size.x = Some(200);
        screen.style.size.y = Some(100);
        screen.style.pointer_events = PointerEvents::None;
        let hotbar = screen.add_child(Element::stack(Orientation::Vertical));
        hotbar.style.size.x = Some(40);
        hotbar.style.size.y = Some(20);
        hotbar.style.background = Color::BLACK;
        canvas
    }

    #[test]
    fn a_hud_container_the_mouse_passes_through_leaves_the_game_clickable() {
        let mut canvas = hud();
        mouse(&mut canvas, 150.0, 70.0, 0, 0.0); // Over the HUD's container, but not its hotbar.
        canvas.draw();
        assert!(!canvas.wants_mouse(), "empty HUD space is the game's");
        assert!(!canvas.root.children[0].interaction.hovered, "and the container itself isn't hovered");

        mouse(&mut canvas, 10.0, 10.0, 0, 0.0); // Over the hotbar.
        canvas.draw();
        assert!(canvas.wants_mouse(), "the hotbar is Pincel's");
        assert!(canvas.root.children[0].children[0].interaction.hovered);
        assert!(canvas.root.children[0].interaction.hovered, "and the container counts as hovered while something in it is");
    }

    #[test]
    fn a_press_that_began_on_something_keeps_the_mouse_until_it_is_released() {
        let mut canvas = hud();
        mouse(&mut canvas, 10.0, 10.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(&mut canvas, 150.0, 70.0, BUTTON_LEFT, 0.0); // Dragged off onto empty HUD.
        canvas.draw();
        assert!(canvas.wants_mouse(), "a drag that began on the hotbar isn't the game's");
        mouse(&mut canvas, 150.0, 70.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.wants_mouse(), "the frame it is released is still the canvas's: the release ends its press");
        canvas.draw();
        assert!(!canvas.wants_mouse(), "and after that, over nothing, the mouse is the host's again");
    }

    #[test]
    fn the_mouse_goes_through_to_what_is_underneath() {
        let mut canvas = Canvas::new();
        canvas.width = 100;
        canvas.height = 100;
        let under = canvas.root.add_child(Element::stack(Orientation::Vertical));
        under.style.size.x = Some(50);
        under.style.size.y = Some(50);
        under.style.background = Color::BLACK;
        // A see-through overlay on top of it, which comes later in the tree.
        let over = canvas.root.add_child(Element::stack(Orientation::Vertical));
        over.style.position = Position::Absolute;
        over.style.size.x = Some(100);
        over.style.size.y = Some(100);
        over.style.pointer_events = PointerEvents::None;

        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.root.children[0].interaction.clicked, "the element below got the click, not the overlay");
        assert!(!canvas.root.children[1].interaction.clicked && !canvas.root.children[1].interaction.hovered);

        // The same overlay, but taking the mouse, does take the click.
        canvas.root.children[1].style.pointer_events = PointerEvents::Auto;
        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.root.children[1].interaction.clicked && !canvas.root.children[0].interaction.clicked);
    }

    #[test]
    fn each_mouse_button_clicks_on_its_own() {
        let mut canvas = canvas(200);
        let (first, second) = (5.0, 45.0); // Over the first and second of the three boxes.
        let state = |canvas: &Canvas, i: usize| (canvas.root.children[i].interaction.pressed_buttons, canvas.root.children[i].interaction.clicked_buttons);

        // A right press and release on the first box.
        mouse(&mut canvas, 5.0, first, BUTTON_RIGHT, 0.0);
        canvas.draw();
        assert_eq!(state(&canvas, 0), (BUTTON_RIGHT, 0));
        assert!(!canvas.root.children[0].interaction.pressed, "the left-button flag is for the left button only");
        mouse(&mut canvas, 5.0, first, 0, 0.0);
        canvas.draw();
        assert_eq!(state(&canvas, 0), (0, BUTTON_RIGHT));
        assert!(!canvas.root.children[0].interaction.clicked);
        assert!(canvas.root.children[0].interaction.rmb_clicked);

        // Left on one box and right on another at the same time, each its own click.
        mouse(&mut canvas, 5.0, first, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(&mut canvas, 5.0, second, BUTTON_LEFT | BUTTON_RIGHT, 0.0);
        canvas.draw();
        assert_eq!(state(&canvas, 0).0, BUTTON_LEFT, "the left press began on the first box");
        assert_eq!(state(&canvas, 1).0, BUTTON_RIGHT, "the right press began on the second");
        mouse(&mut canvas, 5.0, second, 0, 0.0); // Both let go over the second box.
        canvas.draw();
        assert_eq!(state(&canvas, 1).1, BUTTON_RIGHT, "right clicks the box it began on, which is under the cursor");
        assert_eq!(state(&canvas, 0).1, 0, "left began on the first, but let go over the second: no click");
    }

    #[test]
    fn middle_clicks_work_too_and_do_not_focus_inputs() {
        let mut canvas = canvas_with_input();
        mouse(&mut canvas, 10.0, 10.0, BUTTON_MIDDLE, 0.0);
        canvas.draw();
        mouse(&mut canvas, 10.0, 10.0, 0, 0.0);
        canvas.draw();
        assert_eq!(canvas.root.children[0].interaction.clicked_buttons, BUTTON_MIDDLE);
        assert!(canvas.root.children[0].interaction.mmb_clicked);
        assert!(!canvas.wants_keyboard(), "only the left button focuses");
    }

    #[test]
    fn dragging_off_the_element_before_releasing_is_not_a_click() {
        let mut canvas = canvas(200);
        mouse(&mut canvas, 5.0, 45.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(&mut canvas, 5.0, 5.0, BUTTON_LEFT, 0.0); // Dragged up onto the first box.
        canvas.draw();
        assert!(canvas.root.children[1].interaction.pressed, "the press stays with where it began");
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children.iter().all(|c| !c.interaction.clicked));
    }

    #[test]
    fn pressing_on_empty_space_then_releasing_over_an_element_is_not_a_click() {
        let mut canvas = canvas(200);
        mouse(&mut canvas, 5.0, 150.0, BUTTON_LEFT, 0.0); // Below all three boxes.
        canvas.draw();
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children.iter().all(|c| !c.interaction.clicked));
    }

    fn counts(canvas: &Canvas) -> (u64, u64, u64) {
        (canvas.layouts, canvas.paints, canvas.version)
    }

    #[test]
    fn a_frame_where_nothing_changed_does_no_work() {
        let mut canvas = canvas(200);
        canvas.draw();
        let after_first = counts(&canvas);
        assert_eq!((after_first.0, after_first.1), (1, 1));
        for _ in 0..5 {
            canvas.draw();
        }
        assert_eq!(counts(&canvas), after_first, "no new layout, no new pixels, same version");
    }

    #[test]
    fn hover_still_tracks_the_mouse_when_nothing_needs_drawing() {
        let mut canvas = canvas(200);
        canvas.draw();
        let before = counts(&canvas);

        mouse(&mut canvas, 5.0, 45.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children[1].interaction.hovered);
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children[0].interaction.hovered && !canvas.root.children[1].interaction.hovered);
        assert_eq!(counts(&canvas), before, "the mouse moving is not a reason to redraw by itself");
    }

    #[test]
    fn setting_what_is_already_set_costs_nothing_but_a_real_change_lays_out_again() {
        use crate::dirty::set;
        let mut canvas = canvas(200);
        let text = canvas.root.add_child(Element::text("hello"));
        let text_ptr: *mut Element = text;
        canvas.draw();
        let before = counts(&canvas);

        // The tree is only touched from this test's thread and the pointer stays valid, since children are boxed.
        let text = unsafe { &mut *text_ptr };
        set(&mut canvas.root.children[0].style.size.y, Some(40));
        assert!(text.set_text("hello"));
        canvas.draw();
        assert_eq!(counts(&canvas), before, "same values");

        set(&mut canvas.root.children[0].style.size.y, Some(50));
        canvas.draw();
        assert_eq!((canvas.layouts, canvas.paints), (before.0 + 1, before.1 + 1));
        assert_eq!(canvas.root.children[1].rect.y, 50, "and the new size took effect");

        assert!(unsafe { &mut *text_ptr }.set_text("different"));
        canvas.draw();
        assert_eq!(canvas.layouts, before.0 + 2);
    }

    #[test]
    fn scrolling_redraws_but_does_not_lay_out_again() {
        let mut canvas = canvas(60);
        canvas.scroll_step = 10.0;
        canvas.draw();
        let before = counts(&canvas);

        mouse(&mut canvas, 5.0, 5.0, 0, -1.0);
        canvas.draw();
        assert_eq!((canvas.layouts, canvas.paints), (before.0, before.1 + 1));
        assert!(canvas.version > before.2);
        assert_eq!(box_y(&canvas, 0), -10, "the cached rects moved with it");
    }

    #[test]
    fn resizing_lays_out_again_only_when_the_width_changed() {
        let mut canvas = canvas(200);
        canvas.draw();
        let before = counts(&canvas);

        canvas.height = 150;
        canvas.draw();
        assert_eq!((canvas.layouts, canvas.paints), (before.0, before.1 + 1), "a new height needs new pixels, not new layout");
        assert_eq!(canvas.texture.height, 150);

        canvas.width = 80;
        canvas.draw();
        assert_eq!(canvas.layouts, before.0 + 1, "text could wrap differently at a new width");
    }

    use crate::element::ElementKind;
    use crate::text_input::{InputKind, InputState};

    /// A 200x100 canvas whose only child is a 120x24 single-line input at the top left.
    fn canvas_with_input() -> Canvas {
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 100;
        let input = canvas.root.add_child(Element::input(InputKind::Text));
        input.style.size.x = Some(120);
        input.style.size.y = Some(24);
        input.style.background = Color::WHITE;
        canvas
    }

    fn input_state(canvas: &Canvas) -> &InputState {
        match &canvas.root.children[0].kind {
            ElementKind::Input(state) => state,
            other => panic!("expected an input, got {other:?}"),
        }
    }

    fn type_text(canvas: &mut Canvas, text: &str) {
        canvas.input.set_keyboard(Vec::new(), text.to_string(), 0);
        canvas.draw();
    }

    fn press_key(canvas: &mut Canvas, key: Key) {
        canvas.input.set_keyboard(vec![KeyEvent { key, action: KeyAction::Press }], String::new(), 0);
        canvas.draw();
    }

    fn click(canvas: &mut Canvas, x: f32, y: f32) {
        mouse(canvas, x, y, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(canvas, x, y, 0, 0.0);
        canvas.draw();
    }

    #[test]
    fn clicking_an_input_focuses_it_and_typing_edits_it() {
        let mut canvas = canvas_with_input();
        canvas.draw();
        assert!(!canvas.wants_keyboard());
        type_text(&mut canvas, "ignored"); // Not focused, so the keyboard isn't for it.
        assert_eq!(input_state(&canvas).value, "");

        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.wants_keyboard() && canvas.root.children[0].interaction.focused);

        type_text(&mut canvas, "hi");
        let state = input_state(&canvas);
        assert_eq!((state.value.as_str(), state.caret, state.changed), ("hi", 2, true));
        canvas.draw();
        assert!(!input_state(&canvas).changed, "changed lasts one frame");

        press_key(&mut canvas, Key::Backspace);
        assert_eq!(input_state(&canvas).value, "h");
    }

    fn press_with(canvas: &mut Canvas, keys: &[Key], modifiers: u8) {
        let events = keys.iter().map(|&key| KeyEvent { key, action: KeyAction::Press }).collect();
        canvas.input.set_keyboard(events, String::new(), modifiers);
        canvas.draw();
    }

    /// Where character boundary `i` of the input's first line is, on the canvas (the input is at the left edge).
    fn boundary(canvas: &Canvas, i: usize) -> f32 {
        input_state(canvas).geometry.columns[0][i]
    }

    /// Clicks (press and release) `offset` pixels right of boundary `i`, at the middle of the input's height.
    fn click_at(canvas: &mut Canvas, i: usize, offset: f32) {
        let x = boundary(canvas, i) + offset;
        click(canvas, x, 10.0);
    }

    /// Moves the mouse to `offset` pixels right of boundary `i` with these buttons held, and draws.
    fn mouse_at(canvas: &mut Canvas, i: usize, offset: f32, buttons: u8) {
        let x = boundary(canvas, i) + offset;
        mouse(canvas, x, 10.0, buttons, 0.0);
        canvas.draw();
    }

    fn selection_boxes(canvas: &Canvas) -> usize {
        let color = crate::style::Style::default().selection_color;
        canvas.cmds.iter().filter(|c| matches!(c, DrawCmd::Box { background, rect, .. } if *background == color && rect.w > 0)).count()
    }

    #[test]
    fn a_click_in_the_text_puts_the_caret_between_the_characters_it_landed_nearest() {
        let mut canvas = canvas_with_input();
        canvas.root.children[0].set_text("hello world");
        canvas.draw();
        click_at(&mut canvas, 5, 1.0);
        assert_eq!((input_state(&canvas).caret, input_state(&canvas).anchor), (5, 5));

        click_at(&mut canvas, 2, -1.0);
        assert_eq!(input_state(&canvas).caret, 2);
        click(&mut canvas, 115.0, 10.0); // Past the end of the text, still inside the box.
        assert_eq!(input_state(&canvas).caret, 11);
    }

    #[test]
    fn dragging_across_the_text_selects_it_and_it_is_drawn() {
        let mut canvas = canvas_with_input();
        canvas.root.children[0].set_text("hello world");
        canvas.draw();
        mouse_at(&mut canvas, 2, 1.0, BUTTON_LEFT);
        assert_eq!(selection_boxes(&canvas), 0, "just a caret so far");

        mouse_at(&mut canvas, 7, 1.0, BUTTON_LEFT); // Held, and moved.
        assert_eq!((input_state(&canvas).selection(), input_state(&canvas).selected_text().as_str()), (Some((2, 7)), "llo w"));
        assert_eq!(selection_boxes(&canvas), 1, "a highlight behind the selected characters");
        let carets = canvas.cmds.iter().filter(|c| matches!(c, DrawCmd::Box { rect, .. } if rect.w == 2 && rect.h > 4)).count();
        assert_eq!(carets, 0, "and no caret while something is selected");

        mouse_at(&mut canvas, 7, 1.0, 0);
        assert_eq!(input_state(&canvas).selection(), Some((2, 7)), "it stays after the mouse is released");
        type_text(&mut canvas, "X");
        assert_eq!(input_state(&canvas).value, "heXorld", "and typing replaces it");
    }

    #[test]
    fn shift_click_extends_a_selection() {
        let mut canvas = canvas_with_input();
        canvas.root.children[0].set_text("hello world");
        canvas.draw();
        click_at(&mut canvas, 2, 1.0);
        canvas.input.set_keyboard(Vec::new(), String::new(), crate::input::MOD_SHIFT);
        click_at(&mut canvas, 8, 1.0);
        assert_eq!(input_state(&canvas).selection(), Some((2, 8)));
    }

    #[test]
    fn the_selection_is_only_shown_while_the_input_has_focus() {
        let mut canvas = canvas_with_input();
        canvas.root.children[0].set_text("hello");
        canvas.draw();
        click(&mut canvas, 10.0, 10.0);
        press_with(&mut canvas, &[Key::A], crate::input::MOD_CONTROL);
        assert_eq!(selection_boxes(&canvas), 1);
        click(&mut canvas, 150.0, 80.0); // Click away.
        assert_eq!(selection_boxes(&canvas), 0, "hidden when unfocused");
        assert_eq!(input_state(&canvas).selection(), Some((0, 5)), "but remembered");
    }

    #[test]
    fn copy_and_paste_work_through_the_canvas_clipboard() {
        let mut canvas = canvas_with_input();
        click(&mut canvas, 10.0, 10.0);
        type_text(&mut canvas, "abc");
        press_with(&mut canvas, &[Key::A], crate::input::MOD_CONTROL);
        press_with(&mut canvas, &[Key::C], crate::input::MOD_CONTROL);
        assert_eq!(canvas.clipboard.get(), "abc");
        press_with(&mut canvas, &[Key::Right], 0); // Collapses to the end.
        press_with(&mut canvas, &[Key::V], crate::input::MOD_CONTROL);
        assert_eq!(input_state(&canvas).value, "abcabc");

        press_with(&mut canvas, &[Key::A], crate::input::MOD_CONTROL);
        press_with(&mut canvas, &[Key::X], crate::input::MOD_CONTROL);
        assert_eq!((input_state(&canvas).value.as_str(), canvas.clipboard.get().as_str()), ("", "abcabc"));
    }

    #[test]
    fn a_second_input_pastes_what_the_first_copied() {
        let mut canvas = canvas_with_input();
        let second = canvas.root.add_child(Element::input(InputKind::Text));
        second.style.size.x = Some(120);
        second.style.size.y = Some(24);
        canvas.draw();

        click(&mut canvas, 10.0, 10.0);
        type_text(&mut canvas, "shared");
        press_with(&mut canvas, &[Key::A, Key::C], crate::input::MOD_CONTROL);
        click(&mut canvas, 10.0, 35.0); // The second input is under the first.
        press_with(&mut canvas, &[Key::V], crate::input::MOD_CONTROL);
        match &canvas.root.children[1].kind {
            ElementKind::Input(state) => assert_eq!(state.value, "shared"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn clicking_does_not_move_the_caret_of_an_input_that_was_not_clicked() {
        let mut canvas = canvas_with_input();
        canvas.root.children[0].set_text("hello");
        canvas.draw();
        let before = input_state(&canvas).caret;
        click(&mut canvas, 150.0, 80.0); // Beside it.
        assert_eq!(input_state(&canvas).caret, before);
    }

    #[test]
    fn clicking_elsewhere_or_pressing_escape_drops_the_focus() {
        let mut canvas = canvas_with_input();
        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.wants_keyboard());
        click(&mut canvas, 150.0, 80.0); // Empty canvas.
        assert!(!canvas.wants_keyboard());
        type_text(&mut canvas, "x");
        assert_eq!(input_state(&canvas).value, "");

        click(&mut canvas, 10.0, 10.0);
        press_key(&mut canvas, Key::Escape);
        assert!(!canvas.wants_keyboard());
        assert!(!canvas.root.children[0].interaction.focused || canvas.focus.is_none());
    }

    #[test]
    fn enter_reports_a_submit_for_one_frame() {
        let mut canvas = canvas_with_input();
        click(&mut canvas, 10.0, 10.0);
        type_text(&mut canvas, "go");
        press_key(&mut canvas, Key::Enter);
        assert!(input_state(&canvas).submitted);
        assert!(canvas.wants_keyboard(), "submitting doesn't drop the focus");
        canvas.draw();
        assert!(!input_state(&canvas).submitted);
    }

    /// A 200x40 canvas with a 100x60 list at the top left, holding five 100x30 items (150px of content, so 90 of scroll).
    fn canvas_with_list(overflow: Overflow) -> Canvas {
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 40;
        canvas.scroll_step = 10.0;
        let list = canvas.root.add_child(Element::stack(Orientation::Vertical));
        list.style.size.x = Some(100);
        list.style.size.y = Some(60);
        list.style.overflow = overflow;
        list.style.background = Color::WHITE;
        for _ in 0..5 {
            let item = list.add_child(Element::stack(Orientation::Vertical));
            item.style.size.x = Some(100);
            item.style.size.y = Some(30);
            item.style.background = Color::BLACK;
        }
        canvas
    }

    fn list(canvas: &Canvas) -> &Element {
        &canvas.root.children[0]
    }

    #[test]
    fn a_scrolling_element_knows_how_much_of_its_content_is_out_of_view() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        assert_eq!((list(&canvas).scroll.max_x, list(&canvas).scroll.max_y), (0, 90));
        assert_eq!(list(&canvas).rect.h, 60, "it keeps its own size");
        assert_eq!(canvas.content_height, 60, "and the page's content is the list, not what is inside it");
    }

    #[test]
    fn its_children_are_clipped_to_its_box_but_it_is_not() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        let clips: Vec<Option<Rect>> = canvas.cmds.iter().map(|c| match c { DrawCmd::Box { clip, .. } => *clip, _ => panic!() }).collect();
        assert_eq!(clips[0], None, "the list's own background isn't cut by itself");
        assert!(clips[1..].iter().all(|c| *c == Some(Rect { x: 0, y: 0, w: 100, h: 60 })), "its items are: {clips:?}");
    }

    #[test]
    fn the_wheel_over_a_scrolling_element_scrolls_it_and_not_the_page() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        mouse(&mut canvas, 10.0, 10.0, 0, -2.0);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 20);
        assert_eq!(canvas.scroll_y, 0.0, "the page stayed where it was, though it could have scrolled");
        assert_eq!(list(&canvas).children[0].rect.y, -20, "and the items moved");
        assert_eq!(list(&canvas).rect.y, 0, "while the list didn't");

        mouse(&mut canvas, 10.0, 10.0, 0, 1.0);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 10, "and back");
    }

    #[test]
    fn the_wheel_over_empty_canvas_still_scrolls_the_page() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        mouse(&mut canvas, 150.0, 10.0, 0, -2.0); // Beside the list, over no element at all.
        canvas.draw();
        assert!(!canvas.wants_mouse(), "the mouse is free for clicks there");
        assert_eq!((list(&canvas).scroll.y, canvas.scroll_y), (0, 20.0), "but the page scrolls, since it can");
        assert_eq!(canvas.wheel_consumed(), (false, true));
    }

    #[test]
    fn a_page_with_nothing_to_scroll_leaves_the_wheel_to_the_host() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.height = 100; // Everything fits.
        canvas.draw();
        mouse(&mut canvas, 150.0, 10.0, 0, -2.0);
        canvas.draw();
        assert_eq!((canvas.scroll_y, canvas.wheel_consumed()), (0.0, (false, false)), "nothing moved, so the host's");
    }

    #[test]
    fn a_wheel_with_the_cursor_outside_the_canvas_is_not_used() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        mouse(&mut canvas, f32::NAN, f32::NAN, 0, -2.0); // The cursor isn't over the canvas at all.
        canvas.draw();
        assert_eq!((canvas.scroll_y, canvas.wheel_consumed()), (0.0, (false, false)));
        mouse(&mut canvas, 500.0, 10.0, 0, -2.0); // Off the right edge of a 200 wide canvas.
        canvas.draw();
        assert_eq!(canvas.scroll_y, 0.0);
    }

    #[test]
    fn the_wheel_over_the_page_content_scrolls_the_page_and_says_so() {
        let mut canvas = canvas_with_list(Overflow::Visible); // Not scrolling itself.
        canvas.draw();
        mouse(&mut canvas, 10.0, 10.0, 0, -2.0);
        canvas.draw();
        assert_eq!(canvas.scroll_y, 20.0);
        assert_eq!(canvas.wheel_consumed(), (false, true));
    }

    #[test]
    fn a_scrolling_element_reports_the_wheel_as_used_and_one_at_its_end_does_not() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.height = 60; // The page has nothing to scroll either.
        canvas.draw();
        mouse(&mut canvas, 10.0, 10.0, 0, -1.0);
        canvas.draw();
        assert_eq!(canvas.wheel_consumed(), (false, true), "the list took it");

        canvas.root.children[0].set_scroll(0, 90);
        canvas.draw();
        mouse(&mut canvas, 10.0, 10.0, 0, -1.0);
        canvas.draw();
        assert_eq!(canvas.wheel_consumed(), (false, false), "the list is at its end and the page can't move: the host's again");
    }

    #[test]
    fn an_element_at_the_end_of_its_scroll_hands_the_wheel_to_the_page() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        canvas.root.children[0].set_scroll(0, 90);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 90);

        mouse(&mut canvas, 10.0, 10.0, 0, -1.0); // Further down than it goes.
        canvas.draw();
        assert_eq!((list(&canvas).scroll.y, canvas.scroll_y), (90, 10.0), "so the page takes it");
    }

    #[test]
    fn the_innermost_scroller_gets_the_wheel_and_passes_it_out_when_it_is_done() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.height = 200;
        // Put a smaller scroller inside the first item: 50 tall with 80 of content.
        let inner = canvas.root.children[0].children[0].add_child(Element::stack(Orientation::Vertical));
        inner.style.size.x = Some(50);
        inner.style.size.y = Some(20);
        inner.style.overflow = Overflow::Scroll;
        for _ in 0..2 {
            let line = inner.add_child(Element::stack(Orientation::Vertical));
            line.style.size.x = Some(50);
            line.style.size.y = Some(15);
        }
        canvas.draw();
        assert_eq!(canvas.root.children[0].children[0].children[0].scroll.max_y, 10);

        mouse(&mut canvas, 5.0, 5.0, 0, -1.0);
        canvas.draw();
        assert_eq!((canvas.root.children[0].children[0].children[0].scroll.y, list(&canvas).scroll.y), (10, 0), "inner first");
        mouse(&mut canvas, 5.0, 5.0, 0, -1.0);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 10, "then, with the inner one at its end, the outer");
    }

    #[test]
    fn what_is_scrolled_out_of_view_cannot_be_hovered_or_clicked() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.height = 200;
        canvas.draw();
        // The fourth item is at y = 90..120 in content, so it is well below the 60px list, but over empty canvas.
        let item = |canvas: &Canvas, i: usize| canvas.root.children[0].children[i].interaction;
        mouse(&mut canvas, 10.0, 100.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(&mut canvas, 10.0, 100.0, 0, 0.0);
        canvas.draw();
        assert!(!item(&canvas, 3).hovered && !item(&canvas, 3).clicked, "it is there on paper, but cut off");
        assert!(!list(&canvas).interaction.hovered);

        mouse(&mut canvas, 10.0, 40.0, 0, 0.0); // Inside the list, over the second item.
        canvas.draw();
        assert!(item(&canvas, 1).hovered && !item(&canvas, 0).hovered);
    }

    #[test]
    fn hidden_overflow_clips_but_does_not_scroll() {
        let mut canvas = canvas_with_list(Overflow::Hidden);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.max_y, 0);
        assert!(canvas.cmds.iter().skip(1).all(|c| matches!(c, DrawCmd::Box { clip: Some(_), .. })), "still clipped");
        mouse(&mut canvas, 10.0, 10.0, 0, -2.0);
        canvas.draw();
        assert_eq!((list(&canvas).scroll.y, canvas.scroll_y), (0, 20.0), "so the wheel goes to the page");
    }

    #[test]
    fn a_scroller_can_be_set_to_follow_its_content() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.root.children[0].style.stick_to_end = true;
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 90, "starts at the end");

        let item = canvas.root.children[0].add_child(Element::stack(Orientation::Vertical));
        item.style.size.x = Some(100);
        item.style.size.y = Some(30);
        canvas.draw();
        assert_eq!((list(&canvas).scroll.y, list(&canvas).scroll.max_y), (120, 120), "it followed the new content");

        // Once the user has scrolled up, it leaves them where they are.
        canvas.root.children[0].set_scroll(0, 50);
        canvas.draw();
        let item = canvas.root.children[0].add_child(Element::stack(Orientation::Vertical));
        item.style.size.x = Some(100);
        item.style.size.y = Some(30);
        canvas.draw();
        assert_eq!((list(&canvas).scroll.y, list(&canvas).scroll.max_y), (50, 150));
    }

    #[test]
    fn asking_to_scroll_too_far_stops_at_the_end() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        canvas.draw();
        canvas.root.children[0].set_scroll(0, 10_000);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 90);
        canvas.root.children[0].set_scroll(0, 0);
        canvas.draw();
        assert_eq!(list(&canvas).scroll.y, 0);
    }

    #[test]
    fn placed_children_stay_put_in_a_scroller_and_a_fixed_one_is_not_clipped_by_it() {
        let mut canvas = canvas_with_list(Overflow::Scroll);
        let badge = canvas.root.children[0].add_child(Element::stack(Orientation::Vertical));
        badge.style.position = Position::Absolute;
        badge.style.size.x = Some(10);
        badge.style.size.y = Some(10);
        badge.style.inset.left = Some(5);
        badge.style.inset.top = Some(5);
        badge.style.background = Color::WHITE;
        let bar = canvas.root.children[0].add_child(Element::stack(Orientation::Vertical));
        bar.style.position = Position::Fixed;
        bar.style.size.x = Some(10);
        bar.style.size.y = Some(10);
        bar.style.background = Color::WHITE;
        canvas.draw();
        canvas.root.children[0].set_scroll(0, 40);
        canvas.draw();

        let badge = &canvas.root.children[0].children[5];
        assert_eq!(badge.rect.y, 5, "it didn't scroll with the content");
        assert!(canvas.cmds.iter().any(|c| matches!(c, DrawCmd::Box { rect, clip: Some(_), .. } if rect.w == 10)), "but it is clipped by the box");
        assert!(canvas.fixed_cmds.iter().all(|c| matches!(c, DrawCmd::Box { clip: None, .. })), "the pinned one is not");
    }

    /// A canvas with one 20x20 box (red, with a one second linear transition) and a text line inside it.
    fn canvas_with_fading_box() -> Canvas {
        use crate::anim::Transition;
        use crate::style::Easing;
        let mut canvas = Canvas::new();
        canvas.width = 100;
        canvas.height = 100;
        canvas.set_time(0.0);
        let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
        el.style.size.x = Some(20);
        el.style.size.y = Some(20);
        el.style.background = Color { r: 255, g: 0, b: 0, a: 1.0 };
        el.style.foreground = Some(Color { r: 255, g: 0, b: 0, a: 1.0 });
        el.style.transition = Transition { duration: 1.0, easing: Easing::Linear };
        el.add_child(Element::text("hi"));
        canvas
    }

    const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 1.0 };

    fn box_background(canvas: &Canvas) -> Color {
        canvas.cmds.iter().find_map(|c| match c { DrawCmd::Box { background, .. } => Some(*background), _ => None }).unwrap()
    }

    fn text_color(canvas: &Canvas) -> Color {
        canvas.cmds.iter().find_map(|c| match c { DrawCmd::Text { color, .. } => Some(*color), _ => None }).unwrap()
    }

    #[test]
    fn a_color_change_fades_over_the_transitions_duration() {
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        assert!(!canvas.is_animating());

        crate::dirty::set(&mut canvas.root.children[0].style.background, BLUE);
        canvas.draw(); // At t = 0, the moment it was changed: still red.
        assert_eq!(box_background(&canvas).r, 255);
        assert!(canvas.is_animating());

        canvas.set_time(0.5);
        canvas.draw();
        let half = box_background(&canvas);
        assert_eq!((half.r, half.b), (128, 128), "halfway");
        assert!(canvas.is_animating());

        canvas.set_time(1.0);
        canvas.draw();
        assert_eq!(box_background(&canvas), BLUE, "arrived, and drawn that way");
        assert!(!canvas.is_animating());
    }

    #[test]
    fn a_finished_transition_costs_nothing_again() {
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        crate::dirty::set(&mut canvas.root.children[0].style.background, BLUE);
        for t in [0.0, 0.5, 1.0] {
            canvas.set_time(t);
            canvas.draw();
        }
        let done = counts(&canvas);
        for t in [1.5, 2.0, 3.0] {
            canvas.set_time(t);
            canvas.draw();
        }
        assert_eq!(counts(&canvas), done, "no layout, no pixels, same version");
    }

    #[test]
    fn setting_the_same_target_again_does_not_restart_the_fade() {
        // Restyling every frame to the same value, as the example's hover does, must not keep resetting it.
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        for t in [0.0, 0.25, 0.5, 0.75] {
            canvas.set_time(t);
            crate::dirty::set(&mut canvas.root.children[0].style.background, BLUE);
            canvas.draw();
        }
        let near_end = box_background(&canvas);
        assert_eq!((near_end.r, near_end.b), (64, 191), "three quarters of the way, not starting over");
    }

    #[test]
    fn changing_direction_mid_fade_does_not_jump() {
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        crate::dirty::set(&mut canvas.root.children[0].style.background, BLUE);
        canvas.draw();
        canvas.set_time(0.5);
        canvas.draw();
        let showing = box_background(&canvas);

        crate::dirty::set(&mut canvas.root.children[0].style.background, Color { r: 255, g: 0, b: 0, a: 1.0 });
        canvas.draw(); // Same instant, new direction.
        assert_eq!(box_background(&canvas), showing);
        canvas.set_time(1.0);
        canvas.draw();
        let back = box_background(&canvas);
        assert!(back.r > showing.r && back.r < 255, "on its way back to red");
    }

    #[test]
    fn without_a_transition_a_change_is_immediate() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.transition = crate::anim::Transition::default();
        canvas.draw();
        crate::dirty::set(&mut canvas.root.children[0].style.background, BLUE);
        canvas.draw();
        assert_eq!(box_background(&canvas), BLUE);
        assert!(!canvas.is_animating());
    }

    #[test]
    fn inherited_text_color_fades_with_the_element_that_sets_it() {
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        crate::dirty::set(&mut canvas.root.children[0].style.foreground, Some(BLUE));
        canvas.draw();
        canvas.set_time(0.5);
        canvas.draw();
        let color = text_color(&canvas);
        assert_eq!((color.r, color.b), (128, 128), "the text child, which sets no color, follows its parent's fade");
    }

    #[test]
    fn a_hidden_element_takes_no_room_draws_nothing_and_gets_no_input() {
        let mut canvas = canvas(200); // Three 40px boxes.
        canvas.draw();
        assert_eq!((canvas.content_height, canvas.cmds.len()), (120, 3));

        crate::dirty::set(&mut canvas.root.children[1].style.visible, false);
        mouse(&mut canvas, 5.0, 45.0, 0, 0.0); // Where the second box was.
        canvas.draw();
        assert_eq!((canvas.content_height, canvas.cmds.len()), (80, 2), "two boxes left");
        assert_eq!(box_y(&canvas, 2), 40, "the third moved up into its place");
        assert!(!canvas.root.children[1].interaction.hovered);
        assert!(canvas.root.children[2].interaction.hovered, "and it is what is under the cursor now");

        crate::dirty::set(&mut canvas.root.children[1].style.visible, true);
        canvas.draw();
        assert_eq!(canvas.content_height, 120, "showing it again restores it");
    }

    #[test]
    fn removing_or_hiding_the_focused_input_drops_the_focus() {
        let mut canvas = canvas_with_input();
        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.wants_keyboard());
        crate::dirty::set(&mut canvas.root.children[0].style.visible, false);
        canvas.draw();
        assert!(!canvas.wants_keyboard(), "hidden");

        crate::dirty::set(&mut canvas.root.children[0].style.visible, true);
        click(&mut canvas, 10.0, 10.0);
        assert!(canvas.wants_keyboard());
        let removed = canvas.root.remove_child(0);
        assert!(removed.is_some());
        canvas.draw();
        assert!(!canvas.wants_keyboard(), "removed");
    }

    #[test]
    fn asking_for_focus_ignores_the_keypress_that_asked() {
        let mut canvas = canvas_with_input();
        canvas.draw();
        canvas.root.children[0].request_focus();
        // The same frame still has the "t" that made the host open the input, as typed text.
        type_text(&mut canvas, "t");
        assert!(canvas.wants_keyboard());
        assert_eq!(input_state(&canvas).value, "", "it didn't land in the input");
        type_text(&mut canvas, "x");
        assert_eq!(input_state(&canvas).value, "x", "but the next frame's typing does");

        canvas.root.children[0].request_blur();
        canvas.draw();
        assert!(!canvas.wants_keyboard());
    }

    #[test]
    fn the_caret_is_drawn_only_while_focused() {
        let caret_boxes = |canvas: &Canvas| canvas.cmds.iter().filter(|c| matches!(c, DrawCmd::Box { rect, .. } if rect.w == 2 && rect.h > 2)).count();
        let mut canvas = canvas_with_input();
        canvas.draw();
        assert_eq!(caret_boxes(&canvas), 0);
        click(&mut canvas, 10.0, 10.0);
        assert_eq!(caret_boxes(&canvas), 1);
        click(&mut canvas, 150.0, 80.0);
        assert_eq!(caret_boxes(&canvas), 0);
    }

    #[test]
    fn a_long_value_scrolls_to_keep_the_caret_in_view() {
        let mut canvas = canvas_with_input();
        click(&mut canvas, 10.0, 10.0);
        type_text(&mut canvas, &"w".repeat(60)); // Far wider than 120px.
        let state = input_state(&canvas);
        assert!(state.scroll_x > 0, "scrolled right to follow the caret");
        // Everything the input draws is clipped to its box.
        assert!(canvas.cmds.iter().all(|c| match c { DrawCmd::Text { clip, .. } => clip.is_some(), _ => true }));

        press_key(&mut canvas, Key::Home);
        assert_eq!(input_state(&canvas).scroll_x, 0, "and back when the caret goes home");
    }

    #[test]
    fn a_placeholder_shows_while_empty_and_goes_when_typed_over() {
        let texts = |canvas: &Canvas| canvas.cmds.iter().filter(|c| matches!(c, DrawCmd::Text { .. })).count();
        let mut canvas = canvas_with_input();
        if let ElementKind::Input(state) = &mut canvas.root.children[0].kind {
            state.placeholder = "Type here".into();
        }
        canvas.draw();
        assert_eq!(texts(&canvas), 1, "the placeholder");
        click(&mut canvas, 10.0, 10.0);
        type_text(&mut canvas, "a");
        assert_eq!(texts(&canvas), 1, "the value now");
        assert!(matches!(canvas.cmds.iter().find(|c| matches!(c, DrawCmd::Text { .. })), Some(DrawCmd::Text { text, .. }) if text == "a"));
    }

    #[test]
    fn set_text_changes_an_inputs_value_and_set_image_changes_an_image() {
        let mut canvas = canvas_with_input();
        canvas.draw();
        assert!(canvas.root.children[0].set_text("preset"));
        canvas.draw();
        assert_eq!((input_state(&canvas).value.as_str(), input_state(&canvas).caret), ("preset", 6));
        assert_eq!(canvas.root.children[0].text_value().as_deref(), Some("preset"));

        let pixel = |rgb: [u8; 3]| crate::element::Image::from_rgba(1, 1, vec![rgb[0], rgb[1], rgb[2], 255]).unwrap();
        canvas.root.add_child(Element::image(pixel([9, 9, 9])));
        canvas.draw();
        let before = canvas.layouts;
        assert!(canvas.root.children[1].set_image(pixel([9, 9, 9])), "the same pixels");
        canvas.draw();
        assert_eq!(canvas.layouts, before, "nothing changed, so nothing to redo");
        assert!(canvas.root.children[1].set_image(pixel([1, 2, 3])));
        canvas.draw();
        assert_eq!(canvas.layouts, before + 1);
        assert!(!canvas.root.children[0].set_image(pixel([0, 0, 0])), "an input isn't an image");
    }

    /// A canvas 100x60 with 120px of content, plus a fixed sidebar 20 wide down the right edge.
    fn canvas_with_sidebar() -> Canvas {
        let mut canvas = canvas(60);
        let bar = canvas.root.add_child(Element::stack(Orientation::Vertical));
        bar.style.position = Position::Fixed;
        bar.style.size.x = Some(20);
        bar.style.inset.right = Some(0);
        bar.style.inset.top = Some(0);
        bar.style.inset.bottom = Some(0);
        bar.style.background = Color { r: 200, g: 0, b: 0, a: 1.0 };
        canvas
    }

    fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * canvas.texture.width + x) * 4) as usize;
        canvas.texture.data[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn a_fixed_element_stays_put_while_the_content_scrolls() {
        let mut canvas = canvas_with_sidebar();
        canvas.scroll_step = 10.0;
        canvas.draw();
        let bar_rect = canvas.root.children[3].rect;
        assert_eq!(bar_rect, Rect { x: 80, y: 0, w: 20, h: 60 }, "against the canvas, not the 120px of content");
        assert_eq!(canvas.content_height, 120, "and it adds nothing to the content");
        assert_eq!(pixel(&canvas, 90, 30), [200, 0, 0, 255]);

        mouse(&mut canvas, 5.0, 5.0, 0, -3.0);
        canvas.draw();
        assert_eq!(canvas.scroll_y, 30.0);
        assert_eq!(canvas.root.children[3].rect, bar_rect, "it didn't scroll");
        assert_eq!(box_y(&canvas, 0), -30, "while the rest did");
        assert_eq!(pixel(&canvas, 90, 30), [200, 0, 0, 255], "and it is still drawn there");
    }

    #[test]
    fn a_fixed_element_is_drawn_over_the_content() {
        let mut canvas = canvas_with_sidebar(); // The three black boxes are 100 wide, so they run under the bar.
        canvas.draw();
        assert_eq!(pixel(&canvas, 50, 30), [0, 0, 0, 255], "content");
        assert_eq!(pixel(&canvas, 90, 30), [200, 0, 0, 255], "the bar, over the content, though it is last in the tree");
    }

    #[test]
    fn only_a_layout_with_a_fixed_element_depends_on_the_height() {
        let mut plain = canvas(60);
        plain.draw();
        plain.height = 80;
        plain.draw();
        assert_eq!(plain.layouts, 1, "nothing is placed against the canvas, so a new height needs no new layout");

        let mut with_bar = canvas_with_sidebar();
        with_bar.draw();
        with_bar.height = 80;
        with_bar.draw();
        assert_eq!(with_bar.layouts, 2);
        assert_eq!(with_bar.root.children[3].rect.h, 80, "the bar follows the canvas");
    }

    #[test]
    fn a_placed_element_can_be_clicked_even_outside_its_parents_box() {
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 200;
        let parent = canvas.root.add_child(Element::stack(Orientation::Vertical));
        parent.style.size.x = Some(50);
        parent.style.size.y = Some(50);
        let child = parent.add_child(Element::stack(Orientation::Vertical));
        child.style.position = Position::Absolute;
        child.style.size.x = Some(40);
        child.style.size.y = Some(40);
        child.style.inset.left = Some(100); // Well to the right of the 50px parent.
        child.style.inset.top = Some(0);

        mouse(&mut canvas, 120.0, 20.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        mouse(&mut canvas, 120.0, 20.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children[0].children[0].interaction.clicked);
        assert!(canvas.root.children[0].interaction.clicked, "and it bubbles to the parent, which is what holds it");
    }

    #[test]
    fn a_scrolled_cache_draws_exactly_what_a_fresh_layout_would() {
        let build = || {
            let mut canvas = Canvas::new();
            canvas.width = 120;
            canvas.height = 70;
            canvas.background = Color::WHITE;
            for i in 0..8 {
                let row = canvas.root.add_child(Element::stack(Orientation::Vertical));
                row.style.padding.base = 4;
                row.style.margin.base = 2;
                row.style.background = Color { r: 40, g: 90, b: 200, a: 0.8 };
                row.style.corner_radius = 6;
                row.add_child(Element::text(format!("Row number {i}")));
            }
            canvas.scroll_step = 17.0;
            canvas
        };

        let mut scrolled = build();
        scrolled.draw();
        for _ in 0..3 {
            mouse(&mut scrolled, 5.0, 5.0, 0, -1.0);
            scrolled.draw();
        }

        let mut fresh = build();
        fresh.scroll_y = scrolled.scroll_y;
        fresh.draw();

        assert_eq!(scrolled.scroll_y, 51.0);
        assert!(scrolled.texture.data == fresh.texture.data, "pixels differ between cached scrolling and a fresh layout");
        assert_eq!(scrolled.layouts, 1, "the scrolled one never laid out again");
    }

    #[test]
    fn keyboard_events_and_text_last_one_frame() {
        let mut canvas = canvas(200);
        canvas.input.set_keyboard(vec![KeyEvent { key: Key::Enter, action: KeyAction::Press }], "x".into(), 0);
        assert!(canvas.input.keyboard.pressed(Key::Enter));
        canvas.draw();
        assert!(canvas.input.keyboard.events.is_empty() && canvas.input.keyboard.text.is_empty());
    }

    #[test]
    fn text_can_be_replaced_and_other_kinds_refuse() {
        let mut canvas = canvas(200);
        let text = canvas.root.add_child(Element::text("before"));
        assert!(text.set_text("after"));
        assert!(!canvas.root.children[0].set_text("nope"), "a stack has no text");
    }

    #[test]
    fn the_canvas_foreground_is_what_text_inherits() {
        let mut canvas = canvas(200);
        canvas.text.foreground = Color { r: 9, g: 8, b: 7, a: 1.0 };
        canvas.root.add_child(Element::text("hi"));
        canvas.draw();
        assert!(canvas.cmds.iter().any(|c| matches!(c, DrawCmd::Text { color, .. } if color.r == 9)));
    }

    #[test]
    fn a_button_changes_under_the_cursor_and_while_pressed_and_can_be_clicked() {
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 100;
        canvas.set_time(0.0);
        let button = canvas.root.add_child(Element::button(Orientation::Horizontal));
        button.style.transition = crate::anim::Transition::default(); // No fade, so the color is the target at once.
        button.style.size.x = Some(100);
        button.style.size.y = Some(40);
        button.add_child(Element::text("OK"));
        let normal = canvas.root.children[0].style.background;
        let hover = canvas.root.children[0].style.hover_background.expect("a button has a hover color");
        let pressed = canvas.root.children[0].style.pressed_background.expect("and a pressed one");
        assert!(normal != hover && hover != pressed);
        let shown = |canvas: &Canvas| canvas.root.children[0].background();

        canvas.draw();
        assert_eq!(shown(&canvas), normal);

        // The draw that sees the mouse shows its color, with no draw in between.
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert_eq!(shown(&canvas), hover);

        mouse(&mut canvas, 5.0, 5.0, BUTTON_LEFT, 0.0);
        canvas.draw();
        assert_eq!(shown(&canvas), pressed);

        mouse(&mut canvas, 5.0, 5.0, 0, 0.0); // Released over it.
        canvas.draw();
        assert!(canvas.root.children[0].interaction.clicked, "pressed and released on the button is a click");

        mouse(&mut canvas, f32::NAN, f32::NAN, 0, 0.0); // The cursor left.
        canvas.draw();
        assert_eq!(shown(&canvas), normal);
    }

    #[test]
    fn a_hover_color_can_be_given_to_any_element_and_taken_away() {
        let mut canvas = Canvas::new();
        canvas.width = 100;
        canvas.height = 100;
        canvas.set_time(0.0);
        let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
        el.style.size.x = Some(50);
        el.style.size.y = Some(50);
        el.style.hover_background = Some(BLUE);
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert_eq!(canvas.root.children[0].background(), BLUE);

        canvas.root.children[0].style.hover_background = None;
        canvas.draw();
        assert_eq!(canvas.root.children[0].background(), Color::TRANSPARENT);
    }

    // ---- Opacity, movement and keyframe animations.

    fn box_alpha(canvas: &Canvas) -> f32 {
        box_background(canvas).a
    }

    #[test]
    fn opacity_fades_with_the_transition_and_everything_inside_follows() {
        let mut canvas = canvas_with_fading_box();
        canvas.draw();
        crate::dirty::set(&mut canvas.root.children[0].style.opacity, 0.0);
        canvas.draw();
        assert_eq!(box_alpha(&canvas), 1.0);
        canvas.set_time(0.5);
        canvas.draw();
        assert!((box_alpha(&canvas) - 0.5).abs() < 1e-3);
        assert!((text_color(&canvas).a - 0.5).abs() < 1e-3, "the text in the box fades with it");
        assert!(canvas.is_animating());
        canvas.set_time(1.0);
        canvas.draw();
        assert!(!canvas.is_animating());
        assert_eq!(canvas.root.children[0].opacity(), 0.0);
    }

    #[test]
    fn a_transparent_element_is_still_there_for_the_mouse() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.opacity = 0.0;
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children[0].interaction.hovered);
    }

    #[test]
    fn a_moved_element_is_hit_where_it_is_drawn() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.translate_x = 50.0;
        mouse(&mut canvas, 5.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(!canvas.root.children[0].interaction.hovered, "nothing is where it was");
        mouse(&mut canvas, 55.0, 5.0, 0, 0.0);
        canvas.draw();
        assert!(canvas.root.children[0].interaction.hovered);
    }

    fn fade_up() -> crate::anim::Animation {
        use crate::anim::{AnimProps, Animation, Keyframe, Keyframes, Timing};
        use crate::style::Easing;
        let frames = vec![
            Keyframe { at: 0.0, props: AnimProps { opacity: Some(0.0), translate_y: Some(20.0), ..AnimProps::default() } },
            Keyframe { at: 1.0, props: AnimProps { opacity: Some(1.0), translate_y: Some(0.0), ..AnimProps::default() } },
        ];
        Animation::new(std::sync::Arc::new(Keyframes::new("fade-up", frames, Timing { duration: 2.0, easing: Easing::Linear, ..Timing::default() })))
    }

    fn box_top(canvas: &Canvas) -> i32 {
        canvas.cmds.iter().find_map(|c| match c { DrawCmd::Box { rect, .. } => Some(rect.y), _ => None }).unwrap()
    }

    #[test]
    fn an_animation_plays_when_the_element_first_appears_and_then_lets_go() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.transition = crate::anim::Transition::default();
        canvas.root.children[0].animation = Some(fade_up());
        canvas.draw(); // Shown for the first time at t = 0.
        assert_eq!(box_alpha(&canvas), 0.0);
        assert_eq!(box_top(&canvas), 20);
        assert!(canvas.is_animating());

        canvas.set_time(1.0);
        canvas.draw();
        assert!((box_alpha(&canvas) - 0.5).abs() < 1e-3);
        assert_eq!(box_top(&canvas), 10);

        canvas.set_time(2.5);
        canvas.draw();
        assert_eq!((box_alpha(&canvas), box_top(&canvas)), (1.0, 0), "it ended, so the element is as styled again");
        assert!(!canvas.is_animating());
    }

    #[test]
    fn an_animation_starts_over_each_time_the_element_is_shown_again() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.transition = crate::anim::Transition::default();
        canvas.root.children[0].animation = Some(fade_up());
        canvas.draw();
        canvas.set_time(3.0);
        canvas.draw();
        assert!(!canvas.is_animating());

        crate::dirty::set(&mut canvas.root.children[0].style.visible, false);
        canvas.set_time(4.0);
        canvas.draw();
        assert!(!canvas.is_animating(), "nothing plays while it is hidden");

        crate::dirty::set(&mut canvas.root.children[0].style.visible, true);
        canvas.draw();
        assert_eq!(box_alpha(&canvas), 0.0, "back from the start");
        canvas.set_time(5.0);
        canvas.draw();
        assert!((box_alpha(&canvas) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn an_animation_in_a_hidden_parent_waits_for_the_parent() {
        let mut canvas = canvas_with_fading_box();
        let parent = &mut canvas.root.children[0];
        parent.style.visible = false;
        parent.children[0].animation = Some(fade_up());
        canvas.draw();
        assert!(!canvas.is_animating());
        crate::dirty::set(&mut canvas.root.children[0].style.visible, true);
        canvas.set_time(1.0);
        canvas.draw();
        assert!(canvas.is_animating(), "it begins when the parent is shown");
    }

    #[test]
    fn restarting_an_animation_plays_it_again() {
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].animation = Some(fade_up());
        canvas.draw();
        canvas.set_time(5.0);
        canvas.draw();
        assert!(!canvas.is_animating());
        canvas.root.children[0].restart_animation();
        canvas.draw();
        assert!(canvas.is_animating());
    }

    #[test]
    fn an_animation_that_runs_for_ever_keeps_the_canvas_animating() {
        let mut canvas = canvas_with_fading_box();
        let mut forever = fade_up();
        forever.timing.iterations = f32::INFINITY;
        canvas.root.children[0].animation = Some(forever);
        for t in [0.0, 10.0, 1000.0] {
            canvas.set_time(t);
            canvas.draw();
            assert!(canvas.is_animating());
        }
    }

    #[test]
    fn an_animation_can_change_a_color_and_the_text_color_it_passes_down() {
        use crate::anim::{AnimProps, Animation, FillMode, Keyframe, Keyframes, Timing};
        let frames = vec![Keyframe { at: 1.0, props: AnimProps { background: Some(BLUE), foreground: Some(BLUE), ..AnimProps::default() } }];
        let timing = Timing { duration: 1.0, easing: crate::style::Easing::Linear, fill: FillMode::Forwards, ..Timing::default() };
        let mut canvas = canvas_with_fading_box();
        canvas.root.children[0].style.transition = crate::anim::Transition::default();
        canvas.root.children[0].animation = Some(Animation::new(std::sync::Arc::new(Keyframes::new("blue", frames, timing))));
        canvas.draw();
        canvas.set_time(2.0);
        canvas.draw();
        assert_eq!(box_background(&canvas), BLUE);
        assert_eq!(text_color(&canvas), BLUE);
    }

    #[test]
    fn anchored_elements_are_placed_in_the_whole_pipeline() {
        use crate::anchor::{Anchor, Side, Target};
        let mut canvas = Canvas::new();
        canvas.width = 200;
        canvas.height = 100;
        let panel = canvas.root.add_child(Element::stack(Orientation::Vertical));
        panel.style.position = Position::Fixed;
        panel.style.size.x = Some(50);
        panel.style.size.y = Some(40);
        panel.style.background = Color::WHITE;
        panel.anchors.x.end = Some(Anchor { target: Target::Screen, side: Side::End });
        panel.anchors.y.end = Some(Anchor { target: Target::Screen, side: Side::End });
        canvas.draw();
        assert_eq!(canvas.root.children[0].rect, Rect { x: 150, y: 60, w: 50, h: 40 });

        canvas.height = 300;
        canvas.draw();
        assert_eq!(canvas.root.children[0].rect, Rect { x: 150, y: 260, w: 50, h: 40 }, "it follows the screen's edge when the canvas grows");
    }

    #[test]
    fn the_measurement_cache_changes_speed_and_nothing_else() {
        // The showcase page uses wrapping text, percentages, weights, anchors, fixed elements, shadows and animation.
        let xml = include_str!("../examples/layouts/showcase.xml");
        for (width, height) in [(320, 240), (640, 480), (1000, 700), (97, 50)] {
            let mut canvas = Canvas::new();
            canvas.width = width;
            canvas.height = height;
            canvas.load_xml(xml, Path::new(".")).unwrap();
            canvas.set_time(0.2);
            canvas.draw();
            let (cached, cached_fixed) = (canvas.cmds.clone(), canvas.fixed_cmds.clone());
            let cached_rects = rects_of(&canvas.root);

            canvas.fonts.set_measure_cache(false);
            crate::dirty::invalidate();
            canvas.set_time(0.2);
            canvas.draw();
            assert!(canvas.cmds == cached && canvas.fixed_cmds == cached_fixed, "{width}x{height}: the commands differ");
            assert_eq!(rects_of(&canvas.root), cached_rects, "{width}x{height}: the element boxes differ");
        }
    }

    fn rects_of(el: &Element) -> Vec<Rect> {
        let mut out = vec![el.rect];
        for child in &el.children {
            out.extend(rects_of(child));
        }
        out
    }

    /// Whether two command lists are the same, with each alpha within rounding of the other's.
    fn same_up_to_alpha(a: &[DrawCmd], b: &[DrawCmd]) -> bool {
        fn close(x: f32, y: f32) -> bool {
            (x - y).abs() < 1e-5
        }
        fn close_color(x: Color, y: Color) -> bool {
            close(x.a, y.a) && Color { a: 0.0, ..x } == Color { a: 0.0, ..y }
        }
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                let mut t = x.clone();
                // Each alpha is checked against the reference's, then copied over, so the rest is compared exactly.
                let alphas_ok = match (&mut t, y) {
                    (DrawCmd::Box { background, border_color, gradient, .. }, DrawCmd::Box { background: bb, border_color: bc, gradient: bg, .. }) => {
                        let mut ok = close_color(*background, *bb) && close_color(*border_color, *bc);
                        *background = *bb;
                        *border_color = *bc;
                        match (gradient, bg) {
                            (Some(g), Some(h)) => {
                                ok &= close_color(g.from, h.from) && close_color(g.to, h.to);
                                g.from = h.from;
                                g.to = h.to;
                            }
                            (None, None) => {}
                            _ => ok = false,
                        }
                        ok
                    }
                    (DrawCmd::Text { color, .. }, DrawCmd::Text { color: bc, .. }) => {
                        let ok = close_color(*color, *bc);
                        *color = *bc;
                        ok
                    }
                    (DrawCmd::Image { opacity, .. }, DrawCmd::Image { opacity: bo, .. }) => {
                        let ok = close(*opacity, *bo);
                        *opacity = *bo;
                        ok
                    }
                    _ => true,
                };
                alphas_ok && t == *y
            })
    }

    #[test]
    fn an_opacity_change_is_patched_into_the_commands_without_a_new_layout() {
        // At scale 1 and at the phone's 2.625, where the canvas draws from the scaled copies of the commands.
        for scale in [1.0, 2.625] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml");
            let fresh = |o: f32| {
                let mut c = Canvas::new();
                c.width = 411;
                c.height = 914;
                c.scale = scale;
                c.load_xml_file(&path).unwrap();
                c.root.children[0].style.opacity = o;
                c.set_time(0.0);
                c.draw();
                c
            };
            // The references are laid out first: a layout moves a revision every canvas shares, so one made in the loop
            // would make the patched canvas look out of date.
            let steps = [0.25, 0.75, 0.4];
            let references: Vec<Canvas> = steps.iter().map(|&o| fresh(o)).collect();
            let mut c = fresh(0.5);
            let mut now = 0.0;
            for (&o, reference) in steps.iter().zip(&references) {
                let layouts = c.layouts;
                c.root.children[0].style.opacity = o;
                // The transition starts on the first frame after the change and has run by the next one.
                c.set_time(now);
                c.draw();
                now += 1.0;
                c.set_time(now);
                c.draw();
                assert_eq!(c.layouts, layouts, "scale {scale}: an opacity change is patched, not laid out again (to {o})");
                // Chained ratios round differently from one layout, so alphas are compared to a tolerance; everything else
                // has to be exact.
                assert!(same_up_to_alpha(&c.cmds, &reference.cmds), "scale {scale}: patched commands match a fresh layout (to {o})");
                assert!(same_up_to_alpha(&c.fixed_cmds, &reference.fixed_cmds), "scale {scale}: and so do the fixed ones (to {o})");
                let (patched, want) = if c.uses_scaled { (&c.scaled_cmds, &reference.scaled_cmds) } else { (&c.cmds, &reference.cmds) };
                assert!(same_up_to_alpha(patched, want), "scale {scale}: the drawn copies match too (to {o})");
            }
            // Anything the patch doesn't cover still lays out: a change to the tree itself.
            let layouts = c.layouts;
            crate::dirty::invalidate();
            for _ in 0..2 {
                now += 1.0;
                c.set_time(now);
                c.draw();
            }
            assert!(c.layouts > layouts, "scale {scale}: a change to the tree takes a new layout");
        }
    }

    #[test]
    fn a_pressed_button_patched_draws_the_same_pixels_as_a_layout() {
        let mut canvas = Canvas::new();
        canvas.width = 400;
        canvas.height = 300;
        canvas.scale = 2.0;
        canvas.set_time(0.0);
        canvas.root.style.padding.base = 12;
        canvas.root.style.gap = 8;
        for label in ["Normal", "Hovered", "Pressed"] {
            let button = canvas.root.add_child(Element::button(Orientation::Vertical));
            button.style.transition.duration = 0.0;
            button.style.padding.base = 10;
            button.style.background = Color { r: 0, g: 0x60, b: 0xcb, a: 1.0 };
            button.style.border_size.base = 1;
            button.style.border_color = Color { r: 0x9a, g: 0xc8, b: 0xff, a: 1.0 };
            button.style.corner_radius = 8;
            button.style.hover_background = None;
            button.style.pressed_background = None;
            for (key, value) in [("hover:border_width", "3"), ("hover:background", "#2282ed"), ("active:background", "#00498f"), ("hover:corner_radius", "14")] {
                button.set_style(key, value).unwrap();
            }
            button.add_child(Element::text(label));
        }
        canvas.draw();
        let target = canvas.root.children[2].rect;
        canvas.input.mouse.x = (target.x + 10) as f32 * 2.0;
        canvas.input.mouse.y = (target.y + 10) as f32 * 2.0;
        canvas.draw();
        canvas.input.mouse.buttons |= crate::input::BUTTON_LEFT;
        canvas.input.mouse.pressed |= crate::input::BUTTON_LEFT;
        canvas.draw();
        // The press changes the button's colour, which is patched in; a full layout of the same state must draw the same.
        let patched_pixels = canvas.draw().data.clone();
        let layouts = canvas.layouts;
        crate::dirty::invalidate();
        let fresh_pixels = canvas.draw().data.clone();
        assert!(canvas.layouts > layouts, "the reference is a full layout");
        assert!(patched_pixels == fresh_pixels, "the patched pixels match a full layout");
    }

    #[test]
    fn a_scale_change_is_applied_from_the_unscaled_commands_without_a_new_layout() {
        let xml = r##"<Canvas><Stack id="body" background="#202020" width="300" height="200"><Stack id="card" background="#3366ff" width="80" height="40"><Stack id="kid" background="#ff0000" width="10" height="10"/></Stack></Stack><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff"><Stack id="inner" background="#00ff00" width="20" height="10"/></Stack></Canvas>"##;
        for scale in [1.0, 2.625] {
            for id in ["card", "pin"] {
                // (scale, opacity) steps for `id`, from a layout where it is already scaled (so there is something to patch).
                let steps = [(1.0, 0.9), (0.92, 0.9), (0.85, 0.5), (1.0, 1.0), (0.9, 0.8)];
                let start = (0.85, 0.9);
                let fresh = |k: f32, o: f32| {
                    let mut c = Canvas::new();
                    c.width = 411;
                    c.height = 914;
                    c.scale = scale;
                    c.load_xml(xml, Path::new(".")).unwrap();
                    let el = c.root.find_mut(id).unwrap();
                    el.style.scale = k;
                    el.style.opacity = o;
                    c.set_time(0.0);
                    c.draw();
                    c
                };
                // Every reference is laid out first, since a layout moves a revision every canvas shares.
                let references: Vec<Canvas> = steps.iter().map(|&(k, o)| fresh(k, o)).collect();
                let mut c = fresh(start.0, start.1);
                let mut now = 0.0;
                for (k, (&(scale_to, opacity_to), reference)) in steps.iter().zip(&references).enumerate() {
                    let layouts = c.layouts;
                    let el = c.root.find_mut(id).unwrap();
                    el.style.scale = scale_to;
                    el.style.opacity = opacity_to;
                    for _ in 0..3 {
                        now += 0.2;
                        c.set_time(now);
                        c.draw();
                    }
                    assert_eq!(c.layouts, layouts, "scale {scale}: step {k} (#{id}) patches its scale without a layout");
                    assert!(same_up_to_alpha(&c.cmds, &reference.cmds), "scale {scale}: step {k} (#{id}): scrolling commands match");
                    assert!(same_up_to_alpha(&c.fixed_cmds, &reference.fixed_cmds), "scale {scale}: step {k} (#{id}): fixed commands match");
                    assert_eq!(rects_of(&c.root), rects_of(&reference.root), "scale {scale}: step {k} (#{id}): hit boxes match");
                    c.draw();
                    let differing = c.texture.data.iter().zip(&reference.texture.data).filter(|(a, b)| a != b).count();
                    assert!(differing == 0, "scale {scale}: step {k} (#{id}): the picture matches ({differing} bytes differ)");
                }
            }
        }
    }

    fn text_of(el: &Element) -> String {
        let mut out = match &el.kind {
            ElementKind::Text(t) => t.clone(),
            _ => String::new(),
        };
        for ch in &el.children {
            out.push_str(&text_of(ch));
        }
        out
    }

    fn find_button<'a>(el: &'a Element, text: &str) -> Option<&'a Element> {
        if matches!(el.kind, ElementKind::Button(_)) && text_of(el).contains(text) {
            return Some(el);
        }
        el.children.iter().find_map(|ch| find_button(ch, text))
    }

    #[test]
    fn a_hidden_section_keeps_its_rects_when_the_page_scrolls() {
        let mut c = Canvas::new();
        c.width = 390;
        c.height = 844;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        c.root.find_mut("g-overlays").unwrap().style.visible = true;
        dirty::invalidate();
        c.draw();
        // Scroll the Buttons section into view, then hide it, as a tap on another section in the drawer does.
        c.scroll_y = 100.0;
        c.scroll_target = 100.0;
        dirty::invalidate();
        c.draw();
        c.root.find_mut("g-buttons").unwrap().style.visible = false;
        dirty::invalidate();
        c.draw();
        let filled = |c: &Canvas| find_button(&c.root, "Filled").map(|b| b.rect.y);
        let before = filled(&c);
        for scroll in [8.0f32, 60.0, 120.0] {
            for _ in 0..3 {
                c.scroll_y = scroll;
                c.scroll_target = scroll;
                dirty::invalidate();
                c.draw();
            }
        }
        assert_eq!(filled(&c), before, "a hidden button moved while the page scrolled");
        // Shown again, it is laid out where a fresh layout at the same scroll puts it.
        c.root.find_mut("g-buttons").unwrap().style.visible = true;
        c.scroll_y = 120.0;
        c.scroll_target = 120.0;
        dirty::invalidate();
        c.draw();
        let mut fresh = Canvas::new();
        fresh.width = 390;
        fresh.height = 844;
        fresh.set_time(0.0);
        fresh.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        fresh.root.find_mut("g-overlays").unwrap().style.visible = true;
        fresh.scroll_y = 120.0;
        fresh.scroll_target = 120.0;
        dirty::invalidate();
        fresh.draw();
        assert_eq!(filled(&c), filled(&fresh), "a section shown again is not where a fresh layout puts it");
    }

    #[test]
    fn the_open_dialog_button_opens_the_dialog_at_each_scroll_and_again() {
        let mut c = Canvas::new();
        c.width = 390;
        c.height = 844;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        c.root.find_mut("g-overlays").unwrap().style.visible = true;
        dirty::invalidate();
        c.draw();
        // The button is far down the page: scroll it to several places on the screen, and tap it there.
        let content_y = {
            c.scroll_y = 0.0;
            c.scroll_target = 0.0;
            c.draw();
            find_button(&c.root, "Open dialog").expect("the button").rect.y as f32
        };
        for target in [700.0f32, 500.0, 300.0, 120.0] {
            let scroll = (content_y - target).max(0.0);
            c.scroll_y = scroll;
            c.scroll_target = scroll;
            c.draw();
            let (rect, text) = {
                let b = find_button(&c.root, "Open dialog").expect("the button");
                (b.rect, text_of(b))
            };
            let (x, y) = (rect.x as f32 + rect.w as f32 / 2.0, rect.y as f32 + rect.h as f32 / 2.0);
            assert!(y >= 0.0 && y < 844.0, "{text:?} is on screen at scroll {scroll}");
            click(&mut c, x, y);
            c.draw();
            assert!(c.root.find("dlg").unwrap().style.visible, "the dialog opens at scroll {scroll}");
            // Tapping the same button again, with nothing else tapped in between: it should open again, as before.
            c.root.find_mut("dlg").unwrap().style.visible = false;
            dirty::invalidate();
            c.draw();
            click(&mut c, x, y);
            c.draw();
            assert!(c.root.find("dlg").unwrap().style.visible, "a second tap opens it again at scroll {scroll}");
            c.root.find_mut("dlg").unwrap().style.visible = false;
            dirty::invalidate();
            c.draw();
        }
    }

    /// Patched colours and moves, inside a faded parent, must match a full layout at every moment.
    #[test]
    fn patched_colours_match_a_full_layout_inside_a_fade() {
        let xml = r##"<Canvas>
<Animation name="pulse" duration="1s" iterations="infinite"><Keyframe at="from" foreground="#ff0000"/><Keyframe at="to" foreground="#0000ff"/></Animation>
<Animation name="glide" duration="1.4s" easing="ease-in-out" iterations="infinite"><Keyframe at="from" translateX="0"/><Keyframe at="to" translateX="120"/></Animation>
<Stack width="300" height="200" gap="8">
<Stack opacity="0.5" gap="4"><Text animation="pulse">pulsing</Text><Stack width="40" height="10" background="#222" transition="0.3s ease-out" id="bar"/></Stack>
<Stack width="160" height="10" background="#eee"><Stack width="30" height="10" background="#c00" animation="glide"/></Stack>
</Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let mut t = 0.0;
        for step in 0..150 {
            t += 1.0 / 60.0;
            if step == 40 {
                c.root.find_mut("bar").unwrap().style.background = Color { r: 0, g: 200, b: 0, a: 1.0 };
            }
            c.set_time(t);
            c.draw();
            let patched = c.commands().to_vec();
            dirty::invalidate();
            c.draw();
            assert_eq!(c.commands(), patched.as_slice(), "at {t:.3}s the patched commands differ from a full layout");
        }
    }

    /// A hidden element and everything in it draws nothing.
    #[test]
    fn a_hidden_subtree_draws_nothing() {
        let kids: String = (0..200).map(|i| format!("<Text>row {i}</Text>")).collect();
        let shown = format!(r##"<Canvas><Stack width="300" height="400">{kids}</Stack></Canvas>"##);
        let hidden = format!(r##"<Canvas><Stack width="300" height="400"><Stack visible="false" width="300" height="400">{kids}</Stack></Stack></Canvas>"##);
        let count = |xml: &str| {
            let mut c = Canvas::new();
            c.width = 300;
            c.height = 400;
            c.load_xml(xml, Path::new(".")).unwrap();
            c.set_time(0.0);
            c.draw();
            c.commands().len()
        };
        assert!(count(&shown) > 0);
        assert_eq!(count(&hidden), 0);
    }

    /// Probe: opening a Modal with a popping dialog inside, frame by frame.
    #[test]
    fn probe_modal_open_layouts() {
        let xml = r##"<Canvas>
<Animation name="pop" duration="0.28s" easing="ease-out" fill="both"><Keyframe at="from" opacity="0" scale="0.85"/><Keyframe at="to" opacity="1" scale="1"/></Animation>
<Stack width="300" height="200"><Modal id="dlg" background="#00000066"><Stack id="card" width="200" height="100" background="#fff" animation="pop"><Text>Discard?</Text></Stack></Modal></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        c.root.find_mut("dlg").unwrap().style.visible = true;
        let mut t = 0.0;
        for frame in 0..40 {
            t += 1.0 / 60.0;
            c.set_time(t);
            let before = c.layouts;
            let causes_before = c.layout_causes;
            c.draw();
            if c.layouts != before {
                let delta: Vec<u64> = c.layout_causes.iter().zip(causes_before.iter()).map(|(a, b)| a - b).collect();
                eprintln!("PROBE modal frame {frame}: causes {:?}", delta);
            }
        }
        eprintln!("PROBE modal total layouts={} causes={:?}", c.layouts, c.layout_causes);
    }

    /// Probe: a dialog pop-in (opacity and scale from zero) and the layouts it costs.
    #[test]
    fn probe_pop_in_layouts() {
        let xml = r##"<Canvas>
<Animation name="pop" duration="0.3s" easing="ease-out"><Keyframe at="from" opacity="0" scale="0.9"/><Keyframe at="to" opacity="1" scale="1"/></Animation>
<Stack width="300" height="200"><Stack id="dlg" width="200" height="100" background="#fff" animation="pop"><Text>Discard?</Text></Stack></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let first = c.layouts;
        let mut t = 0.0;
        for _ in 0..30 {
            t += 1.0 / 60.0;
            c.set_time(t);
            c.draw();
        }
        eprintln!("PROBE pop-in: layouts={} causes={:?}", c.layouts - first, c.layout_causes);
    }

    /// Colour changes to boxes and to plain text are patched, not laid out again.
    #[test]
    fn colour_changes_need_no_layout() {
        let cases = [
            ("box background keyframe", r##"<Canvas><Animation name="c" duration="1s" iterations="infinite"><Keyframe at="from" background="#ff0000"/><Keyframe at="to" background="#0000ff"/></Animation><Stack width="100" height="40" background="#222" animation="c"/></Canvas>"##),
            ("text colour keyframe", r##"<Canvas><Animation name="c" duration="1s" iterations="infinite"><Keyframe at="from" foreground="#ff0000"/><Keyframe at="to" foreground="#0000ff"/></Animation><Text animation="c">hello</Text></Canvas>"##),
            ("box background transition", r##"<Canvas><Stack id="b" width="100" height="40" background="#222" transition="0.5s ease-out"/></Canvas>"##),
            ("text colour transition", r##"<Canvas><Text id="t" transition="0.5s ease-out" foreground="#222">hello</Text></Canvas>"##),
        ];
        for (name, xml) in cases {
            let mut c = Canvas::new();
            c.width = 300;
            c.height = 200;
            c.load_xml(xml, Path::new(".")).unwrap();
            c.set_time(0.0);
            c.draw();
            if name.contains("transition") {
                let (id, value) = if name.starts_with("box") { ("b", "#ff0000") } else { ("t", "#ff0000") };
                let _ = value;
                c.root.find_mut(id).unwrap().style.background = Color { r: 255, g: 0, b: 0, a: 1.0 };
                c.root.find_mut(id).unwrap().style.foreground = Some(Color { r: 255, g: 0, b: 0, a: 1.0 });
            }
            let first = c.layouts;
            let mut t = 0.0;
            for _ in 0..60 {
                t += 1.0 / 60.0;
                c.set_time(t);
                c.draw();
            }
            // A transition starts with one layout; a keyframe loop needs none.
            let allowed = if name.contains("transition") { 1 } else { 0 };
            assert!(c.layouts - first <= allowed, "{name}: {} layouts", c.layouts - first);
        }
    }

    /// A move patched into the commands must match what a full layout draws at the same moment.
    #[test]
    fn a_patched_move_matches_a_full_layout() {
        let xml = r##"<Canvas>
<Animation name="slide" duration="1.4s" easing="ease-in-out" iterations="infinite">
<Keyframe at="from" translateX="-60"/><Keyframe at="to" translateX="260"/></Animation>
<Stack width="300" height="200" gap="8">
<Stack height="4" width="260" background="#222" overflow="hidden"><Stack height="4" width="60" background="#4488ff" animation="slide"/></Stack>
<Text>hello</Text><Stack width="40" height="10" background="#ff0000" transition="0.2s ease-out" translateX="0"/></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let mut t = 0.0;
        let mut checked = 0;
        for _ in 0..120 {
            t += 1.0 / 60.0;
            c.set_time(t);
            c.draw();
            let patched = c.commands().to_vec();
            dirty::invalidate();
            c.draw();
            assert_eq!(c.commands(), patched.as_slice(), "at {t:.3}s the patched commands differ from a full layout");
            checked += 1;
        }
        assert!(checked > 100);
    }

    /// An indeterminate progress bar (a translateX keyframe loop) needs no layout of the page. (a translateX keyframe loop) causes over
    /// simulated seconds. Expected: zero after the first layout, since translate is paint-only.
    #[test]
    fn an_indeterminate_bar_needs_no_layout() {
        let xml = r##"<Canvas>
<Animation name="luna-indeterminate" duration="1.4s" easing="ease-in-out" iterations="infinite">
<Keyframe at="from" translateX="-60"/><Keyframe at="to" translateX="260"/></Animation>
<Stack width="300" height="200" gap="8">
<Stack height="4" width="260" background="#222" overflow="hidden"><Stack height="4" width="60" background="#4488ff" animation="luna-indeterminate"/></Stack>
<Text>hello</Text></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let first = c.layouts;
        let mut t = 0.0;
        for _ in 0..180 {
            t += 1.0 / 60.0;
            c.set_time(t);
            
            c.draw();
        }
        assert_eq!(c.layouts, first, "an indeterminate bar moves by its offset alone, so it needs no layout");
        assert!(c.is_animating());
    }

    #[test]
    fn each_full_layout_is_counted_under_its_cause() {
        let xml = r##"<Canvas><Stack id="body" background="#202020" width="300" height="200"><Stack id="card" background="#3366ff" width="80" height="40"/></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let cause = |c: &Canvas, name: &str| c.layout_causes[LAYOUT_CAUSES.iter().position(|&n| n == name).unwrap()];
        assert_eq!(cause(&c, "first"), 1, "the first layout");
        // A colour change is patched, so it adds no layout at all.
        c.root.find_mut("card").unwrap().style.background = Color { r: 255, g: 0, b: 0, a: 1.0 };
        c.set_time(0.5);
        c.draw();
        let total = c.layouts;
        // An edit to the tree is a tree layout.
        dirty::invalidate();
        c.set_time(1.0);
        c.draw();
        assert_eq!(cause(&c, "tree"), 1);
        // A new width is a size layout.
        c.width = 320;
        c.draw();
        assert_eq!(cause(&c, "size"), 1);
        assert_eq!(c.layout_causes.iter().sum::<u64>(), c.layouts, "every layout has a cause");
        assert!(c.layouts > total);
    }

    #[test]
    fn a_box_colour_change_is_patched_into_the_commands_without_a_new_layout() {
        let xml = r##"<Canvas><Stack id="body" background="#202020" width="300" height="200"><Stack id="card" background="#3366ff" width="80" height="40"/></Stack><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff"/></Canvas>"##;
        let red = Color { r: 255, g: 0, b: 0, a: 1.0 };
        let green = Color { r: 0, g: 200, b: 60, a: 0.8 };
        let blue = Color { r: 20, g: 40, b: 255, a: 1.0 };
        for scale in [1.0, 2.625] {
            // (element, colour to set, opacity to set) for each step, starting from a layout with each element faded.
            let steps: [(&str, Color, f32); 4] = [("card", red, 0.9), ("pin", green, 0.9), ("card", green, 0.5), ("pin", blue, 0.6)];
            // The references are the same state laid out from scratch, built first (a layout moves a shared revision).
            let fresh = |state: &[(&str, Color, f32)]| {
                let mut c = Canvas::new();
                c.width = 411;
                c.height = 914;
                c.scale = scale;
                c.load_xml(xml, Path::new(".")).unwrap();
                for &(id, colour, o) in state {
                    let el = c.root.find_mut(id).unwrap();
                    el.style.background = colour;
                    el.style.opacity = o;
                }
                c.set_time(0.0);
                c.draw();
                c
            };
            let start: Vec<(&str, Color, f32)> = vec![("card", blue, 0.9), ("pin", Color::WHITE, 0.9)];
            // Every reference is laid out first, from each state the steps reach.
            let mut state = start.clone();
            let mut references = Vec::new();
            for &(id, colour, o) in &steps {
                for entry in state.iter_mut().filter(|e| e.0 == id) {
                    entry.1 = colour;
                    entry.2 = o;
                }
                references.push(fresh(&state));
            }
            let mut state = start.clone();
            let mut c = fresh(&state);
            let mut now = 0.0;
            for (k, (&(id, colour, o), reference)) in steps.iter().zip(&references).enumerate() {
                let layouts = c.layouts;
                let el = c.root.find_mut(id).unwrap();
                el.style.background = colour;
                el.style.opacity = o;
                for entry in state.iter_mut().filter(|e| e.0 == id) {
                    entry.1 = colour;
                    entry.2 = o;
                }
                for _ in 0..3 {
                    now += 0.2;
                    c.set_time(now);
                    c.draw();
                }
                assert_eq!(c.layouts, layouts, "scale {scale}: step {k} (#{id}) patches its colour without a layout");
                assert!(same_up_to_alpha(&c.cmds, &reference.cmds), "scale {scale}: step {k}: scrolling commands match");
                assert!(same_up_to_alpha(&c.fixed_cmds, &reference.fixed_cmds), "scale {scale}: step {k}: fixed commands match");
            }
            // A box that would stop being drawn is a layout, not a patch.
            let layouts = c.layouts;
            c.root.find_mut("card").unwrap().style.background = Color { a: 0.0, ..blue };
            for _ in 0..3 {
                now += 0.2;
                c.set_time(now);
                c.draw();
            }
            assert!(c.layouts > layouts, "scale {scale}: a box that goes transparent takes a layout");
        }
    }

    #[test]
    fn a_pinned_shadow_moves_to_the_shadow_pass_and_leaves_the_pinned_picture() {
        // A pinned panel with a shadow: with the shadow pass on, the host gets the shadow in its list and the pinned
        // picture has none of it, so the two draw it once between them.
        let xml = r##"<Canvas><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff" boxShadow="0 4 12 0 #000000"/></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        assert!(c.shadow_pass_list().is_empty(), "off by default");
        let with_shadow = c.fixed_layer().expect("the panel has a layer").data.clone();

        c.set_shadow_pass(true);
        let list = c.shadow_pass_list().to_vec();
        assert_eq!(list.len(), 24, "one shadow, 24 floats");
        assert!(list[3] > 0.0 && list[7] > 0.0, "the area is a real rect: {list:?}");
        let without = c.fixed_layer().expect("the panel still has a layer").data.clone();
        assert_ne!(with_shadow, without, "the pinned picture no longer has the shadow");
    }

    #[test]
    fn shadow_record_layout_is_pinned() {
        // The record layout the C++ header documents (src/pincel/cpp/include/Pincel/shadow_pass.h): 24 floats, with the
        // blur at 12, the colour at 16..20 (0 to 1) and the clip at 20..24. A parked change here is a breaking one.
        let xml = r##"<Canvas><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff" boxShadow="0 4 12 0 #000000"/></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        c.set_shadow_pass(true);
        let r = c.shadow_pass_list().to_vec();
        assert_eq!(r.len(), 24);
        let (area, shape, clip) = (&r[0..4], &r[4..8], &r[20..24]);
        assert_eq!(&shape[2..4], &[120.0, 60.0], "the shape is the box");
        assert_eq!(area, &[shape[0] - 12.0, shape[1] - 12.0, 144.0, 84.0], "the area is the shape grown by the blur");
        assert_eq!(clip, area, "no clip: the area is the clip");
        assert_eq!(&r[8..12], &[0.0, 0.0, 0.0, 0.0], "square corners");
        assert_eq!(r[12], 12.0, "blur at 12");
        assert_eq!(&r[13..16], &[0.0, 0.0, 0.0], "unused floats are zero");
        assert_eq!(&r[16..20], &[0.0, 0.0, 0.0, 1.0], "colour in 0 to 1, alpha included");
    }

    #[test]
    fn a_fixed_button_stays_tappable_when_a_clipping_parent_has_scrolled_away() {
        // The page scrolls 50 px and the clipping box that holds the fixed panel moves up with it. The panel is pinned,
        // so its point is still on it: the tap has to reach the panel, not the filler under the box.
        let xml = r##"<Canvas><Stack id="content" overflow="hidden" width="300" height="100"><Stack id="pin" position="fixed" dock="top left" width="300" height="100" background="#ffffff"/></Stack><Stack width="300" height="800"/></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 300;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        let pin = c.root.children[0].children[0].uid;
        assert_eq!(hit_test(&c.root, 10.0, 80.0), Some(pin), "at the top");
        c.scroll_y = 50.0;
        c.draw();
        assert_eq!(c.root.children[0].rect.y, -50, "the clipping box moved up");
        assert_eq!(hit_test(&c.root, 10.0, 80.0), Some(pin), "still tappable after the scroll");
        assert_eq!(hit_focusable(&c.root, 10.0, 80.0), None, "a panel with no field isn't focusable");
    }

    #[test]
    fn a_plain_child_of_a_scrolled_clipping_box_is_not_reached_through_it() {
        // The clip still hides what isn't fixed: a plain child of the scrolled box is not tapped at the filler's point.
        let xml = r##"<Canvas><Stack id="content" overflow="hidden" width="300" height="100"><Stack id="plain" width="300" height="100" background="#ffffff"/></Stack><Stack width="300" height="800"/></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 300;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        c.scroll_y = 50.0;
        c.draw();
        let filler = c.root.children[1].uid;
        assert_eq!(hit_test(&c.root, 10.0, 80.0), Some(filler), "the clipped child is not reached");
    }

    #[test]
    fn a_pinned_element_fades_by_patching_too() {
        // A pinned element with a pinned child, inside a normal one: the fades of pinned commands have to land in the
        // right list. No animation runs here, so only the fades change.
        let xml = r##"<Canvas><Stack id="body" background="#202020" width="300" height="200"><Stack id="card" background="#3366ff" width="80" height="40"/></Stack><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff"><Stack id="inner" background="#ff0000" width="20" height="10"/></Stack></Canvas>"##;
        for scale in [1.0, 2.625] {
            let fresh = |id: &str, o: f32| {
                let mut c = Canvas::new();
                c.width = 411;
                c.height = 914;
                c.scale = scale;
                c.load_xml(xml, Path::new(".")).unwrap();
                c.root.find_mut(id).expect("the element").style.opacity = o;
                c.set_time(0.0);
                c.draw();
                c
            };
            for id in ["pin", "inner", "body", "card"] {
                let steps = [0.5, 0.2];
                let references: Vec<Canvas> = steps.iter().map(|&o| fresh(id, o)).collect();
                // Starts faded, since an element that wasn't faded at the last layout has nothing to patch (and lays out).
                let mut c = fresh(id, 0.9);
                let mut now = 0.0;
                for (&o, reference) in steps.iter().zip(&references) {
                    let layouts = c.layouts;
                    c.root.find_mut(id).unwrap().style.opacity = o;
                    for _ in 0..3 {
                        now += 0.2;
                        c.set_time(now);
                        c.draw();
                    }
                    assert_eq!(c.layouts, layouts, "scale {scale}: #{id} fades by patching (to {o})");
                    assert!(same_up_to_alpha(&c.fixed_cmds, &reference.fixed_cmds), "scale {scale}: #{id} fixed commands match (to {o})");
                    assert!(same_up_to_alpha(&c.cmds, &reference.cmds), "scale {scale}: #{id} scrolling commands match (to {o})");
                }
            }
        }
    }

    #[test]
    fn a_colour_change_redraws_only_the_tiles_it_reaches_and_each_tile_stays_exact() {
        let mut c = Canvas::new();
        c.width = 995;
        c.height = 1625;
        c.scale = 2.625;
        c.tiled = true;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        c.draw();
        let visible = c.visible_tiles();
        assert!(visible.len() >= 4, "the phone shows several tiles");
        let before: Vec<u64> = visible.clone().map(|i| c.tile_generation(i)).collect();
        // Recolour one box that sits in the second visible tile, and nothing else.
        let tile_h = i64::from(TILE_HEIGHT);
        let target = visible.start + 1;
        let (lo, hi) = (i64::from(target) * tile_h, (i64::from(target) + 1) * tile_h);
        // At this scale the canvas draws from the physical list, so that is the one to change.
        let drawn = if c.uses_scaled { &mut c.scaled_cmds } else { &mut c.cmds };
        let idx = drawn.iter().position(|cmd| matches!(cmd, DrawCmd::Box { rect, background, .. }
            if background.a > 0.0 && i64::from(rect.y) >= lo && i64::from(rect.y + rect.h) <= hi && rect.h < TILE_HEIGHT as i32))
            .expect("a box inside that tile");
        if let DrawCmd::Box { background, .. } = &mut drawn[idx] {
            *background = Color { r: 9, g: 200, b: 40, a: 1.0 };
        }
        c.draw();
        c.visible_tiles();
        for (k, i) in visible.clone().enumerate() {
            let changed = c.tile_generation(i) != before[k];
            let (tlo, thi) = (i64::from(i) * tile_h, (i64::from(i) + 1) * tile_h);
            let reached = matches!(&c.scaled_cmds[idx], DrawCmd::Box { rect, .. } if i64::from(rect.y) < thi && i64::from(rect.y + rect.h) > tlo);
            assert_eq!(changed, reached, "tile {i}: redrawn only when the recoloured box reaches it");
            // Whatever was kept or drawn again is the same as a fresh render of that tile.
            let fresh = c.render_content_tile(i, TILE_HEIGHT);
            assert!(c.tile(i).unwrap().data == fresh.data, "tile {i} matches a fresh render");
        }
        assert!(visible.clone().any(|i| c.tile_generation(i) != 0), "something was drawn");
    }

    #[test]
    fn a_tiled_page_keeps_only_the_tiles_near_the_viewport_and_no_whole_page_picture() {
        let mut c = Canvas::new();
        c.width = 995;
        c.height = 1625;
        c.scale = 2.625;
        c.tiled = true;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        let mut most = 0;
        for i in 0..60 {
            c.input.mouse.x = 200.0;
            c.input.mouse.y = 500.0;
            c.input.mouse.scroll_y = -1.0;
            c.set_time(0.1 * f64::from(i + 1));
            c.draw();
            let (texture, tiles, count) = c.picture_bytes();
            assert_eq!(texture, 0, "a tiled page doesn't keep the whole-page picture");
            assert_eq!(tiles, count * 995 * 256 * 4);
            most = most.max(count);
        }
        assert!(c.painted_scroll > 0, "the page scrolled");
        // The viewport is 1625 rows: 7 tiles of 256, one more when it straddles, plus one on each side.
        assert!(most <= 10, "at most ten tiles at a time, saw {most}");
    }

    #[test]
    fn scrolling_reuses_tiles_and_each_cached_tile_is_a_fresh_render() {
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        c.draw();
        let first = c.visible_tiles();
        assert!(!first.is_empty());
        let renders = c.tile_renders;
        assert_eq!(renders, u64::from(first.end - first.start), "every visible tile is rendered once");
        // Scroll a little: the tiles that were already there are reused, and only the newly revealed ones are rendered.
        for i in 0..6 {
            c.input.mouse.x = 200.0;
            c.input.mouse.y = 500.0;
            c.input.mouse.scroll_y = -1.0;
            c.set_time(0.1 * f64::from(i + 1));
            c.draw();
            c.visible_tiles();
        }
        let scrolled = c.painted_scroll;
        assert!(scrolled > 0, "the page scrolled");
        let range = c.visible_tiles();
        let fresh = c.tile_renders - renders;
        assert!(fresh < u64::from(range.end - range.start) + 10, "scrolling rendered {fresh} tiles");
        // Every tile in the cache is what a fresh render of that tile gives.
        for index in range.clone() {
            let cached = c.tile(index).expect("in range").data.clone();
            let fresh_tile = c.render_content_tile(index, TILE_HEIGHT).data;
            assert!(cached == fresh_tile, "tile {index} differs from a fresh render");
        }
        // A new size drops them all.
        c.width = 300;
        c.draw();
        c.visible_tiles();
        assert!(c.tile(first.start).map_or(true, |t| t.width == 300));
    }

    /// A page taller than its viewport, with a pinned panel over its bottom right, scrolled part way.
    fn scrolling_page_with_pinned_panel(tiled: bool) -> Canvas {
        let xml = r##"<Canvas><Stack id="body" background="#202020" width="300" height="900"><Stack id="a" background="#3366ff" width="80" height="40"/><Stack id="b" background="#ff0000" width="300" height="300" margin="0 0 0 0"/></Stack><Stack id="pin" position="fixed" dock="bottom right" width="120" height="60" margin="0 10 10 0" background="#ffffff80"><Stack id="inner" background="#00ff00" width="20" height="10"/></Stack></Canvas>"##;
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.tiled = tiled;
        c.set_time(0.0);
        c.load_xml(xml, std::path::Path::new(".")).unwrap();
        c.draw();
        for i in 0..4 {
            c.input.mouse.x = 150.0;
            c.input.mouse.y = 100.0;
            c.input.mouse.scroll_y = -1.0;
            c.set_time(0.1 * f64::from(i + 1));
            c.draw();
        }
        c
    }

    #[test]
    fn the_pinned_layer_over_the_tiles_is_the_whole_page_picture() {
        // The reference is built first: building a canvas bumps the shared revision, which would redraw the other one.
        let mut reference = scrolling_page_with_pinned_panel(false);
        let reference_picture = reference.draw().data.clone();
        let mut c = scrolling_page_with_pinned_panel(true);
        c.draw();
        let scroll = c.tile_scroll();
        assert!(scroll > 0, "the page scrolled");
        assert!(!c.visible().is_empty(), "the page is tiled, with pinned parts");
        let fixed = c.fixed_layer().expect("the pinned panel has a layer").data.clone();
        let (w, h) = (300usize, 200usize);
        for y in 0..h {
            let row = y + scroll as usize;
            let tile = c.tile((row / TILE_HEIGHT as usize) as u32).expect("the row's tile is rendered");
            for x in 0..w {
                let t = &tile.data[((row % TILE_HEIGHT as usize) * w + x) * 4..][..4];
                let f = &fixed[(y * w + x) * 4..][..4];
                let a = 255 - f[3] as i32;
                for ch in 0..4 {
                    let got = f[ch] as i32 + t[ch] as i32 * a / 255;
                    let want = reference_picture[(y * w + x) * 4 + ch] as i32;
                    assert!((got - want).abs() <= 2, "pixel ({x},{y}) channel {ch}: {got} vs {want}");
                }
            }
        }
    }

    #[test]
    fn the_pinned_layer_is_not_drawn_again_by_a_scroll_and_goes_when_the_pinned_parts_do() {
        let mut c = scrolling_page_with_pinned_panel(true);
        c.draw();
        let generation = c.fixed_generation();
        c.input.mouse.x = 150.0;
        c.input.mouse.y = 100.0;
        c.input.mouse.scroll_y = -1.0;
        c.set_time(1.0);
        c.draw();
        assert_eq!(c.fixed_generation(), generation, "a scroll leaves the pinned picture alone");
        c.load_xml(r##"<Canvas><Stack id="body" background="#202020" width="300" height="900"/></Canvas>"##, std::path::Path::new(".")).unwrap();
        c.draw();
        assert!(c.fixed_layer().is_none(), "no pinned parts, no pinned picture");
    }

    #[test]
    fn a_tiled_draw_renders_only_the_viewport_and_turning_it_off_gives_the_whole_page_back() {
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        c.draw();
        let whole = c.draw().data.clone();
        c.tiled = true;
        c.draw();
        let visible = c.visible();
        assert!(!visible.is_empty());
        assert!(u64::from(visible.end - visible.start) < u64::from(c.content_height as u32 / TILE_HEIGHT) + 1);
        c.tiled = false;
        assert!(c.draw().data == whole, "the whole page is the same as before tiling");
    }

    #[test]
    fn tiles_at_the_phone_scale_match_the_full_render() {
        let mut c = Canvas::new();
        c.width = 995;
        c.height = 1625;
        c.scale = 2.625;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        // Scroll a little so the tiles are not all at the top.
        for i in 0..8 {
            c.input.mouse.x = 500.0;
            c.input.mouse.y = 300.0;
            c.input.mouse.scroll_y = -1.0;
            c.set_time(0.05 * f64::from(i + 1));
            c.draw();
        }
        c.tiled = true;
        c.draw();
        let range = c.visible();
        assert!(!range.is_empty(), "tiles apply at the phone's scale");
        let scroll = i64::from(c.tile_scroll());
        // The full picture at the same scroll, with tiling off.
        c.tiled = false;
        c.paints = 0;
        let (h, w, full) = {
            let t = c.draw();
            (t.height as i64, t.width as usize, t.data.clone())
        };
        let row = 4 * w;
        for index in range.clone() {
            let tile = c.render_content_tile(index, TILE_HEIGHT);
            // Tile row j is content row index*T + j, which is on screen at row index*T + j - scroll.
            for j in 0..TILE_HEIGHT as i64 {
                let screen = i64::from(index) * i64::from(TILE_HEIGHT) + j - scroll;
                if screen < 0 || screen >= h {
                    continue;
                }
                let a = &tile.data[j as usize * row..(j as usize + 1) * row];
                let b = &full[screen as usize * row..(screen as usize + 1) * row];
                assert!(a == b, "tile {index} row {j} differs from the full picture at screen row {screen}");
            }
        }
    }

    #[test]
    fn a_content_tile_is_the_same_rows_as_the_full_render() {
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 2052;
        c.set_time(0.0);
        c.load_xml_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/showcase.xml")).unwrap();
        let (w, h, full) = {
            let t = c.draw();
            (t.width as usize, t.height as usize, t.data.clone())
        };
        let tile_h = 256u32;
        for index in 0..(h as u32).div_ceil(tile_h) {
            let tile = c.render_content_tile(index, tile_h);
            let first = index as usize * tile_h as usize;
            let rows = (h - first).min(tile_h as usize);
            let (a, b) = (first * w * 4, (first + rows) * w * 4);
            assert!(tile.data[..rows * w * 4] == full[a..b], "tile {index} differs from the full render");
        }
    }

}


/// Packs one shadow for the host's shadow pass (see [`Canvas::shadow_pass_list`]). Its geometry is what
/// `raster::Texture::draw_shadow` computes, so the two draw the same shadow.
/// Which pinned commands the image pass draws itself: the images that no other pinned part overlaps. A pinned shadow
/// painted before an image is fine, because the shadow pass is drawn before the images; any other overlap keeps the
/// image in the pinned picture, which is drawn after them.
/// Which commands the tiles leave out, because the host draws them over the tiles: an in-flow image, when no command after
/// it in paint order overlaps it, so drawing it over the tiles keeps the paint order. All false when the image pass is off.
fn content_skip(cmds: &[DrawCmd], on: bool, fonts: &mut Fonts) -> Vec<bool> {
    let mut skip = vec![false; cmds.len()];
    if !on {
        return skip;
    }
    let bounds: Vec<Rect> = cmds.iter().map(|c| cmd_bounds(c, 0, fonts)).collect();
    for (i, cmd) in cmds.iter().enumerate() {
        if !matches!(cmd, DrawCmd::Image { .. }) {
            continue;
        }
        skip[i] = bounds[i + 1..].iter().all(|later| {
            let r = bounds[i].intersect(*later);
            r.w <= 0 || r.h <= 0
        });
    }
    skip
}

fn movable_images(fixed: &[DrawCmd], fonts: &mut Fonts) -> Vec<bool> {
    let bounds: Vec<Rect> = fixed.iter().map(|c| cmd_bounds(c, 0, fonts)).collect();
    let overlaps = |a: Rect, b: Rect| {
        let r = a.intersect(b);
        r.w > 0 && r.h > 0
    };
    fixed
        .iter()
        .enumerate()
        .map(|(i, cmd)| {
            matches!(cmd, DrawCmd::Image { .. })
                && (0..fixed.len()).all(|j| j == i || !overlaps(bounds[i], bounds[j]) || (j < i && matches!(fixed[j], DrawCmd::Shadow { .. })))
        })
        .collect()
}

fn push_shadow_floats(out: &mut Vec<f32>, rect: Rect, shadow: BoxShadow, radii: [i32; 4], clip: Option<Rect>) {
    let spread = i32::from(shadow.spread);
    let blur = i32::from(shadow.blur);
    let shape = Rect {
        x: rect.x + shadow.offset_x - spread,
        y: rect.y + shadow.offset_y - spread,
        w: rect.w + 2 * spread,
        h: rect.h + 2 * spread,
    };
    if shape.w <= 0 || shape.h <= 0 || !shadow.is_visible() {
        return;
    }
    let area = Rect { x: shape.x - blur, y: shape.y - blur, w: shape.w + 2 * blur, h: shape.h + 2 * blur };
    let limit = shape.w.min(shape.h) as f32 / 2.0;
    let r = radii.map(|r| ((r + spread).max(0) as f32).min(limit));
    let clip = clip.unwrap_or(area);
    let c = shadow.color;
    let rect_floats = |r: Rect| [r.x as f32, r.y as f32, r.w as f32, r.h as f32];
    out.extend(rect_floats(area));
    out.extend(rect_floats(shape));
    out.extend(r);
    out.extend([blur as f32, 0.0, 0.0, 0.0]);
    out.extend([c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a]);
    out.extend(rect_floats(clip));
}

#[cfg(test)]
mod image_pass_tests {
    use super::*;
    use crate::element::{clear_registered_images, register_image, Image};

    fn logo() -> Image {
        // 4×4 straight-alpha pixels, id 77 (so the id split into lo and hi words is checked too).
        Image { width: 4, height: 4, data: vec![255; 4 * 4 * 4], id: (3u64 << 32) | 77 }
    }

    fn canvas(xml: &str) -> Canvas {
        clear_registered_images();
        register_image("logo", logo());
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        c
    }

    const LOGO_ALONE: &str = r##"<Canvas><Stack id="pin" position="fixed" dock="bottom right" width="64" height="64" margin="0 10 10 0"><Image id="logo" src="logo" width="64" height="64"/></Stack></Canvas>"##;

    #[test]
    fn a_pinned_image_nothing_overlaps_moves_to_the_image_pass() {
        let mut c = canvas(LOGO_ALONE);
        let with_image = c.fixed_layer().expect("the picture").data.clone();
        assert_eq!(c.image_pass_list(), 0, "off by default");
        c.set_image_pass(true);
        assert_eq!(c.image_pass_list(), 1, "one image moves");
        let without = c.fixed_layer().expect("the picture is still there").data.clone();
        assert_ne!(with_image, without, "the pinned picture lost the image");
        assert_eq!(c.image_pass_pixels(0).expect("its pixels").len(), 4 * 4 * 4);
    }

    #[test]
    fn the_image_pass_record_is_16_floats_and_the_info_is_the_id_and_size() {
        // rect, radii, opacity, filter, has-clip, unused, clip; info is id lo, id hi, width, height.
        let mut c = canvas(LOGO_ALONE);
        c.set_image_pass(true);
        assert_eq!(c.image_pass_list(), 1);
        let f = c.image_pass_floats().to_vec();
        assert_eq!(f.len(), 16);
        assert_eq!(&f[2..4], &[64.0, 64.0], "the rect is the image's size");
        assert_eq!(f[4..8], [0.0; 4], "square corners");
        assert_eq!(f[8], 1.0, "opacity is 1");
        assert_eq!(f[9], 0.0, "smooth is filter 0");
        assert_eq!(f[10], 0.0, "no clip");
        assert_eq!(f[12..16], f[0..4], "the clip is the rect when there is none");
        assert_eq!(c.image_pass_info(), &[77, 3, 4, 4]);
    }

    #[test]
    fn a_pinned_image_under_another_pinned_part_stays_in_the_pinned_picture() {
        // A pinned box painted after the image covers part of it: the image has to stay in the pinned picture, or the box
        // would be drawn under it.
        let xml = r##"<Canvas><Stack id="pin" position="fixed" dock="bottom right" width="64" height="64" margin="0 10 10 0"><Image id="logo" src="logo" width="64" height="64"/><Stack id="cover" position="fixed" dock="bottom right" width="32" height="32" margin="0 10 10 0" background="#ffffff"/></Stack></Canvas>"##;
        let mut c = canvas(xml);
        c.set_image_pass(true);
        assert_eq!(c.image_pass_list(), 0, "overlapped, so not moved");
    }
}

#[cfg(test)]
mod scrolled_tap_tests {
    use super::*;
    use crate::input::BUTTON_LEFT;
    use crate::testing::{move_mouse, press, release};

    // A page that scrolls: a 300 px spacer, then a 100 px button, then filler to make the page taller than the canvas.
    const PAGE: &str = r##"<Canvas><Stack width="300" height="300"/><Stack id="btn" width="300" height="100" background="#ff0000"/><Stack width="300" height="800"/></Canvas>"##;

    fn canvas_at(scroll: f32) -> Canvas {
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 300;
        c.load_xml(PAGE, Path::new(".")).unwrap();
        c.set_time(0.0);
        c.draw();
        c.scroll_y = scroll;
        c.draw();
        c
    }

    #[test]
    fn a_tap_on_a_scrolled_button_clicks_it() {
        let mut c = canvas_at(100.0);
        let btn = c.root.find("btn").unwrap().uid;
        let btn_y = c.root.find("btn").unwrap().rect.y as f32;
        move_mouse(&mut c, 150.0, btn_y + 50.0);
        press(&mut c, BUTTON_LEFT);
        release(&mut c, BUTTON_LEFT);
        let clicked = c.root.find("btn").unwrap().interaction.clicked;
        assert!(clicked, "tap at scroll 100 did not click button uid {btn}");
    }

    #[test]
    fn a_drag_that_starts_on_a_button_does_not_click_it() {
        // The finger lands on the button, then moves up 20 px. The web layer cancels the press when the drag begins and
        // scrolls the content with the finger, so the button stays under it. The release must not click it.
        let mut c = canvas_at(100.0);
        let btn_y = c.root.find("btn").unwrap().rect.y as f32;
        move_mouse(&mut c, 150.0, btn_y + 50.0);
        press(&mut c, BUTTON_LEFT);
        // The drag's first move: the press is cancelled, the content follows the finger, and the button is released.
        c.cancel_press();
        c.input.set_mouse(150.0, btn_y + 30.0, 0, 0.0, -20.0 / 48.0);
        c.draw();
        let clicked = c.root.find("btn").unwrap().interaction.clicked;
        assert!(!clicked, "a drag that started on the button clicked it");
    }
}

#[cfg(test)]
mod in_flow_image_tests {
    use super::*;
    use crate::element::{clear_registered_images, register_image, Image};

    fn red() -> Image {
        Image { width: 4, height: 4, data: [255u8, 0, 0, 255].repeat(16), id: 91 }
    }

    fn tiled(xml: &str, scroll: f32) -> Canvas {
        clear_registered_images();
        register_image("red", red());
        let mut c = Canvas::new();
        c.width = 411;
        c.height = 914;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.tiled = true;
        c.set_image_pass(true);
        c.set_time(0.0);
        c.draw();
        c.scroll_y = scroll;
        c.draw();
        c
    }

    // A spacer, then the image at y 300, then filler so the page scrolls.
    const IMAGE_IN_FLOW: &str = r##"<Canvas><Stack width="300" height="300"/><Image id="pic" src="red" width="64" height="64"/><Stack width="300" height="800"/></Canvas>"##;

    fn red_at(c: &Canvas, index: u32, x: usize, y: usize) -> bool {
        let t = c.tile(index).expect("the tile is rendered");
        let o = (y * t.width as usize + x) * 4;
        t.data[o] > 200 && t.data[o + 1] < 40 && t.data[o + 3] > 200
    }

    #[test]
    fn an_in_flow_image_nothing_overlaps_is_left_out_of_the_tile_and_listed_for_the_host() {
        let mut c = tiled(IMAGE_IN_FLOW, 0.0);
        let image_y = c.root.find("pic").expect("the image").rect.y;
        assert_eq!(c.content_image_list(), 1, "one image moves to the host");
        assert_eq!(c.content_image_floats()[1], image_y as f32, "at scroll 0 it is where it is laid out");
        let tile = (image_y / TILE_HEIGHT as i32) as u32;
        let row = (image_y % TILE_HEIGHT as i32) as usize + 32;
        assert!(!red_at(&c, tile, 32, row), "the tile does not paint the image");
    }

    #[test]
    fn the_host_list_moves_with_the_scroll_and_the_tile_stays_put() {
        let mut c = tiled(IMAGE_IN_FLOW, 40.0);
        let image_y = c.root.find("pic").expect("the image").rect.y;
        assert_eq!(c.content_image_list(), 1);
        assert_eq!(c.content_image_floats()[1], image_y as f32, "where the scrolled layout has it, 40 px higher than at 0");
        assert_eq!(c.content_image_info(), &[91, 0, 4, 4], "the id, and the size of its pixels");
        assert_eq!(c.content_image_pixels(0).expect("pixels").len(), 4 * 4 * 4);
    }

    #[test]
    fn an_image_under_a_later_box_stays_in_the_tile_so_the_paint_order_holds() {
        let xml = r##"<Canvas><Stack width="300" height="300"/><Stack width="300" height="64"><Image id="pic" src="red" width="64" height="64"/><Stack id="over" dock="top left" width="64" height="64" background="#0000ff"/></Stack><Stack width="300" height="800"/></Canvas>"##;
        let mut c = tiled(xml, 0.0);
        let image_y = c.root.find("pic").expect("the image").rect.y;
        assert_eq!(c.content_image_list(), 0, "a later box covers it, so it stays in the tile");
        let tile = (image_y / TILE_HEIGHT as i32) as u32;
        let row = (image_y % TILE_HEIGHT as i32) as usize + 32;
        assert!(!red_at(&c, tile, 32, row), "the box is drawn over it, not the image");
    }
}

#[cfg(test)]
mod glyph_replay_tests {
    use super::*;

    /// One glyph sample over a pixel, as the CPU blends it (`blend_color`): the premultiplied colour with the coverage
    /// as its alpha, over what is there.
    fn over_cpu(dst: &mut [u8], color: Color, coverage: f32) {
        let a = color.a.clamp(0.0, 1.0) * coverage.clamp(0.0, 1.0);
        if a > 0.0 {
            let src = [(f32::from(color.r) * a).round(), (f32::from(color.g) * a).round(), (f32::from(color.b) * a).round(), (a * 255.0).round()];
            let inv = 1.0 - a;
            for ch in 0..4 {
                dst[ch] = if inv == 0.0 { src[ch] as u8 } else { (src[ch] + f32::from(dst[ch]) * inv).round().min(255.0) as u8 };
            }
        }
    }

    /// One subpixel sample: per-channel coverage over an opaque pixel, averaged over a translucent one, as `blend_lcd`.
    fn over_lcd(dst: &mut [u8], color: Color, coverage: [f32; 3]) {
        if dst[3] != 255 {
            over_cpu(dst, color, coverage.iter().sum::<f32>() / 3.0);
            return;
        }
        let alpha = color.a.clamp(0.0, 1.0);
        for (ch, src) in [color.r, color.g, color.b].into_iter().enumerate() {
            let a = alpha * coverage[ch].clamp(0.0, 1.0);
            dst[ch] = (f32::from(src) * a + f32::from(dst[ch]) * (1.0 - a)).round().min(255.0) as u8;
        }
    }

    /// Draws a page of text with the canvas, then draws the same text from what the engine exports for a GPU (the glyph
    /// quads, the atlas, each command's colour and clip), with the CPU's blending rule per sample. The two must agree,
    /// which is the contract a GPU text pass relies on.
    fn replay_matches(xml: &str, subpixel: bool) {
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 120;
        c.background = Color { r: 255, g: 255, b: 255, a: 1.0 };
        c.subpixel_text = subpixel;
        c.load_xml(xml, Path::new(".")).unwrap();
        c.set_time(0.0);

        let (w, h) = (c.width as i32, c.height as i32);
        let mut expected = vec![255u8; (w * h * 4) as usize];
        let mut text_cmds = 0;
        {
            let (cmds, glyphs, atlas) = c.draw_command_frame();
            let atlas_data = unsafe { std::slice::from_raw_parts(atlas.data, (atlas.width * atlas.height) as usize) };
            for cmd in cmds.iter().filter(|cmd| cmd.kind == 1) {
                let t = unsafe { cmd.payload.text_cmd };
                text_cmds += 1;
                let area = if t.has_clip != 0 { t.clip.intersect(Rect { x: 0, y: 0, w, h }) } else { Rect { x: 0, y: 0, w, h } };
                let mut draw = |range: std::ops::Range<usize>, color: Color| {
                    for q in &glyphs[range] {
                        let lcd = q.flags & DRAW_GLYPH_SUBPIXEL != 0;
                        for row in 0..q.h {
                            for col in 0..q.w {
                                let (px, py) = (q.x + col, q.y + row);
                                if px < area.x || py < area.y || px >= area.x + area.w || py >= area.y + area.h {
                                    continue;
                                }
                                let at = |i: usize| atlas_data[i];
                                let base = (q.atlas_y as usize + row as usize) * atlas.width as usize;
                                let o = ((py * w + px) * 4) as usize;
                                let dst = &mut expected[o..o + 4];
                                if lcd {
                                    let i = base + q.atlas_x as usize + col as usize * 3;
                                    let cov = [at(i), at(i + 1), at(i + 2)].map(|v| f32::from(v) / 255.0);
                                    if cov != [0.0; 3] {
                                        over_lcd(dst, color, cov);
                                    }
                                } else {
                                    let cov = at(base + q.atlas_x as usize + col as usize);
                                    if cov != 0 {
                                        over_cpu(dst, color, f32::from(cov) / 255.0);
                                    }
                                }
                            }
                        }
                    }
                };
                if t.has_shadow != 0 {
                    let shadow = Color { a: t.shadow.color.a * t.color.a, ..t.shadow.color };
                    draw(t.shadow_glyph_start..t.shadow_glyph_start + t.shadow_glyph_count, shadow);
                }
                draw(t.glyph_start..t.glyph_start + t.glyph_count, t.color);
            }
        }
        assert!(text_cmds > 0, "the page has text");
        let got = c.draw().data.clone();
        for (i, (g, e)) in got.chunks(4).zip(expected.chunks(4)).enumerate() {
            for ch in 0..4 {
                assert!(
                    (i32::from(g[ch]) - i32::from(e[ch])).abs() <= 1,
                    "pixel ({}, {}) channel {ch}: canvas {g:?}, replay {e:?} (subpixel {subpixel})",
                    i as i32 % w,
                    i as i32 / w
                );
            }
        }
    }

    const TEXT: &str = r##"<Canvas><Text id="a">Hello, Pincel 123</Text><Text id="b" fontSize="11">small text</Text></Canvas>"##;

    #[test]
    fn grayscale_glyph_quads_reproduce_the_canvas() {
        replay_matches(TEXT, false);
    }

    #[test]
    fn subpixel_glyph_quads_reproduce_the_canvas_over_an_opaque_page() {
        replay_matches(TEXT, true);
    }

    #[test]
    fn clipped_text_is_cut_at_its_clip() {
        // The text runs past the 60 px clip, so the replay must cut it there as the canvas does.
        let xml = r##"<Canvas><Stack overflow="hidden" width="60" height="40"><Text>a long line of text that goes past the clip</Text></Stack></Canvas>"##;
        replay_matches(xml, false);
        replay_matches(xml, true);
    }
}

#[cfg(test)]
mod gpu_record_tests {
    use super::*;

    fn gpu_canvas(xml: &str) -> Canvas {
        let mut c = Canvas::new();
        c.width = 300;
        c.height = 200;
        c.background = Color { r: 255, g: 255, b: 255, a: 1.0 };
        c.load_xml(xml, Path::new(".")).unwrap();
        c.tiled = true;
        c.gpu_content = true;
        c.set_time(0.0);
        c.draw();
        c
    }

    #[test]
    fn the_gpu_path_lists_the_background_then_the_flow_in_paint_order() {
        let mut c = gpu_canvas(r##"<Canvas><Stack width="300" height="60" background="#ff0000"/><Text>hello</Text></Canvas>"##);
        assert!(c.gpu_active(), "no gradient, so the GPU path applies");
        assert!(c.visible().is_empty(), "no CPU tiles are rendered for it");
        let g = c.gpu_records();
        let kinds: Vec<u32> = g.words.chunks(GPU_RECORD).map(|r| r[0]).collect();
        assert_eq!(kinds, vec![3, 0, 1], "background, the red box, the text");
        assert_eq!(g.words.len(), g.records * GPU_RECORD);
        // The background covers the viewport, as an opaque white box.
        let bg = &g.words[..GPU_RECORD];
        assert_eq!(&bg[6..10], &[0, 0, 300, 200]);
        assert_eq!(f32::from_bits(bg[10 + 3]), 1.0);
        // The text's glyph ranges index the quads, and it has some.
        let text = &g.words[2 * GPU_RECORD..3 * GPU_RECORD];
        assert!(text[9] > 0, "the text has glyph quads");
        assert_eq!(g.quads.len() % GPU_QUAD, 0);
        assert_eq!(g.text_mode, 0, "grayscale by default");
    }

    #[test]
    fn subpixel_over_an_opaque_background_asks_for_three_channel_passes() {
        let mut c = gpu_canvas(r##"<Canvas><Text>hello</Text></Canvas>"##);
        c.subpixel_text = true;
        c.draw();
        assert_eq!(c.gpu_records().text_mode, 1);
    }

    #[test]
    fn pinned_records_come_last_and_start_at_pinned_start() {
        let mut c = gpu_canvas(r##"<Canvas><Stack id="pin" position="fixed" dock="top left" width="50" height="50" background="#0000ff"/><Text>hello</Text></Canvas>"##);
        let g = c.gpu_records();
        let kinds: Vec<u32> = g.words.chunks(GPU_RECORD).map(|r| r[0]).collect();
        assert_eq!(kinds, vec![3, 1, 0], "the canvas background and flow text, then the pinned box");
        assert_eq!(g.pinned_start, 2, "the pinned records start after the two flow ones");
    }

    #[test]
    fn a_scroll_moves_the_flow_records_and_not_the_pinned_ones() {
        let mut c = gpu_canvas(r##"<Canvas><Stack width="300" height="400" background="#ff0000"><Text>hello</Text></Stack><Stack id="pin" position="fixed" dock="top left" width="50" height="50" background="#0000ff"/></Canvas>"##);
        let before = c.gpu_records();
        let pinned_start = before.pinned_start;
        let pinned_before: Vec<u32> = before.words[pinned_start * GPU_RECORD..].to_vec();
        assert!(!pinned_before.is_empty(), "the pinned box is in the records");
        let generation = c.gpu_generation();
        c.scroll_y = 120.0;
        c.draw();
        assert_eq!(c.gpu_scroll(), 120, "the scroll took");
        let after = c.gpu_records();
        assert_eq!(after.pinned_start, pinned_start);
        assert_eq!(after.words[pinned_start * GPU_RECORD..], pinned_before[..], "a scroll leaves the pinned records alone");
        assert_eq!(c.gpu_generation(), generation, "and keeps the generation");
    }

    #[test]
    fn scrolling_changes_no_record_and_keeps_the_generation() {
        let mut c = gpu_canvas(r##"<Canvas><Stack width="300" height="400" background="#ff0000"><Text>hello</Text></Stack></Canvas>"##);
        let before = c.gpu_records().words.clone();
        let generation = c.gpu_generation();
        assert_eq!(c.gpu_scroll(), 0);
        c.scroll_y = 50.0;
        c.draw();
        assert_eq!(c.gpu_scroll(), 50, "the page is scrolled, so the target shows it from 50 down");
        let g = c.gpu_records();
        assert_eq!(g.words, before, "the records are in page coordinates, so the scroll changes none of them");
        assert_eq!(c.gpu_generation(), generation, "a scroll is not a change to the records");
    }

    #[test]
    fn a_layout_change_is_a_new_generation() {
        let mut c = gpu_canvas(r##"<Canvas><Stack width="300" height="60" background="#ff0000"/></Canvas>"##);
        c.gpu_records();
        let first = c.gpu_generation();
        c.gpu_records();
        assert_eq!(c.gpu_generation(), first, "building again with nothing changed is not a change");
        c.load_xml(r##"<Canvas><Stack width="300" height="60" background="#00ff00"/></Canvas>"##, Path::new(".")).unwrap();
        c.draw();
        c.gpu_records();
        assert_ne!(c.gpu_generation(), first, "a different page is a new generation");
    }
}
