//! The per-element cursor and the primary modifier, through a canvas.

use pincel_core::canvas::Canvas;
use pincel_core::element::{Element, Orientation};
use pincel_core::input::{Key, KeyAction, KeyEvent, ShortcutStyle, BUTTON_LEFT, MOD_CONTROL, MOD_SUPER};
use pincel_core::style::Cursor;
use pincel_core::testing::{move_mouse, press, release};
use pincel_core::text_input::InputKind;

fn canvas() -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = 300;
    canvas.height = 200;
    canvas
}

fn boxed(canvas: &mut Canvas, y: i32) -> &mut Element {
    let el = canvas.root.add_child(Element::stack(Orientation::Vertical));
    el.style.size.x = Some(100);
    el.style.size.y = Some(40);
    el.style.margin.sides = Some([if y == 0 { 0 } else { 10 }, 0, 0, 0]);
    el
}

#[test]
fn the_cursor_follows_the_element_under_the_mouse() {
    let mut c = canvas();
    boxed(&mut c, 0).style.cursor = Some(Cursor::Pointer);
    boxed(&mut c, 1);
    boxed(&mut c, 2).set_style("cursor", "not-allowed").unwrap();
    move_mouse(&mut c, 10.0, 10.0);
    assert_eq!(c.cursor(), Cursor::Pointer);
    move_mouse(&mut c, 10.0, 70.0);
    assert_eq!(c.cursor(), Cursor::Default, "an element that sets none");
    move_mouse(&mut c, 10.0, 110.0);
    assert_eq!(c.cursor(), Cursor::NotAllowed, "by name");
    move_mouse(&mut c, 250.0, 150.0);
    assert!(!c.wants_mouse(), "over nothing the cursor is the host's");
}

#[test]
fn a_cursor_is_inherited_and_the_deepest_one_wins() {
    let mut c = canvas();
    let outer = boxed(&mut c, 0);
    outer.style.cursor = Some(Cursor::Grab);
    outer.style.size.y = Some(100);
    let inner = outer.add_child(Element::stack(Orientation::Vertical));
    inner.style.size.x = Some(50);
    inner.style.size.y = Some(30);
    inner.add_child(Element::stack(Orientation::Vertical)).style.size.y = Some(10);
    let other = outer.add_child(Element::stack(Orientation::Vertical));
    other.style.size.x = Some(50);
    other.style.size.y = Some(30);
    other.style.cursor = Some(Cursor::Move);

    move_mouse(&mut c, 10.0, 5.0);
    assert_eq!(c.cursor(), Cursor::Grab, "a child that says nothing takes its parent's");
    move_mouse(&mut c, 10.0, 40.0);
    assert_eq!(c.cursor(), Cursor::Move, "one that says something has its own");
    move_mouse(&mut c, 80.0, 40.0);
    assert_eq!(c.cursor(), Cursor::Grab, "outside the child but inside the parent");
}

#[test]
fn an_input_is_an_ibeam_unless_told_otherwise() {
    let mut c = canvas();
    let input = c.root.add_child(Element::input(InputKind::Text));
    input.style.size.x = Some(100);
    input.style.size.y = Some(30);
    move_mouse(&mut c, 10.0, 10.0);
    assert_eq!(c.cursor(), Cursor::Text);
    c.root.children[0].style.cursor = Some(Cursor::Default);
    move_mouse(&mut c, 10.0, 11.0);
    assert_eq!(c.cursor(), Cursor::Default);
}

#[test]
fn a_drag_keeps_the_cursor_of_what_it_began_on() {
    let mut c = canvas();
    boxed(&mut c, 0).style.cursor = Some(Cursor::Grabbing);
    move_mouse(&mut c, 10.0, 10.0);
    press(&mut c, BUTTON_LEFT);
    move_mouse(&mut c, 250.0, 150.0); // Dragged out into the empty canvas, button still down.
    assert_eq!(c.cursor(), Cursor::Grabbing);
    c.input.mouse.buttons = 0;
    c.input.mouse.released = BUTTON_LEFT;
    c.draw();
    move_mouse(&mut c, 250.0, 151.0);
    assert_eq!(c.cursor(), Cursor::Default, "released: back to what is under the mouse");
}

