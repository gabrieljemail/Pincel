use std::sync::Arc;

use crate::element::Image;
use crate::font::FontKey;
use crate::style::{Color, ImageFilter, TextShadow};

pub const DRAW_CMD_BOX: u32 = 0;
pub const DRAW_CMD_TEXT: u32 = 1;
pub const DRAW_CMD_IMAGE: u32 = 2;

/// A rectangle in pixels. The origin is the top-left of the texture.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// The overlap of two rectangles, which has no area (but is a valid rect) if they don't overlap.
    pub fn intersect(self, other: Rect) -> Rect {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        Rect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) }
    }

    /// Whether the point is inside, with the left and top edges included and the right and bottom excluded.
    /// NaN is never inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x as f32 && x < (self.x + self.w) as f32 && y >= self.y as f32 && y < (self.y + self.h) as f32
    }
}

/// A rasterizer drawing command. Layout produces these, and the rasterizer consumes them in order.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    /// A filled rectangle with an optional border drawn inside it.
    Box {
        rect: Rect,
        background: Color,
        /// `[top, right, bottom, left]` in pixels.
        border: [i32; 4],
        border_color: Color,
        /// Corner radius in pixels, already clamped to fit the rect.
        radius: i32,
        /// If set, nothing is drawn outside this rect, such as the box of a scrolling container the element is in.
        clip: Option<Rect>,
    },
    /// One line of text. `(x, y)` is the top-left of the line's box, whose height is the font's line height.
    Text {
        x: i32,
        y: i32,
        text: String,
        font: FontKey,
        /// The size layout measured the text at, in logical pixels.
        font_size: u16,
        /// How much to enlarge `font_size` to get the size drawn, which is the display scale for commands that have
        /// been converted to physical pixels (see [`DrawCmd::scaled`]) and 1 for ones that haven't.
        scale: f32,
        color: Color,
        /// If set, nothing is drawn outside this rect. Used by text that can overflow its box, and by anything inside a
        /// container that clips or scrolls.
        clip: Option<Rect>,
        /// `None` when there is no shadow, so there is nothing to check or draw.
        shadow: Option<TextShadow>,
    },
    /// An image stretched to fill `rect`, with its corners rounded by `radius`.
    Image {
        rect: Rect,
        image: Arc<Image>,
        radius: i32,
        filter: ImageFilter,
        clip: Option<Rect>,
    },
    // TODO: Shader.
    // Oh, and if you didn't already know, Shader just passes on an empty layout-calculated Image and relies on the application using Pincel to execute the shader.
    // When the application is done with the shader part, it just passes back the texture buffer the shader rendered into to be composited into the final texture.
    // The point of having people use Pincel to wrap this is layout calculation and integration. It would be hard to render a shader overlaying a black box texture.
}

