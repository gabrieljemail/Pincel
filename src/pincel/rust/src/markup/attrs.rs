//! Every attribute a layout file can set, in one table.
//!
//! The same table drives the loader (parsing and applying a value), the error messages (what is expected, and a
//! "did you mean"), the schema a visual editor reads ([`super::schema_json`]), and a test that keeps `docs/XML.md`
//! complete. To add an attribute, add a line to [`build_table`] and describe it in `docs/XML.md`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use super::value::{self, choice, Extent, Parsed};
use crate::anchor::{Anchor, Side, Target};
use crate::anim::{self, Animation, Direction, FillMode, Keyframes};
use crate::element::{Element, ElementKind, Image, Orientation};
use crate::style::{
    BoxShadow, Color, FontStyle, Gradient, ImageFilter, Overflow, PointerEvents, Position, Relative, Spacing,
    TextShadow,
};
use crate::text_input::InputKind;

/// Which kinds of element an attribute applies to, as a set of bits.
pub const STACK: u16 = 1;
pub const BUTTON: u16 = 2;
pub const TEXT: u16 = 4;
pub const IMAGE: u16 = 8;
pub const INPUT: u16 = 16;
pub const RICH: u16 = 32;
/// Set only on the `<Canvas>` element itself, which is also a stack.
pub const CANVAS: u16 = 64;
pub const SWITCH: u16 = 128;
pub const MODAL: u16 = 1024;
pub const SELECT: u16 = 256;
pub const ALL: u16 = STACK | BUTTON | TEXT | IMAGE | INPUT | RICH | SWITCH | SELECT;
const CONTAINER: u16 = STACK | BUTTON | SELECT;

/// Timing set on an element's `animation` by its own attributes, over what the keyframes came with.
#[derive(Default)]
pub struct TimingEdit {
    pub duration: Option<f32>,
    pub delay: Option<f32>,
    pub iterations: Option<f32>,
    pub direction: Option<Direction>,
    pub easing: Option<crate::style::Easing>,
    pub fill: Option<FillMode>,
}

impl TimingEdit {
    fn is_empty(&self) -> bool {
        self.duration.is_none() && self.delay.is_none() && self.iterations.is_none() && self.direction.is_none() && self.easing.is_none() && self.fill.is_none()
    }
}

/// An element having attributes set on it. Some attributes depend on others (an animation's timing on its name, a
/// dock on what it docks to), so those wait here until every attribute has been seen and [`Build::finish`] runs.
pub struct Build<'a> {
    pub el: &'a mut Element,
    pub kinds: u16,
    pub base_dir: &'a Path,
    pub animations: &'a HashMap<String, Arc<Keyframes>>,
    animation_name: Option<Option<String>>,
    timing: TimingEdit,
    dock: Option<Vec<String>>,
    dock_to: Option<Target>,
    /// Set by `whitespace="preserve"`: the loader keeps text exactly as it was written.
    pub preserve_whitespace: bool,
    /// The attributes that have been set, so the loader can tell whether the file said something.
    applied: std::collections::HashSet<&'static str>,
    /// Only the attribute table is used, not the state-style parser that backs it up. (The state-style parser calls back
    /// into the table, and this is what stops them calling each other for ever.)
    pub table_only: bool,
}

impl<'a> Build<'a> {
    pub fn new(el: &'a mut Element, kinds: u16, base_dir: &'a Path, animations: &'a HashMap<String, Arc<Keyframes>>) -> Build<'a> {
        Build { el, kinds, base_dir, animations, animation_name: None, timing: TimingEdit::default(), dock: None, dock_to: None, preserve_whitespace: false, applied: Default::default(), table_only: false }
    }

    /// Whether an attribute with this name has been set.
    pub fn applied(&self, name: &str) -> bool {
        self.applied.contains(name)
    }

    /// Settles the attributes that depend on each other. Call once, after every attribute is applied.
    pub fn finish(&mut self) -> Parsed<()> {
        if let Some(sides) = self.dock.take() {
            let target = self.dock_to.take().unwrap_or(Target::Parent);
            apply_dock(&mut self.el, &sides, &target)?;
        } else if self.dock_to.is_some() {
            return Err("`dock:to` has no effect without `dock`".to_string());
        }

        match self.animation_name.take() {
            Some(Some(name)) => {
                let keyframes = self
                    .animations
                    .get(&name)
                    .cloned()
                    .or_else(|| anim::find(&name))
                    .ok_or_else(|| format!("there is no animation named `{name}` (define it with <Animation name=\"{name}\"> in the <Canvas>)"))?;
                let mut animation = Animation::new(keyframes);
                let edit = std::mem::take(&mut self.timing);
                let timing = &mut animation.timing;
                timing.duration = edit.duration.unwrap_or(timing.duration);
                timing.delay = edit.delay.unwrap_or(timing.delay);
                timing.iterations = edit.iterations.unwrap_or(timing.iterations);
                timing.direction = edit.direction.unwrap_or(timing.direction);
                timing.easing = edit.easing.unwrap_or(timing.easing);
                timing.fill = edit.fill.unwrap_or(timing.fill);
                self.el.animation = Some(animation);
            }
            Some(None) => self.el.animation = None, // `animation="none"`.
            None if !self.timing.is_empty() => {
                return Err("`animation:duration`, `animation:delay` and the like need an `animation` to change".to_string());
            }
            None => {}
        }
        Ok(())
    }
}

type Apply = fn(&mut Build, &str) -> Parsed<()>;

/// One attribute: what it is called, what values it takes, and how to set it.
pub struct AttrDef {
    pub name: &'static str,
    /// The kind of value, for the editor: `color`, `px`, `int`, `number`, `fraction`, `bool`, `string`, `time`,
    /// `extent`, `sides`, `radii`, `shadow`, `gradient`, `text-shadow`, `transition`, `animation`, `anchor`, `target`,
    /// `dock`, `angle`, or `enum:a|b|c`.
    pub ty: String,
    pub group: &'static str,
    /// The kinds of element it applies to.
    pub kinds: u16,
    /// What it is when nothing sets it, as it would be written.
    pub default: &'static str,
    pub doc: &'static str,
    /// Applied after the others, because it depends on them (an input's `value` on its `kind`).
    pub late: bool,
    pub apply: Apply,
}

pub struct Table {
    pub defs: Vec<AttrDef>,
    by_name: HashMap<&'static str, usize>,
}

impl Table {
    pub fn get(&self, name: &str) -> Option<&AttrDef> {
        self.by_name.get(name).map(|&i| &self.defs[i])
    }

    /// The attribute a misspelling is probably meant to be, if any is close.
    pub fn suggest(&self, name: &str) -> Option<&'static str> {
        let wanted = value::word(name);
        self.defs
            .iter()
            .map(|d| (edit_distance(&value::word(d.name), &wanted), d.name))
            .filter(|(distance, _)| *distance <= 2.max(wanted.len() / 4))
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, name)| name)
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1).min(row[j] + 1).min(diagonal + usize::from(ca != cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

pub fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let defs = build_table();
        let by_name = defs.iter().enumerate().map(|(i, d)| (d.name, i)).collect();
        Table { defs, by_name }
    })
}

/// Sets one attribute on an element being built. With `check_kind`, an attribute that doesn't apply to this kind of
/// element is an error (from a theme class, it is skipped instead).
pub fn apply(build: &mut Build, name: &str, text: &str, check_kind: bool) -> Parsed<()> {
    if name.len() > 3 && name[..3].eq_ignore_ascii_case("on:") {
        return apply_trigger(build, &name[3..], text).map_err(|e| format!("`{name}`: {e}"));
    }
    let table = table();
    let Some(def) = table.get(name) else {
        // Not in the table: it may be a state (`hover:opacity`, `border_width:hover`) or another spelling the style
        // system knows (`border_width`), which it handles. Its errors are the specific ones, except "I don't know it".
        if !build.table_only {
            match crate::state_style::set_style_property(&mut *build.el, name, text) {
                Ok(()) => return Ok(()),
                Err(e) if !e.starts_with("unknown attribute") && !e.starts_with("unknown style property") && !e.contains(" has no property") => return Err(e),
                Err(_) => {}
            }
        }
        return Err(match table.suggest(name) {
            Some(near) => format!("unknown attribute `{name}` (did you mean `{near}`?)"),
            None => format!("unknown attribute `{name}`"),
        });
    };
    if def.kinds & build.kinds == 0 {
        return if check_kind { Err(format!("`{name}` doesn't apply to this element (it is for {})", kind_names(def.kinds))) } else { Ok(()) };
    }
    (def.apply)(build, text).map_err(|e| format!("`{name}`: {e}"))?;
    build.applied.insert(def.name);
    Ok(())
}

/// `on:click="toggle(#menu); play(pop)"`: what the element does when the event happens. See [`crate::trigger`].
fn apply_trigger(build: &mut Build, event: &str, text: &str) -> Parsed<()> {
    let event = crate::trigger::parse_event(event)?;
    let actions = crate::trigger::parse_actions(text)?;
    for action in &actions {
        if let crate::trigger::Action::Play { animation, .. } = action {
            let name = animation.split_whitespace().next().unwrap_or("");
            if !build.animations.contains_key(name) && crate::anim::find(name).is_none() {
                return Err(format!("there is no animation named `{name}` (define it with <Animation name=\"{name}\">)"));
            }
        }
    }
    let triggers = &mut build.el.triggers;
    match triggers.iter_mut().find(|t| t.event == event) {
        Some(existing) => existing.actions = actions,
        None => triggers.push(crate::trigger::Trigger { event, actions }),
    }
    crate::dirty::invalidate();
    Ok(())
}