#[test]
fn the_cursor_is_scaled_like_the_mouse() {
    let mut c = canvas();
    c.scale = 2.0;
    boxed(&mut c, 0).style.cursor = Some(Cursor::Pointer);
    move_mouse(&mut c, 150.0, 60.0); // Logical (75, 30).
    assert_eq!(c.cursor(), Cursor::Pointer);
    move_mouse(&mut c, 250.0, 60.0); // Logical (125, 30): past the 100 wide box.
    assert_eq!(c.cursor(), Cursor::Default);
}

#[test]
fn bad_cursor_names_are_refused() {
    let mut c = canvas();
    let el = boxed(&mut c, 0);
    assert!(el.set_style("cursor", "spinny").is_err());
    assert!(el.set_style("hover:cursor", "pointer").is_err(), "a cursor is already about what is under the mouse");
    for (name, cursor) in [("pointer", Cursor::Pointer), ("Not-Allowed", Cursor::NotAllowed), ("ew-resize", Cursor::ResizeHorizontal), ("ibeam", Cursor::Text)] {
        el.set_style("cursor", name).unwrap();
        assert_eq!(el.style.cursor, Some(cursor));
    }
    el.set_style("cursor", "unset").unwrap();
    assert_eq!(el.style.cursor, None);
}

// ---- The primary modifier, through a focused input ----

fn focused_input(style: ShortcutStyle, text: &str) -> Canvas {
    let mut c = canvas();
    c.shortcut_style = style;
    let input = c.root.add_child(Element::input(InputKind::Text));
    input.style.size.x = Some(200);
    input.style.size.y = Some(30);
    input.set_text(text);
    c.draw();
    move_mouse(&mut c, 10.0, 10.0);
    press(&mut c, BUTTON_LEFT); // Focuses it.
    release(&mut c, BUTTON_LEFT); // (A held button would be a drag that keeps moving the caret.)
    assert!(c.wants_keyboard());
    c
}

fn key(c: &mut Canvas, key: Key, modifiers: u8) {
    c.input.keyboard.events.push(KeyEvent { key, action: KeyAction::Press });
    c.input.keyboard.modifiers = modifiers;
    c.draw();
    c.input.keyboard.modifiers = 0;
}

fn value(c: &Canvas) -> String {
    c.root.children[0].text_value().unwrap().to_string()
}

#[test]
fn cmd_copies_and_pastes_on_a_mac_and_ctrl_does_not() {
    let mut c = focused_input(ShortcutStyle::Mac, "abc");
    key(&mut c, Key::A, MOD_SUPER);
    key(&mut c, Key::C, MOD_SUPER);
    key(&mut c, Key::Right, 0);
    key(&mut c, Key::V, MOD_SUPER);
    assert_eq!(value(&c), "abcabc", "Cmd+A, Cmd+C, Cmd+V");

    let mut c = focused_input(ShortcutStyle::Mac, "abc");
    key(&mut c, Key::A, MOD_CONTROL);
    key(&mut c, Key::C, MOD_CONTROL);
    key(&mut c, Key::V, MOD_CONTROL);
    assert_eq!(value(&c), "abc", "Ctrl does nothing there");
}

#[test]
fn ctrl_copies_and_pastes_with_the_standard_style() {
    let mut c = focused_input(ShortcutStyle::Standard, "abc");
    key(&mut c, Key::A, MOD_CONTROL);
    key(&mut c, Key::C, MOD_CONTROL);
    key(&mut c, Key::Right, 0);
    key(&mut c, Key::V, MOD_CONTROL);
    assert_eq!(value(&c), "abcabc");

    let mut c = focused_input(ShortcutStyle::Standard, "abc");
    key(&mut c, Key::A, MOD_SUPER);
    key(&mut c, Key::Right, 0);
    key(&mut c, Key::V, MOD_SUPER);
    assert_eq!(value(&c), "abc", "the Windows key does nothing");
}

#[test]
fn the_default_style_follows_the_platform() {
    assert_eq!(ShortcutStyle::Auto.is_mac(), cfg!(target_os = "macos"));
    assert!(ShortcutStyle::Mac.is_mac() && !ShortcutStyle::Standard.is_mac());
}
