//! Builds the component showcase from the catalog: `web/showcase.xml` (the page: app bar, drawer, one section per group) and
//! `web/showcase/<group>.xml` (each group's components, one row per component with its name and note), plus a copy of the
//! theme in `web/components/`. Run from `src/pincel/rust`:
//!
//! ```text
//! cargo run --example components_showcase --no-default-features
//! ```

use std::fmt::Write as _;
use std::path::Path;

use pincel_core::markup::xml::{self, Node, XmlElement};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

fn to_xml(e: &XmlElement, depth: usize) -> String {
    let pad = "\t".repeat(depth);
    let attrs: String = e.attrs.iter().map(|a| format!(" {}=\"{}\"", a.name, escape(&a.value))).collect();
    let elements: Vec<&XmlElement> = e.elements().collect();
    let text: String = e.children.iter().filter_map(|n| if let Node::Text(t, _) = n { Some(t.trim().to_string()) } else { None }).collect::<Vec<_>>().join(" ");
    if elements.is_empty() && text.is_empty() {
        return format!("{pad}<{}{attrs}/>\n", e.name);
    }
    if elements.is_empty() {
        return format!("{pad}<{}{attrs}>{}</{}>\n", e.name, text.replace('&', "&amp;").replace('<', "&lt;"), e.name);
    }
    let kids: String = elements.iter().map(|c| to_xml(c, depth + 1)).collect();
    format!("{pad}<{}{attrs}>\n{kids}{pad}</{}>\n", e.name, e.name)
}

fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let catalog_text = std::fs::read_to_string(root.join("components/catalog.xml")).expect("components/catalog.xml");
    let catalog = xml::parse(&catalog_text).expect("the catalog is well formed");
    let web = root.join("web");
    std::fs::create_dir_all(web.join("showcase")).unwrap();
    std::fs::create_dir_all(web.join("components")).unwrap();
    std::fs::copy(root.join("components/luna.xml"), web.join("components/luna.xml")).unwrap();

    let groups: Vec<&XmlElement> = catalog.elements().collect();
    let ids: Vec<String> = groups.iter().map(|g| format!("g-{}", slug(&g.attr("name").unwrap().value))).collect();

    for (i, group) in groups.iter().enumerate() {
        let name = &group.attr("name").unwrap().value;
        let description = group.attr("description").map_or("", |a| a.value.as_str());
        let mut part = String::new();
        let _ = writeln!(part, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        let _ = writeln!(part, "<!-- Generated from components/catalog.xml by examples/components_showcase.rs. Edit the catalog, not this file. -->");
        let _ = writeln!(part, "<Stack id=\"{}\" gap=\"6\"{}>", ids[i], if i == 0 { "" } else { " visible=\"false\"" });
        let _ = writeln!(part, "\t<Text classes=\"h3\">{}</Text>", escape(name));
        let _ = writeln!(part, "\t<Text classes=\"body muted\">{}</Text>", escape(description));
        let _ = writeln!(part, "\t<Stack classes=\"divider\" margin=\"8 0 12 0\"/>");
        for component in group.elements() {
            let cname = &component.attr("name").unwrap().value;
            let note = component.attr("note").map_or("", |a| a.value.as_str());
            let _ = writeln!(part, "\t<Row gap=\"24\" alignItems:y=\"center\" padding=\"10 0\" orientation=\"horizontal\" compact:orientation=\"vertical\" compact:gap=\"8\">");
            let _ = writeln!(part, "\t\t<Stack width=\"200\" compact:width=\"150\" gap=\"2\">");
            let _ = writeln!(part, "\t\t\t<Text classes=\"label\">{}</Text>", escape(cname));
            if !note.is_empty() {
                let _ = writeln!(part, "\t\t\t<Text classes=\"small\">{}</Text>", escape(note));
            }
            let _ = writeln!(part, "\t\t</Stack>");
            for el in component.elements() {
                part.push_str(&to_xml(el, 2));
            }
            let _ = writeln!(part, "\t</Row>");
        }
        let _ = writeln!(part, "</Stack>");
        std::fs::write(web.join(format!("showcase/{}.xml", slug(name))), part).unwrap();
    }

    // The reference page: the same snippets, written out.
    let mut doc = String::new();
    doc.push_str(include_str!("components_intro.md"));
    for group in &groups {
        let name = &group.attr("name").unwrap().value;
        let _ = writeln!(doc, "
### {name}
");
        if let Some(d) = group.attr("description") {
            let _ = writeln!(doc, "{}
", d.value);
        }
        for component in group.elements() {
            let cname = &component.attr("name").unwrap().value;
            let _ = write!(doc, "**{cname}**");
            if let Some(n) = component.attr("note") {
                let _ = write!(doc, " — {}", n.value);
            }
            let _ = writeln!(doc, "

```xml");
            for el in component.elements() {
                doc.push_str(&to_xml(el, 0));
            }
            let _ = writeln!(doc, "```
");
        }
    }
    std::fs::write(root.join("docs/components.md"), doc).unwrap();

    // The page: an app bar with the theme switch, a drawer to pick a group, and the groups.
    let mut page = String::new();
    let _ = writeln!(page, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(page, "<!-- Generated by examples/components_showcase.rs from components/catalog.xml. Edit the catalog, not this file. -->");
    let _ = writeln!(page, "<Canvas background=\"$surface\" foreground=\"$onSurface\" fontSize=\"14\">");
    let _ = writeln!(page, "\t<Stylesheet src=\"components/luna.xml\"/>");
    let _ = writeln!(page, "\t<Row classes=\"appbar surface-container\" gap=\"16\">");
    let _ = writeln!(page, "\t\t<Text classes=\"h4\">Pincel Components</Text>");
    let _ = writeln!(page, "\t\t<Text classes=\"small grow\" compact:visible=\"false\">A component library for Pincel, after JiniesLuna. Pick a group on the left.</Text>");
    let _ = writeln!(page, "\t\t<Text id=\"hook-log\" classes=\"small\" compact:visible=\"false\">hooks: none yet</Text>");
    let _ = writeln!(page, "\t\t<Button classes=\"btn tonal\" on:click=\"emit(toggle-theme)\"><Text>Light / dark</Text></Button>");
    let _ = writeln!(page, "\t</Row>");
    let _ = writeln!(page, "\t<Row weight=\"1\" orientation=\"horizontal\" compact:orientation=\"vertical\">");
    let _ = writeln!(page, "\t\t<Stack classes=\"drawer\" height=\"fill\" overflow=\"scroll\" compact:width=\"400\" compact:height=\"176\" compact:cornerRadius=\"0\">");
    let _ = writeln!(page, "\t\t\t<Text classes=\"subheader\">Components</Text>");
    for (i, group) in groups.iter().enumerate() {
        let name = &group.attr("name").unwrap().value;
        let actions: Vec<String> = ids.iter().enumerate().map(|(j, id)| format!("{}(#{id})", if i == j { "show" } else { "hide" })).collect();
        let marks: Vec<String> = ids.iter().enumerate().map(|(j, id)| format!("{}(#m-{})", if i == j { "show" } else { "hide" }, &id[2..])).collect();
        let _ = writeln!(page, "\t\t\t<Row classes=\"drawer-item\" on:click=\"{}; {}\">", actions.join("; "), marks.join("; "));
        let _ = writeln!(page, "\t\t\t\t<Stack id=\"m-{}\" width=\"4\" height=\"18\" cornerRadius=\"2\" background=\"$primary\"{}/>", &ids[i][2..], if i == 0 { "" } else { " visible=\"false\"" });
        let _ = writeln!(page, "\t\t\t\t<Text classes=\"body\">{}</Text>", escape(name));
        let _ = writeln!(page, "\t\t\t</Row>");
    }
    let _ = writeln!(page, "\t\t</Stack>");
    let _ = writeln!(page, "\t\t<Stack weight=\"1\" height=\"100%\" compact:height=\"0\" overflow=\"scroll\" padding=\"24 32\" compact:padding=\"16\">");
    for group in &groups {
        let _ = writeln!(page, "\t\t\t<Include src=\"showcase/{}.xml\"/>", slug(&group.attr("name").unwrap().value));
    }
    let _ = writeln!(page, "\t\t</Stack>");
    let _ = writeln!(page, "\t</Row>");
    // A docked bar at the bottom: the frame rate and timings the loader measures (web/pincel.js).
    let _ = writeln!(page, "\t<Row classes=\"appbar surface-container\" gap=\"16\">");
    let _ = writeln!(page, "\t\t<Text id=\"stats\" classes=\"small\">measuring…</Text>");
    let _ = writeln!(page, "\t</Row>");
    let _ = writeln!(page, "</Canvas>");
    std::fs::write(web.join("showcase.xml"), page).unwrap();
    println!("wrote web/showcase.xml, {} group files and web/components/luna.xml", groups.len());
}