pub fn kind_names(kinds: u16) -> String {
    if kinds & ALL == ALL {
        return "every element".to_string();
    }
    let names = [(STACK, "Stack"), (BUTTON, "Button"), (TEXT, "Text"), (IMAGE, "Image"), (INPUT, "Input"), (RICH, "RichText"), (SWITCH, "Switch"), (SELECT, "Select"), (MODAL, "Modal")];
    let list: Vec<&str> = names.iter().filter(|(bit, _)| kinds & bit != 0).map(|(_, n)| *n).collect();
    list.join(", ")
}

// ---- Value helpers -----------------------------------------------------------------------------

/// A color, or `none` for no color at all.
fn optional_color(text: &str) -> Parsed<Option<Color>> {
    if value::word(text) == "none" { Ok(None) } else { value::color(text).map(Some) }
}

fn px_list(text: &str) -> Parsed<Vec<u16>> {
    value::tokens(&text.replace(',', " ")).into_iter().map(value::px_u16).collect()
}

fn unit(text: &str) -> Parsed<f32> {
    let v = value::fraction(text)?;
    if (0.0..=1.0).contains(&v) { Ok(v) } else { Err(format!("`{}` has to be between 0 and 1 (or 0% and 100%)", text.trim())) }
}

const ORIENTATION: &[(&str, Orientation)] = &[("vertical", Orientation::Vertical), ("horizontal", Orientation::Horizontal)];
const OVERFLOW: &[(&str, Overflow)] = &[("visible", Overflow::Visible), ("hidden", Overflow::Hidden), ("scroll", Overflow::Scroll)];
const POSITION: &[(&str, Position)] = &[("flow", Position::Flow), ("absolute", Position::Absolute), ("fixed", Position::Fixed)];
const POINTER: &[(&str, PointerEvents)] = &[("auto", PointerEvents::Auto), ("none", PointerEvents::None)];
const FILTER: &[(&str, ImageFilter)] = &[("smooth", ImageFilter::Smooth), ("nearest", ImageFilter::Nearest)];
const FONT_STYLE: &[(&str, FontStyle)] = &[("normal", FontStyle::Normal), ("italic", FontStyle::Italic)];
const INPUT_KIND: &[(&str, InputKind)] = &[("text", InputKind::Text), ("multiline", InputKind::Multiline), ("number", InputKind::Number)];
const DIRECTION: &[(&str, Direction)] = &[
    ("normal", Direction::Normal),
    ("reverse", Direction::Reverse),
    ("alternate", Direction::Alternate),
    ("alternate-reverse", Direction::AlternateReverse),
];
const FILL: &[(&str, FillMode)] = &[("none", FillMode::None), ("forwards", FillMode::Forwards), ("backwards", FillMode::Backwards), ("both", FillMode::Both)];
const WEIGHTS: &[(&str, u16)] = &[("thin", 100), ("light", 300), ("normal", 400), ("regular", 400), ("medium", 500), ("semibold", 600), ("bold", 700), ("extrabold", 800), ("black", 900)];

fn enum_ty<T>(choices: &[(&str, T)]) -> String {
    format!("enum:{}", choices.iter().map(|(n, _)| *n).collect::<Vec<_>>().join("|"))
}

fn iterations(text: &str) -> Parsed<f32> {
    if value::word(text) == "infinite" {
        return Ok(f32::INFINITY);
    }
    let n = value::number(text)?;
    if n < 0.0 { Err(format!("`{}` can't be negative", text.trim())) } else { Ok(n) }
}

// ---- Spacing families (margin, padding, border width) ------------------------------------------

const MARGIN: u8 = 0;
const PADDING: u8 = 1;
const BORDER: u8 = 2;

fn spacing<const F: u8>(el: &mut Element) -> &mut Spacing {
    match F {
        MARGIN => &mut el.style.margin,
        PADDING => &mut el.style.padding,
        _ => &mut el.style.border_size,
    }
}

/// `padding="8"`, `"8 12"`, `"4 8 4"` or `"4 8 4 8"`: replaces all of it, however it was set before.
fn spacing_all<const F: u8>(b: &mut Build, text: &str) -> Parsed<()> {
    let values = px_list(text)?;
    *spacing::<F>(&mut b.el) = if let [one] = values[..] {
        Spacing { base: one, ..Spacing::default() }
    } else {
        Spacing { sides: Some(value::sides(&values)?), ..Spacing::default() }
    };
    Ok(())
}

fn spacing_base<const F: u8>(b: &mut Build, text: &str) -> Parsed<()> {
    spacing::<F>(&mut b.el).base = value::px_u16(text)?;
    Ok(())
}

fn spacing_x<const F: u8>(b: &mut Build, text: &str) -> Parsed<()> {
    spacing::<F>(&mut b.el).x = Some(value::px_u16(text)?);
    Ok(())
}

fn spacing_y<const F: u8>(b: &mut Build, text: &str) -> Parsed<()> {
    spacing::<F>(&mut b.el).y = Some(value::px_u16(text)?);
    Ok(())
}

/// One side, `SIDE` being 0 for top, 1 right, 2 bottom and 3 left. The sides it leaves alone keep what they resolve to.
fn spacing_side<const F: u8, const SIDE: usize>(b: &mut Build, text: &str) -> Parsed<()> {
    let amount = value::px_u16(text)?;
    let spacing = spacing::<F>(&mut b.el);
    let mut sides = spacing.resolve();
    sides[SIDE] = amount;
    spacing.sides = Some(sides);
    Ok(())
}

// ---- Corner radii ------------------------------------------------------------------------------

fn radius_all(b: &mut Build, text: &str) -> Parsed<()> {
    let values = px_list(text)?;
    let style = &mut b.el.style;
    if let [one] = values[..] {
        style.corner_radius = one;
        style.corner_radii = [None; 4];
    } else {
        // Four corners, in CSS's order: top-left, top-right, bottom-right, bottom-left. Two values are the diagonals.
        let corners = match values[..] {
            [a, b] => [a, b, a, b],
            [a, b, c] => [a, b, c, b],
            [a, b, c, d] => [a, b, c, d],
            _ => return Err("expected one to four values (top-left top-right bottom-right bottom-left)".to_string()),
        };
        style.corner_radii = corners.map(Some);
    }
    Ok(())
}

fn radius_corners<const MASK: u8>(b: &mut Build, text: &str) -> Parsed<()> {
    let radius = value::px_u16(text)?;
    for (i, corner) in b.el.style.corner_radii.iter_mut().enumerate() {
        if MASK & (1 << i) != 0 {
            *corner = Some(radius);
        }
    }
    Ok(())
}

// ---- Shadows and gradients ---------------------------------------------------------------------

const DEFAULT_SHADOW_COLOR: Color = Color { r: 0, g: 0, b: 0, a: 0.35 };

fn shadow_mut(el: &mut Element) -> &mut BoxShadow {
    el.style.box_shadow.get_or_insert(BoxShadow { offset_x: 0, offset_y: 0, blur: 0, spread: 0, color: DEFAULT_SHADOW_COLOR })
}

/// `shadow="x y blur spread color"`; spread and color are optional, and `none` takes the shadow away.
fn shadow_all(b: &mut Build, text: &str) -> Parsed<()> {
    if value::word(text) == "none" {
        b.el.style.box_shadow = None;
        return Ok(());
    }
    let mut parts = value::tokens(text);
    let color = match parts.last() {
        Some(last) if value::number(last).is_err() => {
            let c = value::color(last)?;
            parts.pop();
            c
        }
        _ => DEFAULT_SHADOW_COLOR,
    };
    if parts.len() < 2 || parts.len() > 4 {
        return Err("expected `x y blur spread color` (blur, spread and color are optional), like `0 4 12 #00000066`".to_string());
    }
    let int_at = |i: usize, min: i64, max: i64| parts.get(i).map_or(Ok(0), |p| value::int(p, min, max));
    b.el.style.box_shadow = Some(BoxShadow {
        offset_x: int_at(0, -2000, 2000)? as i32,
        offset_y: int_at(1, -2000, 2000)? as i32,
        blur: int_at(2, 0, 500)? as u16,
        spread: int_at(3, -500, 500)? as i16,
        color,
    });
    Ok(())
}

fn gradient_mut(el: &mut Element) -> &mut Gradient {
    el.style.gradient.get_or_insert(Gradient { from: Color::TRANSPARENT, to: Color::TRANSPARENT, angle: 180.0 })
}

fn angle(text: &str) -> Parsed<f32> {
    let t = text.trim();
    value::number(t.strip_suffix("deg").unwrap_or(t)).map_err(|_| format!("`{t}` isn't an angle (like `90` or `45deg`)"))
}

/// `gradient="from to angle"`, the angle being optional (180, top to bottom, by default); `none` removes it.
fn gradient_all(b: &mut Build, text: &str) -> Parsed<()> {
    if value::word(text) == "none" {
        b.el.style.gradient = None;
        return Ok(());
    }
    let parts = value::tokens(text);
    if parts.len() < 2 || parts.len() > 3 {
        return Err("expected `from to angle` (the angle is optional), like `#ff8800 #ff0044 90`".to_string());
    }
    b.el.style.gradient = Some(Gradient {
        from: value::color(parts[0])?,
        to: value::color(parts[1])?,
        angle: parts.get(2).map_or(Ok(180.0), |a| angle(a))?,
    });
    Ok(())
}

// ---- Anchors -----------------------------------------------------------------------------------

const SIDE_WORDS: &[&str] = &["left", "right", "top", "bottom", "centerx", "centery", "start", "end", "center"];

/// `parent`, `screen` or `@id`, optionally followed by `.left`, `.right`, `.top`, `.bottom`, `.centerX` or `.centerY`
/// (or `.start`, `.end`, `.center`) to say which edge of it.
fn parse_target(text: &str) -> Parsed<(Target, Option<String>)> {
    let t = text.trim();
    let (name, edge) = match t.rsplit_once('.') {
        Some((name, edge)) if SIDE_WORDS.contains(&value::word(edge).as_str()) => (name, Some(value::word(edge))),
        _ => (t, None),
    };
    let target = match name {
        "parent" => Target::Parent,
        "screen" => Target::Screen,
        _ => match name.strip_prefix('@') {
            Some(id) if !id.is_empty() && !id.contains(char::is_whitespace) => Target::Sibling(id.to_string()),
            _ => return Err(format!("`{t}` isn't something to attach to (use `parent`, `screen` or `@id`, then optionally `.left`, `.right`, `.top`, `.bottom`, `.centerX` or `.centerY`)")),
        },
    };
    Ok((target, edge))
}

