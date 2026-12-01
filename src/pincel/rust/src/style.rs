use crate::anim::Transition;

/// A CSS-like set of four values (top, right, bottom, left).
/// Resolution order, from least to most specific: `base`, then `x` (left and right) and `y` (top and bottom), then `sides`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spacing {
    pub base: u16,
    pub x: Option<u16>,
    pub y: Option<u16>,
    pub sides: Option<[u16; 4]>,
}

impl Spacing {
    /// Resolves to `[top, right, bottom, left]`.
    pub fn resolve(&self) -> [u16; 4] {
        if let Some(sides) = self.sides {
            return sides;
        }
        let x = self.x.unwrap_or(self.base);
        let y = self.y.unwrap_or(self.base);
        [y, x, y, x]
    }

    /// For `size`, where x is the width and y is the height. 0 means "auto".
    pub fn width(&self) -> u16 {
        self.x.unwrap_or(self.base)
    }

    pub fn height(&self) -> u16 {
        self.y.unwrap_or(self.base)
    }
}

/// `repr(C)` because this is passed across the C ABI as-is. Alpha is straight (not premultiplied), 0.0 to 1.0.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0.0,
    };
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 1.0,
    };
    pub const WHITE: Color = Color {
        r: 0xFF,
        g: 0xFF,
        b: 0xFF,
        a: 1.0,
    };
}

/// Which font family text is drawn in: an id for one of the built-in families ([`FontFamily::Sans`] and
/// [`FontFamily::Mono`]) or one registered with [`crate::font::register_family`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontFamily(pub u16);

#[allow(non_upper_case_globals)]
impl FontFamily {
    /// A proportional sans-serif font (Lato).
    pub const Sans: FontFamily = FontFamily(0);
    /// A monospace font (JetBrains Mono).
    pub const Mono: FontFamily = FontFamily(1);
}

impl Default for FontFamily {
    fn default() -> FontFamily {
        FontFamily::Sans
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontStyle {
    #[default]
    Normal = 0,
    Italic = 1,
}

/// How an element is placed.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Position {
    /// In order with its siblings, in its parent's stack.
    #[default]
    Flow = 0,
    /// Taken out of the stack, so it takes no room and moves nothing, and placed by its `inset` against its
    /// parent's padding box (inside the border). It scrolls with the content, and draws over what came before it.
    Absolute = 1,
    /// Like `Absolute`, but placed against the whole canvas, and it stays put while the content scrolls.
    /// For sidebars, toolbars, overlays and anything else that should be pinned to the window.
    Fixed = 2,
}

/// Where an out-of-flow element goes in what it is placed against. All in pixels, from that box's edges.
/// - A side that is set puts the element's edge that far in from that side.
/// - Both sides of an axis set, with no size on that axis, stretches the element between them.
///   (With a size, the left or top one wins.)
/// - `center_x` and `center_y` center it on that axis, whatever the sides say.
/// - Nothing set on an axis puts it at that axis's start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub left: Option<i32>,
    pub top: Option<i32>,
    pub right: Option<i32>,
    pub bottom: Option<i32>,
    pub center_x: bool,
    pub center_y: bool,
}

/// The shape of a transition: how its speed changes from start to end. These are CSS's timing functions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Easing {
    Linear,
    /// Quick to start, slow to settle. The usual default.
    #[default]
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// Pulls back a little before it heads for the end.
    EaseInBack,
    /// Overshoots the end a little and settles back.
    EaseOutBack,
    EaseInOutBack,
    /// Drops to the end and bounces there.
    EaseOutBounce,
    /// Overshoots and wobbles in to the end, like a plucked string.
    EaseOutElastic,
    /// A damped spring: overshoots and settles, a little slower to finish than `EaseOutElastic`.
    Spring,
    /// CSS's `cubic-bezier(x1, y1, x2, y2)`. The x values are kept between 0 and 1.
    CubicBezier(f32, f32, f32, f32),
    /// CSS's `steps(n)`: jumps to the end in this many equal steps (at least 1) instead of moving smoothly.
    Steps(u8),
}

/// Whether an element can be the target of the mouse: hovered, pressed and clicked, and counted as something under the
/// cursor. This is what lets a HUD that covers the whole screen leave the game below it clickable.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerEvents {
    /// The default. The element is a target wherever it is.
    #[default]
    Auto = 0,
    /// The mouse goes straight through the element, to whatever is under it. What is inside it can still be a
    /// target. It isn't hovered itself (though it counts as hovered while something inside it is).
    None = 1,
}

