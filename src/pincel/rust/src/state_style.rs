//! Style rules that only apply in some states: `hover:border_width = 2`, `focus:background = #223`.
//!
//! An element's [`Style`](crate::style::Style) is what it looks like normally. On top of it an element can have any number
//! of *state styles*: a set of states (hover, active, focus) and a [`StyleDelta`], the properties to change while all of
//! those states are true. Each frame the element works out which states it is in, applies the matching deltas in order
//! of specificity (a rule that needs more states beats one that needs fewer, and a later one beats an earlier one
//! of the same), and moves toward the result with the element's `transition`.
//!
//! # Paint and layout
//!
//! Properties fall into two groups, and which group a property is in is a rule, not an accident:
//!
//! - **Paint-only** properties change what is drawn but never where anything is: `background`, `border_color`,
//!   `foreground`, `corner_radius`, and `border_width`. A border is always drawn *inside* the border box, over the
//!   padding, and **layout always uses the normal (unconditional) border width** to place the content. So a button
//!   whose border goes from 1px to 2px on hover gets a thicker frame and nothing moves.
//! - **Layout** properties change geometry, so the tree is laid out again while they change: `padding`, `margin`,
//!   `gap`, `width`, `height`, `font_size` and `font_weight`. Everything around the element can move. They are allowed
//!   because sometimes that is what you want (an item that expands when hovered), but they cost a layout, which a
//!   paint-only change does not need to change geometry for.
//!
//! Numbers and colors fade with the element's `transition`; `width` and `height` change at once (auto has nothing to
//! fade from).
//!
//! # Setting them
//!
//! [`set_style_property`] takes CSS-ish text, which is what XML attributes and scripts give. Both
//! `hover:border_width` and the older `border_width:hover` spelling mean the same thing, and names can be written
//! `border_width`, `border-width` or `borderWidth`.

use std::cell::Cell;

use crate::element::{Element, ElementKind, Orientation};
use crate::style::{Align, BoxShadow, Color, Gradient, Spacing};

/// Which states an element is in, or which a rule needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StateMask(pub u16);

impl StateMask {
    pub const NONE: StateMask = StateMask(0);
    /// The cursor is over the element (or something inside it).
    pub const HOVER: StateMask = StateMask(1);
    /// The left button is down on the element. Also written `pressed`.
    pub const ACTIVE: StateMask = StateMask(2);
    /// The element has keyboard focus.
    pub const FOCUS: StateMask = StateMask(4);
    // The next five describe the canvas, not the mouse: they are true for every element at once, and are what makes a
    // layout responsive (`compact:padding="8"`, `landscape:orientation="horizontal"`).
    /// The canvas is narrower than its `compactBelow` (600 logical pixels unless the file says otherwise): a phone.
    pub const COMPACT: StateMask = StateMask(8);
    /// Between compact and expanded: a tablet, or a small window.
    pub const MEDIUM: StateMask = StateMask(16);
    /// The canvas is at least `expandedFrom` wide (900 unless the file says otherwise): a desktop.
    pub const EXPANDED: StateMask = StateMask(32);
    /// The canvas is taller than it is wide.
    pub const PORTRAIT: StateMask = StateMask(64);
    /// The canvas is at least as wide as it is tall.
    pub const LANDSCAPE: StateMask = StateMask(128);

    pub fn contains(self, other: StateMask) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn union(self, other: StateMask) -> StateMask {
        StateMask(self.0 | other.0)
    }

    /// How many states are required, which is a rule's specificity.
    pub fn count(self) -> u32 {
        self.0.count_ones()
    }

    fn from_name(name: &str) -> Option<StateMask> {
        match name {
            "hover" => Some(StateMask::HOVER),
            "active" | "pressed" => Some(StateMask::ACTIVE),
            "focus" => Some(StateMask::FOCUS),
            "compact" => Some(StateMask::COMPACT),
            "medium" => Some(StateMask::MEDIUM),
            "expanded" => Some(StateMask::EXPANDED),
            "portrait" => Some(StateMask::PORTRAIT),
            "landscape" => Some(StateMask::LANDSCAPE),
            _ => None,
        }
    }
}

