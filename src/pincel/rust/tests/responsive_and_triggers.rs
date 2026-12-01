//! Responsive states, richer keyframes and easings, and triggers (`on:click="..."`).

use std::path::Path;

use pincel_core::canvas::{Canvas, HostEvent};
use pincel_core::testing::{click, move_mouse};

fn load(width: u32, height: u32, xml: &str) -> Canvas {
    let mut c = Canvas::new();
    c.width = width;
    c.height = height;
    c.set_time(0.0);
    c.load_xml(xml, Path::new(".")).unwrap_or_else(|e| panic!("{e}"));
    c.draw();
    c
}

fn width_of(c: &Canvas, id: &str) -> i32 {
    c.root.find(id).unwrap().rect.w
}

// ---- Responsive ----

#[test]
fn size_classes_switch_with_the_canvas_width() {
    let xml = r##"<Canvas>
        <Stack id="a" width="50" height="20" compact:width="80" expanded:width="120"/>
    </Canvas>"##;
    let mut c = load(400, 300, xml);
    assert_eq!(width_of(&c, "a"), 80, "400 is compact (under 600)");
    c.width = 700;
    c.draw();
    assert_eq!(width_of(&c, "a"), 50, "700 is medium, which has no rule");
    c.width = 1000;
    c.draw();
    assert_eq!(width_of(&c, "a"), 120, "1000 is expanded");
}

#[test]
fn the_canvas_can_move_the_breakpoints() {
    let xml = r##"<Canvas compactBelow="300" expandedFrom="500">
        <Stack id="a" width="50" height="20" compact:width="80"/>
    </Canvas>"##;
    let mut c = load(400, 600, xml);
    assert_eq!(width_of(&c, "a"), 50, "400 isn't compact when compact is under 300");
    c.width = 250;
    c.draw();
    assert_eq!(width_of(&c, "a"), 80);
}

#[test]
fn a_responsive_rule_can_hide_something_and_turn_a_row_into_a_column() {
    let xml = r##"<Canvas>
        <Row id="row" compact:orientation="vertical">
            <Stack id="one" width="40" height="20"/>
            <Stack id="two" width="40" height="20"/>
        </Row>
        <Stack id="side" width="30" height="30" compact:visible="false"/>
    </Canvas>"##;
    let mut c = load(1000, 600, xml);
    let (one, two) = (c.root.find("one").unwrap().rect, c.root.find("two").unwrap().rect);
    assert_eq!(one.y, two.y, "side by side when wide");
    assert!(c.root.find("side").unwrap().style.visible);

    c.width = 320;
    c.draw();
    let (one, two) = (c.root.find("one").unwrap().rect, c.root.find("two").unwrap().rect);
    assert!(two.y > one.y && two.x == one.x, "stacked when compact");
    assert!(!c.root.find("side").unwrap().style.visible, "hidden while compact");

    c.width = 1000;
    c.draw();
    assert!(c.root.find("side").unwrap().style.visible, "and back again");
    assert_eq!(c.root.find("one").unwrap().rect.y, c.root.find("two").unwrap().rect.y);
}

#[test]
fn portrait_and_landscape_follow_the_shape() {
    let xml = r##"<Canvas><Stack id="a" width="50" height="20" portrait:width="90"/></Canvas>"##;
    let mut c = load(400, 300, xml);
    assert_eq!(width_of(&c, "a"), 50);
    c.width = 300;
    c.height = 500;
    c.draw();
    assert_eq!(width_of(&c, "a"), 90);
}

// ---- Keyframes and easings ----

#[test]
fn keyframes_can_animate_size_and_radius() {
    let xml = r##"<Canvas>
        <Animation name="grow" duration="1s" easing="linear" fill="forwards">
            <Keyframe at="from" width="40" height="20"/>
            <Keyframe at="to" width="140" height="60" cornerRadius="10"/>
        </Animation>
        <Stack id="a" animation="grow"/>
    </Canvas>"##;
    let mut c = load(500, 400, xml);
    c.set_time(0.5);
    c.draw();
    let a = c.root.find("a").unwrap().rect;
    assert_eq!((a.w, a.h), (90, 40), "halfway between 40x20 and 140x60");
    c.set_time(2.0);
    c.draw();
    let a = c.root.find("a").unwrap().rect;
    assert_eq!((a.w, a.h), (140, 60));
}

