use std::borrow::Cow;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use crate::anchor::Anchors;
use crate::anim::{AnimProps, Animation, ColorAnim, NumAnim, ScalarAnim, Transition};
use crate::dirty::invalidate;
use crate::draw_cmd::Rect;
use crate::input::{Interaction, UpdateCtx, BUTTON_LEFT};
use crate::registry;
use crate::state_style::{self, Nums, StateMask, StateStyle, StyleDelta, Target};
use crate::trigger::{self, Event, Trigger};
use crate::style::{Align, Color, Easing, FontStyle, Spacing, Style, TextStyle};
use crate::text_input::{InputKind, InputState};

static NEXT_UID: AtomicU32 = AtomicU32::new(1);
static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

/// RGBA8 pixels with straight (not premultiplied) alpha, tightly packed, row 0 at the top.
#[derive(Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// Identifies these pixels for a GPU texture cache. It changes whenever an `Image` is made, even for the same
    /// pixels, so a host can tell a new upload from a reused one without comparing the pixels itself.
    pub id: u64,
}

impl PartialEq for Image {
    /// Two images with the same pixels are the same image, whatever their ids.
    fn eq(&self, other: &Image) -> bool {
        self.width == other.width && self.height == other.height && self.data == other.data
    }
}

thread_local! {
    static REGISTERED: std::cell::RefCell<std::collections::HashMap<String, std::sync::Arc<Image>>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Makes an image available by name, to any `<Image src="name">` loaded afterwards on this thread (and `Set("src", name)`),
/// which looks here before it looks for a file. This is how a host that has no files (a browser) supplies images it
/// fetched itself. Registering a name again replaces it for layouts loaded from then on.
pub fn register_image(name: &str, image: Image) {
    REGISTERED.with(|r| r.borrow_mut().insert(name.to_string(), std::sync::Arc::new(image)));
}

/// The image registered under this name, if any.
pub fn registered_image(name: &str) -> Option<std::sync::Arc<Image>> {
    REGISTERED.with(|r| r.borrow().get(name).cloned())
}

/// Forgets every registered image.
pub fn clear_registered_images() {
    REGISTERED.with(|r| r.borrow_mut().clear());
}

impl Image {
    /// Returns `None` if `data` isn't exactly `width * height * 4` bytes or the image is empty.
    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Option<Image> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        (width > 0 && height > 0 && data.len() == expected).then_some(Image {
            width,
            height,
            data,
            id: NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Decodes a PNG or JPEG file.
    pub fn from_file(path: &str) -> Result<Image, String> {
        let decoded = image::open(path).map_err(|e| format!("{path}: {e}"))?.into_rgba8();
        let (width, height) = decoded.dimensions();
        Image::from_rgba(width, height, decoded.into_raw()).ok_or_else(|| format!("{path}: image is empty"))
    }
}

/// A run of text inside rich text. What a span doesn't set, it takes from the element's text style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSpan {
    pub text: String,
    pub foreground: Option<Color>,
    pub font_weight: Option<u16>,
    pub font_style: Option<FontStyle>,
    /// A line under the text (and the spaces between underlined text), in the span's color.
    pub underline: bool,
    /// A line through the middle of the text, in the span's color.
    pub strikethrough: bool,
}

/// What an element is. Built-in elements from the README (Text, Image, Button, ...) become variants here.
#[derive(Clone, Debug, PartialEq)]
pub enum ElementKind {
    /// A container that places its children one after another.
    Stack(Orientation),
    /// Text drawn with the inherited text style (`foreground`, `font_size`, ...), wrapped to the space available.
    Text(String),
    /// Pixels drawn into the content box. Shared with draw commands, so a frame never copies them.
    Image(Arc<Image>),
    /// Text in runs that look different (a color, bold, italic, underline), wrapped together as one piece of text,
    /// such as a chat line. It uses the inherited font family and size, and each span can change the rest.
    Rich(Vec<TextSpan>),
    /// A field the user types into. It is drawn in the element's own box (so give it a background, border and
    /// padding like any other), with the value in the inherited text style, and a caret while it has focus.
    Input(InputState),
    /// A clickable container: it lays out its children like a Stack, and comes with a look of its own (padding,
    /// rounded corners, and a background that changes under the cursor and while pressed). Read clicks with
    /// `interaction.clicked`, like any element. Everything about it can be restyled.
    Button(Orientation),
}

impl ElementKind {
    /// Whether clicking this kind of element gives it keyboard focus.
    pub fn takes_focus(&self) -> bool {
        matches!(self, ElementKind::Input(_))
    }
}

/// How far a scrolling element is scrolled, and how far it can be.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollState {
    /// How far the content is moved left and up, in pixels.
    pub x: i32,
    pub y: i32,
    /// The most it can be scrolled on each axis, as of the last layout: how much of the content doesn't fit.
    pub max_x: i32,
    pub max_y: i32,
    /// Where smooth scrolling is taking `x` and `y`, while it is (see [`Element::scroll_by_smooth`]).
    pub(crate) glide: Option<Glide>,
}

/// A smooth scroll in progress: the position as a fraction of a pixel, and where it is heading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glide {
    pos: (f32, f32),
    target: (f32, f32),
}

/// What an element is showing right now, which differs from its style's while a transition or animation is under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub background: Color,
    pub border_color: Color,
    /// `None` while the element doesn't set a text color of its own, and takes its parent's.
    pub foreground: Option<Color>,
    pub opacity: f32,
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale: f32,
    /// Size and corner radius while an animation (or a transition of a size) is driving them, else `None` and the
    /// style's own apply.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub corner_radius: Option<f32>,
}

/// The numbers (paddings, border widths, radius...) an element with state styles is showing right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownNums {
    pub nums: Nums,
    /// `(width, height)` the element is heading for, 0 for auto. Changes at once, not faded.
    pub size: (u16, u16),
}

#[derive(Default)]
pub(crate) struct ColorAnims {
    background: ColorAnim,
    border_color: ColorAnim,
    foreground: ColorAnim,
    opacity: ScalarAnim,
    translate_x: ScalarAnim,
    translate_y: ScalarAnim,
    scale: ScalarAnim,
    width: ScalarAnim,
    height: ScalarAnim,
    knob: ScalarAnim,
    nums: NumAnim<{ state_style::NUM_COUNT }>,
}

/// A Switch: a pill that is on or off, and slides a knob between the two when clicked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwitchState {
    pub on: bool,
    /// Set for the frame after the user flipped it, so a program can notice. Not set by `set_switch`.
    pub changed: bool,
}

/// A Modal: a scrim over the whole canvas with its content on top. Hidden until shown; clicking the scrim (not the content) or
/// pressing Escape hides it again when it can be dismissed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalState {
    pub dismiss: bool,
}

impl Default for ModalState {
    fn default() -> ModalState {
        ModalState { dismiss: true }
    }
}

/// A Select: a list of options (its children) that shows the picked one, and all of them while it is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectState {
    /// Which child is picked.
    pub selected: usize,
    pub open: bool,
    /// Set for the frame after the user picked an option.
    pub changed: bool,
}