/// The mouse cursor to show over an element. The numbers are part of the C ABI (see `PincelCursor` in ffi.h), so only
/// ever append to this list.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cursor {
    /// The ordinary arrow.
    #[default]
    Default = 0,
    /// A hand, for something that can be clicked like a link.
    Pointer = 1,
    /// An I-beam, for text. An Input has this unless told otherwise.
    Text = 2,
    Grab = 3,
    Grabbing = 4,
    NotAllowed = 5,
    Crosshair = 6,
    ResizeHorizontal = 7,
    ResizeVertical = 8,
    /// The diagonal from top-left to bottom-right.
    ResizeNwse = 9,
    /// The diagonal from top-right to bottom-left.
    ResizeNesw = 10,
    Move = 11,
    Wait = 12,
    /// No cursor at all.
    Hidden = 13,
}

impl Cursor {
    /// Anything that isn't a known cursor is `None`.
    pub fn from_u8(value: u8) -> Option<Cursor> {
        Some(match value {
            0 => Cursor::Default,
            1 => Cursor::Pointer,
            2 => Cursor::Text,
            3 => Cursor::Grab,
            4 => Cursor::Grabbing,
            5 => Cursor::NotAllowed,
            6 => Cursor::Crosshair,
            7 => Cursor::ResizeHorizontal,
            8 => Cursor::ResizeVertical,
            9 => Cursor::ResizeNwse,
            10 => Cursor::ResizeNesw,
            11 => Cursor::Move,
            12 => Cursor::Wait,
            13 => Cursor::Hidden,
            _ => return None,
        })
    }

    /// The cursor from its name, as written in a style (`pointer`, `text`, `not-allowed`, `ew-resize`...), ignoring case,
    /// dashes and underscores. CSS's names are accepted.
    pub fn from_name(name: &str) -> Option<Cursor> {
        let normalized: String = name.chars().filter(|c| *c != '-' && *c != '_').flat_map(char::to_lowercase).collect();
        Some(match normalized.as_str() {
            "default" | "arrow" | "auto" => Cursor::Default,
            "pointer" | "hand" => Cursor::Pointer,
            "text" | "ibeam" => Cursor::Text,
            "grab" => Cursor::Grab,
            "grabbing" => Cursor::Grabbing,
            "notallowed" | "nodrop" => Cursor::NotAllowed,
            "crosshair" => Cursor::Crosshair,
            "ewresize" | "colresize" | "resizehorizontal" | "horizontalresize" => Cursor::ResizeHorizontal,
            "nsresize" | "rowresize" | "resizevertical" | "verticalresize" => Cursor::ResizeVertical,
            "nwseresize" | "resizenwse" => Cursor::ResizeNwse,
            "neswresize" | "resizenesw" => Cursor::ResizeNesw,
            "move" | "allscroll" => Cursor::Move,
            "wait" | "progress" => Cursor::Wait,
            "none" | "hidden" => Cursor::Hidden,
            _ => return None,
        })
    }
}

/// What happens to children that don't fit in an element's box.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Overflow {
    /// They are drawn outside it, over whatever is there.
    #[default]
    Visible = 0,
    /// They are cut off at the edge of the box (inside its border).
    Hidden = 1,
    /// They are cut off, and the user can scroll them into view with the mouse wheel, or the program can with
    /// `set_scroll`. The element needs a size on the axis it scrolls on, or it just grows to hold them.
    Scroll = 2,
}

/// Where a stack puts its children in the room it has left over.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    /// At the start (left, or top). The default.
    #[default]
    Start = 0,
    Center = 1,
    /// At the end (right, or bottom).
    End = 2,
}

impl Align {
    /// How far in to put something that leaves `free` pixels spare. Nothing when it doesn't fit.
    pub fn offset(self, free: i32) -> i32 {
        match self {
            Align::Start => 0,
            Align::Center => free.max(0) / 2,
            Align::End => free.max(0),
        }
    }
}

/// How an image is sampled when it is drawn at a size other than its own.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFilter {
    /// Bilinear when enlarged, averaged when shrunk. Right for photos and anything smooth.
    #[default]
    Smooth = 0,
    /// The nearest source pixel, so enlarged pixel art stays crisp.
    Nearest = 1,
}

/// The weight of regular text, and of the lightest text that is drawn bold. Weights are on the CSS scale, 100 to 900.
pub const WEIGHT_NORMAL: u16 = 400;
pub const WEIGHT_BOLD: u16 = 700;

