//! Switch, Select, the `scale` transform, and state styles for shadows, gradients and text alignment.

use pincel_core::canvas::Canvas;
use pincel_core::draw_cmd::{DrawCmd, Rect};
use pincel_core::element::{Element, Orientation};
use pincel_core::style::{Color, Easing};
use pincel_core::testing::{click, move_mouse};

fn canvas() -> Canvas {
    let mut c = Canvas::new();
    c.width = 300;
    c.height = 300;
    c.set_time(0.0);
    c
}

fn boxes(c: &Canvas) -> Vec<(Rect, Color, [i32; 4])> {
    c.commands()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Box { rect, background, radii, .. } => Some((*rect, *background, *radii)),
            _ => None,
        })
        .collect()
}

// ---- Switch ----

#[test]
fn a_switch_is_off_until_clicked_and_then_on_until_clicked_again() {
    let mut c = canvas();
    let sw = c.root.add_child(Element::switch(false));
    sw.id = "sw".into();
    sw.style.transition.duration = 0.0;
    c.draw();
    assert!(!c.root.find("sw").unwrap().switch_on());

    click(&mut c, 20.0, 12.0);
    assert!(c.root.find("sw").unwrap().switch_on());
    click(&mut c, 20.0, 12.0);
    assert!(!c.root.find("sw").unwrap().switch_on());
}

#[test]
fn a_switch_track_takes_the_accent_color_and_the_knob_slides_to_the_other_end() {
    let mut c = canvas();
    let sw = c.root.add_child(Element::switch(false));
    sw.style.transition.duration = 0.0;
    c.draw();
    let off = boxes(&c);
    assert_eq!(off.len(), 2, "the track and the knob");
    let (track, knob_off) = (off[0], off[1]);
    assert_eq!((track.0.w, track.0.h), (44, 24));
    assert!(knob_off.0.x < track.0.x + 8, "the knob is at the left");
    assert_eq!(track.1.r, 0x5a, "the off color");

    click(&mut c, 20.0, 12.0);
    let on = boxes(&c);
    assert_eq!((on[0].1.r, on[0].1.g, on[0].1.b), (0x3b, 0x82, 0xf6), "the accent color");
    assert!(on[1].0.x + on[1].0.w > on[0].0.x + on[0].0.w - 8, "and the knob is at the right");
    assert_eq!((on[1].0.w, on[1].0.h), (knob_off.0.w, knob_off.0.h), "the same knob");
}

#[test]
fn a_switch_slides_with_its_transition_and_can_be_set_from_code() {
    let mut c = canvas();
    let sw = c.root.add_child(Element::switch(false));
    sw.id = "sw".into();
    sw.style.transition = pincel_core::anim::Transition { duration: 1.0, easing: Easing::Linear };
    c.draw();
    let start = boxes(&c)[1].0.x;
    c.root.children[0].set_switch(true);
    c.draw();
    c.set_time(0.5);
    c.draw();
    let mid = boxes(&c)[1].0.x;
    c.set_time(2.0);
    c.draw();
    let end = boxes(&c)[1].0.x;
    assert!(start < mid && mid < end, "{start} < {mid} < {end}: halfway through the slide");
    assert!(!Element::stack(Orientation::Vertical).set_switch(true), "a plain stack isn't a switch");
}

// ---- Select ----

fn select_canvas() -> Canvas {
    let mut c = canvas();
    let s = c.root.add_child(Element::select(&["One", "Two", "Three"], 1));
    s.id = "pick".into();
    s.style.size.x = Some(120);
    s.style.transition.duration = 0.0;
    for o in &mut s.children {
        o.style.transition.duration = 0.0;
    }
    c.draw();
    c
}

fn texts(c: &Canvas) -> Vec<String> {
    c.commands().iter().filter_map(|cmd| if let DrawCmd::Text { text, .. } = cmd { Some(text.clone()) } else { None }).collect()
}

#[test]
fn a_select_shows_the_picked_option_until_it_is_opened() {
    let c = select_canvas();
    assert_eq!(texts(&c), ["Two"]);
    assert_eq!(c.root.find("pick").unwrap().selected(), Some(1));
}

#[test]
fn clicking_a_select_opens_it_and_clicking_an_option_picks_it_and_closes_it() {
    let mut c = select_canvas();
    click(&mut c, 30.0, 14.0);
    assert_eq!(texts(&c), ["One", "Two", "Three"], "open: every option");

    // The options are rows under each other; click the third.
    let third = c.root.find("pick").unwrap().children[2].rect;
    click(&mut c, (third.x + 10) as f32, (third.y + 5) as f32);
    assert_eq!(texts(&c), ["Three"], "closed again, showing the pick");
    let el = c.root.find("pick").unwrap();
    assert_eq!(el.selected(), Some(2));
    assert!(el.widget_changed(), "and the program can tell");
}

