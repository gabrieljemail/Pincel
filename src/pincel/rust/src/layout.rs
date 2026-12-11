//! Turns the element tree into draw commands.
//!
//! The box model, outermost to innermost: margin, border, padding, content.
//! `style.size` is the border box (border + padding + content). When it is 0 the size comes from the children.
//!
//! Every function takes `avail_w`, the width the element may use. Parents give their children the width left
//! in their content box, which is what text wraps to and what oversized images shrink to.
//!
//! They also take `inherited`, the text properties of the parent. An element resolves its own on top of those
//! (see [`Style::text_style`]) and passes the result to its children.

use crate::anchor::{placement_order, Anchors, Neighbours, Span};
use crate::draw_cmd::{DrawCmd, Rect};
use crate::element::{Element, ElementKind, Image, Orientation, Widget};
use crate::font::{FontKey, Fonts, LineMetrics};
use crate::rich::{layout_rich, RichLayout};
use crate::style::{Align, BoxShadow, Color, Overflow, Position, Relative, TextStyle};
use crate::text::wrap;
use crate::text_input::InputKind;

/// What layout needs to know beyond the element it is laying out: the canvas, for elements placed against it,
/// and where their draw commands go (they must not scroll, so they are kept apart from the rest).
pub struct View<'a> {
    /// Each element that was faded when laid out: what it was faded by, and which commands it covers.
    pub(crate) fades: Vec<Fade>,
    /// The main box of each element that drew one, where it is, so its colours can be changed without a layout.
    pub(crate) boxes: Vec<BoxRecord>,
    /// The elements that were scaled when laid out, with what they drew before the scale (see `Transform`).
    pub(crate) transforms: Vec<Transform>,
    /// The elements that move by themselves, with where their commands were drawn (see `Shift`).
    pub(crate) shifts: Vec<Shift>,
    /// The plain text elements, with the colour their text was drawn in (see `Paint`).
    pub(crate) paints: Vec<Paint>,
    /// The visible canvas, from (0, 0).
    pub viewport: Rect,
    /// Draw commands for `Fixed` elements, which the canvas draws after (over) everything else.
    pub fixed: &'a mut Vec<DrawCmd>,
    /// Set when something was placed against the viewport, so the layout depends on the canvas's height too.
    pub uses_viewport: bool,
    /// Inside a `Fixed` element, where another one is just `Absolute` to it, since the whole thing is already pinned.
    in_fixed: bool,
    /// What the element being laid out has to stay inside, because it is in something that clips or scrolls.
    /// Every draw command made now is given it.
    pub clip: Option<Rect>,
}

/// A run of one command list, as it was before its element was scaled.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub fixed: bool,
    pub range: std::ops::Range<usize>,
    pub pre: Vec<DrawCmd>,
}

/// An element that was scaled when laid out. Its commands and rectangles are kept as they were before the scale, so a new
/// scale is applied to those in the same way layout applies one, and gives what a layout would. `nested` is set for an
/// element inside another scaled one, whose scale is not patched (the outer one would have to be applied again too).
#[derive(Clone, Debug)]
pub(crate) struct Transform {
    pub uid: u32,
    /// The scale in effect (1.0 when it is within rounding of none), and the point it is about.
    pub k: f32,
    pub centre: (f32, f32),
    pub outer_clip: Option<Rect>,
    pub parts: Vec<Part>,
    /// The element's rectangle and those of everything in it, in order, before the scale.
    pub rects: Vec<Rect>,
    pub nested: bool,
}

/// An element that moves by itself (a keyframe animation, or a transition), with the offset its commands were drawn at.
/// A change of offset moves those commands and rectangles without a layout (see `Canvas::patch`).
#[derive(Clone, Debug)]
pub(crate) struct Shift {
    pub uid: u32,
    /// The offset, rounded to pixels, that the commands were drawn with.
    pub applied: (i32, i32),
    /// The ranges of the scrolling commands it covers, and of the fixed ones.
    pub out: Vec<std::ops::Range<usize>>,
    pub fixed: Vec<std::ops::Range<usize>>,
    /// The clip the element is inside, which moving it must not move.
    pub outer_clip: Option<Rect>,
}

/// A plain text element with no children, whose text was drawn in `applied`. A change of its colour recolours those
/// commands without a layout (see `Canvas::patch`).
#[derive(Clone, Debug)]
pub(crate) struct Paint {
    pub uid: u32,
    pub applied: Color,
    pub out: Vec<std::ops::Range<usize>>,
    pub fixed: Vec<std::ops::Range<usize>>,
}

/// Moves the rectangles of `el` and everything in it by `(dx, dy)`.
pub(crate) fn move_rects(el: &mut Element, dx: i32, dy: i32) {
    el.rect = Rect { x: el.rect.x + dx, y: el.rect.y + dy, ..el.rect };
    for child in &mut el.children {
        move_rects(child, dx, dy);
    }
}

/// Every rectangle in the tree under `el`, in order, starting with `el`'s own.
pub(crate) fn collect_rects(el: &Element, out: &mut Vec<Rect>) {
    out.push(el.rect);
    for child in &el.children {
        collect_rects(child, out);
    }
}

/// Puts rectangles back on the tree under `el`, in the order `collect_rects` gives them.
pub(crate) fn set_rects<'a>(el: &mut Element, rects: &mut impl Iterator<Item = &'a Rect>) {
    if let Some(&rect) = rects.next() {
        el.rect = rect;
    }
    for child in &mut el.children {
        set_rects(child, rects);
    }
}

/// Marks the transforms whose commands overlap another's, which are nested in one another.
pub(crate) fn mark_nested(transforms: &mut [Transform]) {
    for i in 0..transforms.len() {
        for j in i + 1..transforms.len() {
            let overlap = transforms[i].parts.iter().any(|a| {
                transforms[j].parts.iter().any(|b| a.fixed == b.fixed && a.range.start < b.range.end && b.range.start < a.range.end)
            });
            if overlap {
                transforms[i].nested = true;
                transforms[j].nested = true;
            }
        }
    }
}

/// An element's main box: its command's index in the list it is in (the fixed list when `fixed`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoxRecord {
    pub uid: u32,
    pub index: usize,
    pub fixed: bool,
}

/// An element whose opacity was applied to the commands it drew: the commands in each list it covers.
#[derive(Clone, Debug)]
pub(crate) struct Fade {
    pub uid: u32,
    pub opacity: f32,
    /// The ranges of the scrolling commands it covers, and of the fixed ones.
    pub out: Vec<std::ops::Range<usize>>,
    pub fixed: Vec<std::ops::Range<usize>>,
}

impl<'a> View<'a> {
    pub fn new(viewport: Rect, fixed: &'a mut Vec<DrawCmd>) -> View<'a> {
        View { viewport, fixed, uses_viewport: false, in_fixed: false, clip: None, fades: Vec::new(), boxes: Vec::new(), transforms: Vec::new(), shifts: Vec::new(), paints: Vec::new() }
    }
}

/// How wide an Input's caret is, in pixels, and the least width (in digits) an Input is without a size of its own.
const INPUT_CARET_W: i32 = 2;
const INPUT_MIN_CHARS: f32 = 12.0;

fn px(values: [u16; 4]) -> [i32; 4] {
    values.map(i32::from)
}

/// Border-box sizes imposed on an element from outside, in place of what its own style asks for: by a stack that
/// gives it a percentage or a share of the room left, or by the placement of an element stretched between two edges.
/// A side that is `None` (or 0) is left to the style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    pub w: Option<i32>,
    pub h: Option<i32>,
}

/// The content box of a stack, as its children see it. `h` is `None` when the stack's height comes from its children,
/// so there is no height for a percentage to be a share of.
#[derive(Clone, Copy, Debug)]
struct Room {
    w: i32,
    h: Option<i32>,
}

/// Limits `value` to `min` and `max` (a max of 0 means no limit). The minimum wins if they disagree.
fn clamp_len(value: i32, min: u16, max: u16) -> i32 {
    let limited = if max > 0 { value.min(i32::from(max)) } else { value };
    limited.max(i32::from(min))
}

/// What a stack's child gets from the stack: a percentage of its room, or all of it across the stack. (Filling along
/// the stack is a share of what is left over, which `layout` works out after seeing every child.)
fn parent_fit(child: &Element, orientation: Orientation, room: Room) -> Fit {
    let style = &child.style;
    let margin = px(style.margin.resolve());
    let axis = |relative: Relative, set: bool, room: Option<i32>, margins: i32, along: bool| {
        if set {
            return None;
        }
        let room = (room? - margins).max(0);
        match relative {
            Relative::Percent(p) if p.is_finite() => Some((p.max(0.0) * room as f32).round() as i32),
            Relative::Fill if !along => Some(room),
            _ => None,
        }
    };
    let vertical = orientation == Orientation::Vertical;
    Fit {
        w: axis(style.relative_width, style.size.width() > 0, Some(room.w), margin[1] + margin[3], !vertical),
        h: axis(style.relative_height, style.size.height() > 0, room.h, margin[0] + margin[2], vertical),
    }
}

/// How much of a stack's spare room an element takes: its `weight`, or 1 for one that fills the stack lengthways.
fn weight_of(child: &Element, orientation: Orientation) -> f32 {
    let weight = child.style.weight;
    let weight = if weight.is_finite() { weight.max(0.0) } else { 0.0 };
    let horizontal = orientation == Orientation::Horizontal;
    let own_length = if horizontal { child.style.size.width() } else { child.style.size.height() };
    let fills = child.style.is_fill(horizontal) && own_length == 0;
    if weight == 0.0 && fills { 1.0 } else { weight }
}

/// Scales corner radii down together until neighbouring corners fit on their side, as CSS does, so a huge radius
/// makes a pill or a circle. Returns `[top-left, top-right, bottom-right, bottom-left]` in pixels.
fn fit_radii(radii: [u16; 4], w: i32, h: i32) -> [i32; 4] {
    let r = radii.map(i32::from);
    let (w, h) = (w.max(0) as f32, h.max(0) as f32);
    let mut scale = 1.0f32;
    for (sum, len) in [(r[0] + r[1], w), (r[3] + r[2], w), (r[0] + r[3], h), (r[1] + r[2], h)] {
        if sum > 0 {
            scale = scale.min(len / sum as f32);
        }
    }
    if scale >= 1.0 { r } else { r.map(|v| (v as f32 * scale).round() as i32) }
}

/// Multiplies the alpha of everything in `cmds` by `opacity`, which is how an element's opacity is applied to what it
/// and the elements inside it have drawn. (A text shadow takes the text's alpha when it is drawn, so it fades too.)
pub(crate) fn fade(cmds: &mut [DrawCmd], opacity: f32) {
    let scale = |color: &mut Color| color.a *= opacity;
    for cmd in cmds {
        match cmd {
            DrawCmd::Box { background, border_color, gradient, .. } => {
                scale(background);
                scale(border_color);
                if let Some(gradient) = gradient {
                    scale(&mut gradient.from);
                    scale(&mut gradient.to);
                }
            }
            DrawCmd::Text { color, .. } => scale(color),
            DrawCmd::Image { opacity: own, .. } => *own *= opacity,
            DrawCmd::Shadow { shadow, .. } => scale(&mut shadow.color),
        }
    }
}

/// The complementary error function (Abramowitz and Stegun 7.1.26, good to about 1e-7), for any `x`.
pub(crate) fn erfc(x: f32) -> f32 {
    if x < 0.0 {
        return 2.0 - erfc(-x);
    }
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let poly = t * (0.254_829_6 + t * (-0.284_496_72 + t * (1.421_413_8 + t * (-1.453_152 + t * 1.061_405_4))));
    poly * (-x * x).exp()
}

/// Emits a soft shadow behind `rect` as one [`DrawCmd::Shadow`], which the rasterizer draws in a single pass.
fn emit_shadow(shadow: &BoxShadow, rect: Rect, radii: [i32; 4], clip: Option<Rect>, out: &mut Vec<DrawCmd>) {
    out.push(DrawCmd::Shadow { rect, shadow: *shadow, radii, clip });
}

/// The same shadow as a stack of translucent boxes, outermost first, for hosts that can only draw boxes (the C ABI's
/// draw list). The alpha each adds is chosen so that where they stack up the shadow is what a Gaussian blur of the box's
/// edge would give: half its opacity at the edge, falling to nothing `blur` pixels out. At most 10 boxes.
pub fn shadow_layers(shadow: &BoxShadow, rect: Rect, radii: [i32; 4], clip: Option<Rect>) -> Vec<DrawCmd> {
    let mut out = Vec::new();
    let mut push = |expand: i32, alpha: f32| {
        let (x, y) = (rect.x + shadow.offset_x - expand, rect.y + shadow.offset_y - expand);
        let (w, h) = (rect.w + 2 * expand, rect.h + 2 * expand);
        if w > 0 && h > 0 && alpha > 0.002 {
            out.push(DrawCmd::Box {
                rect: Rect { x, y, w, h },
                background: Color { a: alpha.min(1.0), ..shadow.color },
                border: [0; 4],
                border_color: Color::TRANSPARENT,
                radii: radii.map(|r| (r + expand).max(0)),
                gradient: None,
                clip,
            });
        }
    };

    let spread = i32::from(shadow.spread);
    let blur = i32::from(shadow.blur);
    if blur == 0 {
        push(spread, shadow.color.a);
        return out;
    }
    let layers = ((blur + 1) / 2).clamp(2, 10);
    let sigma = blur as f32 / 2.0;
    let mut so_far = 0.0f32;
    for j in 0..layers {
        // This layer reaches `reach` pixels past the edge; what it adds is judged at the middle of the band it opens up.
        let reach = blur as f32 * (layers - j) as f32 / layers as f32;
        let middle = reach - blur as f32 / (2.0 * layers as f32);
        let total = shadow.color.a * 0.5 * erfc(middle / (sigma * std::f32::consts::SQRT_2));
        let alpha = 1.0 - (1.0 - total) / (1.0 - so_far).max(1e-4);
        so_far = total;
        push(spread + reach.round() as i32, alpha);
    }
    out
}