/// Which side an edge word means on an axis.
fn side_of(word: &str, x_axis: bool) -> Parsed<Side> {
    let (low, high, middle) = if x_axis { ("left", "right", "centerx") } else { ("top", "bottom", "centery") };
    match word {
        w if w == low || w == "start" => Ok(Side::Start),
        w if w == high || w == "end" => Ok(Side::End),
        w if w == middle || w == "center" => Ok(Side::Center),
        w => Err(format!("`.{w}` is on the other axis (this one takes `.{low}`, `.{high}` or `.{}`)", if x_axis { "centerX" } else { "centerY" })),
    }
}

/// Anchors one edge (`which`) of the element, to the same edge of the target unless an edge is named.
fn anchor_edge(b: &mut Build, text: &str, x_axis: bool, which: Side) -> Parsed<()> {
    let axis = if x_axis { &mut b.el.anchors.x } else { &mut b.el.anchors.y };
    if value::word(text) == "none" {
        match which {
            Side::Start => axis.start = None,
            Side::End => axis.end = None,
            Side::Center => axis.center = None,
        }
        return Ok(());
    }
    let (target, edge) = parse_target(text)?;
    let side = match edge {
        Some(word) => side_of(&word, x_axis)?,
        None => which,
    };
    match which {
        Side::Start => axis.start = Some(Anchor { target, side }),
        Side::End => axis.end = Some(Anchor { target, side }),
        Side::Center if side == Side::Center => axis.center = Some(target),
        Side::Center => return Err("a center anchor has to be on the target's center (`.centerX`/`.centerY`), or name no edge".to_string()),
    }
    Ok(())
}

/// Attaches an edge to the far or near side of a target, as `below` and `rightOf` do. `sides` is for x, then y.
fn attach_beside(b: &mut Build, text: &str, x_axis: bool, edge: Side, target_side: Side) -> Parsed<()> {
    let (target, named) = parse_target(text)?;
    if named.is_some() {
        return Err("name just the target (`@id`, `parent` or `screen`); which edge is already decided".to_string());
    }
    let axis = if x_axis { &mut b.el.anchors.x } else { &mut b.el.anchors.y };
    let anchor = Some(Anchor { target, side: target_side });
    match edge {
        Side::Start => axis.start = anchor,
        _ => axis.end = anchor,
    }
    Ok(())
}

fn anchor_bias(b: &mut Build, text: &str, x_axis: bool) -> Parsed<()> {
    let bias = unit(text)?;
    if x_axis { b.el.anchors.x.bias = Some(bias) } else { b.el.anchors.y.bias = Some(bias) }
    Ok(())
}

/// `anchor="parent"`: all four edges against the same four edges of the target, so the element fills it.
fn anchor_fill(b: &mut Build, text: &str) -> Parsed<()> {
    let (target, edge) = parse_target(text)?;
    if edge.is_some() {
        return Err("name just the target (`@id`, `parent` or `screen`); to pick edges use `anchor:left` and the others".to_string());
    }
    for (axis, _) in [(&mut b.el.anchors.x, true), (&mut b.el.anchors.y, false)] {
        axis.start = Some(Anchor { target: target.clone(), side: Side::Start });
        axis.end = Some(Anchor { target: target.clone(), side: Side::End });
    }
    Ok(())
}

fn dock(b: &mut Build, text: &str) -> Parsed<()> {
    let words: Vec<String> = text.split_whitespace().map(value::word).collect();
    const KNOWN: &[&str] = &["left", "right", "top", "bottom", "centerx", "centery", "center", "horizontal", "vertical", "fill"];
    if let Some(bad) = words.iter().find(|w| !KNOWN.contains(&w.as_str())) {
        return Err(format!("`{bad}` isn't a side to dock to (use left, right, top, bottom, centerX, centerY, center, horizontal, vertical or fill)"));
    }
    if words.is_empty() {
        return Err("expected one or more of left, right, top, bottom, centerX, centerY, center, horizontal, vertical, fill".to_string());
    }
    b.dock = Some(words);
    Ok(())
}

fn apply_dock(el: &mut Element, words: &[String], target: &Target) -> Parsed<()> {
    let edge = |side: Side| Some(Anchor { target: target.clone(), side });
    for word in words {
        match word.as_str() {
            "left" => el.anchors.x.start = edge(Side::Start),
            "right" => el.anchors.x.end = edge(Side::End),
            "top" => el.anchors.y.start = edge(Side::Start),
            "bottom" => el.anchors.y.end = edge(Side::End),
            "centerx" => el.anchors.x.center = Some(target.clone()),
            "centery" => el.anchors.y.center = Some(target.clone()),
            "center" => {
                el.anchors.x.center = Some(target.clone());
                el.anchors.y.center = Some(target.clone());
            }
            "horizontal" => {
                el.anchors.x.start = edge(Side::Start);
                el.anchors.x.end = edge(Side::End);
            }
            "vertical" => {
                el.anchors.y.start = edge(Side::Start);
                el.anchors.y.end = edge(Side::End);
            }
            _ => {
                el.anchors.x.start = edge(Side::Start);
                el.anchors.x.end = edge(Side::End);
                el.anchors.y.start = edge(Side::Start);
                el.anchors.y.end = edge(Side::End);
            }
        }
    }
    Ok(())
}

// ---- Insets ------------------------------------------------------------------------------------

fn inset_all(b: &mut Build, text: &str) -> Parsed<()> {
    if value::word(text) == "none" {
        let (cx, cy) = (b.el.style.inset.center_x, b.el.style.inset.center_y);
        b.el.style.inset = crate::style::Insets { center_x: cx, center_y: cy, ..Default::default() };
        return Ok(());
    }
    let values: Vec<i32> = value::tokens(&text.replace(',', " ")).into_iter().map(|t| value::int(t, -100_000, 100_000).map(|v| v as i32)).collect::<Parsed<_>>()?;
    let [top, right, bottom, left] = value::sides(&values)?;
    let inset = &mut b.el.style.inset;
    (inset.top, inset.right, inset.bottom, inset.left) = (Some(top), Some(right), Some(bottom), Some(left));
    Ok(())
}

fn inset_side<const SIDE: usize>(b: &mut Build, text: &str) -> Parsed<()> {
    let amount = if value::word(text) == "none" { None } else { Some(value::int(text, -100_000, 100_000)? as i32) };
    let inset = &mut b.el.style.inset;
    match SIDE {
        0 => inset.top = amount,
        1 => inset.right = amount,
        2 => inset.bottom = amount,
        _ => inset.left = amount,
    }
    Ok(())
}

// ---- Transitions and animations ----------------------------------------------------------------

fn transition_all(b: &mut Build, text: &str) -> Parsed<()> {
    let mut transition = b.el.style.transition;
    if value::word(text) == "none" {
        transition.duration = 0.0;
        b.el.style.transition = transition;
        return Ok(());
    }
    let mut got_time = false;
    transition.easing = crate::style::Easing::Ease;
    for part in value::tokens(text) {
        if let Ok(easing) = value::easing(part) {
            transition.easing = easing;
        } else if !got_time {
            transition.duration = value::seconds(part)?;
            got_time = true;
        } else {
            return Err(format!("`{part}` isn't expected here (use a time like `0.2s`, and optionally an easing like `ease-out`)"));
        }
    }
    if !got_time {
        return Err("expected a duration, like `0.2s`".to_string());
    }
    b.el.style.transition = transition;
    Ok(())
}

/// `animation="name 1s ease-out 0.5s infinite alternate both"`: the name first, then in any order a time (the first is
/// the duration and the second the delay), an easing, a count or `infinite`, a direction and a fill mode.
fn animation_all(b: &mut Build, text: &str) -> Parsed<()> {
    let parts = value::tokens(text);
    let Some((&name, rest)) = parts.split_first() else { return Err("expected an animation name".to_string()) };
    if value::word(name) == "none" {
        b.animation_name = Some(None);
        return Ok(());
    }
    let mut edit = TimingEdit::default();
    for part in rest {
        let has_unit = part.ends_with('s');
        if let Ok(easing) = value::easing(part) {
            edit.easing = Some(easing);
        } else if let Ok(direction) = choice(part, DIRECTION) {
            edit.direction = Some(direction);
        } else if let Ok(fill) = choice(part, FILL) {
            edit.fill = Some(fill);
        } else if value::word(part) == "infinite" {
            edit.iterations = Some(f32::INFINITY);
        } else if has_unit {
            let time = value::seconds(part)?;
            if edit.duration.is_none() {
                edit.duration = Some(time);
            } else if edit.delay.is_none() {
                edit.delay = Some(time);
            } else {
                return Err(format!("`{part}`: a third time isn't expected"));
            }
        } else if let Ok(count) = iterations(part) {
            edit.iterations = Some(count);
        } else {
            return Err(format!("`{part}` isn't a time, easing, count, direction or fill mode"));
        }
    }
    b.animation_name = Some(Some(name.to_string()));
    b.timing = edit;
    Ok(())
}

// ---- The table ---------------------------------------------------------------------------------

macro_rules! def {
    ($list:expr, $name:expr, $ty:expr, $group:expr, $kinds:expr, $default:expr, $doc:expr, $apply:expr) => {
        $list.push(AttrDef { name: $name, ty: $ty.to_string(), group: $group, kinds: $kinds, default: $default, doc: $doc, late: false, apply: $apply })
    };
}