thread_local! {
    // Per thread, so canvases drawn on different threads don't see each other's size.
    static ENVIRONMENT: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

/// What the canvas being drawn right now looks like, as states every element is in. The canvas sets this at the start of
/// each frame from its logical size, so [`Element::state_mask`] includes it.
pub fn set_environment(mask: StateMask) {
    ENVIRONMENT.with(|e| e.set(mask.0));
}

pub fn environment() -> StateMask {
    StateMask(ENVIRONMENT.with(Cell::get))
}

/// The responsive states for a canvas `width` by `height` logical pixels, given where compact ends and expanded starts.
pub fn environment_for(width: i32, height: i32, compact_below: u32, expanded_from: u32) -> StateMask {
    let w = width.max(0) as u32;
    let size = if w < compact_below {
        StateMask::COMPACT
    } else if w >= expanded_from {
        StateMask::EXPANDED
    } else {
        StateMask::MEDIUM
    };
    size.union(if height > width { StateMask::PORTRAIT } else { StateMask::LANDSCAPE })
}

/// Four optional values for top, right, bottom and left.
pub type Sides = [Option<u16>; 4];

/// The properties a state style changes. `None` leaves the property as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StyleDelta {
    // Paint-only.
    pub background: Option<Color>,
    pub border_color: Option<Color>,
    pub foreground: Option<Color>,
    pub corner_radius: Option<u16>,
    pub border_width: Sides,
    // Layout.
    pub padding: Sides,
    pub margin: Sides,
    pub gap: Option<u16>,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub font_size: Option<u16>,
    pub font_weight: Option<u16>,
    // Effects: paint-only, and they fade.
    pub opacity: Option<f32>,
    pub translate_x: Option<f32>,
    pub translate_y: Option<f32>,
    pub scale: Option<f32>,
    // Discrete: these switch when the state does, rather than fading. `Some(None)` is "none" (no shadow, no gradient).
    pub box_shadow: Option<Option<BoxShadow>>,
    pub gradient: Option<Option<Gradient>>,
    pub text_align: Option<Align>,
    // Structural: these apply as soon as the states hold, not at layout, and replace the element's own value.
    pub visible: Option<bool>,
    pub orientation: Option<Orientation>,
}

impl StyleDelta {
    pub fn is_empty(&self) -> bool {
        *self == StyleDelta::default()
    }

    /// Whether it changes something that switches rather than fades (and so needs a new layout when the states change).
    pub fn has_discrete(&self) -> bool {
        self.box_shadow.is_some() || self.gradient.is_some() || self.text_align.is_some()
    }
}

/// A [`StyleDelta`] and the states it needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StateStyle {
    pub states: StateMask,
    pub delta: StyleDelta,
}

/// Where each animated number is in a [`Nums`] array.
pub const PADDING: usize = 0;
pub const MARGIN: usize = 4;
pub const BORDER: usize = 8;
pub const GAP: usize = 12;
pub const FONT_SIZE: usize = 13;
pub const FONT_WEIGHT: usize = 14;
pub const RADIUS: usize = 15;
pub const NUM_COUNT: usize = 16;

/// The numeric properties that fade: padding, margin and border as top/right/bottom/left, then gap, font size,
/// font weight and corner radius.
pub type Nums = [f32; NUM_COUNT];

/// What the properties of a style are heading for in some state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub background: Color,
    pub border_color: Color,
    pub foreground: Option<Color>,
    pub nums: Nums,
    /// `(width, height)`, 0 meaning auto.
    pub size: (u16, u16),
    /// How opaque the element is heading for, and how far it is moved right and down. See `Style::opacity`.
    pub opacity: f32,
    pub translate: (f32, f32),
    /// How many times as big the element is drawn. See `Style::scale`.
    pub scale: f32,
}

fn spacing_nums(spacing: &Spacing) -> [f32; 4] {
    spacing.resolve().map(f32::from)
}