/// Behavior that goes with a Stack: what turns one into a Switch or a Select. They are plain stacks that lay out and
/// draw like any other (so every style applies), plus a state that clicks change and a little extra drawn on top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Widget {
    #[default]
    None,
    Switch(SwitchState),
    Select(SelectState),
    Modal(ModalState),
}

/// A host type for an element type the layouts can name, like `class List : Stack` in C++. It is a `#[repr(transparent)]` wrapper
/// around the [`Element`] the loader builds for it, which lets it have the base's methods and its own:
///
/// ```ignore
/// #[repr(transparent)]
/// pub struct List(Element);
///
/// impl std::ops::Deref for List {
///     type Target = Element;
///     fn deref(&self) -> &Element { &self.0 }
/// }
///
/// // SAFETY: `List` is `repr(transparent)` over exactly one `Element`.
/// unsafe impl ElementType for List {
///     const NAME: &'static str = "List";
///     const BASE: &'static str = "Stack";
/// }
///
/// // Register it with the loader, which reloads the layout, then use it on an element built as one:
/// canvas.register_type::<List>()?;
/// let list: &List = canvas.root.find("orders").unwrap().as_type::<List>().unwrap();
/// ```
///
/// `NAME` is the tag written in XML and `BASE` the built-in it extends. Rust has no class inheritance, so `Deref` plays that part.
///
/// # Safety
///
/// The implementing type must be `#[repr(transparent)]` over exactly one `Element` and nothing else. [`Element::as_type`] casts a
/// reference to it, which is only sound with that layout.
pub unsafe trait ElementType: Sized {
    /// The tag written in layouts, such as `"List"`.
    const NAME: &'static str;
    /// The built-in element it extends, such as `"Stack"`.
    const BASE: &'static str;
}

/// A node in the element tree.
pub struct Element {
    /// The host type this element was built as, if any (see [`ElementType`]). Set by the loader for a name registered by the host
    /// or defined with `<Element>`: `Some("List")` for a `<List>`.
    pub type_name: Option<String>,
    pub id: String,
    pub classes: String,
    pub style: Style,
    /// What this element is attached to, if anything. An element with anchors is placed against them instead of
    /// being in its parent's flow. See [`crate::anchor`].
    pub anchors: Anchors,
    /// A keyframe animation this element plays when it first appears and each time it is shown again after being
    /// hidden. Set it (with [`crate::dirty::invalidate`] after) or leave it `None`.
    pub animation: Option<Animation>,
    pub kind: ElementKind,
    /// Each child is boxed so its address never changes when siblings are added.
    /// The C++ side holds raw pointers to elements, and a `Vec<Element>` would move them on growth.
    pub children: Vec<Box<Element>>,

    /// Identifies this element for the life of the program, so the canvas can remember which one a press began on.
    pub uid: u32,
    /// The border box as of the last layout, in logical pixels (see `Canvas::scale`) with scrolling applied.
    pub rect: Rect,
    /// Mouse state for this element as of the last frame. See [`UpdateCtx`].
    pub interaction: Interaction,
    /// Set by [`Element::request_focus`] and [`Element::request_blur`], and acted on by the next draw.
    pub focus_requested: bool,
    pub blur_requested: bool,

    /// The element this one is a child of, or null for a canvas's root and for an element that isn't in a tree yet.
    /// It stays valid because children are boxed, as long as an element isn't moved after it gets children, without
    /// then being added to a parent (which fixes them up). A canvas's root is boxed, so it is fine.
    pub(crate) parent: *mut Element,

    /// What the element's colors are showing as of the last [`Element::advance`], or `None` before the first. Layout
    /// uses these (through [`Element::background`] and friends) rather than the style, so transitions can be drawn.
    pub shown: Option<Shown>,
    pub(crate) anims: ColorAnims,
    /// When the animation set off on the canvas's clock, or `None` while it isn't running because the element is
    /// hidden (or hasn't been seen yet).
    pub(crate) anim_started: Option<f64>,

    /// What makes this stack a Switch or a Select, if it is one. See [`Widget`].
    pub widget: Widget,
    /// How far a Switch's knob has slid, 0.0 (off) to 1.0 (on), as of the last [`Element::advance`].
    pub(crate) knob: f32,
    /// For a Rich element: where each piece of text was drawn as of the last layout (same coordinates as `rect`), and
    /// which span it is from. See [`Element::span_at`].
    pub(crate) span_hits: Vec<(Rect, usize)>,
    /// The states the discrete state-style properties (shadow, gradient, text alignment) were last resolved for.
    pub(crate) discrete_states: StateMask,

    /// For an element whose `overflow` is `Scroll`. Layout keeps it within what the content allows.
    pub scroll: ScrollState,

    /// Style rules that only apply in some states (hover, active, focus), such as `hover:border_width`. See
    /// [`crate::state_style`]. Empty for most elements, which then cost nothing extra.
    pub state_styles: Vec<StateStyle>,
    /// The numbers the state styles resolve to as of the last [`Element::advance`], while there are state styles.
    pub shown_nums: Option<ShownNums>,
    /// While a state style (a responsive one, usually) is overriding `visible` or the orientation, what the element's own
    /// were, to go back to when it stops.
    pub(crate) base_visible: Option<bool>,
    /// When the element was shown, while it has `auto_hide`.
    pub(crate) shown_at: Option<f64>,
    /// What the element does when something happens to it. See [`crate::trigger`].
    pub triggers: Vec<Trigger>,
    /// Which of hovered, pressed, focused, shown and changed were true as of the last update, to notice when they change.
    pub(crate) trigger_flags: u8,
    pub(crate) base_orientation: Option<Orientation>,
    /// For a canvas's root: where `compact` ends and `expanded` starts, in logical pixels, when the file says.
    pub breakpoints: Option<(u32, u32)>,
    /// The element's own style, while [`Element::enter_layout_style`] has put the state-resolved one in its place.
    authored: Option<Style>,
}

impl Element {
    /// The background that is showing: the style's, except while it is fading to a new one.
    pub fn background(&self) -> Color {
        self.shown.map_or(self.style.background, |s| s.background)
    }

    /// How opaque the element is right now (1.0 is as drawn), after any fade or animation. Never outside 0.0 to 1.0.
    pub fn opacity(&self) -> f32 {
        let opacity = self.shown.map_or(self.style.opacity, |s| s.opacity);
        if opacity.is_nan() { 1.0 } else { opacity.clamp(0.0, 1.0) }
    }

    /// How far the element is moved right and down right now, in pixels, after any transition or animation.
    pub fn translate(&self) -> (f32, f32) {
        let (x, y) = self.shown.map_or((self.style.translate_x, self.style.translate_y), |s| (s.translate_x, s.translate_y));
        (if x.is_finite() { x } else { 0.0 }, if y.is_finite() { y } else { 0.0 })
    }