macro_rules! spacing_family {
    ($list:expr, $f:ident, $name:literal, $group:expr, $what:literal) => {
        def!($list, $name, "sides", $group, ALL, "0", concat!($what, " in pixels: one value for every side, two for vertical and horizontal, or four for top, right, bottom and left, as in CSS. Replaces anything set by the parts below."), spacing_all::<$f>);
        def!($list, concat!($name, ":base"), "px", $group, ALL, "0", concat!("The ", $what, " on every side that nothing more specific sets."), spacing_base::<$f>);
        def!($list, concat!($name, ":x"), "px", $group, ALL, "", concat!("The ", $what, " on the left and right."), spacing_x::<$f>);
        def!($list, concat!($name, ":y"), "px", $group, ALL, "", concat!("The ", $what, " on the top and bottom."), spacing_y::<$f>);
        def!($list, concat!($name, ":top"), "px", $group, ALL, "", concat!("The ", $what, " on the top."), spacing_side::<$f, 0>);
        def!($list, concat!($name, ":right"), "px", $group, ALL, "", concat!("The ", $what, " on the right."), spacing_side::<$f, 1>);
        def!($list, concat!($name, ":bottom"), "px", $group, ALL, "", concat!("The ", $what, " on the bottom."), spacing_side::<$f, 2>);
        def!($list, concat!($name, ":left"), "px", $group, ALL, "", concat!("The ", $what, " on the left."), spacing_side::<$f, 3>);
    };
}