/// One row of an Input as it is drawn: characters `start..start + len` of the value.
struct InputRow {
    start: usize,
    len: usize,
    /// It carries on a line that was too long for one row, so it is indented.
    continued: bool,
}

/// How far the rows after the first of a wrapped line are indented: room for the wrap marker and a space after it.
fn wrap_indent(marker: &str, fonts: &mut Fonts, key: FontKey, size: u16) -> f32 {
    if marker.is_empty() {
        0.0
    } else {
        fonts.text_width(key, size, marker) + fonts.text_width(key, size, " ")
    }
}

/// Splits an Input's value into the rows it is drawn in, and gives where each character starts on its row (measured
/// from the left of the content box, so a row's indent is in it). A row is a line of the value, or with `wrap_width`
/// a piece of one that fits: it breaks after the last space that fits, or inside a word that is wider than a row.
/// `boundaries` gives where each character of a line starts, as `Fonts::boundaries` does.
fn input_rows(value: &str, wrap_width: Option<f32>, indent: f32, boundaries: &mut dyn FnMut(&str) -> Vec<f32>) -> (Vec<InputRow>, Vec<Vec<f32>>) {
    let mut rows = Vec::new();
    let mut columns = Vec::new();
    let mut line_start = 0;
    for line in value.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let n = chars.len();
        let b = boundaries(line);
        let mut start = 0;
        loop {
            let continued = start > 0;
            let lead = if continued { indent } else { 0.0 };
            let mut end = n;
            if let Some(width) = wrap_width {
                let limit = width - lead;
                if b[n] - b[start] > limit {
                    // As many characters as fit (at least one), then back to just after the last space among them.
                    end = (start + 1..=n).take_while(|&i| b[i] - b[start] <= limit).last().unwrap_or(start + 1);
                    if let Some(after_space) = (start + 1..=end).rev().find(|&k| chars[k - 1] == ' ') {
                        end = after_space;
                    }
                }
            }
            rows.push(InputRow { start: line_start + start, len: end - start, continued });
            columns.push((start..=end).map(|i| lead + b[i] - b[start]).collect());
            if end == n {
                break;
            }
            start = end;
        }
        line_start += n + 1;
    }
    (rows, columns)
}

/// The width a child of a Stack may use. In a horizontal stack, earlier siblings have already taken some.
fn child_avail(orientation: Orientation, content_avail: i32, used_along: i32) -> i32 {
    match orientation {
        Orientation::Vertical => content_avail,
        Orientation::Horizontal => (content_avail - used_along).max(0),
    }
}

/// Wraps text to the content width. Returns the lines and the line metrics they are laid out with.
fn text_lines(text: &str, style: &TextStyle, content_avail: i32, fonts: &mut Fonts) -> (Vec<String>, LineMetrics) {
    let (key, size) = (font_key(style), style.font_size);
    let metrics = fonts.line_metrics(key, size);
    let space_w = fonts.text_width(key, size, " ");
    let lines = wrap(text, content_avail as f32, |word| fonts.text_width(key, size, word), space_w);
    (lines, metrics)
}

fn font_key(style: &TextStyle) -> FontKey {
    FontKey::new(style.font_family, style.font_weight, style.font_style)
}

/// `value * num / den`, rounded, and at least 1. Used to keep an image's aspect ratio.
fn scaled(value: i32, num: u32, den: u32) -> i32 {
    ((i64::from(value) * i64::from(num) + i64::from(den) / 2) / i64::from(den)).max(1) as i32
}

/// The size an image is drawn at inside the content box.
/// `explicit_w` and `explicit_h` are the content box dimensions the style asks for, with 0 meaning unset.
/// - Both set: the image is stretched to fit.
/// - One set: the other follows from the image's aspect ratio.
/// - Neither: the image's own size, shrunk (keeping its aspect ratio) if it is wider than `content_avail`.
fn image_size(image: &Image, explicit_w: i32, explicit_h: i32, content_avail: i32) -> (i32, i32) {
    match (explicit_w > 0, explicit_h > 0) {
        (true, true) => (explicit_w, explicit_h),
        (true, false) => (explicit_w, scaled(explicit_w, image.height, image.width)),
        (false, true) => (scaled(explicit_h, image.width, image.height), explicit_h),
        (false, false) => {
            if i64::from(image.width) > i64::from(content_avail) {
                (content_avail, scaled(content_avail, image.height, image.width))
            } else {
                (image.width as i32, image.height as i32)
            }
        }
    }
}

/// How big a stack's children are all together, ignoring any size the stack has itself: the width and height of the
/// content that is there to see. Only children in the flow count, and `room` is the space they are given.
fn stack_content_size(el: &Element, orientation: Orientation, room: Room, text_style: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    let gap = i32::from(el.style.gap);
    let (mut along, mut across) = (0, 0);
    for (i, child) in el.children.iter().filter(|c| c.style.visible && !c.is_placed()).enumerate() {
        if i > 0 {
            along += gap;
        }
        let fit = parent_fit(child, orientation, room);
        let (w, h) = outer_size_fit(child, child_avail(orientation, room.w, along), fit, text_style, fonts);
        let (main, cross) = match orientation {
            Orientation::Vertical => (h, w),
            Orientation::Horizontal => (w, h),
        };
        along += main;
        across = across.max(cross);
    }
    match orientation {
        Orientation::Vertical => (across, along),
        Orientation::Horizontal => (along, across),
    }
}

/// Size of the element's border box, given the width it may use (excluding its margin).
#[cfg(test)]
fn border_box_size(el: &Element, avail_w: i32, inherited: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    fonts.begin_pass();
    border_box_size_fit(el, avail_w, Fit::default(), inherited, fonts)
}

/// [`border_box_size`] with sizes imposed by `fit` in place of the style's own. The answer is remembered for the rest of
/// the layout pass, so measuring the same element at the same width again (which layout does at every level) is free.
fn border_box_size_fit(el: &Element, avail_w: i32, fit: Fit, inherited: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    let text_style = el.text_style(inherited);
    let key = (el.uid, avail_w, fit.w.unwrap_or(-1), fit.h.unwrap_or(-1), font_key(&text_style), text_style.font_size);
    if let Some(size) = fonts.measured(&key) {
        return size;
    }
    let size = measure(el, avail_w, fit, &text_style, fonts);
    fonts.remember(key, size);
    size
}

fn measure(el: &Element, avail_w: i32, fit: Fit, text_style: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    let text_style = *text_style;
    let style = &el.style;
    let border = px(style.border_size.resolve());
    let padding = px(style.padding.resolve());
    let chrome_w = border[1] + border[3] + padding[1] + padding[3];
    let chrome_h = border[0] + border[2] + padding[0] + padding[2];

    let limit = |v: i32, min: u16, max: u16| if v > 0 { clamp_len(v, min, max) } else { 0 };
    let explicit_w = limit(fit.w.filter(|&w| w > 0).unwrap_or_else(|| i32::from(style.size.width())), style.min_width, style.max_width);
    let explicit_h = limit(fit.h.filter(|&h| h > 0).unwrap_or_else(|| i32::from(style.size.height())), style.min_height, style.max_height);
    // Text wraps to the room it has, which a maximum width cuts short.
    let room_w = if explicit_w > 0 {
        explicit_w
    } else if style.max_width > 0 {
        avail_w.min(i32::from(style.max_width))
    } else {
        avail_w
    };
    let content_avail = (room_w - chrome_w).max(0);
    let room_h = (explicit_h > 0).then(|| (explicit_h - chrome_h).max(0));

    let (content_w, content_h) = match &el.kind {
        // Only children in the flow take room. Placed ones are laid out separately.
        ElementKind::Stack(orientation) | ElementKind::Button(orientation) => {
            stack_content_size(el, *orientation, Room { w: content_avail, h: room_h }, &text_style, fonts)
        }
        ElementKind::Text(text) => {
            let (lines, metrics) = text_lines(text, &text_style, content_avail, fonts);
            let (key, size) = (font_key(&text_style), text_style.font_size);
            let widest = lines.iter().map(|line| fonts.text_width(key, size, line)).fold(0.0, f32::max);
            (widest.ceil() as i32, lines.len() as i32 * metrics.height)
        }
        ElementKind::Rich(spans) => {
            let rich = layout_rich(spans, &text_style, content_avail as f32, fonts);
            (rich.widest().ceil() as i32, rich.lines.len() as i32 * rich.line_height)
        }
        ElementKind::Input(state) => {
            let (key, size) = (font_key(&text_style), text_style.font_size);
            let metrics = fonts.line_metrics(key, size);
            let shown = if state.value.is_empty() { state.placeholder.as_str() } else { state.value.as_str() };
            let widest = shown.split('\n').map(|line| fonts.text_width(key, size, line)).fold(0.0, f32::max);
            // Wide enough for a dozen digits at least, so an empty input isn't a sliver.
            let min_w = (INPUT_MIN_CHARS * fonts.text_width(key, size, "0")).ceil() as i32;
            if state.wrap {
                // As wide as the text, up to the room there is, and as many rows as that takes.
                let indent = wrap_indent(&state.wrap_marker, fonts, key, size);
                let wrap_width = (content_avail - INPUT_CARET_W).max(1) as f32;
                let (rows, _) = input_rows(&state.value, Some(wrap_width), indent, &mut |line| fonts.boundaries(key, size, line));
                ((widest.ceil() as i32 + INPUT_CARET_W).min(content_avail).max(min_w), rows.len() as i32 * metrics.height)
            } else {
                let rows = if state.kind == InputKind::Multiline { state.value.split('\n').count() as i32 } else { 1 };
                ((widest.ceil() as i32 + INPUT_CARET_W).max(min_w), rows * metrics.height)
            }
        }
        ElementKind::Image(image) => {
            let explicit_cw = if explicit_w > 0 { (explicit_w - chrome_w).max(0) } else { 0 };
            let explicit_ch = if explicit_h > 0 { (explicit_h - chrome_h).max(0) } else { 0 };
            image_size(image, explicit_cw, explicit_ch, content_avail)
        }
    };

    let w = if explicit_w > 0 { explicit_w } else { content_w + chrome_w };
    let h = if explicit_h > 0 { explicit_h } else { content_h + chrome_h };
    (clamp_len(w, style.min_width, style.max_width), clamp_len(h, style.min_height, style.max_height))
}

/// Size of the element including its margin, which is the space it takes up in its parent.
pub fn outer_size(el: &Element, avail_w: i32, inherited: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    fonts.begin_pass();
    outer_size_fit(el, avail_w, Fit::default(), inherited, fonts)
}

fn outer_size_fit(el: &Element, avail_w: i32, fit: Fit, inherited: &TextStyle, fonts: &mut Fonts) -> (i32, i32) {
    let margin = px(el.style.margin.resolve());
    let (w, h) = border_box_size_fit(el, (avail_w - margin[1] - margin[3]).max(0), fit, inherited, fonts);
    (w + margin[1] + margin[3], h + margin[0] + margin[2])
}

/// Draws laid-out rich text with its top-left at `(x, y)`: each piece in its span's font and color, lined up on a
/// shared baseline, and underlines and strikethroughs as thin boxes in the span's color.
fn emit_rich(rich: &RichLayout, x: i32, y: i32, text_style: &TextStyle, clip: Option<Rect>, out: &mut Vec<DrawCmd>) {
    let size = text_style.font_size;
    let shadow = text_style.text_shadow.is_visible().then_some(text_style.text_shadow);
    // A line this thick, so decorations stay visible as the text grows.
    let thickness = (i32::from(size) / 14).max(1);

    for (row, line) in rich.lines.iter().enumerate() {
        let top = y + row as i32 * rich.line_height;
        let baseline = top + rich.ascent;
        for piece in &line.pieces {
            let style = &rich.styles[piece.span];
            let left = x + piece.x.round() as i32;
            let width = (piece.x + piece.width).round() as i32 - piece.x.round() as i32;

            if let Some(text) = &piece.text {
                out.push(DrawCmd::Text {
                    x: left,
                    // Pieces in a face with a smaller ascent are moved down to meet the line's baseline.
                    y: top + rich.ascent - style.ascent,
                    text: text.clone(),
                    font: style.font,
                    font_size: size,
                    scale: 1.0,
                    color: style.color,
                    clip,
                    shadow,
                });
            }
            let mut decorate = |offset: i32| {
                out.push(DrawCmd::Box {
                    rect: Rect { x: left, y: baseline + offset, w: width, h: thickness },
                    background: style.color,
                    border: [0; 4],
                    border_color: Color::TRANSPARENT,
                    radii: [0; 4],
                    gradient: None,
                    clip,
                });
            };
            if style.underline {
                decorate(thickness); // Just under the baseline.
            }
            if style.strikethrough {
                decorate(-(i32::from(size) / 4)); // Through the middle of the lowercase letters.
            }
        }
    }
}

/// The siblings of a placed element that its anchors can point at, as they were last laid out.
struct Siblings {
    items: Vec<(String, Rect)>,
}

impl Neighbours for Siblings {
    fn rect_of(&self, id: &str) -> Option<Rect> {
        self.items.iter().find(|(name, _)| name == id).map(|(_, rect)| *rect)
    }
}

/// Where one axis of a placed element goes: what it is held against at each end (as coordinates), or the span it is
/// centered in.
struct AxisPlace {
    start: Option<i32>,
    end: Option<i32>,
    center: Option<Span>,
    /// Where it goes between the two when it has a size and both ends are held: 0.0 against the start.
    bias: f32,
}

impl AxisPlace {
    /// From `inset` values, which are measured in from the edges of `container`.
    fn from_insets(start: Option<i32>, end: Option<i32>, center: bool, container: Span) -> AxisPlace {
        AxisPlace {
            start: start.filter(|_| !center).map(|v| container.start + v),
            end: end.filter(|_| !center).map(|v| container.start + container.len - v),
            center: center.then_some(container),
            bias: 0.0,
        }
    }

    /// The room between its ends, which is what its content may fill: the whole container where an end is free.
    fn room(&self, container: Span, margins: i32) -> i32 {
        let start = self.start.unwrap_or(container.start);
        let end = self.end.unwrap_or(container.start + container.len);
        (end - start - margins).max(0)
    }