    /// How much bigger than laid out the element is drawn right now (1.0 is as laid out), after any transition or animation.
    pub fn scale(&self) -> f32 {
        let scale = self.shown.map_or(self.style.scale, |s| s.scale);
        if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
    }

    /// Whether the element is placed against something (an anchor, or a `position` other than `Flow`) instead of
    /// being in its parent's flow.
    pub fn is_placed(&self) -> bool {
        self.style.position != crate::style::Position::Flow || !self.anchors.is_empty()
    }

    /// The background the element is heading for: the pressed one while pressed, the hover one while hovered (as of the
    /// last draw's mouse), and the style's own otherwise.
    fn target_background(&self) -> Color {
        let style = &self.style;
        // A Switch that is on is the accent color instead (and fades there with the transition).
        let rest = if matches!(self.widget, Widget::Switch(SwitchState { on: true, .. })) { style.accent } else { style.background };
        if self.interaction.pressed {
            if let Some(color) = style.pressed_background.or(style.hover_background) {
                return color;
            }
        }
        if self.interaction.hovered {
            if let Some(color) = style.hover_background {
                return color;
            }
        }
        rest
    }

    pub fn border_color(&self) -> Color {
        self.shown.map_or(self.style.border_color, |s| s.border_color)
    }

    /// The text properties this element passes down: its own where set, and `inherited` for the rest.
    /// The text colour the element sets for itself (in its style, a state style or an animation), if it does.
    pub fn own_foreground(&self) -> Option<Color> {
        self.shown.and_then(|s| s.foreground)
    }

    pub fn text_style(&self, inherited: &TextStyle) -> TextStyle {
        let mut text = self.style.text_style(inherited);
        // Shown only when the element sets a color of its own, in its style or in a state style, or an animation does.
        if let Some(shown) = self.shown.and_then(|s| s.foreground) {
            text.foreground = shown;
        }
        text
    }

    /// Which states the element is in, as of the last draw's mouse and focus.
    pub fn state_mask(&self) -> StateMask {
        let mut state = StateMask::NONE;
        if self.interaction.hovered {
            state = state.union(StateMask::HOVER);
        }
        if self.interaction.pressed {
            state = state.union(StateMask::ACTIVE);
        }
        if self.interaction.focused {
            state = state.union(StateMask::FOCUS);
        }
        state.union(state_style::environment())
    }

    /// Sets a style property by name, from text: `el.set_style("hover:border_width", "2")`. See
    /// [`crate::state_style::set_style_property`] for the syntax, which includes the older `border_width:hover`.
    pub fn set_style(&mut self, key: &str, value: &str) -> Result<(), String> {
        state_style::set_style_property(self, key, value)
    }

    /// Sets the rule for exactly these states (replacing its properties), or removes it if `delta` is empty.
    pub fn set_state_style(&mut self, states: StateMask, delta: StyleDelta) {
        if states == StateMask::NONE {
            return;
        }
        let before = self.state_styles.clone();
        *state_style::rule_mut(&mut self.state_styles, states) = delta;
        self.state_styles.retain(|s| !s.delta.is_empty());
        if self.state_styles != before {
            invalidate();
        }
    }

    /// What the element's properties are heading for in its current state: its style, then each state style that
    /// applies from least to most specific. `inherited` supplies the font size and weight a style leaves unset.
    fn resolve_target(&self, inherited: &TextStyle) -> Target {
        let style = &self.style;
        let mut target = Target {
            background: self.target_background(),
            border_color: style.border_color,
            foreground: style.foreground,
            nums: state_style::nums_of(style, f32::from(inherited.font_size), f32::from(inherited.font_weight)),
            size: (style.size.width(), style.size.height()),
            opacity: style.opacity,
            translate: (style.translate_x, style.translate_y),
            scale: style.scale,
        };
        for rule in state_style::matching(&self.state_styles, self.state_mask()) {
            state_style::apply_delta(&mut target, &rule.delta);
        }
        target
    }