/// A shadow behind text: a copy of it in `color`, moved by `(offset_x, offset_y)` pixels and drawn first. This is the
/// hard-edged kind (no blur), which is cheap. With a fully transparent color (the default) there is no shadow, and
/// nothing is spent on one. The shadow's opacity is multiplied by the text's, so fading text fades its shadow too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadow {
    pub color: Color,
    pub offset_x: i32,
    pub offset_y: i32,
}

impl TextShadow {
    pub const NONE: TextShadow = TextShadow { color: Color::TRANSPARENT, offset_x: 0, offset_y: 0 };

    /// Whether there is a shadow to draw.
    pub fn is_visible(&self) -> bool {
        self.color.a > 0.0
    }
}

impl Default for TextShadow {
    fn default() -> TextShadow {
        TextShadow::NONE
    }
}

/// How an element's size on one axis depends on the box it is in, when it has no size in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Relative {
    /// Whatever the content needs. The default.
    #[default]
    None,
    /// This fraction (1.0 is all of it) of the room in the parent's content box, after the element's own margin.
    /// It needs a parent whose size on that axis doesn't come from its content, or it is the content's size.
    Percent(f32),
    /// All the room the parent has left: across a stack, the whole content box; along it, a share of what the other
    /// children leave (see `Style::weight`).
    Fill,
}

/// A two-color linear gradient drawn in place of an element's background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub from: Color,
    pub to: Color,
    /// CSS's angle in degrees: 0 runs from the bottom to the top, 90 from left to right, 180 (the default) from the
    /// top to the bottom, and 270 from right to left.
    pub angle: f32,
}

impl Gradient {
    /// The direction and length of the gradient for a box `w` by `h`: the line is as long as it takes for the corners
    /// to land exactly on 0.0 and 1.0.
    pub fn line(&self, w: f32, h: f32) -> GradientLine {
        let radians = self.angle.to_radians();
        let (dx, dy) = (radians.sin(), -radians.cos());
        GradientLine { dx, dy, length: (w * dx).abs() + (h * dy).abs(), half_w: w / 2.0, half_h: h / 2.0 }
    }

    /// Where along the gradient (0.0 at `from`, 1.0 at `to`) the point `(x, y)` is, for a box `w` by `h` whose
    /// top-left is the origin.
    pub fn position(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        self.line(w, h).t(x, y)
    }

    /// The color `t` of the way along (0.0 to 1.0). Mixed as premultiplied colors, like a transition, so fading
    /// from a transparent color doesn't pass through gray.
    pub fn color_at(&self, t: f32) -> Color {
        crate::anim::lerp_color(self.from, self.to, t)
    }
}

/// A gradient worked out for one box size, so the trigonometry isn't redone for each pixel.
#[derive(Clone, Copy, Debug)]
pub struct GradientLine {
    dx: f32,
    dy: f32,
    length: f32,
    half_w: f32,
    half_h: f32,
}

impl GradientLine {
    /// How far along the gradient the point is, 0.0 to 1.0, with the box's top-left at the origin.
    pub fn t(&self, x: f32, y: f32) -> f32 {
        if self.length <= 0.0 {
            return 0.0;
        }
        (((x - self.half_w) * self.dx + (y - self.half_h) * self.dy) / self.length + 0.5).clamp(0.0, 1.0)
    }
}

/// A soft shadow behind an element's box. It is drawn as a few stacked translucent boxes rather than blurred, which is
/// far cheaper and looks the same at these sizes. It follows the element's rounded corners, and is drawn behind
/// the element, so it shows through a translucent background (give the element an opaque one for the usual look).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    pub offset_x: i32,
    pub offset_y: i32,
    /// How far the shadow fades out past its edge, in pixels. 0 is a hard-edged copy of the box.
    pub blur: u16,
    /// How much bigger (or, if negative, smaller) than the box the shadow is before it is blurred.
    pub spread: i16,
    pub color: Color,
}

impl BoxShadow {
    pub fn is_visible(&self) -> bool {
        self.color.a > 0.0
    }
}

/// The text properties that elements inherit from their parent: a Text element draws with whatever it
/// (or the closest ancestor that sets them) provides. The canvas supplies the values at the top of the tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub foreground: Color,
    pub font_family: FontFamily,
    /// Font size in pixels.
    pub font_size: u16,
    /// 100 to 900. Only regular and bold faces are built in, so this is bold from 600 up and regular below.
    pub font_weight: u16,
    pub font_style: FontStyle,
    pub text_shadow: TextShadow,
    /// Where each line of a Text sits in the room its element has, which only matters when that is more than the
    /// text needs (the element has a width of its own, or fills its parent).
    pub text_align: Align,
}

