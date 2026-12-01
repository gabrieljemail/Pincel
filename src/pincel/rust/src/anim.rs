//! Animation, in two forms.
//!
//! **Transitions**: when an element's color, opacity or translation changes, it can ease to the new value instead of
//! jumping. An element's `style` always holds where a value is going, and the canvas works out what is shown right now
//! each frame ([`Anim`]). Setting the style needs nothing special: the next frame sees that the target moved and starts
//! a change from whatever was showing, so changing it again halfway doesn't jump.
//!
//! **Keyframe animations** ([`Keyframes`], played by an [`Animation`] on an element): a named list of looks at points
//! in time, which an element plays when it first appears and again each time it is shown after being hidden. They run
//! on top of the style and transitions, and can repeat, reverse, and hold their last look.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::style::{Color, Easing};

/// How a color property changes when its value does. A duration of 0 (the default) means it just changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    /// How long the change takes, in seconds.
    pub duration: f32,
    pub easing: Easing,
}

impl Default for Transition {
    fn default() -> Transition {
        Transition { duration: 0.0, easing: Easing::Ease }
    }
}

/// CSS's `cubic-bezier(x1, y1, x2, y2)`: solves the curve's x(s) = x for s, then returns y(s).
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let sample = |a: f32, b: f32, s: f32| {
        let inverse = 1.0 - s;
        3.0 * inverse * inverse * s * a + 3.0 * inverse * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let inverse = 1.0 - s;
        3.0 * inverse * inverse * a + 6.0 * inverse * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };

    // Newton's method finds s, and a few rounds are plenty for a smooth curve.
    let mut s = x;
    for _ in 0..8 {
        let error = sample(x1, x2, s) - x;
        let derivative = slope(x1, x2, s);
        if error.abs() < 1e-5 || derivative.abs() < 1e-6 {
            break;
        }
        s -= error / derivative;
    }
    sample(y1, y2, s.clamp(0.0, 1.0))
}

/// How far along the change is (0.0 to 1.0) given how much of the time has passed (0.0 to 1.0).
pub fn ease(easing: Easing, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => t,
        Easing::Ease => cubic_bezier(0.25, 0.1, 0.25, 1.0, t),
        Easing::EaseIn => cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
        Easing::EaseOut => cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
        Easing::EaseInOut => cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
        Easing::EaseInBack => cubic_bezier(0.36, 0.0, 0.66, -0.56, t),
        Easing::EaseOutBack => cubic_bezier(0.34, 1.56, 0.64, 1.0, t),
        Easing::EaseInOutBack => cubic_bezier(0.68, -0.6, 0.32, 1.6, t),
        Easing::EaseOutBounce => bounce(t),
        Easing::EaseOutElastic => {
            if t <= 0.0 || t >= 1.0 {
                t
            } else {
                2f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * (2.0 * std::f32::consts::PI / 3.0)).sin() + 1.0
            }
        }
        Easing::Spring => {
            if t >= 1.0 {
                1.0
            } else {
                1.0 - (-6.0 * t).exp() * (t * 14.0).cos()
            }
        }
        Easing::CubicBezier(x1, y1, x2, y2) => cubic_bezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2, t),
        Easing::Steps(n) => {
            let n = f32::from(n.max(1));
            if t >= 1.0 { 1.0 } else { (t * n).floor() / n }
        }
    }
}

/// The classic four-bounce ease-out.
fn bounce(t: f32) -> f32 {
    const N: f32 = 7.5625;
    const D: f32 = 2.75;
    if t < 1.0 / D {
        N * t * t
    } else if t < 2.0 / D {
        let t = t - 1.5 / D;
        N * t * t + 0.75
    } else if t < 2.5 / D {
        let t = t - 2.25 / D;
        N * t * t + 0.9375
    } else {
        let t = t - 2.625 / D;
        N * t * t + 0.984375
    }
}