    /// Brings what is showing up to date for the time `now` (seconds on the canvas's clock): works out what the style and
    /// the state styles say the element should be, eases toward it, and applies the keyframe animation on top.
    /// `inherited` is the text style the element inherits, and `shown_above` is whether everything this element is inside
    /// is shown, which is what makes an animation start (and start again after being hidden). Returns whether anything
    /// showing changed, and whether something is still on its way.
    pub fn advance(&mut self, now: f64, inherited: &TextStyle, shown_above: bool) -> (bool, bool, bool) {
        let mut structural = self.apply_structural_states();
        let transition = self.style.transition;
        let target = self.resolve_target(inherited);
        let mut background = self.anims.background.update(target.background, now, &transition);
        let mut border_color = self.anims.border_color.update(target.border_color, now, &transition);
        let mut foreground = match target.foreground {
            Some(target) => Some(self.anims.foreground.update(target, now, &transition)),
            None => {
                self.anims.foreground.reset();
                None
            }
        };
        let mut opacity = self.anims.opacity.update(target.opacity, now, &transition);
        let mut translate_x = self.anims.translate_x.update(target.translate.0, now, &transition);
        let mut translate_y = self.anims.translate_y.update(target.translate.1, now, &transition);
        let mut scale = self.anims.scale.update(target.scale, now, &transition);
        // A size eases only when it goes between two fixed values (auto has nothing to ease from).
        let (mut width, mut height) = (None, None);
        if transition.duration > 0.0 {
            width = (target.size.0 > 0).then(|| self.anims.width.update(f32::from(target.size.0), now, &transition));
            height = (target.size.1 > 0).then(|| self.anims.height.update(f32::from(target.size.1), now, &transition));
        }
        if width.is_none() {
            self.anims.width.reset();
        }
        if height.is_none() {
            self.anims.height.reset();
        }
        let mut corner_radius = None;
        if let Widget::Switch(s) = self.widget {
            self.knob = self.anims.knob.update(if s.on { 1.0 } else { 0.0 }, now, &transition);
        }
        let mut moving = self.anims.background.is_moving(now, &transition)
            || self.anims.border_color.is_moving(now, &transition)
            || self.anims.foreground.is_moving(now, &transition)
            || self.anims.opacity.is_moving(now, &transition)
            || self.anims.translate_x.is_moving(now, &transition)
            || self.anims.translate_y.is_moving(now, &transition)
            || self.anims.scale.is_moving(now, &transition)
            || (width.is_some() && self.anims.width.is_moving(now, &transition))
            || (height.is_some() && self.anims.height.is_moving(now, &transition))
            || self.anims.knob.is_moving(now, &transition);

        if !self.triggers.is_empty() {
            const SHOWN: u8 = 8;
            let now_shown = shown_above && self.style.visible;
            if now_shown != (self.trigger_flags & SHOWN != 0) {
                self.trigger_flags = (self.trigger_flags & !SHOWN) | if now_shown { SHOWN } else { 0 };
                let event = if now_shown { Event::Show } else { Event::Hide };
                if self.triggers.iter().any(|t| t.event == event) {
                    trigger::fire(self.uid, event);
                }
            }
        }
        // Hides itself some seconds after being shown, when it says to.
        if shown_above && self.style.visible && self.style.auto_hide > 0.0 {
            let since = *self.shown_at.get_or_insert(now);
            if now - since >= f64::from(self.style.auto_hide) {
                self.style.visible = false;
                crate::dirty::invalidate();
                self.shown_at = None;
                structural = true;
            } else {
                moving = true;
            }
        } else {
            self.shown_at = None;
        }
        // A keyframe animation starts when the element is first shown and starts over each time it comes back.
        if !(shown_above && self.style.visible) {
            self.anim_started = None;
        } else if self.animation.is_some() && self.anim_started.is_none() {
            self.anim_started = Some(now);
        }
        if let (Some(animation), Some(started)) = (&self.animation, self.anim_started) {
            let base = AnimProps {
                opacity: Some(opacity),
                translate_x: Some(translate_x),
                translate_y: Some(translate_y),
                scale: Some(scale),
                background: Some(background),
                border_color: Some(border_color),
                // An element that takes its text color from its parent has nothing to mix with, so the keyframes' own
                // first color stands in for it.
                foreground: foreground.or_else(|| animation.keyframes.frames.iter().find_map(|f| f.props.foreground)),
                width: width.or_else(|| (target.size.0 > 0).then(|| f32::from(target.size.0))),
                height: height.or_else(|| (target.size.1 > 0).then(|| f32::from(target.size.1))),
                corner_radius: Some(target.nums[state_style::RADIUS]),
                easing: None,
            };
            let (props, going) = animation.at(now - started, &base);
            moving |= going;
            if let Some(props) = props {
                opacity = props.opacity.unwrap_or(opacity);
                translate_x = props.translate_x.unwrap_or(translate_x);
                translate_y = props.translate_y.unwrap_or(translate_y);
                scale = props.scale.unwrap_or(scale);
                background = props.background.unwrap_or(background);
                border_color = props.border_color.unwrap_or(border_color);
                foreground = props.foreground.or(foreground);
                width = props.width.or(width);
                height = props.height.or(height);
                corner_radius = props.corner_radius.or(corner_radius);
            }
        }

        let shown = Shown { background, border_color, foreground, opacity, translate_x, translate_y, scale, width, height, corner_radius };
        // Opacity alone can be patched into the commands without a new layout; anything else needs one. `other` is
        // whether something besides opacity changed.
        let prev = self.shown;
        // A box's colour is only patched on an element that draws nothing else from its state (a switch's knob, a select's
        // menu, an input's caret and text are all made at layout), so for those a colour change is a layout too.
        let colours_free = matches!(self.widget, Widget::None) && !matches!(self.kind, ElementKind::Input(_));
        let mut other = structural
            || prev.map_or(true, |p| {
                // Opacity and scale are patched into the commands, so neither is a layout change by itself.
                let opacity_free = |s: Shown| Shown { opacity: 0.0, scale: 1.0, translate_x: 0.0, translate_y: 0.0, foreground: None, ..s };
                let colour_free = |s: Shown| Shown { background: Color::TRANSPARENT, border_color: Color::TRANSPARENT, ..opacity_free(s) };
                if colours_free { colour_free(p) != colour_free(shown) } else { opacity_free(p) != opacity_free(shown) }
            });
        let mut changed = other || prev != Some(shown);
        self.shown = Some(shown);
        // Shadow, gradient and text alignment aren't eased: they switch when the states do, which needs a new layout.
        let states = self.state_mask();
        if states != self.discrete_states {
            self.discrete_states = states;
            let discrete = self.state_styles.iter().any(|s| s.delta.has_discrete());
            changed |= discrete;
            other |= discrete;
        }

        if self.state_styles.is_empty() {
            self.anims.nums.reset();
            let had = self.shown_nums.take().is_some();
            changed |= had;
            other |= had;
        } else {
            let nums = self.anims.nums.update(target.nums, now, &transition);
            let shown_nums = ShownNums { nums, size: target.size };
            let moved = self.shown_nums != Some(shown_nums);
            changed |= moved;
            other |= moved;
            self.shown_nums = Some(shown_nums);
            moving |= self.anims.nums.is_moving(now, &transition);
        }
        (changed, moving, other)
    }

    /// Applies the `visible` and `orientation` that the matching state styles say, putting the element's own back when
    /// none does. Returns whether something changed (so the tree needs a new layout).
    fn apply_structural_states(&mut self) -> bool {
        if self.state_styles.is_empty() && self.base_visible.is_none() && self.base_orientation.is_none() {
            return false;
        }
        let (mut visible, mut orientation) = (None, None);
        for rule in state_style::matching(&self.state_styles, self.state_mask()) {
            visible = rule.delta.visible.or(visible);
            orientation = rule.delta.orientation.or(orientation);
        }
        let mut changed = false;
        match visible {
            Some(v) => {
                self.base_visible.get_or_insert(self.style.visible);
                changed |= std::mem::replace(&mut self.style.visible, v) != v;
            }
            None => {
                if let Some(own) = self.base_visible.take() {
                    changed |= std::mem::replace(&mut self.style.visible, own) != own;
                }
            }
        }
        if let ElementKind::Stack(o) | ElementKind::Button(o) = &mut self.kind {
            match orientation {
                Some(wanted) => {
                    self.base_orientation.get_or_insert(*o);
                    changed |= std::mem::replace(o, wanted) != wanted;
                }
                None => {
                    if let Some(own) = self.base_orientation.take() {
                        changed |= std::mem::replace(o, own) != own;
                    }
                }
            }
        }
        changed
    }

    /// Puts the style that state styles resolved to in place of the element's own, for layout to read. The border
    /// width is left alone on purpose: layout always uses the normal one (see the module documentation of
    /// [`crate::state_style`]), and [`Element::painted_border`] says what is drawn. Does nothing for an element
    /// without state styles. Undo it with [`Element::exit_layout_style`].
    pub fn enter_layout_style(&mut self) {
        let driven = self.shown.map_or((None, None, None), |s| (s.width, s.height, s.corner_radius));
        let animated = driven != (None, None, None);
        if self.shown_nums.is_none() && !animated {
            return;
        }
        if self.authored.is_some() {
            return;
        }
        let authored = self.style;
        if let Some(shown) = self.shown_nums {
            self.enter_state_style(shown);
        }
        // Sizes and radius an animation or a size transition is driving.
        if let Some(w) = driven.0 {
            self.style.size.x = Some(w.round().max(0.0) as u16);
        }
        if let Some(h) = driven.1 {
            self.style.size.y = Some(h.round().max(0.0) as u16);
        }
        if let Some(r) = driven.2 {
            self.style.corner_radius = r.round().max(0.0) as u16;
        }
        self.authored = Some(authored);
    }