    /// Where the element's start edge goes, for the element's `size` and margins (`m_start` and `m_end`).
    fn position(&self, container: Span, size: i32, m_start: i32, m_end: i32) -> i32 {
        if let Some(span) = self.center {
            return span.start + (span.len - size - m_start - m_end) / 2 + m_start;
        }
        match (self.start, self.end) {
            (Some(start), Some(end)) => {
                let free = (end - m_end - size) - (start + m_start);
                start + m_start + (free as f32 * self.bias).round() as i32
            }
            (Some(start), None) => start + m_start,
            (None, Some(end)) => end - m_end - size,
            (None, None) => container.start + m_start,
        }
    }
}

/// Lays out an element that is not in its parent's flow (`Absolute`, `Fixed` or anchored), against `container`
/// (or the canvas, for `Fixed`). See [`Insets`](crate::style::Insets) and [`crate::anchor`] for the rules.
fn place_out_of_flow(el: &mut Element, container: Rect, neighbours: &Siblings, inherited: &TextStyle, fonts: &mut Fonts, out: &mut Vec<DrawCmd>, view: &mut View) {
    let pinned = el.style.position == Position::Fixed && !view.in_fixed;
    let container = if pinned {
        view.uses_viewport = true;
        view.viewport
    } else {
        container
    };
    if el.anchors.uses_screen() {
        view.uses_viewport = true;
    }

    let inset = el.style.inset;
    let [margin_top, margin_right, margin_bottom, margin_left] = px(el.style.margin.resolve());
    let (x_span, y_span) = (Span::of(container, true), Span::of(container, false));
    let (screen_x, screen_y) = (Span::of(view.viewport, true), Span::of(view.viewport, false));

    let axis = |anchors: &Anchors, x_axis: bool| -> AxisPlace {
        let (own, container, screen) = if x_axis { (&anchors.x, x_span, screen_x) } else { (&anchors.y, y_span, screen_y) };
        if own.is_empty() {
            return if x_axis {
                AxisPlace::from_insets(inset.left, inset.right, inset.center_x, container)
            } else {
                AxisPlace::from_insets(inset.top, inset.bottom, inset.center_y, container)
            };
        }
        let resolved = own.resolve(x_axis, container, screen, neighbours);
        AxisPlace { start: resolved.start, end: resolved.end, center: resolved.center, bias: own.bias() }
    };
    let (place_x, place_y) = (axis(&el.anchors, true), axis(&el.anchors, false));

    // The room the element has, which is what text in it wraps to.
    let room_w = place_x.room(x_span, margin_left + margin_right);
    let room_h = place_y.room(y_span, margin_top + margin_bottom);

    // A percentage or fill is a share of that room, and with no size and both ends held, the element stretches between them.
    let style = &el.style;
    let relative = |relative: Relative, set: bool, whole: i32, room: i32, held_both: bool| -> Option<i32> {
        if set {
            return None;
        }
        match relative {
            Relative::Percent(p) if p.is_finite() => Some((p.max(0.0) * whole as f32).round() as i32),
            Relative::Fill => Some(room),
            _ if held_both => Some(room),
            _ => None,
        }
    };
    let both_x = place_x.center.is_none() && place_x.start.is_some() && place_x.end.is_some();
    let both_y = place_y.center.is_none() && place_y.start.is_some() && place_y.end.is_some();
    let fit = Fit {
        w: relative(style.relative_width, style.size.width() > 0, (container.w - margin_left - margin_right).max(0), room_w, both_x),
        h: relative(style.relative_height, style.size.height() > 0, (container.h - margin_top - margin_bottom).max(0), room_h, both_y),
    };
    let (w, h) = border_box_size_fit(el, room_w, fit, inherited, fonts);

    let x = place_x.position(x_span, w, margin_left, margin_right);
    let y = place_y.position(y_span, h, margin_top, margin_bottom);

    // `layout` wants the corner of the margin box, and the width that box may use. The size is what was just worked out.
    let fit = Fit { w: Some(w), h: Some(h) };
    if pinned {
        // Fixed elements don't scroll, so their commands go in their own list (kept in order, drawn last).
        let mut commands = Vec::new();
        let (outer_clip, outer_fixed) = (view.clip.take(), view.in_fixed);
        let (fades_before, boxes_before, transforms_before) = (view.fades.len(), view.boxes.len(), view.transforms.len());
        view.in_fixed = true;
        layout_fit(el, x - margin_left, y - margin_top, w + margin_left + margin_right, fit, inherited, fonts, &mut commands, view);
        view.in_fixed = outer_fixed;
        view.clip = outer_clip;
        // The commands made here are about to be appended to the fixed list, so the fades recorded for them move with
        // them: their scrolling ranges become fixed ones, at the place the commands go.
        let start = view.fixed.len();
        for fade in &mut view.fades[fades_before..] {
            for range in fade.out.drain(..) {
                fade.fixed.push(start + range.start..start + range.end);
            }
        }
        for record in &mut view.boxes[boxes_before..] {
            if !record.fixed {
                record.index += start;
                record.fixed = true;
            }
        }
        for transform in &mut view.transforms[transforms_before..] {
            for part in &mut transform.parts {
                if !part.fixed {
                    part.range = start + part.range.start..start + part.range.end;
                    part.fixed = true;
                }
            }
        }
        view.fixed.extend(commands);
    } else {
        layout_fit(el, x - margin_left, y - margin_top, w + margin_left + margin_right, fit, inherited, fonts, out, view);
    }
}

/// Lays out the children of a stack that are placed against something, in the order their anchors need (an element
/// after the siblings it is attached to).
fn place_children(children: &mut [Box<Element>], container: Rect, inherited: &TextStyle, fonts: &mut Fonts, out: &mut Vec<DrawCmd>, view: &mut View) {
    let placed = |c: &Element| c.style.visible && c.is_placed();
    if !children.iter().any(|c| placed(c)) {
        return;
    }
    let needs_siblings = children.iter().any(|c| placed(c) && c.anchors.siblings().next().is_some());
    if !needs_siblings {
        let none = Siblings { items: Vec::new() };
        for child in children.iter_mut().filter(|c| placed(c)) {
            place_out_of_flow(child, container, &none, inherited, fonts, out, view);
        }
        return;
    }

    // Anchors can point at any visible sibling, so remember where each is and update it as elements are placed.
    let mut siblings = Siblings { items: children.iter().map(|c| (c.id.clone(), c.rect)).collect() };
    for (i, child) in children.iter().enumerate() {
        if !child.style.visible {
            siblings.items[i].0.clear(); // A hidden sibling isn't there to be attached to.
        }
    }
    let indices: Vec<usize> = (0..children.len()).filter(|&i| placed(&children[i])).collect();
    let items: Vec<(&str, Option<&Anchors>)> = indices.iter().map(|&i| (children[i].id.as_str(), Some(&children[i].anchors))).collect();
    let order = placement_order(&items);
    for position in order {
        let i = indices[position];
        place_out_of_flow(&mut children[i], container, &siblings, inherited, fonts, out, view);
        siblings.items[i].1 = children[i].rect;
    }
}

/// Draws an Input's text, selection and caret into its content box, scrolling the text so the caret stays inside it.
/// The text is clipped to the box, since a value can be wider or taller than it. `(origin_x, origin_y)` is the
/// top-left of the element's border box, which is what the mouse is measured from when the text is clicked.
#[allow(clippy::too_many_arguments)]
fn layout_input(
    state: &mut crate::text_input::InputState,
    content: Rect,
    origin: (i32, i32),
    focused: bool,
    selection_color: Color,
    text_style: &TextStyle,
    fonts: &mut Fonts,
    out: &mut Vec<DrawCmd>,
    outer_clip: Option<Rect>,
) {
    let (key, size) = (font_key(text_style), text_style.font_size);
    let metrics = fonts.line_metrics(key, size);
    let indent = wrap_indent(&state.wrap_marker, fonts, key, size);
    let wrap_width = state.wrap.then(|| (content.w - INPUT_CARET_W).max(1) as f32);
    let chars: Vec<char> = state.value.chars().collect();

    // Where each character starts on its row. This is what turns the caret and the selection into places on the
    // screen, and (kept in `geometry`) a click into a place in the text.
    let (rows, columns) = input_rows(&state.value, wrap_width, indent, &mut |line| fonts.boundaries(key, size, line));

    // The caret is on the last row that starts at or before it, so at a break it is at the start of the next row.
    let caret_row = rows.iter().rposition(|row| row.start <= state.caret).unwrap_or(0);
    let caret_x = columns[caret_row][(state.caret - rows[caret_row].start).min(rows[caret_row].len)].round() as i32;
    let widest = if state.wrap { 0 } else { columns.iter().map(|c| c.last().copied().unwrap_or(0.0).ceil() as i32).max().unwrap_or(0) };

    let max_scroll_x = (widest + INPUT_CARET_W - content.w).max(0);
    if caret_x - state.scroll_x > content.w - INPUT_CARET_W {
        state.scroll_x = caret_x - content.w + INPUT_CARET_W;
    }
    state.scroll_x = state.scroll_x.min(caret_x).clamp(0, max_scroll_x);

    let visible_rows = (content.h / metrics.height).max(1) as usize;
    let mut first_row = state.scroll_line.max(0) as usize;
    if caret_row < first_row {
        first_row = caret_row;
    } else if caret_row >= first_row + visible_rows {
        first_row = caret_row + 1 - visible_rows;
    }
    first_row = first_row.min(rows.len().saturating_sub(visible_rows));
    state.scroll_line = first_row as i32;

    state.geometry = crate::text_input::Geometry {
        content_dx: content.x - origin.0,
        content_dy: content.y - origin.1,
        line_height: metrics.height,
        first_row,
        scroll_x: state.scroll_x,
        columns: columns.clone(),
        row_starts: rows.iter().map(|row| row.start).collect(),
    };

    let clip = Some(outer_clip.map_or(content, |c| content.intersect(c)));
    let text_cmd = |x: i32, y: i32, text: &str, color: Color| DrawCmd::Text {
        x,
        y,
        text: text.to_string(),
        font: key,
        font_size: size,
        scale: 1.0,
        color,
        // Cut off at the edge of the box, and at whatever the box itself is cut off by.
        clip,
        shadow: text_style.text_shadow.is_visible().then_some(text_style.text_shadow),
    };

    // The selection goes behind the text, one box per row it covers.
    if let Some((start, end)) = state.selection().filter(|_| focused) {
        for (row, r) in rows.iter().enumerate() {
            let (from, to) = (start.max(r.start), end.min(r.start + r.len));
            if row >= first_row && row < first_row + visible_rows && from < to {
                let x0 = columns[row][from - r.start].round() as i32;
                let x1 = columns[row][to - r.start].round() as i32;
                out.push(DrawCmd::Box {
                    rect: Rect { x: content.x - state.scroll_x + x0, y: content.y + (row - first_row) as i32 * metrics.height, w: x1 - x0, h: metrics.height },
                    background: selection_color,
                    border: [0; 4],
                    border_color: Color::TRANSPARENT,
                    radii: [0; 4],
                    gradient: None,
                    clip,
                });
            }
        }
    }

    let dim = Color { a: text_style.foreground.a * 0.5, ..text_style.foreground };
    if state.value.is_empty() {
        if let Some(first) = state.placeholder.split('\n').next().filter(|p| !p.is_empty()) {
            out.push(text_cmd(content.x, content.y, first, dim));
        }
    } else {
        // Each row in runs of one color, placed where the caret and selection say those characters are.
        let color_at = |i: usize| state.highlights.iter().rev().find(|h| h.start <= i && i < h.end).map_or(text_style.foreground, |h| h.color);
        for (row, r) in rows.iter().enumerate().skip(first_row).take(visible_rows) {
            let y = content.y + (row - first_row) as i32 * metrics.height;
            if r.continued && !state.wrap_marker.is_empty() {
                out.push(text_cmd(content.x - state.scroll_x, y, &state.wrap_marker, dim));
            }
            let mut at = 0;
            while at < r.len {
                let color = color_at(r.start + at);
                let mut to = at + 1;
                while to < r.len && color_at(r.start + to) == color {
                    to += 1;
                }
                let run: String = chars[r.start + at..r.start + to].iter().collect();
                if run.chars().any(|c| c != ' ') {
                    out.push(text_cmd(content.x - state.scroll_x + columns[row][at].round() as i32, y, &run, color));
                }
                at = to;
            }
        }
    }

    // The caret blinks nowhere and shows only while there is no selection to show instead.
    if focused && state.selection().is_none() {
        out.push(DrawCmd::Box {
            rect: Rect {
                x: content.x + caret_x - state.scroll_x,
                y: content.y + (caret_row - first_row) as i32 * metrics.height,
                w: INPUT_CARET_W,
                h: metrics.height,
            },
            background: text_style.foreground,
            border: [0; 4],
            border_color: Color::TRANSPARENT,
            radii: [0; 4],
            gradient: None,
            clip: outer_clip,
        });
    }
}

/// Appends draw commands for `el` and its descendants, and records each element's `rect` as it goes.
/// `(x, y)` is the top-left of the element's margin box, and `avail_w` is the width its margin box may use.
pub fn layout(el: &mut Element, x: i32, y: i32, avail_w: i32, inherited: &TextStyle, fonts: &mut Fonts, out: &mut Vec<DrawCmd>, view: &mut View) {
    fonts.begin_pass();
    layout_fit(el, x, y, avail_w, Fit::default(), inherited, fonts, out, view);
}