/// Mixes two colors, `t` of the way from `a` to `b`. This is done on premultiplied colors, so fading from a
/// transparent color doesn't pass through a smear of whatever color transparent happened to have.
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let premultiplied = |c: Color| [f32::from(c.r) * c.a, f32::from(c.g) * c.a, f32::from(c.b) * c.a, c.a];
    let (a, b) = (premultiplied(a), premultiplied(b));
    let mut mixed = [0.0f32; 4];
    for i in 0..4 {
        mixed[i] = a[i] + (b[i] - a[i]) * t;
    }
    let alpha = mixed[3];
    if alpha <= 0.0 {
        return Color { r: 0, g: 0, b: 0, a: 0.0 };
    }
    let channel = |v: f32| (v / alpha).round().clamp(0.0, 255.0) as u8;
    Color { r: channel(mixed[0]), g: channel(mixed[1]), b: channel(mixed[2]), a: alpha.clamp(0.0, 1.0) }
}

/// A value that can be mixed between two of itself.
pub trait Mix: Copy + PartialEq {
    fn mix(a: Self, b: Self, t: f32) -> Self;
}

impl Mix for Color {
    fn mix(a: Color, b: Color, t: f32) -> Color {
        lerp_color(a, b, t)
    }
}

impl Mix for f32 {
    fn mix(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }
}

/// One property's journey from where it was to where it is going.
#[derive(Clone, Copy, Debug)]
pub struct Anim<T: Mix> {
    from: Option<T>,
    to: Option<T>,
    /// When it set off, in seconds on the canvas's clock.
    started: f64,
}

pub type ColorAnim = Anim<Color>;
pub type ScalarAnim = Anim<f32>;

impl<T: Mix> Default for Anim<T> {
    fn default() -> Anim<T> {
        Anim { from: None, to: None, started: 0.0 }
    }
}

impl<T: Mix> Anim<T> {
    /// What is showing at `now`, given where the property is going (`target`) and how it is allowed to get there.
    /// The first call shows `target` straight away, since there is nothing to change from. If `target` has moved
    /// since last time, a new change starts from what was showing, however far the last one had got.
    pub fn update(&mut self, target: T, now: f64, transition: &Transition) -> T {
        let Some(to) = self.to else {
            *self = Anim { from: Some(target), to: Some(target), started: now };
            return target;
        };
        if to != target {
            let showing = self.value(target, now, transition);
            *self = Anim { from: Some(if transition.duration > 0.0 { showing } else { target }), to: Some(target), started: now };
        }
        self.value(target, now, transition)
    }

    /// Forgets everything, so the next `update` shows its target at once.
    pub fn reset(&mut self) {
        *self = Anim::default();
    }

    fn progress(&self, now: f64, transition: &Transition) -> f32 {
        if transition.duration <= 0.0 {
            return 1.0;
        }
        (((now - self.started) / f64::from(transition.duration)) as f32).clamp(0.0, 1.0)
    }

    fn value(&self, fallback: T, now: f64, transition: &Transition) -> T {
        match (self.from, self.to) {
            (Some(from), Some(to)) => {
                let t = self.progress(now, transition);
                if t >= 1.0 { to } else { T::mix(from, to, ease(transition.easing, t)) }
            }
            _ => fallback,
        }
    }

    /// Whether it hasn't arrived at its target yet.
    pub fn is_moving(&self, now: f64, transition: &Transition) -> bool {
        self.from != self.to && self.progress(now, transition) < 1.0
    }
}

// ---- Keyframe animations ---------------------------------------------------------------------

/// The properties a keyframe can set. Each left as `None` isn't animated by that keyframe.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimProps {
    pub opacity: Option<f32>,
    pub translate_x: Option<f32>,
    pub translate_y: Option<f32>,
    pub scale: Option<f32>,
    pub background: Option<Color>,
    pub border_color: Option<Color>,
    pub foreground: Option<Color>,
    /// Size in logical pixels. An element that is `auto` along an axis has nothing to start from, so a keyframe that
    /// sets it starts from the first keyframe's own value.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub corner_radius: Option<f32>,
    /// The easing from this keyframe to the next, instead of the animation's. Not a property: it is never applied.
    pub easing: Option<Easing>,
}