/// The numbers of a style, as the start of resolving states for it. `font_size` and `font_weight` are what the
/// style sets, or the caller's inherited values if it doesn't.
pub fn nums_of(style: &crate::style::Style, font_size: f32, font_weight: f32) -> Nums {
    let mut nums = [0.0; NUM_COUNT];
    nums[PADDING..PADDING + 4].copy_from_slice(&spacing_nums(&style.padding));
    nums[MARGIN..MARGIN + 4].copy_from_slice(&spacing_nums(&style.margin));
    nums[BORDER..BORDER + 4].copy_from_slice(&spacing_nums(&style.border_size));
    nums[GAP] = f32::from(style.gap);
    nums[FONT_SIZE] = style.font_size.map_or(font_size, f32::from);
    nums[FONT_WEIGHT] = style.font_weight.map_or(font_weight, f32::from);
    nums[RADIUS] = f32::from(style.corner_radius);
    nums
}

fn apply_sides(nums: &mut Nums, at: usize, sides: &Sides) {
    for (i, side) in sides.iter().enumerate() {
        if let Some(value) = side {
            nums[at + i] = f32::from(*value);
        }
    }
}

/// Applies a delta to numbers and colors already holding the unconditional values.
pub fn apply_delta(target: &mut Target, delta: &StyleDelta) {
    if let Some(color) = delta.background {
        target.background = color;
    }
    if let Some(color) = delta.border_color {
        target.border_color = color;
    }
    if let Some(color) = delta.foreground {
        target.foreground = Some(color);
    }
    apply_sides(&mut target.nums, PADDING, &delta.padding);
    apply_sides(&mut target.nums, MARGIN, &delta.margin);
    apply_sides(&mut target.nums, BORDER, &delta.border_width);
    for (at, value) in [(GAP, delta.gap), (FONT_SIZE, delta.font_size), (FONT_WEIGHT, delta.font_weight), (RADIUS, delta.corner_radius)] {
        if let Some(value) = value {
            target.nums[at] = f32::from(value);
        }
    }
    if let Some(width) = delta.width {
        target.size.0 = width;
    }
    if let Some(height) = delta.height {
        target.size.1 = height;
    }
    if let Some(opacity) = delta.opacity {
        target.opacity = opacity;
    }
    if let Some(x) = delta.translate_x {
        target.translate.0 = x;
    }
    if let Some(y) = delta.translate_y {
        target.translate.1 = y;
    }
    if let Some(scale) = delta.scale {
        target.scale = scale;
    }
}

/// The rules in `styles` that apply in `state`, least specific first, so applying them in order lets the most
/// specific win.
pub fn matching(styles: &[StateStyle], state: StateMask) -> impl Iterator<Item = &StateStyle> {
    // The list is kept sorted on insert, so this is just a filter.
    styles.iter().filter(move |s| state.contains(s.states))
}

/// Finds or makes the rule for exactly `states`, keeping the list in order of specificity (stable, so rules of the
/// same specificity keep the order they were first set in).
pub fn rule_mut(styles: &mut Vec<StateStyle>, states: StateMask) -> &mut StyleDelta {
    if let Some(i) = styles.iter().position(|s| s.states == states) {
        return &mut styles[i].delta;
    }
    let at = styles.iter().position(|s| s.states.count() > states.count()).unwrap_or(styles.len());
    styles.insert(at, StateStyle { states, delta: StyleDelta::default() });
    &mut styles[at].delta
}

// ---- Setting by name -------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    Background,
    BorderColor,
    Foreground,
    CornerRadius,
    BorderWidth,
    Padding,
    Margin,
    Gap,
    Width,
    Height,
    FontSize,
    FontWeight,
    Opacity,
    TranslateX,
    TranslateY,
    Scale,
    Shadow,
    Gradient,
    TextAlign,
    Visible,
    Orientation,
    Cursor,
}

