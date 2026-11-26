//! State styles: `hover:border_width` and friends, through a canvas.

use pincel_core::canvas::Canvas;
use pincel_core::draw_cmd::{DrawCmd, Rect};
use pincel_core::element::{Element, Orientation};
use pincel_core::style::{Color, Easing};
use pincel_core::testing::{click, move_mouse, press};
use pincel_core::input::BUTTON_LEFT;

const RED: Color = Color { r: 255, g: 0, b: 0, a: 1.0 };
const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 1.0 };
const GREEN: Color = Color { r: 0, g: 255, b: 0, a: 1.0 };

/// A canvas with one 100x40 button at the top-left, whose label is a Text child.
fn canvas_with_button(setup: impl FnOnce(&mut Element)) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = 200;
    canvas.height = 100;
    canvas.set_time(0.0);
    let button = canvas.root.add_child(Element::button(Orientation::Vertical));
    button.style.size.x = Some(100);
    button.style.size.y = Some(40);
    // A button has its own horizontal padding, so say exactly what these tests mean.
    button.style.padding = pincel_core::style::Spacing { base: 6, x: None, y: None, sides: None };
    button.style.background = BLUE;
    button.style.border_size.base = 1;
    button.style.border_color = RED;
    // A button fades by default, and these tests want to see the end of every change unless they ask for a fade.
    button.style.transition.duration = 0.0;
    button.style.hover_background = None;
    button.style.pressed_background = None;
    button.add_child(Element::text("Go"));
    setup(button);
    canvas.draw();
    canvas
}

fn boxes(canvas: &Canvas) -> Vec<(Rect, Color, [i32; 4])> {
    // A fresh draw of the commands, which is what a renderer would see.
    let mut copy = Vec::new();
    for cmd in canvas.commands() {
        if let DrawCmd::Box { rect, background, border, .. } = cmd {
            copy.push((*rect, *background, *border));
        }
    }
    copy
}

fn text_position(canvas: &Canvas) -> (i32, i32) {
    canvas.commands().iter().find_map(|c| if let DrawCmd::Text { x, y, .. } = c { Some((*x, *y)) } else { None }).unwrap()
}

#[test]
fn nothing_changes_until_the_state_is_true() {
    let mut canvas = canvas_with_button(|b| b.set_style("hover:background", "#00ff00").unwrap());
    assert_eq!(boxes(&canvas)[0].1, BLUE);
    move_mouse(&mut canvas, 50.0, 20.0);
    assert_eq!(boxes(&canvas)[0].1, GREEN, "hovered");
    move_mouse(&mut canvas, 150.0, 80.0);
    assert_eq!(boxes(&canvas)[0].1, BLUE, "and back");
}

#[test]
fn a_hover_border_grows_inside_the_box_and_moves_nothing() {
    // The rule: border width is paint-only. Layout reserves the normal width, and the bigger border covers padding.
    let mut canvas = canvas_with_button(|b| b.set_style("hover:border_width", "3").unwrap());
    let before = (boxes(&canvas)[0].0, text_position(&canvas), canvas.root.children[0].rect, canvas.content_height);
    assert_eq!(boxes(&canvas)[0].2, [1; 4]);

    move_mouse(&mut canvas, 50.0, 20.0);
    let after = (boxes(&canvas)[0].0, text_position(&canvas), canvas.root.children[0].rect, canvas.content_height);
    assert_eq!(boxes(&canvas)[0].2, [3; 4], "the frame is thicker");
    assert_eq!(before, after, "and the box, the content and the layout are exactly where they were");
}

#[test]
fn both_spellings_do_the_same_thing() {
    let new = canvas_with_button(|b| b.set_style("hover:background", "#0f0").unwrap());
    let old = canvas_with_button(|b| b.set_style("background:hover", "#0f0").unwrap());
    let (mut new, mut old) = (new, old);
    move_mouse(&mut new, 50.0, 20.0);
    move_mouse(&mut old, 50.0, 20.0);
    assert_eq!(boxes(&new), boxes(&old));
    assert_eq!(boxes(&new)[0].1, GREEN);
}

#[test]
fn active_beats_hover_because_it_is_set_later_and_focus_only_needs_focus() {
    let mut canvas = canvas_with_button(|b| {
        b.set_style("hover:background", "#00ff00").unwrap();
        b.set_style("active:background", "#ff0000").unwrap();
        b.set_style("hover:active:border_width", "4").unwrap();
    });
    move_mouse(&mut canvas, 50.0, 20.0);
    assert_eq!(boxes(&canvas)[0].1, GREEN);
    assert_eq!(boxes(&canvas)[0].2, [1; 4], "hover alone isn't enough for the hover+active rule");
    press(&mut canvas, BUTTON_LEFT);
    assert_eq!(boxes(&canvas)[0].1, RED, "pressed: the active rule applies after the hover one");
    assert_eq!(boxes(&canvas)[0].2, [4; 4], "and so does the one that needs both");
}

