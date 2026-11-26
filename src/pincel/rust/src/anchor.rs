//! Attaching an element to the edges of something else, the way Android's RelativeLayout and ConstraintLayout do.
//!
//! An element with an anchor is taken out of its parent's flow, like an `Absolute` one, and each edge that is anchored
//! is put against an edge of a target: its parent (the inside of the parent's border), the screen (the canvas's
//! visible area), or a sibling picked by id. That is how a panel is docked to a window border, or a badge sits on the
//! top-right corner of an icon, or one window is attached to the side of another.
//!
//! Each axis works the same, with "start" meaning left or top and "end" meaning right or bottom:
//! - One edge anchored puts that edge there (and the element's margin is the gap).
//! - Both edges anchored, with no size on that axis, stretches the element between them.
//! - Both edges anchored, with a size, puts it between them at `bias` of the way (0.5, the middle, by default).
//! - A center anchor centers the element on the target's center, whatever the edges say.

use crate::draw_cmd::Rect;

/// What an anchor is attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The element's parent: the inside of its border.
    Parent,
    /// The canvas's visible area. A `Fixed` element stays there as the page scrolls; an `Absolute` one is placed against
    /// the screen as it is before any scrolling, and scrolls with the content.
    Screen,
    /// A sibling, by its id. It has to have the same parent. An element that isn't there, or is hidden, anchors to the
    /// parent instead.
    Sibling(String),
}

/// Which line of the target an edge is attached to, along the axis the anchor is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Left on the x axis, top on the y axis.
    Start,
    /// Right on the x axis, bottom on the y axis.
    End,
    Center,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub target: Target,
    pub side: Side,
}

/// The anchors on one axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxisAnchors {
    pub start: Option<Anchor>,
    pub end: Option<Anchor>,
    /// Centers the element on the target's center. The side is always `Side::Center`, so only the target is kept.
    pub center: Option<Target>,
    /// Where an element with a size goes between a start and an end anchor: 0.0 against the start, 1.0 against the
    /// end. `None` is the middle.
    pub bias: Option<f32>,
}

impl AxisAnchors {
    pub fn is_empty(&self) -> bool {
        self.start.is_none() && self.end.is_none() && self.center.is_none()
    }

    pub fn bias(&self) -> f32 {
        self.bias.unwrap_or(0.5).clamp(0.0, 1.0)
    }

    fn targets(&self) -> impl Iterator<Item = &Target> {
        self.start.iter().chain(&self.end).map(|a| &a.target).chain(&self.center)
    }
}

/// All of an element's anchors. Empty (the default) means the element isn't anchored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchors {
    pub x: AxisAnchors,
    pub y: AxisAnchors,
}

impl Anchors {
    pub fn is_empty(&self) -> bool {
        self.x.is_empty() && self.y.is_empty()
    }

    /// The ids of the siblings this element is attached to.
    pub fn siblings(&self) -> impl Iterator<Item = &str> {
        self.x.targets().chain(self.y.targets()).filter_map(|t| match t {
            Target::Sibling(id) => Some(id.as_str()),
            _ => None,
        })
    }

    /// Whether any anchor is on the screen.
    pub fn uses_screen(&self) -> bool {
        self.x.targets().chain(self.y.targets()).any(|t| *t == Target::Screen)
    }
}

/// One axis of a rectangle: where it starts and how long it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i32,
    pub len: i32,
}

impl Span {
    pub fn of(rect: Rect, x_axis: bool) -> Span {
        if x_axis {
            Span { start: rect.x, len: rect.w }
        } else {
            Span { start: rect.y, len: rect.h }
        }
    }

    pub fn at(&self, side: Side) -> i32 {
        match side {
            Side::Start => self.start,
            Side::End => self.start + self.len,
            Side::Center => self.start + self.len / 2,
        }
    }
}

/// Where the siblings of an element are, for resolving anchors that point at them.
pub trait Neighbours {
    /// The border box of the visible sibling with this id, as of the last time it was laid out.
    fn rect_of(&self, id: &str) -> Option<Rect>;
}

/// What an element's anchors ask for on one axis, as coordinates: where its start edge goes, where its end edge goes,
/// or the span of the target it is centered on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub start: Option<i32>,
    pub end: Option<i32>,
    pub center: Option<Span>,
}