impl Property {
    fn from_name(name: &str) -> Option<Property> {
        // Case, dashes and underscores don't matter: `border_width`, `border-width` and `borderWidth` are the same.
        let normalized: String = name.chars().filter(|c| *c != '-' && *c != '_').flat_map(char::to_lowercase).collect();
        Some(match normalized.as_str() {
            "background" => Property::Background,
            "bordercolor" => Property::BorderColor,
            "foreground" | "color" => Property::Foreground,
            "cornerradius" | "borderradius" | "radius" => Property::CornerRadius,
            "borderwidth" | "bordersize" => Property::BorderWidth,
            "padding" => Property::Padding,
            "margin" => Property::Margin,
            "gap" => Property::Gap,
            "width" => Property::Width,
            "height" => Property::Height,
            "fontsize" => Property::FontSize,
            "fontweight" => Property::FontWeight,
            "opacity" => Property::Opacity,
            "translatex" => Property::TranslateX,
            "translatey" => Property::TranslateY,
            "scale" => Property::Scale,
            "shadow" | "boxshadow" => Property::Shadow,
            "gradient" => Property::Gradient,
            "textalign" => Property::TextAlign,
            "visible" => Property::Visible,
            "orientation" | "direction" => Property::Orientation,
            "cursor" => Property::Cursor,
            _ => return None,
        })
    }

    fn takes_sides(self) -> bool {
        matches!(self, Property::BorderWidth | Property::Padding | Property::Margin)
    }
}

/// A key broken into its parts: the states, the property, and a side for the properties that have four (`padding:top`).
#[derive(Debug, PartialEq)]
struct ParsedKey {
    states: StateMask,
    property: Property,
    side: Option<String>,
}

/// Parses `hover:border_width`, `border_width:hover`, `hover:focus:padding:top` and the like. The order of the parts
/// doesn't matter: whatever is a state name is a state, the first other part is the property, and one more is a side.
fn parse_key(key: &str) -> Result<ParsedKey, String> {
    let mut states = StateMask::NONE;
    let (mut property, mut side) = (None, None);
    for part in key.split(':').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if let Some(state) = StateMask::from_name(&lower) {
            states = states.union(state);
        } else if property.is_none() {
            property = Some(Property::from_name(part).ok_or_else(|| format!("unknown style property or state `{part}` in `{key}`"))?);
        } else if side.is_none() {
            side = Some(lower);
        } else {
            return Err(format!("too many parts in `{key}`"));
        }
    }
    let property = property.ok_or_else(|| format!("`{key}` has no property"))?;
    if side.is_some() && !property.takes_sides() {
        return Err(format!("`{key}`: this property has no sides to pick from"));
    }
    Ok(ParsedKey { states, property, side })
}

/// Parses `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`, `rgba(r, g, b, a)` and `transparent`.
pub fn parse_color(text: &str) -> Result<Color, String> {
    let text = text.trim();
    let bad = || format!("`{text}` isn't a color (try #rrggbb or rgba(r, g, b, a))");
    if text.eq_ignore_ascii_case("transparent") {
        return Ok(Color::TRANSPARENT);
    }
    if let Some(hex) = text.strip_prefix('#') {
        let digit = |c: char| c.to_digit(16).map(|d| d as u8).ok_or_else(bad);
        let digits = hex.chars().map(digit).collect::<Result<Vec<_>, _>>()?;
        let (r, g, b, a) = match digits.len() {
            3 | 4 => (digits[0] * 17, digits[1] * 17, digits[2] * 17, digits.get(3).map_or(255, |d| d * 17)),
            6 | 8 => {
                let byte = |i: usize| digits[i] * 16 + digits[i + 1];
                (byte(0), byte(2), byte(4), if digits.len() == 8 { byte(6) } else { 255 })
            }
            _ => return Err(bad()),
        };
        return Ok(Color { r, g, b, a: f32::from(a) / 255.0 });
    }
    let lower = text.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb(")).and_then(|rest| rest.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 3 && parts.len() != 4 {
            return Err(bad());
        }
        let channel = |s: &str| s.parse::<f32>().map(|v| v.round().clamp(0.0, 255.0) as u8).map_err(|_| bad());
        let a = parts.get(3).map_or(Ok(1.0), |s| s.parse::<f32>().map(|v| v.clamp(0.0, 1.0)).map_err(|_| bad()))?;
        return Ok(Color { r: channel(parts[0])?, g: channel(parts[1])?, b: channel(parts[2])?, a });
    }
    Err(bad())
}

/// An opacity: `0.5` or `50%`, from 0 to 1.
fn parse_opacity(text: &str) -> Result<f32, String> {
    let v = crate::markup::value::fraction(text)?;
    if (0.0..=1.0).contains(&v) { Ok(v) } else { Err(format!("`{}` has to be between 0 and 1 (or 0% and 100%)", text.trim())) }
}