#[test]
fn colors_and_borders_fade_with_the_transition() {
    let mut canvas = canvas_with_button(|b| {
        b.style.transition.duration = 1.0;
        b.style.transition.easing = Easing::Linear;
        b.set_style("hover:border_width", "5").unwrap();
        b.set_style("hover:background", "#ff0000").unwrap();
    });
    canvas.set_time(10.0);
    move_mouse(&mut canvas, 50.0, 20.0);
    assert_eq!(boxes(&canvas)[0].2, [1; 4], "starts where it was");
    assert!(canvas.is_animating());

    canvas.set_time(10.5);
    canvas.draw();
    let (_, background, border) = boxes(&canvas)[0];
    assert_eq!(border, [3; 4], "1 to 5, halfway");
    assert_eq!((background.r, background.b), (128, 128), "blue to red, halfway");

    canvas.set_time(11.0);
    canvas.draw();
    assert_eq!(boxes(&canvas)[0].2, [5; 4]);
    assert!(!canvas.is_animating());
}

#[test]
fn a_layout_property_moves_things_and_fades_too() {
    let mut canvas = canvas_with_button(|b| {
        b.style.size.x = None;
        b.style.size.y = None;
        b.style.transition.duration = 1.0;
        b.style.transition.easing = Easing::Linear;
        b.set_style("hover:padding", "20").unwrap();
    });
    let (rest_rect, rest_text) = (canvas.root.children[0].rect, text_position(&canvas));
    canvas.set_time(5.0);
    move_mouse(&mut canvas, 5.0, 5.0);
    canvas.set_time(5.5);
    canvas.draw();
    let mid = canvas.root.children[0].rect;
    canvas.set_time(6.0);
    canvas.draw();
    let end = canvas.root.children[0].rect;
    assert!(rest_rect.w < mid.w && mid.w < end.w, "{} {} {}", rest_rect.w, mid.w, end.w);
    assert_eq!(end.w - rest_rect.w, 2 * (20 - 6), "padding on both sides grew by 14");
    let end_text = text_position(&canvas);
    assert_eq!((end_text.0 - rest_text.0, end_text.1 - rest_text.1), (14, 14), "the content moved in with the padding");
}

#[test]
fn leaving_the_state_restores_the_authored_style() {
    let mut canvas = canvas_with_button(|b| {
        b.style.size.x = None;
        b.set_style("hover:padding", "20").unwrap();
        b.set_style("hover:width", "150").unwrap();
    });
    move_mouse(&mut canvas, 5.0, 5.0); // The button is auto-sized, so small.
    assert_eq!(canvas.root.children[0].rect.w, 150);
    // The element's own style is never left changed by layout.
    assert_eq!(canvas.root.children[0].style.padding.resolve(), [6; 4]);
    assert_eq!(canvas.root.children[0].style.size.width(), 0);
    move_mouse(&mut canvas, 190.0, 90.0);
    assert_eq!(canvas.root.children[0].rect.w, 6 * 2 + 1 * 2 + canvas_text_width(&canvas));
}

fn canvas_text_width(canvas: &Canvas) -> i32 {
    canvas.root.children[0].children[0].rect.w
}

#[test]
fn hover_text_color_applies_to_the_label() {
    let mut canvas = canvas_with_button(|b| {
        b.style.foreground = Some(RED);
        b.set_style("hover:foreground", "#00ff00").unwrap();
    });
    let color = |canvas: &Canvas| canvas.commands().iter().find_map(|c| if let DrawCmd::Text { color, .. } = c { Some(*color) } else { None }).unwrap();
    assert_eq!(color(&canvas), RED);
    move_mouse(&mut canvas, 50.0, 20.0);
    assert_eq!(color(&canvas), GREEN);
}

#[test]
fn clicking_still_works_with_state_styles() {
    let mut canvas = canvas_with_button(|b| b.set_style("hover:padding", "30").unwrap());
    click(&mut canvas, 50.0, 20.0);
    assert!(canvas.root.children[0].interaction.clicked);
}

#[test]
fn removing_the_last_rule_goes_back_to_normal() {
    let mut canvas = canvas_with_button(|b| b.set_style("hover:border_width", "3").unwrap());
    move_mouse(&mut canvas, 50.0, 20.0);
    assert_eq!(boxes(&canvas)[0].2, [3; 4]);
    canvas.root.children[0].set_style("hover:border_width", "unset").unwrap();
    canvas.draw();
    assert_eq!(boxes(&canvas)[0].2, [1; 4]);
    assert!(canvas.root.children[0].state_styles.is_empty());
}