/// [`layout`], with the border box's size imposed by `fit` where it is set.
#[allow(clippy::too_many_arguments)]
fn layout_fit(el: &mut Element, x: i32, y: i32, avail_w: i32, fit: Fit, inherited: &TextStyle, fonts: &mut Fonts, out: &mut Vec<DrawCmd>, view: &mut View) {
    // Moving an element moves what is in it and where the mouse finds it, but nothing else.
    let (shift_x, shift_y) = el.translate();
    let (x, y) = (x + shift_x.round() as i32, y + shift_y.round() as i32);
    let opacity = el.opacity();
    let (out_start, fixed_start) = (out.len(), view.fixed.len());
    // The clip the element is inside, which scaling it must not move.
    let outer_clip_for_scale = view.clip;

    let text_style = el.text_style(inherited);
    let margin = px(el.style.margin.resolve());
    let border = px(el.style.border_size.resolve());
    let padding = px(el.style.padding.resolve());

    let (w, h) = border_box_size_fit(el, (avail_w - margin[1] - margin[3]).max(0), fit, inherited, fonts);
    let rect = Rect { x: x + margin[3], y: y + margin[0], w, h };
    el.rect = rect;

    let radii = fit_radii(el.style.radii(), w, h);
    let gradient = el.style.gradient;

    if let Some(shadow) = el.style.box_shadow.filter(BoxShadow::is_visible) {
        emit_shadow(&shadow, rect, radii, view.clip, out);
    }
    // The frame that is drawn can differ from the one layout reserved room for (a hover border), and is drawn inside.
    let painted_border = el.painted_border(border);
    if gradient.is_some() || el.background().a > 0.0 || (painted_border.iter().any(|&b| b > 0) && el.border_color().a > 0.0) {
        // A box with a gradient keeps its colours in the gradient, so only a plain one can be recoloured in place.
        if gradient.is_none() {
            view.boxes.push(BoxRecord { uid: el.uid, index: out.len(), fixed: false });
        }
        out.push(DrawCmd::Box {
            rect,
            background: el.background(),
            border: painted_border,
            border_color: el.border_color(),
            radii,
            gradient,
            clip: view.clip,
        });
    }

    // The content box.
    let cx = rect.x + border[3] + padding[3];
    let cy = rect.y + border[0] + padding[0];
    let content_w = (w - border[1] - border[3] - padding[1] - padding[3]).max(0);
    let content_h = (h - border[0] - border[2] - padding[0] - padding[2]).max(0);

    match el.kind {
        ElementKind::Stack(orientation) | ElementKind::Button(orientation) => {
            let padding_box = Rect { x: rect.x + border[3], y: rect.y + border[0], w: w - border[1] - border[3], h: h - border[0] - border[2] };
            let outer_clip = view.clip;
            // A height that came from the style or the parent is something a child's percentage can be a share of.
            // One that came from the children isn't.
            let height_is_set = fit.h.is_some_and(|h| h > 0) || el.style.size.height() > 0;
            let room = Room { w: content_w, h: height_is_set.then_some(content_h) };

            // A stack that clips cuts its children off at its padding box, and one that scrolls also moves them by how
            // far it is scrolled. How far it can be is how much of what is there doesn't fit.
            let (mut offset_x, mut offset_y) = (0, 0);
            if el.style.overflow != Overflow::Visible {
                let scrolls = el.style.overflow == Overflow::Scroll;
                let (total_w, total_h) = stack_content_size(el, orientation, room, &text_style, fonts);
                let at_end = el.scroll.y >= el.scroll.max_y;
                el.scroll.max_x = if scrolls { (total_w - content_w).max(0) } else { 0 };
                el.scroll.max_y = if scrolls { (total_h - content_h).max(0) } else { 0 };
                if el.style.stick_to_end && at_end {
                    el.scroll.y = el.scroll.max_y; // It was at the end, so it stays there as the content grows.
                }
                el.scroll.x = el.scroll.x.clamp(0, el.scroll.max_x);
                el.scroll.y = el.scroll.y.clamp(0, el.scroll.max_y);
                (offset_x, offset_y) = (el.scroll.x, el.scroll.y);
                view.clip = Some(outer_clip.map_or(padding_box, |c| padding_box.intersect(c)));
            }

            // Each child's size first, since aligning needs the total as well as each one.
            let vertical = orientation == Orientation::Vertical;
            let gap = i32::from(el.style.gap);
            let (align_x, align_y) = (el.style.align_x, el.style.align_y);
            let mut fits: Vec<Fit> = Vec::with_capacity(el.children.len());
            let mut sizes: Vec<(i32, i32)> = Vec::with_capacity(el.children.len());
            let mut along = 0;
            let mut total_weight = 0.0f32;
            for child in el.children.iter().filter(|c| c.style.visible && !c.is_placed()) {
                if !sizes.is_empty() {
                    along += gap;
                }
                let fit = parent_fit(child, orientation, room);
                let size = outer_size_fit(child, child_avail(orientation, content_w, along), fit, &text_style, fonts);
                along += if vertical { size.1 } else { size.0 };
                total_weight += weight_of(child, orientation);
                fits.push(fit);
                sizes.push(size);
            }

            // What is left over along the stack is shared out by weight. A stack whose length comes from its children
            // has nothing left over, so this only does anything where the stack has room to spare.
            let spare = (if vertical { content_h } else { content_w }) - along;
            if total_weight > 0.0 && spare > 0 {
                let (mut given, mut seen, mut used) = (0, 0.0f32, 0);
                for (i, child) in el.children.iter().filter(|c| c.style.visible && !c.is_placed()).enumerate() {
                    if i > 0 {
                        used += gap;
                    }
                    let weight = weight_of(child, orientation);
                    if weight > 0.0 {
                        seen += weight;
                        // The last one takes whatever rounding left, so the whole of the room is used.
                        let share = if seen >= total_weight { spare - given } else { (spare as f32 * weight / total_weight) as i32 };
                        given += share;
                        let m = px(child.style.margin.resolve());
                        let main_margin = if vertical { m[0] + m[2] } else { m[1] + m[3] };
                        let main = (if vertical { sizes[i].1 } else { sizes[i].0 }) - main_margin + share;
                        if vertical {
                            fits[i].h = Some(main);
                        } else {
                            fits[i].w = Some(main);
                        }
                        sizes[i] = outer_size_fit(child, child_avail(orientation, content_w, used), fits[i], &text_style, fonts);
                    }
                    used += if vertical { sizes[i].1 } else { sizes[i].0 };
                }
                along += given;
            }

            // `along` is now the length of the run, so the room left over on the main axis is what is not taken.
            let (mut x, mut y) = (cx - offset_x, cy - offset_y);
            match orientation {
                Orientation::Vertical => y += align_y.offset(content_h - along),
                Orientation::Horizontal => x += align_x.offset(content_w - along),
            }
            let mut along = 0;
            for ((child, &(cw, ch)), &fit) in el.children.iter_mut().filter(|c| c.style.visible && !c.is_placed()).zip(&sizes).zip(&fits) {
                let avail = child_avail(orientation, content_w, along);
                // A child can pick its own place across the stack.
                let own = child.style.align_self;
                match orientation {
                    Orientation::Vertical => {
                        let at = own.unwrap_or(align_x).offset(content_w - cw);
                        layout_fit(child, x + at, y, avail, fit, &text_style, fonts, out, view);
                        y += ch + gap;
                        along += ch + gap;
                    }
                    Orientation::Horizontal => {
                        let at = own.unwrap_or(align_y).offset(content_h - ch);
                        layout_fit(child, x, y + at, avail, fit, &text_style, fonts, out, view);
                        x += cw + gap;
                        along += cw + gap;
                    }
                }
            }

            // Then the placed ones, against this element's padding box (the inside of its border).
            // They come after, so they draw over the children in the flow. They don't scroll with the content.
            place_children(&mut el.children, padding_box, &text_style, fonts, out, view);
            view.clip = outer_clip;
        }
        ElementKind::Text(ref text) => {
            let (lines, metrics) = text_lines(text, &text_style, content_w, fonts);
            let (key, size) = (font_key(&text_style), text_style.font_size);
            for (i, line) in lines.into_iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                // Each line sits in the room there is, by the text alignment (Start needs no measuring).
                let dx = match text_style.text_align {
                    Align::Start => 0,
                    align => align.offset(content_w - fonts.text_width(key, size, &line).ceil() as i32),
                };
                out.push(DrawCmd::Text {
                    x: cx + dx,
                    y: cy + i as i32 * metrics.height,
                    text: line,
                    font: key,
                    font_size: size,
                    scale: 1.0,
                    color: text_style.foreground,
                    clip: view.clip,
                    shadow: text_style.text_shadow.is_visible().then_some(text_style.text_shadow),
                });
            }
        }
        ElementKind::Rich(ref spans) => {
            let rich = layout_rich(spans, &text_style, content_w as f32, fonts);
            emit_rich(&rich, cx, cy, &text_style, view.clip, out);
            el.span_hits.clear();
            for (row, line) in rich.lines.iter().enumerate() {
                let top = cy + row as i32 * rich.line_height;
                for piece in &line.pieces {
                    let left = cx + piece.x.round() as i32;
                    let width = (piece.x + piece.width).round() as i32 - piece.x.round() as i32;
                    el.span_hits.push((Rect { x: left, y: top, w: width, h: rich.line_height }, piece.span));
                }
            }
        }
        ElementKind::Input(ref mut state) => {
            let content = Rect { x: cx, y: cy, w: content_w, h: content_h };
            let focused = el.interaction.focused;
            layout_input(state, content, (rect.x, rect.y), focused, el.style.selection_color, &text_style, fonts, out, view.clip);
        }
        ElementKind::Image(ref image) => {
            // The content box sits inside the border and padding, so its corners are less round than the border box's
            // by that much.
            let inset = border.iter().max().unwrap() + padding.iter().max().unwrap();
            let content_half = content_w.min(content_h) / 2;
            out.push(DrawCmd::Image {
                rect: Rect { x: cx, y: cy, w: content_w, h: content_h },
                image: image.clone(),
                radii: radii.map(|r| (r - inset).max(0).min(content_half)),
                opacity: 1.0,
                filter: el.style.image_filter,
                clip: view.clip,
            });
        }
    }

    emit_widget(el, rect, border, padding, &text_style, view.clip, out);

    // Everything this element and what is in it drew is made as see-through as the element is.
    if opacity < 1.0 {
        fade(&mut out[out_start..], opacity);
        fade(&mut view.fixed[fixed_start..], opacity);
        view.fades.push(Fade { uid: el.uid, opacity, out: vec![out_start..out.len()], fixed: vec![fixed_start..view.fixed.len()] });
    }

    // Plain text is recorded, so a change of its colour can recolour what it drew (see `Paint`).
    if matches!(el.kind, ElementKind::Text(_)) && el.children.is_empty() && matches!(el.widget, Widget::None) {
        view.paints.push(Paint {
            uid: el.uid,
            applied: text_style.foreground,
            out: vec![out_start..out.len()],
            fixed: vec![fixed_start..view.fixed.len()],
        });
    }

    // An element that moves by itself is recorded, so a change of its offset can move what it drew (see `Shift`).
    if el.animation.is_some() || el.style.transition.duration > 0.0 {
        view.shifts.push(Shift {
            uid: el.uid,
            applied: (shift_x.round() as i32, shift_y.round() as i32),
            out: vec![out_start..out.len()],
            fixed: vec![fixed_start..view.fixed.len()],
            outer_clip: outer_clip_for_scale,
        });
    }

    // And as big as it is scaled to be, about its center, with the boxes the mouse finds following it.
    let k = el.scale();
    if (k - 1.0).abs() > 1e-3 {
        let (cx, cy) = (rect.x as f32 + rect.w as f32 / 2.0, rect.y as f32 + rect.h as f32 / 2.0);
        let outer = outer_clip_for_scale;
        // What is drawn before the scale is kept, so a new scale can be applied to it (see `Transform`).
        let mut parts = Vec::new();
        if out.len() > out_start {
            parts.push(Part { fixed: false, range: out_start..out.len(), pre: out[out_start..].to_vec() });
        }
        if view.fixed.len() > fixed_start {
            parts.push(Part { fixed: true, range: fixed_start..view.fixed.len(), pre: view.fixed[fixed_start..].to_vec() });
        }
        let mut rects = Vec::new();
        collect_rects(el, &mut rects);
        for cmd in &mut out[out_start..] {
            cmd.scaled_about(cx, cy, k, outer);
        }
        for cmd in &mut view.fixed[fixed_start..] {
            cmd.scaled_about(cx, cy, k, outer);
        }
        scale_rects(el, cx, cy, k);
        view.transforms.push(Transform { uid: el.uid, k, centre: (cx, cy), outer_clip: outer, parts, rects, nested: false });
    }
}

/// Scales the boxes `el` and what is in it were laid out in, about `(cx, cy)`, so hit-testing follows the drawing.
pub(crate) fn scale_rects(el: &mut Element, cx: f32, cy: f32, k: f32) {
    let edge = |v: i32, c: f32| (c + (v as f32 - c) * k).round() as i32;
    let r = el.rect;
    let (x0, y0, x1, y1) = (edge(r.x, cx), edge(r.y, cy), edge(r.x + r.w, cx), edge(r.y + r.h, cy));
    el.rect = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    for child in &mut el.children {
        scale_rects(child, cx, cy, k);
    }
}

