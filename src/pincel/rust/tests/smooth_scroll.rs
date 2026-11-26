//! Smooth scrolling: a mouse wheel's whole notches ease; anything else (a touchpad) moves exactly with the fingers.

use pincel_core::canvas::Canvas;
use pincel_core::element::{Element, Orientation};
use pincel_core::style::{Color, Overflow};

/// A page of five 60px boxes in a 100px-high canvas, so it can scroll 200px. One notch is 40px.
fn page(smooth: bool) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = 200;
    canvas.height = 100;
    canvas.scroll_step = 40.0;
    canvas.smooth_scroll = smooth;
    canvas.smooth_scroll_time = 0.2;
    canvas.set_time(0.0);
    for _ in 0..5 {
        let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
        el.style.size.x = Some(50);
        el.style.size.y = Some(60);
        el.style.background = Color::BLACK;
    }
    canvas.input.mouse.x = 10.0;
    canvas.input.mouse.y = 10.0;
    canvas.draw();
    canvas
}

fn wheel(canvas: &mut Canvas, notches: f32, time: f64) {
    canvas.set_time(time);
    canvas.input.mouse.scroll_y = -notches; // Negative is down.
    canvas.draw();
}

fn idle(canvas: &mut Canvas, time: f64) {
    canvas.set_time(time);
    canvas.draw();
}

#[test]
fn without_smooth_scrolling_a_notch_jumps() {
    let mut c = page(false);
    wheel(&mut c, 1.0, 0.0);
    assert_eq!(c.scroll_y, 40.0);
    assert!(!c.is_animating());
}

#[test]
fn a_notch_eases_to_its_place() {
    let mut c = page(true);
    wheel(&mut c, 1.0, 0.0);
    assert_eq!(c.scroll_y, 0.0, "nothing has moved at the instant of the notch");
    assert!(c.is_animating());

    idle(&mut c, 0.05);
    let early = c.scroll_y;
    assert!(early > 0.0 && early < 40.0, "on its way: {early}");
    idle(&mut c, 0.1);
    let later = c.scroll_y;
    assert!(later > early && later < 40.0, "{early} then {later}");
    assert!(c.is_animating());

    idle(&mut c, 0.15);
    idle(&mut c, 0.3);
    idle(&mut c, 0.45);
    assert_eq!(c.scroll_y, 40.0, "arrives exactly");
    assert!(!c.is_animating(), "and the host can stop drawing");
}

#[test]
fn it_slows_down_as_it_arrives() {
    let mut c = page(true);
    wheel(&mut c, 1.0, 0.0);
    let mut last = 0.0;
    let mut steps = Vec::new();
    for i in 1..=8 {
        idle(&mut c, f64::from(i) * 0.03);
        if c.scroll_y < 40.0 {
            steps.push(c.scroll_y - last); // (The last bit that snaps onto the end isn't a step of the easing.)
        }
        last = c.scroll_y;
    }
    assert!(steps.len() >= 4, "{steps:?}");
    assert!(steps.windows(2).all(|w| w[1] <= w[0] + 0.01), "each step is no bigger than the one before: {steps:?}");
}

#[test]
fn quick_notches_pile_up_into_one_movement() {
    let mut c = page(true);
    wheel(&mut c, 1.0, 0.0);
    wheel(&mut c, 1.0, 0.03);
    wheel(&mut c, 1.0, 0.06);
    for i in 1..=20 {
        idle(&mut c, 0.06 + f64::from(i) * 0.05);
    }
    assert_eq!(c.scroll_y, 120.0, "three notches of 40");
}

#[test]
fn turning_around_mid_glide_goes_back_from_where_it_was_heading() {
    let mut c = page(true);
    wheel(&mut c, 2.0, 0.0); // Heading for 80.
    idle(&mut c, 0.05);
    wheel(&mut c, -1.0, 0.1); // Back by 40: heading for 40.
    for i in 1..=20 {
        idle(&mut c, 0.1 + f64::from(i) * 0.05);
    }
    assert_eq!(c.scroll_y, 40.0);
}

#[test]
fn a_touchpad_moves_exactly_and_at_once() {
    let mut c = page(true);
    wheel(&mut c, 0.25, 0.0); // 10px: a fraction of a notch.
    assert_eq!(c.scroll_y, 10.0, "no easing");
    assert!(!c.is_animating());
    wheel(&mut c, 0.5, 0.016);
    assert_eq!(c.scroll_y, 30.0);
    // It also cancels a glide that was under way, rather than fighting it.
    let mut c = page(true);
    wheel(&mut c, 1.0, 0.0);
    idle(&mut c, 0.05);
    wheel(&mut c, 0.25, 0.06);
    let at = c.scroll_y;
    idle(&mut c, 0.5);
    assert_eq!(c.scroll_y, at, "the fingers' movement is where it stays");
}