/// C-compatible command payloads. Pointers are borrowed from the Canvas and remain valid until its next draw.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdBox {
    pub rect: Rect,
    pub background: Color,
    pub border: [i32; 4],
    pub border_color: Color,
    pub radius: i32,
    pub has_clip: u8,
    pub clip: Rect,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdFont {
    pub family: u16,
    /// 1 to 1000, on the CSS scale.
    pub weight: u16,
    pub italic: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdTextShadow {
    pub color: Color,
    pub offset_x: i32,
    pub offset_y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdText {
    pub x: i32,
    pub y: i32,
    pub text: *const u8,
    pub text_len: usize,
    pub font: DrawCmdFont,
    pub font_size: u16,
    pub color: Color,
    pub has_clip: u8,
    pub clip: Rect,
    pub has_shadow: u8,
    pub shadow: DrawCmdTextShadow,
    /// Ranges into `DrawCmdList::glyphs`: the shadow's quads first, then the text's. Empty when the line is off-screen.
    pub shadow_glyph_start: usize,
    pub shadow_glyph_count: usize,
    pub glyph_start: usize,
    pub glyph_count: usize,
}

/// One positioned glyph from the font atlas. The quad's destination rect is in canvas pixels; the atlas rect is in
/// coverage-map pixels. Color comes from the text command that owns the range, so quads stay small.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdGlyphQuad {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub atlas_width: u32,
    pub atlas_height: u32,
}

/// A view of the canvas's glyph atlas. `data` is owned by the canvas and valid until the next draw call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdFontAtlas {
    pub width: u32,
    pub height: u32,
    pub data: *const u8,
    /// Changes when glyph pixels are written or the atlas grows.
    pub version: u64,
    /// Pixels written since the previous command draw. Upload the whole atlas when `version` changes unless your
    /// host has consumed every command draw since the version you last uploaded.
    pub dirty_x: u32,
    pub dirty_y: u32,
    pub dirty_width: u32,
    pub dirty_height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdImage {
    pub rect: Rect,
    pub image_data: *const u8,
    pub image_len: usize,
    pub image_width: u32,
    pub image_height: u32,
    /// Identifies these pixels for a texture cache; see `element::Image::id`.
    pub image_id: u64,
    pub radius: i32,
    pub filter: u8,
    pub has_clip: u8,
    pub clip: Rect,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union DrawCmdPayload {
    pub box_cmd: DrawCmdBox,
    pub text_cmd: DrawCmdText,
    pub image_cmd: DrawCmdImage,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdFfi {
    /// 0 is box, 1 is text, 2 is image.
    pub kind: u32,
    pub payload: DrawCmdPayload,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmdList {
    pub width: u32,
    pub height: u32,
    pub background: Color,
    /// Flow commands first, followed by fixed commands, preserving paint order within each group.
    pub commands: *const DrawCmdFfi,
    pub count: usize,
    /// Positioned glyph quads for every text command, in command order. Borrowed like `commands`.
    pub glyphs: *const DrawCmdGlyphQuad,
    pub glyph_count: usize,
    /// The glyph atlas those quads point into.
    pub font_atlas: DrawCmdFontAtlas,
    /// The display scale the commands were made at. Every coordinate, size and clip above is already in physical
    /// pixels (`width` and `height` are too), so a renderer draws them as they are. This is for a host that wants to
    /// know, such as to scale something of its own to match.
    pub scale: f32,
}

/// The size text is drawn at, in pixels, for a `font_size` at a display `scale`.
pub fn text_px(font_size: u16, scale: f32) -> f32 {
    f32::from(font_size.max(1)) * scale
}

/// A length in logical pixels as physical ones, rounded to the nearest.
fn scale_len(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

/// A rect in logical pixels as physical ones. Each edge is rounded rather than the size, so rects that touch
/// before scaling still touch after it, with no gaps and no overlaps.
fn scale_rect(rect: Rect, scale: f32) -> Rect {
    let (x0, y0) = (scale_len(rect.x, scale), scale_len(rect.y, scale));
    let (x1, y1) = (scale_len(rect.x + rect.w, scale), scale_len(rect.y + rect.h, scale));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// A stroke or offset that has to stay visible: scaled, but never rounded down to nothing if it wasn't.
fn scale_stroke(value: i32, scale: f32) -> i32 {
    match value {
        0 => 0,
        v => v.signum() * scale_len(v.abs(), scale).max(1),
    }
}

impl DrawCmd {
    /// This command in physical pixels, for a display `scale` (physical pixels per logical pixel). Layout works in
    /// logical pixels, so scaling is the last step before drawing: nothing about a tree's layout depends on the
    /// scale except how many pixels one unit is.
    ///
    /// Positions and sizes are rounded to the pixel grid, edge by edge. Borders and shadow offsets that exist stay at
    /// least a pixel. Text keeps its logical `font_size`, with `scale` set so it is drawn at the scaled size.
    pub fn scaled(&self, scale: f32) -> DrawCmd {
        let clip = |clip: &Option<Rect>| clip.map(|c| scale_rect(c, scale));
        match self {
            DrawCmd::Box { rect, background, border, border_color, radius, clip: c } => DrawCmd::Box {
                rect: scale_rect(*rect, scale),
                background: *background,
                border: border.map(|b| scale_stroke(b, scale)),
                border_color: *border_color,
                radius: scale_len(*radius, scale),
                clip: clip(c),
            },
            DrawCmd::Text { x, y, text, font, font_size, scale: own, color, clip: c, shadow } => DrawCmd::Text {
                x: scale_len(*x, scale),
                y: scale_len(*y, scale),
                text: text.clone(),
                font: *font,
                font_size: *font_size,
                scale: own * scale,
                color: *color,
                clip: clip(c),
                shadow: shadow.map(|s| TextShadow { offset_x: scale_stroke(s.offset_x, scale), offset_y: scale_stroke(s.offset_y, scale), ..s }),
            },
            DrawCmd::Image { rect, image, radius, filter, clip: c } => DrawCmd::Image {
                rect: scale_rect(*rect, scale),
                image: image.clone(),
                radius: scale_len(*radius, scale),
                filter: *filter,
                clip: clip(c),
            },
        }
    }
}

fn shifted(rect: Rect, dy: i32) -> Rect {
    Rect { y: rect.y + dy, ..rect }
}

fn clip_fields(clip: Option<Rect>, dy: i32) -> (u8, Rect) {
    clip.map_or((0, Rect { x: 0, y: 0, w: 0, h: 0 }), |rect| (1, shifted(rect, dy)))
}

impl DrawCmdFfi {
    pub fn from_command(command: &DrawCmd, dy: i32) -> DrawCmdFfi {
        let (kind, payload) = match command {
            DrawCmd::Box { rect, background, border, border_color, radius, clip } => {
                let (has_clip, clip) = clip_fields(*clip, dy);
                (DRAW_CMD_BOX, DrawCmdPayload {
                    box_cmd: DrawCmdBox {
                        rect: shifted(*rect, dy),
                        background: *background,
                        border: *border,
                        border_color: *border_color,
                        radius: *radius,
                        has_clip,
                        clip,
                    },
                })
            }
            DrawCmd::Text { x, y, text, font, font_size, color, clip, shadow, .. } => {
                let (has_clip, clip) = clip_fields(*clip, dy);
                let (has_shadow, shadow) = shadow.map_or(
                    (0, DrawCmdTextShadow { color: Color::TRANSPARENT, offset_x: 0, offset_y: 0 }),
                    |shadow| (
                        1,
                        DrawCmdTextShadow {
                            color: shadow.color,
                            offset_x: shadow.offset_x,
                            offset_y: shadow.offset_y,
                        },
                    ),
                );
                (DRAW_CMD_TEXT, DrawCmdPayload {
                    text_cmd: DrawCmdText {
                        x: *x,
                        y: *y + dy,
                        text: text.as_ptr(),
                        text_len: text.len(),
                        font: DrawCmdFont {
                            family: font.family.0,
                            weight: font.weight,
                            italic: u8::from(font.italic),
                        },
                        font_size: *font_size,
                        color: *color,
                        has_clip,
                        clip,
                        has_shadow,
                        shadow,
                        shadow_glyph_start: 0,
                        shadow_glyph_count: 0,
                        glyph_start: 0,
                        glyph_count: 0,
                    },
                })
            }
            DrawCmd::Image { rect, image, radius, filter, clip } => {
                let (has_clip, clip) = clip_fields(*clip, dy);
                (DRAW_CMD_IMAGE, DrawCmdPayload {
                    image_cmd: DrawCmdImage {
                        rect: shifted(*rect, dy),
                        image_data: image.data.as_ptr(),
                        image_len: image.data.len(),
                        image_width: image.width,
                        image_height: image.height,
                        image_id: image.id,
                        radius: *radius,
                        filter: *filter as u8,
                        has_clip,
                        clip,
                    },
                })
            }
        };
        DrawCmdFfi { kind, payload }
    }
}