#[test]
fn a_width_transition_eases_between_two_sizes() {
    let xml = r##"<Canvas><Stack id="a" width="40" height="20" transition="1s linear" hover:width="140"/></Canvas>"##;
    let mut c = load(500, 400, xml);
    assert_eq!(width_of(&c, "a"), 40);
    move_mouse(&mut c, 10.0, 10.0);
    c.set_time(0.1);
    c.draw();
    c.set_time(0.6);
    c.draw();
    let w = width_of(&c, "a");
    assert!((40..140).contains(&w) && w > 60, "partway there, got {w}");
    c.set_time(3.0);
    c.draw();
    assert_eq!(width_of(&c, "a"), 140);
}

#[test]
fn a_keyframe_can_ease_to_the_next_with_its_own_easing() {
    let xml = r##"<Canvas>
        <Animation name="a" duration="1s" easing="linear" fill="forwards">
            <Keyframe at="from" translateX="0" easing="steps(2)"/>
            <Keyframe at="to" translateX="100"/>
        </Animation>
        <Stack id="x" width="10" height="10" animation="a"/>
    </Canvas>"##;
    let mut c = load(500, 400, xml);
    c.set_time(0.4);
    c.draw();
    assert_eq!(c.root.find("x").unwrap().translate().0, 0.0, "steps(2) hasn't taken its first step at 40%");
    c.set_time(0.6);
    c.draw();
    assert_eq!(c.root.find("x").unwrap().translate().0, 50.0);
}

#[test]
fn new_easings_are_read_and_bad_ones_say_what_to_write() {
    use pincel_core::markup::value::easing;
    use pincel_core::style::Easing;
    assert_eq!(easing("cubic-bezier(0.1, 0.7, 1, 0.1)"), Ok(Easing::CubicBezier(0.1, 0.7, 1.0, 0.1)));
    assert_eq!(easing("steps(4)"), Ok(Easing::Steps(4)));
    assert_eq!(easing("spring"), Ok(Easing::Spring));
    assert!(easing("cubic-bezier(2, 0, 1, 1)").unwrap_err().contains("between 0 and 1"));
    assert!(easing("steps(0)").unwrap_err().contains("steps(n)"));
    // Overshooting easings really pass the end.
    assert!(pincel_core::anim::ease(Easing::EaseOutBack, 0.7) > 1.0);
    assert_eq!(pincel_core::anim::ease(Easing::EaseOutBounce, 1.0), 1.0);
    assert_eq!(pincel_core::anim::ease(Easing::Spring, 1.0), 1.0);
}

// ---- Triggers ----

#[test]
fn a_click_trigger_changes_other_elements_and_tells_the_host() {
    let xml = r##"<Canvas>
        <Button id="go" width="60" height="30" on:click="set(#panel, opacity=0.25); toggle(#extra); emit(went)"/>
        <Stack id="panel" width="50" height="50"/>
        <Stack id="extra" width="10" height="10"/>
    </Canvas>"##;
    let mut c = load(300, 300, xml);
    assert!(c.take_events().is_empty());
    click(&mut c, 20.0, 10.0);
    c.draw();
    assert_eq!(c.root.find("panel").unwrap().style.opacity, 0.25);
    assert!(!c.root.find("extra").unwrap().style.visible);
    assert_eq!(c.take_events(), vec![HostEvent { name: "went".into(), element: "go".into() }]);
    assert!(c.take_events().is_empty(), "read once");
}

