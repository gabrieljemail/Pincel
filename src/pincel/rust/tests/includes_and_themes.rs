//! `<Include>`, stylesheets with variants, and variables a host sets.

use std::fs;
use std::path::{Path, PathBuf};

use pincel_core::canvas::Canvas;
use pincel_core::markup::include::{clear_registered_files, register_file};
use pincel_core::style::Color;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pincel_inc_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn load(dir: &Path, main: &str) -> Canvas {
    let mut c = Canvas::new();
    c.width = 400;
    c.height = 300;
    c.load_xml_file(&dir.join(main)).unwrap_or_else(|e| panic!("{e}"));
    c.draw();
    c
}

fn bg(c: &Canvas, id: &str) -> Color {
    c.root.find(id).unwrap().style.background
}

#[test]
fn an_include_puts_a_fragment_variables_and_animations_where_it_stands() {
    let dir = temp("fragment");
    write(&dir, "parts/card.xml", r##"<Stack id="card" width="50" height="20" background="$accent" animation="pop"/>"##);
    write(&dir, "defs.xml", r##"<Canvas><Var name="accent" value="#ff0000"/><Animation name="pop" duration="1s"><Keyframe at="from" opacity="0"/></Animation></Canvas>"##);
    write(&dir, "main.xml", r##"<Canvas><Include src="defs.xml"/><Stack><Include src="parts/card.xml"/></Stack></Canvas>"##);
    let c = load(&dir, "main.xml");
    assert_eq!(bg(&c, "card").r, 255, "the included variable colors the included element");
    assert!(c.root.find("card").unwrap().animation.is_some());
}

#[test]
fn paths_inside_included_files_are_relative_to_them_and_images_follow() {
    let dir = temp("nested");
    write(&dir, "ui/menu.xml", r##"<Canvas><Include src="parts/row.xml"/></Canvas>"##);
    write(&dir, "ui/parts/row.xml", r##"<Stack id="row" width="30" height="30"><Include src="../shared.xml"/></Stack>"##);
    write(&dir, "ui/shared.xml", r##"<Stack id="shared" width="10" height="10"/>"##);
    let c = load(&dir, "ui/menu.xml");
    assert!(c.root.find("shared").is_some(), "`../shared.xml` is relative to parts/row.xml");

    // An <Image src> in an included file is rewritten relative to the main layout (here the registered name shows it).
    pincel_core::element::register_image("art/pic.png", pincel_core::element::Image::from_rgba(2, 2, vec![255; 16]).unwrap());
    write(&dir, "ui/parts/pic.xml", r##"<Image id="pic" src="../art/pic.png" width="10" height="10"/>"##);
    write(&dir, "ui/with_image.xml", r##"<Canvas><Include src="parts/pic.xml"/></Canvas>"##);
    let c = load(&dir, "ui/with_image.xml");
    assert!(c.root.find("pic").is_some());
    pincel_core::element::clear_registered_images();
}

#[test]
fn a_stylesheet_applies_a_variant_over_the_layout_and_the_host_can_switch_it() {
    let dir = temp("theme");
    write(
        &dir,
        "theme.xml",
        r##"<Stylesheet default="dark">
            <Var name="font" value="Sans"/>
            <Variant name="dark"><Var name="panel" value="#101010"/><Theme><Class name="panel" background="$panel"/></Theme></Variant>
            <Variant name="light"><Var name="panel" value="#f0f0f0"/><Theme><Class name="panel" background="$panel"/></Theme></Variant>
        </Stylesheet>"##,
    );
    write(&dir, "main.xml", r##"<Canvas><Var name="panel" value="#00ff00"/><Stylesheet src="theme.xml"/><Stack id="a" classes="panel" width="10" height="10"/></Canvas>"##);
    let mut c = load(&dir, "main.xml");
    assert_eq!(bg(&c, "a").r, 0x10, "the stylesheet's default variant, replacing the layout's own variable");
    c.set_variant(Some("light")).unwrap();
    assert_eq!(bg(&c, "a").r, 0xf0);
    assert_eq!(c.variant(), Some("light"));
    assert!(c.set_variant(Some("nope")).unwrap_err().to_string().contains("no <Variant name=\"nope\">"));
    assert_eq!(bg(&c, "a").r, 0xf0, "a variant that doesn't exist changes nothing");

    // The include can choose its own variant, which beats the host's.
    write(&dir, "main2.xml", r##"<Canvas><Include src="theme.xml" variant="dark"/><Stack id="a" classes="panel" width="10" height="10"/></Canvas>"##);
    let mut c = load(&dir, "main2.xml");
    c.set_variant(Some("light")).unwrap();
    assert_eq!(bg(&c, "a").r, 0x10);
}

#[test]
fn the_host_sets_variables_and_the_layout_follows() {
    let mut c = Canvas::new();
    c.width = 300;
    c.height = 200;
    c.load_xml(r##"<Canvas><Var name="score" value="0"/><Var name="label" value="Score $score"/><Stack id="s" width="$w" height="10"/><Text id="t">$label</Text></Canvas>"##, Path::new("."))
        .unwrap_err(); // $w isn't declared yet
    c.set_variable("w", "40").unwrap();
    c.load_xml(r##"<Canvas><Var name="score" value="0"/><Var name="label" value="Score $score"/><Stack id="s" width="$w" height="10"/><Text id="t">$label</Text></Canvas>"##, Path::new(".")).unwrap();
    c.draw();
    assert_eq!(c.root.find("s").unwrap().rect.w, 40, "a variable the layout doesn't declare, from the host");
    c.set_variable("w", "80").unwrap();
    c.draw();
    assert_eq!(c.root.find("s").unwrap().rect.w, 80);
    assert_eq!(c.variables().get("w").map(String::as_str), Some("80"));

    // Text between tags doesn't use variables, but attributes do and derived variables see the new value.
    c.load_xml(r##"<Canvas><Var name="score" value="0"/><Var name="label" value="Score $score"/><Stack id="s" width="10" height="10" tooltip="$label"/></Canvas>"##, Path::new(".")).unwrap_err();
    c.load_xml(r##"<Canvas><Var name="score" value="0"/><Var name="size" value="$score"/><Stack id="s" width="$size" height="10"/></Canvas>"##, Path::new(".")).unwrap();
    c.set_variable("score", "55").unwrap();
    c.draw();
    assert_eq!(c.root.find("s").unwrap().rect.w, 55, "a variable built from another follows it");

    // A value the layout can't use is refused and the old one stays.
    assert!(c.set_variable("score", "wide").is_err());
    assert_eq!(c.variables().get("score").map(String::as_str), Some("55"));
    c.clear_variable("score").unwrap();
    c.draw();
    assert_eq!(c.root.find("s").unwrap().rect.w, 0, "the layout's own value again");
}

#[test]
fn reloading_picks_up_a_changed_included_file() {
    let dir = temp("reload");
    write(&dir, "part.xml", r##"<Stack id="p" width="10" height="10"/>"##);
    write(&dir, "main.xml", r##"<Canvas><Include src="part.xml"/></Canvas>"##);
    let mut c = load(&dir, "main.xml");
    assert_eq!(c.root.find("p").unwrap().style.size.width(), 10);
    write(&dir, "part.xml", r##"<Stack id="p" width="70" height="10"/>"##);
    c.reload().unwrap();
    assert_eq!(c.root.find("p").unwrap().style.size.width(), 70);
    write(&dir, "part.xml", r##"<Stack id="p" nonsense="1"/>"##);
    assert!(c.reload().is_err());
    assert_eq!(c.root.find("p").unwrap().style.size.width(), 70, "a broken file keeps the last good layout");
}

#[test]
fn mistakes_name_the_included_file_and_loops_are_caught() {
    let dir = temp("errors");
    write(&dir, "bad.xml", "<Stack>\n  <Stack bogus=\"1\"/>\n</Stack>");
    write(&dir, "main.xml", "<Canvas>\n  <Include src=\"bad.xml\"/>\n</Canvas>");
    let err = Canvas::new().load_xml_file(&dir.join("main.xml")).unwrap_err().to_string();
    assert!(err.contains("bad.xml:2:"), "{err}");
    assert!(err.contains("main.xml:2:3"), "the error points at the <Include> in the main layout: {err}");

    write(&dir, "a.xml", r#"<Canvas><Include src="b.xml"/></Canvas>"#);
    write(&dir, "b.xml", r#"<Canvas><Include src="a.xml"/></Canvas>"#);
    let err = Canvas::new().load_xml_file(&dir.join("a.xml")).unwrap_err().to_string();
    assert!(err.contains("includes itself"), "{err}");

    let err = Canvas::new().load_xml(r#"<Canvas><Include src="missing.xml"/></Canvas>"#, &dir).unwrap_err().to_string();
    assert!(err.contains("can't read the included file `missing.xml`"), "{err}");
    let err = Canvas::new().load_xml(r#"<Canvas><Include/></Canvas>"#, &dir).unwrap_err().to_string();
    assert!(err.contains("needs a `src`"), "{err}");
    let err = Canvas::new().load_xml(r#"<Include src="a.xml"/>"#, &dir).unwrap_err().to_string();
    assert!(err.contains("can't start with <Include>"), "{err}");
}

#[test]
fn a_host_without_files_registers_them_by_name() {
    clear_registered_files();
    register_file("parts/header.xml", r##"<Stack id="header" width="20" height="20"/>"##);
    let mut c = Canvas::new();
    c.load_xml(r##"<Canvas><Include src="./parts/header.xml"/></Canvas>"##, Path::new("/nowhere")).unwrap();
    assert!(c.root.find("header").is_some());
    clear_registered_files();
}