/// What a Switch and a Select draw on top of what they are made of: the knob that slides, and the arrow that says a Select opens.
fn emit_widget(el: &Element, rect: Rect, border: [i32; 4], padding: [i32; 4], text: &TextStyle, clip: Option<Rect>, out: &mut Vec<DrawCmd>) {
    let solid = |rect: Rect, color: Color, radius: i32| DrawCmd::Box { rect, background: color, border: [0; 4], border_color: Color::TRANSPARENT, radii: [radius; 4], gradient: None, clip };
    match el.widget {
        Widget::None | Widget::Modal(_) => {}
        Widget::Switch(_) => {
            // A circle that fills the track less its border and a little room, sliding from one end to the other.
            let inset = border.iter().max().copied().unwrap_or(0) + 3;
            let d = (rect.h - 2 * inset).max(2).min((rect.w - 2 * inset).max(2));
            let (left, right) = (rect.x + inset, rect.x + rect.w - inset - d);
            let x = left + ((right - left) as f32 * el.knob.clamp(0.0, 1.0)).round() as i32;
            out.push(solid(Rect { x, y: rect.y + (rect.h - d) / 2, w: d, h: d }, text.foreground, d / 2));
        }
        Widget::Select(_) => {
            // A small downward triangle at the right of the first row, in rows one pixel tall.
            let Some(row) = el.children.iter().find(|c| c.style.visible) else { return };
            let _ = padding;
            let cx = rect.x + rect.w - border[1] - 12;
            let top = row.rect.y + row.rect.h / 2 - 2;
            for i in 0..5 {
                let w = 9 - 2 * i;
                out.push(solid(Rect { x: cx - w / 2, y: top + i, w, h: 1 }, text.foreground, 0));
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{Align, Color, FontFamily, FontStyle, WEIGHT_BOLD};

    const WIDE: i32 = 10_000;
    const SANS: FontKey = FontKey::regular(FontFamily::Sans);
    const MONO: FontKey = FontKey::regular(FontFamily::Mono);

    fn sized(w: u16, h: u16) -> Element {
        let mut el = Element::stack(Orientation::Vertical);
        el.style.size.x = Some(w);
        el.style.size.y = Some(h);
        el.style.background = Color::WHITE;
        el
    }

    fn mono_text(text: &str) -> Element {
        let mut el = Element::text(text);
        el.style.font_family = Some(FontFamily::Mono);
        el
    }

    fn image(w: u32, h: u32) -> Element {
        Element::image(Image::from_rgba(w, h, vec![255; (w * h * 4) as usize]).unwrap())
    }

    const VIEWPORT_H: i32 = 600;

    fn run(root: &mut Element, avail_w: i32, fonts: &mut Fonts) -> Vec<DrawCmd> {
        run_with_fixed(root, avail_w, fonts).0
    }

    /// Lays out with a canvas `avail_w` wide and 600 tall, and returns the scrolling commands and the fixed ones.
    fn run_with_fixed(root: &mut Element, avail_w: i32, fonts: &mut Fonts) -> (Vec<DrawCmd>, Vec<DrawCmd>) {
        let mut cmds = Vec::new();
        let mut fixed = Vec::new();
        let mut view = View::new(Rect { x: 0, y: 0, w: avail_w, h: VIEWPORT_H }, &mut fixed);
        layout(root, 0, 0, avail_w, &TextStyle::default(), fonts, &mut cmds, &mut view);
        (cmds, fixed)
    }

    fn placed(position: Position, w: u16, h: u16) -> Element {
        let mut el = sized(w, h);
        el.style.position = position;
        el
    }

    fn rects(cmds: &[DrawCmd]) -> Vec<Rect> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Box { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect()
    }

    fn lines(cmds: &[DrawCmd]) -> Vec<(i32, i32, &str)> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { x, y, text, .. } => Some((*x, *y, text.as_str())),
                _ => None,
            })
            .collect()
    }

    fn image_rects(cmds: &[DrawCmd]) -> Vec<(Rect, i32)> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Image { rect, radii, .. } => Some((*rect, radii[0])),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn vertical_stack_places_children_in_order() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.padding.base = 10;
        root.add_child(sized(50, 20));
        root.add_child(sized(30, 40)).style.margin.base = 5;

        let cmds = run(&mut root, WIDE, &mut fonts);
        assert_eq!(
            rects(&cmds),
            vec![
                Rect { x: 10, y: 10, w: 50, h: 20 },
                Rect { x: 15, y: 35, w: 30, h: 40 }, // 10 + 20 + 5 margin
            ]
        );
        // Auto size: widest outer child (40) + padding, and 20 + 50 outer heights + padding.
        assert_eq!(border_box_size(&root, WIDE, &TextStyle::default(), &mut fonts), (50 + 20, 70 + 20));
    }

    #[test]
    fn gap_goes_between_children_and_not_after_the_last() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.gap = 6;
        root.add_child(sized(10, 10));
        root.add_child(sized(10, 10));
        root.add_child(sized(10, 10));
        let ys: Vec<i32> = rects(&run(&mut root, WIDE, &mut fonts)).iter().map(|r| r.y).collect();
        assert_eq!(ys, vec![0, 16, 32]);
        assert_eq!(border_box_size(&root, WIDE, &TextStyle::default(), &mut fonts), (10, 42), "two gaps, not three");
    }

    #[test]
    fn a_vertical_stack_aligns_children_across_and_the_run_along() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.size.x = Some(100);
        root.style.size.y = Some(100);
        root.style.align_x = Align::Center;
        root.style.align_y = Align::Center;
        root.style.gap = 10;
        root.add_child(sized(40, 20));
        root.add_child(sized(60, 20));

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        // 20 + 10 + 20 = 50 tall in 100: starts 25 down. 40 wide in 100 starts 30 in, and 60 wide 20 in.
        assert_eq!(found[0], Rect { x: 30, y: 25, w: 40, h: 20 });
        assert_eq!(found[1], Rect { x: 20, y: 55, w: 60, h: 20 });
    }

    #[test]
    fn a_horizontal_stack_aligns_the_other_way_and_end_goes_to_the_far_side() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Horizontal);
        root.style.size.x = Some(100);
        root.style.size.y = Some(50);
        root.style.align_x = Align::End;
        root.style.align_y = Align::Center;
        root.add_child(sized(30, 10));
        root.add_child(sized(20, 30));

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[0], Rect { x: 50, y: 20, w: 30, h: 10 });
        assert_eq!(found[1], Rect { x: 80, y: 10, w: 20, h: 30 });
    }

    #[test]
    fn alignment_does_nothing_when_the_content_does_not_fit() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.size.x = Some(20);
        root.style.size.y = Some(20);
        root.style.align_x = Align::Center;
        root.style.align_y = Align::Center;
        root.add_child(sized(40, 50));
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!((found[0].x, found[0].y), (0, 0));
    }

    #[test]
    fn horizontal_stack_advances_along_x() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Horizontal);
        root.add_child(sized(10, 10));
        root.add_child(sized(10, 10));
        assert_eq!(rects(&run(&mut root, WIDE, &mut fonts))[1].x, 10);
    }

    #[test]
    fn spacing_precedence() {
        use crate::style::Spacing;
        let s = Spacing { base: 1, x: Some(2), y: None, sides: None };
        assert_eq!(s.resolve(), [1, 2, 1, 2]);
        let s = Spacing { sides: Some([4, 3, 2, 1]), ..s };
        assert_eq!(s.resolve(), [4, 3, 2, 1]);
    }

    #[test]
    fn corner_radius_is_clamped_to_half_the_shorter_side() {
        let mut fonts = Fonts::new();
        let mut el = sized(40, 20);
        el.style.corner_radius = 500;
        match &run(&mut el, WIDE, &mut fonts)[0] {
            DrawCmd::Box { radii, .. } => assert_eq!(*radii, [10; 4]),
            other => panic!("expected a box, got {other:?}"),
        }
    }

    #[test]
    fn text_width_is_the_ceiling_of_its_drawn_width() {
        let mut fonts = Fonts::new();
        let metrics = fonts.line_metrics(SANS, 16);
        let width = fonts.text_width(SANS, 16, "Hello");
        let text = Element::text("Hello");
        assert_eq!(border_box_size(&text, WIDE, &TextStyle::default(), &mut fonts), (width.ceil() as i32, metrics.height));
    }

    #[test]
    fn proportional_text_is_narrower_for_narrow_letters() {
        let mut fonts = Fonts::new();
        let narrow = border_box_size(&Element::text("iiiiiiii"), WIDE, &TextStyle::default(), &mut fonts).0;
        let wide = border_box_size(&Element::text("MMMMMMMM"), WIDE, &TextStyle::default(), &mut fonts).0;
        assert!(narrow < wide);
    }

    #[test]
    fn text_wraps_to_the_available_width() {
        let mut fonts = Fonts::new();
        let metrics = fonts.line_metrics(MONO, 16);
        let nine_cols = (9.0 * fonts.text_width(MONO, 16, "m")).ceil() as i32;
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(mono_text("hello big world"));

        // Room for 9 columns: "hello big" fits, "world" wraps.
        let cmds = run(&mut root, nine_cols, &mut fonts);
        assert_eq!(lines(&cmds), vec![(0, 0, "hello big"), (0, metrics.height, "world")]);
        assert_eq!(border_box_size(&root, nine_cols, &TextStyle::default(), &mut fonts), (nine_cols, 2 * metrics.height));
    }

    #[test]
    fn text_wraps_inside_padding_and_a_fixed_width() {
        let mut fonts = Fonts::new();
        let six_cols = (6.0 * fonts.text_width(MONO, 16, "m")).ceil() as u16;
        let mut card = sized(six_cols + 8, 0); // 6 columns once 4px padding each side is removed.
        card.style.padding.base = 4;
        card.add_child(mono_text("one two three"));

        let cmds = run(&mut card, WIDE, &mut fonts);
        let found = lines(&cmds);
        assert_eq!(found.iter().map(|l| l.2).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert_eq!(found[0].0, 4); // Starts inside the padding.
    }

    #[test]
    fn image_uses_its_own_size_by_default() {
        let mut fonts = Fonts::new();
        let cmds = run(&mut image(40, 30), WIDE, &mut fonts);
        assert_eq!(image_rects(&cmds), vec![(Rect { x: 0, y: 0, w: 40, h: 30 }, 0)]);
    }

    #[test]
    fn image_keeps_its_aspect_ratio_when_only_one_side_is_set() {
        let mut fonts = Fonts::new();
        let mut wide_only = image(40, 30);
        wide_only.style.size.x = Some(80);
        assert_eq!(border_box_size(&wide_only, WIDE, &TextStyle::default(), &mut fonts), (80, 60));

        let mut tall_only = image(40, 30);
        tall_only.style.size.y = Some(15);
        assert_eq!(border_box_size(&tall_only, WIDE, &TextStyle::default(), &mut fonts), (20, 15));
    }

    #[test]
    fn image_stretches_when_both_sides_are_set() {
        let mut fonts = Fonts::new();
        let mut el = image(40, 30);
        el.style.size = crate::style::Spacing { base: 0, x: Some(10), y: Some(100), sides: None };
        assert_eq!(border_box_size(&el, WIDE, &TextStyle::default(), &mut fonts), (10, 100));
    }

    #[test]
    fn image_shrinks_to_the_available_width() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(image(200, 100));
        let cmds = run(&mut root, 50, &mut fonts);
        assert_eq!(image_rects(&cmds)[0].0, Rect { x: 0, y: 0, w: 50, h: 25 });
    }

    #[test]
    fn image_is_drawn_in_the_content_box() {
        let mut fonts = Fonts::new();
        let mut el = image(20, 20);
        el.style.padding.base = 3;
        el.style.border_size.base = 2;
        el.style.corner_radius = 8;
        // Border box is 30x30, so the radius stays 8, and the content box's is 8 - (2 border + 3 padding).
        let cmds = run(&mut el, WIDE, &mut fonts);
        assert_eq!(image_rects(&cmds), vec![(Rect { x: 5, y: 5, w: 20, h: 20 }, 3)]);
    }

    /// The text commands as `(text, color, font)`.
    fn text_styles(cmds: &[DrawCmd]) -> Vec<(&str, Color, FontKey)> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, color, font, .. } => Some((text.as_str(), *color, *font)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn text_inherits_the_foreground_of_its_ancestors() {
        let mut fonts = Fonts::new();
        let red = Color { r: 255, g: 0, b: 0, a: 1.0 };
        let green = Color { r: 0, g: 255, b: 0, a: 1.0 };

        let mut root = Element::stack(Orientation::Vertical);
        root.style.foreground = Some(red);
        let card = root.add_child(Element::stack(Orientation::Vertical));
        card.add_child(Element::text("deep")); // Two levels below the one that set the color.
        let own = card.add_child(Element::text("own"));
        own.style.foreground = Some(green);
        root.add_child(Element::text("sibling"));

        let cmds = run(&mut root, WIDE, &mut fonts);
        let colors: Vec<_> = text_styles(&cmds).iter().map(|t| (t.0, t.1)).collect();
        assert_eq!(colors, vec![("deep", red), ("own", green), ("sibling", red)]);
    }

    #[test]
    fn text_uses_the_canvas_defaults_when_nothing_sets_a_property() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(Element::text("plain"));
        let cmds = run(&mut root, WIDE, &mut fonts);
        assert_eq!(text_styles(&cmds), vec![("plain", Color::BLACK, SANS)]);
    }

    #[test]
    fn weight_style_family_and_size_are_inherited_and_can_be_overridden() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.font_weight = Some(WEIGHT_BOLD);
        root.style.font_style = Some(FontStyle::Italic);
        root.style.font_size = Some(30);
        root.add_child(Element::text("inherits"));
        let plain = root.add_child(Element::text("overrides"));
        plain.style.font_weight = Some(400);
        plain.style.font_family = Some(FontFamily::Mono);

        let cmds = run(&mut root, WIDE, &mut fonts);
        let bold_italic = FontKey { family: FontFamily::Sans, weight: 700, italic: true };
        let mono_italic = FontKey { family: FontFamily::Mono, weight: 400, italic: true };
        assert_eq!(text_styles(&cmds).iter().map(|t| t.2).collect::<Vec<_>>(), vec![bold_italic, mono_italic]);
        assert!(cmds.iter().all(|c| !matches!(c, DrawCmd::Text { font_size, .. } if *font_size != 30)));
    }

    #[test]
    fn inherited_text_properties_affect_the_parents_size() {
        let mut fonts = Fonts::new();
        let measure = |fonts: &mut Fonts, size: Option<u16>, weight: Option<u16>| {
            let mut root = Element::stack(Orientation::Vertical);
            root.style.font_size = size;
            root.style.font_weight = weight;
            root.add_child(Element::text("Measure this sentence"));
            border_box_size(&root, WIDE, &TextStyle::default(), fonts)
        };
        let normal = measure(&mut fonts, None, None);
        let bigger = measure(&mut fonts, Some(32), None);
        let bolder = measure(&mut fonts, None, Some(WEIGHT_BOLD));
        assert!(bigger.0 > normal.0 && bigger.1 > normal.1, "a larger inherited size makes the stack bigger");
        assert!(bolder.0 > normal.0, "bold is wider");
    }

    #[test]
    fn layout_records_each_elements_rect() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.padding.base = 10;
        root.add_child(sized(50, 20));
        root.add_child(sized(30, 40)).style.margin.base = 5;

        run(&mut root, WIDE, &mut fonts);
        assert_eq!(root.rect, Rect { x: 0, y: 0, w: 70, h: 90 });
        assert_eq!(root.children[0].rect, Rect { x: 10, y: 10, w: 50, h: 20 });
        assert_eq!(root.children[1].rect, Rect { x: 15, y: 35, w: 30, h: 40 });
    }

    /// A parent 200x100 with a 3px border and 10px padding, at (0, 0), holding one placed child.
    fn parent_with(child: Element) -> Element {
        let mut parent = sized(200, 100);
        parent.style.border_size.base = 3;
        parent.style.padding.base = 10;
        parent.add_child(child);
        parent
    }

    #[test]
    fn placed_elements_take_no_room_and_move_nothing() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(sized(50, 20));
        root.add_child(placed(Position::Absolute, 300, 300));
        root.add_child(placed(Position::Fixed, 300, 300));
        root.add_child(sized(50, 30));

        run(&mut root, WIDE, &mut fonts);
        assert_eq!(root.children[3].rect.y, 20, "the next flow child follows the first, not the placed ones");
        assert_eq!(border_box_size(&root, WIDE, &TextStyle::default(), &mut fonts), (50, 50), "and the parent's size ignores them");
    }

    #[test]
    fn absolute_is_placed_from_the_parents_padding_box() {
        let mut fonts = Fonts::new();
        let mut child = placed(Position::Absolute, 20, 20);
        child.style.inset.left = Some(5);
        child.style.inset.top = Some(7);
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        // Inside the 3px border, then the inset. (The 10px padding doesn't push it: it is a different box.)
        assert_eq!(parent.children[0].rect, Rect { x: 3 + 5, y: 3 + 7, w: 20, h: 20 });
    }

    #[test]
    fn right_and_bottom_anchor_to_the_far_edges() {
        let mut fonts = Fonts::new();
        let mut child = placed(Position::Absolute, 20, 20);
        child.style.inset.right = Some(4);
        child.style.inset.bottom = Some(6);
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        // The padding box is 194x94 from (3, 3).
        assert_eq!(parent.children[0].rect, Rect { x: 3 + 194 - 4 - 20, y: 3 + 94 - 6 - 20, w: 20, h: 20 });
    }

    #[test]
    fn two_opposite_sides_stretch_an_element_with_no_size() {
        let mut fonts = Fonts::new();
        let mut child = placed(Position::Absolute, 0, 0);
        child.style.inset = crate::style::Insets { left: Some(10), right: Some(20), top: Some(1), bottom: Some(2), ..Default::default() };
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        assert_eq!(parent.children[0].rect, Rect { x: 3 + 10, y: 3 + 1, w: 194 - 10 - 20, h: 94 - 1 - 2 });
        assert_eq!(parent.children[0].style.size.x, Some(0), "the stretch put the size back to 0 (auto), as it was");
    }

    #[test]
    fn with_a_size_the_left_and_top_win_over_the_far_sides() {
        let mut fonts = Fonts::new();
        let mut child = placed(Position::Absolute, 20, 20);
        child.style.inset = crate::style::Insets { left: Some(10), right: Some(10), top: Some(10), bottom: Some(10), ..Default::default() };
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        assert_eq!(parent.children[0].rect, Rect { x: 13, y: 13, w: 20, h: 20 });
    }

    #[test]
    fn centering_works_on_each_axis_and_includes_margins() {
        let mut fonts = Fonts::new();
        let mut child = placed(Position::Absolute, 20, 40);
        child.style.inset.center_x = true;
        child.style.inset.top = Some(0);
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        assert_eq!(parent.children[0].rect.x, 3 + (194 - 20) / 2);
        assert_eq!(parent.children[0].rect.y, 3);

        let mut child = placed(Position::Absolute, 20, 40);
        child.style.inset.center_y = true;
        child.style.margin.base = 4; // The margin box (28x48) is what gets centered.
        let mut parent = parent_with(child);
        run(&mut parent, WIDE, &mut fonts);
        assert_eq!(parent.children[0].rect.y, 3 + (94 - 48) / 2 + 4);
        assert_eq!(parent.children[0].rect.x, 3 + 4, "no inset on the other axis: at the start, past its margin");
    }

    #[test]
    fn placed_elements_draw_after_the_flow_children_so_they_are_on_top() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(placed(Position::Absolute, 10, 10)).style.background = Color { r: 1, g: 2, b: 3, a: 1.0 };
        root.add_child(sized(30, 30)); // Later in the tree, but in the flow.
        let cmds = run(&mut root, WIDE, &mut fonts);
        let colors: Vec<u8> = cmds.iter().map(|c| match c { DrawCmd::Box { background, .. } => background.r, _ => 0 }).collect();
        assert_eq!(colors, vec![255, 1]);
    }

    #[test]
    fn a_placed_element_can_hold_content_and_wraps_text_to_its_room() {
        let mut fonts = Fonts::new();
        let mut panel = placed(Position::Absolute, 0, 0);
        panel.style.inset = crate::style::Insets { left: Some(0), top: Some(0), right: Some(0), ..Default::default() };
        panel.style.padding.base = 5;
        panel.add_child(mono_text("aaa bbb ccc ddd eee fff"));
        let mut root = sized(100, 300);
        root.add_child(panel);
        let cmds = run(&mut root, WIDE, &mut fonts);
        assert!(lines(&cmds).len() > 1, "the text wrapped to the panel's 90px of content, not to the whole canvas");
        assert_eq!(root.children[0].rect.w, 100, "stretched to the parent");
    }

    #[test]
    fn fixed_is_placed_against_the_canvas_and_kept_apart() {
        let mut fonts = Fonts::new();
        let mut bar = placed(Position::Fixed, 40, 0);
        bar.style.inset = crate::style::Insets { right: Some(0), top: Some(0), bottom: Some(0), ..Default::default() };
        let mut parent = sized(10, 10); // Small and nowhere near the right edge, to show it isn't used.
        parent.add_child(bar);
        let (cmds, fixed) = run_with_fixed(&mut parent, 500, &mut fonts);

        assert_eq!(parent.children[0].rect, Rect { x: 460, y: 0, w: 40, h: VIEWPORT_H });
        assert_eq!(rects(&cmds).len(), 1, "only the parent is in the scrolling commands");
        assert_eq!(rects(&fixed), vec![Rect { x: 460, y: 0, w: 40, h: VIEWPORT_H }]);
    }

    #[test]
    fn fixed_inside_fixed_is_placed_against_the_outer_one() {
        let mut fonts = Fonts::new();
        let mut inner = placed(Position::Fixed, 10, 10);
        inner.style.inset.left = Some(5);
        inner.style.inset.top = Some(5);
        let mut outer = placed(Position::Fixed, 100, 100);
        outer.style.inset.left = Some(200);
        outer.style.inset.top = Some(50);
        outer.add_child(inner);
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(outer);
        let (_, fixed) = run_with_fixed(&mut root, 500, &mut fonts);

        assert_eq!(root.children[0].children[0].rect, Rect { x: 205, y: 55, w: 10, h: 10 });
        assert_eq!(rects(&fixed).len(), 2);
        assert_eq!(rects(&fixed)[0].w, 100, "the outer's background comes first, so the inner is over it");
    }

    fn span(text: &str, color: Option<Color>) -> crate::element::TextSpan {
        crate::element::TextSpan { text: text.to_string(), foreground: color, ..Default::default() }
    }

    fn mono_rich(spans: Vec<crate::element::TextSpan>) -> Element {
        let mut el = Element::rich(spans);
        el.style.font_family = Some(FontFamily::Mono);
        el
    }

    #[test]
    fn rich_text_draws_each_span_in_its_own_color() {
        let mut fonts = Fonts::new();
        let red = Color { r: 255, g: 0, b: 0, a: 1.0 };
        let mut el = mono_rich(vec![span("red ", Some(red)), span("plain", None)]);
        el.style.foreground = Some(Color::WHITE);
        let cmds = run(&mut el, WIDE, &mut fonts);
        let drawn: Vec<(&str, Color)> = cmds.iter().filter_map(|c| match c { DrawCmd::Text { text, color, .. } => Some((text.as_str(), *color)), _ => None }).collect();
        assert_eq!(drawn, vec![("red", red), ("plain", Color::WHITE)], "spaces draw nothing, the unset span inherits");
    }

    #[test]
    fn rich_text_wraps_as_one_sentence_and_takes_the_height_of_its_lines() {
        let mut fonts = Fonts::new();
        let metrics = fonts.line_metrics(MONO, 16);
        let nine = (9.0 * fonts.text_width(MONO, 16, "m")).ceil() as i32;
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(mono_rich(vec![span("hello ", None), span("big world", Some(Color::WHITE))]));
        let cmds = run(&mut root, nine, &mut fonts);
        let rows: Vec<(i32, String)> = cmds.iter().filter_map(|c| match c { DrawCmd::Text { y, text, .. } => Some((*y, text.clone())), _ => None }).collect();
        assert_eq!(rows, vec![(0, "hello".to_string()), (0, "big".to_string()), (metrics.height, "world".to_string())]);
        assert_eq!(border_box_size(&root, nine, &TextStyle::default(), &mut fonts).1, 2 * metrics.height);
    }

    #[test]
    fn underline_and_strikethrough_are_boxes_in_the_spans_color_that_run_across_spaces() {
        let mut fonts = Fonts::new();
        let blue = Color { r: 0, g: 0, b: 255, a: 1.0 };
        let underlined = crate::element::TextSpan { underline: true, foreground: Some(blue), ..span("two words", None) };
        let struck = crate::element::TextSpan { strikethrough: true, ..span(" gone", None) };
        let mut el = mono_rich(vec![underlined, struck]);
        let cmds = run(&mut el, WIDE, &mut fonts);
        let boxes: Vec<(Rect, Color)> = cmds.iter().filter_map(|c| match c { DrawCmd::Box { rect, background, .. } => Some((*rect, *background)).filter(|(r, _)| r.h < 4), _ => None }).collect();

        let underlines: Vec<_> = boxes.iter().filter(|(_, c)| *c == blue).collect();
        assert_eq!(underlines.len(), 3, "\"two\", the space, and \"words\"");
        let widths: i32 = underlines.iter().map(|(r, _)| r.w).sum();
        let text_width = fonts.text_width(MONO, 16, "two words").round() as i32;
        assert!((widths - text_width).abs() <= 2, "together they cover the text, with no gap at the space");
        assert_eq!(underlines[0].0.y, underlines[2].0.y, "on one line");

        let metrics = fonts.line_metrics(MONO, 16);
        let struck_through: Vec<_> = boxes.iter().filter(|(_, c)| *c != blue).collect();
        assert!(!struck_through.is_empty());
        assert!(struck_through.iter().all(|(r, _)| r.y < metrics.ascent && r.y > 0), "through the text, above the baseline");
    }

    #[test]
    fn rich_text_inside_a_scroller_is_clipped_and_gets_the_inherited_shadow() {
        let mut fonts = Fonts::new();
        let shadow = crate::style::TextShadow { color: Color { r: 0, g: 0, b: 0, a: 0.6 }, offset_x: 2, offset_y: 2 };
        let mut list = sized(100, 20);
        list.style.overflow = Overflow::Hidden;
        list.style.text_shadow = Some(shadow);
        list.add_child(mono_rich(vec![span("one ", None), span("two three four five", None)]));
        let cmds = run(&mut list, WIDE, &mut fonts);
        assert!(cmds.iter().filter(|c| matches!(c, DrawCmd::Text { .. })).all(|c| matches!(c, DrawCmd::Text { clip: Some(_), shadow: Some(s), .. } if *s == shadow)));
    }

    #[test]
    fn rich_text_values_can_be_read_and_replaced() {
        let mut el = Element::rich(vec![span("Hello, ", None), span("world", None)]);
        assert_eq!(el.text_value().as_deref(), Some("Hello, world"), "the spans put together");
        assert!(el.set_text("plain now"));
        assert_eq!(el.text_value().as_deref(), Some("plain now"));
        assert!(el.set_spans(vec![span("a", None)]));
        assert!(!Element::text("t").set_spans(vec![]), "only a rich element has spans");
    }

    #[test]
    fn the_span_under_a_point_is_found_after_layout() {
        let mut fonts = Fonts::new();
        let mut el = mono_rich(vec![span("ab", None), span("cd", None)]);
        assert_eq!(el.span_at(0, 0), None, "nothing before the first layout");
        run(&mut el, WIDE, &mut fonts);
        let first = el.span_hits[0].0;
        let last = el.span_hits.last().unwrap().0;
        assert_eq!(el.span_at(first.x, first.y), Some(0));
        assert_eq!(el.span_at(last.x + last.w - 1, last.y + last.h - 1), Some(1));
        assert_eq!(el.span_at(first.x - 1, first.y), None);
        assert_eq!(el.span_at(last.x + last.w + 5, last.y), None, "past the end of the text");
        assert_eq!(Element::text("t").span_at(0, 0), None);
    }

    #[test]
    fn setting_the_same_spans_again_costs_nothing() {
        let before = crate::dirty::revision();
        let mut el = Element::rich(vec![span("a", None)]);
        el.set_spans(vec![span("a", None)]);
        assert_eq!(crate::dirty::revision(), before, "no change, no redraw");
        el.set_spans(vec![span("b", None)]);
        assert_eq!(crate::dirty::revision(), before + 1);
    }

    fn shadows(cmds: &[DrawCmd]) -> Vec<Option<crate::style::TextShadow>> {
        cmds.iter().filter_map(|c| match c { DrawCmd::Text { shadow, .. } => Some(*shadow), _ => None }).collect()
    }

    #[test]
    fn text_has_no_shadow_by_default() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(Element::text("plain"));
        assert_eq!(shadows(&run(&mut root, WIDE, &mut fonts)), vec![None]);
    }

    #[test]
    fn a_shadow_is_inherited_like_the_text_color() {
        let mut fonts = Fonts::new();
        let shadow = crate::style::TextShadow { color: Color { r: 0, g: 0, b: 0, a: 0.5 }, offset_x: 2, offset_y: 3 };
        let mut root = Element::stack(Orientation::Vertical);
        root.style.text_shadow = Some(shadow);
        root.add_child(Element::text("one"));
        let inner = root.add_child(Element::stack(Orientation::Vertical));
        inner.add_child(Element::text("deeper"));
        let own = inner.add_child(Element::text("its own"));
        own.style.text_shadow = Some(crate::style::TextShadow::NONE); // Turned off just here.
        assert_eq!(shadows(&run(&mut root, WIDE, &mut fonts)), vec![Some(shadow), Some(shadow), None]);
    }

    #[test]
    fn a_fully_transparent_shadow_is_no_shadow() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        root.style.text_shadow = Some(crate::style::TextShadow { color: Color { r: 9, g: 9, b: 9, a: 0.0 }, offset_x: 2, offset_y: 2 });
        root.add_child(Element::text("x"));
        assert_eq!(shadows(&run(&mut root, WIDE, &mut fonts)), vec![None], "nothing for the rasterizer to check or draw");
    }

    #[test]
    fn invalid_image_buffers_are_rejected() {
        assert!(Image::from_rgba(2, 2, vec![0; 15]).is_none());
        assert!(Image::from_rgba(0, 2, vec![]).is_none());
        assert!(Image::from_rgba(2, 2, vec![0; 16]).is_some());
    }

    // ---- Opacity, movement, corners, shadows and gradients.

    fn box_cmds(cmds: &[DrawCmd]) -> Vec<(&Rect, &Color, &[i32; 4])> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Box { rect, background, radii, .. } => Some((rect, background, radii)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn opacity_multiplies_down_through_the_elements_inside() {
        let mut fonts = Fonts::new();
        let mut outer = sized(100, 100);
        outer.style.opacity = 0.5;
        let inner = outer.add_child(sized(20, 20));
        inner.style.opacity = 0.5;
        inner.add_child(Element::text("hi"));

        let cmds = run(&mut outer, WIDE, &mut fonts);
        let boxes = box_cmds(&cmds);
        assert!((boxes[0].1.a - 0.5).abs() < 1e-6, "the outer box");
        assert!((boxes[1].1.a - 0.25).abs() < 1e-6, "the inner box fades twice");
        match cmds.last().unwrap() {
            DrawCmd::Text { color, .. } => assert!((color.a - 0.25).abs() < 1e-6, "and so does the text in it"),
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn opacity_fades_images_gradients_and_fixed_children_too() {
        let mut fonts = Fonts::new();
        let mut root = sized(100, 100);
        root.style.opacity = 0.5;
        root.style.gradient = Some(crate::style::Gradient { from: Color::WHITE, to: Color::BLACK, angle: 180.0 });
        root.add_child(image(10, 10));
        let pinned = root.add_child(placed(Position::Fixed, 10, 10));
        pinned.style.background = Color::WHITE;

        let (cmds, fixed) = run_with_fixed(&mut root, WIDE, &mut fonts);
        match &cmds[0] {
            DrawCmd::Box { gradient, .. } => {
                let g = gradient.unwrap();
                assert_eq!((g.from.a, g.to.a), (0.5, 0.5));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&cmds[1], DrawCmd::Image { opacity, .. } if *opacity == 0.5));
        assert!(matches!(&fixed[0], DrawCmd::Box { background, .. } if background.a == 0.5), "a fixed child of a faded element fades");
    }

    #[test]
    fn a_fully_opaque_element_pays_nothing() {
        let mut fonts = Fonts::new();
        let mut root = sized(10, 10);
        let cmds = run(&mut root, WIDE, &mut fonts);
        assert_eq!(box_cmds(&cmds)[0].1.a, 1.0);
    }

    #[test]
    fn translation_moves_an_element_and_what_is_in_it_but_not_its_siblings() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        let moved = root.add_child(sized(20, 20));
        moved.style.translate_x = 7.0;
        moved.style.translate_y = -3.0;
        moved.add_child(sized(5, 5));
        root.add_child(sized(20, 20));

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[0], Rect { x: 7, y: -3, w: 20, h: 20 });
        assert_eq!(found[1], Rect { x: 7, y: -3, w: 5, h: 5 }, "the child goes along");
        assert_eq!(found[2], Rect { x: 0, y: 20, w: 20, h: 20 }, "the sibling doesn't notice");
        assert_eq!(root.children[0].rect, found[0], "and the mouse finds it where it is drawn");
    }

    #[test]
    fn each_corner_can_have_its_own_radius() {
        let mut fonts = Fonts::new();
        let mut el = sized(100, 50);
        el.style.corner_radius = 4;
        el.style.corner_radii = [Some(10), None, None, Some(0)];
        let cmds = run(&mut el, WIDE, &mut fonts);
        assert_eq!(*box_cmds(&cmds)[0].2, [10, 4, 4, 0]);
    }

    #[test]
    fn radii_that_do_not_fit_are_scaled_down_together() {
        let mut fonts = Fonts::new();
        let mut el = sized(40, 100);
        el.style.corner_radii = [Some(30), Some(30), Some(0), Some(0)];
        let cmds = run(&mut el, WIDE, &mut fonts);
        assert_eq!(*box_cmds(&cmds)[0].2, [20, 20, 0, 0], "30 + 30 doesn't fit in 40, so both shrink to 2/3");
    }

    #[test]
    fn a_box_shadow_is_drawn_behind_as_nested_boxes_that_fade_outwards() {
        let mut fonts = Fonts::new();
        let mut el = sized(40, 40);
        el.style.corner_radius = 6;
        el.style.box_shadow = Some(BoxShadow { offset_x: 2, offset_y: 4, blur: 12, spread: 0, color: Color { r: 0, g: 0, b: 0, a: 0.5 } });
        let cmds = run(&mut el, WIDE, &mut fonts);
        // Layout emits the shadow as one command, then the box itself.
        assert!(matches!(cmds[0], DrawCmd::Shadow { .. }), "the shadow comes first, as one command: {:?}", cmds[0]);
        assert_eq!(cmds.len(), 2);
        // The stacked-box form, which the C ABI draws, is the same shadow.
        let shadow_style = BoxShadow { offset_x: 2, offset_y: 4, blur: 12, spread: 0, color: Color { r: 0, g: 0, b: 0, a: 0.5 } };
        let layers = shadow_layers(&shadow_style, Rect { x: 0, y: 0, w: 40, h: 40 }, [6; 4], None);
        let boxes: Vec<(&Rect, Color, i32)> = layers.iter().filter_map(|c| match c {
            DrawCmd::Box { rect, background, radii, .. } => Some((rect, *background, radii[0])),
            _ => None,
        }).collect();
        assert!(boxes.len() >= 4, "several layers");
        let shadow = &boxes;
        assert_eq!(*shadow[0].0, Rect { x: 2 - 12, y: 4 - 12, w: 40 + 24, h: 40 + 24 }, "the biggest goes first, offset and as far out as the blur");
        let sizes: Vec<i32> = shadow.iter().map(|b| b.0.w).collect();
        assert!(sizes.windows(2).all(|w| w[1] < w[0]), "each is inside the last: {sizes:?}");
        assert!(shadow.iter().all(|b| b.1.a > 0.0 && b.1.a < 0.5 && (b.1.r, b.1.g, b.1.b) == (0, 0, 0)));
        assert_eq!(shadow[0].2, 6 + 12, "corners grow with the box");

        // Stacked, the layers reach about half the shadow's opacity at the element's edge and none far out.
        let stacked = shadow.iter().fold(0.0f32, |acc, b| 1.0 - (1.0 - acc) * (1.0 - b.1.a));
        assert!((stacked - 0.25).abs() < 0.06, "half of 0.5 at the edge, got {stacked}");
    }

    #[test]
    fn a_hard_shadow_is_one_box_and_a_clear_one_is_none() {
        let mut fonts = Fonts::new();
        let black = Color { r: 0, g: 0, b: 0, a: 0.4 };
        let mut hard = sized(10, 10);
        hard.style.box_shadow = Some(BoxShadow { offset_x: 3, offset_y: 3, blur: 0, spread: 2, color: black });
        let cmds = run(&mut hard, WIDE, &mut fonts);
        // One shadow command for the box (its offset and spread travel with it), then the box.
        assert!(matches!(cmds[0], DrawCmd::Shadow { rect: Rect { x: 0, y: 0, w: 10, h: 10 }, shadow: BoxShadow { offset_x: 3, offset_y: 3, spread: 2, .. }, .. }), "{:?}", cmds[0]);
        assert_eq!(cmds.len(), 2);

        let mut clear = sized(10, 10);
        clear.style.box_shadow = Some(BoxShadow { color: Color::TRANSPARENT, ..hard.style.box_shadow.unwrap() });
        assert_eq!(rects(&run(&mut clear, WIDE, &mut fonts)).len(), 1);
    }

    #[test]
    fn a_gradient_is_one_box_with_no_extra_commands() {
        let mut fonts = Fonts::new();
        let mut el = Element::stack(Orientation::Vertical);
        el.style.size.x = Some(10);
        el.style.size.y = Some(10);
        el.style.gradient = Some(crate::style::Gradient { from: Color::BLACK, to: Color::WHITE, angle: 90.0 });
        let cmds = run(&mut el, WIDE, &mut fonts);
        assert_eq!(cmds.len(), 1, "a transparent background doesn't matter when there is a gradient");
        assert!(matches!(&cmds[0], DrawCmd::Box { gradient: Some(_), .. }));
    }

    #[test]
    fn gradient_angles_run_the_way_css_does() {
        use crate::style::Gradient;
        let at = |angle: f32, x: f32, y: f32| Gradient { from: Color::BLACK, to: Color::WHITE, angle }.position(x, y, 100.0, 50.0);
        assert!(at(180.0, 50.0, 0.0) < 1e-5 && (at(180.0, 50.0, 50.0) - 1.0).abs() < 1e-5, "180 is top to bottom");
        assert!(at(90.0, 0.0, 25.0) < 1e-5 && (at(90.0, 100.0, 25.0) - 1.0).abs() < 1e-5, "90 is left to right");
        assert!((at(0.0, 50.0, 0.0) - 1.0).abs() < 1e-5, "0 is bottom to top");
        assert!((at(270.0, 0.0, 25.0) - 1.0).abs() < 1e-5, "270 is right to left");
        assert!((at(45.0, 50.0, 25.0) - 0.5).abs() < 1e-5, "the middle is the middle at any angle");
        assert!(at(45.0, 0.0, 50.0) < 1e-5 && (at(45.0, 100.0, 0.0) - 1.0).abs() < 1e-5, "and the corners are the ends");
    }

    // ---- Sizing against the parent.

    fn blank(background: bool) -> Element {
        let mut el = Element::stack(Orientation::Vertical);
        if background {
            el.style.background = Color::WHITE;
        }
        el
    }

    #[test]
    fn a_percentage_is_a_share_of_the_room_after_the_margin() {
        let mut fonts = Fonts::new();
        let mut root = sized(200, 100);
        let half = root.add_child(blank(true));
        half.style.relative_width = Relative::Percent(0.5);
        half.style.size.y = Some(10);
        let margined = root.add_child(blank(true));
        margined.style.relative_width = Relative::Percent(1.0);
        margined.style.margin.base = 10;
        margined.style.size.y = Some(10);

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[1].w, 100);
        assert_eq!(found[2], Rect { x: 10, y: 20, w: 180, h: 10 }, "the margin comes out of the whole");
    }

    #[test]
    fn a_percentage_height_needs_a_height_to_be_a_share_of() {
        let mut fonts = Fonts::new();
        let mut definite = sized(100, 200);
        let child = definite.add_child(blank(true));
        child.style.relative_height = Relative::Percent(0.25);
        child.style.size.x = Some(10);
        assert_eq!(rects(&run(&mut definite, WIDE, &mut fonts))[1].h, 50);

        let mut open = Element::stack(Orientation::Vertical);
        let child = open.add_child(blank(true));
        child.style.relative_height = Relative::Percent(0.25);
        child.style.size.x = Some(10);
        child.add_child(sized(5, 40));
        assert_eq!(rects(&run(&mut open, WIDE, &mut fonts))[0].h, 40, "a parent sized by its content leaves it to the content");
    }

    #[test]
    fn fill_takes_the_whole_width_across_a_vertical_stack() {
        let mut fonts = Fonts::new();
        let mut root = sized(300, 100);
        root.style.padding.base = 10;
        let wide = root.add_child(blank(true));
        wide.style.relative_width = Relative::Fill;
        wide.style.size.y = Some(10);
        assert_eq!(rects(&run(&mut root, WIDE, &mut fonts))[1], Rect { x: 10, y: 10, w: 280, h: 10 });
    }

    #[test]
    fn fill_takes_the_whole_height_across_a_horizontal_stack_with_a_height() {
        let mut fonts = Fonts::new();
        let mut row = Element::stack(Orientation::Horizontal);
        row.style.size.y = Some(60);
        let tall = row.add_child(blank(true));
        tall.style.relative_height = Relative::Fill;
        tall.style.size.x = Some(10);
        assert_eq!(rects(&run(&mut row, WIDE, &mut fonts))[0], Rect { x: 0, y: 0, w: 10, h: 60 });
    }

    #[test]
    fn weights_share_out_the_spare_room_along_a_stack() {
        let mut fonts = Fonts::new();
        let mut row = Element::stack(Orientation::Horizontal);
        row.style.size.x = Some(330);
        row.style.gap = 10;
        let a = row.add_child(blank(true));
        a.style.weight = 1.0;
        let b = row.add_child(blank(true));
        b.style.weight = 2.0;
        row.add_child(sized(30, 5));

        let found = rects(&run(&mut row, WIDE, &mut fonts));
        // 330 - 30 fixed - 20 of gaps = 280 to share, as 1 : 2.
        assert_eq!((found[0].x, found[0].w), (0, 93));
        assert_eq!((found[1].x, found[1].w), (103, 187), "the last share takes the rounding");
        assert_eq!((found[2].x, found[2].w), (300, 30), "the fixed one is still at the end");
    }

    #[test]
    fn fill_along_a_stack_is_a_share_of_what_is_left() {
        let mut fonts = Fonts::new();
        let mut row = Element::stack(Orientation::Horizontal);
        row.style.size.x = Some(100);
        row.add_child(sized(20, 5));
        let one = row.add_child(blank(true));
        one.style.relative_width = Relative::Fill;
        let two = row.add_child(blank(true));
        two.style.relative_width = Relative::Fill;
        let found = rects(&run(&mut row, WIDE, &mut fonts));
        assert_eq!((found[1].w, found[2].w), (40, 40));
    }

    #[test]
    fn a_vertical_stack_with_a_height_shares_it_out_too() {
        let mut fonts = Fonts::new();
        let mut column = Element::stack(Orientation::Vertical);
        column.style.size.y = Some(100);
        column.add_child(sized(10, 20));
        let rest = column.add_child(blank(true));
        rest.style.weight = 1.0;
        rest.style.size.x = Some(10);
        assert_eq!(rects(&run(&mut column, WIDE, &mut fonts))[1], Rect { x: 0, y: 20, w: 10, h: 80 });
    }

    #[test]
    fn a_stack_sized_by_its_content_has_nothing_to_share() {
        let mut fonts = Fonts::new();
        let mut row = Element::stack(Orientation::Horizontal);
        let a = row.add_child(sized(30, 5));
        a.style.weight = 1.0;
        row.add_child(sized(20, 5));
        let found = rects(&run(&mut row, 500, &mut fonts));
        assert_eq!((found[0].w, found[1].x), (30, 30));
    }

    #[test]
    fn minimums_and_maximums_limit_the_size() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        let small = root.add_child(sized(20, 20));
        small.style.min_width = 100;
        small.style.min_height = 30;
        let big = root.add_child(sized(80, 80));
        big.style.max_width = 30;
        big.style.max_height = 40;
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!((found[0].w, found[0].h), (100, 30));
        assert_eq!((found[1].w, found[1].h), (30, 40));
    }

    #[test]
    fn a_maximum_width_makes_text_wrap_sooner() {
        let mut fonts = Fonts::new();
        let nine_cols = (9.0 * fonts.text_width(MONO, 16, "m")).ceil() as u16;
        let mut text = mono_text("hello big world");
        text.style.max_width = nine_cols;
        let mut root = Element::stack(Orientation::Vertical);
        root.add_child(text);
        let cmds = run(&mut root, WIDE, &mut fonts);
        assert_eq!(lines(&cmds).iter().map(|l| l.2).collect::<Vec<_>>(), ["hello big", "world"]);
    }

    #[test]
    fn a_child_can_pick_its_own_place_across_the_stack() {
        let mut fonts = Fonts::new();
        let mut root = sized(100, 100);
        root.add_child(sized(20, 10));
        let end = root.add_child(sized(20, 10));
        end.style.align_self = Some(Align::End);
        let middle = root.add_child(sized(20, 10));
        middle.style.align_self = Some(Align::Center);
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!((found[1].x, found[2].x, found[3].x), (0, 80, 40));
    }

    #[test]
    fn text_is_aligned_inside_its_element() {
        let mut fonts = Fonts::new();
        let width = fonts.text_width(MONO, 16, "abcd").ceil() as i32;
        for (align, expected) in [(Align::Start, 0), (Align::Center, (200 - width) / 2), (Align::End, 200 - width)] {
            let mut text = mono_text("abcd");
            text.style.size.x = Some(200);
            text.style.text_align = Some(align);
            let mut root = Element::stack(Orientation::Vertical);
            root.add_child(text);
            let cmds = run(&mut root, WIDE, &mut fonts);
            assert_eq!(lines(&cmds)[0].0, expected, "{align:?}");
        }
    }

    #[test]
    fn text_alignment_is_inherited_by_the_text_inside() {
        let mut fonts = Fonts::new();
        let mut card = sized(200, 50);
        card.style.text_align = Some(Align::End);
        let text = card.add_child(mono_text("ab"));
        text.style.relative_width = Relative::Fill;
        let width = fonts.text_width(MONO, 16, "ab").ceil() as i32;
        assert_eq!(lines(&run(&mut card, WIDE, &mut fonts))[0].0, 200 - width);
    }

    // ---- Anchors.

    use crate::anchor::{Anchor, Side, Target};

    fn anchor(target: Target, side: Side) -> Option<Anchor> {
        Some(Anchor { target, side })
    }

    fn sibling(id: &str) -> Target {
        Target::Sibling(id.to_string())
    }

    #[test]
    fn an_anchored_element_takes_no_room_and_sits_against_its_target() {
        let mut fonts = Fonts::new();
        let mut root = sized(200, 100);
        let badge = root.add_child(sized(20, 10));
        badge.anchors.x.end = anchor(Target::Parent, Side::End);
        badge.anchors.y.start = anchor(Target::Parent, Side::Start);
        root.add_child(sized(30, 30));
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        // Flow children are laid out first, so the anchored one (drawn over them) comes last.
        assert_eq!(found[1], Rect { x: 0, y: 0, w: 30, h: 30 }, "the sibling starts at the top, as if the badge weren't there");
        assert_eq!(found[2], Rect { x: 180, y: 0, w: 20, h: 10 });
    }

    #[test]
    fn both_edges_anchored_stretch_an_element_with_no_size_and_center_one_with_a_size() {
        let mut fonts = Fonts::new();
        let mut root = sized(200, 100);
        let stretched = root.add_child(blank(true));
        stretched.anchors.x.start = anchor(Target::Parent, Side::Start);
        stretched.anchors.x.end = anchor(Target::Parent, Side::End);
        stretched.style.margin.x = Some(10);
        stretched.style.size.y = Some(5);
        let sized_one = root.add_child(sized(40, 5));
        sized_one.anchors.x.start = anchor(Target::Parent, Side::Start);
        sized_one.anchors.x.end = anchor(Target::Parent, Side::End);
        let biased = root.add_child(sized(40, 5));
        biased.anchors.x.start = anchor(Target::Parent, Side::Start);
        biased.anchors.x.end = anchor(Target::Parent, Side::End);
        biased.anchors.x.bias = Some(1.0);

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!((found[1].x, found[1].w), (10, 180));
        assert_eq!(found[2].x, 80, "halfway between, by default");
        assert_eq!(found[3].x, 160, "a bias of 1 is against the end");
    }

    #[test]
    fn centering_on_the_parent_matches_the_inset_centering() {
        let mut fonts = Fonts::new();
        let mut root = sized(201, 101);
        let anchored = root.add_child(sized(40, 20));
        anchored.anchors.x.center = Some(Target::Parent);
        anchored.anchors.y.center = Some(Target::Parent);
        let inset = root.add_child(sized(40, 20));
        inset.style.position = Position::Absolute;
        inset.style.inset.center_x = true;
        inset.style.inset.center_y = true;
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[1], found[2]);
        assert_eq!((found[1].x, found[1].y), (80, 40));
    }

    #[test]
    fn an_element_is_attached_to_the_side_of_a_sibling() {
        let mut fonts = Fonts::new();
        let mut root = sized(300, 200);
        let panel = root.add_child(sized(100, 50));
        panel.id = "panel".into();
        panel.style.position = Position::Absolute;
        panel.style.inset.left = Some(40);
        panel.style.inset.top = Some(30);
        let tip = root.add_child(sized(20, 10));
        tip.anchors.x.start = anchor(sibling("panel"), Side::End);
        tip.anchors.y.start = anchor(sibling("panel"), Side::Start);
        let below = root.add_child(sized(20, 10));
        below.anchors.x.center = Some(sibling("panel"));
        below.anchors.y.start = anchor(sibling("panel"), Side::End);

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[1], Rect { x: 40, y: 30, w: 100, h: 50 });
        assert_eq!(found[2], Rect { x: 140, y: 30, w: 20, h: 10 }, "its left edge on the panel's right");
        assert_eq!(found[3], Rect { x: 80, y: 80, w: 20, h: 10 }, "centered under it");
    }

    #[test]
    fn an_element_can_be_listed_before_what_it_is_attached_to() {
        let mut fonts = Fonts::new();
        let mut root = sized(300, 200);
        let follower = root.add_child(sized(10, 10));
        follower.id = "follower".into();
        follower.anchors.x.start = anchor(sibling("leader"), Side::End);
        follower.anchors.y.start = anchor(sibling("leader"), Side::End);
        let leader = root.add_child(sized(50, 50));
        leader.id = "leader".into();
        leader.style.position = Position::Absolute;
        leader.style.inset.left = Some(100);
        leader.style.inset.top = Some(20);

        let found = rects(&run(&mut root, WIDE, &mut fonts));
        // Drawn in the order they are placed: the leader first.
        assert_eq!(found[1], Rect { x: 100, y: 20, w: 50, h: 50 });
        assert_eq!(found[2], Rect { x: 150, y: 70, w: 10, h: 10 });
    }

    #[test]
    fn a_missing_or_hidden_sibling_means_the_parent() {
        let mut fonts = Fonts::new();
        let mut root = sized(200, 100);
        let ghost = root.add_child(sized(20, 20));
        ghost.id = "ghost".into();
        ghost.style.visible = false;
        let gone = root.add_child(sized(10, 10));
        gone.anchors.x.end = anchor(sibling("nobody"), Side::End);
        let hidden = root.add_child(sized(10, 10));
        hidden.anchors.x.end = anchor(sibling("ghost"), Side::Start);
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        assert_eq!(found[1].x, 190);
        assert_eq!(found[2].x, -10, "its end against the parent's start");
    }

    #[test]
    fn anchors_in_a_loop_still_lay_everything_out() {
        let mut fonts = Fonts::new();
        let mut root = sized(200, 100);
        let a = root.add_child(sized(10, 10));
        a.id = "a".into();
        a.anchors.x.start = anchor(sibling("b"), Side::End);
        let b = root.add_child(sized(10, 10));
        b.id = "b".into();
        b.anchors.x.start = anchor(sibling("a"), Side::End);
        assert_eq!(rects(&run(&mut root, WIDE, &mut fonts)).len(), 3);
    }

    #[test]
    fn a_fixed_element_can_be_attached_to_the_screen_and_depends_on_its_size() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        let dock = root.add_child(placed(Position::Fixed, 100, 30));
        dock.anchors.x.end = anchor(Target::Screen, Side::End);
        dock.anchors.y.end = anchor(Target::Screen, Side::End);
        let (_, fixed) = run_with_fixed(&mut root, 800, &mut fonts);
        assert_eq!(rects(&fixed)[0], Rect { x: 700, y: VIEWPORT_H - 30, w: 100, h: 30 });
    }

    #[test]
    fn anchoring_to_the_screen_makes_layout_depend_on_the_canvas_height() {
        let mut fonts = Fonts::new();
        let mut root = Element::stack(Orientation::Vertical);
        let child = root.add_child(sized(10, 10));
        child.anchors.y.end = anchor(Target::Screen, Side::End);
        let mut fixed = Vec::new();
        let mut view = View::new(Rect { x: 0, y: 0, w: 100, h: VIEWPORT_H }, &mut fixed);
        let mut cmds = Vec::new();
        layout(&mut root, 0, 0, 100, &TextStyle::default(), &mut fonts, &mut cmds, &mut view);
        assert!(view.uses_viewport);
        assert_eq!(rects(&cmds)[0].y, VIEWPORT_H - 10);
    }

    #[test]
    fn an_anchored_element_stays_inside_the_padding_of_its_parent() {
        let mut fonts = Fonts::new();
        let mut root = sized(100, 100);
        root.style.padding.base = 10;
        root.style.border_size.base = 2;
        let child = root.add_child(sized(10, 10));
        child.anchors.x.start = anchor(Target::Parent, Side::Start);
        child.anchors.y.end = anchor(Target::Parent, Side::End);
        let found = rects(&run(&mut root, WIDE, &mut fonts));
        // The parent's padding box starts inside its border, not its padding.
        assert_eq!((found[1].x, found[1].y), (2, 100 - 2 - 10));
    }
}

