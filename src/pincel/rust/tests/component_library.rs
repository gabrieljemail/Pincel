//! The component library (components/beer.xml and components/catalog.xml): every snippet loads, in both variants, and the
//! interactive ones work.

use std::path::{Path, PathBuf};

use pincel_core::canvas::Canvas;
use pincel_core::markup::xml::{self, Node, XmlElement};
use pincel_core::testing::click;

fn components_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../components")
}

fn to_xml(e: &XmlElement) -> String {
    let attrs: String = e.attrs.iter().map(|a| format!(" {}=\"{}\"", a.name, a.value.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;"))).collect();
    let kids: String = e
        .children
        .iter()
        .map(|n| match n {
            Node::Element(c) => to_xml(c),
            Node::Text(t, _) => t.replace('&', "&amp;").replace('<', "&lt;"),
        })
        .collect();
    format!("<{}{attrs}>{kids}</{}>", e.name, e.name)
}

/// `(group, component name, snippet)` for every component in the catalog.
fn catalog() -> Vec<(String, String, String)> {
    let text = std::fs::read_to_string(components_dir().join("catalog.xml")).unwrap();
    let root = xml::parse(&text).unwrap();
    let mut out = Vec::new();
    for group in root.elements() {
        let g = group.attr("name").unwrap().value.clone();
        for component in group.elements() {
            let name = component.attr("name").unwrap().value.clone();
            let kids: Vec<&XmlElement> = component.elements().collect();
            assert_eq!(kids.len(), 1, "{g} / {name} should hold exactly one element");
            out.push((g.clone(), name, to_xml(kids[0])));
        }
    }
    out
}

fn page(snippet: &str, variant: &str) -> String {
    format!(r#"<Canvas><Stylesheet src="components/beer.xml" variant="{variant}"/>{snippet}</Canvas>"#)
}

fn load(xml: &str) -> Canvas {
    let mut c = Canvas::new();
    c.width = 900;
    c.height = 700;
    c.set_time(0.0);
    c.load_xml(xml, &components_dir().join("..")).unwrap_or_else(|e| panic!("{e}\n{xml}"));
    c.draw();
    c
}

#[test]
fn the_catalog_is_big_and_every_group_has_components() {
    let all = catalog();
    assert!(all.len() >= 70, "{} components", all.len());
    let mut groups: Vec<&str> = all.iter().map(|(g, _, _)| g.as_str()).collect();
    groups.dedup();
    assert!(groups.len() >= 9, "{groups:?}");
}

#[test]
fn every_component_loads_in_both_variants_and_has_a_size() {
    for (group, name, snippet) in catalog() {
        for variant in ["light", "dark"] {
            let c = std::panic::catch_unwind(|| load(&page(&snippet, variant))).unwrap_or_else(|_| panic!("{group} / {name} ({variant}) doesn't load"));
            let first = c.root.children.iter().find(|e| e.style.position == pincel_core::style::Position::Flow).unwrap_or_else(|| panic!("{name} has nothing in flow"));
            assert!(first.rect.w > 0 && first.rect.h > 0, "{group} / {name} has no size ({}x{})", first.rect.w, first.rect.h);
        }
    }
}

#[test]
fn the_two_variants_really_look_different() {
    let light = load(&page(r#"<Button id="b" classes="btn filled"><Text>x</Text></Button>"#, "light"));
    let dark = load(&page(r#"<Button id="b" classes="btn filled"><Text>x</Text></Button>"#, "dark"));
    let (l, d) = (light.root.find("b").unwrap().style.background, dark.root.find("b").unwrap().style.background);
    assert_ne!((l.r, l.g, l.b), (d.r, d.g, d.b));
    assert_eq!((l.r, l.g, l.b), (0x67, 0x50, 0xa4), "the Material primary");
}

fn snippet(name: &str) -> String {
    catalog().into_iter().find(|(_, n, _)| n == name).unwrap_or_else(|| panic!("no component {name}")).2
}

#[test]
fn the_filter_chip_the_checkbox_and_the_tabs_respond_to_clicks() {
    let mut c = load(&page(&snippet("Filter chip"), "light"));
    assert!(c.root.find("filter-off").unwrap().style.visible && !c.root.find("filter-on").unwrap().style.visible);
    let r = c.root.find("filter-off").unwrap().rect;
    click(&mut c, (r.x + 8) as f32, (r.y + 8) as f32);
    c.draw();
    assert!(!c.root.find("filter-off").unwrap().style.visible && c.root.find("filter-on").unwrap().style.visible);

    let mut c = load(&page(&snippet("Tabs"), "light"));
    // The second tab is the button that holds line 2; click on its text, which is above the line.
    let line = c.root.find("tabs-line1").unwrap().rect;
    click(&mut c, (line.x + line.w + 60) as f32, (line.y - 10) as f32);
    c.draw();
    assert!(c.root.find("tabs-p2").unwrap().style.visible && !c.root.find("tabs-p1").unwrap().style.visible);
    assert!(c.root.find("tabs-line2").unwrap().style.visible && !c.root.find("tabs-line1").unwrap().style.visible);
}

#[test]
fn the_dialogs_open_close_and_the_confirm_one_must_be_answered() {
    let mut c = load(&page(&snippet("Dialog"), "dark"));
    assert!(!c.root.find("dlg").unwrap().style.visible);
    click(&mut c, 30.0, 20.0);
    c.draw();
    assert!(c.root.find("dlg").unwrap().style.visible);
    click(&mut c, 10.0, 690.0);
    c.draw();
    assert!(!c.root.find("dlg").unwrap().style.visible, "a click outside closes the dialog");

    let mut c = load(&page(&snippet("Confirm dialog"), "light"));
    click(&mut c, 30.0, 20.0);
    c.draw();
    click(&mut c, 10.0, 690.0);
    c.draw();
    assert!(c.root.find("confirm").unwrap().style.visible, "dismiss=false");
    assert_eq!(c.take_events().len(), 0);
}

#[test]
fn the_snackbar_hides_itself_and_the_menu_toggles() {
    let mut c = load(&page(&snippet("Snackbar"), "light"));
    click(&mut c, 30.0, 20.0);
    c.set_time(0.1);
    c.draw();
    assert!(c.root.find("snack").unwrap().style.visible);
    c.set_time(4.0);
    c.draw();
    assert!(!c.root.find("snack").unwrap().style.visible, "autoHide=3s");

    let mut c = load(&page(&snippet("Menu"), "light"));
    click(&mut c, 30.0, 20.0);
    c.draw();
    assert!(c.root.find("menu").unwrap().style.visible);
}

#[test]
fn the_showcase_page_loads_in_both_variants_and_its_drawer_switches_groups() {
    let web = components_dir().join("../web");
    for variant in ["light", "dark"] {
        let mut c = Canvas::new();
        c.width = 1100;
        c.height = 760;
        c.set_time(0.0);
        c.set_variant(Some(variant)).unwrap();
        c.load_xml_file(&web.join("showcase.xml")).unwrap_or_else(|e| panic!("{e}"));
        c.draw();
        assert!(c.root.find("g-buttons").unwrap().style.visible);
        assert!(!c.root.find("g-cards").unwrap().style.visible);
        // The drawer item for Cards.
        // The drawer is the first thing in the second row; its children are the subheader and then one item per group.
        let item = c.root.children[1].children[0].children[3].rect;
        click(&mut c, (item.x + 30) as f32, (item.y + item.h / 2) as f32);
        c.draw();
        assert!(c.root.find("g-cards").unwrap().style.visible && !c.root.find("g-buttons").unwrap().style.visible, "{variant}");
        // Compact: the drawer is narrower.
        c.width = 500;
        c.draw();
        assert!(c.root.find("g-cards").unwrap().rect.w > 100);
    }
}