impl Default for TextStyle {
    fn default() -> TextStyle {
        TextStyle {
            foreground: Color::BLACK,
            font_family: FontFamily::Sans,
            font_size: 16,
            font_weight: WEIGHT_NORMAL,
            font_style: FontStyle::Normal,
            text_shadow: TextShadow::NONE,
            text_align: Align::Start,
        }
    }
}

// The idea behind the Style struct is to allow applying a bunch of CSS-like properties to elements and have
// Pincel automatically apply usable ones appropriately. For example, the Text renderer reads Style::foreground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    // The box model, outermost to innermost.
    pub margin: Spacing,
    pub padding: Spacing,
    pub border_size: Spacing,
    /// Width (x) and height (y) of the border box, so it includes padding and border. 0 is auto-calculated from the content.
    pub size: Spacing,
    /// A size that depends on the parent, used on an axis where `size` is 0. See [`Relative`].
    pub relative_width: Relative,
    pub relative_height: Relative,
    /// The least and most the border box may be on each axis, in pixels. A maximum of 0 means no limit.
    pub min_width: u16,
    pub min_height: u16,
    pub max_width: u16,
    pub max_height: u16,
    /// How the room a stack has left over along its length is shared out: an element with a weight grows by its
    /// share of it, in proportion to the weights. 0 (the default) keeps the content's size.
    pub weight: f32,
    /// Where this element goes across its parent stack (on the axis the stack doesn't run along), in place of the
    /// stack's own `align_x` or `align_y`.
    pub align_self: Option<Align>,

    // Colors.
    pub background: Color,
    /// What the background is instead while the cursor is over the element, or while the left button is down on it
    /// (which takes the hover color when there is no pressed one). `None` leaves the background alone. They fade
    /// like any other color change if the element has a transition.
    pub hover_background: Option<Color>,
    pub pressed_background: Option<Color>,
    pub border_color: Color,

    // Text properties. `None` means "inherit from the parent", which is how they start.
    pub foreground: Option<Color>,
    pub font_family: Option<FontFamily>,
    pub font_size: Option<u16>,
    pub font_weight: Option<u16>,
    pub font_style: Option<FontStyle>,
    pub text_shadow: Option<TextShadow>,
    pub text_align: Option<Align>,

    /// Radius in pixels of the border box's corners. Where two corners next to each other would overlap, all the
    /// radii are scaled down together until they fit (so a huge radius makes a pill or a circle).
    pub corner_radius: u16,
    /// A radius for one corner, in place of `corner_radius`, as `[top-left, top-right, bottom-right, bottom-left]`.
    pub corner_radii: [Option<u16>; 4],

    /// Fills the border box in place of `background`.
    pub gradient: Option<Gradient>,
    pub box_shadow: Option<BoxShadow>,

    /// How see-through the element and everything in it is: 1.0 (the default) is as drawn, 0.0 is invisible. It
    /// multiplies the alpha of each thing the subtree draws, so inner elements fade along with it. It fades with
    /// `transition`, and an invisible element still takes room and gets input (use `visible` to remove it).
    pub opacity: f32,
    /// Moves the element and everything in it by this many pixels when it is drawn, without changing the room it takes
    /// or where its siblings go. The mouse follows it. It moves with `transition`.
    pub translate_x: f32,
    pub translate_y: f32,
    /// Makes the element and everything in it this many times as big when it is drawn, about its center, without changing
    /// the room it takes. 1.0 is as laid out. The mouse follows it, text scales with it, and it moves with `transition`.
    /// A scaled Input still places its caret for a click as if it were not.
    pub scale: f32,
    /// Hides the element this many seconds after it is shown (0, the default, never): for snackbars and toasts. While one waits to
    /// hide, the canvas counts as animating.
    pub auto_hide: f32,
    /// The color of what is turned on or picked: a Switch's track when it is on.
    pub accent: Color,

    /// How an Image element is sampled when it isn't drawn at its own size. Not inherited.
    pub image_filter: ImageFilter,

    /// How the color properties (`background`, `border_color`, and `foreground` when set) change when they are set to a
    /// new value: a fade of `transition.duration` seconds, or at once with the default of 0. Not inherited.
    pub transition: Transition,

    /// What happens to children that don't fit. See [`Overflow`]. Placed (absolute) children don't scroll with the
    /// content, but are clipped by it.
    pub overflow: Overflow,
    /// For a scrolling element: when the content grows while it is scrolled all the way to the end (or hasn't been
    /// scrolled yet), it stays at the end and so follows the new content. For a chat log or a console.
    pub stick_to_end: bool,

    /// The color behind selected text in an Input. Not inherited.
    pub selection_color: Color,

    /// Whether the mouse can target this element. See [`PointerEvents`]. A canvas's root starts out as `None`, so empty
    /// canvas isn't something under the cursor.
    pub pointer_events: PointerEvents,

    /// The mouse cursor over the element and what is inside it, unless something inside sets its own. `None` is automatic:
    /// the cursor of what it is inside, an I-beam for an Input, and an arrow at the top. See `Canvas::cursor`.
    pub cursor: Option<Cursor>,

    /// Whether the element is shown at all. A hidden element is as if it weren't in the tree: it takes no room,
    /// draws nothing, gets no input, and neither do the elements inside it. It keeps its place and its state.
    pub visible: bool,

    /// Whether the element is in its parent's stack or placed on its own, and where. See [`Position`] and [`Insets`].
    pub position: Position,
    pub inset: Insets,

    /// For a stack: where its children go in the room left over on each axis, and the space between them.
    pub align_x: Align,
    pub align_y: Align,
    pub gap: u16,
}