#[cfg(test)]
mod input_row_tests {
    use super::input_rows;

    /// Every character 10 pixels wide, so rows can be worked out by hand.
    fn fixed(line: &str) -> Vec<f32> {
        (0..=line.chars().count()).map(|i| i as f32 * 10.0).collect()
    }

    fn rows_of(value: &str, width: Option<f32>, indent: f32) -> Vec<(usize, usize, bool)> {
        input_rows(value, width, indent, &mut fixed).0.iter().map(|r| (r.start, r.len, r.continued)).collect()
    }

    #[test]
    fn without_wrapping_every_line_is_one_row() {
        assert_eq!(rows_of("ab\n\ncde", None, 0.0), vec![(0, 2, false), (3, 0, false), (4, 3, false)]);
        assert_eq!(rows_of("", Some(50.0), 0.0), vec![(0, 0, false)], "an empty value is still one row");
    }

    #[test]
    fn a_long_line_breaks_after_the_last_space_that_fits() {
        // Ten characters fit a row; later rows lose two to the indent.
        let rows = rows_of("hello world foo", Some(100.0), 20.0);
        assert_eq!(rows, vec![(0, 6, false), (6, 6, true), (12, 3, true)]);
    }

    #[test]
    fn a_word_wider_than_a_row_breaks_inside_it() {
        assert_eq!(rows_of("abcdefghijklmnop", Some(100.0), 0.0), vec![(0, 10, false), (10, 6, true)]);
    }

    #[test]
    fn rows_start_where_their_line_does_and_columns_include_the_indent() {
        let (rows, columns) = input_rows("ab\nhello world", Some(70.0), 20.0, &mut fixed);
        assert_eq!(rows.iter().map(|r| r.start).collect::<Vec<_>>(), vec![0, 3, 9]);
        assert_eq!(columns[0], vec![0.0, 10.0, 20.0]);
        assert_eq!(columns[2][0], 20.0, "a continued row starts at the indent");
        assert_eq!(columns[2].len(), rows[2].len + 1);
    }

    #[test]
    fn a_row_always_takes_at_least_one_character() {
        assert_eq!(rows_of("abc", Some(5.0), 0.0), vec![(0, 1, false), (1, 1, true), (2, 1, true)]);
    }

}