    fn enter_state_style(&mut self, shown: ShownNums) {
        let authored = self.style;
        let state = self.state_mask();
        let (mut box_shadow, mut gradient, mut text_align) = (authored.box_shadow, authored.gradient, authored.text_align);
        for rule in state_style::matching(&self.state_styles, state) {
            if let Some(v) = rule.delta.box_shadow {
                box_shadow = v;
            }
            if let Some(v) = rule.delta.gradient {
                gradient = v;
            }
            if let Some(v) = rule.delta.text_align {
                text_align = Some(v);
            }
        }
        let sides = |at: usize| Spacing { base: 0, x: None, y: None, sides: Some(std::array::from_fn(|i| shown.nums[at + i].round().max(0.0) as u16)) };
        let touches = |f: fn(&StyleDelta) -> bool| self.state_styles.iter().any(|s| f(&s.delta));
        let style = &mut self.style;
        (style.box_shadow, style.gradient, style.text_align) = (box_shadow, gradient, text_align);
        if touches(|d| d.padding != [None; 4]) {
            style.padding = sides(state_style::PADDING);
        }
        if touches(|d| d.margin != [None; 4]) {
            style.margin = sides(state_style::MARGIN);
        }
        if touches(|d| d.gap.is_some()) {
            style.gap = shown.nums[state_style::GAP].round().max(0.0) as u16;
        }
        if touches(|d| d.font_size.is_some()) {
            style.font_size = Some(shown.nums[state_style::FONT_SIZE].round().max(1.0) as u16);
        }
        if touches(|d| d.font_weight.is_some()) {
            style.font_weight = Some(shown.nums[state_style::FONT_WEIGHT].round().clamp(1.0, 1000.0) as u16);
        }
        if touches(|d| d.corner_radius.is_some()) {
            style.corner_radius = shown.nums[state_style::RADIUS].round().max(0.0) as u16;
        }
        if touches(|d| d.width.is_some()) {
            style.size.x = Some(shown.size.0);
        }
        if touches(|d| d.height.is_some()) {
            style.size.y = Some(shown.size.1);
        }
    }

    /// Puts the element's own style back after [`Element::enter_layout_style`].
    pub fn exit_layout_style(&mut self) {
        if let Some(authored) = self.authored.take() {
            self.style = authored;
        }
    }

    /// The border widths to draw, `[top, right, bottom, left]`, given the ones layout used. They differ while a state
    /// style changes the border width, and then the border is drawn over the padding, inside the border box, so it
    /// moves nothing.
    pub fn painted_border(&self, layout_border: [i32; 4]) -> [i32; 4] {
        match self.shown_nums {
            Some(shown) if self.state_styles.iter().any(|s| s.delta.border_width != [None; 4]) => {
                std::array::from_fn(|i| shown.nums[state_style::BORDER + i].round().max(0.0) as i32)
            }
            _ => layout_border,
        }
    }

    /// Starts the element's keyframe animation again from the beginning, at the next draw. Does nothing if it has none.
    pub fn restart_animation(&mut self) {
        if self.animation.is_some() {
            self.anim_started = None;
            invalidate();
        }
    }

    pub fn new(kind: ElementKind) -> Element {
        Element {
            type_name: None,
            id: String::new(),
            classes: String::new(),
            style: Style::default(),
            anchors: Anchors::default(),
            animation: None,
            kind,
            children: Vec::new(),
            uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
            rect: Rect { x: 0, y: 0, w: 0, h: 0 },
            interaction: Interaction::default(),
            focus_requested: false,
            blur_requested: false,
            parent: std::ptr::null_mut(),
            shown: None,
            anims: ColorAnims::default(),
            anim_started: None,
            widget: Widget::None,
            knob: 0.0,
            span_hits: Vec::new(),
            discrete_states: StateMask::NONE,
            scroll: ScrollState::default(),
            state_styles: Vec::new(),
            shown_nums: None,
            authored: None,
            base_visible: None,
            shown_at: None,
            triggers: Vec::new(),
            trigger_flags: 0,
            base_orientation: None,
            breakpoints: None,
        }
    }

    /// Called once per frame, after layout, for every element in the tree (parents first).
    /// This is where an element that responds to input reads it: `ctx` has the mouse and keyboard, and
    /// whether this element is hovered, pressed, clicked or focused. Elements that aren't interactive have nothing
    /// to do; a new interactive kind adds its behavior to the match.
    ///
    /// Anything that changes how the element looks has to call [`crate::dirty::invalidate`] (or change it with
    /// [`crate::dirty::set`]), or the canvas will keep showing what it last drew.
    pub fn update(&mut self, ctx: &UpdateCtx) {
        self.update_widget(ctx);
        self.update_inner(ctx);
        if !self.triggers.is_empty() {
            self.notice_events(ctx);
        }
    }

    /// Fires an event for each thing that just became (or stopped being) true of the element since the last update.
    fn notice_events(&mut self, ctx: &UpdateCtx) {
        const HOVERED: u8 = 1;
        const PRESSED: u8 = 2;
        const FOCUSED: u8 = 4;
        const CHANGED: u8 = 16;
        let i = ctx.interaction;
        let changed = match &self.kind {
            ElementKind::Input(state) => state.changed,
            _ => self.widget_changed(),
        };
        let mut now = self.trigger_flags & !(HOVERED | PRESSED | FOCUSED | CHANGED);
        for (on, bit) in [(i.hovered, HOVERED), (i.pressed, PRESSED), (i.focused, FOCUSED), (changed, CHANGED)] {
            if on {
                now |= bit;
            }
        }
        let before = self.trigger_flags;
        let rose = |bit: u8| now & bit != 0 && before & bit == 0;
        let fell = |bit: u8| now & bit == 0 && before & bit != 0;
        for (happened, event) in [
            (rose(HOVERED), Event::Hover),
            (fell(HOVERED), Event::Leave),
            (rose(PRESSED), Event::Press),
            (fell(PRESSED), Event::Release),
            (i.clicked, Event::Click),
            (rose(FOCUSED), Event::Focus),
            (fell(FOCUSED), Event::Blur),
            (rose(CHANGED), Event::Change),
        ] {
            if happened && self.triggers.iter().any(|t| t.event == event) {
                trigger::fire(self.uid, event);
            }
        }
        self.trigger_flags = now;
    }

    fn update_inner(&mut self, ctx: &UpdateCtx) {
        match &mut self.kind {
            ElementKind::Stack(_) | ElementKind::Button(_) | ElementKind::Text(_) | ElementKind::Rich(_) | ElementKind::Image(_) => {}
            ElementKind::Input(state) => {
                let keyboard = &ctx.input.keyboard;
                let mouse = &ctx.input.mouse;
                let typing = ctx.interaction.focused && !ctx.just_focused && (!keyboard.events.is_empty() || !keyboard.text.is_empty());
                // A press on the input puts the caret where it landed (with shift held, it extends the selection
                // instead), and holding the button and moving selects.
                let press_here = mouse.pressed & BUTTON_LEFT != 0 && ctx.interaction.hovered;
                let dragging = !press_here && ctx.interaction.pressed;
                if typing || press_here || dragging {
                    let before = state.clone();
                    state.changed = false;
                    state.submitted = false;
                    if press_here || dragging {
                        // The mouse, as a distance from the top-left of the text's box.
                        let x = mouse.x - (ctx.rect.x + state.geometry.content_dx) as f32;
                        let y = mouse.y - (ctx.rect.y + state.geometry.content_dy) as f32;
                        if press_here {
                            state.click_at(x, y, keyboard.shift());
                        } else {
                            state.drag_to(x, y);
                        }
                    }
                    if typing && state.edit(keyboard, ctx.clipboard) {
                        ctx.release_focus.set(true);
                    }
                    if *state != before {
                        invalidate();
                    }
                } else if state.changed || state.submitted {
                    // What happened last frame is over. (The flags don't change how it looks, so no invalidate.)
                    state.changed = false;
                    state.submitted = false;
                }
            }
        }
    }