/// A scale factor: `1.05`, or `105%`. Zero or less isn't one.
fn parse_scale(text: &str) -> Result<f32, String> {
    let v = crate::markup::value::fraction(text)?;
    if v > 0.0 { Ok(v) } else { Err(format!("`{}` has to be more than 0", text.trim())) }
}

/// Reads a value the way the XML attribute table does (shadows, gradients and the like have a syntax of their own there),
/// by setting it on a scratch element, and returns the style that came out.
fn parse_through_table(name: &str, value: &str) -> Result<crate::style::Style, String> {
    let mut scratch = Element::stack(crate::element::Orientation::Vertical);
    crate::markup::set_attribute_from_table(&mut scratch, name, value, std::path::Path::new("."))?;
    Ok(scratch.style)
}

/// A distance in pixels, which can be fractional and negative (a translation).
fn parse_pixels(text: &str) -> Result<f32, String> {
    crate::markup::value::number(text)
}

fn parse_length(text: &str) -> Result<u16, String> {
    let number = text.trim().trim_end_matches("px").trim();
    number.parse::<u16>().map_err(|_| format!("`{text}` isn't a length in whole pixels"))
}

/// One to four lengths the CSS way: `8` (all), `8 12` (vertical horizontal), `8 12 4` (top, horizontal, bottom) or
/// `8 12 4 2` (top right bottom left).
fn parse_sides(text: &str) -> Result<[u16; 4], String> {
    let values = text.split_whitespace().map(parse_length).collect::<Result<Vec<_>, _>>()?;
    match values.as_slice() {
        [a] => Ok([*a; 4]),
        [v, h] => Ok([*v, *h, *v, *h]),
        [t, h, b] => Ok([*t, *h, *b, *h]),
        [t, r, b, l] => Ok([*t, *r, *b, *l]),
        _ => Err(format!("`{text}` should be one to four lengths")),
    }
}

/// Which sides a side name picks.
fn side_indices(side: &str) -> Result<&'static [usize], String> {
    Ok(match side {
        "base" | "all" => &[0, 1, 2, 3],
        "x" | "horizontal" => &[1, 3],
        "y" | "vertical" => &[0, 2],
        "top" => &[0],
        "right" => &[1],
        "bottom" => &[2],
        "left" => &[3],
        _ => return Err(format!("`{side}` isn't a side (base, x, y, top, right, bottom or left)")),
    })
}