/// How the element looks `at` a point of the way through one run of the animation (0.0 is the start, 1.0 the end).
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub at: f32,
    pub props: AnimProps,
}

/// Which way each run of an animation goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Start to end every time.
    #[default]
    Normal,
    /// End to start every time.
    Reverse,
    /// Start to end, then end to start, and so on.
    Alternate,
    AlternateReverse,
}

/// What an animation looks like outside the time it is running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillMode {
    /// The element looks as its style says before it starts and after it ends.
    #[default]
    None,
    /// After it ends, the element keeps its last look.
    Forwards,
    /// During the delay before it starts, the element has its first look.
    Backwards,
    Both,
}

/// When and how an animation runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// One run, in seconds. An animation with none doesn't play.
    pub duration: f32,
    /// How long to wait after the element appears before starting, in seconds.
    pub delay: f32,
    /// How many runs. `f32::INFINITY` goes on for ever (and keeps the canvas animating, so the host keeps drawing).
    pub iterations: f32,
    pub direction: Direction,
    /// The easing between one keyframe and the next.
    pub easing: Easing,
    pub fill: FillMode,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing { duration: 1.0, delay: 0.0, iterations: 1.0, direction: Direction::Normal, easing: Easing::Ease, fill: FillMode::None }
    }
}

/// A named list of keyframes and the timing it plays with unless an element says otherwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframes {
    pub name: String,
    /// In order of `at`.
    pub frames: Vec<Keyframe>,
    pub timing: Timing,
}

impl Keyframes {
    pub fn new(name: impl Into<String>, mut frames: Vec<Keyframe>, timing: Timing) -> Keyframes {
        for frame in &mut frames {
            frame.at = if frame.at.is_nan() { 0.0 } else { frame.at.clamp(0.0, 1.0) };
        }
        frames.sort_by(|a, b| a.at.total_cmp(&b.at));
        Keyframes { name: name.into(), frames, timing }
    }

    /// One property at `t` (0.0 to 1.0) of a run: mixed between the keyframes on either side that set it. Before the
    /// first (or after the last) one that sets it, the property is mixed with `base`, the element's own value.
    /// `None` if no keyframe sets it.
    fn track<T: Mix>(&self, get: impl Fn(&AnimProps) -> Option<T>, t: f32, easing: Easing, base: T) -> Option<T> {
        let (mut before, mut after): (Option<(f32, T)>, Option<(f32, T)>) = (None, None);
        let (mut any, mut easing) = (false, easing);
        for frame in &self.frames {
            if let Some(value) = get(&frame.props) {
                any = true;
                if frame.at <= t {
                    before = Some((frame.at, value));
                    easing = frame.props.easing.unwrap_or(easing);
                } else if after.is_none() {
                    after = Some((frame.at, value));
                }
            }
        }
        if !any {
            return None;
        }
        let (from_at, from) = before.unwrap_or((0.0, base));
        let (to_at, to) = after.unwrap_or((1.0, base));
        if to_at <= from_at {
            return Some(from);
        }
        Some(T::mix(from, to, ease(easing, (t - from_at) / (to_at - from_at))))
    }