    /// What clicks do to a Switch or a Select.
    fn update_widget(&mut self, ctx: &UpdateCtx) {
        match self.widget {
            Widget::None => {}
            Widget::Modal(state) => {
                if state.dismiss && self.style.visible {
                    let escape = ctx.input.keyboard.events.iter().any(|e| e.key == crate::input::Key::Escape && e.action == crate::input::KeyAction::Press);
                    // A click that landed on the scrim and not on the content.
                    let m = &ctx.input.mouse;
                    let on_content = self.children.iter().any(|c| c.style.visible && c.rect.contains(m.x, m.y));
                    if escape || (ctx.interaction.clicked && !on_content) {
                        self.style.visible = false;
                        invalidate();
                    }
                }
            }
            Widget::Switch(mut state) => {
                let was_on = state.on;
                state.changed = false;
                if ctx.interaction.clicked {
                    state.on = !state.on;
                    state.changed = true;
                }
                if state.on != was_on {
                    invalidate();
                }
                self.widget = Widget::Switch(state);
            }
            Widget::Select(mut state) => {
                let before = state;
                state.changed = false;
                let count = self.children.len();
                state.selected = state.selected.min(count.saturating_sub(1));
                let picked = self.children.iter().position(|c| c.interaction.clicked);
                if state.open {
                    if let Some(i) = picked {
                        state.changed = i != state.selected;
                        state.selected = i;
                        state.open = false;
                    } else if ctx.input.mouse.pressed & BUTTON_LEFT != 0 && !ctx.interaction.hovered {
                        state.open = false; // A press anywhere else closes it.
                    }
                } else if ctx.interaction.clicked {
                    state.open = true;
                }
                // Closed, only the picked option shows; open, all of them do.
                for (i, child) in self.children.iter_mut().enumerate() {
                    let visible = state.open || i == state.selected;
                    if child.style.visible != visible {
                        child.style.visible = visible;
                        invalidate();
                    }
                }
                if state != before {
                    invalidate();
                }
                self.widget = Widget::Select(state);
            }
        }
    }

    /// Scrolls to `(x, y)` pixels. Layout keeps it within what the content allows, so asking for too much (a
    /// huge `y` to go to the end) is fine. Setting where it already is changes nothing.
    pub fn set_scroll(&mut self, x: i32, y: i32) {
        self.scroll.glide = None;
        let target = ScrollState { x: x.max(0), y: y.max(0), ..self.scroll };
        if target != self.scroll {
            self.scroll = target;
            invalidate();
        }
    }

    /// Moves the scroll by `(dx, dy)` pixels, within what the content allows. Returns whether it moved.
    /// Any smooth scroll under way stops where it is.
    pub fn scroll_by(&mut self, dx: i32, dy: i32) -> bool {
        self.scroll.glide = None;
        let x = (self.scroll.x + dx).clamp(0, self.scroll.max_x);
        let y = (self.scroll.y + dy).clamp(0, self.scroll.max_y);
        let moved = (x, y) != (self.scroll.x, self.scroll.y);
        if moved {
            self.scroll.x = x;
            self.scroll.y = y;
            invalidate();
        }
        moved
    }

    /// Like [`Element::scroll_by`], but the scroll eases to the new place over the next frames (see
    /// [`Element::glide_scroll`]) instead of jumping. Scrolling again while it is under way adds to where it is heading, so
    /// quick notches of a wheel pile up into one smooth movement. Returns whether there was room to go further, which is
    /// what decides whether the wheel is passed on to whatever this is inside.
    pub fn scroll_by_smooth(&mut self, dx: i32, dy: i32) -> bool {
        let from = self.scroll.glide.map_or((self.scroll.x as f32, self.scroll.y as f32), |g| g.target);
        let target = (
            (from.0 + dx as f32).clamp(0.0, self.scroll.max_x as f32),
            (from.1 + dy as f32).clamp(0.0, self.scroll.max_y as f32),
        );
        if target == from {
            return false;
        }
        let pos = self.scroll.glide.map_or((self.scroll.x as f32, self.scroll.y as f32), |g| g.pos);
        self.scroll.glide = Some(Glide { pos, target });
        true
    }

    /// Moves a smooth scroll along by `dt` seconds, easing so that it covers all but 2% of what is left in `duration`
    /// seconds (and settles exactly soon after). Returns whether it is still moving. Does nothing for an element that
    /// isn't scrolling smoothly.
    pub fn glide_scroll(&mut self, dt: f32, duration: f32) -> bool {
        let Some(mut glide) = self.scroll.glide else { return false };
        // Layout may have moved or limited the scroll since last frame (content shrank, stick to end), which wins.
        if (glide.pos.0.round() as i32, glide.pos.1.round() as i32) != (self.scroll.x, self.scroll.y) {
            glide.pos = (self.scroll.x as f32, self.scroll.y as f32);
        }
        glide.target = (glide.target.0.clamp(0.0, self.scroll.max_x as f32), glide.target.1.clamp(0.0, self.scroll.max_y as f32));

        let blend = if duration > 0.0 { 1.0 - (-4.0 * dt / duration).exp() } else { 1.0 };
        let step = |pos: f32, target: f32| {
            let next = pos + (target - pos) * blend;
            if (target - next).abs() < 0.5 { target } else { next }
        };
        glide.pos = (step(glide.pos.0, glide.target.0), step(glide.pos.1, glide.target.1));
        let (x, y) = (glide.pos.0.round() as i32, glide.pos.1.round() as i32);
        if (x, y) != (self.scroll.x, self.scroll.y) {
            self.scroll.x = x;
            self.scroll.y = y;
            invalidate();
        }
        let arrived = glide.pos == glide.target;
        self.scroll.glide = if arrived { None } else { Some(glide) };
        !arrived
    }

    /// Asks for this element to get keyboard focus at the next draw, as if it had been clicked.
    /// Only elements that take keyboard input can have it.
    pub fn request_focus(&mut self) {
        self.focus_requested = true;
    }

    /// Asks for this element to lose keyboard focus at the next draw, if it has it.
    pub fn request_blur(&mut self) {
        self.blur_requested = true;
    }