impl AxisAnchors {
    /// Turns the anchors into coordinates. `parent` and `screen` are the spans of those targets on this axis.
    pub fn resolve(&self, x_axis: bool, parent: Span, screen: Span, neighbours: &dyn Neighbours) -> Resolved {
        let span_of = |target: &Target| match target {
            Target::Parent => parent,
            Target::Screen => screen,
            Target::Sibling(id) => neighbours.rect_of(id).map_or(parent, |rect| Span::of(rect, x_axis)),
        };
        Resolved {
            start: self.start.as_ref().map(|a| span_of(&a.target).at(a.side)),
            end: self.end.as_ref().map(|a| span_of(&a.target).at(a.side)),
            center: self.center.as_ref().map(span_of),
        }
    }
}

/// Orders the elements that are placed against something so each comes after the siblings it is anchored to. `anchors`
/// gives each element's id and anchors (`None` for one with none, which has nothing to wait for). Elements that
/// don't depend on each other keep their order. Anchors in a loop have nothing to wait for, so those elements
/// come out in their original order, and the loop is cut where it falls.
pub fn placement_order(items: &[(&str, Option<&Anchors>)]) -> Vec<usize> {
    let n = items.len();
    let mut order = Vec::with_capacity(n);
    let mut state = vec![0u8; n]; // 0 not visited, 1 in progress, 2 done.

    fn visit(i: usize, items: &[(&str, Option<&Anchors>)], state: &mut [u8], order: &mut Vec<usize>) {
        if state[i] != 0 {
            return; // Done, or in progress, which is a loop: cut it here.
        }
        state[i] = 1;
        if let Some(anchors) = items[i].1 {
            for id in anchors.siblings() {
                if let Some(j) = items.iter().position(|(other, _)| *other == id) {
                    if j != i {
                        visit(j, items, state, order);
                    }
                }
            }
        }
        state[i] = 2;
        order.push(i);
    }

    for i in 0..n {
        visit(i, items, &mut state, &mut order);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchored_to(ids: &[&str]) -> Anchors {
        let mut anchors = Anchors::default();
        for id in ids {
            anchors.x.start = Some(Anchor { target: Target::Sibling(id.to_string()), side: Side::End });
        }
        anchors
    }

    #[test]
    fn elements_come_after_what_they_are_anchored_to() {
        let (b, c) = (anchored_to(&["a"]), anchored_to(&["b"]));
        // c depends on b, which depends on a, though they are listed backwards.
        let items = [("c", Some(&c)), ("b", Some(&b)), ("a", None)];
        assert_eq!(placement_order(&items), vec![2, 1, 0]);
    }

    #[test]
    fn independent_elements_keep_their_order() {
        let items = [("x", None), ("y", None), ("z", None)];
        assert_eq!(placement_order(&items), vec![0, 1, 2]);
    }

    #[test]
    fn a_loop_is_cut_without_losing_anyone() {
        let (a, b) = (anchored_to(&["b"]), anchored_to(&["a"]));
        let items = [("a", Some(&a)), ("b", Some(&b))];
        let mut order = placement_order(&items);
        order.sort();
        assert_eq!(order, vec![0, 1]);
    }

    #[test]
    fn an_anchor_to_itself_or_a_missing_element_is_harmless() {
        let (a, b) = (anchored_to(&["a"]), anchored_to(&["nobody"]));
        let items = [("a", Some(&a)), ("b", Some(&b))];
        assert_eq!(placement_order(&items), vec![0, 1]);
    }

    struct Only(Rect);
    impl Neighbours for Only {
        fn rect_of(&self, id: &str) -> Option<Rect> {
            (id == "box").then_some(self.0)
        }
    }

    #[test]
    fn anchors_resolve_to_the_edges_of_their_targets() {
        let parent = Span { start: 0, len: 200 };
        let screen = Span { start: 0, len: 800 };
        let neighbours = Only(Rect { x: 50, y: 0, w: 40, h: 10 });
        let mut axis = AxisAnchors::default();
        axis.start = Some(Anchor { target: Target::Sibling("box".into()), side: Side::End });
        axis.end = Some(Anchor { target: Target::Screen, side: Side::End });
        let resolved = axis.resolve(true, parent, screen, &neighbours);
        assert_eq!((resolved.start, resolved.end, resolved.center), (Some(90), Some(800), None));

        // A sibling that isn't there anchors to the parent.
        axis.start = Some(Anchor { target: Target::Sibling("gone".into()), side: Side::Start });
        assert_eq!(axis.resolve(true, parent, screen, &neighbours).start, Some(0));

        axis.center = Some(Target::Parent);
        assert_eq!(axis.resolve(true, parent, screen, &neighbours).center, Some(parent));
    }
}