    /// Every property the keyframes animate, at `t` of a run. `base` has the element's own values to mix with.
    pub fn sample(&self, t: f32, easing: Easing, base: &AnimProps) -> AnimProps {
        let or_zero = |v: Option<f32>| v.unwrap_or(0.0);
        let or_clear = |v: Option<Color>| v.unwrap_or(Color::TRANSPARENT);
        let first = |get: fn(&AnimProps) -> Option<f32>| self.frames.iter().find_map(|f| get(&f.props));
        AnimProps {
            opacity: self.track(|p| p.opacity, t, easing, base.opacity.unwrap_or(1.0)),
            translate_x: self.track(|p| p.translate_x, t, easing, or_zero(base.translate_x)),
            translate_y: self.track(|p| p.translate_y, t, easing, or_zero(base.translate_y)),
            scale: self.track(|p| p.scale, t, easing, base.scale.unwrap_or(1.0)),
            background: self.track(|p| p.background, t, easing, or_clear(base.background)),
            border_color: self.track(|p| p.border_color, t, easing, or_clear(base.border_color)),
            foreground: self.track(|p| p.foreground, t, easing, or_clear(base.foreground)),
            width: self.track(|p| p.width, t, easing, base.width.or_else(|| first(|p| p.width)).unwrap_or(0.0)),
            height: self.track(|p| p.height, t, easing, base.height.or_else(|| first(|p| p.height)).unwrap_or(0.0)),
            corner_radius: self.track(|p| p.corner_radius, t, easing, base.corner_radius.or_else(|| first(|p| p.corner_radius)).unwrap_or(0.0)),
            easing: None,
        }
    }
}

/// An animation an element plays: some keyframes and the timing to play them with.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub keyframes: Arc<Keyframes>,
    pub timing: Timing,
}

impl Animation {
    /// Plays `keyframes` with the timing they came with.
    pub fn new(keyframes: Arc<Keyframes>) -> Animation {
        let timing = keyframes.timing;
        Animation { keyframes, timing }
    }

    /// How far through a run the animation is at `iteration` (counting from 0) and `within` it (0.0 to 1.0), which
    /// is the other way round on the runs that go backwards.
    fn run_progress(&self, iteration: u64, within: f32) -> f32 {
        let forwards = match self.timing.direction {
            Direction::Normal => true,
            Direction::Reverse => false,
            Direction::Alternate => iteration % 2 == 0,
            Direction::AlternateReverse => iteration % 2 == 1,
        };
        if forwards { within } else { 1.0 - within }
    }

    /// What the animation does to the element `elapsed` seconds after the element appeared. `base` has the element's
    /// own values, for what the keyframes leave to them. Returns what to apply (`None` when the animation isn't
    /// affecting the element at this moment) and whether it is still going, or waiting to start.
    pub fn at(&self, elapsed: f64, base: &AnimProps) -> (Option<AnimProps>, bool) {
        let timing = &self.timing;
        if timing.duration <= 0.0 || self.keyframes.frames.is_empty() || timing.iterations <= 0.0 {
            return (None, false);
        }
        let sample = |progress: f32| Some(self.keyframes.sample(progress, timing.easing, base));
        let local = elapsed - f64::from(timing.delay.max(0.0));
        if local < 0.0 {
            let held = matches!(timing.fill, FillMode::Backwards | FillMode::Both);
            return (if held { sample(self.run_progress(0, 0.0)) } else { None }, true);
        }

        let duration = f64::from(timing.duration);
        let runs = local / duration;
        if f64::from(timing.iterations) <= runs {
            // Finished. It leaves the element looking as the last run ended if it is told to.
            let held = matches!(timing.fill, FillMode::Forwards | FillMode::Both);
            let last = (f64::from(timing.iterations).ceil() as u64).saturating_sub(1);
            let end = if timing.iterations.fract() == 0.0 { 1.0 } else { timing.iterations.fract() };
            return (if held { sample(self.run_progress(last, end)) } else { None }, false);
        }
        let iteration = runs.floor();
        (sample(self.run_progress(iteration as u64, (runs - iteration) as f32)), true)
    }
}

// ---- Named animations -------------------------------------------------------------------------

fn named() -> MutexGuard<'static, HashMap<String, Arc<Keyframes>>> {
    static NAMED: OnceLock<Mutex<HashMap<String, Arc<Keyframes>>>> = OnceLock::new();
    NAMED.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// Makes keyframes available by name, to animations that are looked up later (an `animation="..."` set on an
/// element from code), replacing any with the same name. An XML file's `<Animation>`s are defined this way too.
pub fn define(keyframes: Arc<Keyframes>) {
    named().insert(keyframes.name.clone(), keyframes);
}

/// The keyframes defined with this name, if any.
pub fn find(name: &str) -> Option<Arc<Keyframes>> {
    named().get(name).cloned()
}