/// Sets a style property by name, from text, on `el`: the element's own style if the key names no state, or a state
/// style if it does. The value `unset` takes a property back out of a state style (or, for the element's own, back to
/// its default). On an error nothing is changed.
///
/// See the module documentation for the key syntax and what each property is.
pub fn set_style_property(el: &mut Element, key: &str, value: &str) -> Result<(), String> {
    let parsed = match parse_key(key) {
        Ok(parsed) => parsed,
        Err(error) => {
            // Everything else a layout file can say (`shadow`, `anchor:left`, `animation`, `cornerRadius:topLeft`...) is set the
            // same way, from the same table, as long as no state is involved: states only exist for the properties above.
            let has_state = key.split(':').any(|p| StateMask::from_name(&p.trim().to_ascii_lowercase()).is_some());
            if has_state {
                return Err(error);
            }
            return match crate::markup::set_attribute_from_table(el, key, value, std::path::Path::new(".")) {
                Ok(()) => Ok(()),
                // Say what the style system thought if it knew the property, and the table's reason if it didn't.
                Err(table_error) => Err(if error.starts_with("unknown style property") { table_error } else { error }),
            };
        }
    };
    let value = value.trim();
    let unset = value.eq_ignore_ascii_case("unset");
    let ParsedKey { states, property, side } = parsed;

    // Sides to write: the four, or the ones a side name picks, from one value or (without a side name) up to four.
    let sides_value = |current: [Option<u16>; 4]| -> Result<[Option<u16>; 4], String> {
        let mut sides = current;
        if unset {
            match &side {
                Some(side) => side_indices(side)?.iter().for_each(|&i| sides[i] = None),
                None => sides = [None; 4],
            }
            return Ok(sides);
        }
        match &side {
            Some(side) => {
                let length = parse_length(value)?;
                side_indices(side)?.iter().for_each(|&i| sides[i] = Some(length));
            }
            None => sides = parse_sides(value)?.map(Some),
        }
        Ok(sides)
    };

    if states == StateMask::NONE {
        return set_base(el, property, &side, value, unset, sides_value);
    }
    if property == Property::Cursor {
        return Err(format!("`{key}`: the cursor can't depend on a state (it is already the cursor over whatever is under the mouse)"));
    }

    // Everything is parsed before anything is written, so a bad value changes nothing.
    let mut delta = el.state_styles.iter().find(|s| s.states == states).map_or_else(StyleDelta::default, |s| s.delta);
    let optional_length = |unset: bool| -> Result<Option<u16>, String> { if unset { Ok(None) } else { parse_length(value).map(Some) } };
    match property {
        Property::Background => delta.background = if unset { None } else { Some(parse_color(value)?) },
        Property::BorderColor => delta.border_color = if unset { None } else { Some(parse_color(value)?) },
        Property::Foreground => delta.foreground = if unset { None } else { Some(parse_color(value)?) },
        Property::CornerRadius => delta.corner_radius = optional_length(unset)?,
        Property::Gap => delta.gap = optional_length(unset)?,
        Property::Width => delta.width = optional_length(unset)?,
        Property::Height => delta.height = optional_length(unset)?,
        Property::FontSize => delta.font_size = optional_length(unset)?,
        Property::FontWeight => delta.font_weight = optional_length(unset)?,
        Property::BorderWidth => delta.border_width = sides_value(delta.border_width)?,
        Property::Padding => delta.padding = sides_value(delta.padding)?,
        Property::Margin => delta.margin = sides_value(delta.margin)?,
        Property::Opacity => delta.opacity = if unset { None } else { Some(parse_opacity(value)?) },
        Property::TranslateX => delta.translate_x = if unset { None } else { Some(parse_pixels(value)?) },
        Property::TranslateY => delta.translate_y = if unset { None } else { Some(parse_pixels(value)?) },
        Property::Scale => delta.scale = if unset { None } else { Some(parse_scale(value)?) },
        Property::Shadow => delta.box_shadow = if unset { None } else { Some(parse_through_table("shadow", value)?.box_shadow) },
        Property::Gradient => delta.gradient = if unset { None } else { Some(parse_through_table("gradient", value)?.gradient) },
        Property::TextAlign => delta.text_align = if unset { None } else { Some(parse_through_table("textAlign", value)?.text_align.unwrap_or(Align::Start)) },
        Property::Visible => delta.visible = if unset { None } else { Some(crate::markup::value::boolean(value)?) },
        Property::Orientation => delta.orientation = if unset { None } else { Some(parse_orientation(value)?) },
        Property::Cursor => unreachable!("refused above"),
    }
    el.set_state_style(states, delta);
    Ok(())
}

fn parse_orientation(value: &str) -> Result<Orientation, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "vertical" | "column" => Ok(Orientation::Vertical),
        "horizontal" | "row" => Ok(Orientation::Horizontal),
        _ => Err(format!("`{value}` isn't an orientation (vertical or horizontal)")),
    }
}