#[test]
fn hover_and_leave_triggers_fire_once_each() {
    let xml = r##"<Canvas>
        <Button id="b" width="60" height="30" on:hover="emit(in)" on:leave="emit(out)"/>
    </Canvas>"##;
    let mut c = load(300, 300, xml);
    move_mouse(&mut c, 20.0, 10.0);
    c.draw();
    c.draw();
    move_mouse(&mut c, 200.0, 200.0);
    c.draw();
    c.draw();
    let names: Vec<String> = c.take_events().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["in", "out"]);
}

#[test]
fn show_and_hide_triggers_follow_visibility_and_play_starts_an_animation() {
    let xml = r##"<Canvas>
        <Animation name="pop" duration="1s"><Keyframe at="from" opacity="0"/><Keyframe at="to" opacity="1"/></Animation>
        <Stack id="s" width="20" height="20" on:show="emit(shown); play(pop)" on:hide="emit(hidden)"/>
        <Button id="b" width="40" height="20" on:click="toggle(#s)"/>
    </Canvas>"##;
    let mut c = load(300, 300, xml);
    c.draw();
    let names: Vec<String> = c.take_events().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["shown"], "shown when it first appears");
    assert!(c.root.find("s").unwrap().animation.is_some(), "play set the animation");

    c.root.find_mut("s").unwrap().style.visible = false;
    c.draw();
    c.draw();
    let names: Vec<String> = c.take_events().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["hidden"]);
    c.root.find_mut("s").unwrap().style.visible = true;
    c.draw();
    let names: Vec<String> = c.take_events().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["shown"], "and again each time it comes back");
}

#[test]
fn a_switch_change_trigger_fires_when_it_flips() {
    let xml = r##"<Canvas><Switch id="sw" on:change="emit(flipped)"/></Canvas>"##;
    let mut c = load(300, 300, xml);
    click(&mut c, 20.0, 12.0);
    c.draw();
    c.draw();
    let names: Vec<String> = c.take_events().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["flipped"]);
}

#[test]
fn trigger_mistakes_are_reported_with_the_attribute() {
    let err = |xml: &str| Canvas::new().load_xml(xml, Path::new(".")).unwrap_err().to_string();
    assert!(err(r#"<Canvas><Button on:tap="emit(a)"/></Canvas>"#).contains("isn't an event"));
    assert!(err(r#"<Canvas><Button on:click="jump(#a)"/></Canvas>"#).contains("unknown action"));
    assert!(err(r#"<Canvas><Button on:click="play(nothing)"/></Canvas>"#).contains("no animation named `nothing`"));
}

// ---- Defaults ----

#[test]
fn defaults_apply_to_every_element_that_can_take_them_and_lose_to_anything_more_specific() {
    let xml = r##"<Canvas>
        <Defaults cornerRadius="6" transition="0.2s" src="ignored.png"/>
        <Theme><Button cornerRadius="12"/></Theme>
        <Stack id="s" width="10" height="10"/>
        <Button id="b" width="10" height="10"/>
        <Stack id="own" width="10" height="10" cornerRadius="3"/>
    </Canvas>"##;
    let c = load(300, 300, xml);
    assert_eq!(c.root.find("s").unwrap().style.corner_radius, 6);
    assert_eq!(c.root.find("s").unwrap().style.transition.duration, 0.2);
    assert_eq!(c.root.find("b").unwrap().style.corner_radius, 12, "the theme beats the defaults");
    assert_eq!(c.root.find("own").unwrap().style.corner_radius, 3, "and the element's own beats both");
}

#[test]
fn a_canvas_remembers_its_default_layout() {
    let dir = std::env::temp_dir().join("pincel_default_layout_test");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("home.xml");
    std::fs::write(&file, r#"<Canvas><Stack id="home" width="10" height="10"/></Canvas>"#).unwrap();
    let mut c = Canvas::new();
    assert!(c.load_default_layout().unwrap_err().to_string().contains("no default layout"));
    c.set_default_layout(&file);
    c.load_default_layout().unwrap();
    assert!(c.root.find("home").is_some());
}