/// [`ColorAnim`] for a set of numbers that change together (widths, paddings, a radius), each eased the same way.
#[derive(Clone, Copy, Debug)]
pub struct NumAnim<const N: usize> {
    from: Option<[f32; N]>,
    to: Option<[f32; N]>,
    started: f64,
}

impl<const N: usize> Default for NumAnim<N> {
    fn default() -> Self {
        NumAnim { from: None, to: None, started: 0.0 }
    }
}

impl<const N: usize> NumAnim<N> {
    /// What is showing at `now`. Works like [`ColorAnim::update`]: the first call shows `target` at once, and a new
    /// target starts a change from whatever was showing.
    pub fn update(&mut self, target: [f32; N], now: f64, transition: &Transition) -> [f32; N] {
        let Some(to) = self.to else {
            *self = NumAnim { from: Some(target), to: Some(target), started: now };
            return target;
        };
        if to != target {
            let showing = self.value(now, transition);
            *self = NumAnim { from: Some(if transition.duration > 0.0 { showing } else { target }), to: Some(target), started: now };
        }
        self.value(now, transition)
    }

    pub fn reset(&mut self) {
        *self = NumAnim::default();
    }

    fn progress(&self, now: f64, transition: &Transition) -> f32 {
        if transition.duration <= 0.0 {
            return 1.0;
        }
        (((now - self.started) / f64::from(transition.duration)) as f32).clamp(0.0, 1.0)
    }

    fn value(&self, now: f64, transition: &Transition) -> [f32; N] {
        let (Some(from), Some(to)) = (self.from, self.to) else { return [0.0; N] };
        let t = self.progress(now, transition);
        if t >= 1.0 {
            return to;
        }
        let eased = ease(transition.easing, t);
        std::array::from_fn(|i| from[i] + (to[i] - from[i]) * eased)
    }

    pub fn is_moving(&self, now: f64, transition: &Transition) -> bool {
        self.from != self.to && self.progress(now, transition) < 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color { r: 255, g: 0, b: 0, a: 1.0 };
    const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 1.0 };
    const FADE: Transition = Transition { duration: 1.0, easing: Easing::Linear };

    #[test]
    fn easing_curves_start_at_0_end_at_1_and_go_forward() {
        for easing in [Easing::Linear, Easing::Ease, Easing::EaseIn, Easing::EaseOut, Easing::EaseInOut] {
            assert!(ease(easing, 0.0).abs() < 1e-3 && (ease(easing, 1.0) - 1.0).abs() < 1e-3, "{easing:?}");
            let samples: Vec<f32> = (0..=20).map(|i| ease(easing, i as f32 / 20.0)).collect();
            assert!(samples.windows(2).all(|w| w[1] >= w[0] - 1e-4), "{easing:?} never goes back: {samples:?}");
        }
        assert_eq!(ease(Easing::Linear, 0.25), 0.25);
        assert!(ease(Easing::EaseOut, 0.3) > 0.3, "ease-out is quick at first");
        assert!(ease(Easing::EaseIn, 0.3) < 0.3, "ease-in is slow at first");
        let in_out = (ease(Easing::EaseInOut, 0.2), ease(Easing::EaseInOut, 0.8));
        assert!(in_out.0 < 0.2 && in_out.1 > 0.8, "ease-in-out is slow at both ends");
    }

    #[test]
    fn time_outside_the_range_is_clamped() {
        assert_eq!((ease(Easing::Ease, -1.0), ease(Easing::Ease, 5.0)), (0.0, 1.0));
    }

    #[test]
    fn colors_mix_halfway() {
        let mid = lerp_color(RED, BLUE, 0.5);
        assert_eq!((mid.r, mid.g, mid.b, mid.a), (128, 0, 128, 1.0));
        assert_eq!(lerp_color(RED, BLUE, 0.0), RED);
        assert_eq!(lerp_color(RED, BLUE, 1.0), BLUE);
    }