impl Style {
    /// The text properties this element passes down: its own where set, and `inherited` for the rest.
    pub fn text_style(&self, inherited: &TextStyle) -> TextStyle {
        TextStyle {
            foreground: self.foreground.unwrap_or(inherited.foreground),
            font_family: self.font_family.unwrap_or(inherited.font_family),
            font_size: self.font_size.unwrap_or(inherited.font_size),
            font_weight: self.font_weight.unwrap_or(inherited.font_weight),
            font_style: self.font_style.unwrap_or(inherited.font_style),
            text_shadow: self.text_shadow.unwrap_or(inherited.text_shadow),
            text_align: self.text_align.unwrap_or(inherited.text_align),
        }
    }

    /// The four corner radii, `[top-left, top-right, bottom-right, bottom-left]`, in pixels, before they are fitted to a box.
    pub fn radii(&self) -> [u16; 4] {
        self.corner_radii.map(|r| r.unwrap_or(self.corner_radius))
    }

    /// Whether the element fills its parent along `axis_x` (width if true, height if not).
    pub fn is_fill(&self, axis_x: bool) -> bool {
        matches!(if axis_x { self.relative_width } else { self.relative_height }, Relative::Fill)
    }
}

impl Default for Style {
    fn default() -> Style {
        Style {
            margin: Spacing::default(),
            padding: Spacing::default(),
            border_size: Spacing::default(),
            size: Spacing::default(),
            relative_width: Relative::None,
            relative_height: Relative::None,
            min_width: 0,
            min_height: 0,
            max_width: 0,
            max_height: 0,
            weight: 0.0,
            align_self: None,

            // Containers are see-through by default, so the canvas background shows.
            background: Color::TRANSPARENT,
            hover_background: None,
            pressed_background: None,
            border_color: Color::BLACK,

            foreground: None,
            font_family: None,
            font_size: None,
            font_weight: None,
            font_style: None,
            text_shadow: None,
            text_align: None,

            corner_radius: 0,
            corner_radii: [None; 4],

            gradient: None,
            box_shadow: None,

            opacity: 1.0,
            translate_x: 0.0,
            translate_y: 0.0,
            scale: 1.0,
            auto_hide: 0.0,
            accent: Color { r: 0x3b, g: 0x82, b: 0xf6, a: 1.0 },

            image_filter: ImageFilter::Smooth,

            transition: Transition::default(),

            overflow: Overflow::Visible,
            stick_to_end: false,

            selection_color: Color { r: 51, g: 144, b: 255, a: 0.45 },
            pointer_events: PointerEvents::Auto,
            cursor: None,

            visible: true,

            position: Position::Flow,
            inset: Insets::default(),

            align_x: Align::Start,
            align_y: Align::Start,
            gap: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_text_properties_inherit_and_set_ones_override() {
        let parent = TextStyle {
            foreground: Color::WHITE,
            font_size: 20,
            font_weight: WEIGHT_BOLD,
            ..TextStyle::default()
        };
        let child = Style {
            font_size: Some(12),
            font_style: Some(FontStyle::Italic),
            ..Style::default()
        };
        let resolved = child.text_style(&parent);
        assert_eq!(resolved.foreground, Color::WHITE, "inherited");
        assert_eq!(resolved.font_weight, WEIGHT_BOLD, "inherited");
        assert_eq!(resolved.font_size, 12, "overridden");
        assert_eq!(resolved.font_style, FontStyle::Italic, "overridden");
        assert_eq!(resolved.font_family, FontFamily::Sans, "default from the parent");
    }
}
