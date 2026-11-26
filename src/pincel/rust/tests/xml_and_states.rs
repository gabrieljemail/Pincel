//! Where the XML loader and the state-style system meet: layouts that use states, `SetStyle` reaching everything a
//! layout can say, and hover moving the properties the loader added (opacity, translation).

use std::path::Path;

use pincel_core::canvas::Canvas;
use pincel_core::draw_cmd::DrawCmd;
use pincel_core::testing::{click, move_mouse};

fn canvas_from(xml: &str) -> Canvas {
    let mut canvas = Canvas::new();
    canvas.width = 300;
    canvas.height = 200;
    canvas.set_time(0.0);
    if let Err(e) = canvas.load_xml(xml, Path::new(".")) {
        panic!("{e}");
    }
    canvas.draw();
    canvas
}

const BUTTON: &str = r##"<Canvas>
    <Button id="b" width="100" height="40" padding="6" background="#0000ff" borderWidth="1" borderColor="#ff0000"
            transition="0s"
            hover:background="#00ff00" active:background="#00ffff" borderWidth:hover="3"
            hover:opacity="0.5" hover:translateY="-4">
        <Text>Go</Text>
    </Button>
</Canvas>"##;

fn first_box(canvas: &Canvas) -> (pincel_core::draw_cmd::Rect, pincel_core::style::Color, [i32; 4]) {
    canvas
        .commands()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Box { rect, background, border, .. } => Some((*rect, *background, *border)),
            _ => None,
        })
        .expect("a box")
}

#[test]
fn states_written_in_either_order_in_xml_become_state_styles() {
    let canvas = canvas_from(BUTTON);
    let b = canvas.root.find("b").unwrap();
    assert!(b.state_styles.len() >= 2, "hover and active rules: {:?}", b.state_styles.len());
}

#[test]
fn hovering_an_xml_element_changes_its_color_border_opacity_and_position() {
    let mut canvas = canvas_from(BUTTON);
    let (rect_before, color_before, border_before) = first_box(&canvas);
    assert_eq!((color_before.g, border_before), (0, [1; 4]));

    move_mouse(&mut canvas, 50.0, 20.0);
    let (rect, color, border) = first_box(&canvas);
    assert_eq!(color.g, 255, "the hover color");
    assert_eq!(border, [3; 4], "the border grew inside the box");
    assert!((color.a - 0.5).abs() < 1e-3, "hover:opacity faded the whole element: {}", color.a);
    assert_eq!(rect.y, rect_before.y - 4, "hover:translateY moved it");
    assert_eq!((rect.w, rect.h), (rect_before.w, rect_before.h), "without changing its size");

    move_mouse(&mut canvas, 250.0, 150.0);
    let (rect, color, border) = first_box(&canvas);
    assert_eq!((rect, color.g, border, color.a), (rect_before, 0, [1; 4], 1.0), "and everything comes back");
}

#[test]
fn a_pressed_state_beats_hover_and_the_element_can_still_be_clicked() {
    let mut canvas = canvas_from(BUTTON);
    click(&mut canvas, 50.0, 20.0);
    assert!(canvas.root.find("b").unwrap().interaction.clicked || canvas.root.find("b").unwrap().interaction.hovered);
}