#[test]
fn a_press_elsewhere_closes_an_open_select_without_changing_it() {
    let mut c = select_canvas();
    click(&mut c, 30.0, 14.0);
    assert_eq!(texts(&c).len(), 3);
    click(&mut c, 250.0, 250.0);
    assert_eq!(texts(&c), ["Two"]);
    assert_eq!(c.root.find("pick").unwrap().selected(), Some(1));
}

#[test]
fn a_select_can_be_set_from_code_and_ignores_bad_indexes() {
    let mut c = select_canvas();
    let el = &mut c.root.children[0];
    assert!(el.set_selected(0));
    assert!(!el.set_selected(9));
    c.draw();
    assert_eq!(texts(&c), ["One"]);
}

// ---- Scale ----

#[test]
fn scale_makes_an_element_and_its_text_bigger_about_its_center_and_the_mouse_follows() {
    let mut c = canvas();
    let b = c.root.add_child(Element::stack(Orientation::Vertical));
    b.id = "b".into();
    b.style.size.x = Some(100);
    b.style.size.y = Some(40);
    b.style.background = Color::WHITE;
    b.style.border_size.base = 2;
    b.add_child(Element::text("Hi"));
    c.draw();
    let before = boxes(&c)[0].0;
    c.root.children[0].style.scale = 2.0;
    c.draw();
    let after = boxes(&c)[0].0;
    assert_eq!((after.w, after.h), (200, 80));
    assert_eq!(after.x + after.w / 2, before.x + before.w / 2, "about the center");
    assert_eq!(after.y + after.h / 2, before.y + before.h / 2);
    let text_scale = c.commands().iter().find_map(|cmd| if let DrawCmd::Text { scale, .. } = cmd { Some(*scale) } else { None }).unwrap();
    assert_eq!(text_scale, 2.0, "text is drawn twice the size");
    assert_eq!(c.root.children[0].rect, after, "so the mouse finds it where it is drawn");
    assert_eq!(c.root.children[0].children[0].rect.w > 0, true);
    // It took no more room than before.
    assert_eq!(c.content_height, 40);
}

#[test]
fn a_hover_scale_grows_a_button_under_the_cursor() {
    let mut c = canvas();
    let b = c.root.add_child(Element::stack(Orientation::Vertical));
    b.style.size.x = Some(100);
    b.style.size.y = Some(40);
    b.style.background = Color::WHITE;
    b.style.transition.duration = 0.0;
    b.set_style("hover:scale", "1.5").unwrap();
    c.draw();
    assert_eq!(boxes(&c)[0].0.w, 100);
    move_mouse(&mut c, 50.0, 20.0);
    assert_eq!(boxes(&c)[0].0.w, 150);
    move_mouse(&mut c, 250.0, 250.0);
    assert_eq!(boxes(&c)[0].0.w, 100);
    assert!(Element::stack(Orientation::Vertical).set_style("scale", "0").is_err());
}

// ---- Discrete states ----

#[test]
fn hover_can_add_a_shadow_a_gradient_and_change_text_alignment() {
    let mut c = canvas();
    let b = c.root.add_child(Element::stack(Orientation::Vertical));
    b.style.size.x = Some(100);
    b.style.size.y = Some(40);
    b.style.background = Color::WHITE;
    b.set_style("hover:shadow", "0 4 8 #000000").unwrap();
    b.set_style("hover:gradient", "#ff0000 #0000ff 90").unwrap();
    c.draw();
    let plain = boxes(&c).len();
    assert!(c.commands().iter().all(|cmd| !matches!(cmd, DrawCmd::Box { gradient: Some(_), .. })));

    move_mouse(&mut c, 50.0, 20.0);
    assert!(c.commands().iter().any(|cmd| matches!(cmd, DrawCmd::Shadow { .. })), "the shadow appeared");
    assert!(c.commands().iter().any(|cmd| matches!(cmd, DrawCmd::Box { gradient: Some(_), .. })), "and the gradient");

    move_mouse(&mut c, 250.0, 250.0);
    assert!(!c.commands().iter().any(|cmd| matches!(cmd, DrawCmd::Shadow { .. })), "the shadow goes away with the cursor");
    assert_eq!(boxes(&c).len(), plain, "and the gradient with it");

    let mut text = Element::text("x");
    text.style.size.x = Some(100);
    text.set_style("focus:textAlign", "right").unwrap();
    text.set_style("hover:shadow", "none").unwrap();
    assert!(text.set_style("hover:textAlign", "sideways").is_err());
}