fn build_table() -> Vec<AttrDef> {
    let mut t: Vec<AttrDef> = Vec::new();
    let t = &mut t;

    // Identity.
    def!(t, "id", "string", "Identity", ALL, "", "A name for the element, which `Canvas::Find` and anchors (`@id`) use. It shouldn't contain spaces.", |b, v| {
        let id = v.trim();
        if id.is_empty() || id.contains(char::is_whitespace) {
            return Err("an id can't be empty or contain spaces".to_string());
        }
        b.el.id = id.to_string();
        Ok(())
    });
    def!(t, "classes", "string", "Identity", ALL, "", "Space-separated names of `<Class>` rules in the `<Theme>` to take styles from. Later classes win over earlier ones, and the element's own attributes win over all of them.", |b, v| {
        b.el.classes = v.split_whitespace().collect::<Vec<_>>().join(" ");
        Ok(())
    });
    def!(t, "visible", "bool", "Identity", ALL, "true", "Whether the element is shown at all. A hidden one takes no room, draws nothing and gets no input, and its animation starts over when it is shown again.", |b, v| {
        b.el.style.visible = value::boolean(v)?;
        Ok(())
    });

    // Content.
    def!(t, "text", "string", "Content", TEXT, "", "The text, as an alternative to writing it between the tags.", |b, v| {
        b.el.kind = ElementKind::Text(v.to_string());
        Ok(())
    });
    def!(t, "whitespace", "enum:collapse|preserve", "Content", TEXT | RICH, "collapse", "`collapse` turns every run of spaces and line breaks in the text into one space, as HTML does. `preserve` keeps the text exactly as written.", |b, v| {
        b.preserve_whitespace = choice(v, &[("collapse", false), ("preserve", true)])?;
        Ok(())
    });
    def!(t, "src", "string", "Content", IMAGE, "", "The path of a PNG or JPEG file, relative to the layout file. In a browser it is the URL the page fetches (any format the browser shows), relative to the layout.", |b, v| {
        // An image the host registered by this name (a browser's fetched files) wins over a file.
        if let Some(image) = crate::element::registered_image(v.trim()) {
            b.el.kind = ElementKind::Image(image);
            return Ok(());
        }
        let path = b.base_dir.join(v.trim());
        let image = Image::from_file(&path.to_string_lossy())?;
        b.el.kind = ElementKind::Image(Arc::new(image));
        Ok(())
    });
    def!(t, "imageFilter", enum_ty(FILTER), "Content", IMAGE, "smooth", "How the image is sampled when it isn't drawn at its own size: `smooth` for photos, `nearest` to keep pixel art crisp.", |b, v| {
        b.el.style.image_filter = choice(v, FILTER)?;
        Ok(())
    });
    def!(t, "kind", enum_ty(INPUT_KIND), "Content", INPUT, "text", "What the input takes: one line, several lines, or a number.", |b, v| {
        let kind = choice(v, INPUT_KIND)?;
        if let ElementKind::Input(state) = &mut b.el.kind {
            state.kind = kind;
        }
        Ok(())
    });
    def!(t, "placeholder", "string", "Content", INPUT, "", "Dimmed text shown while the input is empty.", |b, v| {
        if let ElementKind::Input(state) = &mut b.el.kind {
            state.placeholder = v.to_string();
        }
        Ok(())
    });
    def!(t, "maxLength", "int", "Content", INPUT, "0", "The most characters the input takes; 0 means no limit.", |b, v| {
        let max = value::int(v, 0, i64::from(u32::MAX))? as usize;
        if let ElementKind::Input(state) = &mut b.el.kind {
            state.max_chars = (max > 0).then_some(max);
        }
        Ok(())
    });
    def!(t, "wrap", "bool", "Content", INPUT, "false", "Whether a line too long for the input is wrapped onto more rows instead of scrolling sideways.", |b, v| {
        let wrap = value::boolean(v)?;
        if let ElementKind::Input(state) = &mut b.el.kind {
            state.wrap = wrap;
        }
        Ok(())
    });
    def!(t, "wrapMarker", "string", "Content", INPUT, "", "Dimmed text drawn at the start of each row that carries on from the one above, such as `↳`.", |b, v| {
        if let ElementKind::Input(state) = &mut b.el.kind {
            state.wrap_marker = v.to_string();
        }
        Ok(())
    });
    def!(t, "selectionColor", "color", "Content", INPUT, "#3390ff73", "The color behind selected text.", |b, v| {
        b.el.style.selection_color = value::color(v)?;
        Ok(())
    });
    t.push(AttrDef {
        name: "value",
        ty: "string".to_string(),
        group: "Content",
        kinds: INPUT,
        default: "",
        doc: "What the input starts out containing. Text it wouldn't accept for its `kind` is dropped.",
        late: true,
        apply: |b, v| {
            if let ElementKind::Input(state) = &mut b.el.kind {
                state.set_value(v);
            }
            Ok(())
        },
    });

    def!(t, "on", "bool", "Content", SWITCH, "false", "Whether the switch starts out on. Clicking it flips it, and the program reads it with `Element::SwitchOn()`.", |b, v| {
        let on = value::boolean(v)?;
        b.el.set_switch(on);
        b.el.knob = if on { 1.0 } else { 0.0 };
        Ok(())
    });
    def!(t, "selected", "int", "Content", SELECT, "0", "Which option (counting from 0) is picked to start with. Clicking the select opens it, and clicking an option picks it.", |b, v| {
        let i = value::int(v, 0, 100_000)? as usize;
        match &mut b.el.widget {
            crate::element::Widget::Select(state) => state.selected = i,
            _ => return Err("this isn't a select".to_string()),
        }
        if !b.el.children.is_empty() {
            b.el.sync_options();
        }
        Ok(())
    });
    def!(t, "dismiss", "bool", "Interaction", MODAL, "true", "Whether clicking the scrim (the dim area around the content) or pressing Escape closes the modal. Turn it off for a dialog that has to be answered.", |b, v| {
        b.el.set_modal_dismiss(value::boolean(v)?);
        Ok(())
    });
    def!(t, "open", "bool", "Content", MODAL, "false", "Whether the modal starts out shown. Open and close it from a trigger (`on:click=\"open(#id)\"`, `close(#id)`), or code; it shows its content centered over a scrim, which is its `background`.", |b, v| {
        b.el.style.visible = value::boolean(v)?;
        Ok(())
    });
    def!(t, "accent", "color", "Colors", SWITCH, "#3b82f6", "The color of a switch's track while it is on. The `background` is the track while it is off, and the `foreground` is the knob.", |b, v| {
        b.el.style.accent = value::color(v)?;
        Ok(())
    });

    // Layout.
    def!(t, "orientation", enum_ty(ORIENTATION), "Layout", CONTAINER, "vertical", "Which way a Stack or Button puts its children: one under the other, or side by side.", |b, v| {
        let wanted = choice(v, ORIENTATION)?;
        if let ElementKind::Stack(o) | ElementKind::Button(o) = &mut b.el.kind {
            *o = wanted;
        }
        Ok(())
    });
    def!(t, "gap", "px", "Layout", CONTAINER, "0", "The space between the children of a stack, in pixels.", |b, v| {
        b.el.style.gap = value::px_u16(v)?;
        Ok(())
    });
    def!(t, "alignItems", "enum:start|center|end", "Layout", CONTAINER, "start", "Where a stack puts its children in the room left over, on both axes (see `alignItems:x` and `alignItems:y`).", |b, v| {
        let align = value::align(v, None)?;
        (b.el.style.align_x, b.el.style.align_y) = (align, align);
        Ok(())
    });
    def!(t, "alignItems:x", "enum:left|center|right", "Layout", CONTAINER, "start", "Where a stack puts its children horizontally: `start` (or `left`), `center` or `end` (or `right`).", |b, v| {
        b.el.style.align_x = value::align(v, Some(true))?;
        Ok(())
    });
    def!(t, "alignItems:y", "enum:top|center|bottom", "Layout", CONTAINER, "start", "Where a stack puts its children vertically: `start` (or `top`), `center` or `end` (or `bottom`).", |b, v| {
        b.el.style.align_y = value::align(v, Some(false))?;
        Ok(())
    });
    def!(t, "alignSelf", "enum:auto|start|center|end", "Layout", ALL, "auto", "Where this element goes across its parent stack, in place of the stack's `alignItems`. `auto` goes with the stack.", |b, v| {
        b.el.style.align_self = if value::word(v) == "auto" { None } else { Some(value::align(v, None)?) };
        Ok(())
    });
    def!(t, "overflow", enum_ty(OVERFLOW), "Layout", CONTAINER, "visible", "What happens to children that don't fit: `visible` draws them outside, `hidden` cuts them off, `scroll` cuts them off and lets the mouse wheel scroll them into view (the element needs a size on that axis).", |b, v| {
        b.el.style.overflow = choice(v, OVERFLOW)?;
        Ok(())
    });
    def!(t, "stickToEnd", "bool", "Layout", CONTAINER, "false", "For a scrolling element: stay scrolled to the end as content is added, as a chat log does.", |b, v| {
        b.el.style.stick_to_end = value::boolean(v)?;
        Ok(())
    });

    // Size.
    def!(t, "width", "extent", "Size", ALL, "auto", "The width of the border box: a number of pixels, a percentage of the room in the parent (after this element's margin), `fill` for all of it (or a share of what is left, along a horizontal stack), or `auto` to fit the content.", |b, v| {
        let (px, relative) = match value::extent(v)? {
            Extent::Auto => (0, Relative::None),
            Extent::Px(px) => (px, Relative::None),
            Extent::Percent(p) => (0, Relative::Percent(p)),
            Extent::Fill => (0, Relative::Fill),
        };
        b.el.style.size.x = Some(px);
        b.el.style.relative_width = relative;
        Ok(())
    });
    def!(t, "height", "extent", "Size", ALL, "auto", "The height of the border box: a number of pixels, a percentage of the parent's height (which needs a parent with a height of its own), `fill` for all of it (or a share of what is left, along a vertical stack), or `auto` to fit the content.", |b, v| {
        let (px, relative) = match value::extent(v)? {
            Extent::Auto => (0, Relative::None),
            Extent::Px(px) => (px, Relative::None),
            Extent::Percent(p) => (0, Relative::Percent(p)),
            Extent::Fill => (0, Relative::Fill),
        };
        b.el.style.size.y = Some(px);
        b.el.style.relative_height = relative;
        Ok(())
    });
    def!(t, "minWidth", "px", "Size", ALL, "0", "The least width the border box may have.", |b, v| {
        b.el.style.min_width = value::px_u16(v)?;
        Ok(())
    });
    def!(t, "maxWidth", "px", "Size", ALL, "0", "The most width the border box may have; 0 means no limit. Text wraps at it.", |b, v| {
        b.el.style.max_width = value::px_u16(v)?;
        Ok(())
    });
    def!(t, "minHeight", "px", "Size", ALL, "0", "The least height the border box may have.", |b, v| {
        b.el.style.min_height = value::px_u16(v)?;
        Ok(())
    });
    def!(t, "maxHeight", "px", "Size", ALL, "0", "The most height the border box may have; 0 means no limit.", |b, v| {
        b.el.style.max_height = value::px_u16(v)?;
        Ok(())
    });
    def!(t, "weight", "number", "Size", ALL, "0", "How the room a stack has left over along its length is shared: an element with a weight grows by its share, in proportion to the weights. 0 keeps the content's size.", |b, v| {
        let weight = value::number(v)?;
        if weight < 0.0 {
            return Err("can't be negative".to_string());
        }
        b.el.style.weight = weight;
        Ok(())
    });

    // Spacing.
    spacing_family!(t, MARGIN, "margin", "Spacing", "margin (the space outside the border)");
    spacing_family!(t, PADDING, "padding", "Spacing", "padding (the space between the border and the content)");
    spacing_family!(t, BORDER, "borderWidth", "Border", "border width");
    def!(t, "borderColor", "color", "Border", ALL, "#000000", "The color of the border.", |b, v| {
        b.el.style.border_color = value::color(v)?;
        Ok(())
    });

    // Colors.
    def!(t, "background", "color", "Colors", ALL, "transparent", "The color behind the element; on `<Canvas>` it is the color of the whole canvas.", |b, v| {
        b.el.style.background = value::color(v)?;
        Ok(())
    });
    def!(t, "background:hover", "color", "Colors", ALL, "", "What the background is while the cursor is over the element. `none` turns it off. It fades if the element has a `transition`.", |b, v| {
        b.el.style.hover_background = optional_color(v)?;
        Ok(())
    });
    def!(t, "background:pressed", "color", "Colors", ALL, "", "What the background is while the left button is down on the element (it takes the hover color if there is none). `none` turns it off.", |b, v| {
        b.el.style.pressed_background = optional_color(v)?;
        Ok(())
    });
    def!(t, "gradient", "gradient", "Colors", ALL, "", "A two-color gradient in place of the background: `from to angle`, the angle (CSS's: 0 runs up, 90 to the right, 180 down) being optional. `none` removes it.", gradient_all);
    def!(t, "gradient:from", "color", "Colors", ALL, "", "The color the gradient starts with.", |b, v| {
        gradient_mut(&mut b.el).from = value::color(v)?;
        Ok(())
    });
    def!(t, "gradient:to", "color", "Colors", ALL, "", "The color the gradient ends with.", |b, v| {
        gradient_mut(&mut b.el).to = value::color(v)?;
        Ok(())
    });
    def!(t, "gradient:angle", "angle", "Colors", ALL, "180", "The direction of the gradient in degrees: 0 runs up, 90 to the right, 180 down, 270 to the left.", |b, v| {
        gradient_mut(&mut b.el).angle = angle(v)?;
        Ok(())
    });

    // Shape.
    def!(t, "cornerRadius", "radii", "Shape", ALL, "0", "How round the corners are, in pixels: one value, or two (top-left and bottom-right, then the others), or four (top-left, top-right, bottom-right, bottom-left). Radii that don't fit are scaled down together, so a big one makes a pill or a circle.", radius_all);
    def!(t, "cornerRadius:topLeft", "px", "Shape", ALL, "", "The radius of the top-left corner.", radius_corners::<0b0001>);
    def!(t, "cornerRadius:topRight", "px", "Shape", ALL, "", "The radius of the top-right corner.", radius_corners::<0b0010>);
    def!(t, "cornerRadius:bottomRight", "px", "Shape", ALL, "", "The radius of the bottom-right corner.", radius_corners::<0b0100>);
    def!(t, "cornerRadius:bottomLeft", "px", "Shape", ALL, "", "The radius of the bottom-left corner.", radius_corners::<0b1000>);
    def!(t, "cornerRadius:top", "px", "Shape", ALL, "", "The radius of both top corners.", radius_corners::<0b0011>);
    def!(t, "cornerRadius:bottom", "px", "Shape", ALL, "", "The radius of both bottom corners.", radius_corners::<0b1100>);
    def!(t, "cornerRadius:left", "px", "Shape", ALL, "", "The radius of both left corners.", radius_corners::<0b1001>);
    def!(t, "cornerRadius:right", "px", "Shape", ALL, "", "The radius of both right corners.", radius_corners::<0b0110>);

    // Effects.
    def!(t, "opacity", "fraction", "Effects", ALL, "1", "How see-through the element and everything in it is: 1 (or 100%) is as drawn, 0 is invisible. It fades with `transition`. An invisible element still takes room and gets input.", |b, v| {
        b.el.style.opacity = unit(v)?;
        Ok(())
    });
    def!(t, "translateX", "number", "Effects", ALL, "0", "Moves the element and what is in it this many pixels to the right when it is drawn, without changing the room it takes. It moves with `transition`.", |b, v| {
        b.el.style.translate_x = value::number(v)?;
        Ok(())
    });
    def!(t, "translateY", "number", "Effects", ALL, "0", "Moves the element and what is in it this many pixels down when it is drawn, without changing the room it takes. It moves with `transition`.", |b, v| {
        b.el.style.translate_y = value::number(v)?;
        Ok(())
    });
    def!(t, "compactBelow", "px", "Responsive", CANVAS, "600", "The canvas width, in logical pixels, below which the `compact` state holds (a phone). `compact:`, `medium:` and `expanded:` rules on any element then apply.", |b, v| {
        let below = value::int(v, 1, 100_000)? as u32;
        let from = b.el.breakpoints.map_or(900, |p| p.1).max(below);
        b.el.breakpoints = Some((below, from));
        Ok(())
    });
    def!(t, "expandedFrom", "px", "Responsive", CANVAS, "900", "The canvas width, in logical pixels, from which the `expanded` state holds (a desktop). Between `compactBelow` and this is `medium`.", |b, v| {
        let from = value::int(v, 1, 100_000)? as u32;
        let below = b.el.breakpoints.map_or(600, |p| p.0).min(from);
        b.el.breakpoints = Some((below, from));
        Ok(())
    });
    def!(t, "autoHide", "time", "Animation", ALL, "0", "Hides the element this long after it is shown (a snackbar or toast): `3s`. 0 never hides it. Show it again and the time starts over. While one waits to hide, the canvas counts as animating.", |b, v| {
        b.el.style.auto_hide = value::seconds(v)?;
        Ok(())
    });
    def!(t, "scale", "number", "Effects", ALL, "1", "Makes the element and everything in it this many times as big when it is drawn (`1.1` or `110%`), about its center, without changing the room it takes. Text scales with it, and the mouse follows it. It moves with `transition`, and can be a state (`hover:scale` set to `1.05`) or a keyframe.", |b, v| {
        let k = value::fraction(v)?;
        if k <= 0.0 {
            return Err("has to be more than 0".to_string());
        }
        b.el.style.scale = k;
        Ok(())
    });
    def!(t, "shadow", "shadow", "Effects", ALL, "none", "A soft shadow behind the box: `x y blur spread color`, where the spread and color are optional, like `0 4 12 #00000066`. `none` removes it. It is drawn behind the element, so give the element an opaque background.", shadow_all);
    def!(t, "shadow:x", "int", "Effects", ALL, "0", "How far right the shadow is moved.", |b, v| {
        shadow_mut(&mut b.el).offset_x = value::int(v, -2000, 2000)? as i32;
        Ok(())
    });
    def!(t, "shadow:y", "int", "Effects", ALL, "0", "How far down the shadow is moved.", |b, v| {
        shadow_mut(&mut b.el).offset_y = value::int(v, -2000, 2000)? as i32;
        Ok(())
    });
    def!(t, "shadow:blur", "px", "Effects", ALL, "0", "How far the shadow fades out past its edge, in pixels.", |b, v| {
        shadow_mut(&mut b.el).blur = value::int(v, 0, 500)? as u16;
        Ok(())
    });
    def!(t, "shadow:spread", "int", "Effects", ALL, "0", "How much bigger (or, if negative, smaller) than the box the shadow is.", |b, v| {
        shadow_mut(&mut b.el).spread = value::int(v, -500, 500)? as i16;
        Ok(())
    });
    def!(t, "shadow:color", "color", "Effects", ALL, "#00000059", "The color of the shadow, with its opacity in the alpha.", |b, v| {
        shadow_mut(&mut b.el).color = value::color(v)?;
        Ok(())
    });

    // Text. A text property that is `inherit` (or never set) comes from the parent.
    def!(t, "foreground", "color", "Text", ALL, "inherit", "The text color, which everything inside the element inherits. `inherit` takes the parent's.", |b, v| {
        b.el.style.foreground = if value::word(v) == "inherit" { None } else { Some(value::color(v)?) };
        Ok(())
    });
    def!(t, "fontFamily", "string", "Text", ALL, "inherit", "The font family: `sans`, `mono`, or the name of one registered with `font::register_family`. `inherit` takes the parent's.", |b, v| {
        b.el.style.font_family = if value::word(v) == "inherit" {
            None
        } else {
            Some(crate::font::find_family(v.trim()).ok_or_else(|| format!("there is no font family named `{}` (the built-in ones are Sans and Mono)", v.trim()))?)
        };
        Ok(())
    });
    def!(t, "fontSize", "px", "Text", ALL, "16", "The size of the text in pixels. `inherit` takes the parent's.", |b, v| {
        b.el.style.font_size = if value::word(v) == "inherit" { None } else { Some(value::int(v, 1, 1000)? as u16) };
        Ok(())
    });
    def!(t, "fontWeight", "int", "Text", ALL, "400", "How heavy the text is: a number from 1 to 1000 or a word (thin 100, light 300, normal 400, medium 500, semibold 600, bold 700, black 900). A font family with several weights uses the closest one; the built-in Sans and Mono have a regular and a bold face, so 600 and up is bold in them. `inherit` takes the parent's.", |b, v| {
        b.el.style.font_weight = if value::word(v) == "inherit" {
            None
        } else if let Ok(weight) = choice(v, WEIGHTS) {
            Some(weight)
        } else {
            Some(value::int(v, 1, 1000).map_err(|_| format!("`{}` isn't a weight (use 100 to 900, or a word like bold)", v.trim()))? as u16)
        };
        Ok(())
    });
    def!(t, "fontStyle", enum_ty(FONT_STYLE), "Text", ALL, "inherit", "Normal or italic text. `inherit` takes the parent's.", |b, v| {
        b.el.style.font_style = if value::word(v) == "inherit" { None } else { Some(choice(v, FONT_STYLE)?) };
        Ok(())
    });
    def!(t, "textAlign", "enum:left|center|right", "Text", ALL, "inherit", "Where each line of text sits in the room its element has (which only matters when that is more than the text needs). `inherit` takes the parent's.", |b, v| {
        b.el.style.text_align = if value::word(v) == "inherit" { None } else { Some(value::align(v, Some(true))?) };
        Ok(())
    });
    def!(t, "textShadow", "text-shadow", "Text", ALL, "inherit", "A hard-edged copy of the text behind it: `dx dy color`. `none` turns off one that is inherited, and `inherit` takes the parent's.", |b, v| {
        b.el.style.text_shadow = match value::word(v).as_str() {
            "inherit" => None,
            "none" => Some(TextShadow::NONE),
            _ => Some(value::text_shadow(v)?),
        };
        Ok(())
    });

    // Placement.
    def!(t, "position", enum_ty(POSITION), "Placement", ALL, "flow", "`flow` puts the element in its parent's stack. `absolute` takes it out, to be placed by `inset` or anchors against its parent. `fixed` is the same against the whole canvas, and it stays put as the page scrolls. An element with anchors is placed even if this says `flow`.", |b, v| {
        b.el.style.position = choice(v, POSITION)?;
        Ok(())
    });
    def!(t, "inset", "sides", "Placement", ALL, "none", "For a placed element: how far in from the top, right, bottom and left of what it is placed against, as in CSS (one to four values). Both sides of an axis with no size stretch the element between them. `none` clears them.", inset_all);
    def!(t, "inset:top", "int", "Placement", ALL, "none", "How far in from the top. `none` clears it.", inset_side::<0>);
    def!(t, "inset:right", "int", "Placement", ALL, "none", "How far in from the right. `none` clears it.", inset_side::<1>);
    def!(t, "inset:bottom", "int", "Placement", ALL, "none", "How far in from the bottom. `none` clears it.", inset_side::<2>);
    def!(t, "inset:left", "int", "Placement", ALL, "none", "How far in from the left. `none` clears it.", inset_side::<3>);
    def!(t, "inset:centerX", "bool", "Placement", ALL, "false", "Centers a placed element horizontally, whatever `inset:left` and `inset:right` say.", |b, v| {
        b.el.style.inset.center_x = value::boolean(v)?;
        Ok(())
    });
    def!(t, "inset:centerY", "bool", "Placement", ALL, "false", "Centers a placed element vertically, whatever `inset:top` and `inset:bottom` say.", |b, v| {
        b.el.style.inset.center_y = value::boolean(v)?;
        Ok(())
    });
    def!(t, "center", "enum:none|x|y|both", "Placement", ALL, "none", "Centers a placed element: `x`, `y` or `both`.", |b, v| {
        let (x, y) = choice(v, &[("none", (false, false)), ("x", (true, false)), ("y", (false, true)), ("both", (true, true))])?;
        (b.el.style.inset.center_x, b.el.style.inset.center_y) = (x, y);
        Ok(())
    });

    // Anchors.
    def!(t, "anchor", "target", "Anchors", ALL, "", "Makes the element fill a target: all four edges against the same edges of `parent`, `screen` or `@id` (a sibling).", anchor_fill);
    def!(t, "anchor:left", "anchor", "Anchors", ALL, "", "Puts the element's left edge against an edge of a target: `parent`, `screen` or `@id`, optionally followed by `.left`, `.right` or `.centerX` (the same edge if none is named). `none` clears it.", |b, v| anchor_edge(b, v, true, Side::Start));
    def!(t, "anchor:right", "anchor", "Anchors", ALL, "", "Puts the element's right edge against an edge of a target (see `anchor:left`).", |b, v| anchor_edge(b, v, true, Side::End));
    def!(t, "anchor:top", "anchor", "Anchors", ALL, "", "Puts the element's top edge against an edge of a target: `parent`, `screen` or `@id`, optionally followed by `.top`, `.bottom` or `.centerY`.", |b, v| anchor_edge(b, v, false, Side::Start));
    def!(t, "anchor:bottom", "anchor", "Anchors", ALL, "", "Puts the element's bottom edge against an edge of a target (see `anchor:top`).", |b, v| anchor_edge(b, v, false, Side::End));
    def!(t, "anchor:centerX", "anchor", "Anchors", ALL, "", "Centers the element horizontally on the center of a target: `parent`, `screen` or `@id`.", |b, v| anchor_edge(b, v, true, Side::Center));
    def!(t, "anchor:centerY", "anchor", "Anchors", ALL, "", "Centers the element vertically on the center of a target: `parent`, `screen` or `@id`.", |b, v| anchor_edge(b, v, false, Side::Center));
    def!(t, "anchor:biasX", "fraction", "Anchors", ALL, "0.5", "Where an element with a width goes between a left and a right anchor: 0 against the left one, 1 against the right, 0.5 in the middle.", |b, v| anchor_bias(b, v, true));
    def!(t, "anchor:biasY", "fraction", "Anchors", ALL, "0.5", "Where an element with a height goes between a top and a bottom anchor: 0 against the top one, 1 against the bottom, 0.5 in the middle.", |b, v| anchor_bias(b, v, false));
    def!(t, "below", "target", "Anchors", ALL, "", "Puts the element's top edge against the bottom of the target (`@id`), so it sits under it.", |b, v| attach_beside(b, v, false, Side::Start, Side::End));
    def!(t, "above", "target", "Anchors", ALL, "", "Puts the element's bottom edge against the top of the target (`@id`), so it sits over it.", |b, v| attach_beside(b, v, false, Side::End, Side::Start));
    def!(t, "rightOf", "target", "Anchors", ALL, "", "Puts the element's left edge against the right of the target (`@id`), so it sits beside it.", |b, v| attach_beside(b, v, true, Side::Start, Side::End));
    def!(t, "leftOf", "target", "Anchors", ALL, "", "Puts the element's right edge against the left of the target (`@id`), so it sits beside it.", |b, v| attach_beside(b, v, true, Side::End, Side::Start));
    def!(t, "dock", "dock", "Anchors", ALL, "", "Attaches the element to sides of its parent (or what `dock:to` says), in one go: any of `left`, `right`, `top`, `bottom`, `centerX`, `centerY`, `center`, `horizontal`, `vertical` and `fill`, like `dock=\"right vertical\"` for a sidebar.", dock);
    def!(t, "dock:to", "target", "Anchors", ALL, "parent", "What `dock` attaches to: `parent`, `screen` or `@id`.", |b, v| {
        let (target, edge) = parse_target(v)?;
        if edge.is_some() {
            return Err("name just the target (`@id`, `parent` or `screen`)".to_string());
        }
        b.dock_to = Some(target);
        Ok(())
    });

    // Animation.
    def!(t, "transition", "transition", "Animation", ALL, "none", "Makes a change to the element's colors, opacity or translation ease in instead of jumping: a time and optionally an easing, like `0.2s ease-out`. `none` turns it off.", transition_all);
    def!(t, "transition:duration", "time", "Animation", ALL, "0s", "How long a change takes, like `0.2s` or `200ms`.", |b, v| {
        b.el.style.transition.duration = value::seconds(v)?;
        Ok(())
    });
    def!(t, "transition:easing", enum_ty(&[("linear", ()), ("ease", ()), ("ease-in", ()), ("ease-out", ()), ("ease-in-out", ())]), "Animation", ALL, "ease", "How a change speeds up and slows down.", |b, v| {
        b.el.style.transition.easing = value::easing(v)?;
        Ok(())
    });
    def!(t, "animation", "animation", "Animation", ALL, "none", "Plays an `<Animation>`: its name, then in any order a duration, an easing, a delay, a count (or `infinite`), a direction and a fill mode, like `pop 0.3s ease-out`. It plays when the element first appears, and again each time it is shown after being hidden. `none` removes it.", animation_all);
    def!(t, "animation:name", "string", "Animation", ALL, "", "The name of the `<Animation>` to play.", |b, v| {
        b.animation_name = Some(if value::word(v) == "none" { None } else { Some(v.trim().to_string()) });
        Ok(())
    });
    def!(t, "animation:duration", "time", "Animation", ALL, "", "How long one run takes.", |b, v| {
        b.timing.duration = Some(value::seconds(v)?);
        Ok(())
    });
    def!(t, "animation:delay", "time", "Animation", ALL, "0s", "How long to wait before starting.", |b, v| {
        b.timing.delay = Some(value::seconds(v)?);
        Ok(())
    });
    def!(t, "animation:iterations", "number", "Animation", ALL, "1", "How many runs, or `infinite`.", |b, v| {
        b.timing.iterations = Some(iterations(v)?);
        Ok(())
    });
    def!(t, "animation:direction", enum_ty(DIRECTION), "Animation", ALL, "normal", "Whether runs go forwards, backwards, or alternate.", |b, v| {
        b.timing.direction = Some(choice(v, DIRECTION)?);
        Ok(())
    });
    def!(t, "animation:easing", enum_ty(&[("linear", ()), ("ease", ()), ("ease-in", ()), ("ease-out", ()), ("ease-in-out", ())]), "Animation", ALL, "ease", "The easing between one keyframe and the next.", |b, v| {
        b.timing.easing = Some(value::easing(v)?);
        Ok(())
    });
    def!(t, "animation:fill", enum_ty(FILL), "Animation", ALL, "none", "What the element looks like outside the animation's run: `forwards` keeps the last look, `backwards` has the first during the delay, `both` does both.", |b, v| {
        b.timing.fill = Some(choice(v, FILL)?);
        Ok(())
    });

    // Interaction.
    def!(t, "cursor", "enum:default|pointer|text|grab|grabbing|not-allowed|crosshair|ew-resize|ns-resize|nwse-resize|nesw-resize|move|wait|none", "Interaction", ALL, "auto", "The mouse cursor over the element and what is inside it, unless something inside sets its own. By default it is an I-beam over an Input, and the arrow elsewhere; `auto` goes back to that.", |b, v| {
        if value::word(v) == "auto" {
            return crate::state_style::set_style_property(&mut *b.el, "cursor", "unset");
        }
        crate::state_style::set_style_property(&mut *b.el, "cursor", v)
    });
    def!(t, "pointerEvents", enum_ty(POINTER), "Interaction", ALL, "auto", "`none` lets the mouse go straight through the element to what is under it (what is inside it can still be clicked), which is how a full-screen HUD leaves the game clickable.", |b, v| {
        b.el.style.pointer_events = choice(v, POINTER)?;
        Ok(())
    });
    std::mem::take(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{Align, FontFamily};

    /// Applies attributes to a fresh vertical stack and returns it.
    fn styled(attrs: &[(&str, &str)]) -> Element {
        let animations = HashMap::new();
        let mut el = Element::stack(Orientation::Vertical);
        let mut build = Build::new(&mut el, STACK, Path::new("."), &animations);
        for (name, text) in attrs {
            apply(&mut build, name, text, true).unwrap_or_else(|e| panic!("{name}={text}: {e}"));
        }
        build.finish().unwrap();
        el
    }

    fn fails(attrs: &[(&str, &str)]) -> String {
        let animations = HashMap::new();
        let mut el = Element::stack(Orientation::Vertical);
        let mut build = Build::new(&mut el, STACK, Path::new("."), &animations);
        for (name, text) in attrs {
            if let Err(e) = apply(&mut build, name, text, true) {
                return e;
            }
        }
        build.finish().unwrap_err()
    }

    #[test]
    fn every_attribute_has_a_unique_name_a_type_and_a_description() {
        let table = table();
        let mut seen = std::collections::HashSet::new();
        for def in &table.defs {
            assert!(seen.insert(def.name), "{} is defined twice", def.name);
            assert!(!def.ty.is_empty() && !def.doc.is_empty() && !def.group.is_empty(), "{} is missing something", def.name);
            assert!(def.doc.ends_with('.'), "{}'s description should be a sentence", def.name);
        }
        assert!(table.defs.len() > 120, "{}", table.defs.len());
    }

    #[test]
    fn spacing_has_a_shorthand_and_parts_that_win_in_the_order_they_are_set() {
        assert_eq!(styled(&[("padding", "8")]).style.padding, Spacing { base: 8, ..Spacing::default() });
        assert_eq!(styled(&[("padding", "8 12")]).style.padding.resolve(), [8, 12, 8, 12]);
        assert_eq!(styled(&[("padding", "1 2 3 4")]).style.padding.resolve(), [1, 2, 3, 4]);
        let mixed = styled(&[("padding:base", "8"), ("padding:x", "12"), ("padding:top", "2")]);
        assert_eq!(mixed.style.padding.resolve(), [2, 12, 8, 12], "top then wins over the vertical base");
        let replaced = styled(&[("padding:x", "12"), ("padding", "4")]);
        assert_eq!(replaced.style.padding.resolve(), [4, 4, 4, 4], "the shorthand replaces what was there");
        assert_eq!(styled(&[("margin:left", "5")]).style.margin.resolve(), [0, 0, 0, 5]);
        assert_eq!(styled(&[("borderWidth", "2")]).style.border_size.base, 2);
    }

    #[test]
    fn sizes_can_be_pixels_percentages_or_fill() {
        let el = styled(&[("width", "120"), ("height", "50%")]);
        assert_eq!((el.style.size.width(), el.style.relative_width), (120, Relative::None));
        assert_eq!((el.style.size.height(), el.style.relative_height), (0, Relative::Percent(0.5)));
        let el = styled(&[("width", "fill"), ("width", "30")]);
        assert_eq!((el.style.size.width(), el.style.relative_width), (30, Relative::None), "the last one wins whole");
        let el = styled(&[("minWidth", "10"), ("maxHeight", "90"), ("weight", "2.5")]);
        assert_eq!((el.style.min_width, el.style.max_height, el.style.weight), (10, 90, 2.5));
    }

    #[test]
    fn corner_radii_follow_css_order() {
        let el = styled(&[("cornerRadius", "8")]);
        assert_eq!((el.style.corner_radius, el.style.radii()), (8, [8; 4]));
        assert_eq!(styled(&[("cornerRadius", "8 0")]).style.radii(), [8, 0, 8, 0]);
        assert_eq!(styled(&[("cornerRadius", "1 2 3 4")]).style.radii(), [1, 2, 3, 4]);
        let el = styled(&[("cornerRadius", "6"), ("cornerRadius:top", "12"), ("cornerRadius:bottomLeft", "0")]);
        assert_eq!(el.style.radii(), [12, 12, 6, 0]);
    }

    #[test]
    fn shadows_and_gradients_have_a_shorthand_and_parts() {
        let el = styled(&[("shadow", "0 4 12 #00000066")]);
        let shadow = el.style.box_shadow.unwrap();
        assert_eq!((shadow.offset_x, shadow.offset_y, shadow.blur, shadow.spread), (0, 4, 12, 0));
        assert!((shadow.color.a - 0.4).abs() < 0.01);
        assert_eq!(styled(&[("shadow", "2 2 5 3")]).style.box_shadow.unwrap().spread, 3);
        assert_eq!(styled(&[("shadow", "1 1")]).style.box_shadow.unwrap().color, DEFAULT_SHADOW_COLOR);
        assert_eq!(styled(&[("shadow:blur", "9"), ("shadow:color", "red")]).style.box_shadow.unwrap().blur, 9);
        assert!(styled(&[("shadow", "1 1"), ("shadow", "none")]).style.box_shadow.is_none());

        let g = styled(&[("gradient", "#000 #fff 90deg")]).style.gradient.unwrap();
        assert_eq!((g.from.r, g.to.r, g.angle), (0, 255, 90.0));
        assert_eq!(styled(&[("gradient", "red blue")]).style.gradient.unwrap().angle, 180.0);
        let g = styled(&[("gradient:from", "red"), ("gradient:angle", "45")]).style.gradient.unwrap();
        assert_eq!((g.from.r, g.to.a, g.angle), (255, 0.0, 45.0), "fading out to nothing if no end is set");
    }

    #[test]
    fn text_properties_can_be_set_and_handed_back_to_the_parent() {
        let el = styled(&[("fontSize", "20"), ("fontWeight", "bold"), ("fontStyle", "italic"), ("fontFamily", "mono"), ("textAlign", "center"), ("foreground", "#fff")]);
        assert_eq!((el.style.font_size, el.style.font_weight, el.style.font_style), (Some(20), Some(700), Some(FontStyle::Italic)));
        assert_eq!((el.style.font_family, el.style.text_align), (Some(FontFamily::Mono), Some(Align::Center)));
        let el = styled(&[("fontSize", "20"), ("fontSize", "inherit"), ("foreground", "red"), ("foreground", "inherit")]);
        assert_eq!((el.style.font_size, el.style.foreground), (None, None));
        assert_eq!(styled(&[("fontWeight", "600")]).style.font_weight, Some(600));
        assert_eq!(styled(&[("textShadow", "1 2 #000")]).style.text_shadow.unwrap().offset_y, 2);
        assert_eq!(styled(&[("textShadow", "none")]).style.text_shadow, Some(TextShadow::NONE));
    }

    #[test]
    fn insets_and_placement() {
        let el = styled(&[("position", "fixed"), ("inset", "0 8"), ("inset:top", "none")]);
        assert_eq!(el.style.position, Position::Fixed);
        assert_eq!((el.style.inset.top, el.style.inset.right, el.style.inset.bottom, el.style.inset.left), (None, Some(8), Some(0), Some(8)));
        let el = styled(&[("center", "both")]);
        assert!(el.style.inset.center_x && el.style.inset.center_y);
    }

    #[test]
    fn anchors_name_their_target_and_edge() {
        let el = styled(&[("anchor:left", "@panel.right"), ("anchor:top", "parent"), ("anchor:bottom", "screen.bottom"), ("anchor:centerX", "@a"), ("anchor:biasX", "25%")]);
        let a = &el.anchors;
        assert_eq!(a.x.start, Some(Anchor { target: Target::Sibling("panel".into()), side: Side::End }));
        assert_eq!(a.y.start, Some(Anchor { target: Target::Parent, side: Side::Start }), "the same edge when none is named");
        assert_eq!(a.y.end, Some(Anchor { target: Target::Screen, side: Side::End }));
        assert_eq!(a.x.center, Some(Target::Sibling("a".into())));
        assert_eq!(a.x.bias, Some(0.25));

        let el = styled(&[("below", "@title"), ("rightOf", "@icon"), ("above", "@x"), ("leftOf", "@y")]);
        assert_eq!(el.anchors.y.start, Some(Anchor { target: Target::Sibling("title".into()), side: Side::End }));
        assert_eq!(el.anchors.x.start, Some(Anchor { target: Target::Sibling("icon".into()), side: Side::End }));
        assert_eq!(el.anchors.y.end, Some(Anchor { target: Target::Sibling("x".into()), side: Side::Start }));
        assert_eq!(el.anchors.x.end, Some(Anchor { target: Target::Sibling("y".into()), side: Side::Start }));

        let el = styled(&[("anchor", "@card")]);
        assert!(el.anchors.x.start.is_some() && el.anchors.x.end.is_some() && el.anchors.y.start.is_some() && el.anchors.y.end.is_some());
        assert!(styled(&[("anchor:left", "parent"), ("anchor:left", "none")]).anchors.is_empty());
    }

    #[test]
    fn bad_anchors_explain_themselves() {
        assert!(fails(&[("anchor:left", "panel")]).contains("`parent`, `screen` or `@id`"));
        assert!(fails(&[("anchor:left", "@a.top")]).contains("other axis"));
        assert!(fails(&[("anchor:centerX", "@a.left")]).contains("center"));
        assert!(fails(&[("below", "@a.bottom")]).contains("just the target"));
        assert!(fails(&[("anchor:biasX", "2")]).contains("between 0 and 1"));
    }

    #[test]
    fn dock_attaches_to_sides_of_the_parent_or_a_named_target() {
        let el = styled(&[("dock", "right vertical")]);
        assert_eq!(el.anchors.x.end, Some(Anchor { target: Target::Parent, side: Side::End }));
        assert!(el.anchors.y.start.is_some() && el.anchors.y.end.is_some() && el.anchors.x.start.is_none());
        let el = styled(&[("dock:to", "screen"), ("dock", "bottom horizontal")]);
        assert_eq!(el.anchors.y.end, Some(Anchor { target: Target::Screen, side: Side::End }), "dock:to can come first");
        assert!(el.anchors.x.start.is_some());
        assert!(styled(&[("dock", "center")]).anchors.x.center.is_some());
        let el = styled(&[("dock", "fill")]);
        assert!(el.anchors.x.start.is_some() && el.anchors.y.end.is_some());
        assert!(fails(&[("dock", "middle")]).contains("isn't a side"));
        assert!(fails(&[("dock:to", "parent")]).contains("without `dock`"));
    }

    #[test]
    fn transitions_take_a_time_and_an_easing_in_any_order() {
        let el = styled(&[("transition", "0.2s ease-out")]);
        assert_eq!((el.style.transition.duration, el.style.transition.easing), (0.2, crate::style::Easing::EaseOut));
        let el = styled(&[("transition", "linear 300ms")]);
        assert_eq!((el.style.transition.duration, el.style.transition.easing), (0.3, crate::style::Easing::Linear));
        assert_eq!(styled(&[("transition", "1s"), ("transition", "none")]).style.transition.duration, 0.0);
        let el = styled(&[("transition:duration", "2s"), ("transition:easing", "ease-in")]);
        assert_eq!((el.style.transition.duration, el.style.transition.easing), (2.0, crate::style::Easing::EaseIn));
        assert!(fails(&[("transition", "ease")]).contains("duration"));
    }

    #[test]
    fn animations_are_found_by_name_and_timed_by_their_own_attributes() {
        let mut animations = HashMap::new();
        animations.insert("pop".to_string(), Arc::new(Keyframes::new("pop", vec![], anim::Timing::default())));
        let make = |attrs: &[(&str, &str)]| {
            let mut el = Element::stack(Orientation::Vertical);
            let mut build = Build::new(&mut el, STACK, Path::new("."), &animations);
            for (name, text) in attrs {
                apply(&mut build, name, text, true).unwrap();
            }
            build.finish().map(|()| el)
        };

        let el = make(&[("animation", "pop 0.3s ease-out 0.1s 3 alternate both")]).unwrap();
        let timing = el.animation.as_ref().unwrap().timing;
        assert_eq!((timing.duration, timing.delay, timing.iterations), (0.3, 0.1, 3.0));
        assert_eq!((timing.easing, timing.direction, timing.fill), (crate::style::Easing::EaseOut, Direction::Alternate, FillMode::Both));
        assert_eq!(make(&[("animation", "pop infinite")]).unwrap().animation.as_ref().unwrap().timing.iterations, f32::INFINITY);

        let el = make(&[("animation:delay", "2s"), ("animation:name", "pop")]).unwrap();
        assert_eq!(el.animation.as_ref().unwrap().timing.delay, 2.0, "parts can come before the name");
        let el = make(&[("animation", "pop 1s"), ("animation:duration", "5s")]).unwrap();
        assert_eq!(el.animation.as_ref().unwrap().timing.duration, 5.0, "and a part replaces what the shorthand set");
        assert!(make(&[("animation", "pop"), ("animation", "none")]).unwrap().animation.is_none());

        assert!(make(&[("animation", "nope")]).err().unwrap().contains("no animation named `nope`"));
        assert!(make(&[("animation:delay", "1s")]).err().unwrap().contains("need an `animation`"));
        let mut el = Element::stack(Orientation::Vertical);
        assert!(apply(&mut Build::new(&mut el, STACK, Path::new("."), &animations), "animation", "pop sideways", true).is_err());
    }

    #[test]
    fn mistakes_name_the_attribute_and_suggest_a_fix() {
        let error = fails(&[("paddin", "8")]);
        assert!(error.contains("unknown attribute `paddin`") && error.contains("did you mean `padding`"), "{error}");
        assert!(fails(&[("zzzzzzzz", "1")]).ends_with("`zzzzzzzz`"), "nothing close, so no suggestion");
        assert!(fails(&[("padding", "x")]).starts_with("`padding`:"));
        assert!(fails(&[("src", "a.png")]).contains("doesn't apply"), "an image attribute on a stack");
        assert!(fails(&[("opacity", "1.5")]).contains("between 0 and 1"));
        assert!(fails(&[("overflow", "sideways")]).contains("visible, hidden, scroll"));
        assert!(fails(&[("fontFamily", "Comic Nope")]).contains("no font family"));
    }

    #[test]
    fn inputs_take_their_value_last_so_it_follows_their_kind() {
        let animations = HashMap::new();
        let mut el = Element::input(InputKind::Text);
        let mut build = Build::new(&mut el, INPUT, Path::new("."), &animations);
        apply(&mut build, "kind", "number", true).unwrap();
        // `value` is applied by the loader after the rest, which is what makes this order right.
        apply(&mut build, "value", "12abc", true).unwrap();
        match &el.kind {
            ElementKind::Input(state) => assert_eq!(state.value, "12"),
            _ => unreachable!(),
        }
        assert!(table().get("value").unwrap().late);
    }
}

#[cfg(test)]
mod registered_image_tests {
    use super::*;

    #[test]
    fn a_registered_image_is_used_before_any_file() {
        crate::element::register_image("hero.png", Image::from_rgba(2, 3, vec![255; 24]).unwrap());
        let animations = HashMap::new();
        let mut el = Element::image(Image::from_rgba(1, 1, vec![0; 4]).unwrap());
        let mut build = Build::new(&mut el, IMAGE, Path::new("/nowhere"), &animations);
        apply(&mut build, "src", "hero.png", true).unwrap();
        match &el.kind {
            ElementKind::Image(image) => assert_eq!((image.width, image.height), (2, 3)),
            _ => unreachable!(),
        }
        let mut build = Build::new(&mut el, IMAGE, Path::new("/nowhere"), &animations);
        assert!(apply(&mut build, "src", "missing.png", true).is_err(), "an unregistered name still means a file");
        crate::element::clear_registered_images();
    }
}