    #[test]
    fn fading_from_transparent_keeps_the_target_color() {
        // Black and transparent are what "no color" is stored as. Halfway to opaque white is half-opaque white,
        // not gray, which is what mixing the straight values would give.
        let mid = lerp_color(Color::TRANSPARENT, Color::WHITE, 0.5);
        assert_eq!((mid.r, mid.g, mid.b), (255, 255, 255));
        assert!((mid.a - 0.5).abs() < 1e-3);
    }

    #[test]
    fn the_first_value_shows_at_once() {
        let mut anim = ColorAnim::default();
        assert_eq!(anim.update(RED, 10.0, &FADE), RED);
        assert!(!anim.is_moving(10.0, &FADE));
    }

    #[test]
    fn a_new_target_fades_over_the_duration() {
        let mut anim = ColorAnim::default();
        anim.update(RED, 0.0, &FADE);
        let start = anim.update(BLUE, 1.0, &FADE); // The target moved at t = 1.
        assert_eq!(start, RED);
        assert!(anim.is_moving(1.0, &FADE));

        let half = anim.update(BLUE, 1.5, &FADE);
        assert_eq!((half.r, half.b), (128, 128));
        assert_eq!(anim.update(BLUE, 2.0, &FADE), BLUE, "arrived");
        assert!(!anim.is_moving(2.0, &FADE));
        assert_eq!(anim.update(BLUE, 99.0, &FADE), BLUE);
    }

    #[test]
    fn changing_the_target_mid_fade_starts_from_what_was_showing() {
        let mut anim = ColorAnim::default();
        anim.update(RED, 0.0, &FADE);
        anim.update(BLUE, 0.0, &FADE);
        let showing = anim.update(BLUE, 0.5, &FADE); // Halfway to blue.
        let after = anim.update(RED, 0.5, &FADE); // Sent back the other way at that moment.
        assert_eq!(after, showing, "no jump when it turns around");
    }

    #[test]
    fn with_no_duration_a_change_is_immediate() {
        let none = Transition::default();
        let mut anim = ColorAnim::default();
        anim.update(RED, 0.0, &none);
        assert_eq!(anim.update(BLUE, 0.1, &none), BLUE);
        assert!(!anim.is_moving(0.1, &none));
    }

    #[test]
    fn resetting_makes_the_next_value_immediate() {
        let mut anim = ColorAnim::default();
        anim.update(RED, 0.0, &FADE);
        anim.reset();
        assert_eq!(anim.update(BLUE, 5.0, &FADE), BLUE);
    }

    #[test]
    fn plain_numbers_ease_too() {
        let mut anim = ScalarAnim::default();
        assert_eq!(anim.update(0.0, 0.0, &FADE), 0.0);
        anim.update(1.0, 0.0, &FADE);
        assert!((anim.update(1.0, 0.25, &FADE) - 0.25).abs() < 1e-6);
        assert_eq!(anim.update(1.0, 2.0, &FADE), 1.0);
        assert!(!anim.is_moving(2.0, &FADE));
    }

    fn fade_in() -> Animation {
        let frames = vec![
            Keyframe { at: 0.0, props: AnimProps { opacity: Some(0.0), ..AnimProps::default() } },
            Keyframe { at: 1.0, props: AnimProps { opacity: Some(1.0), translate_y: Some(10.0), ..AnimProps::default() } },
        ];
        Animation::new(Arc::new(Keyframes::new("fade-in", frames, Timing { duration: 2.0, easing: Easing::Linear, ..Timing::default() })))
    }

    fn base() -> AnimProps {
        AnimProps { opacity: Some(1.0), translate_x: Some(0.0), translate_y: Some(0.0), ..AnimProps::default() }
    }

    #[test]
    fn keyframes_mix_between_their_points_and_leave_other_properties_alone() {
        let (props, going) = fade_in().at(0.5, &base());
        let props = props.unwrap();
        assert!(going);
        assert!((props.opacity.unwrap() - 0.25).abs() < 1e-5);
        assert!((props.translate_y.unwrap() - 2.5).abs() < 1e-5, "mixed from the element's own 0 up to 10");
        assert_eq!(props.background, None, "nothing sets it");
    }