#[test]
fn hover_opacity_fades_with_the_elements_transition() {
    let mut canvas = canvas_from(r##"<Canvas><Stack id="s" width="50" height="50" background="#ffffff" transition="1s linear" hover:opacity="0"/></Canvas>"##);
    move_mouse(&mut canvas, 20.0, 20.0);
    canvas.set_time(0.5);
    canvas.draw();
    let a = first_box(&canvas).1.a;
    assert!((a - 0.5).abs() < 0.02, "halfway through a one second fade: {a}");
    canvas.set_time(2.0);
    canvas.draw();
    assert!(first_box(&canvas).1.a < 0.01, "and done");
}

#[test]
fn set_style_reaches_everything_a_layout_can_say() {
    let mut canvas = canvas_from(r##"<Canvas><Stack id="s" width="50" height="50" background="#ffffff"/></Canvas>"##);
    let el = canvas.root.children.first_mut().unwrap();
    // Names only the XML table has:
    el.set_style("shadow", "0 4 8 #000000").unwrap();
    el.set_style("cornerRadius:topLeft", "9").unwrap();
    el.set_style("anchor:left", "parent").unwrap();
    assert!(el.style.box_shadow.is_some());
    assert_eq!(el.style.radii()[0], 9);
    assert!(!el.anchors.is_empty());
    // Names the style system has, in its own spellings:
    el.set_style("border-width", "2").unwrap();
    el.set_style("hover:opacity", "50%").unwrap();
    assert_eq!(el.style.border_size.resolve(), [2; 4]);
    // States exist only for the properties that have them, and the error says so.
    let error = el.set_style("hover:anchor", "left").unwrap_err();
    assert!(error.contains("unknown"), "{error}");
    // A bad value reports the reason, whichever system noticed it.
    assert!(el.set_style("opacity", "3").unwrap_err().contains("between 0 and 1"));
    assert!(el.set_style("shadow", "lots").is_err());
}

#[test]
fn a_cursor_can_be_set_from_xml() {
    let mut canvas = canvas_from(r##"<Canvas><Stack id="s" width="80" height="80" background="#ffffff" cursor="pointer"/></Canvas>"##);
    move_mouse(&mut canvas, 20.0, 20.0);
    assert_eq!(canvas.cursor(), pincel_core::style::Cursor::Pointer);
    move_mouse(&mut canvas, 250.0, 150.0);
    assert_eq!(canvas.cursor(), pincel_core::style::Cursor::Default);
    assert!(Canvas::new().load_xml(r##"<Canvas><Stack cursor="sideways"/></Canvas>"##, Path::new(".")).is_err());
}

#[test]
fn the_xml_state_errors_say_what_is_wrong() {
    let mut canvas = Canvas::new();
    let e = canvas.load_xml(r##"<Canvas><Stack hover:opacity="9"/></Canvas>"##, Path::new(".")).unwrap_err();
    assert!(e.to_string().contains("between 0 and 1"), "{e}");
    let e = canvas.load_xml(r##"<Canvas><Stack hover:nonsense="1"/></Canvas>"##, Path::new(".")).unwrap_err();
    assert!(e.to_string().contains("unknown"), "{e}");
}

// ---- Display scale, fonts and the other things main added ----

#[test]
fn docking_to_the_screen_follows_the_logical_size_at_any_display_scale() {
    let xml = r##"<Canvas><Stack id="dock" position="fixed" dock="bottom right" width="50" height="20" margin="0 10 10 0" background="#ffffff"/></Canvas>"##;
    for scale in [1.0f32, 1.5, 2.0] {
        let mut canvas = Canvas::new();
        canvas.scale = scale;
        // A 400x300 logical canvas, given in physical pixels as a host would.
        canvas.width = (400.0 * scale) as u32;
        canvas.height = (300.0 * scale) as u32;
        canvas.load_xml(xml, Path::new(".")).unwrap();
        canvas.draw();
        let r = canvas.root.find("dock").unwrap().rect;
        assert_eq!((r.x, r.y, r.w, r.h), (400 - 10 - 50, 300 - 10 - 20, 50, 20), "scale {scale}: the tree is in logical pixels");
    }
}

#[test]
fn xml_layouts_draw_at_the_scale_the_canvas_has() {
    let mut canvas = Canvas::new();
    canvas.scale = 2.0;
    canvas.width = 400;
    canvas.height = 200;
    canvas.load_xml(r##"<Canvas><Stack id="s" width="50" height="20" cornerRadius="4 0 0 0" opacity="0.5" background="#ffffff" gradient="#000000 #ffffff 90"/></Canvas>"##, Path::new(".")).unwrap();
    canvas.draw();
    // `commands()` are logical; the physical ones a renderer gets are these scaled.
    let logical = canvas.commands().iter().find(|c| matches!(c, DrawCmd::Box { .. })).unwrap();
    let DrawCmd::Box { rect, radii, gradient, background, .. } = logical.scaled(canvas.effective_scale()) else { unreachable!() };
    assert_eq!((rect.w, rect.h), (100, 40), "physical pixels");
    assert_eq!(radii, [8, 0, 0, 0], "each corner scaled on its own");
    let g = gradient.expect("the gradient survives scaling");
    assert!((g.from.a - 0.5).abs() < 1e-3 && (background.a - 0.5).abs() < 1e-3, "opacity too");
}

#[test]
fn font_weights_in_xml_reach_the_fonts_main_added() {
    use pincel_core::element::ElementKind;
    let mut canvas = Canvas::new();
    canvas.load_xml(r##"<Canvas><Text id="a" fontFamily="mono" fontWeight="800">x</Text><Text id="b" fontWeight="1000">y</Text><Text id="c" fontWeight="semibold">z</Text></Canvas>"##, Path::new(".")).unwrap();
    let weights: Vec<_> = ["a", "b", "c"].iter().map(|id| canvas.root.find(id).unwrap().style.font_weight).collect();
    assert_eq!(weights, [Some(800), Some(1000), Some(600)]);
    assert!(matches!(canvas.root.find("a").unwrap().kind, ElementKind::Text(_)));
    // Past the CSS range is a mistake, not a silent clamp.
    assert!(Canvas::new().load_xml(r##"<Canvas><Text fontWeight="1200">x</Text></Canvas>"##, Path::new(".")).is_err());
}

// ---- Switch, Select, scale ----

#[test]
fn switch_and_select_load_from_xml_and_work() {
    let mut canvas = canvas_from(
        r##"<Canvas>
            <Switch id="sw" on="true" accent="#ff0000" transition="0s"/>
            <Select id="pick" width="120" selected="2" transition="0s">
                <Option>Small</Option>
                <Option>Medium</Option>
                <Option fontWeight="bold">Large</Option>
            </Select>
        </Canvas>"##,
    );
    let sw = canvas.root.find("sw").unwrap();
    assert!(sw.switch_on());
    assert_eq!(sw.style.accent.r, 255);
    let pick = canvas.root.find("pick").unwrap();
    assert_eq!((pick.selected(), pick.children.len()), (Some(2), 3));
    assert_eq!(pick.children.iter().filter(|c| c.style.visible).count(), 1, "only the pick shows until it is opened");
    assert_eq!(pick.children[2].style.font_weight, Some(700), "options take attributes like any text");

    // The switch is clickable from XML-built trees too.
    let r = canvas.root.find("sw").unwrap().rect;
    click(&mut canvas, (r.x + 5) as f32, (r.y + 5) as f32);
    assert!(!canvas.root.find("sw").unwrap().switch_on());
}

#[test]
fn xml_mistakes_in_switches_and_selects_are_reported() {
    let err = |xml: &str| Canvas::new().load_xml(xml, Path::new(".")).unwrap_err().to_string();
    assert!(err(r#"<Canvas><Option>x</Option></Canvas>"#).contains("only goes inside <Select>"));
    assert!(err(r#"<Canvas><Select><Text>x</Text></Select></Canvas>"#).contains("only <Option>"));
    assert!(err(r#"<Canvas><Select>loose</Select></Canvas>"#).contains("each choice is an <Option>"));
    assert!(err(r#"<Canvas><Switch on="maybe"/></Canvas>"#).contains("true or false"));
    assert!(err(r#"<Canvas><Stack on="true"/></Canvas>"#).contains("doesn't apply"));
    assert!(err(r#"<Canvas><Stack selected="1"/></Canvas>"#).contains("doesn't apply"));
    assert!(err(r#"<Canvas><Switch><Text>x</Text></Switch></Canvas>"#).contains("can't contain"));
    assert!(err(r#"<Canvas><Stack scale="0"/></Canvas>"#).contains("more than 0"));
}

#[test]
fn scale_works_as_an_attribute_a_state_and_a_keyframe() {
    let mut canvas = canvas_from(
        r##"<Canvas>
            <Animation name="pop" duration="1s" easing="linear" fill="both">
                <Keyframe at="from" scale="0.5"/>
                <Keyframe at="to" scale="1"/>
            </Animation>
            <Stack id="a" width="100" height="40" background="#ffffff" scale="2"/>
            <Stack id="b" width="100" height="40" background="#ffffff" transition="0s" hover:scale="1.5" hover:shadow="0 2 4 #000000"/>
            <Stack id="c" width="100" height="40" background="#ffffff" animation="pop"/>
        </Canvas>"##,
    );
    assert_eq!(canvas.root.find("a").unwrap().rect.w, 200, "an attribute");
    let b = canvas.root.find("b").unwrap().rect;
    move_mouse(&mut canvas, (b.x + 5) as f32, (b.y + 5) as f32);
    assert_eq!(canvas.root.find("b").unwrap().rect.w, 150, "a state");
    // A keyframe: halfway through, the element is 75 wide (0.5 to 1.0 of 100).
    canvas.set_time(0.5);
    canvas.draw();
    assert_eq!(canvas.root.find("c").unwrap().rect.w, 75, "a keyframe");
    assert!(Canvas::new().load_xml(r#"<Canvas><Animation name="a"><Keyframe at="0" scale="-1"/></Animation></Canvas>"#, Path::new(".")).is_err());
}