#[test]
fn the_wheel_is_passed_on_when_the_glide_is_heading_for_the_end() {
    let mut c = page(true);
    for i in 0..5 {
        wheel(&mut c, 1.0, f64::from(i) * 0.01); // 200px, the whole way.
    }
    assert!(c.wheel_consumed().1);
    wheel(&mut c, 1.0, 0.06);
    assert_eq!(c.wheel_consumed(), (false, false), "already heading for the end, so the host's wheel, though it hasn't arrived");
}

#[test]
fn a_host_that_sets_the_scroll_wins_over_a_glide() {
    let mut c = page(true);
    wheel(&mut c, 3.0, 0.0);
    idle(&mut c, 0.05);
    c.scroll_y = 20.0; // Jump.
    idle(&mut c, 0.1);
    for i in 1..=20 {
        idle(&mut c, 0.1 + f64::from(i) * 0.05);
    }
    assert_eq!(c.scroll_y, 20.0, "it didn't carry on to 120");
}

#[test]
fn the_glide_cannot_pass_the_end_when_the_content_shrinks() {
    let mut c = page(true);
    wheel(&mut c, 5.0, 0.0);
    idle(&mut c, 0.05);
    c.root.children.truncate(3); // Now it can only scroll 80.
    pincel_core::dirty::invalidate();
    for i in 1..=20 {
        idle(&mut c, 0.05 + f64::from(i) * 0.05);
    }
    assert_eq!(c.scroll_y, 80.0);
}

#[test]
fn the_painted_page_follows_the_glide() {
    let mut c = page(true);
    wheel(&mut c, 1.0, 0.0);
    idle(&mut c, 0.1);
    let rect = c.root.children[0].rect;
    assert!(rect.y < 0 && rect.y > -40, "the first box has moved up partway: {rect:?}");
}

// ---- A scrolling element inside the page ----

fn list(smooth: bool) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = 200;
    canvas.height = 100;
    canvas.scroll_step = 30.0;
    canvas.smooth_scroll = smooth;
    canvas.smooth_scroll_time = 0.2;
    canvas.set_time(0.0);
    let scroller = canvas.root.add_child(Element::stack(Orientation::Vertical));
    scroller.style.size.x = Some(100);
    scroller.style.size.y = Some(100);
    scroller.style.overflow = Overflow::Scroll;
    for _ in 0..6 {
        let item = scroller.add_child(Element::stack(Orientation::Vertical));
        item.style.size.y = Some(50);
    }
    canvas.input.mouse.x = 10.0;
    canvas.input.mouse.y = 10.0;
    canvas.draw();
    canvas
}

#[test]
fn a_scrolling_element_glides_too() {
    let mut c = list(true);
    wheel(&mut c, 1.0, 0.0);
    assert_eq!(c.root.children[0].scroll.y, 0);
    assert!(c.is_animating());
    idle(&mut c, 0.06);
    let partway = c.root.children[0].scroll.y;
    assert!(partway > 0 && partway < 30, "{partway}");
    for i in 1..=20 {
        idle(&mut c, 0.06 + f64::from(i) * 0.05);
    }
    assert_eq!(c.root.children[0].scroll.y, 30);
    assert!(!c.is_animating());
    assert_eq!(c.scroll_y, 0.0, "the page didn't take any of it");
}

#[test]
fn a_scrolling_element_hands_the_wheel_on_only_when_it_is_going_to_the_end() {
    let mut c = list(true);
    for i in 0..10 {
        wheel(&mut c, 1.0, f64::from(i) * 0.01); // Far more than the 200 it can go.
    }
    for i in 1..=30 {
        idle(&mut c, 0.1 + f64::from(i) * 0.05);
    }
    assert_eq!(c.root.children[0].scroll.y, 200, "at its end");
    wheel(&mut c, 1.0, 2.0);
    assert_eq!(c.wheel_consumed(), (false, false), "the element can't, and the page has nothing to scroll, so the wheel is the host's");
}

#[test]
fn a_touchpad_moves_an_element_exactly_too() {
    let mut c = list(true);
    wheel(&mut c, 0.5, 0.0);
    assert_eq!(c.root.children[0].scroll.y, 15);
    assert!(!c.is_animating());
}