    #[test]
    fn an_animation_ends_and_lets_go_unless_it_fills_forwards() {
        let (after, going) = fade_in().at(5.0, &base());
        assert_eq!((after, going), (None, false));

        let mut held = fade_in();
        held.timing.fill = FillMode::Forwards;
        let (after, going) = held.at(5.0, &base());
        assert_eq!(after.unwrap().opacity, Some(1.0));
        assert!(!going);
    }

    #[test]
    fn the_delay_holds_the_first_look_only_when_filling_backwards() {
        let mut delayed = fade_in();
        delayed.timing.delay = 1.0;
        assert_eq!(delayed.at(0.5, &base()), (None, true), "still waiting, and the element looks as styled");
        delayed.timing.fill = FillMode::Backwards;
        assert_eq!(delayed.at(0.5, &base()).0.unwrap().opacity, Some(0.0));
        assert!((delayed.at(2.0, &base()).0.unwrap().opacity.unwrap() - 0.5).abs() < 1e-5, "one second in");
    }

    #[test]
    fn runs_repeat_and_alternate() {
        let mut looping = fade_in();
        looping.timing.iterations = f32::INFINITY;
        let at = |a: &Animation, t: f64| a.at(t, &base()).0.unwrap().opacity.unwrap();
        assert!((at(&looping, 2.5) - 0.25).abs() < 1e-5, "the second run starts over");
        assert!(looping.at(1000.0, &base()).1, "never finishes");

        looping.timing.direction = Direction::Alternate;
        assert!((at(&looping, 2.5) - 0.75).abs() < 1e-5, "the second run goes backwards");
        looping.timing.direction = Direction::Reverse;
        assert!((at(&looping, 0.5) - 0.75).abs() < 1e-5);
    }

    #[test]
    fn a_fractional_count_stops_part_way_through_a_run() {
        let mut half = fade_in();
        half.timing.iterations = 1.5;
        half.timing.fill = FillMode::Forwards;
        let (props, going) = half.at(10.0, &base());
        assert!(!going);
        assert!((props.unwrap().opacity.unwrap() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_property_missing_at_the_start_or_end_mixes_with_the_elements_own_value() {
        let frames = vec![Keyframe { at: 0.5, props: AnimProps { opacity: Some(0.0), ..AnimProps::default() } }];
        let pulse = Animation::new(Arc::new(Keyframes::new("dip", frames, Timing { duration: 1.0, easing: Easing::Linear, ..Timing::default() })));
        let at = |t: f64| pulse.at(t, &AnimProps { opacity: Some(0.8), ..AnimProps::default() }).0.unwrap().opacity.unwrap();
        assert!((at(0.0) - 0.8).abs() < 1e-5);
        assert!(at(0.5).abs() < 1e-5);
        assert!((at(0.75) - 0.4).abs() < 1e-5);
    }

    #[test]
    fn keyframes_are_sorted_and_clamped_and_an_empty_animation_does_nothing() {
        let frames = vec![
            Keyframe { at: 2.0, props: AnimProps { opacity: Some(1.0), ..AnimProps::default() } },
            Keyframe { at: -1.0, props: AnimProps { opacity: Some(0.0), ..AnimProps::default() } },
        ];
        let keyframes = Keyframes::new("odd", frames, Timing::default());
        assert_eq!(keyframes.frames.iter().map(|f| f.at).collect::<Vec<_>>(), [0.0, 1.0]);
        let empty = Animation::new(Arc::new(Keyframes::new("none", vec![], Timing::default())));
        assert_eq!(empty.at(0.3, &base()), (None, false));
    }

    #[test]
    fn named_animations_can_be_looked_up() {
        define(Arc::new(Keyframes::new("anim-test-named", vec![], Timing::default())));
        assert_eq!(find("anim-test-named").unwrap().name, "anim-test-named");
        assert!(find("anim-test-missing").is_none());
    }
}