fn set_base(
    el: &mut Element,
    property: Property,
    side: &Option<String>,
    value: &str,
    unset: bool,
    sides_value: impl Fn([Option<u16>; 4]) -> Result<[Option<u16>; 4], String>,
) -> Result<(), String> {
    use crate::dirty;
    let mut style = el.style;
    let length = || parse_length(value);
    // For a spacing, the new sides are the old resolved ones with the named side(s) replaced.
    let spacing = |old: Spacing| -> Result<Spacing, String> {
        let resolved = old.resolve();
        let new = sides_value(resolved.map(Some))?;
        let mut sides = resolved;
        for (i, s) in new.iter().enumerate() {
            sides[i] = s.unwrap_or(0); // `unset` of a side puts it back to nothing.
        }
        Ok(Spacing { base: 0, x: None, y: None, sides: Some(sides) })
    };
    let _ = side;
    match property {
        Property::Background => style.background = if unset { Color::TRANSPARENT } else { parse_color(value)? },
        Property::BorderColor => style.border_color = if unset { Color::TRANSPARENT } else { parse_color(value)? },
        Property::Foreground => style.foreground = if unset { None } else { Some(parse_color(value)?) },
        Property::CornerRadius => style.corner_radius = if unset { 0 } else { length()? },
        Property::Gap => style.gap = if unset { 0 } else { length()? },
        Property::Width => style.size.x = if unset { None } else { Some(length()?) },
        Property::Height => style.size.y = if unset { None } else { Some(length()?) },
        Property::FontSize => style.font_size = if unset { None } else { Some(length()?) },
        Property::FontWeight => style.font_weight = if unset { None } else { Some(length()?) },
        Property::BorderWidth => style.border_size = spacing(style.border_size)?,
        Property::Padding => style.padding = spacing(style.padding)?,
        Property::Margin => style.margin = spacing(style.margin)?,
        Property::Opacity => style.opacity = if unset { 1.0 } else { parse_opacity(value)? },
        Property::TranslateX => style.translate_x = if unset { 0.0 } else { parse_pixels(value)? },
        Property::TranslateY => style.translate_y = if unset { 0.0 } else { parse_pixels(value)? },
        Property::Scale => style.scale = if unset { 1.0 } else { parse_scale(value)? },
        Property::Shadow => style.box_shadow = if unset { None } else { parse_through_table("shadow", value)?.box_shadow },
        Property::Gradient => style.gradient = if unset { None } else { parse_through_table("gradient", value)?.gradient },
        Property::TextAlign => style.text_align = if unset { None } else { parse_through_table("textAlign", value)?.text_align },
        Property::Visible => style.visible = if unset { true } else { crate::markup::value::boolean(value)? },
        Property::Orientation => {
            let wanted = parse_orientation(value)?;
            if let ElementKind::Stack(o) | ElementKind::Button(o) = &mut el.kind {
                if *o != wanted {
                    *o = wanted;
                    dirty::invalidate();
                }
            }
        }
        Property::Cursor => {
            style.cursor = if unset {
                None
            } else {
                Some(crate::style::Cursor::from_name(value).ok_or_else(|| format!("`{value}` isn't a cursor (try default, pointer, text, grab, not-allowed, ew-resize...)"))?)
            }
        }
    }
    if style != el.style {
        el.style = style;
        dirty::invalidate();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::Orientation;

    fn el() -> Element {
        Element::stack(Orientation::Vertical)
    }

    #[test]
    fn both_spellings_and_any_order_mean_the_same() {
        let a = parse_key("hover:border_width").unwrap();
        for key in ["border_width:hover", "hover:borderWidth", "Hover:border-width", "BORDER_WIDTH:HOVER"] {
            assert_eq!(parse_key(key).unwrap(), a, "{key}");
        }
        let b = parse_key("padding:top:hover:focus").unwrap();
        assert_eq!(b, parse_key("hover:focus:padding:top").unwrap());
        assert_eq!(b.states, StateMask::HOVER.union(StateMask::FOCUS));
        assert_eq!(b.side.as_deref(), Some("top"));
        assert_eq!(parse_key("pressed:background").unwrap().states, StateMask::ACTIVE);
        assert_eq!(parse_key("background").unwrap().states, StateMask::NONE);
    }

    #[test]
    fn bad_keys_are_errors() {
        for key in ["", "hover", "hover:nonsense", "background:top", "padding:top:left", "x:y:z:w"] {
            assert!(parse_key(key).is_err(), "{key:?} should not parse");
        }
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("#fff").unwrap(), Color { r: 255, g: 255, b: 255, a: 1.0 });
        assert_eq!(parse_color("#0060cb").unwrap(), Color { r: 0, g: 0x60, b: 0xcb, a: 1.0 });
        assert_eq!(parse_color("#00000080").unwrap().a, 128.0 / 255.0);
        assert_eq!(parse_color("rgba(1, 2, 3, 0.5)").unwrap(), Color { r: 1, g: 2, b: 3, a: 0.5 });
        assert_eq!(parse_color("transparent").unwrap(), Color::TRANSPARENT);
        assert!(parse_color("#12").is_err() && parse_color("#ggg").is_err() && parse_color("blue").is_err());
    }

    #[test]
    fn sides_follow_css_shorthand() {
        assert_eq!(parse_sides("8").unwrap(), [8; 4]);
        assert_eq!(parse_sides("8 12").unwrap(), [8, 12, 8, 12]);
        assert_eq!(parse_sides("1 2 3").unwrap(), [1, 2, 3, 2]);
        assert_eq!(parse_sides("1px 2px 3px 4px").unwrap(), [1, 2, 3, 4]);
        assert!(parse_sides("1 2 3 4 5").is_err() && parse_sides("a").is_err());
    }

    #[test]
    fn a_state_style_is_set_merged_and_unset() {
        let mut e = el();
        set_style_property(&mut e, "hover:border_width", "2").unwrap();
        set_style_property(&mut e, "border_color:hover", "#f00").unwrap();
        assert_eq!(e.state_styles.len(), 1, "both went in the same rule");
        let delta = e.state_styles[0].delta;
        assert_eq!(delta.border_width, [Some(2); 4]);
        assert_eq!(delta.border_color, Some(Color { r: 255, g: 0, b: 0, a: 1.0 }));

        set_style_property(&mut e, "hover:border_width:top", "5").unwrap();
        assert_eq!(e.state_styles[0].delta.border_width, [Some(5), Some(2), Some(2), Some(2)]);
        set_style_property(&mut e, "hover:border_width", "unset").unwrap();
        set_style_property(&mut e, "hover:border_color", "unset").unwrap();
        assert!(e.state_styles.is_empty(), "an empty rule is dropped");
    }

    #[test]
    fn a_bad_value_changes_nothing() {
        let mut e = el();
        set_style_property(&mut e, "hover:gap", "4").unwrap();
        let before = e.state_styles.clone();
        assert!(set_style_property(&mut e, "hover:gap", "lots").is_err());
        assert!(set_style_property(&mut e, "hover:background", "nope").is_err());
        assert_eq!(e.state_styles, before);
    }

    #[test]
    fn plain_keys_set_the_normal_style() {
        let mut e = el();
        set_style_property(&mut e, "padding", "8 12").unwrap();
        set_style_property(&mut e, "padding:left", "1").unwrap();
        assert_eq!(e.style.padding.resolve(), [8, 12, 8, 1]);
        set_style_property(&mut e, "background", "#00f").unwrap();
        set_style_property(&mut e, "cornerRadius", "6").unwrap();
        set_style_property(&mut e, "width", "100").unwrap();
        assert_eq!((e.style.background.b, e.style.corner_radius, e.style.size.width()), (255, 6, 100));
        assert!(e.state_styles.is_empty());
    }

    #[test]
    fn rules_apply_least_specific_first() {
        let mut styles = Vec::new();
        rule_mut(&mut styles, StateMask::HOVER.union(StateMask::FOCUS)).gap = Some(3);
        rule_mut(&mut styles, StateMask::HOVER).gap = Some(1);
        rule_mut(&mut styles, StateMask::FOCUS).gap = Some(2);
        let order: Vec<u16> = styles.iter().map(|s| s.states.0).collect();
        assert_eq!(order, vec![1, 4, 5], "one-state rules (in the order set) before the two-state one");

        let apply = |state| {
            let mut t = Target { background: Color::WHITE, border_color: Color::WHITE, foreground: None, nums: [0.0; NUM_COUNT], size: (0, 0), opacity: 1.0, translate: (0.0, 0.0), scale: 1.0 };
            for s in matching(&styles, state) {
                apply_delta(&mut t, &s.delta);
            }
            t.nums[GAP]
        };
        assert_eq!(apply(StateMask::NONE), 0.0);
        assert_eq!(apply(StateMask::HOVER), 1.0);
        assert_eq!(apply(StateMask::FOCUS), 2.0);
        assert_eq!(apply(StateMask::HOVER.union(StateMask::FOCUS)), 3.0, "the rule needing both beats either alone");
        assert_eq!(apply(StateMask::ACTIVE), 0.0);
    }
}
