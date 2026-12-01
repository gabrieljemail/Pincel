//! Modal, `autoHide`, and the `open` / `close` trigger actions.

use std::path::Path;

use pincel_core::canvas::Canvas;
use pincel_core::input::{Key, KeyAction, KeyEvent};
use pincel_core::testing::{click, move_mouse};

fn load(xml: &str) -> Canvas {
    let mut c = Canvas::new();
    c.width = 400;
    c.height = 300;
    c.set_time(0.0);
    c.load_xml(xml, Path::new(".")).unwrap_or_else(|e| panic!("{e}"));
    c.draw();
    c
}

const PAGE: &str = r##"<Canvas>
    <Button id="open" width="80" height="30" on:click="open(#dialog)"><Text>Open</Text></Button>
    <Modal id="dialog">
        <Stack id="card" width="200" height="100" background="#223344"><Button id="ok" width="60" height="30" on:click="close(#dialog)"/></Stack>
    </Modal>
</Canvas>"##;

fn shown(c: &Canvas) -> bool {
    c.root.find("dialog").unwrap().style.visible
}

#[test]
fn a_modal_is_hidden_until_opened_covers_the_canvas_and_centers_its_content() {
    let mut c = load(PAGE);
    assert!(!shown(&c));
    click(&mut c, 20.0, 10.0);
    c.draw();
    assert!(shown(&c), "the trigger opened it");
    let scrim = c.root.find("dialog").unwrap().rect;
    assert_eq!((scrim.x, scrim.y, scrim.w, scrim.h), (0, 0, 400, 300), "the scrim covers the canvas");
    let card = c.root.find("card").unwrap().rect;
    assert_eq!((card.x + card.w / 2, card.y + card.h / 2), (200, 150), "the content is centered");
}

#[test]
fn clicking_the_scrim_closes_it_but_clicking_the_content_does_not() {
    let mut c = load(PAGE);
    click(&mut c, 20.0, 10.0);
    c.draw();
    click(&mut c, 200.0, 150.0); // on the card
    c.draw();
    assert!(shown(&c), "a click on the content leaves it open");
    click(&mut c, 10.0, 290.0); // on the scrim
    c.draw();
    assert!(!shown(&c));
}

#[test]
fn nothing_under_the_scrim_gets_the_click() {
    let mut c = load(PAGE);
    click(&mut c, 20.0, 10.0);
    c.draw();
    assert!(shown(&c));
    // The Open button is under the scrim now: pressing it closes the modal (a scrim click), and doesn't reopen it.
    click(&mut c, 20.0, 10.0);
    c.draw();
    assert!(!shown(&c));
}

#[test]
fn escape_closes_it_and_a_dialog_that_must_be_answered_ignores_both() {
    let mut c = load(PAGE);
    click(&mut c, 20.0, 10.0);
    c.draw();
    c.input.set_keyboard(vec![KeyEvent { key: Key::Escape, action: KeyAction::Press }], String::new(), 0);
    c.draw();
    assert!(!shown(&c));

    let mut c = load(&PAGE.replace("<Modal id=\"dialog\">", "<Modal id=\"dialog\" dismiss=\"false\">"));
    click(&mut c, 20.0, 10.0);
    c.draw();
    c.input.set_keyboard(vec![KeyEvent { key: Key::Escape, action: KeyAction::Press }], String::new(), 0);
    c.draw();
    click(&mut c, 10.0, 290.0);
    c.draw();
    assert!(shown(&c), "dismiss=false: only its own buttons close it");
    let ok = c.root.find("ok").unwrap().rect;
    click(&mut c, (ok.x + 5) as f32, (ok.y + 5) as f32);
    c.draw();
    assert!(!shown(&c), "the OK button's close(#dialog) works");
}

#[test]
fn a_modal_can_start_open_and_hover_still_reaches_its_buttons() {
    let mut c = load(&PAGE.replace("<Modal id=\"dialog\">", "<Modal id=\"dialog\" open=\"true\">"));
    assert!(shown(&c));
    let ok = c.root.find("ok").unwrap().rect;
    move_mouse(&mut c, (ok.x + 5) as f32, (ok.y + 5) as f32);
    c.draw();
    assert!(c.root.find("ok").unwrap().interaction.hovered);
}

#[test]
fn auto_hide_hides_after_the_time_and_starts_over_when_shown_again() {
    let mut c = load(r##"<Canvas><Stack id="toast" width="50" height="20" autoHide="2s"/></Canvas>"##);
    assert!(c.root.find("toast").unwrap().style.visible);
    c.set_time(1.0);
    c.draw();
    assert!(c.root.find("toast").unwrap().style.visible, "not yet");
    assert!(c.is_animating(), "the canvas keeps drawing while it waits");
    c.set_time(2.5);
    c.draw();
    assert!(!c.root.find("toast").unwrap().style.visible, "hidden after 2 seconds");
    c.root.find_mut("toast").unwrap().style.visible = true;
    c.set_time(3.0);
    c.draw();
    c.set_time(4.0);
    c.draw();
    assert!(c.root.find("toast").unwrap().style.visible, "the count started over");
    c.set_time(5.5);
    c.draw();
    assert!(!c.root.find("toast").unwrap().style.visible);
    assert!(!c.is_animating());
}