    /// The text of a Text element, the value of an Input, or the text of all of a Rich element's spans put together.
    /// `None` for anything else.
    pub fn text_value(&self) -> Option<Cow<'_, str>> {
        match &self.kind {
            ElementKind::Text(text) => Some(Cow::Borrowed(text)),
            ElementKind::Input(state) => Some(Cow::Borrowed(&state.value)),
            ElementKind::Rich(spans) => Some(Cow::Owned(spans.iter().map(|s| s.text.as_str()).collect())),
            _ => None,
        }
    }

    /// Replaces the text of a Text element, or the value of an Input (which moves its caret to the end and drops
    /// what it wouldn't have accepted typed). Returns false, changing nothing, for any other kind.
    /// Setting the text it already has changes nothing, so it costs nothing to do every frame.
    pub fn set_text(&mut self, text: impl Into<String>) -> bool {
        match &mut self.kind {
            ElementKind::Text(current) => {
                let text = text.into();
                if *current != text {
                    *current = text;
                    invalidate();
                }
                true
            }
            ElementKind::Input(state) => {
                if state.set_value(&text.into()) {
                    invalidate();
                }
                true
            }
            // Plain text in place of the spans, so a rich element can be set like any other.
            ElementKind::Rich(spans) => {
                let text = text.into();
                if spans.len() != 1 || spans[0] != (TextSpan { text: text.clone(), ..TextSpan::default() }) {
                    *spans = vec![TextSpan { text, ..TextSpan::default() }];
                    invalidate();
                }
                true
            }
            _ => false,
        }
    }

    /// Replaces the spans of a Rich element. Returns false, changing nothing, for any other kind. The same spans as
    /// before change nothing, so this is fine to call every frame.
    pub fn set_spans(&mut self, new_spans: Vec<TextSpan>) -> bool {
        match &mut self.kind {
            ElementKind::Rich(spans) => {
                if *spans != new_spans {
                    *spans = new_spans;
                    invalidate();
                }
                true
            }
            _ => false,
        }
    }

    /// The index of the span of a Rich element that is under the point `(x, y)` (in the same coordinates as `rect`),
    /// as of the last layout, or `None` for a point that isn't on any text, or for any other kind of element.
    pub fn span_at(&self, x: i32, y: i32) -> Option<usize> {
        self.span_hits
            .iter()
            .find(|(r, _)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
            .map(|&(_, span)| span)
    }

    pub fn rich(spans: Vec<TextSpan>) -> Element {
        Element::new(ElementKind::Rich(spans))
    }

    /// Replaces the pixels of an Image element, such as to show a new frame. Returns false, changing nothing, for
    /// any other kind. The same pixels as before change nothing. A different size lays out again like any other change.
    pub fn set_image(&mut self, image: Image) -> bool {
        match &mut self.kind {
            ElementKind::Image(current) => {
                if **current != image {
                    *current = Arc::new(image);
                    invalidate();
                }
                true
            }
            _ => false,
        }
    }

    pub fn input(kind: InputKind) -> Element {
        Element::new(ElementKind::Input(InputState::new(kind)))
    }

    /// A button, with the default look: dark, rounded, lighter under the cursor and darker while pressed, with its
    /// children centered. Any of it can be restyled afterwards.
    pub fn button(orientation: Orientation) -> Element {
        let mut el = Element::new(ElementKind::Button(orientation));
        let color = |r, g, b| Color { r, g, b, a: 1.0 };
        el.style.padding = Spacing { base: 8, x: Some(14), ..Spacing::default() };
        el.style.corner_radius = 6;
        el.style.background = color(0x3a, 0x3a, 0x3a);
        el.style.hover_background = Some(color(0x4a, 0x4a, 0x4a));
        el.style.pressed_background = Some(color(0x2b, 0x2b, 0x2b));
        el.style.align_x = Align::Center;
        el.style.align_y = Align::Center;
        el.style.gap = 6;
        el.style.transition = Transition { duration: 0.1, easing: Easing::Ease };
        el
    }

    /// A Switch: a pill that slides a knob from off to on when it is clicked (read it with [`Element::switch_on`]). It is a
    /// Stack, so every style applies: `background` is the track when off, `accent` the track when on, `foreground` the knob,
    /// and `transition` the slide. It is 44 by 24 unless it has a size.
    pub fn switch(on: bool) -> Element {
        let mut el = Element::stack(Orientation::Vertical);
        let color = |r, g, b| Color { r, g, b, a: 1.0 };
        el.style.size.x = Some(44);
        el.style.size.y = Some(24);
        el.style.background = color(0x5a, 0x5f, 0x69);
        el.style.corner_radius = 999;
        el.style.foreground = Some(Color::WHITE);
        el.style.cursor = Some(crate::style::Cursor::Pointer);
        el.style.transition = Transition { duration: 0.15, easing: Easing::Ease };
        el.widget = Widget::Switch(SwitchState { on, changed: false });
        el.knob = if on { 1.0 } else { 0.0 };
        el
    }

    /// A Select: shows the picked option, and opens to show them all when it is clicked. `options` are its children, which
    /// are Text (add more with [`Element::add_child`] and style them like anything else). Read the pick with
    /// [`Element::selected`]. Give it a `width` or it is as wide as the option showing.
    pub fn modal() -> Element {
        let mut el = Element::stack(Orientation::Vertical);
        el.style.position = crate::style::Position::Fixed;
        el.style.inset = crate::style::Insets { left: Some(0), top: Some(0), right: Some(0), bottom: Some(0), center_x: false, center_y: false };
        el.style.background = Color { r: 0, g: 0, b: 0, a: 0.6 };
        el.style.align_x = Align::Center;
        el.style.align_y = Align::Center;
        el.style.visible = false;
        el.style.transition = Transition { duration: 0.15, easing: Easing::Ease };
        el.widget = Widget::Modal(ModalState::default());
        el
    }

    /// Whether a Modal can be dismissed by clicking its scrim or pressing Escape.
    pub fn set_modal_dismiss(&mut self, dismiss: bool) -> bool {
        match &mut self.widget {
            Widget::Modal(state) => {
                state.dismiss = dismiss;
                true
            }
            _ => false,
        }
    }

    pub fn select(options: &[&str], selected: usize) -> Element {
        let mut el = Element::stack(Orientation::Vertical);
        let color = |r, g, b| Color { r, g, b, a: 1.0 };
        el.style.background = color(0x2a, 0x2f, 0x37);
        el.style.corner_radius = 6;
        el.style.padding = Spacing { base: 4, ..Spacing::default() };
        el.style.cursor = Some(crate::style::Cursor::Pointer);
        for text in options {
            el.add_child(Element::select_option(text));
        }
        el.widget = Widget::Select(SelectState { selected: selected.min(options.len().saturating_sub(1)), open: false, changed: false });
        // Only the picked option shows until it is opened.
        for (i, child) in el.children.iter_mut().enumerate() {
            child.style.visible = i == selected.min(options.len().saturating_sub(1));
        }
        el
    }

    /// One row of a Select: Text with room around it, lighter under the cursor.
    pub fn select_option(text: &str) -> Element {
        let mut el = Element::text(text);
        el.style.padding = Spacing { base: 6, x: Some(10), ..Spacing::default() };
        el.style.corner_radius = 4;
        el.style.hover_background = Some(Color { r: 0x3a, g: 0x40, b: 0x4a, a: 1.0 });
        el.style.transition = Transition { duration: 0.08, easing: Easing::Ease };
        el
    }

    /// Makes a Select show what its state says: the picked option (clamped to the options there are), or all of them while
    /// it is open. Call it after adding options to one. (A Select does this itself once it is being drawn.)
    pub fn sync_options(&mut self) {
        let count = self.children.len();
        if let Widget::Select(state) = &mut self.widget {
            state.selected = state.selected.min(count.saturating_sub(1));
            let (selected, open) = (state.selected, state.open);
            for (i, child) in self.children.iter_mut().enumerate() {
                child.style.visible = open || i == selected;
            }
        }
    }

    /// Whether a Switch is on. False for anything else.
    pub fn switch_on(&self) -> bool {
        matches!(self.widget, Widget::Switch(SwitchState { on: true, .. }))
    }

    /// Turns a Switch on or off from code (it slides there). Does nothing, returning false, for anything else.
    pub fn set_switch(&mut self, on: bool) -> bool {
        match &mut self.widget {
            Widget::Switch(state) => {
                if state.on != on {
                    state.on = on;
                    invalidate();
                }
                true
            }
            _ => false,
        }
    }

    /// Which option of a Select is picked, if this is one.
    pub fn selected(&self) -> Option<usize> {
        match self.widget {
            Widget::Select(state) => Some(state.selected),
            _ => None,
        }
    }

    /// Picks an option of a Select from code (and closes it). Returns false for anything else, or an option that isn't there.
    pub fn set_selected(&mut self, index: usize) -> bool {
        let count = self.children.len();
        match &mut self.widget {
            Widget::Select(state) if index < count => {
                if state.selected != index || state.open {
                    *state = SelectState { selected: index, open: false, changed: false };
                    for (i, child) in self.children.iter_mut().enumerate() {
                        child.style.visible = i == index;
                    }
                    invalidate();
                }
                true
            }
            _ => false,
        }
    }

    /// Whether the user just flipped this Switch or picked a different option of this Select. True for one draw.
    pub fn widget_changed(&self) -> bool {
        match self.widget {
            Widget::Switch(state) => state.changed,
            Widget::Select(state) => state.changed,
            Widget::Modal(_) | Widget::None => false,
        }
    }

    pub fn stack(orientation: Orientation) -> Element {
        Element::new(ElementKind::Stack(orientation))
    }

    /// The name of the type this element was built as, such as `"List"`, or `None` for a plain element.
    pub fn type_name(&self) -> Option<&str> {
        self.type_name.as_deref()
    }

    /// This element as the host type `T`, if it was built as `T`. A `<List>` is a `Stack`, so it can be used as one: see
    /// [`ElementType`].
    pub fn as_type<T: ElementType>(&self) -> Option<&T> {
        if self.type_name.as_deref() != Some(T::NAME) {
            return None;
        }
        // SAFETY: `T` is `#[repr(transparent)]` over exactly one `Element` (the trait's contract), so the two have the same layout, and
        // this element was built as `T`.
        Some(unsafe { &*(self as *const Element as *const T) })
    }

    /// [`Element::as_type`], mutably.
    pub fn as_type_mut<T: ElementType>(&mut self) -> Option<&mut T> {
        if self.type_name.as_deref() != Some(T::NAME) {
            return None;
        }
        // SAFETY: as for `as_type`.
        Some(unsafe { &mut *(self as *mut Element as *mut T) })
    }

    pub fn text(text: impl Into<String>) -> Element {
        Element::new(ElementKind::Text(text.into()))
    }

    pub fn image(image: Image) -> Element {
        Element::new(ElementKind::Image(Arc::new(image)))
    }

    /// Adds a child and returns a reference to it inside the tree.
    pub fn add_child(&mut self, child: Element) -> &mut Element {
        let end = self.children.len();
        self.insert_child(end, child)
    }

    /// Adds a child at `index` (or at the end, for an index past it), and returns a reference to it.
    pub fn insert_child(&mut self, index: usize, child: Element) -> &mut Element {
        invalidate();
        let mut child = Box::new(child);
        child.parent = self as *mut Element;
        // The child was built before it had its final address, so its own children point at where it used to be.
        let child_address: *mut Element = &mut *child;
        for grandchild in &mut child.children {
            grandchild.parent = child_address;
        }
        registry::register(&mut child);

        let index = index.min(self.children.len());
        self.children.insert(index, child);
        &mut self.children[index]
    }

    /// Takes the child at `index` out of the tree and returns it. Dropping it frees it and everything inside it.
    pub fn remove_child(&mut self, index: usize) -> Option<Box<Element>> {
        if index >= self.children.len() {
            return None;
        }
        invalidate();
        let mut child = self.children.remove(index);
        child.parent = std::ptr::null_mut();
        Some(child)
    }

    /// Removes every child, freeing them and everything inside them.
    pub fn clear_children(&mut self) {
        if !self.children.is_empty() {
            invalidate();
            self.children.clear();
        }
    }

    /// The first element at or below this one with the given `id`, going down in order, to change it.
    pub fn find_mut(&mut self, id: &str) -> Option<&mut Element> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| child.find_mut(id))
    }

    /// The element at or below this one with this `uid`.
    pub fn find_uid_mut(&mut self, uid: u32) -> Option<&mut Element> {
        if self.uid == uid {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| child.find_uid_mut(uid))
    }

    /// The first element at or below this one with the given `id`, going down in order.
    pub fn find(&self, id: &str) -> Option<&Element> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }
}

impl Drop for Element {
    fn drop(&mut self) {
        registry::unregister(self.uid);
    }
}

// An element's `parent` is a raw pointer only so the tree can be edited through an id (see `tree`). It is only ever
// followed by code that has the whole tree to itself, so an element can still go to another thread with its canvas.
unsafe impl Send for Element {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_loads_from_a_png_file() {
        let path = std::env::temp_dir().join(format!("pincel_test_{}.png", std::process::id()));
        let mut source = image::RgbaImage::new(3, 2);
        source.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        source.put_pixel(2, 1, image::Rgba([0, 0, 255, 128]));
        source.save(&path).unwrap();

        let loaded = Image::from_file(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).ok();

        assert_eq!((loaded.width, loaded.height), (3, 2));
        assert_eq!(&loaded.data[0..4], [255, 0, 0, 255]);
        assert_eq!(&loaded.data[(5 * 4)..(5 * 4 + 4)], [0, 0, 255, 128]);
    }

    #[test]
    fn loading_a_missing_file_reports_the_path() {
        let error = Image::from_file("definitely/not/here.png").unwrap_err();
        assert!(error.contains("definitely/not/here.png"), "{error}");
    }
}
